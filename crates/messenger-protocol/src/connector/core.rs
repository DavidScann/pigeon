//! The connector: bootstrap config, gateway machine and request IDs behind
//! a small blocking API.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use zeroize::Zeroizing;

use super::{
    http::{Bootstrap, HttpError},
    transport::{Transport, TransportError},
};
use crate::{
    gateway::{
        connect::build_connect_request,
        connect::{
            AuthType, ConnectError, ConnectParams, ConnectRequest, Disposition, GatewaySite,
        },
        frame::StreamId,
        ids::{RequestIdAllocator, TaskIdAllocator, TimeIdGenerator, new_uuid_v4},
        machine::{Event, FatalError, GatewayConfig, GatewayError, GatewayMachine, OneOffMode},
        request::{RequestError, RequestType, encode_request},
        response::parse_publish_response,
        sync::{DatabaseSync, INITIAL_DATABASES, SyncParams},
        task::{MarkThreadRead, SendTextMessage, TaskBatch},
    },
    lightspeed::{self, Record, SyncTransactionStart, TaskSignal, ThreadEncryption},
    web_session::{
        BootstrapError, CheckpointKind, UnexpectedResponse, WebHost, WebSessionCookies,
        page::InitialLightspeedPayload, request::BROWSER_USER_AGENT,
    },
};

/// Most websocket messages read in one [`Connector::poll`].
const MAX_MESSAGES_PER_POLL: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectorError {
    Http(HttpError),
    /// The cookies cannot form a request.
    InvalidSession,
    /// Meta served the sign-in page or cleared the session.
    LoggedOut,
    /// Meta wants the person to act in its own web UI.
    Checkpoint(CheckpointKind),
    /// The page belongs to a different account than the cookies.
    AccountMismatch,
    Unexpected(UnexpectedResponse),
    TooManyRedirects,
    Bootstrap(BootstrapError),
    /// The page lacks a value this operation needs.
    MissingBootstrapValue(&'static str),
    Connect(ConnectError),
    Transport(TransportError),
    Request(RequestError),
    Gateway(GatewayError),
    Clock,
    /// No connection is open.
    NotConnected,
}

impl fmt::Display for ConnectorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "connector error: {self:?}")
    }
}
impl std::error::Error for ConnectorError {}

impl From<HttpError> for ConnectorError {
    fn from(error: HttpError) -> Self {
        Self::Http(error)
    }
}
impl From<TransportError> for ConnectorError {
    fn from(error: TransportError) -> Self {
        Self::Transport(error)
    }
}
impl From<RequestError> for ConnectorError {
    fn from(error: RequestError) -> Self {
        Self::Request(error)
    }
}
impl From<GatewayError> for ConnectorError {
    fn from(error: GatewayError) -> Self {
        Self::Gateway(error)
    }
}
impl From<ConnectError> for ConnectorError {
    fn from(error: ConnectError) -> Self {
        Self::Connect(error)
    }
}

/// What [`Connector::poll`] reports. `Debug` shows sizes, never content.
#[derive(Clone, PartialEq)]
pub enum ConnectorEvent {
    /// Decoded LightSpeed records, in server order. Threads that are
    /// end-to-end encrypted stay as metadata rows and are counted in
    /// `encrypted_threads_skipped`; message and attachment rows for them are
    /// dropped because the gateway cannot carry their content.
    Records {
        records: Vec<Record>,
        encrypted_threads_skipped: usize,
    },
    /// The server replaced the optimistic message for `otid`.
    SendConfirmed {
        otid: i64,
        message_id: String,
    },
    SendFailed {
        otid: i64,
        reason: String,
    },
    /// A sync database has no more pages.
    Synced {
        database: i64,
        cursor: Option<String>,
    },
    /// The server asked the client to reconnect soon.
    Draining,
    /// Something malformed or unexpected. The connection stays usable.
    Error {
        detail: String,
    },
    /// The connection ended. When `permanent` is false, reconnect with
    /// backoff; otherwise the session needs a new sign-in.
    Disconnected {
        permanent: bool,
    },
}

impl fmt::Debug for ConnectorEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Records {
                records,
                encrypted_threads_skipped,
            } => f
                .debug_struct("Records")
                .field("count", &records.len())
                .field("encrypted_threads_skipped", encrypted_threads_skipped)
                .finish(),
            Self::SendConfirmed { otid, .. } => f
                .debug_struct("SendConfirmed")
                .field("otid", otid)
                .finish_non_exhaustive(),
            Self::SendFailed { otid, reason } => f
                .debug_struct("SendFailed")
                .field("otid", otid)
                .field("reason_bytes", &reason.len())
                .finish(),
            Self::Synced { database, cursor } => f
                .debug_struct("Synced")
                .field("database", database)
                .field("has_cursor", &cursor.is_some())
                .finish(),
            Self::Draining => f.write_str("Draining"),
            Self::Error { detail } => f.debug_struct("Error").field("detail", detail).finish(),
            Self::Disconnected { permanent } => f
                .debug_struct("Disconnected")
                .field("permanent", permanent)
                .finish(),
        }
    }
}

enum PendingKind {
    Send { otid: i64 },
    Other,
}

struct Pending {
    request_id: u16,
    kind: PendingKind,
}

struct DatabaseState {
    sync: DatabaseSync,
    stream: StreamId,
    done: bool,
}

/// State of one open connection.
struct Live {
    transport: Box<dyn Transport>,
    machine: GatewayMachine,
    pending: BTreeMap<StreamId, Pending>,
    databases: BTreeMap<i64, DatabaseState>,
    encrypted_threads: BTreeSet<i64>,
    dead: bool,
}

/// A Messenger web-session client. Blocking and single-threaded: call
/// [`Connector::poll`] in a loop.
pub struct Connector {
    host: WebHost,
    cookie_header: Zeroizing<String>,
    user_id: String,
    gateway_app_id: String,
    device_id: String,
    sync_params: SyncParams,
    lightspeed_version: Option<i64>,
    requests: RequestIdAllocator,
    tasks: TaskIdAllocator,
    time_ids: TimeIdGenerator,
    /// What the page's prefetched sync already delivered.
    page: PageSync,
    live: Option<Live>,
}

/// The messages page prefetches the first block of the sync databases. Its
/// sync starts carry the cursors the socket resumes from; its other records
/// are the first inbox page.
#[derive(Default)]
struct PageSync {
    cursors: BTreeMap<i64, SyncTransactionStart>,
    records: Vec<Record>,
    errors: Vec<ConnectorEvent>,
}

impl PageSync {
    fn decode(payloads: &[InitialLightspeedPayload]) -> Self {
        let mut page = Self::default();
        for payload in payloads {
            // Dependencies are `{"name": …, "value": …}` items; the decoder needs the names.
            let declared: Vec<&str> = payload
                .dependencies()
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.get("name")?.as_str())
                        .collect()
                })
                .unwrap_or_default();
            let decoded = lightspeed::decode_payload(payload.payload_json(), &declared)
                .map_err(|error| error_event("page payload", &error))
                .and_then(|decoded| {
                    lightspeed::records(&decoded).map_err(|error| error_event("page record", &error))
                });
            match decoded {
                Ok(records) => {
                    for record in records {
                        match record {
                            Record::SyncStart(start) => {
                                page.cursors.insert(start.database_id, start);
                            }
                            other => page.records.push(other),
                        }
                    }
                }
                Err(event) => page.errors.push(event),
            }
        }
        page
    }
}

impl fmt::Debug for Connector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connector")
            .field("host", &self.host)
            .field("connected", &self.live.is_some())
            .field("session", &"[REDACTED]")
            .finish()
    }
}

impl Connector {
    /// Keep what the socket and requests need from the cookies and the
    /// bootstrap page.
    pub fn new(cookies: &WebSessionCookies, bootstrap: &Bootstrap) -> Self {
        let page = &bootstrap.page;
        let params = page.sync_params();
        Self {
            host: bootstrap.host,
            cookie_header: cookies.cookie_header(),
            user_id: cookies.c_user().to_owned(),
            gateway_app_id: page.gateway().app_id().to_owned(),
            device_id: page.mqtt_client_id().to_owned(),
            sync_params: SyncParams {
                mailbox: params.mailbox().to_owned(),
                contact: params.contact().to_owned(),
                e2ee: params.e2ee().to_owned(),
            },
            lightspeed_version: page.lightspeed_version(),
            requests: RequestIdAllocator::new(),
            tasks: TaskIdAllocator::new(),
            time_ids: TimeIdGenerator::new(),
            page: PageSync::decode(page.initial_lightspeed()),
            live: None,
        }
    }

    /// The websocket upgrade request: URL with the `x-dgw-*` query and the
    /// cookie headers. It holds secrets; do not log it.
    pub fn connect_request(&self) -> Result<ConnectRequest, ConnectorError> {
        let logging_id = new_uuid_v4(&mut rand::thread_rng());
        let site = match self.host {
            WebHost::Facebook => GatewaySite::Facebook,
            WebHost::Messenger => GatewaySite::Messenger,
        };
        Ok(build_connect_request(&ConnectParams {
            site,
            auth_type: AuthType::FacebookWeb,
            gateway_app_id: &self.gateway_app_id,
            user_id: &self.user_id,
            device_id: &self.device_id,
            logging_id: Some(&logging_id),
            app_stream_group: None,
            cookie_header: &self.cookie_header,
            user_agent: BROWSER_USER_AGENT,
        })?)
    }

    /// Adopt an open transport and start a fresh gateway machine. Nothing is
    /// sent yet.
    pub fn connect(&mut self, transport: impl Transport + 'static) {
        self.live = Some(Live {
            transport: Box::new(transport),
            machine: GatewayMachine::new(GatewayConfig::default(), Instant::now()),
            pending: BTreeMap::new(),
            databases: BTreeMap::new(),
            encrypted_threads: BTreeSet::new(),
            dead: false,
        });
    }

    pub fn is_connected(&self) -> bool {
        self.live.is_some()
    }

    /// Open one persistent stream per initial sync database (1, 2 and 95),
    /// each carrying its sync request.
    pub fn request_initial_sync(&mut self) -> Result<(), ConnectorError> {
        let version = self.version()?;
        let epoch = self
            .time_ids
            .next_now()
            .map_err(|_| ConnectorError::Clock)?;
        let live = self.live.as_mut().ok_or(ConnectorError::NotConnected)?;
        let now = Instant::now();
        for database in INITIAL_DATABASES {
            let Some(mut sync) = DatabaseSync::initial(database) else {
                continue;
            };
            if let Some(start) = self.page.cursors.get(&database) {
                let channel = start
                    .sync_channel
                    .or_else(|| sync.sync_channel.map(|channel| channel.code()))
                    .unwrap_or(0);
                sync.advance(
                    start.current_cursor.as_deref().unwrap_or(""),
                    start.next_cursor.as_deref().unwrap_or(""),
                    start.send_sync_params,
                    channel,
                );
            }
            // Resuming without a cursor makes the gateway end the stream at once.
            if !sync.send_sync_params && sync.last_applied_cursor.is_none() {
                self.page.errors.push(ConnectorEvent::Error {
                    detail: format!("database {database} has no starting cursor from the page"),
                });
                continue;
            }
            let query = sync.query(&self.sync_params, epoch, version)?;
            let envelope = encode_request(
                &self.gateway_app_id,
                self.requests.next_id(),
                query.kind,
                &query.payload,
            )?;
            let (stream, _) = live
                .machine
                .open_persistent(b"", Some(envelope.as_bytes()), now)?;
            live.databases.insert(
                database,
                DatabaseState {
                    sync,
                    stream,
                    done: false,
                },
            );
        }
        flush(live);
        Ok(())
    }

    /// Queue a text message. The returned `otid` identifies it in
    /// [`ConnectorEvent::SendConfirmed`] and [`ConnectorEvent::SendFailed`].
    pub fn send_text(&mut self, thread_key: i64, text: &str) -> Result<i64, ConnectorError> {
        let otid = self
            .time_ids
            .next_now()
            .map_err(|_| ConnectorError::Clock)?;
        let task = SendTextMessage::new(thread_key, otid, text);
        self.open_task(&task, PendingKind::Send { otid })?;
        Ok(otid)
    }

    /// Mark a thread read up to now.
    pub fn mark_read(&mut self, thread_key: i64) -> Result<(), ConnectorError> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
            .ok_or(ConnectorError::Clock)?;
        self.open_task(&MarkThreadRead::new(thread_key, millis), PendingKind::Other)
    }

    /// Drive the connection once: fire timers, wait up to `budget` for a
    /// message, feed what arrived to the machine, and report the outcome.
    /// `now` is the caller's clock reading; it must not run backwards.
    pub fn poll(&mut self, now: Instant, budget: Duration) -> Vec<ConnectorEvent> {
        let mut out = Vec::new();
        let Some(mut live) = self.live.take() else {
            return out;
        };
        let started = Instant::now();
        out.append(&mut self.page.errors);
        let page_records = std::mem::take(&mut self.page.records);
        if !page_records.is_empty() {
            self.handle_records(&mut live, page_records, now, &mut out);
        }
        live.machine.handle_timeout(now);
        flush(&mut live);
        let mut wait = budget;
        if let Some(due) = live.machine.poll_timeout() {
            wait = wait.min(due.saturating_duration_since(now));
        }
        for index in 0..MAX_MESSAGES_PER_POLL {
            let timeout = if index == 0 { wait } else { Duration::ZERO };
            match live.transport.recv(timeout) {
                Ok(Some(bytes)) => {
                    let at = now + started.elapsed();
                    if let Err(error) = live.machine.receive_message(&bytes, at) {
                        out.push(error_event("gateway message", &error));
                    }
                }
                Ok(None) => break,
                Err(TransportError::Closed { code }) => {
                    live.machine.transport_closed(code);
                    break;
                }
                Err(error) => {
                    out.push(error_event("transport", &error));
                    live.machine.transport_closed(None);
                    break;
                }
            }
        }
        let at = now + started.elapsed();
        live.machine.handle_timeout(at);
        self.process_events(&mut live, at, &mut out);
        flush(&mut live);
        if live.dead {
            live.transport.close();
        } else {
            self.live = Some(live);
        }
        out
    }

    /// Close the socket and forget the connection.
    pub fn disconnect(&mut self) {
        if let Some(mut live) = self.live.take() {
            live.transport.close();
        }
    }

    fn version(&self) -> Result<i64, ConnectorError> {
        self.lightspeed_version
            .ok_or(ConnectorError::MissingBootstrapValue("lightspeed version"))
    }

    fn open_task(
        &mut self,
        task: &dyn crate::gateway::task::Task,
        kind: PendingKind,
    ) -> Result<(), ConnectorError> {
        let version = self.version()?;
        let epoch = self
            .time_ids
            .next_now()
            .map_err(|_| ConnectorError::Clock)?;
        let live = self.live.as_mut().ok_or(ConnectorError::NotConnected)?;
        let mut batch = TaskBatch::new();
        batch.push(task, self.tasks.next_id())?;
        let payload = batch.encode(epoch, version, None)?;
        let request_id = self.requests.next_id();
        let envelope = encode_request(
            &self.gateway_app_id,
            request_id,
            RequestType::Tasks,
            &payload,
        )?;
        let stream = live.machine.open_one_off(
            envelope.as_bytes(),
            OneOffMode::AwaitResponse,
            Instant::now(),
        )?;
        live.pending.insert(stream, Pending { request_id, kind });
        flush(live);
        Ok(())
    }

    fn process_events(&mut self, live: &mut Live, now: Instant, out: &mut Vec<ConnectorEvent>) {
        while let Some(event) = live.machine.poll_event() {
            match event {
                Event::Response { stream, payload } => {
                    let pending = live.pending.remove(&stream);
                    let expected = pending.as_ref().map(|pending| pending.request_id);
                    self.handle_payload(live, payload.as_bytes(), expected, now, out);
                }
                Event::Data {
                    stream,
                    payload,
                    ack_id,
                } => {
                    self.handle_payload(live, payload.as_bytes(), None, now, out);
                    if let Some(ack_id) = ack_id {
                        let _ = live.machine.acknowledge(stream, ack_id);
                    }
                }
                Event::Failed { stream, error } => match live.pending.remove(&stream) {
                    Some(Pending {
                        kind: PendingKind::Send { otid },
                        ..
                    }) => out.push(ConnectorEvent::SendFailed {
                        otid,
                        reason: format!("stream failed: {error:?}"),
                    }),
                    Some(_) => out.push(error_event("task stream", &error)),
                    None => out.push(error_event("stream", &error)),
                },
                Event::Closed { stream, reason } => {
                    out.push(error_event("stream closed", &(stream, reason)));
                }
                Event::Drain { .. } => out.push(ConnectorEvent::Draining),
                Event::Fatal(fatal) => {
                    live.dead = true;
                    out.push(ConnectorEvent::Disconnected {
                        permanent: is_permanent(fatal),
                    });
                }
                Event::Established { .. }
                | Event::Acked { .. }
                | Event::AckTimedOut { .. }
                | Event::Delivered { .. }
                | Event::Diagnostic(_) => {}
            }
        }
    }

    /// Parse one gateway response envelope, decode its LightSpeed payload
    /// and turn the records into events.
    fn handle_payload(
        &mut self,
        live: &mut Live,
        bytes: &[u8],
        expected_request: Option<u16>,
        now: Instant,
        out: &mut Vec<ConnectorEvent>,
    ) {
        let envelope = match parse_publish_response(bytes) {
            Ok(envelope) => envelope,
            Err(error) => return out.push(error_event("response envelope", &error)),
        };
        if let Some(id) = expected_request
            && envelope.request_id().is_some()
            && !envelope.answers(id)
        {
            return out.push(ConnectorEvent::Error {
                detail: "response request id does not match".into(),
            });
        }
        let Some(payload) = envelope.payload() else {
            return;
        };
        let records = lightspeed::decode_payload(payload, envelope.dependencies())
            .map_err(|error| error_event("lightspeed payload", &error))
            .and_then(|decoded| {
                lightspeed::records(&decoded)
                    .map_err(|error| error_event("lightspeed record", &error))
            });
        match records {
            Ok(records) => self.handle_records(live, records, now, out),
            Err(event) => out.push(event),
        }
    }

    fn handle_records(
        &mut self,
        live: &mut Live,
        records: Vec<Record>,
        now: Instant,
        out: &mut Vec<ConnectorEvent>,
    ) {
        let mut skipped = 0;
        for record in &records {
            match record {
                Record::Thread(thread) if thread.encryption() == ThreadEncryption::EndToEnd => {
                    live.encrypted_threads.insert(thread.thread_key);
                    skipped += 1;
                }
                Record::ThreadMovedToEncrypted { thread_key } => {
                    live.encrypted_threads.insert(*thread_key);
                    skipped += 1;
                }
                _ => {}
            }
        }
        let encrypted = &live.encrypted_threads;
        let kept: Vec<Record> = records
            .into_iter()
            .filter(|record| match record {
                Record::Message(message) => !encrypted.contains(&message.thread_key),
                Record::MessageUnsent(message) => !encrypted.contains(&message.thread_key),
                Record::MessageDeleted(message) => !encrypted.contains(&message.thread_key),
                Record::Attachment(attachment) => !attachment
                    .thread_key
                    .is_some_and(|key| encrypted.contains(&key)),
                _ => true,
            })
            .collect();
        let mut derived = Vec::new();
        for record in &kept {
            match record {
                Record::SendConfirmed(confirmation) => {
                    match confirmation.offline_threading_id.parse::<i64>() {
                        Ok(otid) => derived.push(ConnectorEvent::SendConfirmed {
                            otid,
                            message_id: confirmation.message_id.clone(),
                        }),
                        Err(_) => derived.push(ConnectorEvent::Error {
                            detail: "send confirmation with a non-numeric otid".into(),
                        }),
                    }
                }
                Record::SendFailed(failure) => {
                    if let Ok(otid) = failure.offline_threading_id.parse::<i64>() {
                        derived.push(ConnectorEvent::SendFailed {
                            otid,
                            reason: failure
                                .message
                                .clone()
                                .unwrap_or_else(|| "marked failed by the server".into()),
                        });
                    }
                }
                Record::Task(TaskSignal::Failed(failure)) => {
                    if let Some(otid) = failure
                        .offline_threading_id
                        .as_deref()
                        .and_then(|id| id.parse::<i64>().ok())
                    {
                        derived.push(ConnectorEvent::SendFailed {
                            otid,
                            reason: failure
                                .message
                                .clone()
                                .unwrap_or_else(|| "task failed".into()),
                        });
                    }
                }
                Record::SyncStart(start) => self.advance_sync(live, start, now, &mut derived),
                Record::SyncFailed(failure) => derived.push(ConnectorEvent::Error {
                    detail: format!("sync of database {} failed", failure.database_id),
                }),
                _ => {}
            }
        }
        out.push(ConnectorEvent::Records {
            records: kept,
            encrypted_threads_skipped: skipped,
        });
        out.append(&mut derived);
    }

    /// Follow a sync transaction: ask for the next page, or report the
    /// database as synced.
    fn advance_sync(
        &mut self,
        live: &mut Live,
        start: &lightspeed::SyncTransactionStart,
        now: Instant,
        out: &mut Vec<ConnectorEvent>,
    ) {
        let Some(state) = live.databases.get_mut(&start.database_id) else {
            return;
        };
        if state.done {
            return;
        }
        let current = start.current_cursor.as_deref().unwrap_or("");
        let next = start.next_cursor.as_deref().unwrap_or("");
        let channel = start
            .sync_channel
            .or_else(|| state.sync.sync_channel.map(|channel| channel.code()))
            .unwrap_or(0);
        let more = state
            .sync
            .advance(current, next, start.send_sync_params, channel);
        if !more {
            state.done = true;
            out.push(ConnectorEvent::Synced {
                database: start.database_id,
                cursor: state.sync.last_applied_cursor.clone(),
            });
            return;
        }
        let stream = state.stream;
        let sent = self.version().and_then(|version| {
            let epoch = self
                .time_ids
                .next_now()
                .map_err(|_| ConnectorError::Clock)?;
            let query = state.sync.query(&self.sync_params, epoch, version)?;
            let envelope = encode_request(
                &self.gateway_app_id,
                self.requests.next_id(),
                query.kind,
                &query.payload,
            )?;
            live.machine.send(stream, envelope.as_bytes(), now)?;
            Ok(())
        });
        if let Err(error) = sent {
            out.push(error_event("sync follow-up", &error));
        }
    }
}

fn is_permanent(fatal: FatalError) -> bool {
    fatal.disposition() == Disposition::Permanent
}

fn error_event(what: &str, error: &dyn fmt::Debug) -> ConnectorEvent {
    ConnectorEvent::Error {
        detail: format!("{what}: {error:?}"),
    }
}

/// Send everything the machine has queued. A failed send ends the connection.
fn flush(live: &mut Live) {
    while let Some(bytes) = live.machine.poll_transmit() {
        if live.transport.send(bytes).is_err() {
            live.machine.transport_closed(None);
            return;
        }
    }
}
