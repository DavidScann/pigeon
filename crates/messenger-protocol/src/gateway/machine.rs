//! Sans-I/O gateway connection state. A websocket driver feeds it whole
//! binary messages and clock readings, sends whatever it queues, and reacts
//! to its events. It owns no socket, thread or timer.
//!
//! Stream behaviour, as learned from the protocol reference (see
//! `docs/web-session-connector.md`):
//!
//! - Stream numbers count up from 0 on each connection. After 65535 the
//!   counter wraps and skips numbers still in use.
//! - A one-off request sends an establish frame with parameters `{}` and a
//!   data frame (ack number 0) in the same websocket message. The server
//!   answers with an establish reply such as `{"code":200}`, an ack for
//!   number 0 and one data frame holding the response. The client acks that
//!   data frame if asked and then sends end of data. A one-off sent without a
//!   reply expected clears the ack-request bit and waits only for the
//!   establish reply.
//! - A persistent stream sends an establish frame with an empty body,
//!   optionally followed by a first data frame. For Facebook web sessions the
//!   client opens one per sync database. The first data frame is that
//!   database's sync request, and the server then pushes LightSpeed updates
//!   on the stream. The client numbers its own data frames from 0 to 32767
//!   and wraps.
//! - The client pings every 10 s. If no ping or pong arrives for 30 s the
//!   connection is dead. A received ping is answered with a pong.
//! - Establish replies and acks are expected within 5 s, and a one-off
//!   response within 30 s.
//! - Data for an unknown stream is still acked when the server asks.
//!
//! Local policies, not taken from the reference: a deauth frame ends the
//! connection (the reference does so only on its HTTP transport); persistent
//! data is acked only when the caller confirms it handled the payload; message
//! size, frame count and open streams are capped; and a finished one-off
//! stream releases its number after 30 s even if the server never closes it.

use super::{
    connect::{Disposition, classify_close},
    frame::{
        DataFrame, DrainReason, EndOfDataReason, Frame, FrameDecoder, FrameError, FramePayload,
        FrameType, MAX_ACK_ID, StreamId,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    time::{Duration, Instant},
};

/// One-off requests always use ack number 0 for their single data frame.
const ONE_OFF_ACK_ID: u16 = 0;

#[derive(Clone, Debug)]
pub struct GatewayConfig {
    pub ping_interval: Duration,
    pub pong_timeout: Duration,
    pub ack_timeout: Duration,
    pub response_timeout: Duration,
    /// Largest websocket message accepted from the server.
    pub max_message_bytes: usize,
    /// Most frames processed from one websocket message.
    pub max_frames_per_message: usize,
    /// Most streams tracked at once, lingering ones included.
    pub max_open_streams: usize,
}

impl Default for GatewayConfig {
    fn default() -> Self {
        Self {
            ping_interval: Duration::from_secs(10),
            pong_timeout: Duration::from_secs(30),
            ack_timeout: Duration::from_secs(5),
            response_timeout: Duration::from_secs(30),
            max_message_bytes: 32 * 1024 * 1024,
            max_frames_per_message: 4096,
            max_open_streams: 1024,
        }
    }
}

/// Whether a one-off request expects a response payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OneOffMode {
    /// Ask for an ack and wait for one data frame back.
    AwaitResponse,
    /// Do not ask for an ack; finish once the stream is established.
    NoReply,
}

/// Why a single stream failed. The connection itself may still be usable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamError {
    EstablishTimeout,
    /// The establish reply lacked a numeric `code` of 200.
    EstablishRejected {
        code: Option<i64>,
    },
    AckTimeout,
    ResponseTimeout,
    ClosedByServer {
        reason: EndOfDataReason,
    },
    ConnectionLost,
}

/// Why the whole connection ended. The driver should close the socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FatalError {
    KeepaliveTimeout,
    Deauthorized,
    TransportClosed { code: Option<u16> },
}

impl FatalError {
    pub fn disposition(self) -> Disposition {
        match self {
            Self::KeepaliveTimeout => Disposition::Retry,
            Self::Deauthorized => Disposition::Permanent,
            Self::TransportClosed { code } => classify_close(code),
        }
    }
}

/// Frames the machine ignored. Useful for logs; no action is needed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnostic {
    UnknownStream {
        stream: StreamId,
        frame_type: FrameType,
    },
    UnexpectedAck {
        stream: StreamId,
        ack_id: u16,
    },
    DuplicateEstablish {
        stream: StreamId,
    },
    ExtraResponse {
        stream: StreamId,
    },
    DataAfterClose {
        stream: StreamId,
    },
    UnsupportedFrame {
        type_byte: u8,
        bytes: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// A persistent stream's establish reply was accepted.
    Established {
        stream: StreamId,
    },
    /// The server acked a client data frame on a persistent stream.
    Acked {
        stream: StreamId,
        ack_id: u16,
    },
    /// No ack arrived in time. The persistent stream stays open.
    AckTimedOut {
        stream: StreamId,
        ack_id: u16,
    },
    /// A one-off request's response payload.
    Response {
        stream: StreamId,
        payload: FramePayload,
    },
    /// A no-reply one-off was accepted by the server.
    Delivered {
        stream: StreamId,
    },
    /// A push on a persistent stream. When `ack_id` is set, call
    /// [`GatewayMachine::acknowledge`] after handling the payload.
    Data {
        stream: StreamId,
        payload: FramePayload,
        ack_id: Option<u16>,
    },
    /// The server ended an established persistent stream.
    Closed {
        stream: StreamId,
        reason: EndOfDataReason,
    },
    Failed {
        stream: StreamId,
        error: StreamError,
    },
    /// The server will close this connection soon; reconnect when convenient.
    Drain {
        reason: DrainReason,
    },
    Fatal(FatalError),
    Diagnostic(Diagnostic),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatewayError {
    /// The connection has failed; build a new machine for the next socket.
    Closed,
    TooManyStreams,
    StreamIdsExhausted,
    UnknownStream {
        stream: StreamId,
    },
    NotPersistent {
        stream: StreamId,
    },
    StreamClosing {
        stream: StreamId,
    },
    AckIdsExhausted {
        stream: StreamId,
    },
    /// The server did not ask for this ack, or it was already sent.
    AckNotOwed {
        stream: StreamId,
        ack_id: u16,
    },
    Frame(FrameError),
}

impl fmt::Display for GatewayError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "gateway operation refused: {self:?}")
    }
}
impl std::error::Error for GatewayError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReceiveError {
    Closed,
    MessageTooLarge {
        bytes: usize,
    },
    /// Frames before the limit were applied; the rest were dropped.
    TooManyFrames,
    /// Frames before the bad one were applied; the rest were dropped.
    Frame(FrameError),
}

impl fmt::Display for ReceiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "gateway message rejected: {self:?}")
    }
}
impl std::error::Error for ReceiveError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Open,
    Failed(FatalError),
}

/// Hands out stream numbers, wrapping at the end and skipping busy ones.
#[derive(Clone, Debug, Default)]
pub struct StreamIdAllocator {
    next: u16,
}

impl StreamIdAllocator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Start from a given number; used to exercise wrapping.
    pub fn starting_at(next: u16) -> Self {
        Self { next }
    }

    pub fn allocate(&mut self, in_use: impl Fn(StreamId) -> bool) -> Option<StreamId> {
        for _ in 0..=u16::MAX as u32 {
            let candidate = StreamId(self.next);
            self.next = self.next.wrapping_add(1);
            if !in_use(candidate) {
                return Some(candidate);
            }
        }
        None
    }
}

struct OneOff {
    mode: OneOffMode,
    opened_at: Instant,
    established_at: Option<Instant>,
    acked_at: Option<Instant>,
    response: Option<FramePayload>,
    /// Set once the result is reported; the entry then only holds the number.
    finished_at: Option<Instant>,
}

struct Persistent {
    opened_at: Instant,
    established_at: Option<Instant>,
    next_ack_id: u16,
    /// Client data frames awaiting an ack, by ack number, with send time.
    awaiting_ack: BTreeMap<u16, Instant>,
    /// Server data frames the caller still has to acknowledge.
    owed_acks: BTreeSet<u16>,
    closing_since: Option<Instant>,
}

enum StreamState {
    OneOff(OneOff),
    Persistent(Persistent),
}

enum Expiry {
    Fail(StreamError),
    AckTimeout(u16),
    Release,
}

/// The connection state machine. Create one per websocket connection.
pub struct GatewayMachine {
    config: GatewayConfig,
    status: Status,
    ids: StreamIdAllocator,
    streams: BTreeMap<StreamId, StreamState>,
    next_ping_at: Instant,
    keepalive_deadline: Instant,
    drain: Option<DrainReason>,
    batch: Vec<u8>,
    outgoing: VecDeque<Vec<u8>>,
    events: VecDeque<Event>,
}

impl fmt::Debug for GatewayMachine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayMachine")
            .field("status", &self.status)
            .field("streams", &self.streams.len())
            .field("outgoing", &self.outgoing.len())
            .field("events", &self.events.len())
            .finish()
    }
}

impl GatewayMachine {
    /// `now` is when the websocket finished opening.
    pub fn new(config: GatewayConfig, now: Instant) -> Self {
        Self {
            next_ping_at: now + config.ping_interval,
            keepalive_deadline: now + config.pong_timeout,
            config,
            status: Status::Open,
            ids: StreamIdAllocator::new(),
            streams: BTreeMap::new(),
            drain: None,
            batch: Vec::new(),
            outgoing: VecDeque::new(),
            events: VecDeque::new(),
        }
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn drain_reason(&self) -> Option<DrainReason> {
        self.drain
    }

    /// Streams currently tracked, including finished ones awaiting release.
    pub fn tracked_streams(&self) -> usize {
        self.streams.len()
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
        if self.status != Status::Open {
            return None;
        }
        let streams = self
            .streams
            .values()
            .filter_map(|state| self.expiry(state).map(|(at, _)| at));
        streams
            .chain([self.next_ping_at, self.keepalive_deadline])
            .min()
    }

    /// Open a one-off stream carrying one LightSpeed request envelope.
    pub fn open_one_off(
        &mut self,
        payload: &[u8],
        mode: OneOffMode,
        now: Instant,
    ) -> Result<StreamId, GatewayError> {
        let stream = self.allocate()?;
        let frames = [
            Frame::EstablishStream {
                stream,
                parameters: FramePayload::from(&b"{}"[..]),
            },
            data_frame(
                stream,
                ONE_OFF_ACK_ID,
                mode == OneOffMode::AwaitResponse,
                payload,
            ),
        ];
        self.send_message(&frames)?;
        let state = OneOff {
            mode,
            opened_at: now,
            established_at: None,
            acked_at: None,
            response: None,
            finished_at: None,
        };
        self.streams.insert(stream, StreamState::OneOff(state));
        Ok(stream)
    }

    /// Open a persistent stream. Sync-database streams use empty `parameters`
    /// and the database sync request as `first_payload`. Returns the stream
    /// and, if a first payload was sent, its ack number.
    pub fn open_persistent(
        &mut self,
        parameters: &[u8],
        first_payload: Option<&[u8]>,
        now: Instant,
    ) -> Result<(StreamId, Option<u16>), GatewayError> {
        let stream = self.allocate()?;
        let mut state = Persistent {
            opened_at: now,
            established_at: None,
            next_ack_id: 0,
            awaiting_ack: BTreeMap::new(),
            owed_acks: BTreeSet::new(),
            closing_since: None,
        };
        let mut frames = vec![Frame::EstablishStream {
            stream,
            parameters: FramePayload::from(parameters),
        }];
        let mut first_ack = None;
        if let Some(payload) = first_payload {
            let ack_id = state.next_ack_id;
            state.next_ack_id += 1;
            frames.push(data_frame(stream, ack_id, true, payload));
            first_ack = Some(ack_id);
        }
        self.send_message(&frames)?;
        if let Some(ack_id) = first_ack {
            state.awaiting_ack.insert(ack_id, now);
        }
        self.streams.insert(stream, StreamState::Persistent(state));
        Ok((stream, first_ack))
    }

    /// Send a data frame on a persistent stream and track its ack.
    pub fn send(
        &mut self,
        stream: StreamId,
        payload: &[u8],
        now: Instant,
    ) -> Result<u16, GatewayError> {
        self.ensure_open()?;
        let state = self.persistent_mut(stream)?;
        if state.closing_since.is_some() {
            return Err(GatewayError::StreamClosing { stream });
        }
        let mut ack_id = None;
        let mut candidate = state.next_ack_id;
        for _ in 0..=MAX_ACK_ID {
            let next = if candidate == MAX_ACK_ID {
                0
            } else {
                candidate + 1
            };
            if !state.awaiting_ack.contains_key(&candidate) {
                ack_id = Some(candidate);
                state.next_ack_id = next;
                break;
            }
            candidate = next;
        }
        let ack_id = ack_id.ok_or(GatewayError::AckIdsExhausted { stream })?;
        self.send_message(&[data_frame(stream, ack_id, true, payload)])?;
        if let Ok(state) = self.persistent_mut(stream) {
            state.awaiting_ack.insert(ack_id, now);
        }
        Ok(ack_id)
    }

    /// Ack a persistent-stream push after the caller has handled it.
    pub fn acknowledge(&mut self, stream: StreamId, ack_id: u16) -> Result<(), GatewayError> {
        self.ensure_open()?;
        let state = self.persistent_mut(stream)?;
        if !state.owed_acks.remove(&ack_id) {
            return Err(GatewayError::AckNotOwed { stream, ack_id });
        }
        self.queue(&Frame::Ack { stream, ack_id });
        self.flush();
        Ok(())
    }

    /// End a stream from the client side. A one-off still in flight is
    /// abandoned without an event; a persistent stream stops delivering data.
    pub fn close_stream(&mut self, stream: StreamId, now: Instant) -> Result<(), GatewayError> {
        self.ensure_open()?;
        match self.streams.get_mut(&stream) {
            None => return Err(GatewayError::UnknownStream { stream }),
            Some(StreamState::OneOff(state)) if state.finished_at.is_some() => return Ok(()),
            Some(StreamState::OneOff(_)) => {
                self.streams.remove(&stream);
            }
            Some(StreamState::Persistent(state)) => {
                if state.closing_since.is_some() {
                    return Ok(());
                }
                state.closing_since = Some(now);
                state.awaiting_ack.clear();
                state.owed_acks.clear();
            }
        }
        self.queue(&Frame::EndOfData { stream });
        self.flush();
        Ok(())
    }

    /// Process one websocket binary message. Frames are applied in order. On
    /// error, frames before the bad one stay applied and the rest are dropped.
    pub fn receive_message(&mut self, message: &[u8], now: Instant) -> Result<(), ReceiveError> {
        if self.status != Status::Open {
            return Err(ReceiveError::Closed);
        }
        if message.len() > self.config.max_message_bytes {
            return Err(ReceiveError::MessageTooLarge {
                bytes: message.len(),
            });
        }
        let mut result = Ok(());
        for (index, frame) in FrameDecoder::new(message).enumerate() {
            if index >= self.config.max_frames_per_message {
                result = Err(ReceiveError::TooManyFrames);
                break;
            }
            match frame {
                Ok(frame) => self.handle_frame(frame, now),
                Err(error) => {
                    result = Err(ReceiveError::Frame(error));
                    break;
                }
            }
            if self.status != Status::Open {
                break;
            }
        }
        self.flush();
        result
    }

    /// Fire every timer due at `now`.
    pub fn handle_timeout(&mut self, now: Instant) {
        if self.status != Status::Open {
            return;
        }
        if now >= self.keepalive_deadline {
            self.fail(FatalError::KeepaliveTimeout);
            return;
        }
        if now >= self.next_ping_at {
            self.queue(&Frame::Ping);
            self.next_ping_at = now + self.config.ping_interval;
        }
        let ids: Vec<StreamId> = self.streams.keys().copied().collect();
        for stream in ids {
            while let Some((at, expiry)) = self
                .streams
                .get(&stream)
                .and_then(|state| self.expiry(state))
            {
                if at > now {
                    break;
                }
                self.expire(stream, expiry);
            }
        }
        self.flush();
    }

    /// Tell the machine the websocket closed. Returns whether to reconnect.
    pub fn transport_closed(&mut self, close_code: Option<u16>) -> Disposition {
        let error = FatalError::TransportClosed { code: close_code };
        if self.status == Status::Open {
            self.fail(error);
        }
        error.disposition()
    }

    fn handle_frame(&mut self, frame: Frame, now: Instant) {
        match frame {
            Frame::Ping => {
                self.keepalive_deadline = now + self.config.pong_timeout;
                self.queue(&Frame::Pong);
            }
            Frame::Pong => self.keepalive_deadline = now + self.config.pong_timeout,
            Frame::Drain { reason } => {
                self.drain = Some(reason);
                self.events.push_back(Event::Drain { reason });
            }
            Frame::Deauth => self.fail(FatalError::Deauthorized),
            Frame::EstablishStream { stream, parameters } => {
                self.on_establish(stream, &parameters, now)
            }
            Frame::Ack { stream, ack_id } => self.on_ack(stream, ack_id, now),
            Frame::Data(data) => self.on_data(data, now),
            Frame::EndOfData { stream } => self.on_end(stream, EndOfDataReason::Unknown),
            Frame::EndOfDataWithReason { stream, reason } => self.on_end(stream, reason),
            Frame::Unsupported(frame) => self.diagnose(Diagnostic::UnsupportedFrame {
                type_byte: frame.type_byte,
                bytes: frame.body.len() + 1,
            }),
        }
    }

    fn on_establish(&mut self, stream: StreamId, parameters: &[u8], now: Instant) {
        let Some(state) = self.streams.get_mut(&stream) else {
            return self.diagnose(Diagnostic::UnknownStream {
                stream,
                frame_type: FrameType::EstablishStream,
            });
        };
        let established_at = match state {
            StreamState::OneOff(s) => &mut s.established_at,
            StreamState::Persistent(s) => &mut s.established_at,
        };
        if established_at.is_some() {
            return self.diagnose(Diagnostic::DuplicateEstablish { stream });
        }
        match establish_status(parameters) {
            Ok(()) => *established_at = Some(now),
            Err(code) => {
                self.streams.remove(&stream);
                self.queue(&Frame::EndOfData { stream });
                self.events.push_back(Event::Failed {
                    stream,
                    error: StreamError::EstablishRejected { code },
                });
                return;
            }
        }
        match self.streams.get(&stream) {
            Some(StreamState::Persistent(_)) => {
                self.events.push_back(Event::Established { stream })
            }
            _ => self.settle_one_off(stream, now),
        }
    }

    fn on_ack(&mut self, stream: StreamId, ack_id: u16, now: Instant) {
        let accepted = match self.streams.get_mut(&stream) {
            None => {
                return self.diagnose(Diagnostic::UnknownStream {
                    stream,
                    frame_type: FrameType::Ack,
                });
            }
            Some(StreamState::OneOff(state)) => {
                let fresh = ack_id == ONE_OFF_ACK_ID
                    && state.acked_at.is_none()
                    && state.finished_at.is_none();
                if fresh {
                    state.acked_at = Some(now);
                }
                fresh
            }
            Some(StreamState::Persistent(state)) => state.awaiting_ack.remove(&ack_id).is_some(),
        };
        if !accepted {
            return self.diagnose(Diagnostic::UnexpectedAck { stream, ack_id });
        }
        match self.streams.get(&stream) {
            Some(StreamState::Persistent(_)) => {
                self.events.push_back(Event::Acked { stream, ack_id })
            }
            _ => self.settle_one_off(stream, now),
        }
    }

    fn on_data(&mut self, data: DataFrame, now: Instant) {
        enum Route {
            Unknown,
            OneOff,
            Persistent,
            Closing,
        }
        let stream = data.stream;
        let ack = data.requires_ack.then_some(data.ack_id);
        let route = match self.streams.get(&stream) {
            None => Route::Unknown,
            Some(StreamState::OneOff(_)) => Route::OneOff,
            Some(StreamState::Persistent(state)) if state.closing_since.is_some() => Route::Closing,
            Some(StreamState::Persistent(_)) => Route::Persistent,
        };
        match route {
            Route::Persistent => {
                if let (Some(ack_id), Some(StreamState::Persistent(state))) =
                    (ack, self.streams.get_mut(&stream))
                {
                    state.owed_acks.insert(ack_id);
                }
                self.events.push_back(Event::Data {
                    stream,
                    payload: data.payload,
                    ack_id: ack,
                });
            }
            // The reference acks data it will not deliver so the server moves on.
            Route::Unknown | Route::Closing => {
                if let Some(ack_id) = ack {
                    self.queue(&Frame::Ack { stream, ack_id });
                }
                self.diagnose(match route {
                    Route::Unknown => Diagnostic::UnknownStream {
                        stream,
                        frame_type: FrameType::Data,
                    },
                    _ => Diagnostic::DataAfterClose { stream },
                });
            }
            // One-off responses are acked at once; there is no caller handler.
            Route::OneOff => {
                if let Some(ack_id) = ack {
                    self.queue(&Frame::Ack { stream, ack_id });
                }
                let Some(StreamState::OneOff(state)) = self.streams.get_mut(&stream) else {
                    return;
                };
                if state.response.is_some() || state.finished_at.is_some() {
                    return self.diagnose(Diagnostic::ExtraResponse { stream });
                }
                state.response = Some(data.payload);
                // One response is all a one-off carries; end it from our side.
                self.queue(&Frame::EndOfData { stream });
                self.settle_one_off(stream, now);
            }
        }
    }

    fn on_end(&mut self, stream: StreamId, reason: EndOfDataReason) {
        let Some(state) = self.streams.remove(&stream) else {
            return self.diagnose(Diagnostic::UnknownStream {
                stream,
                frame_type: FrameType::EndOfData,
            });
        };
        let event = match state {
            StreamState::OneOff(state) if state.finished_at.is_some() => None,
            // A response that arrived before its establish reply or ack still
            // shows the server processed the request.
            StreamState::OneOff(OneOff {
                response: Some(payload),
                ..
            }) => Some(Event::Response { stream, payload }),
            StreamState::OneOff(_) => Some(Event::Failed {
                stream,
                error: StreamError::ClosedByServer { reason },
            }),
            StreamState::Persistent(state) if state.closing_since.is_some() => None,
            StreamState::Persistent(state) if state.established_at.is_none() => {
                Some(Event::Failed {
                    stream,
                    error: StreamError::ClosedByServer { reason },
                })
            }
            StreamState::Persistent(_) => Some(Event::Closed { stream, reason }),
        };
        self.events.extend(event);
    }

    /// Report a one-off result once everything it waits for has arrived.
    fn settle_one_off(&mut self, stream: StreamId, now: Instant) {
        let Some(StreamState::OneOff(state)) = self.streams.get_mut(&stream) else {
            return;
        };
        if state.finished_at.is_some() || state.established_at.is_none() {
            return;
        }
        let event = match state.mode {
            OneOffMode::NoReply => Event::Delivered { stream },
            OneOffMode::AwaitResponse if state.acked_at.is_some() => match state.response.take() {
                Some(payload) => Event::Response { stream, payload },
                None => return,
            },
            OneOffMode::AwaitResponse => return,
        };
        state.finished_at = Some(now);
        self.events.push_back(event);
    }

    fn expiry(&self, state: &StreamState) -> Option<(Instant, Expiry)> {
        let config = &self.config;
        match state {
            StreamState::OneOff(s) => {
                if let Some(finished) = s.finished_at {
                    return Some((finished + config.response_timeout, Expiry::Release));
                }
                let Some(established) = s.established_at else {
                    return Some((
                        s.opened_at + config.ack_timeout,
                        Expiry::Fail(StreamError::EstablishTimeout),
                    ));
                };
                match (s.mode, s.acked_at) {
                    (OneOffMode::NoReply, _) => None,
                    (OneOffMode::AwaitResponse, None) => Some((
                        established + config.ack_timeout,
                        Expiry::Fail(StreamError::AckTimeout),
                    )),
                    (OneOffMode::AwaitResponse, Some(acked)) => {
                        let start = acked.max(established);
                        Some((
                            start + config.response_timeout,
                            Expiry::Fail(StreamError::ResponseTimeout),
                        ))
                    }
                }
            }
            StreamState::Persistent(s) => {
                if let Some(since) = s.closing_since {
                    return Some((since + config.response_timeout, Expiry::Release));
                }
                let Some(established) = s.established_at else {
                    return Some((
                        s.opened_at + config.ack_timeout,
                        Expiry::Fail(StreamError::EstablishTimeout),
                    ));
                };
                // The ack clock starts once the stream is established.
                s.awaiting_ack
                    .iter()
                    .map(|(ack_id, sent)| (*sent.max(&established) + config.ack_timeout, *ack_id))
                    .min()
                    .map(|(at, ack_id)| (at, Expiry::AckTimeout(ack_id)))
            }
        }
    }

    fn expire(&mut self, stream: StreamId, expiry: Expiry) {
        match expiry {
            Expiry::Release => {
                self.streams.remove(&stream);
            }
            Expiry::AckTimeout(ack_id) => {
                if let Some(StreamState::Persistent(state)) = self.streams.get_mut(&stream) {
                    state.awaiting_ack.remove(&ack_id);
                }
                self.events.push_back(Event::AckTimedOut { stream, ack_id });
            }
            Expiry::Fail(error) => {
                self.streams.remove(&stream);
                self.queue(&Frame::EndOfData { stream });
                self.events.push_back(Event::Failed { stream, error });
            }
        }
    }

    fn fail(&mut self, error: FatalError) {
        self.status = Status::Failed(error);
        self.batch.clear();
        self.outgoing.clear();
        self.events.push_back(Event::Fatal(error));
        for (stream, state) in std::mem::take(&mut self.streams) {
            let in_flight = match state {
                StreamState::OneOff(s) => s.finished_at.is_none(),
                StreamState::Persistent(s) => s.closing_since.is_none(),
            };
            if in_flight {
                self.events.push_back(Event::Failed {
                    stream,
                    error: StreamError::ConnectionLost,
                });
            }
        }
    }

    fn ensure_open(&self) -> Result<(), GatewayError> {
        match self.status {
            Status::Open => Ok(()),
            Status::Failed(_) => Err(GatewayError::Closed),
        }
    }

    fn allocate(&mut self) -> Result<StreamId, GatewayError> {
        self.ensure_open()?;
        if self.streams.len() >= self.config.max_open_streams {
            return Err(GatewayError::TooManyStreams);
        }
        let streams = &self.streams;
        self.ids
            .allocate(|id| streams.contains_key(&id))
            .ok_or(GatewayError::StreamIdsExhausted)
    }

    fn persistent_mut(&mut self, stream: StreamId) -> Result<&mut Persistent, GatewayError> {
        match self.streams.get_mut(&stream) {
            Some(StreamState::Persistent(state)) => Ok(state),
            Some(StreamState::OneOff(_)) => Err(GatewayError::NotPersistent { stream }),
            None => Err(GatewayError::UnknownStream { stream }),
        }
    }

    /// Encode frames as one message, or change nothing if any is invalid.
    fn send_message(&mut self, frames: &[Frame]) -> Result<(), GatewayError> {
        let mut message = Vec::new();
        for frame in frames {
            frame
                .encode_into(&mut message)
                .map_err(GatewayError::Frame)?;
        }
        self.flush();
        self.outgoing.push_back(message);
        Ok(())
    }

    /// Queue a frame the machine itself produced. These are small and valid.
    fn queue(&mut self, frame: &Frame) {
        if self.status == Status::Open {
            let _ = frame.encode_into(&mut self.batch);
        }
    }

    fn flush(&mut self) {
        if !self.batch.is_empty() {
            self.outgoing.push_back(std::mem::take(&mut self.batch));
        }
    }

    fn diagnose(&mut self, diagnostic: Diagnostic) {
        self.events.push_back(Event::Diagnostic(diagnostic));
    }
}

fn data_frame(stream: StreamId, ack_id: u16, requires_ack: bool, payload: &[u8]) -> Frame {
    Frame::Data(DataFrame {
        stream,
        ack_id,
        requires_ack,
        content_type: None,
        payload: FramePayload::from(payload),
    })
}

/// The establish reply is a JSON number or an object with a numeric `code`.
/// Only 200 is success.
fn establish_status(parameters: &[u8]) -> Result<(), Option<i64>> {
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(parameters) else {
        return Err(None);
    };
    let code = match &value {
        serde_json::Value::Object(map) => map.get("code"),
        other => Some(other),
    };
    let Some(number) = code.and_then(serde_json::Value::as_number) else {
        return Err(None);
    };
    if number.as_f64() == Some(200.0) {
        return Ok(());
    }
    Err(number.as_i64())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::frame::{decode_frames, encode_frames};

    fn start() -> (GatewayMachine, Instant) {
        let now = Instant::now();
        (GatewayMachine::new(GatewayConfig::default(), now), now)
    }

    fn secs(base: Instant, s: u64) -> Instant {
        base + Duration::from_secs(s)
    }

    fn sent(machine: &mut GatewayMachine) -> Vec<Vec<Frame>> {
        std::iter::from_fn(|| machine.poll_transmit())
            .map(|m| decode_frames(&m).unwrap())
            .collect()
    }

    fn events(machine: &mut GatewayMachine) -> Vec<Event> {
        std::iter::from_fn(|| machine.poll_event()).collect()
    }

    fn feed(machine: &mut GatewayMachine, frames: &[Frame], now: Instant) {
        machine
            .receive_message(&encode_frames(frames).unwrap(), now)
            .unwrap();
    }

    fn establish_ok(stream: StreamId) -> Frame {
        Frame::EstablishStream {
            stream,
            parameters: FramePayload::from(&br#"{"code":200}"#[..]),
        }
    }

    fn server_data(stream: StreamId, ack_id: u16, requires_ack: bool, payload: &[u8]) -> Frame {
        data_frame(stream, ack_id, requires_ack, payload)
    }

    #[test]
    fn gateway_one_off_lifecycle() {
        let (mut m, t0) = start();
        let s = m
            .open_one_off(br#"{"request_id":1}"#, OneOffMode::AwaitResponse, t0)
            .unwrap();
        assert_eq!(s, StreamId(0));
        // Establish and the request travel together in one message.
        assert_eq!(
            sent(&mut m),
            vec![vec![
                Frame::EstablishStream {
                    stream: s,
                    parameters: FramePayload::from(&b"{}"[..])
                },
                server_data(s, 0, true, br#"{"request_id":1}"#),
            ]]
        );
        feed(
            &mut m,
            &[
                establish_ok(s),
                Frame::Ack {
                    stream: s,
                    ack_id: 0,
                },
            ],
            secs(t0, 1),
        );
        assert!(events(&mut m).is_empty());
        feed(
            &mut m,
            &[server_data(s, 7, true, b"{\"payload\":\"x\"}")],
            secs(t0, 2),
        );
        assert_eq!(
            events(&mut m),
            vec![Event::Response {
                stream: s,
                payload: b"{\"payload\":\"x\"}".to_vec().into()
            }]
        );
        // The client acks the response and ends the stream in one message.
        assert_eq!(
            sent(&mut m),
            vec![vec![
                Frame::Ack {
                    stream: s,
                    ack_id: 7
                },
                Frame::EndOfData { stream: s }
            ]]
        );
        assert_eq!(m.tracked_streams(), 1);
        feed(&mut m, &[Frame::EndOfData { stream: s }], secs(t0, 3));
        assert_eq!(m.tracked_streams(), 0);
        assert!(events(&mut m).is_empty());
        // The next request gets the next number.
        assert_eq!(
            m.open_one_off(b"{}", OneOffMode::AwaitResponse, secs(t0, 4))
                .unwrap(),
            StreamId(1)
        );
    }

    #[test]
    fn gateway_one_off_tolerates_out_of_order_replies() {
        let (mut m, t0) = start();
        let s = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        sent(&mut m);
        // Response first, then ack, then establish, all in one message.
        feed(
            &mut m,
            &[
                server_data(s, 0, false, b"late"),
                Frame::Ack {
                    stream: s,
                    ack_id: 0,
                },
                establish_ok(s),
            ],
            secs(t0, 1),
        );
        assert_eq!(
            events(&mut m),
            vec![Event::Response {
                stream: s,
                payload: b"late".to_vec().into()
            }]
        );
        assert_eq!(sent(&mut m), vec![vec![Frame::EndOfData { stream: s }]]);
    }

    #[test]
    fn gateway_one_off_end_before_response_fails_and_after_data_delivers() {
        let (mut m, t0) = start();
        let a = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        let b = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        feed(
            &mut m,
            &[
                establish_ok(a),
                Frame::EndOfDataWithReason {
                    stream: a,
                    reason: EndOfDataReason::AuthError,
                },
            ],
            t0,
        );
        // Data before establish, then the server closes: the data still counts.
        feed(
            &mut m,
            &[
                server_data(b, 0, false, b"r"),
                Frame::EndOfData { stream: b },
            ],
            t0,
        );
        assert_eq!(
            events(&mut m),
            vec![
                Event::Failed {
                    stream: a,
                    error: StreamError::ClosedByServer {
                        reason: EndOfDataReason::AuthError
                    }
                },
                Event::Response {
                    stream: b,
                    payload: b"r".to_vec().into()
                },
            ]
        );
        assert_eq!(m.tracked_streams(), 0);
    }

    #[test]
    fn gateway_one_off_timeouts_send_end_of_data() {
        let (mut m, t0) = start();
        let a = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        sent(&mut m);
        assert_eq!(m.poll_timeout(), Some(secs(t0, 5)));
        m.handle_timeout(secs(t0, 5));
        assert_eq!(
            events(&mut m),
            vec![Event::Failed {
                stream: a,
                error: StreamError::EstablishTimeout
            }]
        );
        assert_eq!(sent(&mut m), vec![vec![Frame::EndOfData { stream: a }]]);

        let b = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, secs(t0, 6))
            .unwrap();
        feed(&mut m, &[establish_ok(b)], secs(t0, 7));
        m.handle_timeout(secs(t0, 11));
        assert!(events(&mut m).is_empty());
        m.handle_timeout(secs(t0, 12));
        assert_eq!(
            events(&mut m),
            vec![Event::Failed {
                stream: b,
                error: StreamError::AckTimeout
            }]
        );

        let c = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, secs(t0, 12))
            .unwrap();
        feed(
            &mut m,
            &[
                Frame::Pong,
                establish_ok(c),
                Frame::Ack {
                    stream: c,
                    ack_id: 0,
                },
            ],
            secs(t0, 13),
        );
        m.handle_timeout(secs(t0, 42));
        assert!(
            !events(&mut m)
                .iter()
                .any(|e| matches!(e, Event::Failed { .. }))
        );
        feed(&mut m, &[Frame::Pong], secs(t0, 42));
        m.handle_timeout(secs(t0, 43));
        assert_eq!(
            events(&mut m),
            vec![Event::Failed {
                stream: c,
                error: StreamError::ResponseTimeout
            }]
        );
    }

    #[test]
    fn gateway_one_off_rejected_establish() {
        let (mut m, t0) = start();
        let s = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        let t = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        sent(&mut m);
        feed(
            &mut m,
            &[
                Frame::EstablishStream {
                    stream: s,
                    parameters: FramePayload::from(&br#"{"code":401}"#[..]),
                },
                Frame::EstablishStream {
                    stream: t,
                    parameters: FramePayload::from(&b"not json"[..]),
                },
            ],
            t0,
        );
        assert_eq!(
            events(&mut m),
            vec![
                Event::Failed {
                    stream: s,
                    error: StreamError::EstablishRejected { code: Some(401) }
                },
                Event::Failed {
                    stream: t,
                    error: StreamError::EstablishRejected { code: None }
                },
            ]
        );
        assert_eq!(
            sent(&mut m),
            vec![vec![
                Frame::EndOfData { stream: s },
                Frame::EndOfData { stream: t }
            ]]
        );
    }

    #[test]
    fn gateway_establish_reply_shapes() {
        assert_eq!(establish_status(b"200"), Ok(()));
        assert_eq!(establish_status(br#"{"code":200,"extra":"x"}"#), Ok(()));
        assert_eq!(establish_status(br#"{"code":200.0}"#), Ok(()));
        assert_eq!(establish_status(br#"{"code":"200"}"#), Err(None));
        assert_eq!(establish_status(br#"{}"#), Err(None));
        assert_eq!(establish_status(b""), Err(None));
        assert_eq!(establish_status(b"500"), Err(Some(500)));
    }

    #[test]
    fn gateway_no_reply_one_off_finishes_on_establish() {
        let (mut m, t0) = start();
        let s = m.open_one_off(b"{}", OneOffMode::NoReply, t0).unwrap();
        assert_eq!(sent(&mut m)[0][1], server_data(s, 0, false, b"{}"));
        feed(&mut m, &[establish_ok(s)], t0);
        assert_eq!(events(&mut m), vec![Event::Delivered { stream: s }]);
        // Without a server close the number is released after the linger time.
        m.handle_timeout(secs(t0, 29));
        assert_eq!(m.tracked_streams(), 1);
        feed(&mut m, &[Frame::Pong], secs(t0, 29));
        m.handle_timeout(secs(t0, 30));
        assert_eq!(m.tracked_streams(), 0);
        assert!(events(&mut m).is_empty());
    }

    #[test]
    fn gateway_persistent_stream_lifecycle() {
        let (mut m, t0) = start();
        let request = br#"{"app_id":"1","payload":"{}","request_id":2,"type":2}"#;
        let (s, first_ack) = m.open_persistent(b"", Some(request), t0).unwrap();
        assert_eq!(first_ack, Some(0));
        assert_eq!(
            sent(&mut m),
            vec![vec![
                Frame::EstablishStream {
                    stream: s,
                    parameters: FramePayload::default()
                },
                server_data(s, 0, true, request),
            ]]
        );
        feed(
            &mut m,
            &[Frame::EstablishStream {
                stream: s,
                parameters: b"200".to_vec().into(),
            }],
            t0,
        );
        feed(
            &mut m,
            &[Frame::Ack {
                stream: s,
                ack_id: 0,
            }],
            t0,
        );
        assert_eq!(
            events(&mut m),
            vec![
                Event::Established { stream: s },
                Event::Acked {
                    stream: s,
                    ack_id: 0
                }
            ]
        );

        // Pushes are handed over first and acked only when the caller says so.
        feed(
            &mut m,
            &[
                server_data(s, 4, true, b"push"),
                server_data(s, 5, false, b"quiet"),
            ],
            t0,
        );
        assert_eq!(
            events(&mut m),
            vec![
                Event::Data {
                    stream: s,
                    payload: b"push".to_vec().into(),
                    ack_id: Some(4)
                },
                Event::Data {
                    stream: s,
                    payload: b"quiet".to_vec().into(),
                    ack_id: None
                },
            ]
        );
        assert!(sent(&mut m).is_empty());
        m.acknowledge(s, 4).unwrap();
        assert_eq!(
            sent(&mut m),
            vec![vec![Frame::Ack {
                stream: s,
                ack_id: 4
            }]]
        );
        assert_eq!(
            m.acknowledge(s, 4),
            Err(GatewayError::AckNotOwed {
                stream: s,
                ack_id: 4
            })
        );

        // Further client sends number their frames.
        assert_eq!(m.send(s, b"next", t0), Ok(1));
        assert_eq!(sent(&mut m), vec![vec![server_data(s, 1, true, b"next")]]);
        feed(
            &mut m,
            &[Frame::EndOfDataWithReason {
                stream: s,
                reason: EndOfDataReason::Draining,
            }],
            t0,
        );
        assert_eq!(
            events(&mut m),
            vec![Event::Closed {
                stream: s,
                reason: EndOfDataReason::Draining
            }]
        );
        assert_eq!(
            m.send(s, b"late", t0),
            Err(GatewayError::UnknownStream { stream: s })
        );
    }

    #[test]
    fn gateway_persistent_ack_timeout_keeps_stream() {
        let (mut m, t0) = start();
        let (s, _) = m.open_persistent(b"", Some(b"q"), t0).unwrap();
        // The ack clock starts at establish (t0+4), not at send (t0).
        feed(&mut m, &[establish_ok(s)], secs(t0, 4));
        assert_eq!(m.poll_timeout(), Some(secs(t0, 9)));
        m.handle_timeout(secs(t0, 9));
        assert_eq!(
            events(&mut m),
            vec![
                Event::Established { stream: s },
                Event::AckTimedOut {
                    stream: s,
                    ack_id: 0
                }
            ]
        );
        feed(
            &mut m,
            &[Frame::Ack {
                stream: s,
                ack_id: 0,
            }],
            secs(t0, 9),
        );
        assert_eq!(
            events(&mut m),
            vec![Event::Diagnostic(Diagnostic::UnexpectedAck {
                stream: s,
                ack_id: 0
            })]
        );
        assert_eq!(m.send(s, b"again", secs(t0, 9)), Ok(1));
    }

    #[test]
    fn gateway_persistent_close_from_client() {
        let (mut m, t0) = start();
        let (s, _) = m.open_persistent(b"", None, t0).unwrap();
        feed(
            &mut m,
            &[establish_ok(s), server_data(s, 3, true, b"x")],
            t0,
        );
        events(&mut m);
        sent(&mut m);
        m.close_stream(s, t0).unwrap();
        assert_eq!(sent(&mut m), vec![vec![Frame::EndOfData { stream: s }]]);
        assert_eq!(
            m.acknowledge(s, 3),
            Err(GatewayError::AckNotOwed {
                stream: s,
                ack_id: 3
            })
        );
        assert_eq!(
            m.send(s, b"x", t0),
            Err(GatewayError::StreamClosing { stream: s })
        );
        // Late data is acked to keep the server moving but not delivered.
        feed(&mut m, &[server_data(s, 9, true, b"late")], t0);
        assert_eq!(
            sent(&mut m),
            vec![vec![Frame::Ack {
                stream: s,
                ack_id: 9
            }]]
        );
        assert_eq!(
            events(&mut m),
            vec![Event::Diagnostic(Diagnostic::DataAfterClose { stream: s })]
        );
        feed(&mut m, &[Frame::EndOfData { stream: s }], t0);
        assert!(events(&mut m).is_empty());
        assert_eq!(m.tracked_streams(), 0);
    }

    #[test]
    fn gateway_unknown_streams_are_reported_and_data_still_acked() {
        let (mut m, t0) = start();
        let ghost = StreamId(77);
        feed(
            &mut m,
            &[
                server_data(ghost, 3, true, b"x"),
                server_data(ghost, 4, false, b"y"),
                Frame::Ack {
                    stream: ghost,
                    ack_id: 1,
                },
                establish_ok(ghost),
                Frame::EndOfData { stream: ghost },
            ],
            t0,
        );
        assert_eq!(
            sent(&mut m),
            vec![vec![Frame::Ack {
                stream: ghost,
                ack_id: 3
            }]]
        );
        let kinds: Vec<_> = events(&mut m)
            .into_iter()
            .map(|e| match e {
                Event::Diagnostic(Diagnostic::UnknownStream { frame_type, .. }) => frame_type,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(
            kinds,
            [
                FrameType::Data,
                FrameType::Data,
                FrameType::Ack,
                FrameType::EstablishStream,
                FrameType::EndOfData
            ]
        );
        assert_eq!(
            m.acknowledge(ghost, 3),
            Err(GatewayError::UnknownStream { stream: ghost })
        );
    }

    #[test]
    fn gateway_duplicate_and_unexpected_frames_are_diagnosed() {
        let (mut m, t0) = start();
        let s = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        feed(
            &mut m,
            &[
                establish_ok(s),
                establish_ok(s),
                Frame::Ack {
                    stream: s,
                    ack_id: 5,
                },
                Frame::Ack {
                    stream: s,
                    ack_id: 0,
                },
                server_data(s, 0, false, b"one"),
                server_data(s, 0, false, b"two"),
            ],
            t0,
        );
        assert_eq!(
            events(&mut m),
            vec![
                Event::Diagnostic(Diagnostic::DuplicateEstablish { stream: s }),
                Event::Diagnostic(Diagnostic::UnexpectedAck {
                    stream: s,
                    ack_id: 5
                }),
                Event::Response {
                    stream: s,
                    payload: b"one".to_vec().into()
                },
                Event::Diagnostic(Diagnostic::ExtraResponse { stream: s }),
            ]
        );
        assert_eq!(
            m.send(s, b"x", t0),
            Err(GatewayError::NotPersistent { stream: s })
        );
    }

    #[test]
    fn gateway_keepalive_pings_answers_and_times_out() {
        let (mut m, t0) = start();
        assert_eq!(m.poll_timeout(), Some(secs(t0, 10)));
        m.handle_timeout(secs(t0, 9));
        assert!(sent(&mut m).is_empty());
        m.handle_timeout(secs(t0, 10));
        assert_eq!(sent(&mut m), vec![vec![Frame::Ping]]);
        // A server ping is answered and, like a pong, moves the deadline to 45.
        feed(&mut m, &[Frame::Ping], secs(t0, 15));
        assert_eq!(sent(&mut m), vec![vec![Frame::Pong]]);
        m.handle_timeout(secs(t0, 20));
        m.handle_timeout(secs(t0, 30));
        m.handle_timeout(secs(t0, 40));
        assert_eq!(sent(&mut m).len(), 3);
        assert_eq!(m.status(), Status::Open);
        let s = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, secs(t0, 41))
            .unwrap();
        let (p, _) = m.open_persistent(b"", None, secs(t0, 41)).unwrap();
        feed(&mut m, &[establish_ok(p)], secs(t0, 41));
        assert_eq!(events(&mut m), vec![Event::Established { stream: p }]);
        // The keepalive deadline (45) comes before the establish timeout (46).
        assert_eq!(m.poll_timeout(), Some(secs(t0, 45)));
        m.handle_timeout(secs(t0, 45));
        assert_eq!(
            events(&mut m),
            vec![
                Event::Fatal(FatalError::KeepaliveTimeout),
                Event::Failed {
                    stream: s,
                    error: StreamError::ConnectionLost
                },
                Event::Failed {
                    stream: p,
                    error: StreamError::ConnectionLost
                },
            ]
        );
        assert_eq!(m.status(), Status::Failed(FatalError::KeepaliveTimeout));
        assert_eq!(
            FatalError::KeepaliveTimeout.disposition(),
            Disposition::Retry
        );
        assert!(sent(&mut m).is_empty());
        assert_eq!(m.poll_timeout(), None);
        assert_eq!(
            m.open_one_off(b"{}", OneOffMode::NoReply, secs(t0, 51)),
            Err(GatewayError::Closed)
        );
        assert_eq!(
            m.receive_message(&[0x09], secs(t0, 51)),
            Err(ReceiveError::Closed)
        );
    }

    #[test]
    fn gateway_deauth_is_fatal_and_drain_is_reported() {
        let (mut m, t0) = start();
        let s = m
            .open_one_off(b"{}", OneOffMode::AwaitResponse, t0)
            .unwrap();
        sent(&mut m);
        // Frames after the deauth in the same message are not applied.
        feed(
            &mut m,
            &[
                Frame::Drain {
                    reason: DrainReason::MaxConnectionAgeExceeded,
                },
                Frame::Deauth,
                Frame::Ping,
            ],
            t0,
        );
        assert_eq!(
            m.drain_reason(),
            Some(DrainReason::MaxConnectionAgeExceeded)
        );
        assert_eq!(
            events(&mut m),
            vec![
                Event::Drain {
                    reason: DrainReason::MaxConnectionAgeExceeded
                },
                Event::Fatal(FatalError::Deauthorized),
                Event::Failed {
                    stream: s,
                    error: StreamError::ConnectionLost
                },
            ]
        );
        assert!(sent(&mut m).is_empty());
        assert_eq!(
            FatalError::Deauthorized.disposition(),
            Disposition::Permanent
        );
    }

    #[test]
    fn gateway_transport_close_classifies() {
        let (mut m, _) = start();
        assert_eq!(m.transport_closed(Some(4003)), Disposition::Permanent);
        assert_eq!(
            events(&mut m),
            vec![Event::Fatal(FatalError::TransportClosed {
                code: Some(4003)
            })]
        );
        let (mut m, _) = start();
        assert_eq!(m.transport_closed(Some(4001)), Disposition::Retry);
        assert_eq!(m.transport_closed(None), Disposition::Retry);
        assert_eq!(events(&mut m).len(), 1);
    }

    #[test]
    fn gateway_malformed_and_oversized_messages() {
        let (mut m, t0) = start();
        let mut message = encode_frames(&[Frame::Ping]).unwrap();
        message.extend_from_slice(&[0x0C, 0x00]);
        let error = m.receive_message(&message, t0).unwrap_err();
        assert!(matches!(
            error,
            ReceiveError::Frame(FrameError::Truncated { .. })
        ));
        // The ping before the bad frame was still answered.
        assert_eq!(sent(&mut m), vec![vec![Frame::Pong]]);
        assert_eq!(m.status(), Status::Open);

        let config = GatewayConfig {
            max_message_bytes: 4,
            max_frames_per_message: 2,
            ..GatewayConfig::default()
        };
        let mut m = GatewayMachine::new(config, t0);
        assert_eq!(
            m.receive_message(&[9; 5], t0),
            Err(ReceiveError::MessageTooLarge { bytes: 5 })
        );
        assert_eq!(
            m.receive_message(&[9; 3], t0),
            Err(ReceiveError::TooManyFrames)
        );
        assert_eq!(sent(&mut m), vec![vec![Frame::Pong, Frame::Pong]]);
        feed(
            &mut m,
            &[Frame::Unsupported(
                crate::gateway::frame::UnsupportedFrame {
                    type_byte: 7,
                    body: vec![1].into(),
                },
            )],
            t0,
        );
        assert_eq!(
            events(&mut m),
            vec![Event::Diagnostic(Diagnostic::UnsupportedFrame {
                type_byte: 7,
                bytes: 2
            })]
        );
    }

    #[test]
    fn gateway_oversized_payload_changes_nothing() {
        let (mut m, t0) = start();
        let huge = vec![0; crate::gateway::frame::MAX_BODY_LEN];
        assert!(matches!(
            m.open_one_off(&huge, OneOffMode::AwaitResponse, t0),
            Err(GatewayError::Frame(FrameError::BodyTooLarge { .. }))
        ));
        assert_eq!(m.tracked_streams(), 0);
        assert!(m.poll_transmit().is_none());
    }

    #[test]
    fn gateway_stream_ids_wrap_and_skip_busy_numbers() {
        let mut ids = StreamIdAllocator::starting_at(u16::MAX);
        assert_eq!(ids.allocate(|_| false), Some(StreamId(u16::MAX)));
        assert_eq!(ids.allocate(|id| id.0 < 3), Some(StreamId(3)));
        assert_eq!(ids.allocate(|_| true), None);
        let mut ids = StreamIdAllocator::new();
        assert_eq!(ids.allocate(|_| false), Some(StreamId(0)));
    }

    #[test]
    fn gateway_stream_limit_and_ack_number_wrap() {
        let config = GatewayConfig {
            max_open_streams: 2,
            ..GatewayConfig::default()
        };
        let t0 = Instant::now();
        let mut m = GatewayMachine::new(config, t0);
        let (s, _) = m.open_persistent(b"", None, t0).unwrap();
        m.open_one_off(b"{}", OneOffMode::NoReply, t0).unwrap();
        assert_eq!(
            m.open_one_off(b"{}", OneOffMode::NoReply, t0),
            Err(GatewayError::TooManyStreams)
        );
        if let Some(StreamState::Persistent(state)) = m.streams.get_mut(&s) {
            state.next_ack_id = MAX_ACK_ID;
            state.awaiting_ack.insert(0, t0);
        }
        assert_eq!(m.send(s, b"a", t0), Ok(MAX_ACK_ID));
        // Zero is still awaiting its ack, so the counter skips to one.
        assert_eq!(m.send(s, b"b", t0), Ok(1));
        if let Some(StreamState::Persistent(state)) = m.streams.get_mut(&s) {
            state
                .awaiting_ack
                .extend((0..=MAX_ACK_ID).map(|id| (id, t0)));
        }
        assert_eq!(
            m.send(s, b"c", t0),
            Err(GatewayError::AckIdsExhausted { stream: s })
        );
    }

    #[test]
    fn gateway_events_and_debug_hide_payloads() {
        let (mut m, t0) = start();
        let (s, _) = m.open_persistent(b"", None, t0).unwrap();
        feed(&mut m, &[server_data(s, 0, false, b"SECRET_SENTINEL")], t0);
        let shown = format!("{:?} {m:?}", events(&mut m));
        assert!(!shown.contains("SECRET_SENTINEL"));
    }
}
