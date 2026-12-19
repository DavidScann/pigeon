//! Sans-I/O connection state machine for the E2EE chat socket.
//!
//! A websocket driver feeds it whole binary messages and clock readings,
//! sends whatever it queues, and reacts to its events. It owns no socket,
//! thread or timer, in the same way as the gateway machine in
//! `messenger-protocol`.
//!
//! ```text
//! Handshaking --server hello--> Authenticating --<success>--> Open
//!      \                              \                          |
//!       \---- any failure ----------- \---- <failure> ----------+--> Closed
//! ```
//!
//! - `Handshaking`: the connection header and client hello are queued by
//!   [`Connection::new`]. The server hello is answered with the client
//!   finish message, which carries the client payload.
//! - `Authenticating`: the Noise session is up and the payload is sent. The
//!   server answers `<success>` (state `Open`) or `<failure reason="…">`.
//! - `Open`: nodes flow both ways. The machine pings every
//!   [`ConnectionConfig::keepalive_interval`] with an `iq xmlns="w:p"` to the
//!   server, answers server pings, and reports missed pongs. After
//!   [`ConnectionConfig::keepalive_max_fail`] without a pong it closes.
//!
//! Server-signalled endings (`<failure>`, `<stream:error>`) arrive as
//! [`Event::Closed`] with a typed [`CloseReason`] whose
//! [`CloseReason::action`] says what to do next. [`Connection::receive`]
//! returns `Err` only for data the machine itself rejects (a protocol
//! violation); the same reason is also queued as an event.
//!
//! Local policies, not taken from the reference: handshake and authentication
//! timeouts, strict frame and decode limits, and refusing to send before the
//! connection is open. The keepalive interval is fixed instead of the
//! reference's random 20-30 s.

use crate::{
    cert::CertVerifier,
    failure::{Action, ConnectFailure, StreamError},
    frame::{FrameDecoder, FrameEncoder, FrameError, MAX_FRAME_PAYLOAD, connection_header},
    handshake::{ClientHandshake, HandshakeError},
    jid::Jid,
    node::{self, DecodeError, EncodeError, Limits, Node},
    noise::{KeyPair, NoiseError, TransportCipher},
    payload::ClientPayload,
    tokens::DICT_VERSION,
};
use std::{
    collections::VecDeque,
    fmt,
    time::{Duration, Instant},
};

#[derive(Debug, Clone)]
pub struct ConnectionConfig {
    /// The 4-byte connection header, also the Noise prologue.
    pub header: [u8; 4],
    pub handshake_timeout: Duration,
    /// How long to wait for `<success>` or `<failure>` after the handshake.
    pub auth_timeout: Duration,
    pub keepalive_interval: Duration,
    pub keepalive_timeout: Duration,
    /// Close after this long without a successful keepalive.
    pub keepalive_max_fail: Duration,
    pub max_frame: usize,
    pub decode_limits: Limits,
}

impl Default for ConnectionConfig {
    fn default() -> Self {
        Self {
            header: connection_header(DICT_VERSION),
            handshake_timeout: Duration::from_secs(20),
            auth_timeout: Duration::from_secs(20),
            keepalive_interval: Duration::from_secs(25),
            keepalive_timeout: Duration::from_secs(10),
            keepalive_max_fail: Duration::from_secs(180),
            max_frame: MAX_FRAME_PAYLOAD,
            decode_limits: Limits::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Handshaking,
    Authenticating,
    Open,
    Closed,
}

/// Why the connection ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloseReason {
    /// The server rejected the client payload.
    ConnectFailure(ConnectFailure),
    StreamError(StreamError),
    Handshake(HandshakeError),
    /// A transport frame failed to decrypt, or a counter ran out.
    Transport(NoiseError),
    Frame(FrameError),
    Decode(DecodeError),
    /// Frames or stanzas arrived in a state that cannot take them.
    Protocol(&'static str),
    HandshakeTimeout,
    AuthTimeout,
    /// Keepalives kept failing for longer than the configured maximum.
    KeepAliveFailed,
    /// The websocket closed under us.
    TransportClosed {
        code: Option<u16>,
    },
    /// [`Connection::close`] was called.
    Local,
}

impl CloseReason {
    /// What the owner should do next.
    pub fn action(&self) -> Action {
        match self {
            Self::ConnectFailure(failure) => failure.action(),
            Self::StreamError(error) => error.action(),
            Self::HandshakeTimeout
            | Self::AuthTimeout
            | Self::KeepAliveFailed
            | Self::TransportClosed { .. }
            | Self::Transport(_)
            | Self::Frame(_)
            | Self::Decode(_) => Action::Reconnect,
            // A bad certificate or malformed hello is not worth retrying
            // blindly; a person should look.
            Self::Handshake(_) | Self::Protocol(_) | Self::Local => Action::Stop,
        }
    }
}

impl fmt::Display for CloseReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConnectFailure(failure) => write!(f, "connect failure: {failure}"),
            Self::StreamError(error) => error.fmt(f),
            Self::Handshake(error) => write!(f, "handshake failed: {error}"),
            Self::Transport(error) => write!(f, "transport crypto failed: {error}"),
            Self::Frame(error) => write!(f, "bad frame: {error}"),
            Self::Decode(error) => write!(f, "bad stanza: {error}"),
            Self::Protocol(why) => write!(f, "protocol violation: {why}"),
            Self::HandshakeTimeout => f.write_str("handshake timed out"),
            Self::AuthTimeout => {
                f.write_str("timed out waiting for the server to accept the login")
            }
            Self::KeepAliveFailed => f.write_str("keepalives failed for too long"),
            Self::TransportClosed { code } => write!(f, "websocket closed (code {code:?})"),
            Self::Local => f.write_str("closed locally"),
        }
    }
}

impl std::error::Error for CloseReason {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The Noise handshake finished and the client payload was sent.
    Handshaken,
    /// `<success>` arrived; the connection is open. Carries the node.
    Connected(Node),
    /// Any other inbound node. Keepalive replies and server pings are handled
    /// inside the machine and not reported.
    Node(Node),
    /// A keepalive got no answer in time. `error_count` counts consecutive misses.
    KeepAliveTimeout {
        error_count: u32,
    },
    /// A keepalive was answered after one or more misses.
    KeepAliveRestored,
    Closed(CloseReason),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendError {
    /// Nodes can only be sent while the connection is open.
    NotOpen,
    Encode(EncodeError),
    Noise(NoiseError),
    Frame(FrameError),
}

impl fmt::Display for SendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOpen => f.write_str("connection is not open"),
            Self::Encode(error) => write!(f, "cannot encode node: {error}"),
            Self::Noise(error) => write!(f, "cannot encrypt frame: {error}"),
            Self::Frame(error) => write!(f, "cannot frame payload: {error}"),
        }
    }
}

impl std::error::Error for SendError {}

struct PendingPing {
    id: String,
    deadline: Instant,
}

pub struct Connection {
    config: ConnectionConfig,
    state: State,
    encoder: FrameEncoder,
    decoder: FrameDecoder,
    handshake: Option<ClientHandshake>,
    client_payload: Vec<u8>,
    verifier: Box<dyn CertVerifier + Send>,
    transport: Option<TransportCipher>,
    started: Instant,
    unix_at_start: u64,
    deadline: Instant,
    next_ping_at: Instant,
    pending_ping: Option<PendingPing>,
    ping_counter: u64,
    keepalive_errors: u32,
    last_keepalive_ok: Instant,
    outgoing: VecDeque<Vec<u8>>,
    events: VecDeque<Event>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("state", &self.state)
            .field("outgoing", &self.outgoing.len())
            .field("events", &self.events.len())
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// Starts a connection. `now` is when the websocket finished opening and
    /// `unix_now` the wall-clock time in seconds, used only for certificate
    /// validity. `ephemeral` must be a fresh key pair for this connection;
    /// `noise_key` is the device's persistent Noise key. The connection
    /// header and client hello are queued immediately.
    pub fn new(
        config: ConnectionConfig,
        noise_key: KeyPair,
        ephemeral: KeyPair,
        payload: &ClientPayload,
        verifier: Box<dyn CertVerifier + Send>,
        now: Instant,
        unix_now: u64,
    ) -> Self {
        let mut handshake = ClientHandshake::new(&config.header, ephemeral, noise_key);
        let hello = handshake
            .client_hello()
            .expect("a fresh handshake can say hello");
        let mut encoder = FrameEncoder::new(config.header);
        let first = encoder
            .encode(&hello)
            .expect("a client hello fits one frame");
        Self {
            decoder: FrameDecoder::new(config.max_frame),
            deadline: now + config.handshake_timeout,
            next_ping_at: now,
            last_keepalive_ok: now,
            state: State::Handshaking,
            encoder,
            handshake: Some(handshake),
            client_payload: payload.encode(),
            verifier,
            transport: None,
            started: now,
            unix_at_start: unix_now,
            pending_ping: None,
            ping_counter: 0,
            keepalive_errors: 0,
            outgoing: VecDeque::from([first]),
            events: VecDeque::new(),
            config,
        }
    }

    /// Replaces the pinned certificate root. Tests only: it lets a fake
    /// server present a chain signed under a key the test controls.
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_root(mut self, root: [u8; 32]) -> Self {
        self.handshake = self.handshake.take().map(|handshake| handshake.with_root(root));
        self
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Next complete websocket binary message to send.
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }

    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Earliest instant at which [`Self::handle_timeout`] has work to do.
    pub fn poll_timeout(&self) -> Option<Instant> {
        match self.state {
            State::Handshaking | State::Authenticating => Some(self.deadline),
            State::Open => Some(match &self.pending_ping {
                Some(ping) => ping.deadline,
                None => self.next_ping_at,
            }),
            State::Closed => None,
        }
    }

    /// Feeds one websocket binary message (it may hold several frames or
    /// part of one).
    pub fn receive(&mut self, message: &[u8], now: Instant) -> Result<(), CloseReason> {
        if self.state == State::Closed {
            return Err(CloseReason::Protocol("connection is closed"));
        }
        if let Err(error) = self.decoder.push(message) {
            return Err(self.fail(CloseReason::Frame(error)));
        }
        loop {
            let frame = match self.decoder.next_frame() {
                Ok(Some(frame)) => frame,
                Ok(None) => return Ok(()),
                Err(error) => return Err(self.fail(CloseReason::Frame(error))),
            };
            let result = match self.state {
                State::Handshaking => self.on_server_hello(&frame, now),
                State::Authenticating | State::Open => self.on_transport_frame(&frame, now),
                State::Closed => return Ok(()),
            };
            if let Err(reason) = result {
                return Err(self.fail(reason));
            }
            if self.state == State::Closed {
                return Ok(());
            }
        }
    }

    /// Fires every timer due at `now`.
    pub fn handle_timeout(&mut self, now: Instant) {
        match self.state {
            State::Handshaking if now >= self.deadline => {
                self.fail(CloseReason::HandshakeTimeout);
            }
            State::Authenticating if now >= self.deadline => {
                self.fail(CloseReason::AuthTimeout);
            }
            State::Open => self.keepalive_tick(now),
            _ => {}
        }
    }

    /// Queues a node. Only possible while open.
    pub fn send_node(&mut self, node: &Node) -> Result<(), SendError> {
        if self.state != State::Open {
            return Err(SendError::NotOpen);
        }
        self.queue_node(node)
    }

    /// Ends the connection on our side.
    pub fn close(&mut self) {
        self.fail(CloseReason::Local);
    }

    /// Tells the machine the websocket closed. Returns what to do next.
    pub fn transport_closed(&mut self, code: Option<u16>) -> Action {
        if self.state == State::Closed {
            return Action::Stop;
        }
        let reason = CloseReason::TransportClosed { code };
        let action = reason.action();
        self.fail(reason);
        action
    }

    fn unix_time(&self, now: Instant) -> u64 {
        self.unix_at_start + now.saturating_duration_since(self.started).as_secs()
    }

    fn fail(&mut self, reason: CloseReason) -> CloseReason {
        if self.state != State::Closed {
            self.state = State::Closed;
            self.handshake = None;
            self.transport = None;
            self.pending_ping = None;
            self.events.push_back(Event::Closed(reason.clone()));
        }
        reason
    }

    fn queue_frame(&mut self, payload: &[u8]) -> Result<(), FrameError> {
        let wire = self.encoder.encode(payload)?;
        self.outgoing.push_back(wire);
        Ok(())
    }

    fn queue_node(&mut self, node: &Node) -> Result<(), SendError> {
        let stanza = node::encode(node).map_err(SendError::Encode)?;
        let transport = self.transport.as_mut().ok_or(SendError::NotOpen)?;
        let ciphertext = transport.encrypt(&stanza).map_err(SendError::Noise)?;
        self.queue_frame(&ciphertext).map_err(SendError::Frame)
    }

    fn on_server_hello(&mut self, frame: &[u8], now: Instant) -> Result<(), CloseReason> {
        let unix = self.unix_time(now);
        let handshake = self
            .handshake
            .as_mut()
            .ok_or(CloseReason::Protocol("no handshake"))?;
        let finish = handshake
            .handle_server_hello(frame, &self.client_payload, unix, self.verifier.as_ref())
            .map_err(CloseReason::Handshake)?;
        let handshake = self
            .handshake
            .take()
            .ok_or(CloseReason::Protocol("no handshake"))?;
        self.transport = Some(handshake.finish().map_err(CloseReason::Handshake)?);
        self.queue_frame(&finish).map_err(CloseReason::Frame)?;
        self.state = State::Authenticating;
        self.deadline = now + self.config.auth_timeout;
        self.events.push_back(Event::Handshaken);
        Ok(())
    }

    fn on_transport_frame(&mut self, frame: &[u8], now: Instant) -> Result<(), CloseReason> {
        let transport = self
            .transport
            .as_mut()
            .ok_or(CloseReason::Protocol("no transport"))?;
        let stanza = transport.decrypt(frame).map_err(CloseReason::Transport)?;
        let node =
            node::decode(&stanza, &self.config.decode_limits).map_err(CloseReason::Decode)?;
        self.on_node(node, now)
    }

    fn on_node(&mut self, node: Node, now: Instant) -> Result<(), CloseReason> {
        match node.tag.as_str() {
            "success" if self.state == State::Authenticating => {
                self.state = State::Open;
                self.next_ping_at = now + self.config.keepalive_interval;
                self.last_keepalive_ok = now;
                self.events.push_back(Event::Connected(node));
            }
            "failure" => {
                self.fail(CloseReason::ConnectFailure(ConnectFailure::from_node(
                    &node,
                )));
            }
            "stream:error" => {
                self.fail(CloseReason::StreamError(StreamError::from_node(&node)));
            }
            "iq" if self.state == State::Open && self.is_keepalive_reply(&node) => {
                self.pending_ping = None;
                self.last_keepalive_ok = now;
                if std::mem::take(&mut self.keepalive_errors) > 0 {
                    self.events.push_back(Event::KeepAliveRestored);
                }
            }
            "iq" if self.state == State::Open && is_server_ping(&node) => {
                let mut reply = Node::new("iq").with_attr("type", "result");
                if let Some(from) = node.attr("from") {
                    reply = reply.with_attr("to", from.clone());
                }
                if let Some(id) = node.attr("id") {
                    reply = reply.with_attr("id", id.clone());
                }
                self.queue_node(&reply)
                    .map_err(|_| CloseReason::Protocol("cannot answer server ping"))?;
            }
            _ => self.events.push_back(Event::Node(node)),
        }
        Ok(())
    }

    fn is_keepalive_reply(&self, node: &Node) -> bool {
        match (&self.pending_ping, node.attr_string("id")) {
            (Some(ping), Some(id)) => ping.id == id,
            _ => false,
        }
    }

    fn keepalive_tick(&mut self, now: Instant) {
        if let Some(ping) = &self.pending_ping
            && now >= ping.deadline
        {
            self.pending_ping = None;
            self.keepalive_errors += 1;
            self.events.push_back(Event::KeepAliveTimeout {
                error_count: self.keepalive_errors,
            });
            if now.saturating_duration_since(self.last_keepalive_ok)
                > self.config.keepalive_max_fail
            {
                self.fail(CloseReason::KeepAliveFailed);
                return;
            }
        }
        if self.pending_ping.is_none() && now >= self.next_ping_at {
            self.ping_counter += 1;
            let id = format!("ka{}", self.ping_counter);
            let ping = Node::new("iq")
                .with_attr("id", id.as_str())
                .with_attr("xmlns", "w:p")
                .with_attr("type", "get")
                .with_attr("to", Jid::server_only(crate::jid::DEFAULT_USER_SERVER));
            if self.queue_node(&ping).is_err() {
                self.fail(CloseReason::Protocol("cannot send keepalive"));
                return;
            }
            self.pending_ping = Some(PendingPing {
                id,
                deadline: now + self.config.keepalive_timeout,
            });
            self.next_ping_at = now + self.config.keepalive_interval;
        }
    }
}

fn is_server_ping(node: &Node) -> bool {
    node.attr_string("xmlns").as_deref() == Some("urn:xmpp:ping")
        && node.attr_string("type").as_deref() == Some("get")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        cert::testing::InsecureHashVerifier, frame::FrameEncoder,
        handshake::testing::TestResponder, node::Value,
    };

    const NOW_UNIX: u64 = 1_800_000_000;
    const ROOT: [u8; 32] = crate::cert::ROOT_PUBLIC_KEY;

    struct Server {
        responder: Option<TestResponder>,
        transport: Option<TransportCipher>,
        decoder: FrameDecoder,
        header_seen: bool,
        client_payload: Vec<u8>,
    }

    impl Server {
        fn new() -> Self {
            Self::with_chain(None)
        }

        fn with_chain(chain: Option<Vec<u8>>) -> Self {
            let header = connection_header(DICT_VERSION);
            let (e, s) = (KeyPair::from_secret([3; 32]), KeyPair::from_secret([4; 32]));
            let responder = match chain {
                Some(chain) => TestResponder::with_chain(&header, e, s, chain),
                None => TestResponder::new(&header, e, s, &ROOT, NOW_UNIX),
            };
            Self {
                responder: Some(responder),
                transport: None,
                decoder: FrameDecoder::default(),
                header_seen: false,
                client_payload: Vec::new(),
            }
        }

        fn frames(&mut self, mut wire: &[u8]) -> Vec<Vec<u8>> {
            if !self.header_seen {
                assert_eq!(
                    &wire[..4],
                    &connection_header(DICT_VERSION),
                    "first message starts with the header"
                );
                self.header_seen = true;
                wire = &wire[4..];
            }
            self.decoder.push(wire).unwrap();
            let mut out = Vec::new();
            while let Some(frame) = self.decoder.next_frame().unwrap() {
                out.push(frame);
            }
            out
        }

        /// Plain frame without header or encryption.
        fn raw_frame(&mut self, payload: &[u8]) -> Vec<u8> {
            let mut enc = FrameEncoder::new([0; 4]);
            let wire = enc.encode(payload).unwrap();
            wire[4..].to_vec()
        }

        fn answer_hello(&mut self, client_wire: &[u8]) -> Vec<u8> {
            let frames = self.frames(client_wire);
            assert_eq!(frames.len(), 1);
            let reply = self
                .responder
                .as_mut()
                .unwrap()
                .handle_client_hello(&frames[0])
                .unwrap();
            self.raw_frame(&reply)
        }

        fn take_finish(&mut self, client_wire: &[u8]) {
            let frames = self.frames(client_wire);
            assert_eq!(frames.len(), 1);
            let done = self
                .responder
                .take()
                .unwrap()
                .handle_client_finish(&frames[0])
                .unwrap();
            self.client_payload = done.client_payload;
            self.transport = Some(done.transport);
        }

        fn send(&mut self, node: &Node) -> Vec<u8> {
            let stanza = node::encode(node).unwrap();
            let ct = self.transport.as_mut().unwrap().encrypt(&stanza).unwrap();
            self.raw_frame(&ct)
        }

        fn read(&mut self, client_wire: &[u8]) -> Vec<Node> {
            let frames = self.frames(client_wire);
            frames
                .iter()
                .map(|f| {
                    let plain = self.transport.as_mut().unwrap().decrypt(f).unwrap();
                    node::decode(&plain, &Limits::default()).unwrap()
                })
                .collect()
        }
    }

    fn payload() -> ClientPayload {
        ClientPayload::new(100_012_345, 9, b"cat-token".to_vec(), "UA")
    }

    fn connection(now: Instant) -> Connection {
        Connection::new(
            ConnectionConfig::default(),
            KeyPair::from_secret([2; 32]),
            KeyPair::from_secret([1; 32]),
            &payload(),
            Box::new(InsecureHashVerifier),
            now,
            NOW_UNIX,
        )
    }

    fn drain(conn: &mut Connection) -> Vec<Event> {
        std::iter::from_fn(|| conn.poll_event()).collect()
    }

    /// Runs the handshake and `<success>`, returning an open connection.
    fn open(now: Instant) -> (Connection, Server) {
        let mut conn = connection(now);
        let mut server = Server::new();
        let hello = conn.poll_transmit().unwrap();
        let reply = server.answer_hello(&hello);
        conn.receive(&reply, now).unwrap();
        assert_eq!(conn.state(), State::Authenticating);
        let finish = conn.poll_transmit().unwrap();
        server.take_finish(&finish);
        let success = server.send(&Node::new("success").with_attr("t", "1700000000"));
        conn.receive(&success, now).unwrap();
        assert_eq!(conn.state(), State::Open);
        let events = drain(&mut conn);
        assert_eq!(events[0], Event::Handshaken);
        assert!(
            matches!(&events[1], Event::Connected(n) if n.attr_string("t").as_deref() == Some("1700000000"))
        );
        (conn, server)
    }

    #[test]
    fn happy_path_handshake_success_and_traffic() {
        let t0 = Instant::now();
        let (mut conn, mut server) = open(t0);
        assert!(conn.poll_transmit().is_none());
        // The finish message carried our payload.
        assert_eq!(server.client_payload, payload().encode());

        let iq = Node::new("iq")
            .with_attr("id", "7")
            .with_attr("type", "get")
            .with_attr("xmlns", "encrypt");
        conn.send_node(&iq).unwrap();
        let sent = server.read(&conn.poll_transmit().unwrap());
        assert_eq!(sent, vec![iq]);

        let inbound = Node::new("message")
            .with_attr("id", "abc")
            .with_attr("from", Jid::messenger("100", 2));
        conn.receive(&server.send(&inbound), t0).unwrap();
        assert_eq!(drain(&mut conn), vec![Event::Node(inbound)]);
    }

    #[test]
    fn input_split_at_every_byte_still_works() {
        let t0 = Instant::now();
        let mut conn = connection(t0);
        let mut server = Server::new();
        let hello = conn.poll_transmit().unwrap();
        let reply = server.answer_hello(&hello);
        for byte in &reply {
            conn.receive(std::slice::from_ref(byte), t0).unwrap();
        }
        assert_eq!(conn.state(), State::Authenticating);
        server.take_finish(&conn.poll_transmit().unwrap());
        let mut wire = server.send(&Node::new("success"));
        wire.extend(server.send(&Node::new("ib")));
        for byte in &wire {
            conn.receive(std::slice::from_ref(byte), t0).unwrap();
        }
        assert_eq!(conn.state(), State::Open);
        let events = drain(&mut conn);
        assert!(matches!(events.last(), Some(Event::Node(n)) if n.tag == "ib"));
    }

    #[test]
    fn cannot_send_before_open() {
        let t0 = Instant::now();
        let mut conn = connection(t0);
        assert_eq!(conn.send_node(&Node::new("iq")), Err(SendError::NotOpen));
    }

    #[test]
    fn failure_nodes_close_with_a_typed_reason() {
        let t0 = Instant::now();
        let mut conn = connection(t0);
        let mut server = Server::new();
        let reply = server.answer_hello(&conn.poll_transmit().unwrap());
        conn.receive(&reply, t0).unwrap();
        server.take_finish(&conn.poll_transmit().unwrap());
        conn.receive(
            &server.send(&Node::new("failure").with_attr("reason", "413")),
            t0,
        )
        .unwrap();
        assert_eq!(conn.state(), State::Closed);
        let events = drain(&mut conn);
        let Some(Event::Closed(reason)) = events.last() else {
            panic!("{events:?}")
        };
        assert_eq!(
            *reason,
            CloseReason::ConnectFailure(ConnectFailure::CatExpired)
        );
        assert_eq!(reason.action(), Action::RefreshCatThenReconnect);
        assert!(conn.poll_timeout().is_none());
        assert!(conn.receive(b"x", t0).is_err());
    }

    #[test]
    fn stream_errors_and_conflicts_close_with_typed_reasons() {
        for (node, expected, action) in [
            (
                Node::new("stream:error").with_attr("code", "515"),
                StreamError::Reconnect,
                Action::Reconnect,
            ),
            (
                Node::new("stream:error")
                    .with_attr("code", "401")
                    .with_children(vec![
                        Node::new("conflict").with_attr("type", "device_removed"),
                    ]),
                StreamError::DeviceRemoved,
                Action::RegisterNewDevice,
            ),
            (
                Node::new("stream:error")
                    .with_children(vec![Node::new("conflict").with_attr("type", "replaced")]),
                StreamError::Replaced,
                Action::Stop,
            ),
        ] {
            let t0 = Instant::now();
            let (mut conn, mut server) = open(t0);
            conn.receive(&server.send(&node), t0).unwrap();
            let events = drain(&mut conn);
            let Some(Event::Closed(reason)) = events.last() else {
                panic!("{events:?}")
            };
            assert_eq!(*reason, CloseReason::StreamError(expected));
            assert_eq!(reason.action(), action);
        }
    }

    #[test]
    fn bad_certificate_chain_closes_the_connection() {
        let t0 = Instant::now();
        let mut conn = connection(t0);
        let bad = crate::cert::testing::chain(
            &[7; 32],
            &[8; 32],
            KeyPair::from_secret([4; 32]).public(),
            NOW_UNIX,
        );
        let mut server = Server::with_chain(Some(bad));
        let reply = server.answer_hello(&conn.poll_transmit().unwrap());
        let reason = conn.receive(&reply, t0).unwrap_err();
        assert!(
            matches!(reason, CloseReason::Handshake(HandshakeError::Cert(_))),
            "{reason:?}"
        );
        assert_eq!(conn.state(), State::Closed);
        assert_eq!(reason.action(), Action::Stop);
        assert!(conn.poll_transmit().is_none());
    }

    #[test]
    fn garbage_after_the_handshake_is_a_transport_error() {
        let t0 = Instant::now();
        let (mut conn, mut server) = open(t0);
        let reason = conn
            .receive(&server.raw_frame(&[0xAB; 40]), t0)
            .unwrap_err();
        assert_eq!(reason, CloseReason::Transport(NoiseError::Decrypt));
        assert_eq!(conn.state(), State::Closed);
        // A valid ciphertext of an undecodable stanza.
        let (mut conn, mut server) = open(t0);
        let ct = server
            .transport
            .as_mut()
            .unwrap()
            .encrypt(&[0, 248, 5])
            .unwrap();
        let reason = conn.receive(&server.raw_frame(&ct), t0).unwrap_err();
        assert_eq!(reason, CloseReason::Decode(DecodeError::Truncated));
    }

    #[test]
    fn oversized_frames_are_rejected() {
        let t0 = Instant::now();
        let mut conn = Connection::new(
            ConnectionConfig {
                max_frame: 1000,
                ..ConnectionConfig::default()
            },
            KeyPair::from_secret([2; 32]),
            KeyPair::from_secret([1; 32]),
            &payload(),
            Box::new(InsecureHashVerifier),
            t0,
            NOW_UNIX,
        );
        let reason = conn.receive(&[0x00, 0x10, 0x00], t0).unwrap_err();
        assert!(matches!(
            reason,
            CloseReason::Frame(FrameError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn handshake_and_auth_timeouts() {
        let t0 = Instant::now();
        let mut conn = connection(t0);
        assert_eq!(conn.poll_timeout(), Some(t0 + Duration::from_secs(20)));
        conn.handle_timeout(t0 + Duration::from_secs(19));
        assert_eq!(conn.state(), State::Handshaking);
        conn.handle_timeout(t0 + Duration::from_secs(20));
        assert_eq!(
            drain(&mut conn),
            vec![Event::Closed(CloseReason::HandshakeTimeout)]
        );
        assert_eq!(CloseReason::HandshakeTimeout.action(), Action::Reconnect);

        let mut conn = connection(t0);
        let mut server = Server::new();
        let reply = server.answer_hello(&conn.poll_transmit().unwrap());
        conn.receive(&reply, t0).unwrap();
        assert_eq!(conn.poll_timeout(), Some(t0 + Duration::from_secs(20)));
        conn.handle_timeout(t0 + Duration::from_secs(21));
        assert_eq!(
            drain(&mut conn).last(),
            Some(&Event::Closed(CloseReason::AuthTimeout))
        );
    }

    #[test]
    fn keepalive_ping_pong_cycle() {
        let t0 = Instant::now();
        let (mut conn, mut server) = open(t0);
        assert_eq!(conn.poll_timeout(), Some(t0 + Duration::from_secs(25)));
        conn.handle_timeout(t0 + Duration::from_secs(24));
        assert!(conn.poll_transmit().is_none());

        let t1 = t0 + Duration::from_secs(25);
        conn.handle_timeout(t1);
        let ping = server.read(&conn.poll_transmit().unwrap()).remove(0);
        assert_eq!(ping.tag, "iq");
        assert_eq!(ping.attr_string("xmlns").as_deref(), Some("w:p"));
        assert_eq!(ping.attr_string("type").as_deref(), Some("get"));
        assert_eq!(
            ping.attr_jid("to"),
            Some(Jid::server_only("s.whatsapp.net"))
        );
        assert_eq!(ping.content, node::Content::None);
        assert_eq!(conn.poll_timeout(), Some(t1 + Duration::from_secs(10)));

        // The pong clears the pending ping and is not surfaced.
        let id = ping.attr_string("id").unwrap();
        let pong = Node::new("iq")
            .with_attr("id", id.as_str())
            .with_attr("type", "result");
        conn.receive(&server.send(&pong), t1).unwrap();
        assert!(drain(&mut conn).is_empty());
        assert_eq!(conn.poll_timeout(), Some(t1 + Duration::from_secs(25)));
    }

    #[test]
    fn missed_pongs_report_then_close_after_the_max_fail_time() {
        let t0 = Instant::now();
        let (mut conn, mut server) = open(t0);
        let mut misses = 0;
        let mut closed_at = None;
        while closed_at.is_none() {
            let now = conn
                .poll_timeout()
                .expect("an open connection always has a timer");
            assert!(now < t0 + Duration::from_secs(600), "never closed");
            conn.handle_timeout(now);
            while let Some(wire) = conn.poll_transmit() {
                server.read(&wire);
            }
            for event in drain(&mut conn) {
                match event {
                    Event::KeepAliveTimeout { error_count } => {
                        misses += 1;
                        assert_eq!(error_count, misses);
                    }
                    Event::Closed(reason) => {
                        assert_eq!(reason, CloseReason::KeepAliveFailed);
                        assert_eq!(reason.action(), Action::Reconnect);
                        closed_at = Some(now);
                    }
                    other => panic!("unexpected {other:?}"),
                }
            }
        }
        assert!(misses >= 5, "{misses}");
        assert!(closed_at.unwrap() - t0 > Duration::from_secs(180));
        assert_eq!(conn.state(), State::Closed);
    }

    #[test]
    fn a_late_pong_restores_the_keepalive() {
        let t0 = Instant::now();
        let (mut conn, mut server) = open(t0);
        let t1 = t0 + Duration::from_secs(25);
        conn.handle_timeout(t1);
        let first = server.read(&conn.poll_transmit().unwrap()).remove(0);
        let t2 = t1 + Duration::from_secs(10);
        conn.handle_timeout(t2);
        assert_eq!(
            drain(&mut conn),
            vec![Event::KeepAliveTimeout { error_count: 1 }]
        );
        // The next interval sends a new ping; answering it restores.
        let t3 = t1 + Duration::from_secs(25);
        conn.handle_timeout(t3);
        let second = server.read(&conn.poll_transmit().unwrap()).remove(0);
        assert_ne!(first.attr_string("id"), second.attr_string("id"));
        let id = second.attr_string("id").unwrap();
        conn.receive(
            &server.send(
                &Node::new("iq")
                    .with_attr("id", id.as_str())
                    .with_attr("type", "result"),
            ),
            t3,
        )
        .unwrap();
        assert_eq!(drain(&mut conn), vec![Event::KeepAliveRestored]);
        assert_eq!(conn.state(), State::Open);
    }

    #[test]
    fn server_pings_are_answered_without_surfacing() {
        let t0 = Instant::now();
        let (mut conn, mut server) = open(t0);
        let ping = Node::new("iq")
            .with_attr("from", Jid::server_only("s.whatsapp.net"))
            .with_attr("id", "srv-1")
            .with_attr("type", "get")
            .with_attr("xmlns", "urn:xmpp:ping");
        conn.receive(&server.send(&ping), t0).unwrap();
        assert!(drain(&mut conn).is_empty());
        let reply = server.read(&conn.poll_transmit().unwrap()).remove(0);
        assert_eq!(reply.attr_string("type").as_deref(), Some("result"));
        assert_eq!(reply.attr_string("id").as_deref(), Some("srv-1"));
        assert_eq!(
            reply.attr("to"),
            Some(&Value::Jid(Jid::server_only("s.whatsapp.net")))
        );
    }

    #[test]
    fn transport_close_and_local_close() {
        let t0 = Instant::now();
        let (mut conn, _) = open(t0);
        assert_eq!(conn.transport_closed(Some(1006)), Action::Reconnect);
        assert_eq!(
            drain(&mut conn),
            vec![Event::Closed(CloseReason::TransportClosed {
                code: Some(1006)
            })]
        );
        assert_eq!(conn.transport_closed(None), Action::Stop);
        let (mut conn, _) = open(t0);
        conn.close();
        assert_eq!(drain(&mut conn), vec![Event::Closed(CloseReason::Local)]);
        assert_eq!(conn.send_node(&Node::new("iq")), Err(SendError::NotOpen));
    }

    #[test]
    fn debug_output_has_no_secrets() {
        let t0 = Instant::now();
        let conn = connection(t0);
        let text = format!("{conn:?} {:?}", payload());
        assert!(!text.contains("cat-token"));
    }
}
