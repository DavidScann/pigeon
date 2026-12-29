//! The blocking E2EE chat client.
//!
//! [`Client`] owns a websocket ([`Transport`]), the sans-I/O
//! [`Connection`] machine, the [`DeviceState`] and the caller's
//! [`StateStore`]. The owner calls [`Client::pump`] in a loop (or
//! [`Client::run`]) and reacts to [`ClientEvent`]s. Nothing here spawns a
//! thread or sleeps outside the transport's own `recv` timeout.
//!
//! Connect sequence (research notes §2): Noise handshake with the client
//! payload, `<success>`, then
//!
//! 1. ask the server how many one-time prekeys it still holds;
//! 2. below [`MIN_SERVER_PREKEYS`], store a fresh batch, *then* upload it;
//! 3. announce presence ([`Activity`], passive unless configured);
//! 4. emit [`ClientEvent::Ready`].
//!
//! Registration happens elsewhere ([`crate::registration`]); this client
//! refuses a device that is not registered.

use crate::{
    cert::CertVerifier,
    connection::{CloseReason, Connection, ConnectionConfig, Event, SendError},
    device::{
        DeviceState, INITIAL_PREKEYS, RegistrationStatus, StateStore, StoreError, TOP_UP_PREKEYS,
        persist,
    },
    diagnostics::{Diagnostics, ErrorCode, ErrorKind, Phase},
    events::{ClientClose, ClientEvent, OfflineStage},
    failure::Action,
    jid::GROUP_SERVER,
    node::Node,
    noise::KeyPair,
    payload::ClientPayload,
    prekeys::{self, Activity, IqOutcome, MIN_SERVER_PREKEYS},
    receive,
    outgoing::ReplyWait,
    resend::Attempts,
    verifier::XeddsaCertVerifier,
    websocket::{E2EE_WEBSOCKET_URL, E2eeWebSocket},
};
use messenger_protocol::{
    connector::{Transport, TransportError, wake::Waker},
    web_session::request::BROWSER_USER_AGENT,
};
use rand::{RngCore, rngs::OsRng};
use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    ops::ControlFlow,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Messages that are already waiting are taken together, this many or for this long, because storing the
/// state once for each of them is what makes a backlog slow.
const GATHER_MESSAGES: usize = 64;
const GATHER_TIME: Duration = Duration::from_millis(250);

#[derive(Debug, Clone)]
pub struct ClientConfig {
    /// Passive unless the owner opts in; see [`Activity`].
    pub activity: Activity,
    /// Sent as `fbUserAgent` and as the websocket `User-Agent`.
    pub user_agent: String,
    pub connection: ConnectionConfig,
    /// How long to wait for each answer during setup.
    pub setup_timeout: Duration,
    /// The longest [`Client::run`] blocks in one `recv`.
    pub poll_interval: Duration,
    /// Woken when something was queued for the client, so that a wait ends at once.
    pub waker: Waker,
}

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            activity: Activity::default(),
            user_agent: BROWSER_USER_AGENT.to_owned(),
            connection: ConnectionConfig::default(),
            setup_timeout: Duration::from_secs(20),
            poll_interval: Duration::from_secs(1),
            waker: Waker::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientError {
    /// The device has no recorded registration; see [`crate::registration`].
    NotRegistered,
    Transport(TransportError),
    Storage(StoreError),
    Send(SendError),
    /// The operation needs an open, set-up connection.
    NotOnline,
    /// The server refused to remove the device.
    SignOutRefused {
        code: Option<u32>,
    },
    SignOutTimedOut,
    /// The connection ended while waiting.
    Closed,
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRegistered => f.write_str("device is not registered"),
            Self::Transport(error) => error.fmt(f),
            Self::Storage(error) => error.fmt(f),
            Self::Send(error) => error.fmt(f),
            Self::NotOnline => f.write_str("client is not online"),
            Self::SignOutRefused { code } => write!(f, "device removal was refused ({code:?})"),
            Self::SignOutTimedOut => f.write_str("device removal got no answer"),
            Self::Closed => f.write_str("connection closed"),
        }
    }
}

impl std::error::Error for ClientError {}

/// Where connect-time setup stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Setup {
    NotStarted,
    AwaitingCount { id: String },
    AwaitingUpload { id: String, up_to: u32, count: u32 },
    AwaitingPresence { id: String },
    Done,
}

pub struct Client<T: Transport> {
    pub(crate) conn: Connection,
    pub(crate) transport: T,
    pub(crate) device: DeviceState,
    pub(crate) store: Box<dyn StateStore>,
    pub(crate) config: ClientConfig,
    pub(crate) diag: Diagnostics,
    pub(crate) setup: Setup,
    setup_deadline: Option<Instant>,
    next_iq: u64,
    out: VecDeque<ClientEvent>,
    gathered: Gathered,
    transport_closed: bool,
    /// Why we asked the machine to close, when it was our doing.
    close_override: Option<(ClientClose, Action, ErrorCode)>,
    sign_out: Option<SignOutWait>,
    /// The answer a send request is waiting for (device list, prekeys, ack).
    pub(crate) reply_wait: Option<ReplyWait>,
    /// Device ids per user, for the life of this connection.
    pub(crate) device_cache: BTreeMap<String, Vec<u16>>,
    /// Members per group JID, until the server says a group changed.
    pub(crate) group_cache: BTreeMap<String, Vec<String>>,
    /// Ten-bit counter in the next message id.
    pub(crate) otid_counter: u32,
    /// Content-free outline of why the last send stopped at the key fetch; empty otherwise.
    pub(crate) last_send_detail: Vec<String>,
    /// Unreadable messages we asked for again.
    asked: Attempts,
    /// Requests for our own messages we answered.
    pub(crate) answered: Attempts,
    pub(crate) resending: bool,
    /// The disappearing setting of the send in progress; see [`Client::timed`].
    pub(crate) timer: Option<crate::outgoing::Disappearing>,
    /// See [`Client::mark_next_forwarded`].
    pub(crate) forwarded: bool,
    /// See [`Client::quote_next`].
    pub(crate) quoted: Option<(String, String)>,
    /// See [`Client::name_next`].
    pub(crate) named: Option<u64>,
}

/// Messages that were read since the state was last stored for them.
#[derive(Default)]
struct Gathered {
    messages: usize,
    /// How many events waited to be told before them.
    before: usize,
    /// Whether reading them changed the state.
    dirty: bool,
    /// Their answers, which leave only once the state is stored.
    replies: Vec<Node>,
}

/// A device-removal request in flight.
struct SignOutWait {
    id: String,
    answer: Option<IqOutcome>,
}

impl<T: Transport> fmt::Debug for Client<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("diagnostics", &self.diag)
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Client<E2eeWebSocket> {
    /// Dials the real endpoint and starts the handshake.
    pub fn connect_websocket(
        device: DeviceState,
        store: Box<dyn StateStore>,
        cat: &str,
        config: ClientConfig,
    ) -> Result<Self, ClientError> {
        let mut socket = E2eeWebSocket::connect(E2EE_WEBSOCKET_URL, &config.user_agent)
            .map_err(ClientError::Transport)?;
        socket.wake_with(config.waker.clone());
        Self::connect(device, store, cat, socket, config)
    }
}

impl<T: Transport> Client<T> {
    /// Starts a connection over `transport`: queues the connection header
    /// and client hello and sends them. Drive it with [`Self::pump`].
    ///
    /// `cat` is the current crypto auth token. The certificate check is the
    /// real XEdDSA one.
    pub fn connect(
        device: DeviceState,
        store: Box<dyn StateStore>,
        cat: &str,
        transport: T,
        config: ClientConfig,
    ) -> Result<Self, ClientError> {
        let conn = Self::new_connection(&device, cat, &config, Box::new(XeddsaCertVerifier))?;
        Ok(Self::start(conn, device, store, transport, config))
    }

    /// Like [`Self::connect`] but trusting `root` instead of the pinned
    /// root key. Tests only.
    #[cfg(test)]
    pub(crate) fn connect_with_root(
        device: DeviceState,
        store: Box<dyn StateStore>,
        cat: &str,
        transport: T,
        config: ClientConfig,
        root: [u8; 32],
    ) -> Result<Self, ClientError> {
        let conn = Self::new_connection(&device, cat, &config, Box::new(XeddsaCertVerifier))?
            .with_root(root);
        Ok(Self::start(conn, device, store, transport, config))
    }

    fn new_connection(
        device: &DeviceState,
        cat: &str,
        config: &ClientConfig,
        verifier: Box<dyn CertVerifier + Send>,
    ) -> Result<Connection, ClientError> {
        let device_id = match (device.status(), device.wa_device_id()) {
            (RegistrationStatus::Registered, Some(id)) => id,
            _ => return Err(ClientError::NotRegistered),
        };
        let payload = ClientPayload::new(
            device.account_id(),
            u32::from(device_id),
            cat.as_bytes().to_vec(),
            config.user_agent.clone(),
        );
        Ok(Connection::new(
            config.connection.clone(),
            device.noise_key_pair(),
            KeyPair::generate(&mut OsRng),
            &payload,
            verifier,
            Instant::now(),
            unix_now(),
        ))
    }

    /// Builds the client around an existing connection machine. Tests use
    /// this to inject a test root key.
    pub(crate) fn start(
        conn: Connection,
        device: DeviceState,
        store: Box<dyn StateStore>,
        transport: T,
        config: ClientConfig,
    ) -> Self {
        let mut diag = Diagnostics::default();
        diag.set_phase(Phase::Handshaking);
        diag.connects += 1;
        let mut out = VecDeque::from([ClientEvent::Phase(Phase::Handshaking)]);
        out.extend(receive::unsaved_events(&device));
        let mut client = Self {
            conn,
            transport,
            device,
            store,
            config,
            diag,
            setup: Setup::NotStarted,
            setup_deadline: None,
            next_iq: 0,
            out,
            gathered: Gathered::default(),
            transport_closed: false,
            close_override: None,
            sign_out: None,
            reply_wait: None,
            device_cache: BTreeMap::new(),
            group_cache: BTreeMap::new(),
            otid_counter: OsRng.next_u32() & 0x3ff,
            last_send_detail: Vec::new(),
            asked: Attempts::default(),
            answered: Attempts::default(),
            resending: false,
            timer: None,
            forwarded: false,
            quoted: None,
            named: None,
        };
        client.settle();
        client
    }

    pub fn diagnostics(&self) -> &Diagnostics {
        &self.diag
    }

    pub fn phase(&self) -> Phase {
        self.diag.phase()
    }

    pub fn is_online(&self) -> bool {
        self.diag.phase() == Phase::Online
    }

    /// The device state, for inspection. It is persisted after every change
    /// that matters; do not mutate it from outside.
    pub fn device(&self) -> &DeviceState {
        &self.device
    }

    /// The owner has saved every message returned so far. Until it says so they are kept with the device's
    /// state and told again by the next connection, so the owner must take a message twice. This is written
    /// with the next change: a crash before that only tells the last ones again.
    pub fn saved(&mut self) {
        // One that arrived meanwhile and was not returned yet is not saved.
        if !self.out.iter().any(|event| matches!(event, ClientEvent::Message(_))) {
            self.device.forget_unsaved();
        }
    }

    /// Runs one step: waits up to `wait` for a websocket message, feeds the
    /// machine, fires due timers, and returns what happened. Messages that
    /// are already waiting behind the first one are taken with it.
    pub fn pump(&mut self, wait: Duration) -> Vec<ClientEvent> {
        self.step(wait);
        self.out.drain(..).collect()
    }

    pub(crate) fn step(&mut self, wait: Duration) {
        // A sent message that disappeared is no longer kept for "send again".
        if self.device.forget_expired_sent(crate::outgoing::unix_millis()) && self.persist().is_err() {
            self.storage_failed();
        }
        if self.diag.phase() != Phase::Closed {
            let now = Instant::now();
            let until_timer = self
                .conn
                .poll_timeout()
                .map_or(wait, |at| at.saturating_duration_since(now));
            let mut timeout = wait.min(until_timer).max(Duration::from_millis(1));
            loop {
                match self.transport.recv(timeout) {
                    Ok(Some(bytes)) => {
                        // A rejected message is also queued as a `Closed` event.
                        let _ = self.conn.receive(&bytes, Instant::now());
                        self.work();
                    }
                    Ok(None) => break,
                    Err(TransportError::Closed { code }) => {
                        self.conn.transport_closed(code);
                        break;
                    }
                    Err(_) => {
                        self.diag.fail(ErrorCode::new(ErrorKind::Transport));
                        self.conn.transport_closed(None);
                        break;
                    }
                }
                if !(1..GATHER_MESSAGES).contains(&self.gathered.messages)
                    || self.diag.phase() == Phase::Closed
                    || now.elapsed() >= wait + GATHER_TIME
                {
                    break;
                }
                timeout = Duration::ZERO;
            }
            let now = Instant::now();
            self.conn.handle_timeout(now);
            self.check_setup_deadline(now);
        }
        self.settle();
    }

    /// Pumps until `on_event` breaks or the connection closes. Every event
    /// is passed to `on_event`, including the final `Closed`.
    pub fn run(&mut self, mut on_event: impl FnMut(ClientEvent) -> ControlFlow<()>) {
        loop {
            let events = self.pump(self.config.poll_interval);
            let closed = self.diag.phase() == Phase::Closed;
            for event in events {
                if on_event(event).is_break() {
                    return;
                }
            }
            if closed {
                return;
            }
        }
    }

    /// Pumps until the client is online, or closed, or `timeout` passes.
    /// Returns the events seen on the way.
    pub fn wait_online(&mut self, timeout: Duration) -> (bool, Vec<ClientEvent>) {
        let deadline = Instant::now() + timeout;
        let mut seen = Vec::new();
        while self.diag.phase() != Phase::Online
            && self.diag.phase() != Phase::Closed
            && Instant::now() < deadline
        {
            seen.extend(self.pump(self.config.poll_interval));
        }
        (self.is_online(), seen)
    }

    /// Ends the connection on our side.
    pub fn close(&mut self) -> Vec<ClientEvent> {
        self.close_with(
            ClientClose::Requested,
            Action::Stop,
            ErrorCode::new(ErrorKind::Transport),
        );
        self.out.drain(..).collect()
    }

    // --- internals -------------------------------------------------------

    pub(crate) fn emit(&mut self, event: ClientEvent) {
        self.out.push_back(event);
    }

    fn set_phase(&mut self, phase: Phase) {
        if self.diag.phase() != phase {
            self.diag.set_phase(phase);
            self.emit(ClientEvent::Phase(phase));
        }
    }

    pub(crate) fn next_id(&mut self) -> String {
        self.next_iq += 1;
        format!("e2ee-{}", self.next_iq)
    }

    pub(crate) fn send(&mut self, node: &Node) -> Result<(), SendError> {
        self.conn.send_node(node)
    }

    /// Sends queued bytes and handles machine events until quiet, and answers
    /// the messages that were read.
    pub(crate) fn settle(&mut self) {
        self.work();
        if self.answer_gathered() {
            self.work();
        }
    }

    /// Stores the state, then answers the messages it was stored for.
    fn answer_gathered(&mut self) -> bool {
        let gathered = std::mem::take(&mut self.gathered);
        if gathered.messages == 0 {
            return false;
        }
        // Durable before the server is told they were received.
        if gathered.dirty && self.persist().is_err() {
            // The server sends these again. Earlier ones were answered, so they are still told.
            let later = self.out.split_off(gathered.before.min(self.out.len()));
            self.out.extend(later.into_iter().filter(|event| !matches!(event, ClientEvent::Message(_))));
            self.storage_failed();
            return false;
        }
        for reply in gathered.replies {
            let is_ack = reply.tag == "ack";
            let is_retry = reply.attr_string("type").as_deref() == Some("retry");
            if self.send(&reply).is_ok() {
                if is_ack {
                    self.diag.acks_sent += 1;
                } else if is_retry {
                    self.diag.retries_asked += 1;
                } else {
                    self.diag.receipts_sent += 1;
                }
            }
        }
        true
    }

    fn work(&mut self) {
        loop {
            self.flush();
            let mut any = false;
            while let Some(event) = self.conn.poll_event() {
                any = true;
                self.on_event(event);
            }
            if !any {
                break;
            }
        }
    }

    fn flush(&mut self) {
        if self.transport_closed {
            return;
        }
        while let Some(message) = self.conn.poll_transmit() {
            if let Err(error) = self.transport.send(message) {
                self.diag.fail(ErrorCode::new(ErrorKind::Transport));
                let code = match error {
                    TransportError::Closed { code } => code,
                    _ => None,
                };
                self.conn.transport_closed(code);
                break;
            }
        }
    }

    fn on_event(&mut self, event: Event) {
        match event {
            Event::Handshaken => self.set_phase(Phase::Authenticating),
            Event::Connected(_) => {
                self.set_phase(Phase::SettingUp);
                self.begin_setup();
            }
            Event::Node(node) => self.on_node(node),
            Event::KeepAliveTimeout { error_count } => {
                self.diag.keepalive_misses = error_count;
                self.emit(ClientEvent::KeepAliveTimeout { error_count });
            }
            Event::KeepAliveRestored => {
                self.diag.keepalive_misses = 0;
                self.emit(ClientEvent::KeepAliveRestored);
            }
            Event::Closed(reason) => {
                if let (CloseReason::Local, Some((why, action, code))) =
                    (&reason, self.close_override.take())
                {
                    self.finish_close(why, action, code);
                } else {
                    let action = reason.action();
                    let code = ErrorCode::from_close(&reason);
                    self.finish_close(ClientClose::Connection(reason), action, code);
                }
            }
        }
    }

    /// Closes the machine and reports `reason` instead of the machine's own
    /// "closed locally".
    pub(crate) fn close_with(&mut self, reason: ClientClose, action: Action, code: ErrorCode) {
        if self.diag.phase() == Phase::Closed {
            return;
        }
        self.close_override = Some((reason, action, code));
        self.conn.close();
        self.settle();
    }

    pub(crate) fn finish_close(&mut self, reason: ClientClose, action: Action, code: ErrorCode) {
        if self.diag.phase() == Phase::Closed {
            return;
        }
        if !matches!(reason, ClientClose::Requested | ClientClose::SignedOut) {
            self.diag.fail(code);
        }
        self.diag.set_phase(Phase::Closed);
        self.emit(ClientEvent::Phase(Phase::Closed));
        if !self.transport_closed {
            self.transport_closed = true;
            self.transport.close();
        }
        self.emit(ClientEvent::Closed {
            reason,
            action,
            code,
        });
    }

    /// Closes after a storage failure: nothing more is safe to process.
    pub(crate) fn storage_failed(&mut self) {
        self.emit(ClientEvent::StorageFailed);
        self.close_with(
            ClientClose::Storage,
            Action::Stop,
            ErrorCode::new(ErrorKind::Storage),
        );
    }

    pub(crate) fn persist(&mut self) -> Result<(), StoreError> {
        persist(&self.device, &mut *self.store)
    }

    fn check_setup_deadline(&mut self, now: Instant) {
        if let Some(deadline) = self.setup_deadline
            && now >= deadline
            && !matches!(self.setup, Setup::Done | Setup::NotStarted)
        {
            self.setup_deadline = None;
            self.close_with(
                ClientClose::SetupTimeout,
                Action::Reconnect,
                ErrorCode::new(ErrorKind::Timeout),
            );
        }
    }

    // --- connect-time setup ----------------------------------------------

    fn begin_setup(&mut self) {
        let id = self.next_id();
        let query = prekeys::count_query(&id);
        self.setup = Setup::AwaitingCount { id };
        self.arm_setup_deadline();
        if self.send(&query).is_err() {
            self.conn.close();
        }
    }

    fn arm_setup_deadline(&mut self) {
        self.setup_deadline = Some(Instant::now() + self.config.setup_timeout);
    }

    /// Whether `node` answers the pending setup IQ; if so it was consumed.
    pub(crate) fn on_setup_reply(&mut self, node: &Node) -> bool {
        let pending = match &self.setup {
            Setup::AwaitingCount { id }
            | Setup::AwaitingUpload { id, .. }
            | Setup::AwaitingPresence { id } => id.clone(),
            _ => return false,
        };
        if node.tag != "iq" || node.attr_string("id").as_deref() != Some(pending.as_str()) {
            return false;
        }
        match std::mem::replace(&mut self.setup, Setup::NotStarted) {
            Setup::AwaitingCount { .. } => match prekeys::parse_count_reply(node) {
                Some(count) if count >= MIN_SERVER_PREKEYS => self.announce_presence(),
                Some(_) => self.upload_prekeys(),
                None => {
                    // An error answer to the count query: carry on without
                    // topping up; the next connect asks again.
                    self.diag.fail(ErrorCode::new(ErrorKind::PrekeyUpload));
                    self.announce_presence();
                }
            },
            Setup::AwaitingUpload { up_to, count, .. } => {
                match prekeys::iq_outcome(node) {
                    Some(IqOutcome::Result) => {
                        self.device.mark_prekeys_uploaded(up_to);
                        if self.persist().is_err() {
                            self.storage_failed();
                            return true;
                        }
                        self.diag.prekeys_uploaded += count;
                        self.emit(ClientEvent::PrekeysUploaded { count });
                    }
                    other => {
                        let code = match other {
                            Some(IqOutcome::Error { code }) => code,
                            _ => None,
                        };
                        self.diag.fail(ErrorCode {
                            kind: ErrorKind::PrekeyUpload,
                            detail: code,
                        });
                        self.emit(ClientEvent::PrekeyUploadFailed { code });
                    }
                }
                self.announce_presence();
            }
            Setup::AwaitingPresence { .. } => {
                // Presence errors are not fatal; messages still flow.
                self.setup = Setup::Done;
                self.setup_deadline = None;
                self.set_phase(Phase::Online);
                self.emit(ClientEvent::Ready);
            }
            _ => {}
        }
        true
    }

    fn upload_prekeys(&mut self) {
        if self.device.pending_prekeys(1).is_empty() {
            self.device.generate_prekeys(TOP_UP_PREKEYS, &mut OsRng);
        }
        let limit = if self.device.none_uploaded() {
            INITIAL_PREKEYS
        } else {
            TOP_UP_PREKEYS
        } as usize;
        // The keys must be durable before the server can hand out their
        // public halves.
        if self.persist().is_err() {
            self.storage_failed();
            return;
        }
        let id = self.next_id();
        let (node, up_to, count) = {
            let batch = self.device.pending_prekeys(limit);
            let up_to = batch.last().map_or(0, |(id, _)| *id);
            let count = batch.len() as u32;
            (prekeys::upload_request(&id, &self.device, &batch), up_to, count)
        };
        self.setup = Setup::AwaitingUpload { id, up_to, count };
        self.arm_setup_deadline();
        if self.send(&node).is_err() {
            self.conn.close();
        }
    }

    fn announce_presence(&mut self) {
        let id = self.next_id();
        let node = prekeys::presence_request(&id, self.config.activity);
        self.setup = Setup::AwaitingPresence { id };
        self.arm_setup_deadline();
        if self.send(&node).is_err() {
            self.conn.close();
        }
    }

    /// Handles a node the machine passed up.
    fn on_node(&mut self, node: Node) {
        if self.on_setup_reply(&node)
            || self.on_sign_out_reply(&node)
            || self.reply_wait.as_mut().is_some_and(|wait| wait.offer(&node))
        {
            return;
        }
        self.on_other_node(node);
    }

    fn on_sign_out_reply(&mut self, node: &Node) -> bool {
        let Some(wait) = self.sign_out.as_mut() else {
            return false;
        };
        if node.tag != "iq" || node.attr_string("id").as_deref() != Some(wait.id.as_str()) {
            return false;
        }
        wait.answer = prekeys::iq_outcome(node);
        true
    }

    fn on_other_node(&mut self, node: Node) {
        if matches!(node.tag.as_str(), "receipt" | "chatstate")
            && let Some(event) = crate::activity::incoming(&node,self.device.account_id()) {
            self.emit(event);
        }
        match node.tag.as_str() {
            "message" => self.on_message(&node),
            "ib" => self.on_ib(&node),
            // Every receipt, notification and call is acknowledged, whatever it says: one left
            // unanswered ends the stream after about five minutes.
            "receipt" | "notification" | "call" => {
                if let Some(event) = receive::call_signal(&node, self.device.account_id()) {
                    self.emit(event);
                }
                if let Some(notice) = crate::call_notice::decode(&node, self.device.account_id()) {
                    self.emit(ClientEvent::CallNotice(Box::new(notice)));
                }
                if node.tag == "notification" && !self.forget_recipients(&node) {
                    return;
                }
                // Only read for a line: whatever it says, what follows is the same.
                if let Some(notice) = crate::group_notice::decode(&node) {
                    self.emit(ClientEvent::Group(Box::new(notice)));
                }
                if node.tag == "receipt"
                    && node.attr_string("type").as_deref() == Some("retry")
                    && !self.on_retry_request(&node)
                {
                    return;
                }
                if let Some(ack) = receive::stanza_ack(&node) {
                    let _ = self.send(&ack);
                }
            }
            // Acks to our own requests and presence need no answer.
            _ => {}
        }
    }

    /// A notice from a group or about someone's devices makes what we cached
    /// about them old. The next send asks again. A group notice may be a removal,
    /// whatever it says, so it also costs our sender key there. False when that
    /// could not be stored: the notice then stays unanswered.
    fn forget_recipients(&mut self, node: &Node) -> bool {
        let Some(from) = node.attr_jid("from") else { return true };
        if from.server == GROUP_SERVER {
            return self.group_changed(&from.to_non_device().to_string());
        }
        if matches!(node.attr_string("type").as_deref(), Some("devices" | "fbid:devices" | "account_sync")) {
            self.device_cache.remove(&from.user);
        }
        true
    }

    /// `<ib>` brackets the backlog queued while we were offline.
    fn on_ib(&mut self, node: &Node) {
        let count = |child: &Node| child.attr_string("count").and_then(|c| c.parse().ok());
        if let Some(preview) = node.child("offline_preview") {
            self.emit(ClientEvent::Offline(OfflineStage::Preview {
                count: count(preview),
            }));
        }
        if let Some(done) = node.child("offline") {
            self.emit(ClientEvent::Offline(OfflineStage::Complete {
                count: count(done),
            }));
        }
    }

    /// Decrypts a `<message>`. [`Self::answer_gathered`] stores the result and answers it.
    fn on_message(&mut self, node: &Node) {
        self.diag.stanzas_received += 1;
        let processed =
            receive::process_message(&mut self.device, node, self.config.activity, &mut self.asked, &mut OsRng);
        if self.gathered.messages == 0 {
            self.gathered.before = self.out.len();
        }
        self.gathered.messages += 1;
        self.gathered.dirty |= processed.dirty;
        self.gathered.replies.extend(processed.replies);
        if processed.duplicate {
            self.diag.duplicates += 1;
        }
        for event in processed.events {
            match &event {
                ClientEvent::Message(_) => self.diag.messages_delivered += 1,
                ClientEvent::DecryptFailed(failure) => {
                    self.diag.decrypt_failures += 1;
                    self.diag
                        .fail(ErrorCode::with_detail(ErrorKind::Decrypt, failure.kind.code()));
                }
                _ => {}
            }
            self.emit(event);
        }
    }
}

impl<T: Transport> Client<T> {
    /// Removes this device from the account, for an explicit user sign-out.
    ///
    /// Sends the removal IQ and waits up to `timeout` for the answer. On
    /// success the stored state is erased, the in-memory secrets are
    /// replaced, and the connection is closed
    /// ([`ClientClose::SignedOut`]). Otherwise nothing is erased and the
    /// connection stays as it was: a refusal leaves the device registered,
    /// and after a timeout it is unknown whether the server acted.
    ///
    /// Messages that arrive while waiting are processed as usual; their
    /// events are returned by the next [`Self::pump`].
    pub fn sign_out(&mut self, timeout: Duration) -> Result<(), ClientError> {
        let (true, Some(device_id)) = (self.is_online(), self.device.wa_device_id()) else {
            return Err(ClientError::NotOnline);
        };
        let id = self.next_id();
        let request =
            prekeys::remove_device_request(&id, device_id, self.device.identity_public().raw());
        self.sign_out = Some(SignOutWait { id, answer: None });
        if let Err(error) = self.send(&request) {
            self.sign_out = None;
            return Err(ClientError::Send(error));
        }
        let deadline = Instant::now() + timeout;
        let answer = loop {
            self.step(self.config.poll_interval);
            if let Some(answer) = self.sign_out.as_ref().and_then(|wait| wait.answer) {
                break Some(answer);
            }
            if self.diag.phase() == Phase::Closed {
                self.sign_out = None;
                return Err(ClientError::Closed);
            }
            if Instant::now() >= deadline {
                break None;
            }
        };
        self.sign_out = None;
        match answer {
            None => {
                self.diag.fail(ErrorCode::new(ErrorKind::SignOut));
                Err(ClientError::SignOutTimedOut)
            }
            Some(IqOutcome::Error { code }) => {
                self.diag.fail(ErrorCode {
                    kind: ErrorKind::SignOut,
                    detail: code,
                });
                Err(ClientError::SignOutRefused { code })
            }
            Some(IqOutcome::Result) => {
                let erased = self.store.clear();
                // The device is gone from the account; drop its secrets even
                // if the erase failed, and say so.
                self.device = DeviceState::generate(self.device.account_id(), &mut OsRng);
                self.close_with(
                    ClientClose::SignedOut,
                    Action::StopLoggedOut,
                    ErrorCode::new(ErrorKind::SignOut),
                );
                erased.map_err(ClientError::Storage)
            }
        }
    }
}

/// Erases the stored state of a device the server no longer knows (connect
/// failure 415, or `<stream:error>` 401 `device_removed`): the caller then
/// registers again, at most once.
pub fn discard_device_state(store: &mut dyn StateStore) -> Result<(), StoreError> {
    store.clear()
}

impl From<CloseReason> for ClientClose {
    fn from(reason: CloseReason) -> Self {
        Self::Connection(reason)
    }
}
