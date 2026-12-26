//! The connector: bootstrap config, gateway machine and request IDs behind
//! a small blocking API.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use zeroize::Zeroizing;

#[cfg(feature = "shape-recorder")]
use crate::lightspeed::shape;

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
        sync::{DATABASE_MAILBOX, DatabaseSync, INITIAL_DATABASES, SyncParams},
        task::{MarkThreadRead, ModifyMessage, SendReaction, SendTextMessage, TaskBatch},
    },
    lightspeed::{
        self, ReactionAction, Record, SyncTransactionStart, TaskSignal, ThreadEncryption,
    },
    mention::Mention,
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

/// The gateway accepted, explicitly rejected, or did not conclusively answer a reaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReactionOutcome {
    Confirmed,
    Rejected,
    Unconfirmed,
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
    SendConfirmed { otid: i64, message_id: String },
    SendFailed {
        otid: i64,
        /// False for a transport error with unknown delivery.
        rejected: bool,
        reason: String,
    },
    /// The question from [`Connector::request_presence`] was answered, or it was not.
    PresenceAnswered { task_id: i64, answered: bool },
    /// Identified by task ID because reactions have no optimistic message ID.
    ReactionResult {
        task_id: i64,
        outcome: ReactionOutcome,
    },
    /// Explicit rejection or transport loss. Success requires the actual
    /// edit/tombstone, which can also arrive on a later sync push.
    ModificationFailed { task_id: i64, rejected: bool },
    /// A sync database has no more pages.
    Synced {
        database: i64,
        cursor: Option<String>,
    },
    /// The server asked the client to reconnect soon.
    Draining,
    /// Something malformed or unexpected. The connection stays usable.
    Error { detail: String },
    /// The connection ended. When `permanent` is false, reconnect with
    /// backoff; otherwise the session needs a new sign-in.
    Disconnected { permanent: bool },
    /// The answer to [`Connector::search_people`]. `None` means the search
    /// failed or could not be read.
    PeopleFound {
        task_id: i64,
        people: Option<Vec<crate::lightspeed::Person>>,
    },
    /// The answer to one of the create-chat requests.
    ChatRequest {
        task_id: i64,
        outcome: super::people::ChatOutcome,
        /// Labels of follow-up tasks the server asked for. None is run.
        followups: Vec<i64>,
    },
    /// The answer to [`Connector::search_messages`]. `None` means the search
    /// failed or could not be read.
    MessagesFound {
        task_id: i64,
        page: Option<crate::lightspeed::MessageSearchPage>,
    },
    /// The answer to [`Connector::fetch_thread_attachments`]. `None` means the request failed,
    /// went unanswered or could not be read. These rows are for one screen: nothing of the
    /// answer arrives as [`ConnectorEvent::Records`].
    MediaFound {
        task_id: i64,
        page: Option<crate::lightspeed::ThreadMediaPage>,
    },
    /// The task from one of the older-history requests finished. The rows
    /// themselves arrive as [`ConnectorEvent::Records`], before this event or
    /// on a later sync push.
    HistoryAnswered { task_id: i64, accepted: bool },
    /// The answer to [`Connector::remove_message`].
    RemovalResult {
        task_id: i64,
        outcome: super::people::ChatOutcome,
    },
    /// The answer to one chat-management request. See [`Connector::rename_thread`] and its
    /// neighbours.
    ManageResult {
        task_id: i64,
        outcome: super::people::ChatOutcome,
        /// The real key of a newly created group, when the answer names it.
        created: Option<i64>,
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
            Self::SendConfirmed { .. } => f.debug_struct("SendConfirmed").finish_non_exhaustive(),
            Self::SendFailed { reason, .. } => f
                .debug_struct("SendFailed")
                .field("reason_bytes", &reason.len())
                .finish(),
            Self::ReactionResult { outcome, .. } => {
                f.debug_tuple("ReactionResult").field(outcome).finish()
            }
            Self::ModificationFailed { rejected, .. } => f
                .debug_struct("ModificationFailed")
                .field("rejected", rejected)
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
            Self::PeopleFound { people, .. } => f
                .debug_struct("PeopleFound")
                .field("count", &people.as_ref().map(Vec::len))
                .finish(),
            Self::MessagesFound { page, .. } => {
                f.debug_struct("MessagesFound").field("page", page).finish()
            }
            Self::MediaFound { page, .. } => f.debug_struct("MediaFound").field("page", page).finish(),
            Self::HistoryAnswered { accepted, .. } => {
                f.debug_tuple("HistoryAnswered").field(accepted).finish()
            }
            Self::ChatRequest { outcome, .. } => {
                f.debug_tuple("ChatRequest").field(outcome).finish()
            }
            Self::RemovalResult { outcome, .. } => {
                f.debug_tuple("RemovalResult").field(outcome).finish()
            }
            Self::ManageResult { outcome, .. } => {
                f.debug_tuple("ManageResult").field(outcome).finish()
            }
            Self::PresenceAnswered { answered, .. } => {
                f.debug_tuple("PresenceAnswered").field(answered).finish()
            }
        }
    }
}

pub(super) enum PendingKind {
    Send {
        otid: i64,
    },
    Reaction {
        thread_key: i64,
        actor_id: i64,
        message_id: String,
    },
    Modification,
    /// One message removed for this account.
    Removal,
    Search,
    /// Kept to tell this search's rows from any other.
    MessageSearch {
        thread_key: Option<i64>,
        query: zeroize::Zeroizing<String>,
    },
    Chat {
        user_id: i64,
    },
    History,
    /// One page of a chat's attachments. Its answer is read apart from the inbox.
    /// Joining a group by its link.
    Join,
    Media {
        thread_key: i64,
    },
    /// `thread_key` is the temporary key for a new group.
    Manage {
        thread_key: i64,
    },
    /// Who is active was asked. Not a send, and its loss is no error.
    Presence,
    /// Its answer counts only through the status row for this contact.
    Block {
        contact_id: i64,
        block: bool,
    },
    /// Its answer counts by the task's own signal; see `restrict_answered`.
    Restrict,
    Other,
}

struct Pending {
    task_id: i64,
    request_id: u16,
    kind: PendingKind,
    #[cfg(feature = "shape-recorder")]
    source: shape::Source,
}

impl Pending {
    fn reaction_result(&self, records: &[Record]) -> Option<ConnectorEvent> {
        let PendingKind::Reaction {
            thread_key,
            actor_id,
            message_id,
        } = &self.kind
        else {
            return None;
        };
        let mut outcome = ReactionOutcome::Unconfirmed;
        for record in records {
            let result = match record {
                Record::Task(TaskSignal::Completed { task_id, success })
                    if *task_id == self.task_id =>
                {
                    *success
                }
                Record::Task(TaskSignal::Failed(f)) if f.task_id == self.task_id => false,
                Record::Task(TaskSignal::Error(e)) if e.task_id == self.task_id => false,
                Record::Reaction(r)
                    if r.thread_key == *thread_key
                        && r.actor_id == *actor_id
                        && r.message_id == *message_id
                        && matches!(r.action, ReactionAction::Replaced) =>
                {
                    true
                }
                _ => continue,
            };
            if !result {
                outcome = ReactionOutcome::Rejected;
                break;
            }
            outcome = ReactionOutcome::Confirmed;
        }
        Some(ConnectorEvent::ReactionResult {
            task_id: self.task_id,
            outcome,
        })
    }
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
    mailbox: super::mailbox::Mailbox,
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
    pub(super) time_ids: TimeIdGenerator,
    /// See [`Self::name_next`].
    named: Option<i64>,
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
                .map_err(|error| {
                    #[cfg(feature = "shape-recorder")]
                    shape::table().unreadable(shape::Source::Other, shape::Stage::Page,
                        shape::decode_error_name(&error), payload.payload_json().len());
                    error_event("page payload", &error)
                })
                .and_then(|decoded| {
                    #[cfg(feature = "shape-recorder")]
                    shape::table().calls(shape::Source::Other, &decoded.calls);
                    lightspeed::records(&decoded)
                        .map_err(|error| {
                            #[cfg(feature = "shape-recorder")]
                            shape::table().unreadable(shape::Source::Other, shape::Stage::Record,
                                "RecordError", payload.payload_json().len());
                            error_event("page record", &error)
                        })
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
            named: None,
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
            mailbox: Default::default(),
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
            // Some bootstrap pages omit the prefetched mailbox and database 95.
            // A null cursor ends a resume stream immediately. Start a fresh sync
            // on that database's channel so it can also receive later pushes.
            if sync.last_applied_cursor.is_none() {
                sync.send_sync_params = true;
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

    /// The ID the next message goes out with, for one that is tried again: the server and everyone in the chat
    /// know it by that ID, so that it stands there once however often it is sent.
    pub fn name_next(&mut self, otid: Option<i64>) {
        self.named = otid;
    }

    fn next_otid(&mut self) -> Result<i64, ConnectorError> {
        match self.named.take() {
            Some(otid) => Ok(otid),
            None => self.time_ids.next_now().map_err(|_| ConnectorError::Clock),
        }
    }

    /// Queue a text message. The returned `otid` identifies it in
    /// [`ConnectorEvent::SendConfirmed`] and [`ConnectorEvent::SendFailed`].
    pub fn send_text(&mut self, thread_key: i64, text: &str) -> Result<i64, ConnectorError> {
        self.send_message(thread_key, text, None, None, &[])
    }

    /// Text or a reply with "@Name" spans that must fit `text` exactly.
    pub fn send_mention(
        &mut self,
        thread_key: i64,
        text: &str,
        reply: Option<&str>,
        mentions: &[Mention],
    ) -> Result<i64, ConnectorError> {
        self.send_message(thread_key, text, None, reply, mentions)
    }

    pub fn send_attachment(&mut self, thread_key: i64, fbid: i64) -> Result<i64, ConnectorError> {
        self.send_captioned_attachment(thread_key, fbid, "", None)
    }

    /// Keep the optional caption, the message replied to and the uploaded file in the same send task.
    pub fn send_captioned_attachment(&mut self, thread_key: i64, fbid: i64, caption: &str, reply: Option<&str>)
        -> Result<i64, ConnectorError> {
        self.send_message(thread_key, caption, Some(fbid), reply, &[])
    }

    /// One emoji sent `size` (1 to 3) times larger. Unverified live.
    pub fn send_large_emoji(&mut self, thread_key: i64, emoji: &str, size: u8) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let otid = self.next_otid()?;
        let task = SendTextMessage::new(thread_key, otid, emoji).large(size);
        self.open_task(&task, PendingKind::Send { otid })?;
        Ok(otid)
    }

    /// Pass on a saved message of a plain chat. The server copies it. Unverified live.
    pub fn forward_message(&mut self, thread_key: i64, message_id: &str) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let otid = self.next_otid()?;
        let task = SendTextMessage::forwarding(thread_key, otid, message_id);
        self.open_task(&task, PendingKind::Send { otid })?;
        Ok(otid)
    }

    pub fn send_sticker(&mut self, thread_key: i64, sticker: i64, reply: Option<&str>) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let otid = self.next_otid()?;
        let mut task = SendTextMessage::new(thread_key, otid, "").with_sticker(sticker);
        if let Some(target) = reply {
            task = task.replying_to(target);
        }
        self.open_task(&task, PendingKind::Send { otid })?;
        Ok(otid)
    }

    pub fn send_reply(
        &mut self,
        thread_key: i64,
        message_id: &str,
        text: &str,
    ) -> Result<i64, ConnectorError> {
        self.send_message(thread_key, text, None, Some(message_id), &[])
    }

    /// This check also covers a cutover arriving while an upload was in flight.
    /// A caller must independently check the stored thread type before submitting.
    pub fn allows_plain(&self, thread_key: i64) -> bool {
        thread_key > 0
            && self
                .live
                .as_ref()
                .is_some_and(|live| !live.dead && !live.encrypted_threads.contains(&thread_key))
    }

    /// Only for what an encrypted chat does with the same tasks as a plain one: a
    /// group's name and photo, and a chat's nicknames, quick emoji, theme and
    /// archive. Everything else goes through [`Self::check_plain`].
    pub(super) fn check_chat(
        &self,
        thread_key: i64,
        encrypted: bool,
    ) -> Result<(), ConnectorError> {
        if !encrypted {
            return self.check_plain(thread_key);
        }
        match &self.live {
            Some(live) if !live.dead && thread_key > 0 => Ok(()),
            Some(_) => Err(RequestError::InvalidThreadKey.into()),
            None => Err(ConnectorError::NotConnected),
        }
    }

    pub(super) fn check_plain(&self, thread_key: i64) -> Result<(), ConnectorError> {
        if self.live.is_none() {
            return Err(ConnectorError::NotConnected);
        }
        if !self.allows_plain(thread_key) {
            return Err(RequestError::InvalidThreadKey.into());
        }
        Ok(())
    }

    fn send_message(
        &mut self,
        thread_key: i64,
        text: &str,
        fbid: Option<i64>,
        reply: Option<&str>,
        mentions: &[Mention],
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let otid = self.next_otid()?;
        let mut task = SendTextMessage::new(thread_key, otid, text).mentioning(mentions);
        if let Some(fbid) = fbid {
            task = task.with_attachments(vec![fbid]);
        }
        if let Some(target) = reply {
            task = task.replying_to(target);
        }
        self.open_task(&task, PendingKind::Send { otid })?;
        Ok(otid)
    }

    /// Returns the task ID and the timestamp used for ordering a confirmed update.
    pub fn send_reaction(
        &mut self,
        thread_key: i64,
        message_id: &str,
        reaction: &str,
    ) -> Result<(i64, i64), ConnectorError> {
        self.check_plain(thread_key)?;
        let actor_id = self
            .user_id
            .parse::<i64>()
            .map_err(|_| ConnectorError::InvalidSession)?;
        let timestamp_ms = wall_millis()?;
        let task = SendReaction {
            thread_key,
            timestamp_ms,
            message_id,
            actor_id,
            reaction,
        };
        let task_id = self.open_task(
            &task,
            PendingKind::Reaction {
                thread_key,
                actor_id,
                message_id: message_id.into(),
            },
        )?;
        Ok((task_id, timestamp_ms))
    }

    /// Edit (Some) or unsend (None) one verified, account-owned message.
    pub fn modify_message(
        &mut self,
        thread_key: i64,
        id: &str,
        replacement: Option<&str>,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = match replacement {
            Some(text) => ModifyMessage::Edit { id, text },
            None => ModifyMessage::Unsend { id },
        };
        self.open_task(&task, PendingKind::Modification)
    }

    /// Mark a thread read up to now.
    pub fn mark_read(&mut self, thread_key: i64) -> Result<(), ConnectorError> {
        self.mark_read_through(thread_key, wall_millis()?)
    }

    /// Mark only through the visible head. Newer arrivals stay unread.
    pub fn mark_read_through(
        &mut self,
        thread_key: i64,
        watermark: i64,
    ) -> Result<(), ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(
            &MarkThreadRead::new(thread_key, watermark),
            PendingKind::Other,
        )
        .map(|_| ())
    }

    /// Presence is a type-4 stateless task, with no task ID, queue or result.
    pub fn send_typing(
        &mut self,
        thread_key: i64,
        group: bool,
        typing: bool,
    ) -> Result<(), ConnectorError> {
        self.check_plain(thread_key)?;
        let fields = serde_json::json!({
            "thread_key":thread_key, "is_group_thread":i64::from(group), "is_typing":i64::from(typing),
            "attribution":0,"sync_group":1,"thread_type":if group {2} else {1}
        });
        let payload = serde_json::json!({"label":"3","payload":fields.to_string(),"version":self.version()?.to_string()});
        let envelope = encode_request(
            &self.gateway_app_id,
            self.requests.next_id(),
            RequestType::StatelessTask,
            &payload.to_string(),
        )?;
        let live = self.live.as_mut().ok_or(ConnectorError::NotConnected)?;
        live.machine
            .open_one_off(envelope.as_bytes(), OneOffMode::NoReply, Instant::now())?;
        flush(live);
        Ok(())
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
            self.handle_records(&mut live, page_records, false, now, &mut out);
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
        if !live.dead && let Some(state) = live.databases.get(&DATABASE_MAILBOX).filter(|s| s.done) {
            live.mailbox.dispatch(at, || {
                let mut sync = DatabaseSync::initial(DATABASE_MAILBOX)?;
                sync.send_sync_params = true;
                let epoch = self.time_ids.next_now().ok()?;
                let query = sync.query(&self.sync_params, epoch, self.version().ok()?).ok()?;
                let request = self.requests.next_id();
                let envelope = encode_request(&self.gateway_app_id, request, query.kind, &query.payload).ok()?;
                live.machine.send(state.stream, envelope.as_bytes(), at).ok()?;
                Some(i64::from(request))
            });
        }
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

    /// The last sync cursor applied for a database, as the reference attaches
    /// to history requests. Empty before the first one.
    pub(super) fn sync_cursor(&self, database: i64) -> String {
        self.live
            .as_ref()
            .and_then(|live| live.databases.get(&database))
            .and_then(|state| state.sync.last_applied_cursor.clone())
            .unwrap_or_default()
    }

    pub(super) fn open_task(
        &mut self,
        task: &dyn crate::gateway::task::Task,
        kind: PendingKind,
    ) -> Result<i64, ConnectorError> {
        let version = self.version()?;
        let epoch = self
            .time_ids
            .next_now()
            .map_err(|_| ConnectorError::Clock)?;
        let live = self.live.as_mut().ok_or(ConnectorError::NotConnected)?;
        let mut batch = TaskBatch::new();
        let task_id = self.tasks.next_id();
        batch.push(task, task_id)?;
        #[cfg(feature = "shape-recorder")]
        let source = shape::Source::of_task(task.label());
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
        live.pending.insert(
            stream,
            Pending {
                task_id,
                request_id,
                kind,
                #[cfg(feature = "shape-recorder")]
                source,
            },
        );
        flush(live);
        Ok(task_id)
    }

    fn process_events(&mut self, live: &mut Live, now: Instant, out: &mut Vec<ConnectorEvent>) {
        while let Some(event) = live.machine.poll_event() {
            match event {
                Event::Response { stream, payload } => {
                    let pending = live.pending.remove(&stream);
                    self.handle_payload(live, stream, payload.as_bytes(), pending.as_ref(), now, out);
                }
                Event::Data {
                    stream,
                    payload,
                    ack_id,
                } => {
                    self.handle_payload(live, stream, payload.as_bytes(), None, now, out);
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
                        rejected: false,
                        reason: format!("stream failed: {error:?}"),
                    }),
                    Some(Pending {
                        kind: PendingKind::Reaction { .. },
                        task_id,
                        ..
                    }) => {
                        out.push(ConnectorEvent::ReactionResult {
                            task_id,
                            outcome: ReactionOutcome::Unconfirmed,
                        });
                    }
                    Some(Pending {
                        kind: PendingKind::Modification,
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::ModificationFailed {
                        task_id,
                        rejected: false,
                    }),
                    Some(Pending {
                        kind: PendingKind::Removal,
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::RemovalResult {
                        task_id,
                        outcome: super::people::ChatOutcome::Unanswered,
                    }),
                    Some(Pending {
                        kind: PendingKind::Search,
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::PeopleFound {
                        task_id,
                        people: None,
                    }),
                    Some(Pending {
                        kind: PendingKind::MessageSearch { .. },
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::MessagesFound {
                        task_id,
                        page: None,
                    }),
                    Some(Pending {
                        kind: PendingKind::Chat { .. },
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::ChatRequest {
                        task_id,
                        outcome: super::people::ChatOutcome::Unanswered,
                        followups: Vec::new(),
                    }),
                    Some(Pending {
                        kind: PendingKind::History,
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::HistoryAnswered {
                        task_id,
                        accepted: false,
                    }),
                    Some(Pending {
                        kind: PendingKind::Media { .. },
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::MediaFound {
                        task_id,
                        page: None,
                    }),
                    Some(Pending {
                        kind: PendingKind::Manage { .. }
                            | PendingKind::Block { .. }
                            | PendingKind::Restrict
                            | PendingKind::Join,
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::ManageResult {
                        task_id,
                        outcome: super::people::ChatOutcome::Unanswered,
                        created: None,
                    }),
                    Some(Pending {
                        kind: PendingKind::Presence,
                        task_id,
                        ..
                    }) => out.push(ConnectorEvent::PresenceAnswered {
                        task_id,
                        answered: false,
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
        stream: StreamId,
        bytes: &[u8],
        pending: Option<&Pending>,
        now: Instant,
        out: &mut Vec<ConnectorEvent>,
    ) {
        // The answer to an attachments request never reaches the record pipeline, so it can
        // make no message and move no unread count, history range or notification.
        if let Some(Pending {
            kind: PendingKind::Media { thread_key },
            task_id,
            request_id,
            ..
        }) = pending
        {
            out.push(super::media::found(*task_id, *request_id, *thread_key, bytes));
            return;
        }
        #[cfg(feature = "shape-recorder")]
        let source = pending.map_or(shape::Source::Other, |p| p.source);
        let mut refresh = false;
        let decoded = (|| {
            let envelope = parse_publish_response(bytes).map_err(|e| {
                #[cfg(feature = "shape-recorder")]
                shape::table().unreadable(source, shape::Stage::Envelope,
                    super::envelope_error_name(&e), bytes.len());
                error_event("response envelope", &e)
            })?;
            if let Some(p) = pending
                && (envelope.request_id().is_some()
                    || matches!(
                        p.kind,
                        PendingKind::Reaction { .. }
                            | PendingKind::Modification
                            | PendingKind::Removal
                            | PendingKind::Chat { .. }
                            | PendingKind::Manage { .. }
                            | PendingKind::Block { .. }
                            | PendingKind::Restrict
                            | PendingKind::Join
                            | PendingKind::Presence
                    ))
                && !envelope.answers(p.request_id)
            {
                return Err(ConnectorEvent::Error {
                    detail: "response request id does not match".into(),
                });
            }
            let Some(payload) = envelope.payload() else {
                return Ok(None);
            };
            let steps = lightspeed::decode_payload(payload, envelope.dependencies()).map_err(|e| {
                #[cfg(feature = "shape-recorder")]
                shape::table().unreadable(source, shape::Stage::Payload,
                    shape::decode_error_name(&e), bytes.len());
                error_event("lightspeed payload", &e)
            })?;
            #[cfg(feature = "shape-recorder")]
            shape::table().calls(source, &steps.calls);
            let parsed = lightspeed::records(&steps).map(Some).map_err(|e| {
                #[cfg(feature = "shape-recorder")]
                shape::table().unreadable(source, shape::Stage::Record, "RecordError", bytes.len());
                error_event("lightspeed record", &e)
            });
            if live.databases.get(&DATABASE_MAILBOX).is_some_and(|db| db.stream == stream) {
                refresh = envelope.request_id().is_some_and(|id|
                    live.mailbox.answered(id, parsed.is_ok(), now));
                // A cursor resume can itself answer with a sequence-only
                // transaction. It must not start another snapshot.
                if !refresh && let Ok(Some(records)) = &parsed {
                    live.mailbox.observe(records, now);
                }
            }
            parsed
        })();
        // A different stream, a missing request ID or an undecodable answer cannot
        // acknowledge an optimistic reaction. Never treat removal from a queue as success.
        let records = decoded
            .as_ref()
            .ok()
            .and_then(Option::as_deref)
            .unwrap_or_default();
        let reaction = pending.and_then(|p| p.reaction_result(records));
        if let Some(Pending {
            kind: PendingKind::Modification,
            task_id,
            ..
        }) = pending
        {
            let rejected = records.iter().any(|r| match r {
                Record::Task(TaskSignal::Completed {
                    task_id: id,
                    success: false,
                }) => id == task_id,
                Record::Task(TaskSignal::Failed(f)) => f.task_id == *task_id,
                Record::Task(TaskSignal::Error(e)) => e.task_id == *task_id,
                _ => false,
            });
            if rejected || decoded.is_err() {
                out.push(ConnectorEvent::ModificationFailed {
                    task_id: *task_id,
                    rejected,
                });
            }
        }
        // Read before the records move on; an unreadable answer reads as none.
        let answered = decoded.as_ref().ok().and_then(Option::as_deref);
        let people = pending.and_then(|p| match p.kind {
            PendingKind::MessageSearch {
                thread_key,
                ref query,
            } => Some(super::search::found(p.task_id, thread_key, query, answered)),
            PendingKind::Removal => Some(super::manage::removal_answered(p.task_id, answered)),
            PendingKind::Search => Some(super::people::found(p.task_id, answered)),
            PendingKind::Chat { user_id } => {
                Some(super::people::answered(p.task_id, user_id, answered))
            }
            PendingKind::History => Some(super::history::answered(p.task_id, answered)),
            PendingKind::Join => Some(super::join::answered(p.task_id, answered)),
            PendingKind::Manage { thread_key } => {
                Some(super::manage::answered(p.task_id, thread_key, answered))
            }
            PendingKind::Presence => Some(super::presence::answered(p.task_id, answered)),
            PendingKind::Block { contact_id, block } => Some(super::manage::block_answered(
                p.task_id, contact_id, block, answered,
            )),
            PendingKind::Restrict => Some(super::manage::restrict_answered(p.task_id, answered)),
            _ => None,
        });
        match decoded {
            Ok(Some(mut records)) => {
                // Search rows are names for one screen, not inbox state.
                records.retain(|record| {
                    !lightspeed::is_search_row(record) && !lightspeed::is_message_search_row(record)
                });
                self.handle_records(live, records, refresh, now, out)
            }
            Ok(None) => (),
            Err(event) => out.push(event),
        }
        out.extend(reaction);
        out.extend(people);
    }

    fn handle_records(
        &mut self,
        live: &mut Live,
        records: Vec<Record>,
        refresh: bool,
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
                Record::ThreadVerified(thread)
                    if thread
                        .thread_type
                        .is_some_and(|kind| kind.is_end_to_end_encrypted()) =>
                {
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
                Record::Reaction(r) => !encrypted.contains(&r.thread_key),
                Record::Typing(t) => !encrypted.contains(&t.thread_key),
                Record::ReadReceipt(r) => !encrypted.contains(&r.thread_key),
                Record::DeliveryReceipt(r) => !encrypted.contains(&r.thread_key),
                Record::Message(message) => !encrypted.contains(&message.thread_key),
                Record::MessageRange(range) => !encrypted.contains(&range.thread_key),
                Record::MessageRangeLimit(limit) => !encrypted.contains(&limit.thread_key),
                Record::MessageUnsent(message) => !encrypted.contains(&message.thread_key),
                Record::MessageDeleted(message) => !encrypted.contains(&message.thread_key),
                Record::MessagePinned(pin) => !encrypted.contains(&pin.thread_key),
                Record::PinsCleared { thread_key } => !encrypted.contains(thread_key),
                Record::Poll(row) => !row.thread_key.is_some_and(|key| encrypted.contains(&key)),
                Record::Attachment(attachment) => !attachment
                    .thread_key
                    .is_some_and(|key| encrypted.contains(&key)),
                Record::AttachmentCta(cta) => !encrypted.contains(&cta.thread_key),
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
                            rejected: true,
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
                            rejected: true,
                            reason: failure
                                .message
                                .clone()
                                .unwrap_or_else(|| "task failed".into()),
                        });
                    }
                }
                Record::SyncStart(start) => self.advance_sync(live, start, refresh, now, &mut derived),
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
        refresh: bool,
        now: Instant,
        out: &mut Vec<ConnectorEvent>,
    ) {
        let Some(state) = live.databases.get_mut(&start.database_id) else {
            return;
        };
        let refreshing = refresh && start.database_id == DATABASE_MAILBOX;
        if state.done && !refreshing {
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
            if refreshing {
                return;
            }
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
            let request = self.requests.next_id();
            let envelope = encode_request(&self.gateway_app_id, request, query.kind, &query.payload)?;
            live.machine.send(stream, envelope.as_bytes(), now)?;
            if refreshing {
                live.mailbox.resume(request, next, now);
            }
            Ok(())
        });
        if let Err(error) = sent {
            out.push(error_event("sync follow-up", &error));
        }
    }
}

fn wall_millis() -> Result<i64, ConnectorError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .ok_or(ConnectorError::Clock)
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
