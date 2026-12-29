//! The end-to-end encrypted chat client inside the web session.
//!
//! One extra thread, started after the web session has loaded its bootstrap page. It reuses
//! that page and the same cookies. The device state lives in an encrypted file
//! ([`crate::e2ee_store`]). Nothing here registers a device unless Java asks for it, once, after
//! the person tapped the button. A message is sent only when Java asks for one and the session was
//! started with sending allowed; see [`Shared::queue_e2ee_text`] for the at-most-once rule.
//!
//! Java sees only [`E2eeStatus`]: a phase, a registered flag, counters, one error code and a few
//! short error details. Message text never leaves this module except into the inbox database.

use crate::{
    e2ee_group_lines::Capture,
    e2ee_poll_votes,
    e2ee_store::{EncryptedFileStore, KEY_BYTES, StoreFailure},
    web_connector::{self, Shared, lock},
};
use messenger_core::sqlite::inbox::{ChangeOutcome, ChatTimer, Ephemeral, HeldVote, InboxChange, InboxMessage, InboxStore, MAX_CHANGES, MAX_EMOJI_BYTES, MAX_LIFETIME_SECS, MAX_MENTIONS, MentionSpan, MessageKind, MessageMentions,
    MessageTimer, Readable, ReplyLink, StoredContact, StoredPlace, StoredPoll, ThreadPeer};
use messenger_e2ee::{
    activity::ChatActivity,
    call_notice::{CallNotice, CallState},
    client::{Client, ClientConfig, ClientError},
    device::{DeviceState, RegistrationStatus},
    diagnostics::Phase as ClientPhase,
    events::{ClientClose, ClientEvent, DecryptFailed, IncomingMessage, OfflineStage},
    group_notice::GroupNotice,
    failure::Action,
    http::ReqwestPost,
    prekeys::Activity,
    media::{self, Upload},
    registration::{CatRefresh, RegistrationError, RegistrationOptions, WebSession, refresh_cat, register, renew},
    outgoing::Disappearing,
    send::{NotSentReason, SendOutcome, SendReport},
};
use messenger_protocol::{
    connector::{Transport, wake::Waker},
    e2ee_message::{Content, ContactDetail, Edit, EphemeralSetting, MediaKind, MediaStub, Point, Reaction, Revoke, Share, SyncAction, Unshown, common::{MessageKey, MessageText}},
    mention::{self, Mention},
    lightspeed::Record,
    web_session::{BootstrapPage, WebHost, WebSessionCookies},
};
use rand::rngs::OsRng;
use std::{
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const MAX_ERROR_DETAILS: usize = 8;
/// How long one question about our other devices may take, and how soon it may be asked again.
const DEVICES_WAIT: Duration = Duration::from_secs(5);
const DEVICES_AGAIN: Duration = Duration::from_secs(300);
const MAX_ERROR_DETAIL_BYTES: usize = 200;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_ID_BYTES: usize = 512;
/// Most sends waiting for the client thread at once.
const MAX_PENDING_SENDS: usize = 16;
const MAX_PENDING_DOWNLOADS: usize = 4;
const DOWNLOAD_WAIT: Duration = Duration::from_secs(12);
/// Before a view-once descriptor, as it is kept: a field number of 0, which no reader of
/// descriptors accepts.
const ONCE_MARK: &[u8] = &[0];
/// Sends kept in the status: the newest ones.
const MAX_TRACKED_SENDS: usize = 64;
/// How long the client waits for each answer a send needs.
const SEND_TIMEOUT: Duration = Duration::from_secs(20);
const POLL: Duration = Duration::from_millis(250);
const IDLE: Duration = Duration::from_millis(200);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum E2eePhase { Off, NotRegistered, Registering, Connecting, Online, Failed }

impl E2eePhase {
    fn name(self) -> &'static str {
        match self {
            Self::Off => "off", Self::NotRegistered => "not_registered", Self::Registering => "registering",
            Self::Connecting => "connecting", Self::Online => "online", Self::Failed => "failed",
        }
    }
}

/// Where one encrypted send request stands. Content-free: no text, no peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum E2eeSend {
    /// Accepted, waiting for the client thread.
    Queued,
    /// The client thread is working on it; the message may be on the wire.
    Sending,
    Confirmed,
    /// The server answered with an error.
    Rejected { code: Option<u32> },
    /// Transmitted, no verdict: it may or may not have been delivered. Never resent.
    Unconfirmed { reason: &'static str },
    /// Nothing was transmitted.
    NotSent { reason: &'static str, code: u32 },
}

/// Reasons a send is not sent that come from this module rather than the client.
pub(crate) const NOT_ENCRYPTED: (&str, u32) = ("not_encrypted", 101);
pub(crate) const NOT_ONE_TO_ONE: (&str, u32) = ("not_one_to_one", 102);
pub(crate) const UNKNOWN_THREAD: (&str, u32) = ("unknown_thread", 103);
pub(crate) const INBOX_UNAVAILABLE: (&str, u32) = ("inbox_unavailable", 104);
pub(crate) const NOT_CONNECTED: (&str, u32) = ("not_connected", 105);
pub(crate) const UNKNOWN_MESSAGE: (&str, u32) = ("unknown_message", 107);
/// An edit or unsend whose target message exists but was not written by this account in this thread.
pub(crate) const NOT_YOUR_MESSAGE: (&str, u32) = ("not_your_message", 108);
/// The chat is in message requests, spam or a hidden folder.
pub(crate) const HELD_THREAD: (&str, u32) = ("thread_held", 109);
/// The one other person of the chat is blocked.
pub(crate) const BLOCKED_THREAD: (&str, u32) = ("thread_blocked", 110);
/// A mention no longer fits the text, the chat is not a group, or someone named has left it.
pub(crate) const MENTION_CHANGED: (&str, u32) = ("mention_changed", 111);
/// The person stopped an upload.
pub(crate) const CANCELLED: (&str, u32) = ("cancelled", 112);
const UPLOAD_FAILED: (&str, u32) = ("upload_failed", 106);

impl E2eeSend {
    pub(crate) fn not_sent((reason, code): (&'static str, u32)) -> Self { Self::NotSent { reason, code } }

    fn to_value(&self, request: u64) -> serde_json::Value {
        let (state, reason, code) = match self {
            Self::Queued => ("queued", None, None),
            Self::Sending => ("sending", None, None),
            Self::Confirmed => ("confirmed", None, None),
            Self::Rejected { code } => ("rejected", None, *code),
            Self::Unconfirmed { reason } => ("unconfirmed", Some(*reason), None),
            Self::NotSent { reason, code } => ("not_sent", Some(*reason), Some(*code)),
        };
        serde_json::json!({ "request": request, "state": state, "reason": reason, "code": code })
    }

    fn from_outcome(outcome: &SendOutcome) -> Self {
        match outcome {
            SendOutcome::Confirmed(_) => Self::Confirmed,
            SendOutcome::Rejected { code } => Self::Rejected { code: *code },
            SendOutcome::Unconfirmed(reason) => Self::Unconfirmed { reason: reason.name() },
            SendOutcome::NotSent(reason) => Self::NotSent { reason: reason.name(), code: reason.code() },
        }
    }
}

/// Content-free progress of the encrypted client.
#[derive(Debug)]
pub(crate) struct E2eeStatus {
    pub(crate) phase: E2eePhase,
    pub(crate) registered: bool,
    pub(crate) error: Option<&'static str>,
    /// Messages written to the inbox.
    pub(crate) saved: u64,
    /// Our own confirmed sends written to the inbox.
    pub(crate) sent: u64,
    pub(crate) decrypt_failures: u64,
    /// Connection attempts after the first, from closes and failed connects alike.
    pub(crate) reconnects: u64,
    /// Messages with no thread to put them in.
    pub(crate) unmapped: u64,
    /// Edits applied to a stored message.
    pub(crate) edited: u64,
    /// Unsends applied to a stored message.
    pub(crate) unsent: u64,
    /// Reactions set or removed.
    pub(crate) reacted: u64,
    /// Edits and unsends whose target message is not stored. They are dropped, not retried.
    pub(crate) missing_target: u64,
    /// Anything else counted but not stored or applied: an unsupported kind, unusable ids or text, an
    /// edit or unsend by someone other than the sender, or a change past a storage cap.
    pub(crate) other: u64,
    pub(crate) error_details: Vec<String>,
    /// Encrypted send requests by id, newest last. States only.
    pub(crate) sends: BTreeMap<u64, E2eeSend>,
    call: Option<(u64,u64,bool)>,
    /// The caller of the call above, until it is attached to a conversation. In memory only.
    call_caller: Option<u64>,
    /// The one-to-one conversation the call came from, when it maps to one. Shown in the live
    /// status only while the call rings; never written anywhere.
    call_thread: Option<String>,
    /// An ordinary group calls, which is heard without the encrypted chats' connection.
    call_open: bool,
    /// Calls answered in this app, whether or not they connected.
    joined_calls: VecDeque<u64>,
    /// The last of those that is over, so that nobody stays in it alone.
    call_over: Option<u64>,
    /// A short-lived completion can reach the service even if the entire call
    /// fit between two polls. Store no caller identity or name with it.
    last_call: Option<EndedCall>,
    closed_calls: VecDeque<u64>,
    /// Whether the account has another device to tell, when that is known.
    pub(crate) other_devices: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
struct EndedCall {
    token: u64,
    answered: bool,
    video: bool,
    at: u64,
}

impl E2eeStatus {
    pub(crate) fn new() -> Self {
        Self { phase: E2eePhase::Off, registered: false, error: None, saved: 0, sent: 0, decrypt_failures: 0, reconnects: 0,
            unmapped: 0, edited: 0, unsent: 0, reacted: 0, missing_target: 0, other: 0, error_details: Vec::new(),
            sends: BTreeMap::new(), call: None, call_caller: None, call_thread: None, call_open: false,
            joined_calls: VecDeque::new(), call_over: None, last_call: None,
            closed_calls: VecDeque::new(), other_devices: None }
    }

    pub(crate) fn to_value(&self) -> serde_json::Value {
        let mut status = serde_json::json!({
            "phase": self.phase.name(), "registered": self.registered, "error": self.error,
            "saved": self.saved, "sent": self.sent, "decrypt_failures": self.decrypt_failures, "reconnects": self.reconnects, "unmapped": self.unmapped,
            "edited": self.edited, "unsent": self.unsent, "reacted": self.reacted, "missing_target": self.missing_target,
            "other": self.other, "error_details": self.error_details,
            "sends": self.sends.iter().map(|(request, state)| state.to_value(*request)).collect::<Vec<_>>(),
        });
        if let Some((token,until,video)) = self.call {
            if self.phase == E2eePhase::Online || self.call_open {
                status["call_until_ms"] = until.into();
                status["video_call"] = video.into();
                status["call_token"] = format!("{token:x}").into();
                if let Some(thread) = &self.call_thread { status["call_thread"] = thread.clone().into(); }
            }
        }
        if let Some(token) = self.call_over { status["call_over"] = format!("{token:x}").into(); }
        if let Some(ended) = self.last_call {
            status["last_call_token"] = format!("{:x}", ended.token).into();
            status["last_call_answered"] = ended.answered.into();
            status["last_call_at_ms"] = ended.at.into();
            status["last_video_call"] = ended.video.into();
        }
        status
    }

    fn remember_ended(&mut self, token: u64) {
        if !self.closed_calls.contains(&token) {
            self.closed_calls.push_back(token);
            if self.closed_calls.len() > 16 { self.closed_calls.pop_front(); }
        }
    }

    fn expire_call(&mut self, now: u64) {
        if let Some((token, until, video)) = self.call && until <= now {
            self.finish_call(token, false, video, until);
        }
    }

    fn finish_call(&mut self, token: u64, answered: bool, video: bool, at: u64) {
        self.call = None;
        self.call_caller = None;
        self.call_thread = None;
        self.call_open = false;
        self.last_call = Some(EndedCall { token, answered, video, at });
        self.remember_ended(token);
    }

    /// Whether a call can ring at `now` until `until`, in place of the one that rings.
    fn rings(&mut self, token: u64, start: u64, until: u64, now: u64) -> bool {
        if start > now.saturating_add(5_000) || until <= now || self.closed_calls.contains(&token) {
            return false;
        }
        if let Some((current, deadline, video)) = self.call {
            // Retransmissions and older offers cannot replace the current call or extend it. A group rings for longer
            // than a person does, so when it stops says nothing of which is older.
            if current == token || until < deadline && !self.call_open { return false; }
            self.finish_call(current, false, video, now);
        }
        true
    }

    /// An ordinary group calls, or does no more. Its calls are told of with those of encrypted chats, so that an app
    /// has one place to look at.
    #[cfg_attr(not(feature = "calls"), allow(dead_code))]
    pub(crate) fn group_rings(&mut self, token: u64, group: String, video: bool, now: u64) {
        self.expire_call(now);
        let until = now.saturating_add(RINGING_MS);
        // Rung anew while it still rings.
        if let Some((current, still, _)) = &mut self.call && *current == token {
            *still = until;
        } else if self.rings(token, now, until, now) {
            self.call = Some((token, until, video));
            self.call_caller = None;
            self.call_thread = Some(group);
            self.call_open = true;
        }
    }

    pub(crate) fn end_call(&mut self, token: u64, answered: bool, now: u64) {
        if let Some((current, _, video)) = self.call && current == token {
            self.finish_call(token, answered, video, now);
        } else {
            // Do not ring a late copy of an offer whose terminal signal arrived first.
            self.remember_ended(token);
            if let Some(last) = &mut self.last_call && last.token == token { last.answered |= answered; }
        }
    }

    /// The call was answered in this app, so it rings no more and was not missed.
    pub(crate) fn join_call(&mut self, token: u64, now: u64) {
        // Answered just as the other side gave up.
        if self.closed_calls.contains(&token) { self.call_over = Some(token); }
        if !self.joined_calls.contains(&token) {
            self.joined_calls.push_back(token);
            if self.joined_calls.len() > 16 { self.joined_calls.pop_front(); }
        }
        self.end_call(token, true, now);
    }

    /// Attaches a ringing call to the one-to-one conversation with its caller, once. The caller id
    /// is dropped either way, and the thread goes away with the call.
    pub(crate) fn resolve_call_thread(&mut self, store: &InboxStore, account: &str) {
        let Some(caller) = self.call_caller.take() else { return };
        if self.call.is_none() { return; }
        self.call_thread = store.thread_with_peer(account, &caller.to_string()).ok().flatten();
    }

    pub(crate) fn track_send(&mut self, request: u64, state: E2eeSend) {
        self.sends.insert(request, state);
        while self.sends.len() > MAX_TRACKED_SENDS {
            let oldest = *self.sends.keys().next().expect("nonempty");
            self.sends.remove(&oldest);
        }
    }

    /// Where a send stands, `None` for one no longer kept track of.
    pub(crate) fn send_state(&self, request: u64) -> Option<E2eeSend> { self.sends.get(&request).cloned() }

    fn pending_sends(&self) -> usize {
        self.sends.values().filter(|state| matches!(state, E2eeSend::Queued | E2eeSend::Sending)).count()
    }

    /// Keeps up to eight distinct details, each cut to 200 bytes on a character boundary.
    pub(crate) fn note_detail(&mut self, detail: &str) {
        let mut end = detail.len().min(MAX_ERROR_DETAIL_BYTES);
        while !detail.is_char_boundary(end) { end -= 1; }
        let detail = &detail[..end];
        if self.error_details.len() < MAX_ERROR_DETAILS && !self.error_details.iter().any(|seen| seen == detail) {
            self.error_details.push(detail.to_owned());
        }
    }

    /// Why an attachment did not leave, for the diagnostics: a step or the server's status, nothing private.
    fn note_upload_trouble(&mut self) {
        let why = media::take_upload_trouble().unwrap_or_else(|| "before the upload began".to_owned());
        self.note_detail(&format!("attachment upload: {why}"));
    }

    pub(crate) fn fail(&mut self, code: &'static str) {
        self.phase = E2eePhase::Failed;
        self.error = Some(code);
    }
}

/// How the attempt to remove this device from the account ended. The codes are the JNI result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SignOutOutcome {
    /// The device was never registered, so there is nothing to remove.
    NotApplicable,
    Removed,
    /// Registered, but the encrypted client was not online, so no request could be made.
    NotConnected,
    Refused,
    /// The request went out and nothing came back in time.
    NoAnswer,
}

impl SignOutOutcome {
    pub(crate) fn code(self) -> i32 {
        match self { Self::NotApplicable => 0, Self::Removed => 1, Self::NotConnected => 2, Self::Refused => 3, Self::NoAnswer => 4 }
    }
}

/// Added to the result when the local device-state file could not be erased.
pub(crate) const LOCAL_ERASE_FAILED: i32 = 16;
pub(crate) const SIGN_OUT_SLACK: Duration = Duration::from_secs(5);
const STOP_WAIT: Duration = Duration::from_secs(5);

pub(crate) fn sign_out_outcome(result: Result<(), ClientError>) -> SignOutOutcome {
    match result {
        Ok(()) => SignOutOutcome::Removed,
        // The server removed the device; only erasing our copy failed, and the caller erases it again.
        Err(ClientError::Storage(_)) => SignOutOutcome::Removed,
        Err(ClientError::SignOutRefused { .. }) => SignOutOutcome::Refused,
        Err(ClientError::SignOutTimedOut) => SignOutOutcome::NoAnswer,
        Err(_) => SignOutOutcome::NotConnected,
    }
}

/// What Java asked for.
pub(crate) enum Command {
    Register,
    /// Remove the device from the account; the answer goes back on `reply`.
    SignOut { timeout: Duration, reply: mpsc::Sender<SignOutOutcome> },
    /// One text for one encrypted one-to-one thread. Taken off the queue exactly once, and
    /// whatever happens to it, never put back: a send is never retried.
    SendText(SendJob),
    Activity(ActivityJob),
    /// `once` for a view-once message, which nothing else fetches.
    Download { thread: String, id: String, once: bool, reply: mpsc::Sender<Download>, expires: std::time::Instant },
    /// Where an upload may go, for a worker that uploads off the client thread.
    MediaConnection { reply: mpsc::Sender<Option<media::Connection>>, expires: std::time::Instant },
}

/// A file to encrypt and upload without holding it. `meta.bytes` is not used.
pub(crate) struct LargeFile {
    pub(crate) meta: Upload,
    pub(crate) source: Box<dyn std::io::Read + Send>,
    pub(crate) length: u64,
    /// Where its cipher text may wait.
    pub(crate) directory: std::path::PathBuf,
    /// Passed on from another message, which its readers are told.
    pub(crate) forwarded: bool,
    /// The message it replies to.
    pub(crate) reply: Option<String>,
}

/// Ephemeral requests expire before they can leak into a later connection.
pub(crate) struct ActivityJob {
    thread: String,
    read: Option<String>,
    typing: bool,
    expires: std::time::Instant,
}

impl ActivityJob {
    fn resolve(self, shared:&Shared, store:&InboxStore, account:&str) -> Option<ChatActivity> {
        if self.expires <= std::time::Instant::now() {return None;}
        // Requests, spam, hidden chats and blocked or restricted people are never told that they
        // were read or are being answered.
        if !shared.may_share(store,account,&self.thread) {return None;}
        let route = store.thread_route(account,&self.thread).ok()?;
        let chat = Chat::of(route.peer,&self.thread)?;
        let address = chat.address().to_owned();
        if let Some(id)=self.read {
            // Asked again here: the chat's switch may have been turned off since it was queued.
            if !web_connector::activity::receipts_on(store,account,&self.thread) {return None;}
            let message=store.message(&id).ok()??;
            if message.thread_id!=self.thread || message.sender_id==account || !chat.has(account,&message.sender_id)
                || store.message_detail(&id).ok()?.unsent {return None;}
            let member = matches!(chat,Chat::Group(_)).then_some(message.sender_id);
            Some(ChatActivity::Read {chat:address,member,ids:vec![id]})
        } else {
            Some(ChatActivity::Typing {chat:address,member:None,active:self.typing})
        }
    }
}

impl Shared {
    pub(crate) fn clear_encrypted_activity(&self) {
        lock(&self.e2ee.commands).retain(|cmd|!matches!(cmd,Command::Activity(_)));
    }

    /// How many commands were waiting for the client, which a test never runs.
    #[cfg(test)]
    pub(crate) fn take_commands(&self) -> usize {
        std::mem::take(&mut *lock(&self.e2ee.commands)).len()
    }

    pub(crate) fn queue_encrypted_activity(&self,thread:String,read:Option<String>,typing:bool) {
        if !self.activity_allowed() || stopping(self) || !usable_id(&thread) || read.as_ref().is_some_and(|id| !usable_id(id)) { return; }
        let status = lock(&self.status);
        if status.e2ee.phase != E2eePhase::Online || self.e2ee.finished.load(Ordering::Acquire) { return; }
        let mut queue=lock(&self.e2ee.commands);
        if !self.activity_allowed() {return;}
        queue.retain(|cmd| !matches!(cmd,Command::Activity(job) if job.thread==thread && job.read.is_some()==read.is_some()));
        if queue.iter().filter(|cmd| matches!(cmd, Command::Activity(_))).count() >= MAX_PENDING_SENDS { return; }
        queue.push_back(Command::Activity(ActivityJob {thread,read,typing,expires:std::time::Instant::now()+Duration::from_secs(6)}));
        self.e2ee.waker.wake();
    }
}

/// One accepted request. A target can never be both an edit and a reply.
enum SendAction {
    /// Word to the sender that this view-once message of theirs was opened.
    Played(String),
    Text,
    Reply(String),
    Reaction(String),
    Edit(String),
    Unsend(String),
    /// The chat's disappearing setting in seconds, 0 for off.
    Timer(u32),
    /// A deletion made here, told to our own other devices.
    Sync(Box<SyncAction>),
    File(Upload),
    /// Where we are, once. It is not kept anywhere but here until it is sent and saved.
    Location(Point),
    /// An earlier message of the chat brought up again.
    Bump(String),
    /// An answer to a note of the person in this chat.
    NoteReply(Box<NoteReply>),
    /// A text naming members of a group, optionally a reply.
    Mention { mentions: Vec<Mention>, reply: Option<String> },
    /// A text, or a reply, with the card of a link in it.
    Linked(Box<Linked>),
    /// A large file that is on the server already; only the message is left to send.
    Uploaded(Box<MediaStub>),
}

/// What an answer to a note quotes: its words, and when it ends.
pub(crate) struct NoteReply {
    pub(crate) quoted: String,
    pub(crate) ends_ms: u64,
}

/// A link with its card.
pub(crate) struct Linked {
    /// Its `message_text` is none when the link is all the person wrote.
    pub(crate) card: Share,
    /// Uploaded with it. Should that fail, the card goes without.
    pub(crate) picture: Option<Upload>,
    pub(crate) reply: Option<String>,
}

pub(crate) struct SendJob {
    pub(crate) request: u64,
    pub(crate) thread_id: String,
    pub(crate) text: String,
    action: SendAction,
    /// A text or file passed on from another message, which its readers are told.
    forwarded: bool,
    /// The message a file or place replies to. Texts have theirs in the action.
    reply: Option<String>,
    /// The ID it goes out with, when it is one that may be tried again.
    id: Option<i64>,
}

type Download = (media::DownloadHost, MediaKind, Zeroizing<Vec<u8>>);

/// Cross-thread control for the encrypted client.
pub(crate) struct E2eeControl {
    commands: Mutex<VecDeque<Command>>,
    pub(crate) stop: AtomicBool,
    pub(crate) finished: AtomicBool,
    store: Mutex<Option<EncryptedFileStore>>,
    /// Groups whose member list the web session saw change, by thread id; true when
    /// someone was removed. Kept across connections until the client takes them.
    group_notes: Mutex<BTreeMap<String, bool>>,
    /// The chat last opened on the screen, whatever its kind.
    facing: Mutex<Option<String>>,
    /// Ends the client's wait, for a command just queued.
    pub(crate) waker: Waker,
}

impl E2eeControl {
    pub(crate) fn new() -> Self {
        Self { commands: Mutex::new(VecDeque::new()), stop: AtomicBool::new(false), finished: AtomicBool::new(false),
            store: Mutex::new(None), group_notes: Mutex::default(), facing: Mutex::default(), waker: Waker::new() }
    }

    /// Where the chat keys are kept, once the encrypted client opened it.
    pub(crate) fn chat_store(&self) -> Option<EncryptedFileStore> { lock(&self.store).clone() }

    #[cfg(test)]
    pub(crate) fn set_chat_store(&self, store: EncryptedFileStore) { *lock(&self.store) = Some(store); }
}

impl Shared {
    /// `thread` is open on the screen: whom a message there goes to is looked up before one is written.
    pub(crate) fn face(&self, thread: &str) {
        let mut facing = lock(&self.e2ee.facing);
        if facing.as_deref() == Some(thread) { return; }
        *facing = Some(thread.to_owned());
        self.e2ee.waker.wake();
    }

    /// Accepts the registration request only when the device is not registered and no request is
    /// pending. The phase moves to `registering` at once, so a second tap is refused.
    pub(crate) fn request_e2ee_registration(&self) -> bool {
        let mut status = lock(&self.status);
        if status.e2ee.phase != E2eePhase::NotRegistered || self.e2ee.finished.load(Ordering::Acquire) { return false; }
        status.e2ee.phase = E2eePhase::Registering;
        status.e2ee.error = None;
        lock(&self.e2ee.commands).push_back(Command::Register);
        true
    }
}

impl Shared {
    /// Member rows the server sent: a removal costs the group's sender key, any other
    /// change only the cached list. Harmless for a thread that is not an encrypted group.
    pub(crate) fn note_membership(&self, records: &[Record]) {
        let mut notes = lock(&self.e2ee.group_notes);
        for record in records {
            let (thread, removed) = match record {
                Record::ParticipantRemoved { thread_key, .. } => (*thread_key, true),
                Record::ParticipantAdded(added) => (added.thread_key, false),
                Record::ParticipantsCleared { thread_key } => (*thread_key, false),
                _ => continue,
            };
            *notes.entry(thread.to_string()).or_default() |= removed;
        }
    }

    fn take_group_notes(&self) -> BTreeMap<String, bool> {
        std::mem::take(&mut *lock(&self.e2ee.group_notes))
    }
}

impl Shared {
    /// Accepts one text for an encrypted one-to-one thread, or refuses it with `None`: sending is
    /// not allowed for this session, the id or text is unusable or too long, the encrypted client
    /// is not online, or too many sends are waiting. An accepted request is executed at most once
    /// ([`E2eeSend`] says how it ended); nothing queued survives a lost connection, it is marked
    /// not sent instead.
    pub(crate) fn queue_e2ee_text(&self, thread_id: &str, text: &str) -> Option<u64> {
        self.enqueue(thread_id, text, None, false)
    }

    /// `forwarded` tells the readers that it was passed on from another message.
    pub(crate) fn enqueue(&self, thread_id: &str, text: &str, file: Option<Upload>, forwarded: bool) -> Option<u64> {
        if forwarded && file.as_ref().is_some_and(|file| file.view_once) { return None; }
        self.queue_marked(thread_id, text, file.map_or(SendAction::Text, SendAction::File), forwarded, None)
    }

    /// One file as a reply to `reply`, a message of the same chat.
    pub(crate) fn enqueue_reply(&self, thread_id: &str, caption: &str, file: Upload, reply: String) -> Option<u64> {
        self.queue_marked(thread_id, caption, SendAction::File(file), false, Some(reply))
    }

    pub(crate) fn queue_e2ee_reply(&self, thread: &str, message: &str, text: &str) -> Option<u64> {
        self.queue_job(thread, text, SendAction::Reply(message.into()))
    }

    /// A text whose link has a card.
    pub(crate) fn queue_e2ee_linked(&self, thread: &str, text: &str, linked: Linked) -> Option<u64> {
        self.queue_job(thread, text, SendAction::Linked(Box::new(linked)))
    }

    pub(crate) fn queue_e2ee_note_reply(&self, thread: &str, text: &str, note: NoteReply) -> Option<u64> {
        self.queue_job(thread, text, SendAction::NoteReply(Box::new(note)))
    }

    pub(crate) fn queue_e2ee_mention(&self, thread: &str, reply: Option<&str>, text: &str, mentions: Vec<Mention>) -> Option<u64> {
        if !mention::fits(text, &mentions) || mentions.is_empty() || mentions.iter().any(|m| m.everyone) { return None; }
        self.queue_job(thread, text, SendAction::Mention { mentions, reply: reply.map(str::to_owned) })
    }

    pub(crate) fn queue_e2ee_reaction(&self, thread: &str, message: &str, emoji: &str) -> Option<u64> {
        self.queue_job(thread, emoji, SendAction::Reaction(message.into()))
    }

    pub(crate) fn queue_e2ee_edit(&self, thread: &str, message: &str, text: &str) -> Option<u64> {
        self.queue_job(thread, text, SendAction::Edit(message.into()))
    }

    pub(crate) fn queue_e2ee_played(&self, thread: &str, message: &str) -> Option<u64> {
        self.queue_job(thread, "", SendAction::Played(message.into()))
    }

    pub(crate) fn queue_e2ee_unsend(&self, thread: &str, message: &str) -> Option<u64> {
        self.queue_job(thread, "", SendAction::Unsend(message.into()))
    }

    /// The chat's disappearing setting, `seconds` long or 0 for off. One-to-one chats only.
    pub(crate) fn queue_e2ee_timer(&self, thread: &str, seconds: u32) -> Option<u64> {
        self.queue_job(thread, "", SendAction::Timer(seconds))
    }

    /// Word to our own other devices of a deletion made here in `thread`. Nobody else gets it.
    pub(crate) fn queue_e2ee_sync(&self, thread: &str, action: SyncAction) -> Option<u64> {
        self.queue_job(thread, "", SendAction::Sync(Box::new(action)))
    }

    pub(crate) fn queue_e2ee_bump(&self, thread: &str, message: &str) -> Option<u64> {
        self.queue_job(thread, "", SendAction::Bump(message.into()))
    }

    /// `None` also for a point that is not one: out of range, not a number, or 0, 0.
    pub(crate) fn queue_e2ee_location(&self, thread: &str, latitude: f64, longitude: f64, reply: Option<String>) -> Option<u64> {
        self.queue_marked(thread, "", SendAction::Location(Point::new(latitude, longitude)?), false, reply)
    }

    fn queue_job(&self, thread_id: &str, text: &str, action: SendAction) -> Option<u64> {
        self.queue_marked(thread_id, text, action, false, None)
    }

    fn queue_marked(&self, thread_id: &str, text: &str, action: SendAction, forwarded: bool, reply: Option<String>)
        -> Option<u64> {
        if reply.as_deref().is_some_and(|id| !usable_id(id)) { return None; }
        if !self.sending_allowed() || stopping(self) || !usable_id(thread_id) { return None; }
        let valid_text = || !text.trim().is_empty() && text.len() <= web_connector::MAX_TEXT_BYTES;
        let valid = match &action {
            SendAction::Text => valid_text(),
            SendAction::NoteReply(note) => valid_text() && !note.quoted.is_empty() && note.quoted.len() <= web_connector::MAX_TEXT_BYTES,
            SendAction::Reply(id) | SendAction::Edit(id) => usable_id(id) && valid_text(),
            SendAction::Unsend(id) => usable_id(id),
            SendAction::Played(id) | SendAction::Bump(id) => usable_id(id) && text.is_empty(),
            SendAction::Location(_) | SendAction::Sync(_) => text.is_empty(),
            SendAction::Timer(seconds) => text.is_empty() && *seconds <= MAX_LIFETIME_SECS,
            SendAction::Reaction(id) => usable_id(id) && usable_emoji(text),
            SendAction::File(file) => (1..=media::MAX_BYTES).contains(&file.bytes.len())
                && (text.is_empty() || valid_text() && matches!(file.kind, MediaKind::Image | MediaKind::Video))
                && (!file.view_once || text.is_empty() && may_be_once(file)),
            SendAction::Mention { reply, .. } => reply.as_deref().is_none_or(usable_id) && valid_text(),
            SendAction::Linked(linked) => linked.reply.as_deref().is_none_or(usable_id) && valid_text()
                && linked.picture.as_ref().is_none_or(|file| (1..=media::MAX_BYTES).contains(&file.bytes.len())),
            // Only an upload that finished makes one.
            SendAction::Uploaded(_) => false,
        };
        if !valid { return None; }
        let mut status = lock(&self.status);
        if status.e2ee.phase != E2eePhase::Online || self.e2ee.finished.load(Ordering::Acquire)
            || status.e2ee.pending_sends() >= MAX_PENDING_SENDS { return None; }
        // The status lock covers admission through insertion. A disconnect cannot
        // drain the queue between those operations and leave an old send behind.
        let mut queue = lock(&self.e2ee.commands);
        if stopping(self) || !self.sending_allowed() { return None; }
        let request = self.next_request.fetch_add(1, Ordering::Relaxed);
        status.e2ee.track_send(request, E2eeSend::Queued);
        // Preserve send order but don't put a press of Send behind a grid of previews.
        let at = queue.iter().position(|c| matches!(c, Command::Download { .. })).unwrap_or(queue.len());
        queue.insert(at, Command::SendText(SendJob {
            request, thread_id: thread_id.to_owned(), text: text.to_owned(), action, forwarded, reply, id: web_connector::take_send_id(),
        }));
        self.e2ee.waker.wake();
        Some(request)
    }

    /// One large file for one thread: it is encrypted and uploaded on a worker of its own, so the
    /// message pump goes on, and then sent once like any other. One at a time. What a lost
    /// connection, the person or the switch stops is not sent, now or later.
    pub(crate) fn queue_e2ee_large(self: &std::sync::Arc<Self>, thread: &str, caption: &str, file: LargeFile) -> Option<u64> {
        self.queue_large_with(thread, caption, file, |shared, file, progress| {
            let connection = shared.media_connection()?;
            connection.upload_from(&file.meta, file.source, file.length, &file.directory, progress)
        })
    }

    fn queue_large_with(self: &std::sync::Arc<Self>, thread: &str, caption: &str, file: LargeFile,
        upload: impl FnOnce(&Shared, LargeFile, &std::sync::Arc<media::Progress>) -> Option<MediaStub> + Send + 'static)
        -> Option<u64> {
        let captioned = !caption.is_empty();
        if !self.sending_allowed() || stopping(self) || !usable_id(thread)
            || file.reply.as_deref().is_some_and(|id| !usable_id(id))
            || !(1..=media::MAX_LARGE_SEND).contains(&file.length)
            || captioned && (caption.trim().is_empty() || caption.len() > web_connector::MAX_TEXT_BYTES
                || !matches!(file.meta.kind, MediaKind::Image | MediaKind::Video))
            || file.meta.view_once && (captioned || file.forwarded || !may_be_once(&file.meta)) {
            return None;
        }
        let progress = std::sync::Arc::new(media::Progress::default());
        let request = {
            let mut status = lock(&self.status);
            if status.e2ee.phase != E2eePhase::Online || self.e2ee.finished.load(Ordering::Acquire)
                || status.e2ee.pending_sends() >= MAX_PENDING_SENDS { return None; }
            let mut uploads = lock(&self.uploads);
            if stopping(self) || !self.sending_allowed() || !uploads.is_empty() { return None; }
            let request = self.next_request.fetch_add(1, Ordering::Relaxed);
            status.e2ee.track_send(request, E2eeSend::Sending);
            uploads.insert(request, web_connector::transfers::Active { progress: progress.clone(), encrypted: true });
            request
        };
        let (shared, thread, caption) = (self.clone(), thread.to_owned(), caption.to_owned());
        let (forwarded, reply, id) = (file.forwarded, file.reply.clone(), web_connector::take_send_id());
        let worker = std::thread::Builder::new().name("sealed-upload".into()).spawn(move || {
            let sent = upload(&shared, file, &progress);
            shared.large_uploaded(request, thread, caption, sent, forwarded, reply, id);
        });
        if worker.is_err() { self.large_uploaded(request, String::new(), String::new(), None, false, None, None); }
        Some(request)
    }

    /// Queues the one message for a finished upload, unless the request was settled while it ran.
    fn large_uploaded(&self, request: u64, thread_id: String, caption: String, media: Option<MediaStub>, forwarded: bool,
        reply: Option<String>, id: Option<i64>) {
        let mut status = lock(&self.status);
        if lock(&self.uploads).remove(&request).is_none() { return; }
        let Some(mut media) = media else {
            status.e2ee.note_upload_trouble();
            return status.e2ee.track_send(request, E2eeSend::not_sent(UPLOAD_FAILED));
        };
        let mut queue = lock(&self.e2ee.commands);
        if stopping(self) || !self.sending_allowed() || status.e2ee.phase != E2eePhase::Online
            || self.e2ee.finished.load(Ordering::Acquire) {
            return status.e2ee.track_send(request, E2eeSend::not_sent(NOT_CONNECTED));
        }
        if !caption.is_empty() { media.caption = Some(MessageText::plain(caption.clone())); }
        status.e2ee.track_send(request, E2eeSend::Queued);
        let at = queue.iter().position(|c| matches!(c, Command::Download { .. })).unwrap_or(queue.len());
        queue.insert(at, Command::SendText(SendJob {
            request, thread_id, text: caption, action: SendAction::Uploaded(Box::new(media)), forwarded, reply, id,
        }));
        self.e2ee.waker.wake();
    }

    /// Asks the client thread where an upload may go. Blocks the calling worker.
    fn media_connection(&self) -> Option<media::Connection> {
        let (reply, answer) = mpsc::channel();
        {
            let status = lock(&self.status);
            if stopping(self) || self.e2ee.finished.load(Ordering::Acquire) || status.e2ee.phase != E2eePhase::Online {
                return None;
            }
            let expires = std::time::Instant::now() + DOWNLOAD_WAIT;
            lock(&self.e2ee.commands).push_back(Command::MediaConnection { reply, expires });
            self.e2ee.waker.wake();
        }
        answer.recv_timeout(DOWNLOAD_WAIT).ok()?
    }

    fn queue_download(&self, thread: String, id: String, now: std::time::Instant) -> Option<mpsc::Receiver<Download>> {
        self.queue_fetch(thread, id, false, now)
    }

    fn queue_fetch(&self, thread: String, id: String, once: bool, now: std::time::Instant)
        -> Option<mpsc::Receiver<Download>> {
        if !usable_id(&thread) || !usable_id(&id) { return None; }
        let status = lock(&self.status);
        if stopping(self) || self.e2ee.finished.load(Ordering::Acquire) || status.e2ee.phase != E2eePhase::Online {
            return None;
        }
        let mut queue = lock(&self.e2ee.commands);
        queue.retain(|c| !matches!(c, Command::Download { expires, .. } if *expires <= now));
        if queue.iter().filter(|c| matches!(c, Command::Download { .. })).count() >= MAX_PENDING_DOWNLOADS {
            return None;
        }
        let (reply, rx) = mpsc::channel();
        queue.push_back(Command::Download { thread, id, once, reply, expires: now + DOWNLOAD_WAIT });
        self.e2ee.waker.wake();
        Some(rx)
    }

    /// Resolve against the live account before any CDN transfer. HTTP runs on
    /// the requesting worker so a slow download never stalls the message pump.
    pub(crate) fn download(&self, thread: String, id: String) -> Option<Zeroizing<Vec<u8>>> {
        // One that was kept needs neither the connection nor its turn.
        if usable_id(&thread) && usable_id(&id) && !stopping(self)
            && let Some(payload) = self.descriptor(&id).and_then(|file| file.read().ok().flatten())
            && let Some(kept) = self.while_kept(&id, &payload, || media::kept_file(&payload).map(Zeroizing::new)) {
            return Some(kept);
        }
        self.fetch_sealed(thread, id, false, |host, kind, payload| host.download(kind, payload).map(Zeroizing::new),
            |address| media::plain_attachment(address).map(Zeroizing::new))
    }

    /// One download, and a second one from a fresh address when the first has run out and this
    /// phone has joined the account's secure storage. A message unsent or removed meanwhile
    /// erased its descriptor, and gets nothing.
    fn with_renewal<T>(&self, id: &str, payload: &[u8], still: bool, mut fetch: impl FnMut(&[u8]) -> Option<T>) -> Option<T> {
        if stopping(self) { return None; }
        media::clear_status();
        if let Some(out) = self.while_kept(id, payload, || fetch(payload)) { return Some(out); }
        let status = media::last_status();
        if stopping(self) { return None; }
        if !matches!(status, 403 | 404 | 410) {
            lock(&self.status).e2ee.note_detail(&unopened(status, media::last_trouble()));
            return None;
        }
        let (store, fresh) = self.renew_file(id, payload, still, status)?;
        let out = self.while_kept(id, payload, || fetch(&fresh));
        if out.is_none() {
            lock(&self.status).e2ee.note_detail(&format!("old file: {status}, then {} at the new address", media::last_status()));
            return None;
        }
        let _ = self.save_descriptor(&store, id, &fresh);
        out
    }

    /// [`download`](Self::download) through whatever `fetch` does with the host and descriptor. A
    /// message unsent or removed while it ran erased its descriptor, and gets nothing. `named` fetches
    /// a sticker that has no file of its own, from its public address.
    pub(crate) fn fetch_sealed<T>(
        &self,
        thread: String,
        id: String,
        still: bool,
        mut fetch: impl FnMut(&media::DownloadHost, MediaKind, &[u8]) -> Option<T>,
        named: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let rx = self.queue_download(thread, id.clone(), std::time::Instant::now())?;
        let (conn, kind, payload) = rx.recv_timeout(DOWNLOAD_WAIT).ok()?;
        if kind == MediaKind::Sticker && !media::has_file(&payload) {
            if stopping(self) { return None; }
            let address = self.named_sticker(&payload)?;
            let out = self.while_kept(&id, &payload, || named(&address));
            if out.is_none() { lock(&self.status).e2ee.note_detail("sticker: picture not fetched"); }
            return out;
        }
        self.with_renewal(&id, &payload, still, |payload| fetch(&conn, kind, payload))
    }

    /// A view-once picture or video of someone else's, fetched like any other but only while sending
    /// is on. It uses nothing up: [`open_view_once`](Self::open_view_once) does that.
    pub(crate) fn fetch_view_once<T>(
        &self,
        thread: String,
        id: String,
        fetch: impl FnOnce(&media::DownloadHost, MediaKind, &[u8]) -> Option<T>,
    ) -> Option<T> {
        if !self.sending_allowed() { return None; }
        let rx = self.queue_fetch(thread, id.clone(), true, std::time::Instant::now())?;
        let (conn, kind, payload) = rx.recv_timeout(DOWNLOAD_WAIT).ok()?;
        if stopping(self) { return None; }
        let sealed = Zeroizing::new([ONCE_MARK, &payload].concat());
        self.while_kept(&id, &sealed, || fetch(&conn, kind, &payload))
    }

    /// Says whether the fetched picture or video may be shown now, and if so uses up one opening.
    /// The sender is told first, as a queued send: without that nothing is shown or used up. The
    /// last opening erases the keys with the same change that marks the message viewed.
    pub(crate) fn open_view_once(&self, store: &mut InboxStore, account: &str, thread: &str, id: &str) -> bool {
        if !matches!(store.view_once(account, thread, id), Ok(Some(_))) { return false; }
        // What the send would refuse is not queued at all.
        let open = {
            let _writer = web_connector::inbox_write_lock();
            store.thread_route(account, thread).is_ok_and(|route| route.held.is_none() && !route.blocked
                && matches!(route.peer, ThreadPeer::Peer(_) | ThreadPeer::Group))
        };
        if !open || self.queue_e2ee_played(thread, id).is_none() { return false; }
        let spent = {
            let _writer = web_connector::inbox_write_lock();
            store.spend_view_once(account, thread, id, || self.descriptor(id).is_some_and(|file| file.erase().is_ok()))
        };
        if !matches!(spent, Ok(true)) { return false; }
        lock(&self.status).redraw();
        true
    }

    /// What `transfer` gives, unless the message's descriptor was erased or replaced while it ran.
    fn while_kept<T>(&self, id: &str, payload: &[u8], transfer: impl FnOnce() -> Option<T>) -> Option<T> {
        let out = transfer()?;
        let kept = self.descriptor(id)?.read().ok()??;
        (!stopping(self) && kept.as_slice() == payload).then_some(out)
    }

    /// The JPEG preview stored inside the saved descriptor. It reads one local file and makes no
    /// request, so it works offline and never touches the session thread.
    pub(crate) fn thumbnail(&self, id: &str) -> Option<Zeroizing<Vec<u8>>> {
        if stopping(self) { return None; }
        let payload = self.descriptor(id)?.read().ok()??;
        media::thumbnail(&payload).map(|(bytes, _, _)| Zeroizing::new(bytes))
    }

    /// The still a video's descriptor points at, fetched like the video itself. Senders other than this app
    /// put none inside the descriptor.
    pub(crate) fn poster(&self, thread: String, id: String) -> Option<Zeroizing<Vec<u8>>> {
        let named = media::has_poster(&self.descriptor(&id)?.read().ok()??);
        if !named { return None; }
        self.fetch_sealed(thread, id, true, |host, kind, payload| {
            if kind == MediaKind::Video { host.poster(payload).map(Zeroizing::new) } else { None }
        }, |_| None)
    }

    /// The size the saved descriptor states. One local read, like the thumbnail.
    pub(crate) fn media_size(&self, id: &str) -> Option<u64> {
        if stopping(self) { return None; }
        media::file_length(&self.descriptor(id)?.read().ok()??)
    }

    /// The length and bars a saved audio descriptor states, as the screen reads them: the seconds in four
    /// bytes, high first, then one byte a bar. One local read, like the thumbnail.
    pub(crate) fn voice_shape(&self, id: &str) -> Option<Zeroizing<Vec<u8>>> {
        if stopping(self) { return None; }
        let payload = self.descriptor(id)?.read().ok()??;
        let (seconds, bars) = media::voice_shape(&payload)?;
        let mut out = Zeroizing::new(seconds.to_be_bytes().to_vec());
        out.extend_from_slice(bars);
        Some(out)
    }

    /// The length a saved video descriptor states, in seconds. One local read, like the thumbnail.
    pub(crate) fn video_seconds(&self, id: &str) -> Option<u32> {
        if stopping(self) { return None; }
        media::video_seconds(&self.descriptor(id)?.read().ok()??)
    }

    pub(crate) fn gif_playback(&self, id: &str) -> bool {
        !stopping(self) && self.descriptor(id).and_then(|file| file.read().ok().flatten())
            .is_some_and(|data| media::gif_playback(&data))
    }

    /// The files kept beside the inbox can be read before the encrypted client runs, and without it.
    pub(crate) fn open_files(&self, store: Option<EncryptedFileStore>) {
        // No client runs yet, so signing out has none to wait for.
        self.e2ee.finished.store(true, Ordering::Release);
        *lock(&self.e2ee.store) = store;
    }

    pub(crate) fn descriptor(&self, id: &str) -> Option<EncryptedFileStore> {
        lock(&self.e2ee.store).as_ref().map(|s| s.media(id))
    }

    /// A local removal may finish between the message commit and this file write.
    /// Check again after the rename so the last operation in either order is an erase.
    pub(crate) fn save_descriptor(&self, store: &InboxStore, id: &str, payload: &[u8]) -> Result<(), StoreFailure> {
        let Some(file) = self.descriptor(id) else { return Ok(()) };
        file.write(payload)?;
        if matches!(store.message(id), Ok(None)) || store.message_detail(id).is_ok_and(|d| d.unsent) {
            file.erase()?;
        }
        Ok(())
    }

    /// Marks a queued send as not sent because the session could not run it.
    fn refuse_send(&self, request: u64, why: (&'static str, u32)) {
        lock(&self.status).e2ee.track_send(request, E2eeSend::not_sent(why));
    }

    /// Called only by the client worker outside a live connection. Detach the
    /// entire queue before the next connection, even with a zero backoff. Only
    /// jobs still in the queue can safely be classified as never transmitted.
    pub(crate) fn retire_encrypted_commands(&self) {
        let pending = {
            let mut status = lock(&self.status);
            if status.e2ee.phase == E2eePhase::Online { status.e2ee.phase = E2eePhase::Off; }
            self.retire_group_change();
            self.stop_uploads(&mut status, Some(true), NOT_CONNECTED);
            std::mem::take(&mut *lock(&self.e2ee.commands))
        };
        for command in pending {
            match command {
                Command::SendText(job) => self.refuse_send(job.request, NOT_CONNECTED),
                Command::SignOut { reply, .. } => { let _ = reply.send(SignOutOutcome::NotConnected); }
                Command::Download { .. } | Command::MediaConnection { .. } | Command::Activity(_) | Command::Register => {}
            }
        }
    }
}

impl Shared {
    /// Explicit sign-out: remove the device from the account when it is registered and connected,
    /// then stop the thread and erase the local state. A failed removal is reported in the result
    /// and never blocks the local erase. Blocks for up to `timeout` plus a few seconds; call it
    /// from a worker thread.
    pub(crate) fn sign_out_e2ee(&self, timeout: Duration, slack: Duration) -> i32 {
        self.set_sending_allowed(false);
        media::forget_kept();
        let (registered, answer) = {
            let status = lock(&self.status);
            let answer = if status.e2ee.registered && status.e2ee.phase == E2eePhase::Online
                    && !stopping(self) && !self.e2ee.finished.load(Ordering::Acquire) {
                let (reply, answer) = mpsc::channel();
                lock(&self.e2ee.commands).push_front(Command::SignOut { timeout, reply });
                self.e2ee.waker.wake();
                Some(answer)
            } else { None };
            (status.e2ee.registered, answer)
        };
        let outcome = if !registered {
            SignOutOutcome::NotApplicable
        } else if let Some(answer) = answer {
            answer.recv_timeout(timeout + slack).unwrap_or(SignOutOutcome::NoAnswer)
        } else { SignOutOutcome::NotConnected };
        let store = lock(&self.e2ee.store).clone();
        let mut erased = true;
        if let Some(store) = store {
            self.e2ee.stop.store(true, Ordering::Release);
            self.e2ee.waker.wake();
            let deadline = std::time::Instant::now() + STOP_WAIT;
            while !self.e2ee.finished.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            // The thread may still be in a slow send, and would save what it did.
            erased = store.close().is_ok();
        }
        outcome.code() | if erased { 0 } else { LOCAL_ERASE_FAILED }
    }
}

/// Everything the thread needs. The data key is zeroed when this drops.
pub(crate) struct E2eeStart {
    pub(crate) account: String,
    pub(crate) cookies: WebSessionCookies,
    pub(crate) page: BootstrapPage,
    pub(crate) key: Zeroizing<Vec<u8>>,
    pub(crate) directory: PathBuf,
    pub(crate) inbox: PathBuf,
}

pub(crate) fn spawn(start: E2eeStart, shared: std::sync::Arc<Shared>) {
    shared.e2ee.finished.store(false, Ordering::Release);
    let worker = std::sync::Arc::clone(&shared);
    if std::thread::Builder::new().name("e2ee-session".into()).spawn(move || {
        run(start, &worker);
        worker.retire_encrypted_commands();
        worker.e2ee.finished.store(true, Ordering::Release);
    }).is_err() {
        shared.e2ee.finished.store(true, Ordering::Release);
        lock(&shared.status).e2ee.fail("thread");
    }
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Where the stored state says the device stands.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Initial { NotRegistered, Attempted, Registered }

pub(crate) fn classify(status: RegistrationStatus) -> Initial {
    match status {
        RegistrationStatus::NotRegistered => Initial::NotRegistered,
        RegistrationStatus::Attempted { .. } => Initial::Attempted,
        RegistrationStatus::Registered => Initial::Registered,
    }
}

/// Loads the stored state. A missing file is a fresh device; every other problem is a typed code.
pub(crate) fn load_state(store: &EncryptedFileStore, account: u64) -> Result<Option<DeviceState>, &'static str> {
    let Some(bytes) = store.read().map_err(StoreFailure::code)? else { return Ok(None) };
    let state = DeviceState::from_bytes(&bytes).map_err(|_| "state_invalid")?;
    if state.account_id() != account { return Err("state_wrong_account"); }
    Ok(Some(state))
}

/// What registering did, as far as the status screen is concerned.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RegistrationOutcome {
    /// Registered and stored (or already registered).
    Registered,
    /// The device may exist and its keys are unknown to us. Never retried automatically.
    Unresolved(&'static str),
    /// Nothing was created. The person may tap again.
    NothingCreated(&'static str),
    /// The device exists but its state could not be stored.
    NotStored,
}

pub(crate) fn classify_registration(error: &RegistrationError) -> RegistrationOutcome {
    use RegistrationOutcome::*;
    match error {
        RegistrationError::AlreadyRegistered => Registered,
        RegistrationError::PreviousAttemptIncomplete { .. } => Unresolved("previous_attempt_incomplete"),
        RegistrationError::Uncertain(_) => Unresolved("registration_uncertain"),
        RegistrationError::ResultNotPersisted { .. } => NotStored,
        RegistrationError::MarkerNotPersisted(_) => NothingCreated("state_io"),
        RegistrationError::Rejected(_) => NothingCreated("registration_rejected"),
        RegistrationError::AccountMismatch => NothingCreated("account_mismatch"),
        RegistrationError::Request(_) | RegistrationError::Cat(_) => {
            NothingCreated("registration_failed")
        }
    }
}

fn close_code(action: &Action) -> &'static str {
    match action {
        Action::Reconnect => "connection_lost",
        Action::RefreshCatThenReconnect => "token_expired",
        Action::RegisterNewDevice => "device_removed",
        Action::StopLoggedOut => "logged_out",
        Action::Stop => "closed",
    }
}

fn fail(shared: &Shared, code: &'static str) { lock(&shared.status).e2ee.fail(code); }

fn stopping(shared: &Shared) -> bool {
    shared.stop.load(Ordering::Acquire) || shared.e2ee.stop.load(Ordering::Acquire)
}

/// Whatever can send a text to a peer: the client, or a stand-in in tests. `timer` is the chat's
/// disappearing setting, stated on content only.
pub(crate) trait TextSender {
    fn send_text(&mut self, peer: &str, text: &str, timer: Option<Disappearing>, timeout: Duration) -> SendReport;
    fn send_reply(&mut self, peer: &str, text: &str, target: &str, author: &str, timer: Option<Disappearing>,
        timeout: Duration) -> SendReport;
    /// Whether the next message says it was passed on from another.
    fn mark_next_forwarded(&mut self, _forwarded: bool) {}
    /// The ID the next message goes out with, or none for a new one.
    fn name_next(&mut self, _id: Option<i64>) {}
    /// The message, and who wrote it, that the next file or place replies to.
    fn quote_next(&mut self, _quoted: Option<(String, String)>) {}
    fn send_file(&mut self, _peer: &str, _file: &Upload, _caption: &str, _timer: Option<Disappearing>, _timeout: Duration)
        -> Option<(SendReport, MediaStub)> { None }
    /// Puts a card's picture on the server and returns its descriptor.
    fn upload_picture(&mut self, _picture: &Upload, _timeout: Duration) -> Option<Vec<u8>> { None }
    fn send_linked(&mut self, _peer: &str, _card: &Share, _reply: Option<(&str, &str)>,
        _timer: Option<Disappearing>, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidText) }
    }
    /// The message for a file that is already uploaded.
    fn send_uploaded(&mut self, _peer: &str, _media: &MediaStub, _timer: Option<Disappearing>, _timeout: Duration)
        -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidText) }
    }
    fn send_mention(&mut self, _peer: &str, _text: &str, _mentions: &[Mention], _reply: Option<(&str, &str)>,
        _timer: Option<Disappearing>, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidText) }
    }
    fn send_location(&mut self, _peer: &str, _point: Point, _timer: Option<Disappearing>, _timeout: Duration)
        -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidRecipient) }
    }
    fn send_note_reply(&mut self, _peer: &str, _text: &str, _note: &NoteReply, _timer: Option<Disappearing>, _timeout: Duration)
        -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidRecipient) }
    }
    fn send_bump(&mut self, _peer: &str, _key: &MessageKey, _timer: Option<Disappearing>, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidRecipient) }
    }
    fn send_reaction(&mut self, _peer: &str, _reaction: &Reaction, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidText) }
    }
    fn send_edit(&mut self, _peer: &str, _edit: &Edit, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidText) }
    }
    fn send_unsend(&mut self, _peer: &str, _revoke: &Revoke, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidText) }
    }
    fn send_timer(&mut self, _peer: &str, _seconds: u32, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidRecipient) }
    }
    /// To our own other devices only; see [`Client::send_sync`].
    fn send_sync(&mut self, _action: &SyncAction, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidRecipient) }
    }
    fn send_played(&mut self, _peer: &str, _key: &MessageKey, _timeout: Duration) -> SendReport {
        SendReport { message_id: String::new(), outcome: SendOutcome::NotSent(NotSentReason::InvalidRecipient) }
    }
    /// Content-free lines on why the last send stopped short, when it did.
    fn last_send_detail(&self) -> &[String] { &[] }
}

impl<T: Transport> TextSender for Client<T> {
    fn mark_next_forwarded(&mut self, forwarded: bool) { Client::mark_next_forwarded(self, forwarded); }
    fn name_next(&mut self, id: Option<i64>) { Client::name_next(self, id.and_then(|id| u64::try_from(id).ok())); }
    fn quote_next(&mut self, quoted: Option<(String, String)>) { Client::quote_next(self, quoted); }
    fn send_text(&mut self, peer: &str, text: &str, timer: Option<Disappearing>, timeout: Duration) -> SendReport {
        self.timed(timer, |client| Client::send_text(client, peer, text, timeout))
    }
    fn send_reply(&mut self, peer: &str, text: &str, target: &str, author: &str, timer: Option<Disappearing>,
        timeout: Duration) -> SendReport {
        self.timed(timer, |client| Client::send_reply(client, peer, text, target, author, timeout))
    }
    fn send_file(&mut self, peer: &str, file: &Upload, caption: &str, timer: Option<Disappearing>, timeout: Duration)
        -> Option<(SendReport, MediaStub)> {
        let mut media = self.media_connection(timeout)?.upload(file)?;
        if !caption.is_empty() { media.caption = Some(MessageText::plain(caption)); }
        Some((self.timed(timer, |client| client.send_media(peer, &media, timeout)), media))
    }
    fn upload_picture(&mut self, picture: &Upload, timeout: Duration) -> Option<Vec<u8>> {
        Some(self.media_connection(timeout)?.upload(picture)?.transport_payload)
    }
    fn send_linked(&mut self, peer: &str, card: &Share, reply: Option<(&str, &str)>,
        timer: Option<Disappearing>, timeout: Duration) -> SendReport {
        self.timed(timer, |client| Client::send_linked(client, peer, card, reply, timeout))
    }
    fn send_uploaded(&mut self, peer: &str, media: &MediaStub, timer: Option<Disappearing>, timeout: Duration)
        -> SendReport {
        self.timed(timer, |client| client.send_media(peer, media, timeout))
    }
    fn send_mention(&mut self, peer: &str, text: &str, mentions: &[Mention], reply: Option<(&str, &str)>,
        timer: Option<Disappearing>, timeout: Duration) -> SendReport {
        self.timed(timer, |client| Client::send_mention(client, peer, text, mentions, reply, timeout))
    }
    fn send_location(&mut self, peer: &str, point: Point, timer: Option<Disappearing>, timeout: Duration) -> SendReport {
        self.timed(timer, |client| Client::send_location(client, peer, point, timeout))
    }
    fn send_note_reply(&mut self, peer: &str, text: &str, note: &NoteReply, timer: Option<Disappearing>, timeout: Duration)
        -> SendReport {
        self.timed(timer, |client| Client::send_note_reply(client, peer, text, &note.quoted, note.ends_ms, timeout))
    }
    fn send_bump(&mut self, peer: &str, key: &MessageKey, timer: Option<Disappearing>, timeout: Duration) -> SendReport {
        self.timed(timer, |client| Client::send_bump(client, peer, key, timeout))
    }
    fn send_reaction(&mut self, peer: &str, reaction: &Reaction, timeout: Duration) -> SendReport { Client::send_reaction(self, peer, reaction, timeout) }
    fn send_edit(&mut self, peer: &str, edit: &Edit, timeout: Duration) -> SendReport { Client::send_edit(self, peer, edit, timeout) }
    fn send_unsend(&mut self, peer: &str, revoke: &Revoke, timeout: Duration) -> SendReport { Client::send_unsend(self, peer, revoke, timeout) }
    fn send_timer(&mut self, peer: &str, seconds: u32, timeout: Duration) -> SendReport { Client::send_timer(self, peer, seconds, timeout) }
    fn send_sync(&mut self, action: &SyncAction, timeout: Duration) -> SendReport { Client::send_sync(self, action, timeout) }
    fn send_played(&mut self, peer: &str, key: &MessageKey, timeout: Duration) -> SendReport { Client::send_played(self, peer, key, timeout) }
    fn last_send_detail(&self) -> &[String] { Client::last_send_detail(self) }
}

/// Where an encrypted send goes.
enum Chat {
    /// One other person, by account id.
    Person(String),
    /// A group, by the address the client knows it under.
    Group(String),
}

impl Chat {
    fn of(route: ThreadPeer, thread_id: &str) -> Option<Self> {
        match route {
            ThreadPeer::Peer(peer) => Some(Self::Person(peer)),
            ThreadPeer::Group => Some(Self::Group(messenger_e2ee::group::address(thread_id))),
            _ => None,
        }
    }

    fn address(&self) -> &str {
        match self { Self::Person(name) | Self::Group(name) => name }
    }

    /// Whether a message by `sender` can be one of this chat's.
    fn has(&self, account: &str, sender: &str) -> bool {
        match self {
            Self::Person(peer) => sender == peer || sender == account,
            Self::Group(_) => !sender.is_empty() && sender.bytes().all(|b| b.is_ascii_digit()),
        }
    }

    /// Names a message by `sender` to the others. Only a group must be told which other person wrote it.
    fn key(&self, account: &str, sender: &str, id: &str) -> MessageKey {
        let from_me = sender == account;
        let participant = (matches!(self, Self::Group(_)) && !from_me).then(|| format!("{sender}@msgr"));
        MessageKey { remote_jid: None, from_me: Some(from_me), id: Some(id.to_owned()), participant }
    }
}

/// The encrypted chat `thread`, when a message could go there as it stands.
fn ready_chat(store: &InboxStore, account: &str, thread: &str) -> Option<Chat> {
    let route = {
        let _writer = web_connector::inbox_write_lock();
        store.thread_route(account, thread).ok()?
    };
    if route.held.is_some() || route.blocked { return None; }
    match route.peer {
        ThreadPeer::Itself => Some(Chat::Person(account.to_owned())),
        peer => Chat::of(peer, thread),
    }
}

/// Runs one send request to its end. The request is handed to `sender` at most once, and only
/// for an encrypted chat with one person or a group the account is in: any other thread is
/// refused here, before the client is involved. Only a confirmed message is written to the inbox, under the thread, from the
/// account, keeping the id the message was sent with.
pub(crate) fn execute_send(sender: &mut impl TextSender, store: &mut InboxStore, shared: &Shared, account: &str,
    sequence: &mut u64, job: &SendJob) -> E2eeSend {
    let SendJob { request, thread_id, text, action, forwarded, reply, id } = job;
    let request = *request;
    let finish = |state: E2eeSend| { lock(&shared.status).e2ee.track_send(request, state.clone()); state };
    lock(&shared.status).e2ee.track_send(request, E2eeSend::Sending);
    // To our own devices and nobody else, so nothing about the chat stands in its way: a held or
    // blocked chat was deleted here all the same.
    if let SendAction::Sync(action) = action {
        if stopping(shared) || !shared.sending_allowed() { return finish(E2eeSend::not_sent(NOT_CONNECTED)); }
        let report = sender.send_sync(action, SEND_TIMEOUT);
        if matches!(report.outcome, SendOutcome::NotSent(_)) && !sender.last_send_detail().is_empty() {
            let mut status = lock(&shared.status);
            for line in sender.last_send_detail() { status.e2ee.note_detail(line); }
        }
        return finish(E2eeSend::from_outcome(&report.outcome));
    }
    // Never resolve the recipient from a partially replaced participant list.
    let route = {
        let _writer = web_connector::inbox_write_lock();
        store.thread_route(account, thread_id)
    };
    if route.as_ref().is_ok_and(|route| route.held.is_some()) { return finish(E2eeSend::not_sent(HELD_THREAD)); }
    if route.as_ref().is_ok_and(|route| route.blocked) { return finish(E2eeSend::not_sent(BLOCKED_THREAD)); }
    let chat = match route.map(|route| route.peer) {
        Ok(ThreadPeer::NotEncrypted) => return finish(E2eeSend::not_sent(NOT_ENCRYPTED)),
        Ok(ThreadPeer::NotOneToOne) => return finish(E2eeSend::not_sent(NOT_ONE_TO_ONE)),
        Ok(ThreadPeer::Unknown) => return finish(E2eeSend::not_sent(UNKNOWN_THREAD)),
        // The chat with ourselves: the account is the person, and the client sends to our other
        // devices only. Typing and read marks are never sent into it (`Chat::of` has no route).
        Ok(ThreadPeer::Itself) => Chat::Person(account.to_owned()),
        Ok(route) => match Chat::of(route, thread_id) {
            Some(chat) => chat,
            None => return finish(E2eeSend::not_sent(UNKNOWN_THREAD)),
        },
        Err(_) => return finish(E2eeSend::not_sent(INBOX_UNAVAILABLE)),
    };
    if stopping(shared) || !shared.sending_allowed() { return finish(E2eeSend::not_sent(NOT_CONNECTED)); }
    // Content disappears as the chat is set now. Read here, before anything leaves: without an
    // answer nothing is sent, never a message without the timer its chat may have.
    let stated = if matches!(action, SendAction::Text | SendAction::Linked(_) | SendAction::Reply(_) | SendAction::Mention { .. } | SendAction::File(_)
        | SendAction::Uploaded(_) | SendAction::Location(_) | SendAction::Bump(_) | SendAction::NoteReply(_)) {
        match send_setting(store, account, thread_id, &chat) {
            Ok(stated) => stated,
            Err(_) => return finish(E2eeSend::not_sent(INBOX_UNAVAILABLE)),
        }
    } else { None };
    let timer = stated.and_then(disappearing);
    // Stated for every send, so that none takes over the mark of one that stopped short.
    sender.mark_next_forwarded(*forwarded);
    sender.name_next(*id);
    // Before a file is uploaded for nothing.
    sender.quote_next(match reply.as_deref().map(|target| (target, reply_author(store, account, &chat, thread_id, target))) {
        Some((_, Err(reason))) => return finish(E2eeSend::not_sent(reason)),
        Some((target, Ok(author))) => Some((target.to_owned(), author)),
        None => None,
    });
    let mut sent_card = None;
    let (report, media) = match action {
        SendAction::Reaction(target) => return finish(execute_reaction(sender, store, shared, account, &chat, thread_id, target, text)),
        SendAction::Edit(target) => return finish(execute_edit(sender, store, shared, account, chat.address(), thread_id, target, text)),
        SendAction::Unsend(target) => return finish(execute_unsend(sender, store, shared, account, chat.address(), thread_id, target)),
        SendAction::Timer(seconds) => return finish(execute_timer(sender, store, shared, account, &chat, thread_id, *seconds)),
        SendAction::Played(target) => return finish(execute_played(sender, store, shared, account, &chat, thread_id, target)),
        // Told above.
        SendAction::Sync(_) => return finish(E2eeSend::not_sent(UNKNOWN_THREAD)),
        SendAction::File(file) => match sender.send_file(chat.address(), file, text, timer, SEND_TIMEOUT) {
            Some((report, media)) => (report, Some(media)),
            None => {
                lock(&shared.status).e2ee.note_upload_trouble();
                return finish(E2eeSend::not_sent(UPLOAD_FAILED));
            }
        },
        SendAction::Uploaded(media) => {
            (sender.send_uploaded(chat.address(), media, timer, SEND_TIMEOUT), Some((**media).clone()))
        }
        SendAction::Reply(target) => match reply_author(store, account, &chat, thread_id, target) {
            Ok(author) => (sender.send_reply(chat.address(), text, target, &author, timer, SEND_TIMEOUT), None),
            Err(reason) => return finish(E2eeSend::not_sent(reason)),
        },
        SendAction::Mention { mentions, reply } => {
            let author = match reply.as_deref().map(|target| reply_author(store, account, &chat, thread_id, target)) {
                Some(Err(reason)) => return finish(E2eeSend::not_sent(reason)),
                other => other.and_then(Result::ok),
            };
            if !matches!(chat, Chat::Group(_)) || !mention_allowed(store, account, thread_id, text, mentions) {
                return finish(E2eeSend::not_sent(MENTION_CHANGED));
            }
            let quote = reply.as_deref().zip(author.as_deref());
            (sender.send_mention(chat.address(), text, mentions, quote, timer, SEND_TIMEOUT), None)
        }
        SendAction::Linked(linked) => {
            let quote = match linked.reply.as_deref().map(|target| (target, reply_author(store, account, &chat, thread_id, target))) {
                Some((_, Err(reason))) => return finish(E2eeSend::not_sent(reason)),
                Some((target, Ok(author))) => Some((target, author)),
                None => None,
            };
            let mut card = linked.card.clone();
            card.preview = linked.picture.as_ref().and_then(|picture| sender.upload_picture(picture, SEND_TIMEOUT));
            let quote = quote.as_ref().map(|(target, author)| (*target, author.as_str()));
            let report = sender.send_linked(chat.address(), &card, quote, timer, SEND_TIMEOUT);
            sent_card = Some(Content::Share(card));
            (report, None)
        }
        SendAction::Text => (sender.send_text(chat.address(), text, timer, SEND_TIMEOUT), None),
        // Saved as a received one is: by its text.
        SendAction::NoteReply(note) => match chat {
            Chat::Person(_) => (sender.send_note_reply(chat.address(), text, note, timer, SEND_TIMEOUT), None),
            Chat::Group(_) => return finish(E2eeSend::not_sent(NOT_ONE_TO_ONE)),
        },
        SendAction::Bump(target) => match reply_author(store, account, &chat, thread_id, target) {
            Ok(author) => {
                let mut key = chat.key(account, &author, target);
                // Messenger names the author here, where other keys name the chat; a group is itself.
                key.remote_jid = Some(match &chat { Chat::Person(_) => format!("{author}@msgr"), Chat::Group(_) => chat.address().to_owned() });
                (sender.send_bump(chat.address(), &key, timer, SEND_TIMEOUT), None)
            }
            Err(reason) => return finish(E2eeSend::not_sent(reason)),
        },
        SendAction::Location(point) => (sender.send_location(chat.address(), *point, timer, SEND_TIMEOUT), None),
    };
    let state = E2eeSend::from_outcome(&report.outcome);
    if matches!(report.outcome, SendOutcome::NotSent(_)) && !sender.last_send_detail().is_empty() {
        let mut status = lock(&shared.status);
        for line in sender.last_send_detail() { status.e2ee.note_detail(line); }
    }
    if let SendOutcome::Confirmed(confirmation) = &report.outcome {
        lock(&shared.status).name_send(request, &report.message_id);
        let timestamp_ms = confirmation.server_time.map_or_else(now_ms, |seconds| seconds.saturating_mul(1000));
        let message = InboxMessage { id: report.message_id.clone(), thread_id: thread_id.clone(), sender_id: account.to_owned(),
            body: match action {
                SendAction::Linked(linked) => linked.card.message_text.clone().unwrap_or_default(),
                _ => text.clone(),
            }, timestamp_ms };
        // Our own copy gets the deadline that a copy from another of our devices would, saved
        // in the same transaction.
        let deadline = |message: &InboxMessage| stated.and_then(|stated| stated.message_timer(message, true, now_ms()));
        let saved_id = message.id.clone();
        let note_forwarded = |store: &mut InboxStore| {
            if *forwarded { let _ = store.mark_forwarded(account, &[(thread_id.clone(), saved_id.clone())]); }
        };
        let link_id = message.id.clone();
        let note_reply = |store: &mut InboxStore| {
            let Some(target) = reply else { return };
            let link = ReplyLink { thread_id: thread_id.clone(), message_id: link_id.clone(), target_id: target.clone() };
            if web_connector::save_links(store, account, &[link]).is_err() {
                lock(&shared.status).e2ee.note_detail("storage: sent reply link unavailable");
            }
        };
        // A sent place is saved as a received one is, so it shows as the same card.
        if let SendAction::Location(point) = action {
            let read = Read { thread: thread_id.clone(), id: message.id.clone(), sender: message.sender_id.clone(),
                content: ReadContent::Place(StoredPlace { latitude_e7: point.latitude_e7(), longitude_e7: point.longitude_e7(),
                    name: String::new(), address: String::new(), live: false }) };
            let timers: Vec<MessageTimer> = deadline(&message).into_iter().collect();
            let change = InboxChange::Attachment { message, kind: MessageKind::Location };
            match persist_changes_expiring(store, account, &[change], (&timers, now_ms())) {
                Ok(_) => {
                    save_read(store, account, &[read]);
                    note_reply(store);
                    lock(&shared.status).e2ee.sent += 1;
                }
                Err(_) => lock(&shared.status).e2ee.note_detail("storage: sent location unavailable"),
            }
            return finish(state);
        }
        // As a received one is kept: a row of its kind that points at the message.
        if let SendAction::Bump(target) = action {
            let link = ReplyLink { thread_id: thread_id.clone(), message_id: message.id.clone(), target_id: target.clone() };
            let timers: Vec<MessageTimer> = deadline(&message).into_iter().collect();
            let change = InboxChange::Attachment { message, kind: MessageKind::Bumped };
            let saved = persist_changes_expiring(store, account, &[change], (&timers, now_ms())).is_ok()
                && web_connector::save_links(store, account, &[link]).is_ok();
            let mut status = lock(&shared.status);
            if saved { status.e2ee.sent += 1; } else { status.e2ee.note_detail("storage: sent bump unavailable"); }
            drop(status);
            return finish(state);
        }
        if let Some(stub) = media {
            let mut message = message;
            // Our own view-once picture or video is neither kept nor openable.
            message.body = attachment_text(&stub).to_owned();
            let id = message.id.clone();
            let timers: Vec<MessageTimer> = deadline(&message).into_iter().collect();
            let change = InboxChange::Attachment { message, kind: attachment_kind(&stub) };
            match persist_changes_expiring(store, account, &[change], (&timers, now_ms())) {
                Ok(_) => {
                    if !stub.view_once { let _ = shared.save_descriptor(store, &id, &stub.transport_payload); }
                    note_forwarded(store);
                    if let Some(set) = &stub.set {
                        let _ = store.mark_sets(account, &[set_place(thread_id, &id, set)]);
                    }
                    note_reply(store);
                    lock(&shared.status).e2ee.sent += 1;
                }
                Err(_) => lock(&shared.status).e2ee.note_detail("storage: sent attachment unavailable"),
            }
            return finish(state);
        }
        let timers: Vec<MessageTimer> = deadline(&message).into_iter().collect();
        match web_connector::persist_expiring(store, account, &[], &[message], (&timers, now_ms()), sequence, "e2ee") {
            Ok(inserted) => {
                let target = match action {
                    SendAction::Reply(target) | SendAction::Mention { reply: Some(target), .. } => Some(target),
                    SendAction::Linked(linked) => linked.reply.as_ref(),
                    _ => None,
                };
                // Shown as a received one is.
                if let Some((card, picture)) = sent_card.as_ref().and_then(web_connector::cards::sealed) {
                    let own = web_connector::cards::Received { thread: thread_id.clone(), id: report.message_id.clone(), card,
                        story: sent_card.as_ref().and_then(web_connector::cards::story).map(|id| (id.to_owned(), account.to_owned())) };
                    for id in web_connector::cards::save(store, account, &[own]) {
                        if let Some(picture) = &picture { let _ = shared.save_descriptor(store, &id, picture); }
                    }
                }
                if let Some(target) = target {
                    let link = ReplyLink {thread_id:thread_id.clone(), message_id:report.message_id.clone(), target_id:target.clone()};
                    if web_connector::save_links(store,account,&[link]).is_err() {
                        lock(&shared.status).e2ee.note_detail("storage: sent reply link unavailable");
                    }
                }
                if let SendAction::Mention { mentions, .. } = action {
                    let spans = mentions.iter().map(|m| MentionSpan { offset: m.offset, length: m.length, target: m.id.to_string() }).collect();
                    let sent = MessageMentions { thread_id: thread_id.clone(), message_id: report.message_id.clone(), spans };
                    if web_connector::save_mentions(store, account, &[sent]).is_err() {
                        lock(&shared.status).e2ee.note_detail("storage: sent mention unavailable");
                    }
                }
                note_forwarded(store);
                lock(&shared.status).e2ee.sent += inserted as u64;
            }
            // It was delivered; only our own copy is missing. Say so, and do not touch the send.
            Err((step, code)) => lock(&shared.status).e2ee.note_detail(&format!("storage: sent message {step} {code}")),
        }
    }
    finish(state)
}

/// The chat's setting to state on a send. One person's chat may still have it filed under
/// their account ID, before the two were matched.
fn send_setting(store: &InboxStore, account: &str, thread_id: &str, chat: &Chat) -> Result<Option<Ephemeral>, ()> {
    #[cfg(test)]
    if tests::SETTING_UNREADABLE.get() { return Err(()); }
    let _writer = web_connector::inbox_write_lock();
    match chat {
        Chat::Person(peer) => store.send_setting(account, &[thread_id, peer]),
        Chat::Group(_) => store.send_setting(account, &[thread_id]),
    }.map_err(|_| ())
}

/// The setting as the client states it, with how long it may keep the message to seal again.
fn disappearing(stated: Ephemeral) -> Option<Disappearing> {
    Some(Disappearing {
        setting: EphemeralSetting {
            expiration_secs: stated.lifetime_secs,
            setting_timestamp: stated.set_at,
            reset: None,
            kind: stated.kind,
        },
        keep_ms: stated.own_window_ms()?,
    })
}

/// Who wrote the message being replied to. It must be a live message of this chat.
fn reply_author(store: &InboxStore, account: &str, chat: &Chat, thread_id: &str, target: &str)
    -> Result<String, (&'static str, u32)> {
    let original = match store.message(target) {
        Ok(Some(m)) if m.thread_id == thread_id && chat.has(account, &m.sender_id) => m,
        Ok(_) => return Err(UNKNOWN_MESSAGE),
        Err(_) => return Err(INBOX_UNAVAILABLE),
    };
    if !store.message_detail(target).is_ok_and(|d| !d.unsent) { return Err(UNKNOWN_MESSAGE); }
    Ok(original.sender_id)
}

/// The last check before a mention leaves: the spans fit exactly the text being sent and every
/// person named is still a member of this group.
fn mention_allowed(store: &InboxStore, account: &str, thread_id: &str, text: &str, mentions: &[Mention]) -> bool {
    if !mention::fits(text, mentions) || mentions.iter().any(|m| m.everyone) { return false; }
    let targets: Vec<String> = mentions.iter().map(|m| m.id.to_string()).collect();
    let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
    store.may_mention(account, thread_id, &targets).unwrap_or(false)
}

/// The account a mention's `<id>@msgr` address names.
fn mentioned_person(jid: &str) -> Option<&str> {
    let user = jid.strip_suffix("@msgr")?.split(['.', ':']).next()?;
    (!user.is_empty() && user.len() <= 20 && user.bytes().all(|b| b.is_ascii_digit())).then_some(user)
}

/// The mentions of a received text or caption: its explicit spans, then the `@<id>` placeholders
/// some clients leave in the text for people it only lists. Spans are checked when they are shown.
fn mentions_of(content: &Content) -> Vec<MentionSpan> {
    let text = match content {
        Content::Text(text) => text,
        Content::ExtendedText(extended) => &extended.text,
        Content::Media(stub) => match &stub.caption {
            Some(caption) => caption,
            None => return Vec::new(),
        },
        _ => return Vec::new(),
    };
    let mut found: Vec<MentionSpan> = text.mentions.iter().take(MAX_MENTIONS).filter_map(|m| {
        let target = mentioned_person(m.jid.as_deref()?)?;
        Some(MentionSpan { offset: m.offset, length: m.length, target: target.to_owned() })
    }).collect();
    for jid in text.mentioned_jids.iter().take(MAX_MENTIONS) {
        let Some(user) = mentioned_person(jid) else { continue };
        if found.iter().any(|span| span.target == user) { continue; }
        let needle = format!("@{user}");
        for (at, _) in text.text.match_indices(&needle) {
            if found.len() >= MAX_MENTIONS { break; }
            let rest = &text.text[at + needle.len()..];
            // A longer number is someone else.
            if rest.starts_with(|c: char| c.is_ascii_digit()) { continue; }
            let length = needle.len() + if rest.starts_with("@msgr") { "@msgr".len() } else { 0 };
            let offset = u32::try_from(text.text[..at].encode_utf16().count()).unwrap_or(u32::MAX);
            found.push(MentionSpan { offset, length: length as u32, target: user.to_owned() });
        }
    }
    found
}

/// A confirmed local change needs the same refresh signal as a remote echo.
/// Missing or duplicate echoes must neither stall the UI nor count twice.
fn confirmed_change(shared: &Shared, store: &mut InboxStore, account: &str, change: InboxChange) {
    let changes = [change];
    match persist_changes(store, account, &changes) {
        Ok(outcomes) => {
            if let InboxChange::Unsend { message_id, .. } = &changes[0]
                && outcomes.first() == Some(&ChangeOutcome::Applied)
                && let Some(file) = shared.descriptor(message_id) {
                let _ = file.erase();
            }
            tally(&mut lock(&shared.status).e2ee, &changes, &outcomes);
        }
        Err(_) => lock(&shared.status).e2ee.note_detail("storage: sent change unavailable"),
    }
}

/// Sends one reaction and, only once it is confirmed, records it as the account's own. The target
/// must be a message stored in this thread; whether it is the account's own decides `fromMe`.
fn execute_reaction(sender: &mut impl TextSender, store: &mut InboxStore, shared: &Shared, account: &str, chat: &Chat,
    thread_id: &str, target: &str, emoji: &str) -> E2eeSend {
    let key = match store.message(target) {
        Ok(Some(message)) if message.thread_id == thread_id && chat.has(account, &message.sender_id)
            && store.message_detail(target).is_ok_and(|d| !d.unsent) => chat.key(account, &message.sender_id, target),
        Ok(_) => return E2eeSend::not_sent(UNKNOWN_MESSAGE),
        Err(_) => return E2eeSend::not_sent(INBOX_UNAVAILABLE),
    };
    if stopping(shared) || !shared.sending_allowed() { return E2eeSend::not_sent(NOT_CONNECTED); }
    let sent_at = now_ms();
    let reaction = Reaction { key,
        emoji: emoji.to_owned(), sender_timestamp_ms: Some(sent_at as i64) };
    let report = sender.send_reaction(chat.address(), &reaction, SEND_TIMEOUT);
    if matches!(report.outcome, SendOutcome::NotSent(_)) && !sender.last_send_detail().is_empty() {
        let mut status = lock(&shared.status);
        for line in sender.last_send_detail() { status.e2ee.note_detail(line); }
    }
    if matches!(report.outcome, SendOutcome::Confirmed(_)) {
        let change = InboxChange::Reaction { message_id: target.to_owned(), sender_id: account.to_owned(), emoji: emoji.to_owned(), timestamp_ms: sent_at };
        confirmed_change(shared, store, account, change);
    }
    E2eeSend::from_outcome(&report.outcome)
}

/// Tells the sender of a view-once message that it was opened. The message must be someone else's
/// in this thread. Nothing here changes: opening used it up already.
fn execute_played(sender: &mut impl TextSender, store: &mut InboxStore, shared: &Shared, account: &str, chat: &Chat,
    thread_id: &str, target: &str) -> E2eeSend {
    let key = match store.message(target) {
        Ok(Some(message)) if message.thread_id == thread_id && message.sender_id != account
            && chat.has(account, &message.sender_id) => chat.key(account, &message.sender_id, target),
        Ok(_) => return E2eeSend::not_sent(UNKNOWN_MESSAGE),
        Err(_) => return E2eeSend::not_sent(INBOX_UNAVAILABLE),
    };
    if stopping(shared) || !shared.sending_allowed() { return E2eeSend::not_sent(NOT_CONNECTED); }
    let report = sender.send_played(chat.address(), &key, SEND_TIMEOUT);
    if matches!(report.outcome, SendOutcome::NotSent(_)) && !sender.last_send_detail().is_empty() {
        let mut status = lock(&shared.status);
        for line in sender.last_send_detail() { status.e2ee.note_detail(line); }
    }
    E2eeSend::from_outcome(&report.outcome)
}

/// Only a picture or a video can be sent to be opened once.
fn may_be_once(file: &Upload) -> bool {
    matches!(file.kind, MediaKind::Image | MediaKind::Video) && !file.gif
}

/// Edits one of the account's own messages. The target must be stored in this thread and written by
/// this account; anything else is refused before the client is involved. Only a confirmed edit is
/// recorded as the account's own, so the inbox shows the new text at once.
fn execute_edit(sender: &mut impl TextSender, store: &mut InboxStore, shared: &Shared, account: &str, peer: &str,
    thread_id: &str, target: &str, new_text: &str) -> E2eeSend {
    if let Err(reason) = own_message(store, account, thread_id, target, Some(new_text)) { return E2eeSend::not_sent(reason); }
    if stopping(shared) || !shared.sending_allowed() { return E2eeSend::not_sent(NOT_CONNECTED); }
    let edit = Edit { key: MessageKey { remote_jid: None, from_me: Some(true), id: Some(target.to_owned()), participant: None },
        new_text: MessageText::plain(new_text), timestamp_ms: Some(now_ms() as i64) };
    let report = sender.send_edit(peer, &edit, SEND_TIMEOUT);
    if matches!(report.outcome, SendOutcome::NotSent(_)) && !sender.last_send_detail().is_empty() {
        let mut status = lock(&shared.status);
        for line in sender.last_send_detail() { status.e2ee.note_detail(line); }
    }
    if matches!(report.outcome, SendOutcome::Confirmed(_)) {
        let change = InboxChange::Edit { message_id: target.to_owned(), sender_id: account.to_owned(), text: new_text.to_owned(), edited_at_ms: now_ms() };
        confirmed_change(shared, store, account, change);
    }
    E2eeSend::from_outcome(&report.outcome)
}

/// Unsends (deletes for everyone) one of the account's own messages. The target must be stored in
/// this thread and written by this account; anything else is refused before the client is involved.
/// Only a confirmed unsend is recorded, so the inbox drops the message at once.
fn execute_unsend(sender: &mut impl TextSender, store: &mut InboxStore, shared: &Shared, account: &str, peer: &str,
    thread_id: &str, target: &str) -> E2eeSend {
    if let Err(reason) = own_message(store, account, thread_id, target, None) { return E2eeSend::not_sent(reason); }
    if stopping(shared) || !shared.sending_allowed() { return E2eeSend::not_sent(NOT_CONNECTED); }
    let revoke = Revoke { key: MessageKey { remote_jid: None, from_me: Some(true), id: Some(target.to_owned()), participant: None } };
    let report = sender.send_unsend(peer, &revoke, SEND_TIMEOUT);
    if matches!(report.outcome, SendOutcome::NotSent(_)) && !sender.last_send_detail().is_empty() {
        let mut status = lock(&shared.status);
        for line in sender.last_send_detail() { status.e2ee.note_detail(line); }
    }
    if matches!(report.outcome, SendOutcome::Confirmed(_)) {
        let change = InboxChange::Unsend { message_id: target.to_owned(), sender_id: account.to_owned() };
        confirmed_change(shared, store, account, change);
    }
    E2eeSend::from_outcome(&report.outcome)
}

/// Sends a chat's new disappearing setting, which only a chat with one person has. The setting
/// here changes only once the server has accepted it, as of that time and by the rule a received
/// one goes by, so a newer received setting stays. No message is written, and the messages
/// already in the chat keep their deadlines.
fn execute_timer(sender: &mut impl TextSender, store: &mut InboxStore, shared: &Shared, account: &str, chat: &Chat,
    thread_id: &str, seconds: u32) -> E2eeSend {
    if !matches!(chat, Chat::Person(_)) { return E2eeSend::not_sent(NOT_ONE_TO_ONE); }
    let report = sender.send_timer(chat.address(), seconds, SEND_TIMEOUT);
    if matches!(report.outcome, SendOutcome::NotSent(_)) && !sender.last_send_detail().is_empty() {
        let mut status = lock(&shared.status);
        for line in sender.last_send_detail() { status.e2ee.note_detail(line); }
    }
    if let SendOutcome::Confirmed(confirmation) = &report.outcome {
        let now = now_ms();
        let accepted_ms = confirmation.server_time.map_or(now, |seconds| seconds.saturating_mul(1000));
        // Stated on what we send next with its time in milliseconds, as the web client does.
        let stated = Ephemeral { lifetime_secs: seconds, set_at: Some(accepted_ms.min(i64::MAX as u64) as i64), kind: 0 };
        let saved = {
            let _writer = web_connector::inbox_write_lock();
            store.set_chat_timer(account, thread_id, stated.chat_timer(accepted_ms, now), Some(&stated))
        };
        match saved {
            Ok(true) => lock(&shared.status).redraw(),
            Ok(false) => {}
            // It was delivered; only our own copy of the setting is missing.
            Err(_) => lock(&shared.status).e2ee.note_detail("storage: sent setting unavailable"),
        }
    }
    E2eeSend::from_outcome(&report.outcome)
}

/// An edit or unsend target must be a message stored in this thread and sent by this account. A
/// message that is not stored here is unknown; one stored here but written by someone else is not
/// yours to change.
fn own_message(store: &InboxStore, account: &str, thread_id: &str, target: &str, replacement: Option<&str>) -> Result<(), (&'static str, u32)> {
    match store.message(target) {
        Ok(Some(message)) if message.thread_id == thread_id => {
            if message.sender_id != account { return Err(NOT_YOUR_MESSAGE); }
            let detail = store.message_detail(target).map_err(|_| INBOX_UNAVAILABLE)?;
            if detail.unsent || replacement.is_some_and(|text| detail.kind != MessageKind::Text || text == message.body) {
                return Err(UNKNOWN_MESSAGE);
            }
            Ok(())
        }
        Ok(_) => Err(UNKNOWN_MESSAGE),
        Err(_) => Err(INBOX_UNAVAILABLE),
    }
}

/// What one decrypted message becomes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Mapped {
    Save(InboxMessage),
    /// An attachment, edit, unsend or reaction, applied after the plain messages of the same batch.
    Change(InboxChange),
    /// No usable thread key: the chat could not be tied to a conversation.
    Unmapped,
    /// Not stored: unsupported content, empty or oversized text, unusable ids.
    Other,
}

fn usable_id(id: &str) -> bool { !id.is_empty() && id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control) }

fn usable_text(text: &str) -> bool { !text.is_empty() && text.len() <= MAX_BODY_BYTES }

fn usable_emoji(emoji: &str) -> bool { emoji.len() <= MAX_EMOJI_BYTES && !emoji.chars().any(char::is_control) }

/// The attachment kind the reader draws a placeholder for. A voice note is audio flagged push-to-talk.
fn attachment_kind(stub: &MediaStub) -> MessageKind {
    if stub.view_once { return once_kind(stub); }
    match stub.kind {
        Some(MediaKind::Image) => MessageKind::Image,
        Some(MediaKind::Video) if media::gif_playback(&stub.transport_payload) =>
            if media::states_picture(&stub.transport_payload) { MessageKind::Image } else { MessageKind::Gif },
        Some(MediaKind::Video) => MessageKind::Video,
        Some(MediaKind::Audio) if stub.voice_note == Some(true) => MessageKind::Voice,
        Some(MediaKind::Audio) => MessageKind::Audio,
        Some(MediaKind::Document) => MessageKind::Document,
        Some(MediaKind::Sticker) => MessageKind::Sticker,
        None => MessageKind::Other,
    }
}

/// The text kept with an attachment: its caption, or for a document its file name. Empty when the
/// stub carries neither, or when the text is unusable; the attachment is still stored.
fn attachment_text(stub: &MediaStub) -> &str {
    let caption = stub.caption.as_ref().map(|text| text.text.as_str()).filter(|text| usable_text(text));
    let name = stub.file_name.as_deref().filter(|name| usable_text(name) && stub.kind == Some(MediaKind::Document));
    caption.or(name).unwrap_or("")
}

/// A shared place or a poll's words, to be saved beside the row that says one came.
pub(crate) struct Read {
    thread: String,
    id: String,
    sender: String,
    content: ReadContent,
}

enum ReadContent {
    Place(StoredPlace),
    Poll(StoredPoll),
    Contact(StoredContact),
}

/// What [`map_message`] leaves out of the row for this content.
fn read_content(content: &Content) -> Option<ReadContent> {
    match content {
        Content::Place(place) => Some(ReadContent::Place(StoredPlace {
            latitude_e7: place.latitude_e7, longitude_e7: place.longitude_e7,
            name: place.name.clone(), address: place.address.clone(), live: place.live,
        })),
        Content::Poll(poll) => Some(ReadContent::Poll(StoredPoll {
            question: poll.question.clone(), options: poll.options.clone(),
        })),
        Content::Contact(contact) => Some(ReadContent::Contact(StoredContact {
            name: contact.name.clone(),
            details: contact.details.iter().map(|detail| match detail {
                ContactDetail::Phone(number) => (false, number.clone()),
                ContactDetail::Email(address) => (true, address.clone()),
            }).collect(),
        })),
        _ => None,
    }
}

/// Saves them once their rows are stored. A failure leaves the plain line and never ends the
/// connection.
fn save_read(store: &mut InboxStore, account: &str, read: &[Read]) {
    if read.is_empty() {
        return;
    }
    let _writer = web_connector::inbox_write_lock();
    for row in read {
        let content = match &row.content {
            ReadContent::Place(place) => Readable::Place(place),
            ReadContent::Poll(poll) => Readable::Poll(poll),
            ReadContent::Contact(contact) => Readable::Contact(contact),
        };
        let _ = store.store_readable(account, &row.thread, &row.id, &row.sender, content);
    }
}

/// Text with a thread key becomes an inbox message. The thread key is the chat JID's user part.
/// For a one-to-one chat that is the other person's account ID, not the LightSpeed thread key of
/// the same conversation, so the message is stored under a key with no thread row until
/// [`adopt`] moves it into its encrypted thread. An attachment is stored the same way, with its kind.
/// An edit, unsend or reaction becomes a change to the message it names. A location or poll, and
/// a message of a type that is known but not read, becomes a row of its kind. Anything else is
/// only counted.
pub(crate) fn map_message(message: &IncomingMessage, now_ms: u64) -> Mapped {
    let Some(thread) = message.thread_key.as_deref().filter(|key| usable_id(key)) else { return Mapped::Unmapped };
    let sender = message.sender.user.as_str();
    if !usable_id(sender) { return Mapped::Other; }
    let stanza_ms = message.timestamp.map_or(now_ms, |seconds| seconds.saturating_mul(1000));
    // A time the sender stated, in milliseconds; the stanza's own time stands in for a missing one.
    let stated = |value: Option<i64>| value.and_then(|ms| u64::try_from(ms).ok()).unwrap_or(stanza_ms);
    match &message.content {
        Content::Text(_) | Content::ExtendedText(_) | Content::Share(_) => {
            let text = match &message.content {
                Content::Share(share) => share.message_text.as_deref(),
                content => content.plain_text(),
            }.filter(|text| usable_text(text));
            // A card stands for a message that has no text of its own.
            let Some(text) = text.or_else(|| web_connector::cards::sealed(&message.content).map(|_| "")) else { return Mapped::Other };
            if !usable_id(&message.message_id) { return Mapped::Other; }
            Mapped::Save(InboxMessage { id: message.message_id.clone(), thread_id: thread.to_owned(), sender_id: sender.to_owned(),
                body: text.to_owned(), timestamp_ms: stanza_ms })
        }
        Content::Media(stub) => {
            if !usable_id(&message.message_id) { return Mapped::Other; }
            let message = InboxMessage { id: message.message_id.clone(), thread_id: thread.to_owned(), sender_id: sender.to_owned(),
                body: attachment_text(stub).to_owned(), timestamp_ms: stanza_ms };
            Mapped::Change(InboxChange::Attachment { message, kind: attachment_kind(stub) })
        }
        Content::Edit(edit) => match edit.target_id().filter(|id| usable_id(id)) {
            Some(target) if usable_text(&edit.new_text.text) => Mapped::Change(InboxChange::Edit {
                message_id: target.to_owned(), sender_id: sender.to_owned(), text: edit.new_text.text.clone(),
                edited_at_ms: stated(edit.timestamp_ms) }),
            _ => Mapped::Other,
        },
        Content::Revoke(revoke) => match revoke.target_id().filter(|id| usable_id(id)) {
            Some(target) => Mapped::Change(InboxChange::Unsend { message_id: target.to_owned(), sender_id: sender.to_owned() }),
            None => Mapped::Other,
        },
        Content::Reaction(reaction) => match reaction.target_id().filter(|id| usable_id(id)) {
            Some(target) if usable_emoji(&reaction.emoji) => Mapped::Change(InboxChange::Reaction {
                message_id: target.to_owned(), sender_id: sender.to_owned(), emoji: reaction.emoji.clone(),
                timestamp_ms: stated(reaction.sender_timestamp_ms) }),
            _ => Mapped::Other,
        },
        // The place, poll or contact itself is saved beside the row. A place or contact may come
        // with typed words.
        Content::Place(_) | Content::Poll(_) | Content::Contact(_) => {
            if !usable_id(&message.message_id) { return Mapped::Other; }
            let (kind, typed) = match &message.content {
                Content::Place(place) => (if place.live { MessageKind::LiveLocation } else { MessageKind::Location },
                    place.typed.as_deref().filter(|text| usable_text(text))),
                Content::Contact(contact) => (MessageKind::Contact, contact.typed.as_deref().filter(|text| usable_text(text))),
                _ => (MessageKind::Poll, None),
            };
            let message = InboxMessage { id: message.message_id.clone(), thread_id: thread.to_owned(), sender_id: sender.to_owned(),
                body: typed.unwrap_or("").to_owned(), timestamp_ms: stanza_ms };
            Mapped::Change(InboxChange::Attachment { message, kind })
        }
        // A row that says what came, with nothing of the message itself.
        Content::Unshown(unshown) => {
            if !usable_id(&message.message_id) { return Mapped::Other; }
            let message = InboxMessage { id: message.message_id.clone(), thread_id: thread.to_owned(), sender_id: sender.to_owned(),
                body: String::new(), timestamp_ms: stanza_ms };
            Mapped::Change(InboxChange::Attachment { message, kind: unshown_kind(*unshown) })
        }
        // A row that says it was done. `absorb` links it to the message it names.
        Content::Bump(key) => {
            if !usable_id(&message.message_id) || !key.id.as_deref().is_some_and(usable_id) { return Mapped::Other; }
            let message = InboxMessage { id: message.message_id.clone(), thread_id: thread.to_owned(), sender_id: sender.to_owned(),
                body: String::new(), timestamp_ms: stanza_ms };
            Mapped::Change(InboxChange::Attachment { message, kind: MessageKind::Bumped })
        }
        // A row that says only that one came. Replay is not offered on our own copy from
        // another device, which cannot be opened here.
        Content::ViewOnce { media, replay } => {
            if !usable_id(&message.message_id) { return Mapped::Other; }
            let kind = match once_kind(media) {
                MessageKind::OncePhoto if *replay && !message.from_me => MessageKind::ReplayPhoto,
                MessageKind::OnceVideo if *replay && !message.from_me => MessageKind::ReplayVideo,
                kind => kind,
            };
            let message = InboxMessage { id: message.message_id.clone(), thread_id: thread.to_owned(), sender_id: sender.to_owned(),
                body: String::new(), timestamp_ms: stanza_ms };
            Mapped::Change(InboxChange::Attachment { message, kind })
        }
        // Taken by `absorb`, which knows who it came from. None of them is ever a row.
        Content::ViewOncePlayed(_) | Content::Sync(_) | Content::PollVote(_) | Content::Screenshot { .. } | Content::Unsupported(_) => Mapped::Other,
    }
}

fn once_kind(media: &MediaStub) -> MessageKind {
    if media.kind == Some(MediaKind::Video) { MessageKind::OnceVideo } else { MessageKind::OncePhoto }
}

fn unshown_kind(unshown: Unshown) -> MessageKind {
    match unshown {
        Unshown::ViewOnce => MessageKind::ViewOnce,
        Unshown::Media => MessageKind::Camera,
        Unshown::Location => MessageKind::Location,
        Unshown::LiveLocation => MessageKind::LiveLocation,
        Unshown::Contacts => MessageKind::Contact,
        Unshown::Poll => MessageKind::Poll,
        Unshown::Invite => MessageKind::Invite,
    }
}

/// What one pump produced: plain messages, saved first as a batch, and the changes to apply after
/// them in arrival order, so an edit or reaction that arrives with its message finds it.
#[derive(Default)]
pub(crate) struct Incoming {
    pub(crate) messages: Vec<InboxMessage>,
    replies: Vec<ReplyLink>,
    mentions: Vec<MessageMentions>,
    /// Chat and message of what was sent on from elsewhere.
    forwarded: Vec<(String, String)>,
    sets: Vec<messenger_core::sqlite::inbox::SetPlace>,
    cards: Vec<web_connector::cards::Received>,
    read: Vec<Read>,
    /// Polls whose votes can be opened, and votes to count.
    polls: Vec<e2ee_poll_votes::NewPoll>,
    votes: Vec<HeldVote>,
    /// Group notices whose lines are to be saved.
    groups: Vec<GroupNotice>,
    /// Screenshots whose lines are to be saved.
    captures: Vec<Capture>,
    /// Calls that are over, whose lines are to be saved.
    calls: Vec<CallNotice>,
    /// Notices that someone opened a view-once message of ours.
    played: Vec<Played>,
    pub(crate) changes: Vec<InboxChange>,
    /// Deadlines of the messages above, and each chat's newly stated setting.
    timers: Vec<MessageTimer>,
    chat_timers: Vec<(String, ChatTimer, Ephemeral)>,
    /// Deletions another device of this account made.
    deletions: Vec<Deletion>,
}

/// That `viewer`, in `chat`, opened message `id`.
struct Played {
    chat: String,
    viewer: String,
    id: String,
}

/// One deletion as it came: who sent it, when, and what it names.
struct Deletion {
    sender: String,
    sent_ms: u64,
    action: SyncAction,
}

/// Counts only: the parts name chats and messages.
impl std::fmt::Debug for Incoming {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Incoming")
            .field("messages", &self.messages.len())
            .field("changes", &self.changes.len())
            .finish_non_exhaustive()
    }
}

impl Incoming {
    fn is_empty(&self) -> bool {
        self.messages.is_empty() && self.changes.is_empty() && self.chat_timers.is_empty() && self.groups.is_empty() && self.calls.is_empty()
            && self.deletions.is_empty() && self.votes.is_empty() && self.played.is_empty()
    }
}

/// How long a call rings when nothing says that it ended. Callers were seen to wait 51 seconds.
const RINGING_MS: u64 = 60_000;

/// Drops the offers of restricted people's calls, so they neither ring nor leave a missed-call
/// note. The signal does not say whether a call is a group's, so theirs there is quiet as well.
fn quiet_restricted_calls(store: &InboxStore, account: &str, events: &mut Vec<ClientEvent>) {
    events.retain(|event| {
        let caller = match event {
            ClientEvent::Call { offer: true, caller, .. } if *caller != 0 => caller.to_string(),
            ClientEvent::CallNotice(notice) if notice.state == CallState::Started => notice.actor.clone(),
            _ => return true,
        };
        !store.is_restricted(account, &caller).unwrap_or(false)
    });
}

/// Folds one client event into the status and collects what to save. Open and close are the
/// caller's business.
pub(crate) fn absorb(status: &mut E2eeStatus, event: ClientEvent, now_ms: u64, out: &mut Incoming) {
    match event {
        ClientEvent::Call {token,offer,video,timestamp,caller,answered} => {
            status.expire_call(now_ms);
            let start = timestamp.saturating_mul(1000);
            let until = start.saturating_add(45_000);
            if !offer {
                status.end_call(token, answered, now_ms);
            } else if status.rings(token, start, until, now_ms) {
                status.call = Some((token,until,video));
                status.call_caller = (caller != 0).then_some(caller);
                status.call_thread = None;
            }
        }
        ClientEvent::CallNotice(notice) => {
            status.expire_call(now_ms);
            let start = notice.timestamp.saturating_mul(1000);
            let until = start.saturating_add(RINGING_MS);
            if notice.state != CallState::Started {
                let joined = status.joined_calls.contains(&notice.token);
                if joined { status.call_over = Some(notice.token); }
                status.end_call(notice.token, joined || notice.state == CallState::Ended, now_ms);
                out.calls.push(*notice);
            } else if !notice.from_me && status.rings(notice.token, start, until, now_ms) {
                status.call = Some((notice.token, until, notice.video));
                status.call_caller = notice.chat.parse().ok().filter(|_| !notice.group);
                status.call_thread = notice.group.then_some(notice.chat);
            }
        }
        // Only another device of this account may delete anything here: its own message to us,
        // outside any group. From anyone else it says nothing.
        ClientEvent::Message(message) if matches!(message.content, Content::Sync(_)) => {
            let Content::Sync(actions) = message.content else { return };
            if !message.from_me || message.is_group {
                status.other += 1;
                return;
            }
            let sent_ms = message.timestamp.map_or(now_ms, |seconds| seconds.saturating_mul(1000));
            let sender = message.sender.user;
            out.deletions.extend(actions.into_iter().map(|action| Deletion { sender: sender.clone(), sent_ms, action }));
        }
        // Not a message: it only changes how ours reads. Our other devices' notices are about
        // other people's, and are not followed.
        ClientEvent::Message(message) if matches!(message.content, Content::ViewOncePlayed(_)) => {
            note_timer(&message, &Mapped::Other, now_ms, out);
            let Content::ViewOncePlayed(key) = message.content else { return };
            match (message.thread_key.filter(|key| usable_id(key)), key.id.filter(|id| usable_id(id))) {
                (Some(chat), Some(id)) if !message.from_me && usable_id(&message.sender.user) =>
                    out.played.push(Played { chat, viewer: message.sender.user, id }),
                _ => status.other += 1,
            }
        }
        // An event line and no message: never unread or notified.
        ClientEvent::Message(message) if matches!(message.content, Content::Screenshot { .. }) => {
            let Content::Screenshot { recording } = message.content else { return };
            note_timer(&message, &Mapped::Other, now_ms, out);
            let Some(thread) = message.thread_key.as_deref().filter(|key| usable_id(key)) else {
                status.unmapped += 1;
                return;
            };
            if !usable_id(&message.message_id) || !usable_id(&message.sender.user) {
                status.other += 1;
                return;
            }
            out.captures.push(Capture { thread: thread.to_owned(), id: message.message_id.clone(),
                sender: message.sender.user.clone(), recording,
                timestamp_ms: message.timestamp.map_or(now_ms, |seconds| seconds.saturating_mul(1000)) });
        }
        ClientEvent::Message(message) => {
            let mapped = map_message(&message, now_ms);
            note_timer(&message, &mapped, now_ms, out);
            let answered = match &message.content { Content::Bump(key) => &key.id, _ => &message.reply_to };
            if let Some(target) = answered.as_ref().filter(|s|usable_id(s)) {
                let row = match &mapped {
                    Mapped::Save(row) | Mapped::Change(InboxChange::Attachment {message:row,..}) => Some(row),
                    _ => None,
                };
                if let Some(row) = row {
                    out.replies.push(ReplyLink {thread_id:row.thread_id.clone(),message_id:row.id.clone(),target_id:target.clone()});
                }
            }
            if let Mapped::Save(row) | Mapped::Change(InboxChange::Attachment { message: row, .. }) = &mapped {
                if message.forwarded {
                    out.forwarded.push((row.thread_id.clone(), row.id.clone()));
                }
                if let Some(set) = &message.set {
                    out.sets.push(set_place(&row.thread_id, &row.id, set));
                }
                let spans = mentions_of(&message.content);
                if !spans.is_empty() {
                    out.mentions.push(MessageMentions { thread_id: row.thread_id.clone(), message_id: row.id.clone(), spans });
                }
            }
            if let Mapped::Save(row) = &mapped && let Some((card, _)) = web_connector::cards::sealed(&message.content) {
                out.cards.push(web_connector::cards::Received { thread: row.thread_id.clone(), id: row.id.clone(), card,
                    story: web_connector::cards::story(&message.content).map(|id| (id.to_owned(), row.sender_id.clone())) });
            }
            if let Mapped::Change(InboxChange::Attachment { message: row, .. }) = &mapped
                && let Some(content) = read_content(&message.content) {
                out.read.push(Read { thread: row.thread_id.clone(), id: row.id.clone(), sender: row.sender_id.clone(), content });
            }
            if matches!(mapped, Mapped::Change(InboxChange::Attachment { .. })) {
                out.polls.extend(e2ee_poll_votes::new_poll(&message));
            }
            out.votes.extend(e2ee_poll_votes::vote(&message));
            match mapped {
                Mapped::Save(saved) => out.messages.push(saved),
                Mapped::Change(change) => out.changes.push(change),
                Mapped::Unmapped => status.unmapped += 1,
                Mapped::Other => status.other += 1,
            }
        },
        ClientEvent::Group(notice) => out.groups.push(*notice),
        ClientEvent::DecryptFailed(DecryptFailed { kind, .. }) => {
            status.decrypt_failures += 1;
            status.note_detail(&format!("decrypt failed: kind {}", kind.code()));
        }
        ClientEvent::PrekeyUploadFailed { code } => status.note_detail(&format!("prekey upload failed: {code:?}")),
        ClientEvent::KeepAliveTimeout { error_count } => status.note_detail(&format!("keep-alive missed: {error_count}")),
        ClientEvent::StorageFailed => status.note_detail("device state could not be stored"),
        _ => {}
    }
}

/// What the sender's disappearing setting means for this message and its chat.
fn note_timer(message: &IncomingMessage, mapped: &Mapped, now_ms: u64, out: &mut Incoming) {
    let Some(stated) = &message.ephemeral else { return };
    let setting = Ephemeral { lifetime_secs: stated.expiration_secs, set_at: stated.setting_timestamp, kind: stated.kind };
    let row = match mapped {
        Mapped::Save(row) | Mapped::Change(InboxChange::Attachment { message: row, .. }) => Some(row),
        _ => None,
    };
    if let Some(timer) = row.and_then(|row| setting.message_timer(row, message.from_me, now_ms)) {
        out.timers.push(timer);
    }
    let Some(thread) = message.thread_key.as_deref().filter(|key| usable_id(key)) else { return };
    let sent_ms = message.timestamp.map_or(now_ms, |seconds| seconds.saturating_mul(1000));
    let chat = setting.chat_timer(sent_ms, now_ms);
    // A change arrives with no body, and may only say "off". A message that states nothing but
    // carries content says nothing about the chat.
    let body_less = matches!(message.content, Content::Unsupported(_) | Content::PollVote(_));
    if chat.lifetime_secs > 0 || stated.setting_timestamp.is_some() || body_less {
        out.chat_timers.push((thread.to_owned(), chat, setting));
    }
}

/// Adds what the inbox did with each change to the counters. A repeat or an older edit or reaction
/// changes nothing and is not counted: redelivery is normal.
pub(crate) fn tally(status: &mut E2eeStatus, changes: &[InboxChange], outcomes: &[ChangeOutcome]) {
    for (change, outcome) in changes.iter().zip(outcomes) {
        let counter = match (outcome, change) {
            (ChangeOutcome::Unchanged, _) => continue,
            (ChangeOutcome::MissingTarget, _) => &mut status.missing_target,
            (ChangeOutcome::Refused | ChangeOutcome::Dropped, _) => &mut status.other,
            (ChangeOutcome::Applied, InboxChange::Attachment { .. }) => &mut status.saved,
            (ChangeOutcome::Applied, InboxChange::Edit { .. }) => &mut status.edited,
            (ChangeOutcome::Applied, InboxChange::Unsend { .. }) => &mut status.unsent,
            (ChangeOutcome::Applied, InboxChange::Reaction { .. }) => &mut status.reacted,
        };
        *counter += 1;
    }
}

/// One message per id: a later copy replaces an earlier one, as in the web connector.
pub(crate) fn dedupe(messages: Vec<InboxMessage>) -> Vec<InboxMessage> {
    let mut seen = std::collections::HashSet::new();
    let mut latest: Vec<InboxMessage> = messages.into_iter().rev().filter(|m| seen.insert(m.id.clone())).collect();
    latest.reverse();
    latest
}

/// One attachment per id, as for text: a later copy replaces an earlier one. Other changes stay as
/// they are, in order.
pub(crate) fn dedupe_changes(changes: Vec<InboxChange>) -> Vec<InboxChange> {
    let mut seen = std::collections::HashSet::new();
    let mut latest: Vec<InboxChange> = changes.into_iter().rev().filter(|change| match change {
        InboxChange::Attachment { message, .. } => seen.insert(message.id.clone()),
        _ => true,
    }).collect();
    latest.reverse();
    latest
}

/// What the inbox holds for an id: the row, and whether an edit or unsend replaced its text.
pub(crate) type Stored = Option<(InboxMessage, bool)>;

/// Drops messages that adoption already moved: the same id is stored under another thread with
/// the same content. A redelivered copy would otherwise conflict with the moved row. The text of
/// a row that was edited or unsent no longer matches the original, so it is not compared.
pub(crate) fn without_moved(messages: Vec<InboxMessage>, stored: impl Fn(&str) -> Stored) -> Vec<InboxMessage> {
    messages.into_iter().filter(|message| !moved(message, &stored)).collect()
}

fn moved(message: &InboxMessage, stored: &impl Fn(&str) -> Stored) -> bool {
    stored(&message.id).is_some_and(|(old, replaced)| old.thread_id != message.thread_id
        && InboxMessage { thread_id: message.thread_id.clone(), body: if replaced { message.body.clone() } else { old.body.clone() }, ..old } == *message)
}

/// [`without_moved`] for the attachments among the changes.
pub(crate) fn changes_without_moved(changes: Vec<InboxChange>, stored: impl Fn(&str) -> Stored) -> Vec<InboxChange> {
    changes.into_iter().filter(|change| !matches!(change, InboxChange::Attachment { message, .. } if moved(message, &stored))).collect()
}

/// The stored row for an id and whether its text was replaced, for [`without_moved`].
fn stored_in(store: &InboxStore, id: &str) -> Stored {
    let message = store.message_even_if_due(id).ok().flatten()?;
    let replaced = store.message_detail(id).is_ok_and(|detail| detail.edited || detail.unsent);
    Some((message, replaced))
}

/// What saving one pump did: plain messages inserted, and the outcome of each change.
#[derive(Debug)]
pub(crate) struct Saved {
    pub(crate) inserted: usize,
    pub(crate) changes: Vec<InboxChange>,
    pub(crate) outcomes: Vec<ChangeOutcome>,
    /// A chat's disappearing setting changed.
    pub(crate) retimed: bool,
    /// A group's lines were added: an open chat reads its rows again.
    pub(crate) lined: bool,
    /// A group's lines could not be saved. Nothing else is held back by that.
    pub(crate) unlined: bool,
    /// Messages whose card preview descriptor is to be kept.
    pub(crate) pictured: Vec<String>,
    /// Polls whose keys are to be kept, and votes to count after them.
    polls: Vec<e2ee_poll_votes::NewPoll>,
    votes: Vec<HeldVote>,
    /// What deletions from our other devices took.
    pub(crate) deleted: Vec<web_connector::removals::Deleted>,
    /// One of them could not be applied.
    pub(crate) undeleted: bool,
}

/// Writes one pump's messages, then its changes in arrival order, so an edit or reaction that
/// arrived with its message finds it. Each part takes the write lock itself.
fn set_place(thread: &str, message: &str, set: &messenger_protocol::e2ee_message::PhotoSet)
    -> messenger_core::sqlite::inbox::SetPlace {
    messenger_core::sqlite::inbox::SetPlace {
        thread_id: thread.to_owned(), message_id: message.to_owned(), set_id: set.id.clone(), index: set.index,
    }
}

pub(crate) fn save_incoming(store: &mut InboxStore, account: &str, sequence: &mut u64, incoming: Incoming)
    -> Result<Saved, (&'static str, &'static str)> {
    let fresh = without_moved(dedupe(incoming.messages), |id| stored_in(store, id));
    let changes = changes_without_moved(dedupe_changes(incoming.changes), |id| stored_in(store, id));
    let expiry = (incoming.timers.as_slice(), now_ms());
    let inserted = web_connector::persist_expiring(store, account, &[], &fresh, expiry, sequence, "e2ee")?;
    // Before the changes, so an edit or unsend in the same batch also applies to the card.
    let pictured = web_connector::cards::save(store, account, &incoming.cards);
    let outcomes = persist_changes_expiring(store, account, &changes, expiry)?;
    save_read(store, account, &incoming.read);
    web_connector::save_links(store,account,&incoming.replies)?;
    // A mention only decorates a saved message, so a failure never ends the connection.
    let _ = web_connector::save_mentions(store, account, &incoming.mentions);
    if !incoming.forwarded.is_empty() {
        let _writer = web_connector::inbox_write_lock();
        for chunk in incoming.forwarded.chunks(messenger_core::sqlite::inbox::MAX_EXTRAS) {
            let _ = store.mark_forwarded(account, chunk);
        }
    }
    if !incoming.sets.is_empty() {
        let _writer = web_connector::inbox_write_lock();
        for chunk in incoming.sets.chunks(messenger_core::sqlite::inbox::MAX_EXTRAS) {
            let _ = store.mark_sets(account, chunk);
        }
    }
    // A group's lines are not messages. A failure to save them never ends the connection.
    let (mut lined, mut unlined) = (false, false);
    if !incoming.groups.is_empty() {
        let _writer = web_connector::inbox_write_lock();
        match crate::e2ee_group_lines::save(store, account, &incoming.groups) {
            Ok(changed) => lined = changed > 0,
            Err(_) => unlined = true,
        }
    }
    if !incoming.captures.is_empty() {
        let _writer = web_connector::inbox_write_lock();
        match crate::e2ee_group_lines::save_captures(store, account, &incoming.captures) {
            Ok(changed) => lined |= changed > 0,
            Err(_) => unlined = true,
        }
    }
    if !incoming.calls.is_empty() {
        let _writer = web_connector::inbox_write_lock();
        match crate::e2ee_call_lines::save(store, account, &incoming.calls) {
            Ok(changed) => lined |= changed > 0,
            Err(_) => unlined = true,
        }
    }
    // After the changes, so a notice that came with its message finds it.
    for played in &incoming.played {
        let _writer = web_connector::inbox_write_lock();
        match store.view_once_played(account, &played.chat, &played.viewer, &played.id) {
            Ok(changed) => lined |= changed,
            Err(_) => unlined = true,
        }
    }
    let mut retimed = false;
    if !incoming.chat_timers.is_empty() {
        let _writer = web_connector::inbox_write_lock();
        for (thread, timer, stated) in &incoming.chat_timers {
            retimed |= store.set_chat_timer(account, thread, *timer, Some(stated)).map_err(|e| ("timer", e.code()))?;
        }
    }
    // Last, so that what came in this same batch from before a deletion goes with it.
    let (mut deleted, mut undeleted) = (Vec::new(), false);
    for deletion in &incoming.deletions {
        // Asked again where the account is known.
        if deletion.sender != account { continue; }
        let _writer = web_connector::inbox_write_lock();
        match web_connector::removals::apply_synced(store, account, deletion.sent_ms, &deletion.action) {
            Ok(Some(taken)) => deleted.push(taken),
            Ok(None) => {}
            Err(_) => undeleted = true,
        }
    }
    let (polls, votes) = (incoming.polls, incoming.votes);
    Ok(Saved { inserted, changes, outcomes, retimed, pictured, lined, unlined, deleted, undeleted, polls, votes })
}

/// Applies changes under the write lock, in arrival order, and reports each outcome. A step and a
/// code on failure, as for messages.
pub(crate) fn persist_changes(store: &mut InboxStore, account: &str, changes: &[InboxChange])
    -> Result<Vec<ChangeOutcome>, (&'static str, &'static str)> {
    persist_changes_expiring(store, account, changes, (&[], 0))
}

/// [`persist_changes`], saving each new attachment's deadline with it.
fn persist_changes_expiring(store: &mut InboxStore, account: &str, changes: &[InboxChange], expiry: (&[MessageTimer], u64))
    -> Result<Vec<ChangeOutcome>, (&'static str, &'static str)> {
    let _writer = web_connector::inbox_write_lock();
    let mut outcomes = Vec::with_capacity(changes.len());
    for chunk in changes.chunks(MAX_CHANGES) {
        match store.apply_changes_expiring(account, chunk, expiry.0, expiry.1) {
            Ok(applied) => outcomes.extend(applied),
            // One that cannot be saved does not hold back the others.
            Err(error) if web_connector::unsavable(error.code()) => for change in chunk {
                match store.apply_changes_expiring(account, std::slice::from_ref(change), expiry.0, expiry.1) {
                    Ok(applied) => outcomes.extend(applied),
                    Err(error) if web_connector::unsavable(error.code()) => outcomes.push(ChangeOutcome::Dropped),
                    Err(error) => return Err(("changes", error.code())),
                }
            },
            Err(error) => return Err(("changes", error.code())),
        }
    }
    Ok(outcomes)
}

/// Moves messages filed under a peer's account ID into their encrypted one-to-one thread. The
/// caller notes a failure and carries on: the messages stay stored and the next call retries.
fn adopt(store: &mut InboxStore, account: &str) -> Result<usize, &'static str> {
    let _writer = web_connector::inbox_write_lock();
    store.adopt_orphan_messages(account).map_err(|e| e.code())
}

/// Opens the inbox once for this connection and adopts what an earlier connection left behind.
fn open_inbox(shared: &Shared, inbox: &std::path::Path, account: &str) -> Option<InboxStore> {
    let opened = { let _writer = web_connector::inbox_write_lock(); InboxStore::open(inbox, account).ok() };
    let mut store = opened?;
    if let Err(code) = adopt(&mut store, account) { lock(&shared.status).e2ee.note_detail(&format!("storage: adopt {code}")); }
    Some(store)
}

/// Up to version 0.2.2 a picture that came as a GIF was saved as one. Looks through the saved ones, once.
fn find_photos(shared: &Shared, store: &mut InboxStore, account: &str) {
    let Ok(films) = store.sealed_films(account) else { return };
    let photos: Vec<String> = films.into_iter().filter(|id| shared.descriptor(id).and_then(|file| file.read().ok().flatten())
        .is_some_and(|payload| media::gif_playback(&payload) && media::states_picture(&payload))).collect();
    let changed = {
        let _writer = web_connector::inbox_write_lock();
        store.films_are_photos(account, &photos).and_then(|changed| store.films_seen_through().map(|()| changed))
    };
    if changed.is_ok_and(|changed| changed > 0) { lock(&shared.status).redraw(); }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn run(start: E2eeStart, shared: &Shared) {
    let E2eeStart { account, cookies, page, key, directory, inbox } = start;
    let Ok(account_id) = account.parse::<u64>() else { return fail(shared, "state_bad_input") };
    if key.len() != KEY_BYTES { return fail(shared, "state_bad_input"); }
    let store = match EncryptedFileStore::new(&directory, &account, &key) {
        Ok(store) => store,
        Err(failure) => return fail(shared, failure.code()),
    };
    drop(key);
    *lock(&shared.e2ee.store) = Some(store.clone());
    shared.load_restore();
    // A wrong key or a damaged file stops here. Nothing is regenerated and nothing is saved.
    let mut state = match load_state(&store, account_id) {
        Ok(Some(state)) => state,
        Ok(None) => DeviceState::generate(account_id, &mut OsRng),
        Err(code) => return fail(shared, code),
    };
    let mut web = WebSession::new(WebHost::Facebook, cookies, page);
    let Ok(http) = ReqwestPost::new() else { return fail(shared, "http") };
    match classify(state.status()) {
        Initial::Attempted => {
            let mut status = lock(&shared.status);
            status.e2ee.note_detail("an earlier registration attempt has no recorded result");
            return status.e2ee.fail("previous_attempt_incomplete");
        }
        Initial::Registered => lock(&shared.status).e2ee.registered = true,
        Initial::NotRegistered => {
            // Each attempt needs its own tap; a refusal that created nothing goes back to waiting.
            loop {
                lock(&shared.status).e2ee.phase = E2eePhase::NotRegistered;
                if !wait_for_tap(shared) { return; }
                let mut writer = store.clone();
                let Err(error) = register(&mut state, &mut writer, &http, &mut web, &RegistrationOptions::default(),
                    unix_now(), &mut OsRng) else { break };
                // The status lock is never held past this line: the screen reads it every second.
                lock(&shared.status).e2ee.note_detail(&format!("registration: {error}"));
                match classify_registration(&error) {
                    RegistrationOutcome::Registered => break,
                    RegistrationOutcome::Unresolved(code) => return fail(shared, code),
                    RegistrationOutcome::NothingCreated(code) => lock(&shared.status).e2ee.error = Some(code),
                    RegistrationOutcome::NotStored => {
                        // The device exists. Storing the same state again is not a second
                        // registration; anything else could orphan it.
                        if messenger_e2ee::device::persist(&state, &mut writer).is_err() {
                            return fail(shared, "registration_not_persisted");
                        }
                        break;
                    }
                }
            }
            lock(&shared.status).e2ee.registered = true;
        }
    }
    connect_and_run(shared, state, store, &mut web, &http, &account, &inbox);
}

/// Waits for the "Enable encrypted chats" tap. Returns `false` when the session stops first.
fn wait_for_tap(shared: &Shared) -> bool {
    loop {
        if stopping(shared) { lock(&shared.status).e2ee.phase = E2eePhase::Off; return false; }
        // Release the queue lock before sleeping or touching status.
        let command = lock(&shared.e2ee.commands).pop_front();
        match command {
            Some(Command::Register) => return true,
            Some(Command::SignOut { reply, .. }) => { let _ = reply.send(SignOutOutcome::NotApplicable); }
            Some(Command::SendText(job)) => shared.refuse_send(job.request, NOT_CONNECTED),
            Some(Command::Download { .. } | Command::MediaConnection { .. } | Command::Activity(_)) => {}
            None => std::thread::sleep(IDLE),
        }
    }
}

/// What to do once a connection has closed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Next {
    /// Wait out the backoff, then connect again with the same token.
    Reconnect,
    /// Wait out the backoff, force a token refresh, then connect again.
    RefreshThenReconnect,
    /// Give up with this code. A removed device is registered again on its own only for a newer login.
    Stop(&'static str),
}

pub(crate) fn next_step(action: &Action) -> Next {
    match action {
        Action::Reconnect => Next::Reconnect,
        Action::RefreshCatThenReconnect => Next::RefreshThenReconnect,
        Action::RegisterNewDevice | Action::StopLoggedOut | Action::Stop => Next::Stop(close_code(action)),
    }
}

/// Only a network or handshake failure is worth another try; the rest will not change by waiting.
pub(crate) fn retry_connect(error: &ClientError) -> bool { matches!(error, ClientError::Transport(_)) }

/// How long a device that is to be renewed waits to hear that nothing is left for it.
const CATCH_UP: Duration = Duration::from_secs(60);

/// A connection that stayed up this long counts as healthy: the next failure starts the backoff over.
const HEALTHY: Duration = Duration::from_secs(60);

/// The consecutive-failure count after a connection or connect attempt ended.
pub(crate) fn failures_after(previous: u32, stayed_up: Duration) -> u32 {
    if stayed_up >= HEALTHY { 1 } else { previous.saturating_add(1) }
}

/// How long to wait before the next attempt, given the consecutive failures so far (at least one).
pub(crate) fn backoff(failures: u32) -> Duration {
    Duration::from_secs(match failures {
        0 | 1 => 1,
        2 => 2,
        3 => 5,
        4 => 15,
        5 => 30,
        _ => 60,
    })
}

/// A current token. `force` refreshes even a valid one. `None` when there is no usable token: a refresh
/// that fails matters only if the token it would replace is gone.
fn fresh_cat(http: &ReqwestPost, web: &mut WebSession, force: bool) -> Option<Zeroizing<String>> {
    let now = unix_now();
    let expired = force || web.cat().is_none_or(|cat| cat.is_expired(now));
    match refresh_cat(http, web, now, expired) {
        Ok(CatRefresh::Refreshed) | Ok(CatRefresh::NotNeeded) => {}
        Err(_) if !expired => {}
        Err(_) => return None,
    }
    web.cat().map(|cat| Zeroizing::new(cat.as_str().to_owned()))
}

/// Waits `total` in short slices. Returns `false` when the session is stopping. A sign-out asked
/// for meanwhile is answered as "not connected", as when the phase is not online.
fn wait_to_reconnect(shared: &Shared, total: Duration) -> bool {
    shared.retire_encrypted_commands();
    let deadline = std::time::Instant::now() + total;
    loop {
        if stopping(shared) { lock(&shared.status).e2ee.phase = E2eePhase::Off; return false; }
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        if left.is_zero() { return true; }
        std::thread::sleep(left.min(IDLE));
    }
}

/// Where the messages go. Kept across reconnects.
struct Sink {
    store: Option<InboxStore>,
    sequence: u64,
}

/// How one connection ended.
enum Ended {
    /// The status already says why, or the session is stopping.
    Finished,
    Closed { action: Action, detail: String, online_for: Duration },
    /// Everything that waited for the device is here, and a newer login asks for a new one.
    Outlived,
}

/// Connects, and connects again after any close the server's own advice allows, until the session
/// stops, the device is signed out or removed, or something that waiting will not fix happens.
/// A device from before the current login is renewed once it has caught up: it still gets messages,
/// but others refuse its calls. Whatever comes of that, texting goes on.
/// Device state is reloaded from the store for each attempt: the client consumes the state it is
/// given and saves it as it goes, so the stored copy is the current one.
fn connect_and_run(shared: &Shared, state: DeviceState, store: EncryptedFileStore, web: &mut WebSession,
    http: &ReqwestPost, account: &str, inbox: &std::path::Path) {
    let account_id = state.account_id();
    let mut state = Some(state);
    let mut sink = Sink { store: open_inbox(shared, inbox, account), sequence: 0 };
    if let Some(store) = sink.store.as_mut() { find_photos(shared, store, account); }
    let (mut failures, mut force_refresh, mut first) = (0u32, false, true);
    let login = web.cookies.logged_in_at();
    let mut may_renew = true;
    loop {
        lock(&shared.status).e2ee.phase = E2eePhase::Connecting;
        if !first { lock(&shared.status).e2ee.reconnects += 1; }
        first = false;
        let Some(cat) = fresh_cat(http, web, force_refresh) else {
            // The network, or Messenger for now. A login that ended ends the whole session elsewhere.
            lock(&shared.status).e2ee.note_detail("connect: no token");
            failures = failures_after(failures, Duration::ZERO);
            if !wait_to_reconnect(shared, backoff(failures)) { return; }
            continue;
        };
        force_refresh = false;
        let mut device = match state.take() {
            Some(device) => device,
            None => match load_state(&store, account_id) {
                Ok(Some(device)) => device,
                Ok(None) => return fail(shared, "device_removed"),
                Err("state_io") => {
                    lock(&shared.status).e2ee.note_detail("storage: state could not be read");
                    failures = failures_after(failures, Duration::ZERO);
                    if !wait_to_reconnect(shared, backoff(failures)) { return; }
                    continue;
                }
                Err(code) => return fail(shared, code),
            },
        };
        // Sent messages that disappeared meanwhile are dropped even if this attempt fails. A
        // store that cannot be written is left to the client, which never seals an expired one.
        if device.forget_expired_sent(now_ms()) {
            let _ = messenger_e2ee::device::persist(&device, &mut store.clone());
        }
        // Active, as the official clients are while open: the server pushes new messages only to an
        // active device and holds them for a passive one until its next connect (seen live).
        let outlived = may_renew && login.is_some_and(|login| device.outlived_by(login));
        let config = ClientConfig { poll_interval: POLL, activity: Activity::Active, waker: shared.e2ee.waker.clone(), ..ClientConfig::default() };
        let attempt = std::time::Instant::now();
        match Client::connect_websocket(device, Box::new(store.clone()), &cat, config) {
            Err(error) => {
                drop(cat);
                let detail = match &error {
                    ClientError::Transport(_) => "connect: network or handshake error",
                    ClientError::Storage(_) => "connect: state could not be stored",
                    ClientError::NotRegistered => "connect: device not registered",
                    _ => "connect: refused",
                };
                let mut status = lock(&shared.status);
                status.e2ee.note_detail(detail);
                if !retry_connect(&error) && !matches!(error, ClientError::Storage(_)) { return status.e2ee.fail("connect_failed"); }
            }
            Ok(mut client) => {
                drop(cat);
                match session(shared, &mut client, &mut sink, inbox, account, outlived) {
                    Ended::Finished => return,
                    Ended::Outlived => {
                        // Not again on this run, unless the server turns the old device away.
                        may_renew = false;
                        state = renew_device(shared, &store, account_id, web, http).ok();
                        continue;
                    }
                    Ended::Closed { action, detail, online_for } => {
                        let lasted = attempt.elapsed();
                        // The new login may already have cost the account its old devices.
                        if matches!(action, Action::RegisterNewDevice | Action::StopLoggedOut)
                            && let Ok(renewed) = renew_device(shared, &store, account_id, web, http) {
                            state = Some(renewed);
                            continue;
                        }
                        let mut status = lock(&shared.status);
                        status.e2ee.note_detail(&format!("closed after {} s: {detail}", lasted.as_secs()));
                        match next_step(&action) {
                            Next::Stop(code) => return status.e2ee.fail(code),
                            Next::Reconnect => {}
                            Next::RefreshThenReconnect => force_refresh = true,
                        }
                        // Offline from here on, whatever the last phase was.
                        status.e2ee.phase = E2eePhase::Connecting;
                        drop(status);
                        failures = failures_after(failures, online_for);
                        if !wait_to_reconnect(shared, backoff(failures)) { return; }
                        continue;
                    }
                }
            }
        }
        failures = failures_after(failures, Duration::ZERO);
        if !wait_to_reconnect(shared, backoff(failures)) { return; }
    }
}

/// Registers the stored device again for the login of `web`, if it is older than that.
fn renew_device(shared: &Shared, store: &EncryptedFileStore, account: u64, web: &mut WebSession, http: &ReqwestPost)
    -> Result<DeviceState, ()> {
    let Ok(Some(mut device)) = load_state(store, account) else { return Err(()) };
    lock(&shared.status).e2ee.phase = E2eePhase::Connecting;
    let result = renew(&mut device, &mut store.clone(), http, web, &RegistrationOptions::default(), unix_now(), &mut OsRng);
    let detail = match &result {
        Ok(_) => "registration: renewed for the new login".to_owned(),
        Err(RegistrationError::AlreadyRegistered) => return Err(()),
        Err(error) => format!("renewal: {error}"),
    };
    lock(&shared.status).e2ee.note_detail(&detail);
    match result {
        // The client stores the device again as it goes.
        Ok(_) | Err(RegistrationError::ResultNotPersisted { .. }) => Ok(device),
        Err(_) => Err(()),
    }
}

/// What the diagnostics say of a file that came and could not be used.
fn unopened(status: u16, trouble: Option<(&'static str, u64)>) -> String {
    match trouble {
        Some((check, came)) => format!("file: not opened, answered {status}, {check} ({} kB)", came.div_ceil(1000)),
        None => format!("file: not opened, answered {status}"),
    }
}

/// Whether a device that is to be renewed may be left now: nothing is still on its way to it, and
/// nobody is waiting for it.
fn may_leave(shared: &Shared, caught_up: bool, online_for: Duration) -> bool {
    (caught_up || online_for >= CATCH_UP) && lock(&shared.e2ee.commands).is_empty() && lock(&shared.uploads).is_empty()
        && lock(&shared.status).e2ee.call.is_none()
}

fn resolve_media(shared: &Shared, store: &InboxStore, thread: &str, id: &str) -> Option<(MediaKind, Zeroizing<Vec<u8>>)> {
    let message = store.message(id).ok()??;
    if message.thread_id != thread {return None;}
    let detail = store.message_detail(id).ok()?;
    if detail.unsent {return None;}
    let kind = match detail.kind {
        MessageKind::Image => MediaKind::Image, MessageKind::Video | MessageKind::Gif => MediaKind::Video,
        MessageKind::Voice | MessageKind::Audio => MediaKind::Audio,
        MessageKind::Document => MediaKind::Document, MessageKind::Sticker => MediaKind::Sticker,
        // A card's preview picture.
        MessageKind::Text if detail.card.is_some_and(|card| card.sealed) => MediaKind::Image,
        _ => return None,
    };
    Some((kind, shared.descriptor(id)?.read().ok()??))
}

/// The descriptor of a view-once picture or video behind the mark that only opening takes off.
fn resolve_once(shared: &Shared, store: &InboxStore, account: &str, thread: &str, id: &str)
    -> Option<(MediaKind, Zeroizing<Vec<u8>>)> {
    let kind = match store.view_once(account, thread, id).ok()?? {
        MessageKind::OncePhoto | MessageKind::ReplayPhoto => MediaKind::Image,
        _ => MediaKind::Video,
    };
    let sealed = shared.descriptor(id)?.read().ok()??;
    Some((kind, Zeroizing::new(sealed.strip_prefix(ONCE_MARK)?.to_vec())))
}

/// The descriptor to keep for a received attachment. A view-once one is marked, with a byte no
/// descriptor can begin with, so that nothing else that reads descriptors can use it: no
/// thumbnail, size or download. Our own view-once messages keep none.
fn descriptor_of(message: &IncomingMessage) -> Option<Zeroizing<Vec<u8>>> {
    let (media, mark): (_, &[u8]) = match &message.content {
        Content::Media(media) => (media, &[]),
        Content::ViewOnce { media, .. } if !message.from_me => (media, ONCE_MARK),
        _ => return None,
    };
    let payload = &media.transport_payload;
    (usable_id(&message.message_id) && !payload.is_empty() && payload.len() <= media::MAX_DESCRIPTOR)
        .then(|| Zeroizing::new([mark, payload].concat()))
}

/// What is kept beside a message's row to fetch its file or its card's picture.
pub(crate) fn files_of(message: &IncomingMessage) -> Option<(String, Zeroizing<Vec<u8>>)> {
    let file = descriptor_of(message).or_else(|| match web_connector::cards::sealed(&message.content) {
        Some((_, Some(preview))) if usable_id(&message.message_id) => Some(Zeroizing::new(preview.into_owned())),
        _ => None,
    })?;
    Some((message.message_id.clone(), file))
}

/// Saves messages from the account's secure storage and returns how many are new. An old
/// message says nothing about what the chat's disappearing setting is now.
pub(crate) fn persist_restored(shared: &Shared, store: &mut InboxStore, account: &str, mut incoming: Incoming,
    files: &std::collections::HashMap<String, Zeroizing<Vec<u8>>>) -> Result<usize, (&'static str, &'static str)> {
    incoming.chat_timers.clear();
    if incoming.is_empty() { return Ok(0); }
    // The files first: a screen that draws a new row at once finds its file.
    let mut unkept = false;
    for (id, file) in files {
        unkept |= shared.descriptor(id).is_some_and(|kept| kept.write(file).is_err());
    }
    if unkept { lock(&shared.status).e2ee.note_detail("storage: attachment unavailable"); }
    let saved = save_incoming(store, account, &mut 0, incoming);
    for id in files.keys() {
        let keep = store.message(id).ok().flatten().is_some() && !store.message_detail(id).is_ok_and(|d| d.unsent);
        if !keep && let Some(file) = shared.descriptor(id) { let _ = file.erase(); }
    }
    let saved = saved?;
    e2ee_poll_votes::count(shared, store, account, &saved.polls, &saved.votes, &saved.changes, &saved.outcomes);
    lock(&shared.status).redraw();
    let attached = saved.changes.iter().zip(&saved.outcomes)
        .filter(|(change, outcome)| **outcome == ChangeOutcome::Applied && matches!(change, InboxChange::Attachment { .. })).count();
    Ok(saved.inserted + attached + usize::from(saved.lined))
}

/// Pumps one connection until it closes, saving what arrives. A device that is `outlived` is left
/// as soon as it has caught up.
fn session(shared: &Shared, client: &mut Client<messenger_e2ee::websocket::E2eeWebSocket>, sink: &mut Sink,
    inbox: &std::path::Path, account: &str, outlived: bool) -> Ended {
    let mut online_since: Option<std::time::Instant> = None;
    let mut caught_up = false;
    let mut hosts = media::DownloadHosts::default();
    let mut devices_asked: Option<std::time::Instant> = None;
    // The chat already looked up for on this connection.
    let mut faced: Option<String> = None;
    loop {
        if stopping(shared) { let _ = client.close(); lock(&shared.status).e2ee.phase = E2eePhase::Off; return Ended::Finished; }
        // Before anything queued is sealed, so it uses a list and key that fit.
        for (thread, removed) in shared.take_group_notes() {
            let group = messenger_e2ee::group::address(&thread);
            if removed { client.group_changed(&group); } else { client.forget_group(&group); }
        }
        if shared.group_change_waiting() {
            if sink.store.is_none() { sink.store = open_inbox(shared, inbox, account); }
            match sink.store.as_ref() {
                Some(store) => shared.drain_group_change(store, account,
                    |group, change| client.change_group(group, change, SEND_TIMEOUT)),
                None => shared.retire_group_change(),
            }
        }
        // A removal's question says whether another device is there to be told. A read, asked
        // only while sending is on, and not again for a while.
        if online_since.is_some() && shared.sending_allowed() && client.other_devices().is_none()
            && devices_asked.is_none_or(|at| at.elapsed() >= DEVICES_AGAIN) {
            devices_asked = Some(std::time::Instant::now());
            client.look_up_other_devices(DEVICES_WAIT);
        }
        // A send that is waiting asks by itself, and first.
        if online_since.is_some() && shared.sending_allowed() && lock(&shared.e2ee.commands).is_empty() {
            let facing = lock(&shared.e2ee.facing).clone();
            if facing != faced && let Some(thread) = facing.as_deref() {
                if sink.store.is_none() { sink.store = open_inbox(shared, inbox, account); }
                if let Some(chat) = sink.store.as_ref().and_then(|store| ready_chat(store, account, thread)) {
                    client.look_up_recipients(chat.address(), DEVICES_WAIT);
                }
                faced = facing;
            }
        }
        // Written only when it changed: a write wakes the app.
        let others = client.other_devices();
        if lock(&shared.status).e2ee.other_devices != others { lock(&shared.status).e2ee.other_devices = others; }
        let command = lock(&shared.e2ee.commands).pop_front();
        let (command, command_send) = match command {
            Some(Command::Download { thread, id, once, reply, expires }) => {
                if std::time::Instant::now() < expires
                    && let Some((kind, payload)) = sink.store.as_ref().and_then(|s| if once {
                        resolve_once(shared,s,account,&thread,&id)
                    } else { resolve_media(shared,s,&thread,&id) })
                    && let Some(left) = expires.checked_duration_since(std::time::Instant::now())
                    && !left.is_zero()
                    && let Some(conn) = hosts.get(std::time::Instant::now(), || client.media_connection(left.min(Duration::from_secs(8)))) {
                    let _ = reply.send((conn,kind,payload));
                }
                (None,None)
            }
            Some(Command::Activity(job)) => {
                if shared.activity_allowed() && let Some(store)=sink.store.as_ref()
                    && let Some(action)=job.resolve(shared,store,account) && shared.activity_allowed() {
                    client.send_chat_activity(&action,now_ms()/1000);
                }
                (None,None)
            }
            Some(Command::SendText(job)) => (None, Some(job)),
            Some(Command::MediaConnection { reply, expires }) => {
                if expires > std::time::Instant::now() && shared.sending_allowed() {
                    let _ = reply.send(client.media_connection(SEND_TIMEOUT));
                }
                (None,None)
            }
            other => (other, None),
        };
        if let Some(Command::SignOut { timeout, reply }) = command {
            // Sends the removal request and waits for the answer. On success the client erases its
            // store and queues a `SignedOut` close, which the next pump returns.
            let outcome = sign_out_outcome(client.sign_out(timeout));
            let _ = reply.send(outcome);
        }
        if let Some(job) = command_send {
            if sink.store.is_none() { sink.store = open_inbox(shared, inbox, account); }
            match sink.store.as_mut() {
                Some(store) => { execute_send(client, store, shared, account, &mut sink.sequence, &job); }
                None => shared.refuse_send(job.request, INBOX_UNAVAILABLE),
            }
        }
        let mut incoming = Incoming::default();
        let mut descriptors = std::collections::HashMap::new();
        let mut activities = Vec::new();
        let mut closed = None;
        {
            // A device that could not read a message gets it again only while sending is on.
            client.set_resending(shared.sending_allowed());
            // More to do already: only look at what has arrived.
            let more = !lock(&shared.e2ee.commands).is_empty();
            let mut events = client.pump(if more { Duration::ZERO } else { POLL });
            // Asked before the status is locked: it may open the inbox.
            if events.iter().any(|event| matches!(event, ClientEvent::Call { offer: true, .. } | ClientEvent::CallNotice(_))) {
                if sink.store.is_none() { sink.store = open_inbox(shared, inbox, account); }
                if let Some(store) = sink.store.as_ref() { quiet_restricted_calls(store, account, &mut events); }
            }
            let mut status = lock(&shared.status);
            for event in events {
                match event {
                    ClientEvent::Ready => {
                        status.e2ee.phase = E2eePhase::Online;
                        online_since.get_or_insert_with(std::time::Instant::now);
                    }
                    ClientEvent::Closed { reason, action, code } => closed = Some((reason, action, code)),
                    ClientEvent::ChatActivity(activity) => activities.push(activity),
                    ClientEvent::Offline(OfflineStage::Complete { .. }) => caught_up = true,
                    other => {
                        if let ClientEvent::Message(msg) = &other {
                            if !msg.from_me && matches!(msg.content, Content::Text(_) | Content::ExtendedText(_) | Content::Media(_) | Content::Share(_) | Content::Unshown(_) | Content::Place(_) | Content::Poll(_) | Content::Contact(_) | Content::Bump(_) | Content::ViewOnce { .. }) {
                                activities.push(ChatActivity::Typing {
                                    chat: if msg.is_group { msg.chat.to_string() } else { msg.sender.user.clone() },
                                    member: msg.is_group.then(|| msg.sender.user.clone()), active:false});
                            }
                            if let Some(descriptor) = descriptor_of(msg) {
                                descriptors.insert(msg.message_id.clone(), descriptor);
                            }
                            if usable_id(&msg.message_id) && let Some((_, Some(preview))) = web_connector::cards::sealed(&msg.content) {
                                descriptors.insert(msg.message_id.clone(), Zeroizing::new(preview.into_owned()));
                            }
                        }
                        absorb(&mut status.e2ee, other, now_ms(), &mut incoming);
                    }
                }
            }
            if status.e2ee.call.is_some() {
                status.e2ee.expire_call(now_ms());
                if let Some(store) = sink.store.as_ref() { status.e2ee.resolve_call_thread(store, account); }
            }
        }
        // Save before looking at a close: messages that arrived with it are already acknowledged.
        if !incoming.is_empty() {
            if sink.store.is_none() { sink.store = open_inbox(shared, inbox, account); }
            let result = match sink.store.as_mut() {
                Some(store) => save_incoming(store, account, &mut sink.sequence, incoming),
                None => Err(("open", "unavailable")),
            };
            // Until then the client keeps them, and tells them again after a restart.
            if result.is_ok() { client.saved(); }
            if let Ok(saved) = &result {
                if let Some(store) = sink.store.as_ref() {
                    for id in &saved.pictured {
                        // An edit or unsend that followed in this batch has already taken the card.
                        if let Some(data) = descriptors.get(id) && store.message_detail(id).is_ok_and(|d| d.card.is_some())
                            && shared.save_descriptor(store,id,data).is_err() {
                            lock(&shared.status).e2ee.note_detail("storage: attachment unavailable");
                        }
                    }
                }
                for (change,outcome) in saved.changes.iter().zip(&saved.outcomes) {
                    if *outcome != ChangeOutcome::Applied { continue; }
                    match change {
                        InboxChange::Attachment {message,..} => {
                            if let (Some(data),Some(store)) = (descriptors.get(&message.id),sink.store.as_ref()) {
                                if shared.save_descriptor(store,&message.id,data).is_err() {
                                    lock(&shared.status).e2ee.note_detail("storage: attachment unavailable");
                                }
                            }
                        }
                        InboxChange::Unsend { message_id,.. } => {
                            if let Some(file) = shared.descriptor(message_id) {let _ = file.erase();}
                        }
                        _ => {}
                    }
                }
                if let Some(store) = sink.store.as_mut() && e2ee_poll_votes::count(shared, store, account, &saved.polls,
                        &saved.votes, &saved.changes, &saved.outcomes) {
                    lock(&shared.status).redraw();
                }
                // After the descriptors above, so that none outlives its message.
                web_connector::removals::erase_after(Some(shared), inbox, account, &saved.deleted);
            }
            let adopted = match (&result, sink.store.as_mut()) {
                (Ok(_), Some(store)) => adopt(store, account).err(),
                _ => None,
            };
            let mut status = lock(&shared.status);
            if let Some(code) = adopted { status.e2ee.note_detail(&format!("storage: adopt {code}")); }
            match result {
                Ok(saved) => {
                    status.e2ee.saved += saved.inserted as u64;
                    if saved.retimed || saved.lined || !saved.deleted.is_empty() { status.redraw(); }
                    if saved.undeleted { status.e2ee.note_detail("storage: deletion unavailable"); }
                    if saved.unlined { status.e2ee.note_detail("storage: group line unavailable"); }
                    tally(&mut status.e2ee, &saved.changes, &saved.outcomes);
                }
                Err((step, code)) => {
                    let detail = format!("storage: {step} {code}");
                    // Waiting does not change what cannot be saved at all. It is let go, not met again for ever.
                    if web_connector::unsavable(code) {
                        status.e2ee.note_detail(&detail);
                        drop(status);
                        client.saved();
                    } else {
                        drop(status);
                        sink.store = None;
                        let _ = client.close();
                        return Ended::Closed { action: Action::Reconnect, detail, online_for: Duration::ZERO };
                    }
                }
            }
        }
        else { client.saved(); }
        if let Some(store) = sink.store.as_mut() {
            for activity in activities { shared.sealed_activity(store,account,activity); }
        }
        if let Some((reason, action, code)) = closed {
            shared.clear_encrypted_activity();
            let mut status = lock(&shared.status);
            match reason {
                ClientClose::SignedOut => { status.e2ee.registered = false; status.e2ee.phase = E2eePhase::Off; return Ended::Finished; }
                // A full disk may have room again. Nothing unanswered is lost: the server sends it again.
                ClientClose::Storage => return Ended::Closed { action: Action::Reconnect,
                    detail: "storage: state could not be written".to_owned(), online_for: Duration::ZERO },
                _ => {}
            }
            // The reason names the server's stream-error code and conflict type, which the bare
            // error kind does not; both are protocol tokens, never message content.
            let detail = match &reason {
                ClientClose::Connection(why) => format!("{action:?}, {why}"),
                other => format!("{action:?}, {other:?} {:?} {:?}", code.kind, code.detail),
            };
            return Ended::Closed { action, detail, online_for: online_since.map_or(Duration::ZERO, |at| at.elapsed()) };
        }
        if client.diagnostics().phase() == ClientPhase::Closed { return Ended::Finished; }
        if outlived && online_since.is_some_and(|at| may_leave(shared, caught_up, at.elapsed())) {
            let _ = client.close();
            return Ended::Outlived;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_connector::Status;
    use messenger_e2ee::{device::StoreError, registration::Uncertain};
    use messenger_protocol::connector::HttpError;

    const ACCOUNT: u64 = 100000000000001;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("messengpui-e2ee-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn member_rows_are_noted_for_the_client_and_a_removal_is_not_forgotten() {
        let shared = Shared::new(true);
        shared.note_membership(&[
            Record::ParticipantRemoved { thread_key: 42, contact_id: 8 },
            Record::ParticipantsCleared { thread_key: 43 },
        ]);
        shared.note_membership(&[Record::ParticipantsCleared { thread_key: 42 }]);
        assert_eq!(shared.take_group_notes(),
            BTreeMap::from([("42".to_owned(), true), ("43".to_owned(), false)]));
        assert!(shared.take_group_notes().is_empty());
    }

    #[test]
    fn a_missing_file_is_a_fresh_device_and_everything_else_is_a_typed_error() {
        let dir = scratch("load");
        let store = EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[1; KEY_BYTES]).unwrap();
        assert!(matches!(load_state(&store, ACCOUNT), Ok(None)));
        let fresh = DeviceState::generate(ACCOUNT, &mut OsRng);
        messenger_e2ee::device::persist(&fresh, &mut store.clone()).unwrap();
        let loaded = load_state(&store, ACCOUNT).unwrap().unwrap();
        assert_eq!(classify(loaded.status()), Initial::NotRegistered);
        // Another account's state, a different key and a damaged file are all refused.
        assert_eq!(load_state(&store, ACCOUNT + 1).err(), Some("state_wrong_account"));
        let wrong = EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[2; KEY_BYTES]).unwrap();
        assert_eq!(load_state(&wrong, ACCOUNT).err(), Some("state_wrong_key"));
        std::fs::write(store.path(), b"garbage that is long enough to look like a header").unwrap();
        assert_eq!(load_state(&store, ACCOUNT).err(), Some("state_corrupt"));
        // The refusals changed nothing on disk.
        assert_eq!(std::fs::read(store.path()).unwrap(), b"garbage that is long enough to look like a header");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_device_removal_erases_the_download_keys_and_the_message_stays_gone() {
        use crate::web_connector::removals::remove_from_device;
        let dir = scratch("removal");
        let owner = ACCOUNT.to_string();
        let path = dir.join("inbox.sqlite");
        let keys = EncryptedFileStore::new(&dir, &owner, &[7; 32]).unwrap();
        let shared = Shared::new(false);
        *lock(&shared.e2ee.store) = Some(keys.clone());
        shared.inbox.set((path.clone(), owner.clone())).unwrap();
        let mut store = InboxStore::open(&path, &owner).unwrap();
        let sealed = messenger_core::sqlite::inbox::ThreadMeta { thread_id: "12".into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(&owner, &[sealed]).unwrap();
        let message = InboxMessage { id: "m".into(), thread_id: "12".into(), sender_id: "2".into(), timestamp_ms: 1,
            body: String::new() };
        store.insert_attachment(&owner, &message, MessageKind::Image).unwrap();
        keys.media("m").write(b"synthetic descriptor").unwrap();
        assert!(remove_from_device(Some(&shared), &path, &owner, "12", "m"));
        assert!(matches!(keys.media("m").read(), Ok(None)));
        shared.save_descriptor(&store, "m", b"late upload completion").unwrap();
        assert!(matches!(keys.media("m").read(), Ok(None)));
        let offline = InboxMessage { id: "offline".into(), ..message.clone() };
        store.insert_attachment(&owner, &offline, MessageKind::Image).unwrap();
        keys.media("offline").write(b"offline descriptor").unwrap();
        assert!(remove_from_device(None, &path, &owner, "12", "offline"));
        assert!(matches!(keys.media("offline").read(), Ok(None)));
        // The chat delivers it again, as a redelivery or a history answer does.
        let again = Incoming { changes: vec![InboxChange::Attachment { message, kind: MessageKind::Image }],
            ..Incoming::default() };
        let saved = save_incoming(&mut store, &owner, &mut 0, again).unwrap();
        assert_eq!(saved.outcomes, [ChangeOutcome::Unchanged]);
        assert!(store.message("m").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A link preview with a picture, and a shared post with the text typed beside it.
    fn preview(text: &str) -> Content {
        Content::ExtendedText(ExtendedText {
            text: MessageText { text: text.into(), ..Default::default() },
            canonical_url: Some("https://example.org/page".into()), title: Some("Synthetic title".into()),
            thumbnail: Some(b"synthetic preview".to_vec()), ..Default::default() })
    }

    fn share(message_text: Option<&str>, title: Option<&str>) -> Content {
        Content::Share(messenger_protocol::e2ee_message::Share { target_type: 1000, title: title.map(Into::into),
            message_text: message_text.map(Into::into), ..Default::default() })
    }

    #[test]
    fn a_card_or_a_share_is_saved_with_or_without_text() {
        for (content, body) in [(preview("look"), Some("look")), (preview(""), Some("")),
            (share(Some("see this"), Some("A post")), Some("see this")), (share(None, Some("A post")), Some("")),
            (share(Some("only words"), None), Some("only words")),
            // A share that says nothing is still a message.
            (share(None, None), Some("")),
            // A link alone, without a title or a picture, has no card.
            (Content::ExtendedText(ExtendedText { canonical_url: Some("https://example.org/".into()), ..Default::default() }), None)] {
            match (map_message(&incoming(Some("200"), content), 0), body) {
                (Mapped::Save(message), Some(body)) => assert_eq!(message.body, body),
                (Mapped::Other, None) => {}
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_received_card_keeps_its_preview_descriptor_until_it_goes() {
        let dir = scratch("cards");
        let owner = ACCOUNT.to_string();
        let keys = EncryptedFileStore::new(&dir, &owner, &[7; 32]).unwrap();
        let shared = Shared::new(false);
        *lock(&shared.e2ee.store) = Some(keys);
        let path = dir.join("inbox.sqlite");
        shared.inbox.set((path.clone(), owner.clone())).unwrap();
        let mut store = InboxStore::open(&path, &owner).unwrap();
        let sealed = messenger_core::sqlite::inbox::ThreadMeta { thread_id: "200".into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(&owner, &[sealed]).unwrap();
        let mut status = E2eeStatus::new();
        let mut batch = Incoming::default();
        absorb(&mut status, ClientEvent::Message(Box::new(incoming(Some("200"), preview("")))), 0, &mut batch);
        let saved = save_incoming(&mut store, &owner, &mut 0, batch).unwrap();
        assert_eq!((saved.inserted, saved.pictured.as_slice()), (1, &["3EB0SYNTHETIC".to_owned()][..]));
        let card = store.message_card(&owner, "200", "3EB0SYNTHETIC").unwrap().unwrap();
        assert_eq!((card.title.as_str(), card.host.as_str(), card.sealed), ("Synthetic title", "example.org", true));
        assert!(card.picture.is_empty());

        // A picture that came as a GIF was saved as one by earlier versions. Its descriptor tells.
        let stated = |mime: &[u8; 9]| [&[0x0a, 15, 0x0a, 13, 0x12, 11, 0x12, 9][..], mime, &[0x12, 2, 0x18, 1]].concat();
        for (id, mime) in [("still", b"image/png"), ("loop", b"video/mp4")] {
            let message = InboxMessage { id: id.into(), thread_id: "200".into(), sender_id: owner.clone(), body: String::new(), timestamp_ms: 5 };
            confirmed_change(&shared, &mut store, &owner, InboxChange::Attachment { message, kind: MessageKind::Gif });
            shared.save_descriptor(&store, id, &stated(mime)).unwrap();
        }
        find_photos(&shared, &mut store, &owner);
        assert_eq!(["still", "loop"].map(|id| store.message_detail(id).unwrap().kind), [MessageKind::Image, MessageKind::Gif]);
        assert!(store.sealed_films(&owner).unwrap().is_empty(), "not looked at again");

        // The preview is read through the encrypted channel, never by address.
        shared.save_descriptor(&store, "3EB0SYNTHETIC", b"synthetic preview").unwrap();
        assert!(matches!(resolve_media(&shared, &store, "200", "3EB0SYNTHETIC"), Some((MediaKind::Image, _))));
        let picture = shared.card_picture("200", "3EB0SYNTHETIC",
            |_| panic!("an encrypted chat requests no address"), || Some(Zeroizing::new(vec![5])));
        assert_eq!(&picture.unwrap()[..], [5]);

        confirmed_change(&shared, &mut store, &owner,
            InboxChange::Unsend { message_id: "3EB0SYNTHETIC".into(), sender_id: "100000000000002".into() });
        assert!(store.message_card(&owner, "200", "3EB0SYNTHETIC").unwrap().is_none());
        assert!(resolve_media(&shared, &store, "200", "3EB0SYNTHETIC").is_none());
        assert!(shared.card_picture("200", "3EB0SYNTHETIC", |_| None, || Some(Zeroizing::new(vec![5]))).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_share_that_only_names_its_content_is_a_row_at_once_and_filled_in_later() {
        let dir = scratch("named-card");
        let owner = ACCOUNT.to_string();
        let shared = Shared::new(true);
        *lock(&shared.e2ee.store) = Some(EncryptedFileStore::new(&dir, &owner, &[7; 32]).unwrap());
        let path = dir.join("inbox.sqlite");
        shared.inbox.set((path.clone(), owner.clone())).unwrap();
        let mut store = InboxStore::open(&path, &owner).unwrap();
        let sealed = messenger_core::sqlite::inbox::ThreadMeta { thread_id: "200".into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(&owner, &[sealed]).unwrap();
        let content = Content::Share(messenger_protocol::e2ee_message::Share { target_type: 2006,
            reference: Some(r#"{"fetch_params":{"id":"SECRETPOST"}}"#.into()), ..Default::default() });
        let message = incoming(Some("200"), content);
        let (id, file) = files_of(&message).unwrap();
        assert!(media::thumbnail(&file).is_none() && !media::has_file(&file), "it is no file");
        let mut batch = Incoming::default();
        absorb(&mut E2eeStatus::new(), ClientEvent::Message(Box::new(message)), 0, &mut batch);
        assert_eq!(save_incoming(&mut store, &owner, &mut 0, batch).unwrap().pictured, [id.clone()]);
        let card = store.message_card(&owner, "200", &id).unwrap().unwrap();
        assert_eq!((card.label(), card.sealed), ("Shared post", true));
        shared.save_descriptor(&store, &id, &file).unwrap();

        // Without tokens nothing is asked for, and the session never says which post it is about.
        let (asked, note) = web_connector::stickers::named_card_requests(&shared, "200", &id);
        assert!(!asked.is_empty() && asked.iter().all(|request| !request.contains("SECRETPOST")));
        assert_eq!(note.as_deref(), Some("shared post: no token terms"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_was_unsent_or_replaced_during_a_transfer_is_not_given() {
        let dir = scratch("transfer-kept");
        let keys = EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[7; 32]).unwrap();
        let shared = Shared::new(false);
        *lock(&shared.e2ee.store) = Some(keys.clone());
        keys.media("m").write(b"descriptor").unwrap();
        assert_eq!(shared.while_kept("m", b"descriptor", || Some(1)), Some(1));
        assert_eq!(shared.while_kept("m", b"descriptor", || { keys.media("m").erase().unwrap(); Some(1) }), None);
        keys.media("m").write(b"descriptor").unwrap();
        assert_eq!(shared.while_kept("m", b"descriptor", || { keys.media("m").write(b"another").unwrap(); Some(1) }), None);
        keys.media("m").write(b"descriptor").unwrap();
        assert_eq!(shared.while_kept("m", b"descriptor", || { shared.e2ee.stop.store(true, Ordering::Release); shared.stop.store(true, Ordering::Release); Some(1) }), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stored_attachment_is_bound_to_account_message_and_thread() {
        let dir = scratch("media");
        let owner=ACCOUNT.to_string();
        let keys=EncryptedFileStore::new(&dir,&owner,&[7;32]).unwrap();
        let shared = Shared::new(false);
        *lock(&shared.e2ee.store) = Some(keys.clone());
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"),&owner).unwrap();
        let message = InboxMessage {id:"m".into(),thread_id:"12".into(),sender_id:"2".into(),timestamp_ms:1,body:String::new()};
        store.insert_attachment(&owner,&message,MessageKind::Image).unwrap();
        let data=b"synthetic descriptor";
        keys.media("m").write(data).unwrap();
        assert!(!std::fs::read(keys.media("m").path()).unwrap().windows(data.len()).any(|w|w==data));
        assert!(resolve_media(&shared,&store,"13","m").is_none());
        assert_eq!(&*resolve_media(&shared,&store,"12","m").unwrap().1,data);
        std::fs::copy(keys.media("m").path(), keys.media("other").path()).unwrap();
        assert!(keys.media("other").read().is_err());
        store.apply_unsend(&owner,"m","2").unwrap();
        assert!(resolve_media(&shared,&store,"12","m").is_none());
        let _=std::fs::remove_dir_all(dir);
    }

    #[test]
    fn call_alerts_skip_stale_offers_and_clear_only_the_matching_call() {
        let mut status = E2eeStatus::new();
        status.phase = E2eePhase::Online;
        let mut incoming = Incoming::default();
        let call = |token,offer,timestamp| ClientEvent::Call {token,offer,video:true,timestamp,caller:0,answered:false};
        absorb(&mut status,call(71,true,100),200_000,&mut incoming);
        assert!(status.call.is_none());
        absorb(&mut status,call(72,true,199),200_000,&mut incoming);
        absorb(&mut status,call(71,false,200),200_000,&mut incoming);
        assert_eq!(status.to_value()["call_until_ms"],244_000);
        assert_eq!(status.to_value()["video_call"],true);
        absorb(&mut status,call(72,false,200),200_000,&mut incoming);
        assert!(status.to_value().get("call_until_ms").is_none() && incoming.is_empty());
        let done = status.to_value();
        assert_eq!(done["last_call_at_ms"], 200_000);
        assert_eq!(done["last_video_call"], true);
        absorb(&mut status,call(72,true,199),200_000,&mut incoming);
        assert!(status.call.is_none());
        // An end before the corresponding offer must suppress that offer.
        absorb(&mut status,call(74,false,200),200_000,&mut incoming);
        absorb(&mut status,call(74,true,199),200_000,&mut incoming);
        assert!(status.call.is_none());
        absorb(&mut status,call(75,true,200),200_000,&mut incoming);
        absorb(&mut status,call(73,true,198),200_000,&mut incoming);
        assert_eq!(status.call.unwrap().0,75);
        status.expire_call(245_000);
        assert!(status.call.is_none());
        assert_eq!(status.to_value()["last_call_at_ms"],245_000);
        for i in 76..1000 {
            absorb(&mut status,call(i,false,246),246_000,&mut incoming);
        }
        assert_eq!(status.closed_calls.len(),16);
    }

    #[test]
    fn registration_states_map_to_what_the_person_can_do_next() {
        assert_eq!(classify(RegistrationStatus::Attempted { since_unix: 1 }), Initial::Attempted);
        assert_eq!(classify(RegistrationStatus::Registered), Initial::Registered);
        let cases = [
            (RegistrationError::PreviousAttemptIncomplete { since_unix: 1 }, RegistrationOutcome::Unresolved("previous_attempt_incomplete")),
            (RegistrationError::Uncertain(Uncertain::Transport(HttpError::Timeout)), RegistrationOutcome::Unresolved("registration_uncertain")),
            (RegistrationError::MarkerNotPersisted(StoreError::new("x")), RegistrationOutcome::NothingCreated("state_io")),
            (RegistrationError::AccountMismatch, RegistrationOutcome::NothingCreated("account_mismatch")),
            (RegistrationError::AlreadyRegistered, RegistrationOutcome::Registered),
            (RegistrationError::ResultNotPersisted { wa_device_id: 1, error: StoreError::new("x") }, RegistrationOutcome::NotStored),
        ];
        for (error, expected) in cases { assert_eq!(classify_registration(&error), expected); }
    }

    #[test]
    fn only_the_first_tap_in_not_registered_is_accepted() {
        let shared = Shared::new(false);
        assert!(!shared.request_e2ee_registration(), "off");
        lock(&shared.status).e2ee.phase = E2eePhase::NotRegistered;
        assert!(shared.request_e2ee_registration());
        assert_eq!(lock(&shared.status).e2ee.phase, E2eePhase::Registering);
        assert!(!shared.request_e2ee_registration(), "a second tap while registering");
        assert_eq!(lock(&shared.e2ee.commands).len(), 1);
        // A failed or online client cannot be asked to register.
        for phase in [E2eePhase::Failed, E2eePhase::Online, E2eePhase::Connecting] {
            lock(&shared.status).e2ee.phase = phase;
            assert!(!shared.request_e2ee_registration());
        }
        lock(&shared.status).e2ee.phase = E2eePhase::NotRegistered;
        shared.e2ee.finished.store(true, Ordering::Release);
        assert!(!shared.request_e2ee_registration(), "the thread has ended");
    }

    #[test]
    fn status_json_has_a_content_free_e2ee_object() {
        let mut status = Status::new();
        let json: serde_json::Value = serde_json::from_str(&status.to_json()).unwrap();
        assert_eq!(json["e2ee"]["phase"], "off");
        assert_eq!(json["e2ee"]["registered"], false);
        assert_eq!(json["e2ee"]["error"], serde_json::Value::Null);
        for field in ["saved", "sent", "decrypt_failures", "reconnects", "unmapped", "edited", "unsent", "reacted", "missing_target", "other"] {
            assert_eq!(json["e2ee"][field], 0, "{field}");
        }
        status.e2ee.phase = E2eePhase::NotRegistered;
        status.e2ee.registered = true;
        status.e2ee.saved = 3;
        status.e2ee.fail("registration_uncertain");
        let json: serde_json::Value = serde_json::from_str(&status.to_json()).unwrap();
        assert_eq!(json["e2ee"]["phase"], "failed");
        assert_eq!(json["e2ee"]["error"], "registration_uncertain");
        assert_eq!(json["e2ee"]["saved"], 3);
        let mut keys: Vec<_> = json["e2ee"].as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["decrypt_failures", "edited", "error", "error_details", "missing_target", "other", "phase", "reacted",
            "reconnects", "registered", "saved", "sends", "sent", "unmapped", "unsent"]);
        assert_eq!(json["e2ee"]["sends"], serde_json::json!([]));
    }

    #[test]
    fn error_details_are_bounded_distinct_and_cut_on_character_boundaries() {
        let mut status = E2eeStatus::new();
        status.note_detail("registration: server refused");
        status.note_detail("registration: server refused");
        for index in 0..20 { status.note_detail(&format!("closed: Stop {index}")); }
        assert_eq!(status.error_details.len(), MAX_ERROR_DETAILS);
        let mut long = E2eeStatus::new();
        long.note_detail(&"é".repeat(MAX_ERROR_DETAIL_BYTES));
        long.note_detail(&"x".repeat(MAX_ERROR_DETAIL_BYTES * 3));
        assert!(long.error_details.iter().all(|detail| detail.len() <= MAX_ERROR_DETAIL_BYTES));
        assert!(long.error_details[0].chars().all(|c| c == 'é'));
        assert_eq!(long.error_details[1].len(), MAX_ERROR_DETAIL_BYTES);
    }
    use messenger_e2ee::jid::Jid;
    use messenger_protocol::e2ee_message::{Edit, ExtendedText, Reaction, Revoke, Unshown, common::{MessageKey, MessageText}};

    fn incoming(thread_key: Option<&str>, content: Content) -> IncomingMessage {
        IncomingMessage { chat: Jid::new("200", "msgr"), thread_key: thread_key.map(Into::into),
            sender: Jid::messenger("100000000000002", 3), message_id: "3EB0SYNTHETIC".into(), timestamp: Some(1_700_000_000),
            from_me: false, is_group: false, reply_to: None, forwarded: false, set: None, ephemeral: None, content }
    }

    fn text(value: &str) -> Content {
        Content::Text(messenger_protocol::e2ee_message::common::MessageText { text: value.into(), ..Default::default() })
    }

    #[test]
    fn text_with_a_thread_key_becomes_an_inbox_message() {
        let mapped = map_message(&incoming(Some("200"), text("synthetic hello")), 5);
        assert_eq!(mapped, Mapped::Save(InboxMessage { id: "3EB0SYNTHETIC".into(), thread_id: "200".into(),
            sender_id: "100000000000002".into(), body: "synthetic hello".into(), timestamp_ms: 1_700_000_000_000 }));
        // Link-preview text is text too; a message without a stanza time takes the receive time.
        let mut link = incoming(Some("200"), Content::ExtendedText(ExtendedText {
            text: messenger_protocol::e2ee_message::common::MessageText { text: "synthetic link".into(), ..Default::default() },
            ..Default::default() }));
        link.timestamp = None;
        match map_message(&link, 1234) {
            Mapped::Save(message) => assert_eq!((message.body.as_str(), message.timestamp_ms), ("synthetic link", 1234)),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn everything_else_is_counted_and_not_stored() {
        assert_eq!(map_message(&incoming(None, text("synthetic")), 0), Mapped::Unmapped);
        assert_eq!(map_message(&incoming(Some(""), text("synthetic")), 0), Mapped::Unmapped);
        assert_eq!(map_message(&incoming(Some("a\nb"), text("synthetic")), 0), Mapped::Unmapped);
        // A missing thread key wins over non-text content.
        assert_eq!(map_message(&incoming(None, Content::Edit(Edit::default())), 0), Mapped::Unmapped);
        for content in [Content::Edit(Edit::default()), Content::Revoke(Revoke::default()),
            Content::Reaction(Reaction::default()), Content::Unsupported("synthetic"), text(""),
            text(&"x".repeat(MAX_BODY_BYTES + 1))] {
            assert_eq!(map_message(&incoming(Some("200"), content), 0), Mapped::Other);
        }
        let mut no_id = incoming(Some("200"), text("synthetic"));
        no_id.message_id.clear();
        assert_eq!(map_message(&no_id, 0), Mapped::Other);
        let mut no_sender = incoming(Some("200"), text("synthetic"));
        no_sender.sender = Jid::server_only("msgr");
        assert_eq!(map_message(&no_sender, 0), Mapped::Other);
    }

    #[test]
    fn a_message_known_only_by_its_type_becomes_a_row_that_says_what_came() {
        let kinds = [(Unshown::ViewOnce, MessageKind::ViewOnce), (Unshown::Media, MessageKind::Camera),
            (Unshown::Location, MessageKind::Location), (Unshown::LiveLocation, MessageKind::LiveLocation),
            (Unshown::Contacts, MessageKind::Contact), (Unshown::Poll, MessageKind::Poll),
            (Unshown::Invite, MessageKind::Invite)];
        for (unshown, kind) in kinds {
            let mapped = map_message(&incoming(Some("200"), Content::Unshown(unshown)), 5);
            assert_eq!(mapped, Mapped::Change(InboxChange::Attachment { kind,
                message: InboxMessage { id: "3EB0SYNTHETIC".into(), thread_id: "200".into(),
                    sender_id: "100000000000002".into(), body: String::new(), timestamp_ms: 1_700_000_000_000 } }));
            assert_eq!(map_message(&incoming(None, Content::Unshown(unshown)), 5), Mapped::Unmapped);
            let mut no_id = incoming(Some("200"), Content::Unshown(unshown));
            no_id.message_id.clear();
            assert_eq!(map_message(&no_id, 0), Mapped::Other);
        }
    }

    #[test]
    fn a_bump_is_a_row_and_a_screenshot_is_no_message() {
        assert_eq!(map_message(&incoming(Some("200"), Content::Bump(target("m1"))), 5),
            Mapped::Change(InboxChange::Attachment { kind: MessageKind::Bumped,
                message: InboxMessage { id: "3EB0SYNTHETIC".into(), thread_id: "200".into(),
                    sender_id: "100000000000002".into(), body: String::new(), timestamp_ms: 1_700_000_000_000 } }));
        assert_eq!(map_message(&incoming(None, Content::Bump(target("m1"))), 5), Mapped::Unmapped);
        for unusable in [Content::Bump(target("")), Content::Bump(MessageKey::default()),
            Content::Screenshot { recording: false }]
        {
            assert_eq!(map_message(&incoming(Some("200"), unusable), 5), Mapped::Other);
        }
    }

    #[test]
    fn events_move_the_counters_and_nothing_else() {
        let mut status = E2eeStatus::new();
        let mut out = Incoming::default();
        let events = vec![
            ClientEvent::Message(Box::new(incoming(Some("200"), text("synthetic one")))),
            ClientEvent::Message(Box::new(incoming(None, text("synthetic two")))),
            ClientEvent::Message(Box::new(incoming(Some("200"), Content::Reaction(Reaction::default())))),
            ClientEvent::Message(Box::new(incoming(Some("200"), Content::Revoke(Revoke::default())))),
            ClientEvent::DecryptFailed(DecryptFailed { kind: messenger_e2ee::events::DecryptFailureKind::NoSession,
                message_id: Some("synthetic".into()), chat: None }),
            ClientEvent::Ready, ClientEvent::KeepAliveRestored,
        ];
        for event in events { absorb(&mut status, event, 0, &mut out); }
        assert_eq!((out.messages.len(), out.changes.len()), (1, 0));
        assert_eq!((status.unmapped, status.other, status.decrypt_failures, status.saved), (1, 2, 1, 0));
        assert_eq!(status.error_details, ["decrypt failed: kind 5"]);
        let json = status.to_value().to_string();
        assert!(!json.contains("synthetic"), "{json}");
    }

    #[test]
    fn saved_messages_dedupe_and_both_writers_keep_their_checkpoints() {
        let dir = scratch("persist");
        let account = ACCOUNT.to_string();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), &account).unwrap();
        let mut other = InboxStore::open_existing(&dir.join("inbox.sqlite"), &account).unwrap();
        let message = |id: &str, body: &str| InboxMessage { id: id.into(), thread_id: "200".into(),
            sender_id: "100000000000002".into(), body: body.into(), timestamp_ms: 1_700_000_000_000 };
        let batch = dedupe(vec![message("a", "synthetic first"), message("b", "synthetic b"), message("a", "synthetic latest")]);
        assert_eq!(batch.iter().map(|m| (m.id.as_str(), m.body.as_str())).collect::<Vec<_>>(),
            [("b", "synthetic b"), ("a", "synthetic latest")]);
        let (mut web_sequence, mut e2ee_sequence) = (0u64, 0u64);
        // The web writer and the encrypted writer take turns on the same chain, in the same millisecond.
        for round in 0..3 {
            let web = message(&format!("web-{round}"), "synthetic plain");
            assert_eq!(web_connector::persist(&mut store, &account, &[], &[web], &mut web_sequence), Ok(1));
            let sealed = message(&format!("e2ee-{round}"), "synthetic sealed");
            assert_eq!(web_connector::persist_labelled(&mut other, &account, &[], &[sealed], &mut e2ee_sequence, "e2ee"), Ok(1));
        }
        assert_eq!(web_connector::persist_labelled(&mut other, &account, &[], &batch, &mut e2ee_sequence, "e2ee"), Ok(2));
        // The same message again is a duplicate, not a second row.
        assert_eq!(web_connector::persist_labelled(&mut other, &account, &[], &batch, &mut e2ee_sequence, "e2ee"), Ok(0));
        assert_eq!(store.message("a").unwrap().unwrap().body, "synthetic latest");
        assert!(store.checkpoint().unwrap().unwrap().starts_with("e2ee:"));
        let _ = std::fs::remove_dir_all(&dir);
    }
    #[test]
    fn a_decrypted_message_is_adopted_into_its_thread_and_a_redelivery_is_skipped() {
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
        let dir = scratch("adopt");
        let account = ACCOUNT.to_string();
        let peer = "100000000000002";
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), &account).unwrap();
        let thread = ThreadMeta { thread_id: "1234567890123456".into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(&account, &[thread]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: "1234567890123456".into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(&account), add(peer)]).unwrap();
        let message = InboxMessage { id: "m1".into(), thread_id: peer.into(), sender_id: peer.into(),
            body: "synthetic sealed".into(), timestamp_ms: 1_700_000_000_000 };
        let mut sequence = 0u64;
        let lookup = |store: &InboxStore| { let store = store.message("m1").unwrap(); store };
        assert_eq!(web_connector::persist_labelled(&mut store, &account, &[], &[message.clone()], &mut sequence, "e2ee"), Ok(1));
        assert_eq!(adopt(&mut store, &account), Ok(1));
        assert_eq!(lookup(&store).unwrap().thread_id, "1234567890123456");
        // The server sends the same message again under the key the socket derives.
        let again = without_moved(vec![message.clone()], |id| stored_in(&store, id));
        assert!(again.is_empty());
        assert_eq!(web_connector::persist_labelled(&mut store, &account, &[], &again, &mut sequence, "e2ee"), Ok(0));
        // A different message with a reused id is not hidden.
        let clash = InboxMessage { body: "synthetic other".into(), ..message };
        assert_eq!(without_moved(vec![clash.clone()], |id| stored_in(&store, id)), vec![clash]);
        assert_eq!(adopt(&mut store, &account), Ok(0));
        // One that clashes with what is stored, as after an id used twice, holds back nothing else.
        let row = |id: &str, at: u64| InboxMessage { id: id.into(), thread_id: "1234567890123456".into(), sender_id: peer.into(),
            body: "synthetic".into(), timestamp_ms: at };
        let batch = [row("m1", 1), row("m2", 2)];
        assert_eq!(web_connector::persist_labelled(&mut store, &account, &[], &batch, &mut sequence, "e2ee"), Ok(1));
        assert_eq!(lookup(&store).unwrap().body, "synthetic sealed");
        let picture = |id: &str, at: u64| InboxChange::Attachment { message: InboxMessage { body: String::new(), ..row(id, at) }, kind: MessageKind::Image };
        assert_eq!(persist_changes(&mut store, &account, &[picture("m1", 1), picture("m3", 3)]),
            Ok(vec![ChangeOutcome::Dropped, ChangeOutcome::Applied]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn from(sender: &str, id: &str, content: Content) -> IncomingMessage {
        let mut message = incoming(Some("200"), content);
        message.sender = Jid::messenger(sender, 3);
        message.message_id = id.into();
        message
    }

    fn target(id: &str) -> MessageKey { MessageKey { id: Some(id.into()), ..Default::default() } }

    fn media(kind: Option<MediaKind>) -> MediaStub { MediaStub { kind, ..Default::default() } }

    #[test]
    fn edits_unsends_reactions_and_attachments_map_to_changes() {
        let edit = Content::Edit(Edit { key: target("m1"), new_text: MessageText { text: "synthetic new".into(), ..Default::default() },
            timestamp_ms: Some(1_700_000_500_000) });
        assert_eq!(map_message(&incoming(Some("200"), edit), 0), Mapped::Change(InboxChange::Edit { message_id: "m1".into(),
            sender_id: "100000000000002".into(), text: "synthetic new".into(), edited_at_ms: 1_700_000_500_000 }));
        // Without a stated time the stanza's time stands in; a negative one is not a time.
        let untimed = Content::Edit(Edit { key: target("m1"), new_text: MessageText { text: "synthetic new".into(), ..Default::default() },
            timestamp_ms: Some(-5) });
        match map_message(&incoming(Some("200"), untimed), 0) {
            Mapped::Change(InboxChange::Edit { edited_at_ms, .. }) => assert_eq!(edited_at_ms, 1_700_000_000_000),
            other => panic!("{other:?}"),
        }
        assert_eq!(map_message(&incoming(Some("200"), Content::Revoke(Revoke { key: target("m1") })), 0),
            Mapped::Change(InboxChange::Unsend { message_id: "m1".into(), sender_id: "100000000000002".into() }));
        let reaction = |emoji: &str| Content::Reaction(Reaction { key: target("m1"), emoji: emoji.into(), sender_timestamp_ms: Some(42) });
        assert_eq!(map_message(&incoming(Some("200"), reaction("❤️")), 0), Mapped::Change(InboxChange::Reaction { message_id: "m1".into(),
            sender_id: "100000000000002".into(), emoji: "❤️".into(), timestamp_ms: 42 }));
        // An empty emoji is a removal and goes through; an unusable reaction or edit is only counted.
        assert!(matches!(map_message(&incoming(Some("200"), reaction("")), 0), Mapped::Change(_)));
        assert_eq!(map_message(&incoming(Some("200"), reaction(&"x".repeat(MAX_EMOJI_BYTES + 1))), 0), Mapped::Other);
        assert_eq!(map_message(&incoming(Some("200"), reaction("a\nb")), 0), Mapped::Other);
        let blank = Content::Edit(Edit { key: target("m1"), ..Default::default() });
        assert_eq!(map_message(&incoming(Some("200"), blank), 0), Mapped::Other);
        let unusable = Content::Revoke(Revoke { key: target("a\nb") });
        assert_eq!(map_message(&incoming(Some("200"), unusable), 0), Mapped::Other);
    }

    #[test]
    fn attachments_keep_their_kind_and_any_caption() {
        let kinds = [(Some(MediaKind::Image), MessageKind::Image), (Some(MediaKind::Video), MessageKind::Video),
            (Some(MediaKind::Audio), MessageKind::Audio), (Some(MediaKind::Document), MessageKind::Document),
            (Some(MediaKind::Sticker), MessageKind::Sticker), (None, MessageKind::Other)];
        for (kind, expected) in kinds {
            match map_message(&incoming(Some("200"), Content::Media(media(kind))), 0) {
                Mapped::Change(InboxChange::Attachment { message, kind }) => {
                    assert_eq!(kind, expected);
                    assert_eq!((message.id.as_str(), message.thread_id.as_str(), message.body.as_str()), ("3EB0SYNTHETIC", "200", ""));
                }
                other => panic!("{other:?}"),
            }
        }
        let voice = MediaStub { voice_note: Some(true), ..media(Some(MediaKind::Audio)) };
        assert!(matches!(map_message(&incoming(Some("200"), Content::Media(voice)), 0),
            Mapped::Change(InboxChange::Attachment { kind: MessageKind::Voice, .. })));
        // Field 3 of the descriptor's second field says that a video plays as a GIF.
        let gif = MediaStub { transport_payload: vec![0x12, 2, 0x18, 1], ..media(Some(MediaKind::Video)) };
        assert!(matches!(map_message(&incoming(Some("200"), Content::Media(gif)), 0),
            Mapped::Change(InboxChange::Attachment { kind: MessageKind::Gif, .. })));
        // With a picture's file type it is one.
        let payload = [&[0x0a, 15, 0x0a, 13, 0x12, 11, 0x12, 9][..], b"image/png", &[0x12, 2, 0x18, 1]].concat();
        let picture = MediaStub { transport_payload: payload, ..media(Some(MediaKind::Video)) };
        assert!(matches!(map_message(&incoming(Some("200"), Content::Media(picture)), 0),
            Mapped::Change(InboxChange::Attachment { kind: MessageKind::Image, .. })));
        let captioned = MediaStub { caption: Some(MessageText { text: "synthetic caption".into(), ..Default::default() }), ..media(Some(MediaKind::Image)) };
        match map_message(&incoming(Some("200"), Content::Media(captioned)), 0) {
            Mapped::Change(InboxChange::Attachment { message, .. }) => assert_eq!(message.body, "synthetic caption"),
            other => panic!("{other:?}"),
        }
        // A document without a caption keeps its file name; the file name of any other kind is dropped.
        let file = |kind| MediaStub { file_name: Some("synthetic.pdf".into()), ..media(Some(kind)) };
        for (kind, body) in [(MediaKind::Document, "synthetic.pdf"), (MediaKind::Image, "")] {
            match map_message(&incoming(Some("200"), Content::Media(file(kind))), 0) {
                Mapped::Change(InboxChange::Attachment { message, .. }) => assert_eq!(message.body, body),
                other => panic!("{other:?}"),
            }
        }
        // An unusable caption never blocks the attachment itself.
        let huge = MediaStub { caption: Some(MessageText { text: "x".repeat(MAX_BODY_BYTES + 1), ..Default::default() }), ..media(Some(MediaKind::Video)) };
        assert!(matches!(map_message(&incoming(Some("200"), Content::Media(huge)), 0), Mapped::Change(_)));
        let mut no_id = incoming(Some("200"), Content::Media(media(Some(MediaKind::Image))));
        no_id.message_id.clear();
        assert_eq!(map_message(&no_id, 0), Mapped::Other);
    }

    /// Runs events through `absorb`, the save path and the counters, as the session does.
    fn run(store: &mut InboxStore, status: &mut E2eeStatus, sequence: &mut u64, events: Vec<IncomingMessage>) {
        let mut incoming = Incoming::default();
        for event in events { absorb(status, ClientEvent::Message(Box::new(event)), 0, &mut incoming); }
        let saved = save_incoming(store, &ACCOUNT.to_string(), sequence, incoming).unwrap();
        status.saved += saved.inserted as u64;
        tally(status, &saved.changes, &saved.outcomes);
    }

    #[test]
    fn a_pump_saves_messages_then_applies_edits_unsends_and_reactions_and_counts_each() {
        let dir = scratch("changes");
        let account = ACCOUNT.to_string();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), &account).unwrap();
        let (mut status, mut sequence) = (E2eeStatus::new(), 0u64);
        let (alice, bob) = ("100000000000002", "100000000000003");
        let new_text = |value: &str| MessageText { text: value.into(), ..Default::default() };
        let edit = |id: &str, value: &str, at: i64| Content::Edit(Edit { key: target(id), new_text: new_text(value), timestamp_ms: Some(at) });
        let react = |id: &str, emoji: &str, at: i64| Content::Reaction(Reaction { key: target(id), emoji: emoji.into(), sender_timestamp_ms: Some(at) });
        // One pump: a text, an attachment, then changes to both, and one change for a message never seen.
        run(&mut store, &mut status, &mut sequence, vec![
            from(alice, "t1", text("synthetic original")),
            from(alice, "p1", Content::Media(media(Some(MediaKind::Image)))),
            from(alice, "t1", edit("t1", "synthetic corrected", 2_000)),
            from(bob, "t1", react("t1", "❤️", 3_000)),
            from(alice, "p1", react("p1", "😂", 3_001)),
            from(alice, "ghost", edit("ghost", "synthetic nowhere", 4_000)),
            from(alice, "ghost", Content::Revoke(Revoke { key: target("ghost") })),
        ]);
        assert_eq!((status.saved, status.edited, status.unsent, status.reacted, status.missing_target, status.other), (2, 1, 0, 2, 2, 0));
        assert_eq!(store.message("t1").unwrap().unwrap().body, "synthetic corrected");
        assert_eq!(store.message_detail("p1").unwrap().kind, MessageKind::Image);
        assert_eq!(store.message_detail("t1").unwrap().reaction_summary(), "❤️ 1");
        // Someone else cannot edit or unsend; the sender can; a late older edit does nothing.
        run(&mut store, &mut status, &mut sequence, vec![
            from(bob, "t1", edit("t1", "synthetic forged", 5_000)),
            from(bob, "t1", Content::Revoke(Revoke { key: target("t1") })),
            from(alice, "t1", edit("t1", "synthetic stale", 1_500)),
            from(bob, "t1", react("t1", "", 6_000)),
            from(alice, "p1", Content::Revoke(Revoke { key: target("p1") })),
        ]);
        assert_eq!((status.edited, status.unsent, status.reacted, status.missing_target, status.other), (1, 1, 3, 2, 2));
        let stored = store.message("t1").unwrap().unwrap();
        assert_eq!(stored.body, "synthetic corrected");
        assert!(store.message_detail("t1").unwrap().reactions.is_empty());
        assert!(store.message_detail("p1").unwrap().unsent);
        assert_eq!(store.message("p1").unwrap().unwrap().body, "");
        // The same delivery again is a repeat: nothing is counted twice.
        let before = (status.saved, status.edited, status.unsent, status.reacted, status.missing_target, status.other);
        run(&mut store, &mut status, &mut sequence, vec![
            from(alice, "t1", text("synthetic original")),
            from(alice, "t1", edit("t1", "synthetic corrected", 2_000)),
            from(alice, "p1", Content::Media(media(Some(MediaKind::Image)))),
            from(alice, "p1", Content::Revoke(Revoke { key: target("p1") })),
        ]);
        assert_eq!((status.saved, status.edited, status.unsent, status.reacted, status.missing_target, status.other), before);
        let json = status.to_value().to_string();
        assert!(!json.contains("synthetic") && !json.contains('❤'), "{json}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_redelivered_attachment_is_skipped_after_adoption_and_after_an_edit() {
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
        let dir = scratch("attachment-adopt");
        let account = ACCOUNT.to_string();
        let peer = "100000000000002";
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), &account).unwrap();
        let thread = ThreadMeta { thread_id: "1234567890123456".into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(&account, &[thread]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: "1234567890123456".into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(&account), add(peer)]).unwrap();
        let (mut status, mut sequence) = (E2eeStatus::new(), 0u64);
        let captioned = || Content::Media(MediaStub { caption: Some(MessageText { text: "synthetic caption".into(), ..Default::default() }),
            ..media(Some(MediaKind::Image)) });
        // The socket files a chat under the peer's account ID.
        let at_peer = |mut message: IncomingMessage| { message.thread_key = Some(peer.into()); message };
        run(&mut store, &mut status, &mut sequence, vec![at_peer(from(peer, "a1", captioned())), at_peer(from(peer, "t1", text("synthetic text")))]);
        assert_eq!(adopt(&mut store, &account), Ok(2));
        assert_eq!(store.message("a1").unwrap().unwrap().thread_id, "1234567890123456");
        // Redelivered under the key the socket derives, one of them after an edit of the caption.
        let edit = Content::Edit(Edit { key: target("a1"), new_text: MessageText { text: "synthetic recaptioned".into(), ..Default::default() },
            timestamp_ms: Some(9_000) });
        run(&mut store, &mut status, &mut sequence, vec![at_peer(from(peer, "a1", edit))]);
        run(&mut store, &mut status, &mut sequence, vec![at_peer(from(peer, "a1", captioned())), at_peer(from(peer, "t1", text("synthetic text")))]);
        assert_eq!((status.saved, status.edited, status.other), (2, 1, 0));
        assert_eq!(store.message("a1").unwrap().unwrap().body, "synthetic recaptioned");
        assert_eq!(store.message_detail("a1").unwrap().kind, MessageKind::Image);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_close_is_retried_only_when_the_server_advice_allows() {
        assert_eq!(next_step(&Action::Reconnect), Next::Reconnect);
        assert_eq!(next_step(&Action::RefreshCatThenReconnect), Next::RefreshThenReconnect);
        // Whether a newer login renews a removed device is asked before giving up.
        assert_eq!(next_step(&Action::RegisterNewDevice), Next::Stop("device_removed"));
        assert_eq!(next_step(&Action::StopLoggedOut), Next::Stop("logged_out"));
        assert_eq!(next_step(&Action::Stop), Next::Stop("closed"));
        assert!(retry_connect(&ClientError::Transport(messenger_protocol::connector::TransportError::Closed { code: None })));
        for error in [ClientError::NotRegistered, ClientError::NotOnline, ClientError::Closed] { assert!(!retry_connect(&error)); }
    }

    #[test]
    fn a_device_is_left_for_renewal_only_when_nothing_waits() {
        let shared = Shared::new(false);
        assert!(!may_leave(&shared, false, Duration::from_secs(59)));
        assert!(may_leave(&shared, false, CATCH_UP) && may_leave(&shared, true, Duration::ZERO));
        lock(&shared.e2ee.commands).push_back(Command::Register);
        assert!(!may_leave(&shared, true, CATCH_UP));
        lock(&shared.e2ee.commands).clear();
        lock(&shared.status).e2ee.call = Some((1, 2, false));
        assert!(!may_leave(&shared, true, CATCH_UP));
    }

    #[test]
    fn backoff_grows_then_caps_and_a_healthy_connection_resets_it() {
        let waits: Vec<u64> = (1..=8).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(waits, [1, 2, 5, 15, 30, 60, 60, 60]);
        assert_eq!(backoff(u32::MAX).as_secs(), 60);
        assert_eq!(backoff(0).as_secs(), 1);
        let mut failures = 0;
        for expected in 1..=3 { failures = failures_after(failures, Duration::from_secs(5)); assert_eq!(failures, expected); }
        assert_eq!(failures_after(3, Duration::from_secs(59)), 4);
        assert_eq!(failures_after(3, Duration::from_secs(60)), 1);
        assert_eq!(failures_after(u32::MAX, Duration::ZERO), u32::MAX);
    }

    #[test]
    fn waiting_to_reconnect_stops_promptly_and_answers_a_sign_out_as_not_connected() {
        let shared = Shared::new(false);
        let (reply, answer) = mpsc::channel();
        lock(&shared.e2ee.commands).push_back(Command::SignOut { timeout: Duration::from_secs(1), reply });
        let started = std::time::Instant::now();
        assert!(wait_to_reconnect(&shared, Duration::from_millis(50)));
        assert!(started.elapsed() >= Duration::from_millis(50));
        assert_eq!(answer.try_recv(), Ok(SignOutOutcome::NotConnected));
        assert_eq!(SignOutOutcome::NotConnected.code(), 2);
        shared.e2ee.stop.store(true, Ordering::Release);
        let started = std::time::Instant::now();
        assert!(!wait_to_reconnect(&shared, Duration::from_secs(60)));
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(lock(&shared.status).e2ee.phase, E2eePhase::Off);
    }

    /// A thread that answers commands the way the connect loop does, for sign-out tests.
    fn answer_one(shared: std::sync::Arc<Shared>, outcome: Option<SignOutOutcome>) -> std::thread::JoinHandle<()> {
        std::thread::spawn(move || {
            for _ in 0..200 {
                if let Some(Command::SignOut { reply, .. }) = lock(&shared.e2ee.commands).pop_front() {
                    if let Some(outcome) = outcome { let _ = reply.send(outcome); }
                    // The real thread leaves its loop once `stop` is set.
                    while !shared.e2ee.stop.load(Ordering::Acquire) { std::thread::sleep(Duration::from_millis(5)); }
                    shared.e2ee.finished.store(true, Ordering::Release);
                    return;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })
    }

    fn registered(shared: &Shared, phase: E2eePhase, store: Option<&EncryptedFileStore>) {
        let mut status = lock(&shared.status);
        status.e2ee.registered = true;
        status.e2ee.phase = phase;
        drop(status);
        *lock(&shared.e2ee.store) = store.cloned();
    }

    #[test]
    fn sign_out_removes_the_device_then_erases_local_state() {
        let dir = scratch("sign-out");
        let store = || EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[1; KEY_BYTES]).unwrap();
        assert_eq!(store().path().file_name().unwrap(), "e2ee-device-100000000000001.bin");
        let wait = Duration::from_millis(100);
        for (outcome, code) in [(Some(SignOutOutcome::Removed), 1), (Some(SignOutOutcome::Refused), 3), (None, 4)] {
            let shared = std::sync::Arc::new(Shared::new(false));
            let store = store();
            store.write(b"synthetic").unwrap();
            registered(&shared, E2eePhase::Online, Some(&store));
            let responder = answer_one(std::sync::Arc::clone(&shared), outcome);
            assert_eq!(shared.sign_out_e2ee(wait, wait), code);
            responder.join().unwrap();
            // Whatever the server said, the local state is gone and the thread was told to stop.
            assert!(store.read().unwrap().is_none());
            assert!(shared.e2ee.stop.load(Ordering::Acquire));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sign_out_without_a_connection_reports_it_and_still_erases() {
        let dir = scratch("sign-out-offline");
        let store = || EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[1; KEY_BYTES]).unwrap();
        let wait = Duration::from_millis(50);
        // Registered, but the client is failed, connecting, or its thread has ended.
        for (phase, finished) in [(E2eePhase::Failed, false), (E2eePhase::Connecting, false), (E2eePhase::Online, true)] {
            let shared = Shared::new(false);
            let store = store();
            store.write(b"synthetic").unwrap();
            registered(&shared, phase, Some(&store));
            shared.e2ee.finished.store(finished || phase != E2eePhase::Online, Ordering::Release);
            assert_eq!(shared.sign_out_e2ee(wait, wait), 2, "{phase:?}");
            assert!(store.read().unwrap().is_none());
            assert!(lock(&shared.e2ee.commands).is_empty(), "no request is queued without a connection");
        }
        // Not registered: nothing to remove, but a leftover state file is still erased.
        let shared = Shared::new(false);
        let store = store();
        store.write(b"synthetic").unwrap();
        *lock(&shared.e2ee.store) = Some(store.clone());
        shared.e2ee.finished.store(true, Ordering::Release);
        assert_eq!(shared.sign_out_e2ee(wait, wait), 0);
        assert!(store.read().unwrap().is_none());
        // The encrypted client was never started: nothing to do and nothing to wait for.
        assert_eq!(Shared::new(false).sign_out_e2ee(wait, wait), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_local_erase_is_flagged_without_hiding_the_removal() {
        let dir = scratch("sign-out-erase");
        let store = EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[1; KEY_BYTES]).unwrap();
        // A directory where the file should be cannot be removed as a file.
        std::fs::create_dir(store.path()).unwrap();
        std::fs::write(store.path().join("keep"), b"x").unwrap();
        let wait = Duration::from_millis(100);
        let shared = std::sync::Arc::new(Shared::new(false));
        registered(&shared, E2eePhase::Online, Some(&store));
        let responder = answer_one(std::sync::Arc::clone(&shared), Some(SignOutOutcome::Removed));
        assert_eq!(shared.sign_out_e2ee(wait, wait), 1 | LOCAL_ERASE_FAILED);
        responder.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn client_errors_map_to_removal_outcomes() {
        use messenger_e2ee::device::StoreError;
        assert_eq!(sign_out_outcome(Ok(())), SignOutOutcome::Removed);
        assert_eq!(sign_out_outcome(Err(ClientError::Storage(StoreError::new("x")))), SignOutOutcome::Removed);
        assert_eq!(sign_out_outcome(Err(ClientError::SignOutRefused { code: Some(401) })), SignOutOutcome::Refused);
        assert_eq!(sign_out_outcome(Err(ClientError::SignOutTimedOut)), SignOutOutcome::NoAnswer);
        for error in [ClientError::NotOnline, ClientError::Closed, ClientError::NotRegistered] {
            assert_eq!(sign_out_outcome(Err(error)), SignOutOutcome::NotConnected);
        }
        let codes: Vec<_> = [SignOutOutcome::NotApplicable, SignOutOutcome::Removed, SignOutOutcome::NotConnected,
            SignOutOutcome::Refused, SignOutOutcome::NoAnswer].iter().map(|o| o.code()).collect();
        assert_eq!(codes, [0, 1, 2, 3, 4]);
    }

    // --- sending ---------------------------------------------------------------------------

    use messenger_e2ee::send::{Confirmation, NotSentReason, UnconfirmedReason};

    /// Answers like the client would, and counts how often it was asked.
    struct Scripted { outcome: SendOutcome, calls: Vec<(String, usize)>, detail: Vec<String>, reactions: Vec<(String, Reaction)>,
        replies: Vec<(String,String,String)>, edits: Vec<(String, Edit)>, unsends: Vec<(String, Revoke)>,
        mentions: Vec<(String, Vec<Mention>, Option<(String,String)>)>, timers: Vec<Option<Disappearing>>,
        places: Vec<(String, Point)>, bumps: Vec<(String, MessageKey)>, timer_changes: Vec<(String, u32)>, syncs: Vec<SyncAction>, forwards: Vec<bool>, quotes: Vec<Option<(String, String)>>,
        plays: Vec<(String, MessageKey)>, cards: Vec<(Share, Option<(String, String)>)>, notes: Vec<(String, String, String, u64)>, named: Vec<Option<i64>> }

    impl Scripted {
        fn new(outcome: SendOutcome) -> Self {
            Self { outcome, calls: Vec::new(), detail: Vec::new(), reactions: Vec::new(), replies: Vec::new(), edits: Vec::new(), unsends: Vec::new(), mentions: Vec::new(), timers: Vec::new(), places: Vec::new(), bumps: Vec::new(), timer_changes: Vec::new(), syncs: Vec::new(), forwards: Vec::new(), quotes: Vec::new(), plays: Vec::new(), cards: Vec::new(), notes: Vec::new(), named: Vec::new() }
        }
    }

    impl TextSender for Scripted {
        fn mark_next_forwarded(&mut self, forwarded: bool) { self.forwards.push(forwarded); }
        fn name_next(&mut self, id: Option<i64>) { self.named.push(id); }
        fn quote_next(&mut self, quoted: Option<(String, String)>) { self.quotes.push(quoted); }
        fn upload_picture(&mut self, picture: &Upload, _timeout: Duration) -> Option<Vec<u8>> {
            (picture.width > 0).then(|| b"descriptor".to_vec())
        }
        fn send_linked(&mut self, peer: &str, card: &Share, reply: Option<(&str, &str)>,
            timer: Option<Disappearing>, timeout: Duration) -> SendReport {
            self.cards.push((card.clone(), reply.map(|(target, author)| (target.to_owned(), author.to_owned()))));
            self.send_text(peer, "", timer, timeout)
        }
        fn send_file(&mut self, peer: &str, file: &Upload, caption: &str, timer: Option<Disappearing>, timeout: Duration)
            -> Option<(SendReport, MediaStub)> {
            let media = MediaStub {
                kind: Some(file.kind),
                view_once: file.view_once,
                set: file.set.clone(),
                transport_payload: file.view_once.then(|| vec![0x0a, 0x00]).unwrap_or_default(),
                caption: (!caption.is_empty()).then(|| MessageText::plain(caption)),
                ..MediaStub::default()
            };
            Some((self.send_text(peer, caption, timer, timeout), media))
        }
        fn send_uploaded(&mut self, peer: &str, media: &MediaStub, timer: Option<Disappearing>, timeout: Duration)
            -> SendReport {
            let caption = media.caption.as_ref().map_or("", |c| c.text.as_str()).to_owned();
            self.send_text(peer, &caption, timer, timeout)
        }
        fn send_played(&mut self, peer: &str, key: &MessageKey, _timeout: Duration) -> SendReport {
            self.plays.push((peer.to_owned(), key.clone()));
            SendReport { message_id: "7000000000000000043".into(), outcome: self.outcome.clone() }
        }
        fn send_text(&mut self, peer: &str, text: &str, timer: Option<Disappearing>, _timeout: Duration) -> SendReport {
            self.timers.push(timer);
            self.calls.push((peer.to_owned(), text.len()));
            SendReport { message_id: "7000000000000000042".into(), outcome: self.outcome.clone() }
        }
        fn send_reply(&mut self, peer: &str, text: &str, target: &str, author: &str, timer: Option<Disappearing>,
            timeout: Duration) -> SendReport {
            self.replies.push((peer.into(),target.into(),author.into()));
            self.send_text(peer,text,timer,timeout)
        }
        fn send_mention(&mut self, peer: &str, text: &str, mentions: &[Mention], reply: Option<(&str, &str)>,
            timer: Option<Disappearing>, timeout: Duration) -> SendReport {
            self.mentions.push((peer.into(), mentions.to_vec(), reply.map(|(target, author)| (target.into(), author.into()))));
            self.send_text(peer,text,timer,timeout)
        }
        fn send_location(&mut self, peer: &str, point: Point, timer: Option<Disappearing>, _timeout: Duration)
            -> SendReport {
            self.places.push((peer.to_owned(), point));
            self.timers.push(timer);
            SendReport { message_id: "7000000000000000046".into(), outcome: self.outcome.clone() }
        }
        fn send_note_reply(&mut self, peer: &str, text: &str, note: &NoteReply, timer: Option<Disappearing>, timeout: Duration)
            -> SendReport {
            self.notes.push((peer.to_owned(), text.to_owned(), note.quoted.clone(), note.ends_ms));
            self.send_text(peer, "", timer, timeout)
        }
        fn send_bump(&mut self, peer: &str, key: &MessageKey, timer: Option<Disappearing>, _timeout: Duration) -> SendReport {
            self.bumps.push((peer.to_owned(), key.clone()));
            self.timers.push(timer);
            SendReport { message_id: "7000000000000000047".into(), outcome: self.outcome.clone() }
        }
        fn send_reaction(&mut self, peer: &str, reaction: &Reaction, _timeout: Duration) -> SendReport {
            self.reactions.push((peer.to_owned(), reaction.clone()));
            SendReport { message_id: "7000000000000000043".into(), outcome: self.outcome.clone() }
        }
        fn send_edit(&mut self, peer: &str, edit: &Edit, _timeout: Duration) -> SendReport {
            self.edits.push((peer.to_owned(), edit.clone()));
            SendReport { message_id: "7000000000000000044".into(), outcome: self.outcome.clone() }
        }
        fn send_unsend(&mut self, peer: &str, revoke: &Revoke, _timeout: Duration) -> SendReport {
            self.unsends.push((peer.to_owned(), revoke.clone()));
            SendReport { message_id: "7000000000000000045".into(), outcome: self.outcome.clone() }
        }
        fn send_timer(&mut self, peer: &str, seconds: u32, _timeout: Duration) -> SendReport {
            self.timer_changes.push((peer.to_owned(), seconds));
            SendReport { message_id: "7000000000000000047".into(), outcome: self.outcome.clone() }
        }
        fn send_sync(&mut self, action: &SyncAction, _timeout: Duration) -> SendReport {
            self.syncs.push(action.clone());
            SendReport { message_id: "7000000000000000048".into(), outcome: self.outcome.clone() }
        }
        fn last_send_detail(&self) -> &[String] { &self.detail }
    }

    const PEER: &str = "100000000000002";
    const THREAD: &str = "1234567890123456";

    #[test]
    fn a_ringing_call_is_attached_to_its_callers_chat_and_forgotten_when_it_ends() {
        let dir = std::env::temp_dir().join(format!("messenger-e2ee-call-thread-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = inbox_for_sends(&dir);
        let caller: u64 = PEER.parse().unwrap();
        let mut status = E2eeStatus::new();
        status.phase = E2eePhase::Online;
        let mut incoming = Incoming::default();
        let call = |token,offer,answered| ClientEvent::Call {token,offer,video:false,timestamp:200,caller,answered};
        absorb(&mut status,call(9,true,false),200_000,&mut incoming);
        status.resolve_call_thread(&store,&ACCOUNT.to_string());
        let value = status.to_value();
        assert_eq!(value["call_thread"],THREAD);
        assert_eq!(value["call_token"],"9");
        // A repeated offer keeps the ringing call as it is.
        absorb(&mut status,call(9,true,false),200_000,&mut incoming);
        assert_eq!(status.to_value()["call_thread"],THREAD);
        // A stranger is not attached to any chat.
        let stranger = ClientEvent::Call {token:10,offer:true,video:false,timestamp:200,caller:42,answered:false};
        absorb(&mut status,stranger,200_000,&mut incoming);
        status.resolve_call_thread(&store,&ACCOUNT.to_string());
        assert!(status.to_value().get("call_thread").is_none());
        absorb(&mut status,call(10,false,true),200_000,&mut incoming);
        let ended = status.to_value();
        assert!(ended.get("call_until_ms").is_none() && ended.get("call_thread").is_none());
        assert_eq!((ended["last_call_token"].as_str(),ended["last_call_answered"].as_bool()),(Some("a"),Some(true)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_call_in_an_encrypted_chat_rings_until_it_is_over_and_leaves_a_line() {
        let dir = scratch("call-notice");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let mut status = E2eeStatus::new();
        status.phase = E2eePhase::Online;
        let mut incoming = Incoming::default();
        let notice = |token: u64, id: &str, from_me: bool, state, timestamp| ClientEvent::CallNotice(Box::new(CallNotice {
            token, id: id.into(), chat: PEER.into(), group: false, actor: if from_me { ACCOUNT.to_string() } else { PEER.into() }, from_me,
            video: false, state, seconds: 33, timestamp }));
        // Our own call rings nowhere, nor does one that began too long ago.
        absorb(&mut status, notice(8, "a", true, CallState::Started, 200), 200_000, &mut incoming);
        absorb(&mut status, notice(8, "b", false, CallState::Started, 100), 200_000, &mut incoming);
        assert!(status.call.is_none() && incoming.is_empty());
        absorb(&mut status, notice(9, "c", false, CallState::Started, 200), 200_000, &mut incoming);
        status.resolve_call_thread(&store, &account);
        let value = status.to_value();
        assert_eq!((value["call_thread"].as_str(), value["call_until_ms"].as_u64()),
            (Some(THREAD), Some(260_000)));
        // Nobody answered.
        absorb(&mut status, notice(9, "d", false, CallState::Missed, 233), 233_000, &mut incoming);
        let value = status.to_value();
        assert!(value.get("call_until_ms").is_none());
        assert_eq!((value["last_call_token"].as_str(), value["last_call_answered"].as_bool()), (Some("9"), Some(false)));
        // One answered here is not missed, though it may not have connected.
        absorb(&mut status, notice(10, "e", false, CallState::Started, 240), 240_000, &mut incoming);
        status.join_call(10, 245_000);
        let value = status.to_value();
        assert!(value.get("call_until_ms").is_none() && value["last_call_answered"] == true);
        absorb(&mut status, notice(10, "e", false, CallState::Started, 240), 246_000, &mut incoming);
        assert!(status.call.is_none(), "an answered call never rings again");
        assert!(status.to_value().get("call_over").is_none());
        absorb(&mut status, notice(10, "f", false, CallState::Missed, 273), 273_000, &mut incoming);
        let value = status.to_value();
        assert_eq!((value["last_call_answered"].as_bool(), value["call_over"].as_str()), (Some(true), Some("a")));
        // Answered too late: the other side had just given up.
        status.join_call(9, 274_000);
        assert_eq!(status.to_value()["call_over"], "9");
        let calls = std::mem::take(&mut incoming.calls);
        assert_eq!(crate::e2ee_call_lines::save(&mut store, &account, &calls).unwrap(), 2);
        assert_eq!(crate::e2ee_call_lines::save(&mut store, &account, &calls).unwrap(), 0, "once");
        let page = messenger_core::sqlite::inbox::InboxReader::default().conversation_page(&dir.join("inbox.sqlite"), &account,
            messenger_core::sqlite::inbox::PageRequest::History(THREAD), None, 10).unwrap();
        let lines: Vec<(&str, &str)> = page.page.received.messages.iter().filter(|m| m.id.starts_with("call:")).map(|m| (m.id.as_str(), m.body.as_str())).collect();
        assert_eq!(lines, [("call:f", "Missed audio call"), ("call:d", "Missed audio call")]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_groups_call_rings_as_those_of_encrypted_chats_do() {
        let mut status = E2eeStatus::new();
        // Encrypted chats have no connection yet, and need none for it.
        status.phase = E2eePhase::Connecting;
        status.group_rings(9, "900".into(), true, 200_000);
        let value = status.to_value();
        assert_eq!((value["call_token"].as_str(), value["call_thread"].as_str(), value["video_call"].as_bool(), value["call_until_ms"].as_u64()),
            (Some("9"), Some("900"), Some(true), Some(260_000)));
        status.group_rings(9, "900".into(), true, 205_000);
        assert_eq!(status.to_value()["call_until_ms"], 265_000);
        status.end_call(9, false, 210_000);
        let value = status.to_value();
        assert!(value.get("call_token").is_none() && value["last_call_answered"] == false);
        // Answered here: it is over there too, and was not missed.
        status.group_rings(10, "900".into(), false, 220_000);
        status.join_call(10, 221_000);
        status.end_call(10, true, 221_100);
        let value = status.to_value();
        assert!(value.get("call_token").is_none() && value["last_call_token"] == "a" && value["last_call_answered"] == true);
        // Someone calls while it rings: the newer call is told of, though it rings for less long.
        status.phase = E2eePhase::Online;
        status.group_rings(11, "900".into(), false, 230_000);
        absorb(&mut status, ClientEvent::Call { token: 12, offer: true, video: false, timestamp: 235, caller: 42, answered: false }, 235_000, &mut Incoming::default());
        assert_eq!(status.to_value()["call_token"], "c");
    }

    #[test]
    fn a_restricted_persons_call_neither_rings_nor_counts_as_missed() {
        let dir = scratch("restricted-call");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let caller: u64 = PEER.parse().unwrap();
        let call = |token,offer,caller| ClientEvent::Call {token,offer,video:false,timestamp:200,caller,answered:false};
        let hear = |store:&InboxStore, events:Vec<ClientEvent>| {
            let mut events = events;
            quiet_restricted_calls(store,&account,&mut events);
            let mut status = E2eeStatus::new();
            status.phase = E2eePhase::Online;
            let mut incoming = Incoming::default();
            for event in events { absorb(&mut status,event,200_000,&mut incoming); }
            status.to_value()
        };
        assert!(store.set_restricted(&account,PEER,true).unwrap());
        for events in [vec![call(9,true,caller)], vec![call(9,true,caller), call(9,false,caller)]] {
            let value = hear(&store,events);
            assert!(value.get("call_until_ms").is_none() && value.get("last_call_token").is_none());
        }
        // Anyone else rings as before.
        assert_eq!(hear(&store,vec![call(10,true,42)])["call_token"],"a");
        assert!(store.set_restricted(&account,PEER,false).unwrap());
        assert_eq!(hear(&store,vec![call(9,true,caller)])["call_token"],"9");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Folds synthetic messages into the inbox as one pump would.
    fn pump(store: &mut InboxStore, sequence: &mut u64, messages: Vec<IncomingMessage>) -> Saved {
        let mut status = E2eeStatus::new();
        let mut out = Incoming::default();
        for message in messages {
            absorb(&mut status, ClientEvent::Message(Box::new(message)), now_ms(), &mut out);
        }
        save_incoming(store, &ACCOUNT.to_string(), sequence, out).unwrap()
    }

    /// A message from the peer of [`inbox_for_sends`], `age` seconds old, stating a setting.
    fn stating(id: &str, content: Content, age: u64, setting: Option<(u32, Option<i64>, u32)>) -> IncomingMessage {
        let mut message = incoming(Some(THREAD), content);
        message.sender = Jid::messenger(PEER, 3);
        message.message_id = id.into();
        message.timestamp = Some(now_ms() / 1000 - age);
        message.ephemeral = setting.map(|(expiration_secs, setting_timestamp, kind)| {
            messenger_protocol::e2ee_message::EphemeralSetting { expiration_secs, setting_timestamp, reset: None, kind }
        });
        message
    }

    #[test]
    fn a_senders_timer_is_saved_with_its_message_and_an_expired_one_is_never_stored() {
        let dir = scratch("timers");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let photo = || Content::Media(media(Some(MediaKind::Image)));
        // Built once: a redelivery carries the time it had the first time.
        let delivered = [
            stating("timed", text("synthetic timed"), 0, Some((3600, None, 3))),
            stating("late", text("synthetic late"), 7200, Some((60, None, 0))),
            stating("late-photo", photo(), 7200, Some((60, None, 2))),
            stating("once", photo(), 0, Some((0, None, 1))),
            stating("plain", text("synthetic plain"), 7200, None),
        ];
        let arrivals = || delivered.to_vec();
        let before = now_ms();
        let saved = pump(&mut store, &mut sequence, arrivals());
        assert_eq!(saved.inserted, 2);
        // An expired attachment is not `Applied`, so no descriptor is written for it.
        assert_eq!(saved.outcomes.iter().filter(|o| **o == ChangeOutcome::Applied).count(), 1);
        for id in ["late", "late-photo"] {
            assert!(store.message_even_if_due(id).unwrap().is_none(), "{id}");
        }
        for id in ["timed", "once", "plain"] {
            assert!(store.message(id).unwrap().is_some(), "{id}");
        }
        // The one running clock; "seen once" waits to be read.
        let next = store.next_expiry().unwrap().unwrap();
        assert!(next > before + 3_590_000 && next <= now_ms() + 3_600_000);
        assert_eq!(store.expired_files().unwrap().len(), 2);
        assert_eq!(store.seen_here(&account, THREAD, "once", now_ms()).unwrap(), 1);

        // Delivered again: nothing returns and no clock restarts.
        assert_eq!(pump(&mut store, &mut sequence, arrivals()).inserted, 0);
        assert!(store.message_even_if_due("late").unwrap().is_none());
        assert_eq!(store.sweep_expired(&account, next).unwrap(), 2);
        assert_eq!(pump(&mut store, &mut sequence, arrivals()).inserted, 0);
        for id in ["timed", "once", "late", "late-photo"] {
            assert!(store.message_even_if_due(id).unwrap().is_none(), "{id}");
        }
        assert!(store.message("plain").unwrap().is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_line_for_an_unread_type_is_saved_once_keeps_its_timer_and_is_unsent_like_any_message() {
        let dir = scratch("unshown");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let location = || Content::Unshown(Unshown::Location);
        let delivered = [
            stating("where", location(), 20, None),
            stating("once", Content::Unshown(Unshown::ViewOnce), 10, Some((0, None, 1))),
            stating("late", Content::Unshown(Unshown::Poll), 7200, Some((60, None, 2))),
        ];
        let saved = pump(&mut store, &mut sequence, delivered.to_vec());
        assert_eq!(saved.outcomes.iter().filter(|o| **o == ChangeOutcome::Applied).count(), 2);
        assert_eq!(store.message_detail("where").unwrap().kind, MessageKind::Location);
        assert_eq!(store.message("where").unwrap().unwrap().body, "");
        assert!(store.message_even_if_due("late").unwrap().is_none(), "a timer that ran out stores nothing");
        // "Seen once" starts its clock when it is read, as a photo does.
        assert_eq!(store.next_expiry().unwrap(), None);
        assert_eq!(store.seen_here(&account, THREAD, "once", now_ms()).unwrap(), 1);
        assert!(store.next_expiry().unwrap().is_some());

        // Delivered again: one row each, and nothing to tell anyone.
        let again = pump(&mut store, &mut sequence, delivered.to_vec());
        assert!(again.outcomes.iter().all(|o| *o == ChangeOutcome::Unchanged), "{:?}", again.outcomes);
        assert_eq!(store.history_page(&account, THREAD, None, 10).unwrap().messages.len(), 2);

        let revoke = stating("where", Content::Revoke(Revoke { key: target("where") }), 0, None);
        pump(&mut store, &mut sequence, vec![revoke]);
        assert!(store.message_detail("where").unwrap().unsent);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_like_a_bump_a_picture_and_a_screenshot_are_each_stored() {
        use messenger_core::sqlite::inbox::{InboxReader, PageRequest};
        let dir = scratch("armadillo-kinds");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let delivered = [
            stating("like", Content::Text(messenger_protocol::e2ee_message::common::MessageText::plain("\u{1f44d}")), 40, None),
            stating("bump", Content::Bump(target("like")), 30, None),
            stating("picture", Content::Media(media(Some(MediaKind::Image))), 20, None),
            stating("shot", Content::Screenshot { recording: false }, 10, None),
        ];
        let saved = pump(&mut store, &mut sequence, delivered.to_vec());
        assert!(saved.lined && !saved.unlined);
        assert_eq!(store.message("like").unwrap().unwrap().body, "\u{1f44d}");
        assert_eq!(store.message_detail("picture").unwrap().kind, MessageKind::Image);
        let bump = store.message_detail("bump").unwrap();
        assert_eq!(bump.kind, MessageKind::Bumped);
        assert_eq!(bump.reply.map(|reply| (reply.message_id, reply.excerpt)), Some(("like".into(), "\u{1f44d}".into())));
        assert!(store.message("shot").unwrap().is_none(), "a screenshot is no message");
        let page = InboxReader::default()
            .conversation_page(&dir.join("inbox.sqlite"), &account, PageRequest::History(THREAD), None, 10).unwrap();
        let line = page.page.received.messages.iter().find(|m| m.id == "shot").unwrap();
        assert!(page.details["shot"].event);
        assert!(line.body.ends_with("took a screenshot.") || line.body == "A screenshot was taken.");
        // Delivered again: nothing new.
        assert!(!pump(&mut store, &mut sequence, delivered.to_vec()).lined);
        // As it comes in a chat with one person: under their ID, until it is moved into the chat.
        let mut shot = stating("direct", Content::Screenshot { recording: false }, 5, None);
        shot.thread_key = Some(PEER.into());
        assert!(pump(&mut store, &mut sequence, vec![shot]).lined);
        store.adopt_orphan_messages(&account).unwrap();
        let page = InboxReader::default()
            .conversation_page(&dir.join("inbox.sqlite"), &account, PageRequest::History(THREAD), None, 10).unwrap();
        assert!(page.page.received.messages.iter().any(|m| m.id == "direct"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_place_or_poll_is_saved_with_the_row_that_says_one_came() {
        use messenger_protocol::e2ee_message::{Place, PollText};
        let dir = scratch("readable");
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let place = |live, typed: Option<&str>| Content::Place(Place { latitude_e7: 515_000_000, longitude_e7: -1_250_000,
            name: "Sample park".into(), address: "1 Sample Road".into(), live, typed: typed.map(Into::into) });
        let poll = Content::Poll(PollText { question: "Which day?".into(), options: vec!["Friday".into()], seal: None });
        let delivered = [
            stating("where", place(false, Some("sample words")), 30, None),
            stating("live", place(true, None), 20, None),
            stating("vote", poll, 10, None),
            stating("late", place(false, None), 7200, Some((60, None, 2))),
        ];
        pump(&mut store, &mut sequence, delivered.to_vec());
        let detail = |store: &InboxStore, id| store.message_detail(id).unwrap();
        assert_eq!((detail(&store, "where").kind, store.message("where").unwrap().unwrap().body.as_str()),
            (MessageKind::Location, "sample words"));
        let saved = detail(&store, "where").place.unwrap();
        assert_eq!((saved.latitude_e7, saved.longitude_e7, saved.name.as_str(), saved.live),
            (515_000_000, -1_250_000, "Sample park", false));
        assert_eq!(detail(&store, "live").kind, MessageKind::LiveLocation);
        assert!(detail(&store, "live").place.unwrap().live);
        assert_eq!(detail(&store, "vote").poll_text.unwrap().options, ["Friday"]);
        assert!(store.message_even_if_due("late").unwrap().is_none());

        let revoke = |id: &'static str| stating(id, Content::Revoke(Revoke { key: target(id) }), 0, None);
        pump(&mut store, &mut sequence, vec![revoke("where"), revoke("vote")]);
        assert_eq!((detail(&store, "where").place, detail(&store, "vote").poll_text), (None, None));
        // Delivered again after the unsend: still nothing.
        pump(&mut store, &mut sequence, delivered.to_vec());
        assert_eq!((detail(&store, "where").place, detail(&store, "vote").poll_text), (None, None));
        let _ = std::fs::remove_dir_all(dir);
    }

    const ROOM_ID: &str = "2234567890123456";
    const VOTER: &str = "100000000000002";
    const MAKER: &str = "100000000000003";

    fn in_room(id: &str, sender: &str, content: Content) -> IncomingMessage {
        let mut message = incoming(Some(ROOM_ID), content);
        message.sender = Jid::messenger(sender, 3);
        message.message_id = id.into();
        message.is_group = true;
        message.timestamp = Some(now_ms() / 1000);
        message
    }

    fn keyed_poll(id: &str, sender: &str, key: u8) -> IncomingMessage {
        use messenger_protocol::e2ee_message::{PollSeal, PollText};
        let options = vec!["Friday".to_owned(), "Sunday".to_owned()];
        in_room(id, sender, Content::Poll(PollText { question: "Which day?".into(), options: options.clone(),
            seal: Some(PollSeal { key: vec![key; 32], names: options }) }))
    }

    /// A vote as another client would seal it: `voter` in the derivation, `sender` on the wire.
    fn sealed_vote(id: &str, sender: &str, voter: &str, poll: &str, chosen: &[&str], at: u64) -> IncomingMessage {
        use aes_gcm::{Aes256Gcm, Nonce, aead::{Aead, KeyInit, Payload}};
        use messenger_e2ee::poll_vote::{VoteBinding, option_id};
        use messenger_protocol::e2ee_message::{PollVote, wire::Writer};
        let mut plain = Writer::new();
        for name in chosen {
            plain.bytes(1, &option_id(name));
        }
        plain.uint64(2, at);
        let binding = VoteBinding { poll_id: poll, author: MAKER, voter, vote_id: id };
        let aad = binding.additional_data();
        let payload = Aes256Gcm::new_from_slice(&binding.key(&[9; 32])[..]).unwrap()
            .encrypt(Nonce::from_slice(&[5; 12]), Payload { msg: &plain.finish(), aad: &aad }).unwrap();
        let target = MessageKey { remote_jid: Some(format!("{ROOM_ID}@g.us")), id: Some(poll.into()), ..Default::default() };
        in_room(id, sender, Content::PollVote(PollVote { poll: target, payload, iv: [5; 12] }))
    }

    /// Saves a batch and counts its votes, as the connection loop does.
    fn count(shared: &Shared, store: &mut InboxStore, sequence: &mut u64, messages: Vec<IncomingMessage>) -> bool {
        let saved = pump(store, sequence, messages);
        e2ee_poll_votes::count(shared, store, &ACCOUNT.to_string(), &saved.polls, &saved.votes, &saved.changes,
            &saved.outcomes)
    }

    fn votes_of(store: &InboxStore, id: &str) -> Option<Vec<(String, usize, Vec<String>)>> {
        store.message_detail(id).unwrap().poll_votes.map(|poll| poll.options.into_iter()
            .map(|option| (option.text, option.votes, option.voters)).collect())
    }

    #[test]
    fn a_group_poll_counts_the_votes_that_open_and_only_those() {
        use messenger_core::sqlite::inbox::{ContactName, ParticipantChange, ThreadMeta};
        let dir = scratch("votes");
        let account = ACCOUNT.to_string();
        let path = dir.join("inbox.sqlite");
        let mut store = inbox_for_sends(&dir);
        store.upsert_threads(&account, &[ThreadMeta { thread_id: ROOM_ID.into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        store.upsert_contacts(&account, &[ContactName { contact_id: VOTER.into(), name: Some("Ada".into()) }]).unwrap();
        store.apply_participants(&account, &[&account, VOTER, MAKER].map(|id| ParticipantChange::Add {
            thread_id: ROOM_ID.into(), contact_id: id.to_string() })).unwrap();
        let shared = Shared::new(false);
        let keys = EncryptedFileStore::new(&dir, &account, &[7; 32]).unwrap();
        *lock(&shared.e2ee.store) = Some(keys.clone());
        shared.inbox.set((path.clone(), account.clone())).unwrap();
        let mut sequence = 0;
        let friday = |votes: usize, names: &[&str]| Some(vec![
            ("Friday".to_owned(), votes, names.iter().map(|name| name.to_string()).collect()),
            ("Sunday".to_owned(), 0, vec![])]);

        // A vote before its poll waits, and counts when the poll comes.
        let early = sealed_vote("v1", VOTER, VOTER, "poll", &["Friday"], 1_000);
        assert!(!count(&shared, &mut store, &mut sequence, vec![early.clone()]));
        assert!(store.message("v1").unwrap().is_none());
        let poll = keyed_poll("poll", MAKER, 9);
        assert!(count(&shared, &mut store, &mut sequence, vec![poll.clone()]));
        assert_eq!(votes_of(&store, "poll"), friday(1, &["Ada"]));
        // The key is in a sealed file named for the message, and nowhere in the clear.
        let kept = keys.media("poll").read().unwrap().unwrap();
        assert_eq!(&kept[2..34], [9; 32]);
        for file in [path.clone(), keys.media("poll").path().to_owned()] {
            assert!(!std::fs::read(file).unwrap().windows(32).any(|w| w == [9; 32]));
        }
        // Delivered again with another key, the message is not stored again and its key stays.
        let mut again = poll.clone();
        let Content::Poll(text) = &mut again.content else { panic!() };
        text.seal.as_mut().unwrap().key = vec![1; 32];
        assert!(!count(&shared, &mut store, &mut sequence, vec![again]));
        assert_eq!(&keys.media("poll").read().unwrap().unwrap()[2..34], [9; 32]);

        // Each of these is dropped, and the poll stays as it was.
        let another_person = {
            let mut vote = sealed_vote("d1", VOTER, VOTER, "poll", &["Sunday"], 2_000);
            let Content::PollVote(inner) = &mut vote.content else { panic!() };
            inner.poll.remote_jid = Some(format!("{MAKER}@msgr"));
            vote
        };
        let another_group = {
            let mut vote = sealed_vote("d2", VOTER, VOTER, "poll", &["Sunday"], 2_000);
            let Content::PollVote(inner) = &mut vote.content else { panic!() };
            inner.poll.remote_jid = Some("999@g.us".into());
            vote
        };
        let outside_a_group = {
            let mut vote = sealed_vote("d3", VOTER, VOTER, "poll", &["Sunday"], 2_000);
            vote.is_group = false;
            vote
        };
        let damaged = {
            let mut vote = sealed_vote("d4", VOTER, VOTER, "poll", &["Sunday"], 2_000);
            let Content::PollVote(inner) = &mut vote.content else { panic!() };
            inner.payload[0] ^= 1;
            vote
        };
        for dropped in [another_person, another_group, outside_a_group, damaged,
            // Sealed as someone else than who sent it.
            sealed_vote("d5", VOTER, &account, "poll", &["Sunday"], 2_000),
            // One option the poll does not have spoils the whole vote.
            sealed_vote("d6", VOTER, VOTER, "poll", &["Sunday", "Monday"], 2_000)]
        {
            assert!(!count(&shared, &mut store, &mut sequence, vec![dropped]));
            assert_eq!(votes_of(&store, "poll"), friday(1, &["Ada"]));
        }

        // The key may name the voter instead. Our own other device votes like anyone.
        let mut own = sealed_vote("v2", &account, &account, "poll", &["Friday"], 1_500);
        let Content::PollVote(inner) = &mut own.content else { panic!() };
        inner.poll.remote_jid = Some(format!("{account}@msgr"));
        own.from_me = true;
        assert!(count(&shared, &mut store, &mut sequence, vec![own]));
        assert_eq!(votes_of(&store, "poll"), friday(2, &["You", "Ada"]));
        // By the vote's own time, not the order of arrival; an empty vote takes it back.
        assert!(count(&shared, &mut store, &mut sequence, vec![sealed_vote("v3", VOTER, VOTER, "poll", &[], 3_000)]));
        assert!(!count(&shared, &mut store, &mut sequence,
            vec![sealed_vote("v4", VOTER, VOTER, "poll", &["Sunday"], 2_500), early]));
        assert_eq!(votes_of(&store, "poll"), friday(1, &["You"]));

        // A poll that states no key, as those saved before, counts nothing.
        let mut old = keyed_poll("old", MAKER, 9);
        let Content::Poll(text) = &mut old.content else { panic!() };
        text.seal = None;
        assert!(!count(&shared, &mut store, &mut sequence, vec![old, sealed_vote("v5", VOTER, VOTER, "old", &["Friday"], 1)]));
        assert_eq!(votes_of(&store, "old"), None);
        assert!(store.message_detail("old").unwrap().poll_text.is_some());

        // Removing the poll takes its key and votes.
        assert!(web_connector::removals::remove_from_device(Some(&shared), &path, &account, ROOM_ID, "poll"));
        assert!(keys.media("poll").read().unwrap().is_none());
        assert_eq!(votes_of(&store, "poll"), None);
        assert!(!count(&shared, &mut store, &mut sequence,
            vec![poll, sealed_vote("v6", VOTER, VOTER, "poll", &["Friday"], 4_000)]));
        assert!(keys.media("poll").read().unwrap().is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_contact_card_is_saved_with_the_row_that_says_one_came() {
        use messenger_protocol::e2ee_message::Contact;
        let dir = scratch("contact");
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let card = Content::Contact(Contact { name: "Sample Person".into(), typed: Some("sample words".into()),
            details: vec![ContactDetail::Phone("5550100".into()), ContactDetail::Email("a@example.org".into())] });
        let delivered = vec![stating("who", card, 30, None)];
        pump(&mut store, &mut sequence, delivered.clone());
        assert_eq!((store.message_detail("who").unwrap().kind, store.message("who").unwrap().unwrap().body.as_str()),
            (MessageKind::Contact, "sample words"));
        let saved = store.message_detail("who").unwrap().contact.unwrap();
        assert_eq!((saved.name.as_str(), saved.details), ("Sample Person",
            vec![(false, "5550100".to_owned()), (true, "a@example.org".to_owned())]));
        pump(&mut store, &mut sequence, vec![stating("who", Content::Revoke(Revoke { key: target("who") }), 0, None)]);
        pump(&mut store, &mut sequence, delivered);
        assert_eq!(store.message_detail("who").unwrap().contact, None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_setting_change_is_kept_newest_first_and_ordinary_messages_leave_it_alone() {
        let dir = scratch("settings");
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let change = |id, secs, set| stating(id, Content::Unsupported("empty"), 0, Some((secs, set, 0)));
        let now = i64::try_from(now_ms() / 1000).unwrap();
        let lifetime = |store: &InboxStore| store.chat_timer(THREAD).unwrap().map(|t| t.lifetime_secs);

        // A chat that never states a setting has none, and nothing is scheduled.
        assert!(!pump(&mut store, &mut sequence, vec![stating("a", text("synthetic"), 0, None)]).retimed);
        assert_eq!((lifetime(&store), store.next_expiry().unwrap()), (None, None));

        assert!(pump(&mut store, &mut sequence, vec![change("s1", 86_400, Some(now - 100))]).retimed);
        assert_eq!(lifetime(&store), Some(86_400));
        assert!(!pump(&mut store, &mut sequence, vec![change("s0", 60, Some(now - 200))]).retimed);
        // Content that states nothing about the setting does not turn it off.
        pump(&mut store, &mut sequence, vec![stating("b", text("synthetic"), 0, Some((0, None, 0)))]);
        assert_eq!(lifetime(&store), Some(86_400));
        // A change with no body and no time of its own is ordered by when it was sent.
        assert!(pump(&mut store, &mut sequence, vec![change("s2", 0, None)]).retimed);
        assert_eq!(lifetime(&store), Some(0));
        let _ = std::fs::remove_dir_all(dir);
    }

    thread_local! {
        /// Makes [`send_setting`] fail on this thread.
        pub(super) static SETTING_UNREADABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    const SENT: &str = "7000000000000000042";

    fn upload(kind: MediaKind) -> Upload {
        Upload { kind, name: "synthetic.bin".into(), mime: "application/octet-stream".into(), bytes: Zeroizing::new(vec![1; 8]),
            width: 1, height: 1, thumbnail: Zeroizing::new(Vec::new()), gif: false, voice_note: kind == MediaKind::Audio, seconds: 0,
            view_once: false, set: None }
    }

    fn confirmed_now() -> SendOutcome {
        SendOutcome::Confirmed(Confirmation { server_time: Some(now_ms() / 1000), server_id: None, devices_stale: false })
    }

    /// A change of setting in the chat of `thread`, `age` seconds old, as the peer states it.
    fn setting_change(thread: &str, age: u64, secs: u32, kind: u32) -> IncomingMessage {
        let set_at = i64::try_from(now_ms() / 1000 - age).unwrap();
        let mut message = stating(&format!("set-{thread}-{age}"), Content::Unsupported("empty"), age, Some((secs, Some(set_at), kind)));
        message.thread_key = Some(thread.into());
        message
    }

    #[test]
    fn what_is_sent_into_a_chat_with_a_timer_states_it_and_our_copy_goes_with_it() {
        let account = ACCOUNT.to_string();
        let kinds = [None, Some(MediaKind::Image), Some(MediaKind::Video), Some(MediaKind::Audio), Some(MediaKind::Sticker),
            Some(MediaKind::Document)];
        // A text, a reply, and each sort of file. A forward and a share are these same two requests.
        for (case, kind) in kinds.into_iter().map(Some).chain([None]).enumerate() {
            let dir = scratch(&format!("timed-send-{case}"));
            let mut store = inbox_for_sends(&dir);
            let mut sequence = 0;
            let change = setting_change(THREAD, 500, 3600, 3);
            let stated = change.ephemeral.unwrap();
            pump(&mut store, &mut sequence, vec![change, stating("old", text("synthetic"), 0, None)]);
            assert_eq!(store.next_expiry().unwrap(), None);
            let action = match kind {
                Some(None) => SendAction::Text,
                Some(Some(kind)) => SendAction::File(upload(kind)),
                None => SendAction::Reply("old".into()),
            };
            let shared = Shared::new(true);
            let mut sender = Scripted::new(confirmed_now());
            let before = now_ms();
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
                &SendJob { action, ..job(1, THREAD, "synthetic mine") });
            assert_eq!(state, E2eeSend::Confirmed, "{case}");
            // The seconds, the setting's own time and the kind, as they arrived.
            assert_eq!(sender.timers, [Some(Disappearing { setting: stated, keep_ms: 3_600_000 })], "{case}");
            let deadline = store.next_expiry().unwrap().expect("our copy has a deadline");
            assert!(deadline >= before - 1000 + 3_600_000 && deadline <= now_ms() + 3_600_000, "{case}");
            assert!(store.message(SENT).unwrap().is_some(), "{case}");
            assert_eq!(store.sweep_expired(&account, deadline).unwrap(), 1, "{case}");
            assert!(store.message_even_if_due(SENT).unwrap().is_none(), "{case}");
            assert!(store.message("old").unwrap().is_some(), "{case}");
            // Its file and sealed descriptor are queued to be erased.
            assert!(store.expired_files().unwrap().iter().any(|(_, id)| id == SENT), "{case}");
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_chat_with_no_timer_or_an_off_one_states_nothing_and_keeps_our_copy() {
        let account = ACCOUNT.to_string();
        for (case, changes) in [vec![], vec![(200, 3600, 3), (100, 0, 3)]].into_iter().enumerate() {
            let dir = scratch(&format!("untimed-send-{case}"));
            let mut store = inbox_for_sends(&dir);
            let mut sequence = 0;
            for (age, secs, kind) in changes {
                pump(&mut store, &mut sequence, vec![setting_change(THREAD, age, secs, kind)]);
            }
            let mut sender = Scripted::new(confirmed_now());
            execute_send(&mut sender, &mut store, &Shared::new(true), &account, &mut sequence, &job(1, THREAD, "synthetic mine"));
            assert_eq!(sender.timers, [None]);
            assert!(store.message(SENT).unwrap().is_some());
            assert_eq!(store.next_expiry().unwrap(), None);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_setting_filed_under_the_person_or_a_group_is_the_one_stated() {
        let account = ACCOUNT.to_string();
        let dir = scratch("timed-send-routes");
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        // Saved under the peer's ID and not yet matched to the thread.
        let shared = Shared::new(true);
        pump(&mut store, &mut sequence, vec![setting_change(PEER, 500, 60, 1)]);
        assert_eq!(store.chat_timer(THREAD).unwrap(), None);
        let mut sender = Scripted::new(confirmed_now());
        execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(1, THREAD, "synthetic"));
        // "Seen once" counts from sending for our own copy, at most five minutes.
        assert_eq!(sender.timers[0].map(|t| (t.setting.expiration_secs, t.setting.kind, t.keep_ms)), Some((60, 1, 60_000)));
        // A group's setting, and not the one of another chat.
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
        const GROUP: &str = "2234567890123456";
        store.upsert_threads(&account, &[ThreadMeta { thread_id: GROUP.into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: GROUP.into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(&account), add(PEER)]).unwrap();
        pump(&mut store, &mut sequence, vec![setting_change(GROUP, 400, 86_400, 2)]);
        execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(2, GROUP, "synthetic"));
        assert_eq!(sender.timers[1].map(|t| (t.setting.expiration_secs, t.setting.kind)), Some((86_400, 2)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unreadable_setting_sends_nothing() {
        let account = ACCOUNT.to_string();
        let dir = scratch("unreadable-setting");
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let shared = Shared::new(true);
        let mut sender = Scripted::new(confirmed_now());
        SETTING_UNREADABLE.set(true);
        let file = SendAction::File(upload(MediaKind::Image));
        for (request, action) in [SendAction::Text, file].into_iter().enumerate() {
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
                &SendJob { action, ..job(request as u64, THREAD, "") });
            assert_eq!(state, E2eeSend::not_sent(INBOX_UNAVAILABLE));
        }
        SETTING_UNREADABLE.set(false);
        assert!(sender.calls.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_unknown_outcome_saves_no_row_and_a_copy_past_its_deadline_is_never_stored() {
        let account = ACCOUNT.to_string();
        let dir = scratch("timed-unknown");
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        pump(&mut store, &mut sequence, vec![setting_change(THREAD, 500, 60, 3)]);
        let shared = Shared::new(true);
        let mut unknown = Scripted::new(SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut));
        let state = execute_send(&mut unknown, &mut store, &shared, &account, &mut sequence, &job(1, THREAD, "synthetic"));
        assert_eq!(state, E2eeSend::from_outcome(&unknown.outcome));
        assert_eq!(unknown.calls.len(), 1);
        assert_eq!((store.message_even_if_due(SENT).unwrap(), store.next_expiry().unwrap()), (None, None));
        // Confirmed, but the server took it longer ago than it lasts.
        let mut late = Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: Some(now_ms() / 1000 - 120),
            server_id: None, devices_stale: false }));
        let state = execute_send(&mut late, &mut store, &shared, &account, &mut sequence, &job(2, THREAD, "synthetic"));
        assert_eq!(state, E2eeSend::Confirmed);
        assert!(store.message_even_if_due(SENT).unwrap().is_none());
        assert_eq!(store.expired_files().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A descriptor with a preview picture inside, which ordinary attachments show without a request.
    fn pictured_descriptor() -> Vec<u8> {
        use messenger_protocol::e2ee_message::wire::Writer;
        // SOI, SOF0 (30 high, 40 wide, one component), EOI.
        let jpeg = [0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x1e, 0x00, 0x28, 0x01, 0x01, 0x11, 0x00, 0xff, 0xd9];
        let wrap = |field: u32, body: &[u8]| {
            let mut out = Writer::new();
            out.bytes(field, body);
            out.finish()
        };
        wrap(1, &wrap(1, &wrap(2, &wrap(3, &wrap(1, &jpeg)))))
    }

    fn once(id: &str, replay: bool) -> IncomingMessage {
        let media = MediaStub { view_once: true, transport_version: Some(1), transport_payload: pictured_descriptor(),
            ..media(Some(MediaKind::Image)) };
        let mut message = incoming(Some(PEER), Content::ViewOnce { media, replay });
        message.sender = Jid::messenger(PEER, 3);
        message.message_id = id.into();
        message
    }

    /// What the pump does with a batch: saved, the descriptor of each new row kept, then adopted.
    fn deliver(shared: &Shared, store: &mut InboxStore, message: IncomingMessage) -> Saved {
        let descriptor = descriptor_of(&message);
        let saved = pump(store, &mut 0, vec![message]);
        for (change, outcome) in saved.changes.iter().zip(&saved.outcomes) {
            if let (InboxChange::Attachment { message, .. }, ChangeOutcome::Applied, Some(data)) = (change, outcome, &descriptor) {
                shared.save_descriptor(store, &message.id, data).unwrap();
            }
        }
        adopt(store, &ACCOUNT.to_string()).unwrap();
        saved
    }

    fn viewer(dir: &std::path::Path) -> (Shared, InboxStore) {
        let shared = Shared::new(true);
        *lock(&shared.e2ee.store) = Some(EncryptedFileStore::new(dir, &ACCOUNT.to_string(), &[7; 32]).unwrap());
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        (shared, inbox_for_sends(dir))
    }

    fn kept(shared: &Shared, id: &str) -> bool {
        let file = shared.descriptor(id).unwrap();
        file.read().unwrap().is_some() || file.path().exists()
    }

    fn queued(shared: &Shared) -> Vec<SendJob> {
        lock(&shared.e2ee.commands).drain(..).map(|command| match command {
            Command::SendText(job) => job,
            _ => panic!("only sends are expected"),
        }).collect()
    }

    #[test]
    fn a_view_once_under_the_persons_id_is_opened_once_and_nothing_of_it_is_left() {
        let dir = scratch("view-once");
        let account = ACCOUNT.to_string();
        let (shared, mut store) = viewer(&dir);
        deliver(&shared, &mut store, once("v1", false));
        assert_eq!(store.message("v1").unwrap().unwrap().thread_id, THREAD);
        assert_eq!(store.message_detail("v1").unwrap().kind, MessageKind::OncePhoto);
        // Nothing that reads descriptors can use it: no preview, size or ordinary download.
        assert!(media::thumbnail(&pictured_descriptor()).is_some());
        assert!(shared.thumbnail("v1").is_none() && shared.media_size("v1").is_none());
        assert!(resolve_media(&shared, &store, THREAD, "v1").is_none());
        let (kind, payload) = resolve_once(&shared, &store, &account, THREAD, "v1").unwrap();
        assert_eq!((kind, payload.as_slice()), (MediaKind::Image, pictured_descriptor().as_slice()));

        // A download that fails uses nothing up and tells nobody.
        let failed = std::thread::scope(|scope| {
            let fetch = scope.spawn(|| shared.fetch_view_once(THREAD.into(), "v1".into(), |_, _, _| Some(())));
            let command = loop {
                if let Some(command) = lock(&shared.e2ee.commands).pop_front() { break command; }
                std::thread::yield_now();
            };
            assert!(matches!(command, Command::Download { once: true, .. }));
            drop(command);
            fetch.join().unwrap()
        });
        assert!(failed.is_none() && kept(&shared, "v1") && queued(&shared).is_empty());

        // With sending off it is neither fetched nor opened.
        shared.set_sending_allowed(false);
        assert!(shared.fetch_view_once(THREAD.into(), "v1".into(), |_, _, _| Some(())).is_none());
        assert!(!shared.open_view_once(&mut store, &account, THREAD, "v1"));
        assert!(queued(&shared).is_empty() && kept(&shared, "v1"));
        shared.set_sending_allowed(true);
        // Nor where the notice cannot be queued.
        lock(&shared.status).e2ee.phase = E2eePhase::Connecting;
        assert!(!shared.open_view_once(&mut store, &account, THREAD, "v1"));
        assert_eq!(store.message_detail("v1").unwrap().kind, MessageKind::OncePhoto);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;

        assert!(shared.open_view_once(&mut store, &account, THREAD, "v1"));
        assert_eq!(store.message_detail("v1").unwrap().kind, MessageKind::ViewedPhoto);
        assert!(!kept(&shared, "v1") && resolve_once(&shared, &store, &account, THREAD, "v1").is_none());
        let database = std::fs::read(dir.join("inbox.sqlite")).unwrap();
        assert!(!database.windows(8).any(|bytes| pictured_descriptor().windows(8).any(|part| part == bytes)));
        let jobs = queued(&shared);
        assert_eq!(jobs.len(), 1);
        let mut sender = Scripted::new(confirmed_now());
        assert!(matches!(execute_send(&mut sender, &mut store, &shared, &account, &mut 0, &jobs[0]), E2eeSend::Confirmed));
        let (peer, key) = &sender.plays[0];
        assert_eq!((peer.as_str(), key.from_me, key.id.as_deref(), key.participant.as_deref()),
            (PEER, Some(false), Some("v1"), None));

        // Never again: not by another tap, nor by the message arriving a second time.
        assert!(!shared.open_view_once(&mut store, &account, THREAD, "v1"));
        deliver(&shared, &mut store, once("v1", false));
        assert!(!kept(&shared, "v1") && queued(&shared).is_empty());
        assert_eq!(store.message_detail("v1").unwrap().kind, MessageKind::ViewedPhoto);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_replay_opens_twice_and_an_unsent_one_loses_its_keys() {
        let dir = scratch("view-replay");
        let account = ACCOUNT.to_string();
        let (shared, mut store) = viewer(&dir);
        deliver(&shared, &mut store, once("v2", true));
        assert_eq!(store.message_detail("v2").unwrap().kind, MessageKind::ReplayPhoto);
        assert!(shared.open_view_once(&mut store, &account, THREAD, "v2") && kept(&shared, "v2"));
        assert_eq!(store.message_detail("v2").unwrap().kind, MessageKind::OncePhoto);
        assert!(shared.open_view_once(&mut store, &account, THREAD, "v2") && !kept(&shared, "v2"));
        assert!(!shared.open_view_once(&mut store, &account, THREAD, "v2"));
        assert_eq!(queued(&shared).len(), 2);

        deliver(&shared, &mut store, once("v3", false));
        confirmed_change(&shared, &mut store, &account,
            InboxChange::Unsend { message_id: "v3".into(), sender_id: PEER.into() });
        assert!(!kept(&shared, "v3") && !shared.open_view_once(&mut store, &account, THREAD, "v3"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn our_own_view_once_is_not_kept_and_reads_viewed_once_the_other_opens_it() {
        let dir = scratch("view-own");
        let account = ACCOUNT.to_string();
        let (shared, mut store) = viewer(&dir);
        // Echoed from another of our devices: a line, whatever it allows.
        let mut echo = once("echo", true);
        echo.from_me = true;
        echo.sender = Jid::messenger(&account, 2);
        assert!(descriptor_of(&echo).is_none());
        deliver(&shared, &mut store, echo);
        assert_eq!(store.message_detail("echo").unwrap().kind, MessageKind::OncePhoto);
        assert!(!shared.open_view_once(&mut store, &account, THREAD, "echo") && queued(&shared).is_empty());

        // Sent here. A caption and anything but a picture or video are refused.
        let file = |kind| Upload { view_once: true, ..upload(kind) };
        assert!(shared.enqueue(THREAD, "words", Some(file(MediaKind::Image)), false).is_none());
        assert!(shared.enqueue(THREAD, "", Some(file(MediaKind::Document)), false).is_none());
        assert!(shared.enqueue(THREAD, "", Some(file(MediaKind::Image)), false).is_some());
        let mut sender = Scripted::new(confirmed_now());
        for job in queued(&shared) {
            execute_send(&mut sender, &mut store, &shared, &account, &mut 0, &job);
        }
        assert_eq!(store.message_detail(SENT).unwrap().kind, MessageKind::OncePhoto);
        assert!(!kept(&shared, SENT) && !shared.open_view_once(&mut store, &account, THREAD, SENT));

        // The other person's notice comes under their ID.
        let notice = |id: &str, from_me| {
            let mut message = incoming(Some(PEER), Content::ViewOncePlayed(target(id)));
            message.sender = Jid::messenger(PEER, 3);
            message.message_id = "notice".into();
            message.from_me = from_me;
            message
        };
        assert!(!pump(&mut store, &mut 0, vec![notice(SENT, true)]).lined);
        assert!(pump(&mut store, &mut 0, vec![notice(SENT, false)]).lined);
        assert_eq!(store.message_detail(SENT).unwrap().kind, MessageKind::ViewedPhoto);
        assert!(!pump(&mut store, &mut 0, vec![notice(SENT, false)]).lined);
        assert!(store.message("notice").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An inbox with an encrypted one-to-one thread, a plain one, a group and a half-known one.
    fn inbox_for_sends(dir: &std::path::Path) -> InboxStore {
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
        let account = ACCOUNT.to_string();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), &account).unwrap();
        let thread = |id: &str, encrypted: bool| ThreadMeta { thread_id: id.into(), name: None, kind: 15, encrypted,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(&account, &[thread(THREAD, true), thread("plain", false), thread("group", true), thread("empty", true)]).unwrap();
        let add = |thread: &str, who: &str| ParticipantChange::Add { thread_id: thread.into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(THREAD, &account), add(THREAD, PEER), add("plain", &account), add("plain", PEER),
            add("group", &account), add("group", PEER), add("group", "100000000000003")]).unwrap();
        store
    }

    fn job(request: u64, thread_id: &str, text: &str) -> SendJob { SendJob { request, thread_id: thread_id.into(), text: text.into(), action: SendAction::Text, forwarded: false, reply: None, id: None } }
    fn edit_job(request: u64, thread_id: &str, target: &str, text: &str) -> SendJob {
        SendJob { action: SendAction::Edit(target.into()), ..job(request, thread_id, text) }
    }
    fn unsend_job(request: u64, thread_id: &str, target: &str) -> SendJob {
        SendJob { action: SendAction::Unsend(target.into()), ..job(request, thread_id, "") }
    }

    fn state_of(shared: &Shared, request: u64) -> E2eeSend { lock(&shared.status).e2ee.sends[&request].clone() }

    #[test]
    fn a_group_mention_is_checked_again_before_it_leaves_and_saved_once_confirmed() {
        use messenger_core::sqlite::inbox::{InboxReader, PageRequest, ParticipantChange, ThreadMeta};
        const GROUP: &str = "2234567890123456";
        let dir = scratch("send-mention");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store.upsert_threads(&account, &[ThreadMeta { thread_id: GROUP.into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        let add = |thread: &str, who: &str| ParticipantChange::Add { thread_id: thread.into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(GROUP, &account), add(GROUP, PEER)]).unwrap();
        store_message(&mut store, &account, "theirs", GROUP, PEER, 1);
        let shared = Shared::new(true);
        let mut sequence = 100;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        let peer: i64 = PEER.parse().unwrap();
        let ana = |id| vec![Mention { offset: 3, length: 4, everyone: false, id }];
        let mention = |mentions, reply: Option<&str>| SendAction::Mention { mentions, reply: reply.map(str::to_owned) };
        let text = "👋 @Ana";
        let everyone = vec![Mention { offset: 3, length: 4, everyone: true, id: 2 }];
        // A stranger, everyone, a span that does not fit, and a one-to-one chat.
        for (request, thread, mentions) in [(1, GROUP, ana(9)), (2, GROUP, everyone.clone()),
            (3, GROUP, vec![Mention { offset: 1, length: 3, everyone: false, id: peer }]), (4, THREAD, ana(peer))] {
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
                &SendJob { action: mention(mentions, None), ..job(request, thread, text) });
            assert_eq!(state, E2eeSend::not_sent(MENTION_CHANGED), "{request}");
        }
        assert!(sender.calls.is_empty() && sender.mentions.is_empty());
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
            &SendJob { action: mention(ana(peer), Some("theirs")), ..job(5, GROUP, text) });
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(sender.calls.len(), 1);
        assert_eq!(sender.mentions, [(format!("{GROUP}@g.us"), ana(peer), Some(("theirs".into(), PEER.into())))]);
        let page = InboxReader::default()
            .conversation_page(&dir.join("inbox.sqlite"), &account, PageRequest::History(GROUP), None, 10).unwrap();
        let detail = &page.details["7000000000000000042"];
        assert_eq!(detail.mentions, [(3, 4)]);
        assert_eq!(detail.reply.as_ref().unwrap().message_id, "theirs");
        // The queue admits a mention only in the form the check accepts.
        assert!(shared.queue_e2ee_mention(GROUP, None, text, everyone).is_none());
        assert!(shared.queue_e2ee_mention(GROUP, None, "@An", ana(peer)).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn received_mentions_come_from_spans_or_placeholders_and_hostile_ones_are_ignored() {
        use messenger_protocol::e2ee_message::common::{Mention as Wire, MessageText};
        let wire = |jid: Option<&str>, offset, length| Wire { jid: jid.map(Into::into), offset, length };
        let span = |offset, length, target: &str| MentionSpan { offset, length, target: target.into() };
        let explicit = Content::Text(MessageText { text: "@Ana".into(), mentioned_jids: vec!["8@msgr".into()],
            mentions: vec![wire(Some("8@msgr"), 0, 4)] });
        assert_eq!(mentions_of(&explicit), [span(0, 4, "8")]);
        // Listed only: the placeholders in the text stand for the person, in UTF-16 units.
        let listed = Content::Text(MessageText { text: "👋 @8@msgr, @8 and @88".into(),
            mentioned_jids: vec!["8.0@msgr".into()], mentions: vec![] });
        assert_eq!(mentions_of(&listed), [span(3, 7, "8"), span(12, 2, "8")]);
        let hostile = Content::Text(MessageText { text: "@x @ @-1".into(),
            mentioned_jids: vec!["x@msgr".into(), "@msgr".into(), "-1@msgr".into(), "8@g.us".into(), "1".repeat(40) + "@msgr"],
            mentions: vec![wire(None, 0, 2), wire(Some("x@msgr"), 0, 2), wire(Some("8"), 0, 2)] });
        assert_eq!(mentions_of(&hostile), []);
        let flood = Content::Text(MessageText { text: "@8 ".repeat(200), mentioned_jids: vec!["8@msgr".into(); 200],
            mentions: vec![] });
        assert_eq!(mentions_of(&flood).len(), MAX_MENTIONS);
    }

    #[test]
    fn a_group_we_are_in_is_addressed_as_one_and_names_who_wrote_the_target() {
        use messenger_core::sqlite::inbox::{ContactName, ParticipantChange, ThreadMeta};
        const GROUP: &str = "2234567890123456";
        const THIRD: &str = "100000000000003";
        let dir = scratch("send-group");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store.upsert_threads(&account, &[ThreadMeta { thread_id: GROUP.into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: GROUP.into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(&account), add(PEER), add(THIRD)]).unwrap();
        store_message(&mut store, &account, "theirs", GROUP, THIRD, 1);
        store_message(&mut store, &account, "mine", GROUP, &account, 2);

        store.insert_attachment(&account, &InboxMessage { id: "newest".into(), thread_id: GROUP.into(), sender_id: account.clone(),
            body: String::new(), timestamp_ms: 1_800_000_000_000 }, MessageKind::Image).unwrap();

        let shared = Shared::new(true);
        let mut sequence = 100;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        let mut run = |sender: &mut Scripted, store: &mut InboxStore, request, text: &str, action| {
            execute_send(sender, store, &shared, &account, &mut sequence, &SendJob { action, ..job(request, GROUP, text) })
        };
        let to = format!("{GROUP}@g.us");
        assert_eq!(run(&mut sender, &mut store, 1, "answer", SendAction::Reply("theirs".into())), E2eeSend::Confirmed);
        assert_eq!(sender.replies, [(to.clone(), "theirs".into(), THIRD.into())]);
        for (request, target) in [(2, "theirs"), (3, "mine")] {
            assert_eq!(run(&mut sender, &mut store, request, "👍", SendAction::Reaction(target.into())), E2eeSend::Confirmed);
        }
        let keys: Vec<_> = sender.reactions.iter().map(|(chat, r)| (chat.as_str(), r.key.from_me, r.key.participant.clone())).collect();
        assert_eq!(keys, [(to.as_str(), Some(false), Some(format!("{THIRD}@msgr"))), (to.as_str(), Some(true), None)]);
        // Someone else's message stays theirs, in a group too.
        assert_eq!(run(&mut sender, &mut store, 4, "changed", SendAction::Edit("theirs".into())), E2eeSend::not_sent(NOT_YOUR_MESSAGE));
        assert_eq!(run(&mut sender, &mut store, 5, "", SendAction::Unsend("mine".into())), E2eeSend::Confirmed);
        assert_eq!(sender.unsends[0].0, to);

        // Reading and typing go to the group; a read names who wrote the message.
        let resolve = |store: &InboxStore, read: Option<&str>| ActivityJob { thread: GROUP.into(), read: read.map(str::to_owned),
            typing: true, expires: std::time::Instant::now() + Duration::from_secs(5) }.resolve(&Shared::new(true), store, &account);
        assert_eq!(resolve(&store, Some("theirs")), Some(ChatActivity::Read { chat: to.clone(), member: Some(THIRD.into()), ids: vec!["theirs".into()] }));
        assert_eq!(resolve(&store, Some("mine")), None);
        assert_eq!(resolve(&store, None), Some(ChatActivity::Typing { chat: to.clone(), member: None, active: true }));
        // Typing shows for a known member until they stop, and never for a stranger.
        let typing = |member: &str, active| ChatActivity::Typing { chat: to.clone(), member: Some(member.into()), active };
        shared.sealed_activity(&mut store, &account, typing("100000000000004", true));
        assert!(shared.typing_now(GROUP).is_none());
        shared.sealed_activity(&mut store, &account, typing(PEER, true));
        shared.sealed_activity(&mut store, &account, typing(THIRD, true));
        shared.sealed_activity(&mut store, &account, typing(PEER, false));
        assert!(shared.typing_now(GROUP).is_some(), "one of them still types");
        shared.sealed_activity(&mut store, &account, typing(THIRD, false));
        assert!(shared.typing_now(GROUP).is_none());
        // A delivery receipt marks the message it names, from a member of the group it came in.
        let has = |member: Option<&str>, chat: &str, id: &str| ChatActivity::Delivered { chat: chat.into(),
            member: member.map(str::to_owned), ids: vec![id.into()] };
        for wrong in [has(None, PEER, "newest"), has(Some(PEER), "elsewhere@g.us", "newest"), has(Some(PEER), GROUP, "newest"),
            has(Some("100000000000004"), &to, "newest"), has(Some(&account), &to, "newest")] {
            shared.sealed_activity(&mut store, &account, wrong);
            assert!(!store.message_detail("newest").unwrap().delivered);
        }
        shared.sealed_activity(&mut store, &account, has(Some(PEER), &to, "newest"));
        let detail = store.message_detail("newest").unwrap();
        assert!(detail.delivered && !detail.seen);
        // A member's read mark lands under our own message.
        shared.sealed_activity(&mut store, &account, ChatActivity::Read { chat: to.clone(), member: Some(PEER.into()), ids: vec!["newest".into()] });
        assert_eq!(store.message_detail("newest").unwrap().seen_by.as_deref(), Some("Seen by 1 person"));
        // A typer goes by their name in this chat, and our own other device is nobody typing.
        shared.sealed_activity(&mut store, &account, typing(&account, true));
        assert!(shared.typing_now(GROUP).is_none());
        store.upsert_contacts(&account, &[PEER, THIRD].map(|id| ContactName { contact_id: id.into(), name: Some(format!("Contact {id}")) })).unwrap();
        store.apply_participants(&account, &[ParticipantChange::Nickname { thread_id: GROUP.into(), contact_id: THIRD.into(), name: Some("Nickname".into()) }]).unwrap();
        for member in [THIRD, PEER] {
            shared.sealed_activity(&mut store, &account, typing(member, true));
        }
        let mut expected = [(PEER, format!("Contact {PEER}")), (THIRD, "Nickname".to_owned())];
        expected.sort();
        assert_eq!(shared.typing_now(GROUP), Some(expected.map(|(_, name)| name).to_vec()));
        assert_eq!(shared.typing_threads(), [GROUP]);
        assert!(!shared.status_json().contains("Nickname"));
        for member in [THIRD, PEER] {
            shared.sealed_activity(&mut store, &account, typing(member, false));
        }

        // Once the account has left, nothing reaches the client.
        store.apply_participants(&account, &[ParticipantChange::Remove { thread_id: GROUP.into(), contact_id: account.clone() }]).unwrap();
        let asked = sender.calls.len();
        assert_eq!(run(&mut sender, &mut store, 6, "late", SendAction::Text), E2eeSend::not_sent(NOT_ONE_TO_ONE));
        assert_eq!(sender.calls.len(), asked);
        assert_eq!(resolve(&store, None), None);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_caption_stays_with_one_confirmed_upload_and_out_of_status() {
        let dir = scratch("caption");
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        registered(&shared, E2eePhase::Online, None);
        let upload = |kind| Upload {
            kind, name: "lake.png".into(), mime: "image/png".into(), bytes: Zeroizing::new(vec![9, 7]),
            width: 1, height: 1, thumbnail: Zeroizing::new(Vec::new()), gif: false, voice_note: false, seconds: 0,
            view_once: false, set: None,
        };
        let caption = "synthetic caption 🎿\n雪";
        for kind in [MediaKind::Sticker, MediaKind::Document, MediaKind::Audio] {
            assert!(shared.enqueue(THREAD, caption, Some(upload(kind)), false).is_none());
        }
        assert!(shared.enqueue(THREAD, &"雪".repeat(7_000), Some(upload(MediaKind::Video)), false).is_none());
        let request = shared.enqueue(THREAD, caption, Some(upload(MediaKind::Image)), false).unwrap();
        let Some(Command::SendText(job)) = lock(&shared.e2ee.commands).pop_front() else { panic!() };
        assert_eq!(request, job.request);
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation {
            server_time: Some(100), server_id: None, devices_stale: false,
        }));
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &ACCOUNT.to_string(), &mut 0, &job), E2eeSend::Confirmed);
        assert_eq!(sender.calls, [(PEER.to_owned(), caption.len())]);
        assert_eq!(store.message("7000000000000000042").unwrap().unwrap().body, caption);
        assert_eq!(store.message_detail("7000000000000000042").unwrap().kind, MessageKind::Image);
        assert!(!shared.status_json().contains("synthetic"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_confirmed_send_is_stored_under_the_thread_from_the_account_with_its_id() {
        let dir = scratch("send-confirmed");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let confirmed = SendOutcome::Confirmed(Confirmation { server_time: Some(1_700_000_050), server_id: None, devices_stale: false });
        let mut sender = Scripted::new(confirmed);
        let mut sequence = 0;
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(5, THREAD, "synthetic hello"));
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(state_of(&shared, 5), E2eeSend::Confirmed);
        // The client was asked once, about the peer taken from the thread, never about the account.
        assert_eq!(sender.calls, [(PEER.to_owned(), "synthetic hello".len())]);
        let saved = store.message("7000000000000000042").unwrap().unwrap();
        assert_eq!((saved.thread_id.as_str(), saved.sender_id.as_str(), saved.body.as_str(), saved.timestamp_ms),
            (THREAD, account.as_str(), "synthetic hello", 1_700_000_050_000));
        assert_eq!(lock(&shared.status).e2ee.sent, 1);
        assert_eq!(shared.saved_as(5).as_deref(), Some("7000000000000000042"));
        assert_eq!(shared.saved_as(6), None);
        let json = shared.status_json();
        assert!(!json.contains("synthetic") && !json.contains(PEER) && !json.contains("7000000000000000042"), "{json}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_saved_id_is_known_before_the_message_can_be_read() {
        /// Says it is sending, then waits to be told to answer.
        struct Held { inner: Scripted, entered: mpsc::Sender<()>, answer: mpsc::Receiver<()> }
        impl TextSender for Held {
            fn send_text(&mut self, peer: &str, text: &str, timer: Option<Disappearing>, timeout: Duration) -> SendReport {
                self.entered.send(()).unwrap();
                self.answer.recv().unwrap();
                self.inner.send_text(peer, text, timer, timeout)
            }
            fn send_reply(&mut self, _: &str, _: &str, _: &str, _: &str, _: Option<Disappearing>, _: Duration)
                -> SendReport { unreachable!() }
        }
        let dir = scratch("send-named");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = std::sync::Arc::new(Shared::new(true));
        let (entered, sending) = mpsc::channel();
        let (go, answer) = mpsc::channel();
        let mut sender = Held { inner: Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: None,
            server_id: None, devices_stale: false })), entered, answer };
        let worker = std::sync::Arc::clone(&shared);
        let running = std::thread::spawn(move || {
            execute_send(&mut sender, &mut store, &worker, &account, &mut 0, &job(5, THREAD, "synthetic hello"))
        });
        sending.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(shared.saved_as(5), None);
        // Nothing can be written while this is held, so no reader can have the row yet.
        let writer = web_connector::inbox_write_lock();
        go.send(()).unwrap();
        let started = std::time::Instant::now();
        while shared.saved_as(5).is_none() && started.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(5));
        }
        let known = shared.saved_as(5);
        drop(writer);
        assert_eq!(known.as_deref(), Some("7000000000000000042"));
        assert_eq!(running.join().unwrap(), E2eeSend::Confirmed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_is_stored_unless_the_send_was_confirmed() {
        let dir = scratch("send-unconfirmed");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let cases = [
            (SendOutcome::Rejected { code: Some(479) }, E2eeSend::Rejected { code: Some(479) }),
            (SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut), E2eeSend::Unconfirmed { reason: "timed_out" }),
            (SendOutcome::Unconfirmed(UnconfirmedReason::ConnectionClosed), E2eeSend::Unconfirmed { reason: "connection_closed" }),
            (SendOutcome::NotSent(NotSentReason::IdentityChanged { own_device: false }),
                E2eeSend::NotSent { reason: "identity_changed", code: 10 }),
        ];
        let mut sequence = 0;
        for (request, (outcome, expected)) in (1u64..).zip(cases) {
            let mut sender = Scripted::new(outcome);
            assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(request, THREAD, "synthetic text")), expected);
            assert_eq!(sender.calls.len(), 1, "one request, one call, never a retry");
            assert_eq!(shared.saved_as(request), None, "nothing is saved, so nothing is named");
        }
        assert!(store.message("7000000000000000042").unwrap().is_none());
        assert_eq!(lock(&shared.status).e2ee.sent, 0);
        let json = lock(&shared.status).e2ee.to_value();
        assert_eq!(json["sends"][1], serde_json::json!({ "request": 2, "state": "unconfirmed", "reason": "timed_out", "code": null }));
        assert_eq!(json["sends"][0]["code"], 479);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn why_a_send_stopped_short_reaches_the_status_but_only_for_sends_never_made() {
        let dir = scratch("send-detail");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let mut sequence = 0;
        let mut stopped = Scripted::new(SendOutcome::NotSent(NotSentReason::BundleUnavailable));
        stopped.detail = vec!["keys: iq result; asked peer:1@msgr".into(), "keys: answered none".into()];
        execute_send(&mut stopped, &mut store, &shared, &account, &mut sequence, &job(1, THREAD, "synthetic text"));
        let mut sent = Scripted::new(SendOutcome::Rejected { code: Some(479) });
        sent.detail = vec!["stale line".into()];
        execute_send(&mut sent, &mut store, &shared, &account, &mut sequence, &job(2, THREAD, "synthetic text"));
        assert_eq!(lock(&shared.status).e2ee.error_details, ["keys: iq result; asked peer:1@msgr", "keys: answered none"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A chat started on another device can have messages and no row. An answer goes to the person.
    #[test]
    fn a_chat_known_by_its_messages_alone_is_answered() {
        let dir = scratch("send-without-row");
        let account = ACCOUNT.to_string();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, &account).unwrap();
        store.apply_participants(&account, &[]).unwrap();
        store.upsert_threads(&account, &[messenger_core::sqlite::inbox::ThreadMeta { thread_id: "1".into(), name: None, kind: 1,
            encrypted: false, last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        let shared = Shared::new(true);
        let mut sequence = 0;
        assert_eq!(web_connector::send_kind(&path, &account, PEER), web_connector::SEND_READ_ONLY);
        let theirs = InboxMessage { id: "7000000000000000001".into(), thread_id: PEER.into(), sender_id: PEER.into(),
            body: "synthetic".into(), timestamp_ms: 1 };
        web_connector::persist(&mut store, &account, &[], &[theirs], &mut sequence).unwrap();
        assert_eq!(web_connector::send_kind(&path, &account, PEER), web_connector::SEND_ENCRYPTED);
        assert_eq!(web_connector::removals::removal_kind(&path, &account, PEER), web_connector::removals::REMOVAL_DEVICE);
        let mut sender = Scripted::new(confirmed_now());
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(1, PEER, "synthetic mine"));
        assert!(matches!(state, E2eeSend::Confirmed));
        assert_eq!(sender.calls.iter().map(|(to, _)| to.as_str()).collect::<Vec<_>>(), [PEER]);
        assert_eq!(store.history_page(&account, PEER, None, 9).unwrap().messages.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_plain_unknown_and_half_known_threads_are_refused_without_asking_the_client() {
        let dir = scratch("send-refused");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: None, server_id: None, devices_stale: false }));
        let mut sequence = 0;
        for (request, (thread, expected)) in (1u64..).zip([("plain", NOT_ENCRYPTED), ("group", NOT_ONE_TO_ONE),
            ("nope", UNKNOWN_THREAD), ("empty", UNKNOWN_THREAD)]) {
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(request, thread, "synthetic text"));
            assert_eq!(state, E2eeSend::not_sent(expected), "{thread}");
        }
        assert!(sender.calls.is_empty(), "the client was never involved");
        assert!(store.message("7000000000000000042").unwrap().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_chat_with_ourselves_is_sent_to_our_own_account_and_saved_in_its_thread() {
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
        const SELF_THREAD: &str = "3234567890123456";
        let dir = scratch("send-self");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store.upsert_threads(&account, &[ThreadMeta { thread_id: SELF_THREAD.into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        store.apply_participants(&account, &[ParticipantChange::Add { thread_id: SELF_THREAD.into(), contact_id: account.clone() }]).unwrap();
        let shared = Shared::new(true);
        let mut sequence = 0;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(1, SELF_THREAD, "note to self"));
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(sender.calls, [(account.clone(), "note to self".len())], "addressed to our own user, nobody else");
        assert!(store.message("7000000000000000042").unwrap().is_some_and(|m| m.thread_id == SELF_THREAD && m.sender_id == account));
        // The client refusing for want of another device is reported as it is.
        let mut alone = Scripted::new(SendOutcome::NotSent(NotSentReason::NoOtherDevice));
        let state = execute_send(&mut alone, &mut store, &shared, &account, &mut sequence, &job(2, SELF_THREAD, "again"));
        assert_eq!(state, E2eeSend::NotSent { reason: "no_other_device", code: 18 });
        // Typing and read marks are never sent into it.
        assert!(Chat::of(ThreadPeer::Itself, SELF_THREAD).is_none());
        // With sending off, nothing is asked of the client.
        let off = Shared::new(false);
        let mut quiet = Scripted::new(SendOutcome::NotSent(NotSentReason::NotOnline));
        execute_send(&mut quiet, &mut store, &off, &account, &mut sequence, &job(3, SELF_THREAD, "x"));
        assert!(quiet.calls.is_empty());
        // Its disappearing setting goes to the same place, and is kept on its own thread.
        let mut timer = Scripted::new(confirmed_now());
        let state = execute_send(&mut timer, &mut store, &shared, &account, &mut sequence, &timer_job(4, SELF_THREAD, 86_400));
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(timer.timer_changes, [(account.clone(), 86_400)]);
        assert_eq!(store.chat_timer(SELF_THREAD).unwrap().map(|t| t.lifetime_secs), Some(86_400));
        assert_eq!(store.chat_timer(THREAD).unwrap(), None);
        assert_eq!(web_connector::send_kind(&dir.join("inbox.sqlite"), &account, SELF_THREAD), web_connector::SEND_ENCRYPTED);
        let _ = std::fs::remove_dir_all(&dir);
    }

    const OTHER: &str = "100000000000003";

    fn delete_chat(jid: &str, through_secs: u64) -> SyncAction {
        SyncAction::DeleteChat { chat_id: jid.into(), last_message_timestamp: through_secs as i64 }
    }

    fn delete_message(jid: &str, from_me: bool, id: &str, author: Option<&str>) -> SyncAction {
        SyncAction::DeleteMessage(MessageKey { remote_jid: Some(jid.into()), from_me: Some(from_me), id: Some(id.into()),
            participant: author.map(|id| format!("{id}@msgr")) })
    }

    /// The deletion as it arrives: from `user`'s device, marked ours or not, in a group or not.
    fn synced(user: &str, from_me: bool, is_group: bool, action: SyncAction) -> IncomingMessage {
        let mut message = incoming(None, Content::Sync(vec![action]));
        message.sender = Jid::messenger(user, 2);
        message.from_me = from_me;
        message.is_group = is_group;
        message.timestamp = Some(now_ms() / 1000);
        message
    }

    #[test]
    fn a_deletion_is_applied_from_our_own_devices_and_ignored_from_anyone_else() {
        let dir = scratch("sync-receive");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let now = now_ms() / 1000;
        pump(&mut store, &mut sequence, vec![stating("one", text("synthetic one"), 120, None),
            stating("two", text("synthetic two"), 60, None)]);
        let row = |id: &str, thread: &str| InboxMessage { id: id.into(), thread_id: thread.into(),
            sender_id: PEER.into(), body: "synthetic".into(), timestamp_ms: (now - 90) * 1000 };
        web_connector::persist(&mut store, &account, &[], &[row("grouped", "group")], &mut sequence).unwrap();
        let has = |store: &InboxStore, id: &str| store.message(id).unwrap().is_some();
        let jid = format!("{PEER}@msgr");
        let actions = [delete_chat(&jid, now), delete_message(&jid, false, "one", None)];
        for (user, from_me, is_group) in [(PEER, false, false), (OTHER, false, true), (&*account, true, true),
            // Marked ours, but not sent by this account.
            (PEER, true, false)] {
            for action in &actions {
                let saved = pump(&mut store, &mut sequence, vec![synced(user, from_me, is_group, action.clone())]);
                assert!(saved.deleted.is_empty() && saved.inserted == 0 && !saved.undeleted, "{user} {from_me}");
            }
        }
        assert!(has(&store, "one") && has(&store, "two") && has(&store, "grouped"));

        // From another device of ours: the one message, then the chat up to the time it states.
        let saved = pump(&mut store, &mut sequence, vec![synced(&account, true, false, actions[1].clone())]);
        assert_eq!(saved.deleted.len(), 1);
        assert!(!has(&store, "one") && has(&store, "two"));
        let early = synced(&account, true, false, delete_chat(&jid, now - 100));
        pump(&mut store, &mut sequence, vec![early]);
        assert!(has(&store, "two"), "newer than the stated time");
        pump(&mut store, &mut sequence, vec![synced(&account, true, false, delete_chat(&jid, now - 60))]);
        assert!(!has(&store, "two"));
        assert!(has(&store, "grouped"), "another chat");
        // Neither an old message nor the removed one comes back.
        pump(&mut store, &mut sequence, vec![stating("two", text("synthetic two"), 60, None),
            stating("one", text("synthetic one"), 120, None)]);
        assert!(!has(&store, "one") && !has(&store, "two"));
        pump(&mut store, &mut sequence, vec![stating("three", text("synthetic three"), 0, None)]);
        assert!(has(&store, "three"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_deletion_is_told_to_our_devices_even_for_a_held_or_blocked_chat_once_and_only_while_sending_is_on() {
        use messenger_core::sqlite::inbox::ThreadFolder;
        let dir = scratch("sync-send");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store.set_thread_folders(&account, &[(THREAD.to_owned(), ThreadFolder::Spam)]).unwrap();
        store.set_blocked(&account, &[(PEER.to_owned(), true)]).unwrap();
        let action = delete_chat(&format!("{PEER}@msgr"), 1_700_000_000);
        let job = SendJob { action: SendAction::Sync(Box::new(action.clone())), ..job(1, THREAD, "") };
        let mut sequence = 0;
        let mut sender = Scripted::new(confirmed_now());
        let off = Shared::new(false);
        assert_eq!(execute_send(&mut sender, &mut store, &off, &account, &mut sequence, &job),
            E2eeSend::not_sent(NOT_CONNECTED));
        assert!(sender.syncs.is_empty(), "sending is off");
        let shared = Shared::new(true);
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job), E2eeSend::Confirmed);
        assert_eq!(sender.syncs, [action]);
        assert!(sender.calls.is_empty());
        // An unanswered one is not tried again.
        let mut silent = Scripted::new(SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut));
        let state = execute_send(&mut silent, &mut store, &shared, &account, &mut sequence, &job);
        assert!(matches!(state, E2eeSend::Unconfirmed { .. }), "{state:?}");
        assert_eq!(silent.syncs.len(), 1);
        assert!(lock(&shared.e2ee.commands).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Takes the one deletion waiting to be told, if any.
    fn told(shared: &Shared) -> Option<SyncAction> {
        let mut queue = lock(&shared.e2ee.commands);
        let command = queue.pop_front()?;
        assert!(queue.is_empty(), "once");
        match command {
            Command::SendText(SendJob { action: SendAction::Sync(action), .. }) => Some(*action),
            _ => panic!("something other than a deletion waits"),
        }
    }

    #[test]
    fn removing_and_deleting_here_tell_our_other_devices_when_asked_and_allowed() {
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
        use web_connector::removals::{SEALED_HERE, SEALED_NOTHING, delete_sealed, remove_sealed};
        let dir = scratch("sync-removal");
        let account = ACCOUNT.to_string();
        let path = dir.join("inbox.sqlite");
        let mut store = inbox_for_sends(&dir);
        const ROOM: &str = "4234567890123456";
        store.upsert_threads(&account, &[ThreadMeta { thread_id: ROOM.into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: ROOM.into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(&account), add(PEER), add(OTHER)]).unwrap();
        let row = |id: &str, thread: &str, sender: &str, at: u64| InboxMessage { id: id.into(), thread_id: thread.into(),
            sender_id: sender.into(), body: "synthetic".into(), timestamp_ms: at };
        let rows = [row("a", THREAD, PEER, 1_000), row("b", THREAD, &account, 2_000), row("c", THREAD, PEER, 3_000),
            row("d", THREAD, PEER, 4_000), row("mid.$x", THREAD, PEER, 4_500), row("e", THREAD, PEER, 5_700),
            row("g", ROOM, OTHER, 1_000), row("h", ROOM, PEER, 2_000)];
        web_connector::persist(&mut store, &account, &[], &rows, &mut 0).unwrap();
        let online = |allow: bool| {
            let shared = Shared::new(allow);
            shared.inbox.set((path.clone(), account.clone())).unwrap();
            lock(&shared.status).e2ee.phase = E2eePhase::Online;
            shared
        };
        let (shared, off) = (online(true), online(false));
        let remove = |session, thread, id, tell| remove_sealed(session, &path, &account, thread, id, tell);
        let peer = format!("{PEER}@msgr");

        assert!(remove(Some(&shared), THREAD, "a", true) > 0);
        assert_eq!(told(&shared), Some(delete_message(&peer, false, "a", None)));
        assert!(remove(Some(&shared), THREAD, "b", true) > 0);
        assert_eq!(told(&shared), Some(delete_message(&peer, true, "b", None)));
        assert!(remove(Some(&shared), ROOM, "g", true) > 0);
        assert_eq!(told(&shared), Some(delete_message(&format!("{ROOM}@g.us"), false, "g", Some(OTHER))));
        // Not asked, not allowed, no session, or not an encrypted message: removed here only.
        assert_eq!(remove(Some(&shared), THREAD, "c", false), SEALED_HERE);
        assert_eq!(remove(Some(&off), THREAD, "d", true), SEALED_HERE);
        assert_eq!(remove(Some(&shared), THREAD, "mid.$x", true), SEALED_HERE);
        assert_eq!(remove(Some(&shared), THREAD, "a", true), SEALED_NOTHING, "already gone");
        assert_eq!((told(&shared), told(&off)), (None, None));
        for id in ["a", "b", "c", "d", "mid.$x", "g"] { assert!(store.message(id).unwrap().is_none(), "{id}"); }

        // A chat's deletion takes its drafts and sealed files, and no other chat's.
        let files = EncryptedFileStore::new(&dir, &account, &[1; KEY_BYTES]).unwrap();
        let route = web_connector::SEND_ENCRYPTED as u8;
        let kept = [files.draft(route, ROOM), files.media("h")];
        let gone = [files.draft(route, THREAD), files.media("e")];
        for file in kept.iter().chain(&gone) { file.write(b"synthetic").unwrap(); }
        let delete = |session, thread, tell| delete_sealed(session, &path, &account, thread, tell);
        assert!(delete(Some(&shared), THREAD, true) > 0);
        assert_eq!(told(&shared), Some(delete_chat(&peer, 6)));
        assert!(store.message("e").unwrap().is_none() && store.message("h").unwrap().is_some());
        assert!(gone.iter().all(|file| file.read().unwrap().is_none()));
        assert!(kept.iter().all(|file| file.read().unwrap().is_some()));
        assert_eq!(delete(Some(&off), ROOM, true), SEALED_HERE);
        assert_eq!(told(&off), None);
        assert!(store.message("h").unwrap().is_none());
        assert_eq!(delete(Some(&shared), "plain", true), SEALED_NOTHING);
        assert_eq!(delete(Some(&shared), "missing", true), SEALED_NOTHING);
        assert_eq!(told(&shared), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn timer_job(request: u64, thread_id: &str, seconds: u32) -> SendJob {
        SendJob { action: SendAction::Timer(seconds), ..job(request, thread_id, "") }
    }

    fn confirmed_at(seconds: u64) -> SendOutcome {
        SendOutcome::Confirmed(Confirmation { server_time: Some(seconds), server_id: None, devices_stale: false })
    }

    /// What the chat of `thread` would state on a message now, as its seconds and time.
    fn now_states(store: &InboxStore, thread: &str) -> Option<(u32, Option<i64>)> {
        store.send_setting(&ACCOUNT.to_string(), &[thread, PEER]).unwrap().map(|s| (s.lifetime_secs, s.set_at))
    }

    #[test]
    fn a_timer_change_is_only_for_an_encrypted_chat_with_one_person_that_is_neither_held_nor_blocked() {
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadFolder, ThreadMeta};
        let dir = scratch("timer-refused");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store.upsert_threads(&account, &[ThreadMeta { thread_id: "room".into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: "room".into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(&account), add(PEER), add("100000000000003")]).unwrap();
        let shared = Shared::new(true);
        let mut sender = Scripted::new(confirmed_now());
        let (mut sequence, mut request) = (0, 0);
        let mut refused = |store: &mut InboxStore, sender: &mut Scripted, thread: &str| {
            request += 1;
            let state = execute_send(sender, store, &shared, &account, &mut sequence, &timer_job(request, thread, 86_400));
            assert_eq!(state_of(&shared, request), state);
            assert!(sender.timer_changes.is_empty(), "the client was never involved");
            assert_eq!(store.chat_timer(thread).unwrap(), None);
            state
        };
        assert_eq!(refused(&mut store, &mut sender, "plain"), E2eeSend::not_sent(NOT_ENCRYPTED));
        assert_eq!(refused(&mut store, &mut sender, "room"), E2eeSend::not_sent(NOT_ONE_TO_ONE));
        assert_eq!(refused(&mut store, &mut sender, "missing"), E2eeSend::not_sent(UNKNOWN_THREAD));
        for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
            store.set_thread_folders(&account, &[(THREAD.to_owned(), folder)]).unwrap();
            assert_eq!(refused(&mut store, &mut sender, THREAD), E2eeSend::not_sent(HELD_THREAD), "{folder:?}");
        }
        store.set_thread_folders(&account, &[(THREAD.to_owned(), ThreadFolder::Inbox)]).unwrap();
        store.set_blocked(&account, &[(PEER.to_owned(), true)]).unwrap();
        assert_eq!(refused(&mut store, &mut sender, THREAD), E2eeSend::not_sent(BLOCKED_THREAD));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn allow_sending_governs_a_timer_change_as_every_send() {
        let online = |allow: bool| { let shared = Shared::new(allow); lock(&shared.status).e2ee.phase = E2eePhase::Online; shared };
        let off = online(false);
        assert_eq!(off.queue_e2ee_timer(THREAD, 86_400), None);
        assert!(lock(&off.e2ee.commands).is_empty());
        assert_eq!(Shared::new(true).queue_e2ee_timer(THREAD, 86_400), None, "not online");
        let shared = online(true);
        assert_eq!(shared.queue_e2ee_timer("", 86_400), None);
        assert_eq!(shared.queue_e2ee_timer(THREAD, MAX_LIFETIME_SECS + 1), None);
        for seconds in [0, 86_400, MAX_LIFETIME_SECS] {
            let request = shared.queue_e2ee_timer(THREAD, seconds).unwrap();
            assert_eq!(state_of(&shared, request), E2eeSend::Queued);
        }
        assert_eq!(lock(&shared.e2ee.commands).len(), 3);
        // Switched off after it was queued: nothing leaves.
        let dir = scratch("timer-switched-off");
        let mut store = inbox_for_sends(&dir);
        let mut sender = Scripted::new(confirmed_now());
        let state = execute_send(&mut sender, &mut store, &off, &ACCOUNT.to_string(), &mut 0, &timer_job(1, THREAD, 86_400));
        assert_eq!(state, E2eeSend::not_sent(NOT_CONNECTED));
        assert!(sender.timer_changes.is_empty());
        assert_eq!(store.chat_timer(THREAD).unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_an_accepted_timer_change_changes_the_setting_as_of_the_time_it_was_accepted() {
        let dir = scratch("timer-accepted");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        pump(&mut store, &mut sequence, vec![setting_change(THREAD, 500, 3600, 3)]);
        let before = (store.chat_timer(THREAD).unwrap(), now_states(&store, THREAD));
        let shared = Shared::new(true);
        let outcomes = [SendOutcome::Rejected { code: Some(479) }, SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut),
            SendOutcome::Unconfirmed(UnconfirmedReason::ConnectionClosed), SendOutcome::NotSent(NotSentReason::NotOnline)];
        for (request, outcome) in outcomes.into_iter().enumerate() {
            let mut sender = Scripted::new(outcome.clone());
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
                &timer_job(request as u64, THREAD, 86_400));
            assert_eq!(state, E2eeSend::from_outcome(&outcome));
            assert_eq!(sender.timer_changes, [(PEER.to_owned(), 86_400)], "handed over once, never again by itself");
            assert_eq!((store.chat_timer(THREAD).unwrap(), now_states(&store, THREAD)), before);
        }
        let at = now_ms() / 1000;
        let changes = || serde_json::from_str::<serde_json::Value>(&shared.status_json()).unwrap()["changes"].as_u64().unwrap();
        let drawn = changes();
        let mut sender = Scripted::new(confirmed_at(at));
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &timer_job(10, THREAD, 86_400));
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(store.chat_timer(THREAD).unwrap(), Some(ChatTimer { lifetime_secs: 86_400, after_read: false, set_ms: at * 1000 }));
        assert_eq!(now_states(&store, THREAD), Some((86_400, Some(at as i64 * 1000))));
        assert_eq!(changes(), drawn + 1, "the chat is drawn again");
        // No row for it, and what is sent next states it.
        assert!(store.message_even_if_due("7000000000000000047").unwrap().is_none());
        assert_eq!(store.next_expiry().unwrap(), None);
        execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(11, THREAD, "synthetic"));
        assert_eq!(sender.timers.last().unwrap().map(|t| (t.setting.expiration_secs, t.setting.setting_timestamp)),
            Some((86_400, Some(at as i64 * 1000))));
        // Off again, a second later: nothing is stated.
        let mut off = Scripted::new(confirmed_at(at + 1));
        execute_send(&mut off, &mut store, &shared, &account, &mut sequence, &timer_job(12, THREAD, 0));
        assert_eq!(off.timer_changes, [(PEER.to_owned(), 0)]);
        assert_eq!(store.chat_timer(THREAD).unwrap(), Some(ChatTimer { lifetime_secs: 0, after_read: false, set_ms: (at + 1) * 1000 }));
        execute_send(&mut off, &mut store, &shared, &account, &mut sequence, &job(13, THREAD, "synthetic"));
        assert_eq!(off.timers, [None]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_newer_received_timer_setting_stays_and_an_older_one_arriving_later_changes_nothing() {
        let account = ACCOUNT.to_string();
        // Filed under the thread, and under the peer's account ID as a delivery is before the two are matched.
        for (case, key) in [THREAD, PEER].into_iter().enumerate() {
            let dir = scratch(&format!("timer-newer-{case}"));
            let mut store = inbox_for_sends(&dir);
            let mut sequence = 0;
            let shared = Shared::new(true);
            // They changed it after the server had already taken ours.
            pump(&mut store, &mut sequence, vec![setting_change(key, 10, 3600, 3)]);
            adopt(&mut store, &account).unwrap();
            let theirs = store.chat_timer(THREAD).unwrap();
            assert_eq!(theirs.map(|t| t.lifetime_secs), Some(3600));
            let mut sender = Scripted::new(confirmed_at(now_ms() / 1000 - 100));
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &timer_job(1, THREAD, 86_400));
            assert_eq!(state, E2eeSend::Confirmed);
            assert_eq!(store.chat_timer(THREAD).unwrap(), theirs);
            // Ours, accepted now, is newer; a late copy of an older change does not undo it.
            let mut sender = Scripted::new(confirmed_now());
            execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &timer_job(2, THREAD, 86_400));
            pump(&mut store, &mut sequence, vec![setting_change(key, 60, 0, 3)]);
            adopt(&mut store, &account).unwrap();
            assert_eq!(store.chat_timer(THREAD).unwrap().map(|t| t.lifetime_secs), Some(86_400));
            assert_eq!(now_states(&store, THREAD).map(|s| s.0), Some(86_400));
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn a_timer_change_leaves_the_messages_already_in_the_chat_and_their_deadlines_alone() {
        let dir = scratch("timer-existing");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        let set_at = i64::try_from(now_ms() / 1000 - 500).unwrap();
        pump(&mut store, &mut sequence, vec![stating("untimed", text("synthetic"), 900, None),
            stating("timed", text("synthetic"), 300, Some((3600, Some(set_at), 3)))]);
        let deadline = store.next_expiry().unwrap().unwrap();
        let shared = Shared::new(true);
        let at = now_ms() / 1000;
        for (request, seconds) in [(1, 60), (2, 0), (3, 86_400)] {
            let mut sender = Scripted::new(confirmed_at(at + request));
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
                &timer_job(request, THREAD, seconds));
            assert_eq!(state, E2eeSend::Confirmed);
            assert_eq!(store.next_expiry().unwrap(), Some(deadline));
        }
        // Long past every setting tried, only the one that already had a timer goes.
        assert_eq!(store.sweep_expired(&account, deadline - 1).unwrap(), 0);
        assert_eq!(store.sweep_expired(&account, i64::MAX as u64 / 2).unwrap(), 1);
        assert!(store.message_even_if_due("timed").unwrap().is_none());
        assert!(store.message("untimed").unwrap().is_some());
        assert_eq!(store.next_expiry().unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_received_timer_change_alone_leaves_no_row_unread_or_notice_from_them_or_from_us() {
        use messenger_core::sqlite::inbox::{AfterMessage, InboxReader};
        let dir = scratch("timer-silent");
        let account = ACCOUNT.to_string();
        let path = dir.join("inbox.sqlite");
        let mut store = inbox_for_sends(&dir);
        let mut sequence = 0;
        pump(&mut store, &mut sequence, vec![stating("before", text("synthetic"), 900, None)]);
        let summaries = || {
            let page = InboxReader::default().thread_summaries_page(&path, &account, None, 20).unwrap();
            format!("{:?}", page.rows.iter().map(|row| (&row.thread, row.latest.as_ref().map(|p| (&p.sender_id, &p.excerpt, p.kind)), &row.first_unread, row.marked)).collect::<Vec<_>>())
        };
        let notices = || InboxReader::default()
            .incoming_after(&path, &account, AfterMessage { timestamp_ms: 0, id: "" }, &account, 20).unwrap()
            .into_iter().map(|notice| notice.id).collect::<Vec<_>>();
        let before = summaries();
        assert_eq!(notices(), ["before"]);
        // Theirs, then our own copy of one made on another of our devices.
        let theirs = setting_change(PEER, 200, 3600, 3);
        let mut ours = setting_change(PEER, 100, 86_400, 3);
        ours.from_me = true;
        ours.sender = Jid::messenger(&account, 4);
        for (message, seconds) in [(theirs, 3600), (ours, 86_400)] {
            let saved = pump(&mut store, &mut sequence, vec![message]);
            assert_eq!((saved.inserted, saved.changes.len(), saved.retimed), (0, 0, true));
            adopt(&mut store, &account).unwrap();
            assert_eq!(store.chat_timer(THREAD).unwrap().map(|t| t.lifetime_secs), Some(seconds));
            assert_eq!(summaries(), before);
            assert_eq!(notices(), ["before"]);
        }
        assert_eq!(store.next_expiry().unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn queueing_needs_permission_an_online_client_and_usable_input() {
        let online = |allow: bool| { let shared = Shared::new(allow); lock(&shared.status).e2ee.phase = E2eePhase::Online; shared };
        // Off by default: sending is not allowed, so nothing is queued.
        let off = online(false);
        assert_eq!(off.queue_e2ee_text(THREAD, "synthetic"), None);
        assert!(lock(&off.e2ee.commands).is_empty());
        // Not online, finished, bad input.
        let shared = Shared::new(true);
        assert_eq!(shared.queue_e2ee_text(THREAD, "synthetic"), None);
        let shared = online(true);
        for (thread, text) in [("", "synthetic"), ("a\nb", "synthetic"), (THREAD, ""), (THREAD, "   \n"),
            (THREAD, &"x".repeat(web_connector::MAX_TEXT_BYTES + 1))] {
            assert_eq!(shared.queue_e2ee_text(thread, text), None, "{thread:?}");
        }
        shared.e2ee.finished.store(true, Ordering::Release);
        assert_eq!(shared.queue_e2ee_text(THREAD, "synthetic"), None);
        shared.e2ee.finished.store(false, Ordering::Release);
        // Accepted: a fresh request id, queued, tracked.
        let first = shared.queue_e2ee_text(THREAD, "synthetic").unwrap();
        let second = shared.queue_e2ee_text(THREAD, "synthetic two").unwrap();
        assert_ne!(first, second);
        assert_eq!(state_of(&shared, first), E2eeSend::Queued);
        assert_eq!(lock(&shared.e2ee.commands).len(), 2);
        // Only a few may wait at once.
        for _ in 0..MAX_PENDING_SENDS { let _ = shared.queue_e2ee_text(THREAD, "synthetic"); }
        assert_eq!(shared.queue_e2ee_text(THREAD, "synthetic"), None);
        assert_eq!(lock(&shared.e2ee.commands).len(), MAX_PENDING_SENDS);
    }

    fn reaction_job(request: u64, thread_id: &str, target: &str, emoji: &str) -> SendJob {
        SendJob { action: SendAction::Reaction(target.into()), ..job(request, thread_id, emoji) }
    }

    fn store_message(store: &mut InboxStore, account: &str, id: &str, thread: &str, sender: &str, seq: u64) {
        let message = InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: sender.into(), body: "synthetic".into(), timestamp_ms: 1_700_000_000_000 };
        let mut sequence = seq;
        web_connector::persist_labelled(store, account, &[], &[message], &mut sequence, "e2ee").unwrap();
    }

    #[test]
    fn encrypted_activity_is_opt_in_and_bound_to_the_verified_participant() {
        let dir = scratch("share-activity");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store,&account,"peer",THREAD,PEER,1);
        store_message(&mut store,&account,"own",THREAD,&account,2);
        let shared = Shared::new(true);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let queue = |thread:&str,id:Option<&str>| shared.queue_encrypted_activity(thread.into(),id.map(str::to_string),true);
        let next = || {
            let Some(Command::Activity(job)) = lock(&shared.e2ee.commands).pop_front() else {return None};
            job.resolve(&shared,&store,&account)
        };
        queue(THREAD,Some("peer"));
        assert!(next().is_none());
        shared.set_share_activity(true);
        for (thread,id) in [("plain","peer"),("group","peer"),(THREAD,"own"),(THREAD,"missing")] {
            queue(thread,Some(id));
            assert!(next().is_none());
        }
        queue(THREAD,Some("peer"));
        assert_eq!(next(),Some(ChatActivity::Read {chat:PEER.into(),member:None,ids:vec!["peer".into()]}));
        queue(THREAD,None);
        assert_eq!(next(),Some(ChatActivity::Typing {chat:PEER.into(),member:None,active:true}));
        queue(THREAD,None);
        shared.set_sending_allowed(false);
        assert!(next().is_none());
        queue(THREAD,None);
        assert!(next().is_none());
        shared.sealed_activity(&mut store,&account,ChatActivity::Read{chat:PEER.into(),member:None,ids:vec!["own".into()]});
        assert!(store.message_detail("own").unwrap().seen);
        shared.sealed_activity(&mut store,&account,ChatActivity::Typing {chat:PEER.into(),member:None,active:true});
        assert!(shared.typing_now(THREAD).is_some());
        shared.sealed_activity(&mut store,&account,ChatActivity::Typing {chat:PEER.into(),member:None,active:false});
        assert!(shared.typing_now(THREAD).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Queued while the person could still be told, leaving after they were restricted.
    #[test]
    fn activity_queued_before_a_restriction_is_dropped_as_it_leaves() {
        let dir = scratch("restricted-activity");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store,&account,"peer",THREAD,PEER,1);
        let shared = Shared::new(true);
        shared.set_share_activity(true);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let queued = |read:Option<&str>| {
            shared.queue_encrypted_activity(THREAD.into(),read.map(str::to_string),true);
            let Some(Command::Activity(job)) = lock(&shared.e2ee.commands).pop_front() else {panic!("nothing queued")};
            job
        };
        let (read, typing) = (queued(Some("peer")), queued(None));
        assert!(store.set_restricted(&account,PEER,true).unwrap());
        assert_eq!(read.resolve(&shared,&store,&account),None);
        assert_eq!(typing.resolve(&shared,&store,&account),None);
        assert!(store.set_restricted(&account,PEER,false).unwrap());
        assert!(queued(Some("peer")).resolve(&shared,&store,&account).is_some());
        assert!(queued(None).resolve(&shared,&store,&account).is_some());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_read_mark_queued_before_the_chats_receipts_went_off_is_not_sent() {
        let dir = scratch("receipts-off");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store,&account,"peer",THREAD,PEER,1);
        let shared = Shared::new(true);
        shared.set_share_activity(true);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let queued = |read:Option<&str>| {
            shared.queue_encrypted_activity(THREAD.into(),read.map(str::to_string),true);
            let Some(Command::Activity(job)) = lock(&shared.e2ee.commands).pop_front() else {panic!("nothing queued")};
            job
        };
        let (read, typing) = (queued(Some("peer")), queued(None));
        store.set_receipts_off(&account,THREAD,true).unwrap();
        assert_eq!(read.resolve(&shared,&store,&account),None);
        assert_eq!(typing.resolve(&shared,&store,&account),Some(ChatActivity::Typing {chat:PEER.into(),member:None,active:true}));
        store.set_receipts_off(&account,THREAD,false).unwrap();
        assert_eq!(queued(Some("peer")).resolve(&shared,&store,&account),Some(ChatActivity::Read {chat:PEER.into(),member:None,ids:vec!["peer".into()]}));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_held_thread_refuses_every_send_and_activity_until_it_returns() {
        use messenger_core::sqlite::inbox::ThreadFolder;
        let dir = scratch("send-held");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store, &account, "peer", THREAD, PEER, 1);
        store_message(&mut store, &account, "own", THREAD, &account, 2);
        let shared = Shared::new(true);
        shared.set_share_activity(true);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: None, server_id: None, devices_stale: false }));
        let mut sequence = 100;
        let file = |store: &mut InboxStore, folder| {
            store.set_thread_folders(&account, &[(THREAD.to_owned(), folder)]).unwrap();
        };
        let kinds = || [SendAction::Text, SendAction::Reply("peer".into()), SendAction::Reaction("peer".into()),
            SendAction::Edit("own".into()), SendAction::Unsend("own".into())];
        let mut request = 0;
        for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
            // Queued while the thread was in the inbox, run after it moved.
            file(&mut store, ThreadFolder::Inbox);
            shared.queue_encrypted_activity(THREAD.into(), Some("peer".into()), false);
            shared.queue_encrypted_activity(THREAD.into(), None, true);
            file(&mut store, folder);
            while let Some(command) = lock(&shared.e2ee.commands).pop_front() {
                let Command::Activity(job) = command else { panic!("only activity was queued") };
                assert_eq!(job.resolve(&shared, &store, &account), None, "{folder:?}");
            }
            for action in kinds() {
                request += 1;
                let job = SendJob { action, ..job(request, THREAD, "synthetic") };
                let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job);
                assert_eq!(state, E2eeSend::not_sent(HELD_THREAD), "{folder:?}");
            }
        }
        assert!(sender.calls.is_empty(), "the client was never involved");
        // A blocked person is refused the same way, from the inbox.
        file(&mut store, ThreadFolder::Inbox);
        shared.queue_encrypted_activity(THREAD.into(), None, true);
        store
            .set_blocked(&account, &[(PEER.to_owned(), true)])
            .unwrap();
        while let Some(command) = lock(&shared.e2ee.commands).pop_front() {
            let Command::Activity(job) = command else {
                panic!("only activity was queued")
            };
            assert_eq!(job.resolve(&shared, &store, &account), None);
        }
        for action in kinds() {
            request += 1;
            let job = SendJob {
                action,
                ..job(request, THREAD, "synthetic")
            };
            let state = execute_send(
                &mut sender,
                &mut store,
                &shared,
                &account,
                &mut sequence,
                &job,
            );
            assert_eq!(state, E2eeSend::not_sent(BLOCKED_THREAD));
        }
        assert!(sender.calls.is_empty(), "the client was never involved");
        store
            .set_blocked(&account, &[(PEER.to_owned(), false)])
            .unwrap();
        for folder in [ThreadFolder::Archived, ThreadFolder::Inbox] {
            file(&mut store, folder);
            request += 1;
            let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &job(request, THREAD, "synthetic"));
            assert_eq!(state, E2eeSend::Confirmed, "{folder:?}");
            shared.queue_encrypted_activity(THREAD.into(), None, true);
            let Some(Command::Activity(queued)) = lock(&shared.e2ee.commands).pop_front() else { panic!("queued") };
            assert!(queued.resolve(&shared, &store, &account).is_some(), "{folder:?}");
        }
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn quoted_send_checks_the_original_and_stores_only_a_confirmed_link() {
        let dir = scratch("quoted-send");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(false);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        assert_eq!(shared.queue_e2ee_reply(THREAD,"target","body"),None);
        shared.set_sending_allowed(true);
        assert_eq!(shared.queue_e2ee_reply(THREAD,"target"," "),None);
        assert_eq!(shared.queue_e2ee_reply(THREAD,"","body"),None);
        let mut sender = Scripted::new(SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut));
        let mut sequence = 100;
        store_message(&mut store,&account,"peer",THREAD,PEER,1);
        store_message(&mut store,&account,"own",THREAD,&account,2);
        store_message(&mut store,&account,"gone",THREAD,PEER,3);
        store_message(&mut store,&account,"different","plain",PEER,4);
        store_message(&mut store,&account,"stranger",THREAD,"303",5);
        store.apply_unsend(&account,"gone",PEER).unwrap();
        let mut reply = |sender:&mut Scripted,store:&mut InboxStore,id:&str| {
            let request = shared.queue_e2ee_reply(THREAD,id,"body").unwrap();
            let Some(Command::SendText(job)) = lock(&shared.e2ee.commands).pop_front() else {panic!()};
            assert_eq!(job.request,request);
            execute_send(sender,store,&shared,&account,&mut sequence,&job)
        };
        for target in ["gone","different","stranger","missing"] {
            assert_eq!(reply(&mut sender,&mut store,target),E2eeSend::not_sent(UNKNOWN_MESSAGE));
        }
        assert!(sender.calls.is_empty());
        assert!(matches!(reply(&mut sender,&mut store,"own"),E2eeSend::Unconfirmed {..}));
        let sent_id = "7000000000000000042";
        assert!(store.message(sent_id).unwrap().is_none());
        sender.outcome = SendOutcome::Confirmed(Confirmation { server_time:Some(1_700_000_020),server_id:None,devices_stale:false });
        assert_eq!(reply(&mut sender,&mut store,"peer"),E2eeSend::Confirmed);
        assert_eq!(sender.replies,[(PEER.into(),"own".into(),account.clone()),(PEER.into(),"peer".into(),PEER.into())]);
        assert_eq!(store.message_detail(sent_id).unwrap().reply.unwrap().message_id,"peer");
        assert!(!shared.status_json().contains("synthetic"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn received_quote_resolves_after_moving_the_reply_from_the_peer_key() {
        let dir = scratch("quoted-adopt");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store,&account,"original",THREAD,&account,1);
        let mut reply = incoming(Some(PEER),text("answer"));
        reply.reply_to = Some("original".into());
        let id = reply.message_id.clone();
        run(&mut store,&mut E2eeStatus::new(),&mut 10,vec![reply]);
        assert!(store.message_detail(&id).unwrap().reply.is_none());
        assert_eq!(adopt(&mut store,&account),Ok(1));
        assert_eq!(store.message_detail(&id).unwrap().reply.unwrap().message_id,"original");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_reaction_is_queued_only_on_the_terms_of_a_text() {
        let online = |allow: bool| { let shared = Shared::new(allow); lock(&shared.status).e2ee.phase = E2eePhase::Online; shared };
        // The switch is off: refused, nothing queued, whatever else is right.
        let off = online(false);
        assert_eq!(off.queue_e2ee_reaction(THREAD, "m1", "👍"), None);
        assert!(lock(&off.e2ee.commands).is_empty());
        // Not online, unusable ids or emoji.
        assert_eq!(Shared::new(true).queue_e2ee_reaction(THREAD, "m1", "👍"), None);
        let shared = online(true);
        for (thread, message, emoji) in [("", "m1", "👍"), (THREAD, "", "👍"), ("a\nb", "m1", "👍"), (THREAD, "m\n1", "👍"),
            (THREAD, "m1", "a\nb"), (THREAD, "m1", &"x".repeat(MAX_EMOJI_BYTES + 1))] {
            assert_eq!(shared.queue_e2ee_reaction(thread, message, emoji), None, "{thread:?} {message:?}");
        }
        // Accepted: one queued command that carries the target. An empty emoji (removal) is accepted too.
        let request = shared.queue_e2ee_reaction(THREAD, "m1", "👍").unwrap();
        let removal = shared.queue_e2ee_reaction(THREAD, "m1", "").unwrap();
        assert_ne!(request, removal);
        assert_eq!(state_of(&shared, request), E2eeSend::Queued);
        let Some(Command::SendText(queued)) = lock(&shared.e2ee.commands).pop_front() else { panic!("not queued") };
        assert_eq!((match &queued.action { SendAction::Reaction(id) => Some(id.as_str()), _=>None }, queued.text.as_str()), (Some("m1"), "👍"));
        // It counts against the same limit as texts.
        for _ in 0..MAX_PENDING_SENDS { let _ = shared.queue_e2ee_reaction(THREAD, "m1", "👍"); }
        assert_eq!(shared.queue_e2ee_reaction(THREAD, "m1", "👍"), None);
    }

    #[test]
    fn a_confirmed_reaction_is_sent_once_with_its_key_and_recorded() {
        let dir = scratch("react-confirmed");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store, &account, "m-peer", THREAD, PEER, 100);
        store_message(&mut store, &account, "m-own", THREAD, &account, 200);
        let shared = Shared::new(true);
        let confirmed = SendOutcome::Confirmed(Confirmation { server_time: Some(1_700_000_050), server_id: None, devices_stale: false });
        let mut sender = Scripted::new(confirmed);
        let mut sequence = 0;
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &reaction_job(1, THREAD, "m-peer", "👍")), E2eeSend::Confirmed);
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &reaction_job(2, THREAD, "m-own", "❤️")), E2eeSend::Confirmed);
        assert_eq!(sender.reactions.len(), 2, "one call each, no repeat");
        assert!(sender.calls.is_empty(), "never sent as text");
        let (peer, first) = &sender.reactions[0];
        assert_eq!((peer.as_str(), first.key.id.as_deref(), first.key.from_me, first.emoji.as_str()), (PEER, Some("m-peer"), Some(false), "👍"));
        assert_eq!(sender.reactions[1].1.key.from_me, Some(true));
        assert!(store.message_detail("m-peer").unwrap().reaction_summary().contains('👍'));
        // Removing it: an empty emoji goes out and clears the stored reaction.
        std::thread::sleep(Duration::from_millis(2));
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &reaction_job(3, THREAD, "m-peer", "")), E2eeSend::Confirmed);
        assert_eq!(sender.reactions[2].1.emoji, "");
        assert!(store.message_detail("m-peer").unwrap().reaction_summary().is_empty());
        assert_eq!(lock(&shared.status).e2ee.reacted, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reaction_that_did_not_leave_or_is_unconfirmed_is_not_recorded_and_bad_targets_never_reach_the_client() {
        let dir = scratch("react-refused");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store, &account, "m-peer", THREAD, PEER, 100);
        store_message(&mut store, &account, "m-plain", "plain", PEER, 300);
        let shared = Shared::new(true);
        let mut sequence = 0;
        let mut unconfirmed = Scripted::new(SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut));
        assert_eq!(execute_send(&mut unconfirmed, &mut store, &shared, &account, &mut sequence, &reaction_job(1, THREAD, "m-peer", "👍")),
            E2eeSend::Unconfirmed { reason: "timed_out" });
        assert!(store.message_detail("m-peer").unwrap().reaction_summary().is_empty());
        // Not stored, or stored in another thread: refused before the client is involved.
        let mut sender = Scripted::new(SendOutcome::NotSent(NotSentReason::BundleUnavailable));
        for (thread, target, expected) in [(THREAD, "nope", UNKNOWN_MESSAGE), (THREAD, "m-plain", UNKNOWN_MESSAGE),
            ("plain", "m-plain", NOT_ENCRYPTED), ("group", "m-peer", NOT_ONE_TO_ONE)] {
            assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &reaction_job(9, thread, target, "👍")), E2eeSend::not_sent(expected));
        }
        assert!(sender.reactions.is_empty());
        // A client that could not send it reports not sent and records nothing.
        assert!(matches!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &reaction_job(10, THREAD, "m-peer", "👍")), E2eeSend::NotSent { .. }));
        assert_eq!(sender.reactions.len(), 1);
        assert!(store.message_detail("m-peer").unwrap().reaction_summary().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edit_is_queued_only_on_the_terms_of_a_text() {
        let online = |allow: bool| { let shared = Shared::new(allow); lock(&shared.status).e2ee.phase = E2eePhase::Online; shared };
        // The switch is off: refused, nothing queued, whatever else is right.
        let off = online(false);
        assert_eq!(off.queue_e2ee_edit(THREAD, "m1", "new"), None);
        assert!(lock(&off.e2ee.commands).is_empty());
        // Not online, unusable ids, empty or oversized text.
        assert_eq!(Shared::new(true).queue_e2ee_edit(THREAD, "m1", "new"), None);
        let shared = online(true);
        for (thread, message, text) in [("", "m1", "new"), (THREAD, "", "new"), (THREAD, "m\n1", "new"),
            (THREAD, "m1", "   "), (THREAD, "m1", &"x".repeat(web_connector::MAX_TEXT_BYTES + 1))] {
            assert_eq!(shared.queue_e2ee_edit(thread, message, text), None, "{thread:?} {message:?}");
        }
        // Accepted: one queued command that carries the target and the new text.
        let request = shared.queue_e2ee_edit(THREAD, "m1", "new").unwrap();
        assert_eq!(state_of(&shared, request), E2eeSend::Queued);
        let Some(Command::SendText(queued)) = lock(&shared.e2ee.commands).pop_front() else { panic!("not queued") };
        assert_eq!((match &queued.action { SendAction::Edit(id) => Some(id.as_str()), _=>None }, queued.text.as_str()), (Some("m1"), "new"));
        // It counts against the same limit as texts.
        for _ in 0..MAX_PENDING_SENDS { let _ = shared.queue_e2ee_edit(THREAD, "m1", "new"); }
        assert_eq!(shared.queue_e2ee_edit(THREAD, "m1", "new"), None);
    }

    #[test]
    fn an_unsend_is_queued_only_on_the_terms_of_a_text() {
        let online = |allow: bool| { let shared = Shared::new(allow); lock(&shared.status).e2ee.phase = E2eePhase::Online; shared };
        let off = online(false);
        assert_eq!(off.queue_e2ee_unsend(THREAD, "m1"), None);
        assert!(lock(&off.e2ee.commands).is_empty());
        assert_eq!(Shared::new(true).queue_e2ee_unsend(THREAD, "m1"), None);
        let shared = online(true);
        for (thread, message) in [("", "m1"), (THREAD, ""), (THREAD, "m\n1")] {
            assert_eq!(shared.queue_e2ee_unsend(thread, message), None, "{thread:?} {message:?}");
        }
        let request = shared.queue_e2ee_unsend(THREAD, "m1").unwrap();
        assert_eq!(state_of(&shared, request), E2eeSend::Queued);
        let Some(Command::SendText(queued)) = lock(&shared.e2ee.commands).pop_front() else { panic!("not queued") };
        assert_eq!(match &queued.action { SendAction::Unsend(id) => Some(id.as_str()), _=>None }, Some("m1"));
        for _ in 0..MAX_PENDING_SENDS { let _ = shared.queue_e2ee_unsend(THREAD, "m1"); }
        assert_eq!(shared.queue_e2ee_unsend(THREAD, "m1"), None);
    }

    #[test]
    fn a_confirmed_edit_and_unsend_are_sent_once_with_their_key_and_recorded() {
        let dir = scratch("edit-unsend-confirmed");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store, &account, "m-peer", THREAD, PEER, 100);
        store_message(&mut store, &account, "m-own", THREAD, &account, 200);
        store_message(&mut store, &account, "m-own2", THREAD, &account, 300);
        let shared = Shared::new(true);
        let confirmed = SendOutcome::Confirmed(Confirmation { server_time: Some(1_700_000_050), server_id: None, devices_stale: false });
        let mut sender = Scripted::new(confirmed);
        let mut sequence = 0;
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &edit_job(1, THREAD, "m-own", "corrected")), E2eeSend::Confirmed);
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &unsend_job(2, THREAD, "m-own2")), E2eeSend::Confirmed);
        assert_eq!(sender.edits.len(), 1, "one edit call, no repeat");
        assert_eq!(sender.unsends.len(), 1, "one unsend call, no repeat");
        assert!(sender.calls.is_empty(), "never sent as text");
        let (peer, edit) = &sender.edits[0];
        assert_eq!((peer.as_str(), edit.key.id.as_deref(), edit.key.from_me, edit.new_text.text.as_str()), (PEER, Some("m-own"), Some(true), "corrected"));
        let (peer, revoke) = &sender.unsends[0];
        assert_eq!((peer.as_str(), revoke.key.id.as_deref(), revoke.key.from_me), (PEER, Some("m-own2"), Some(true)));
        // The inbox shows the edit and the unsend.
        assert!(store.message_detail("m-own").unwrap().edited);
        assert!(store.message_detail("m-own2").unwrap().unsent);
        assert_eq!(lock(&shared.status).e2ee.edited, 1);
        assert_eq!(lock(&shared.status).e2ee.unsent, 1);
        for request in [edit_job(3,THREAD,"m-own","corrected"), edit_job(4,THREAD,"m-own2","changed"),
                unsend_job(5,THREAD,"m-own2"), reaction_job(6,THREAD,"m-own2","👍")] {
            assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &request),
                E2eeSend::not_sent(UNKNOWN_MESSAGE));
        }
        assert_eq!((sender.edits.len(),sender.unsends.len(),sender.reactions.len()),(1,1,0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_edit_or_unsend_of_another_users_message_is_refused_before_the_client() {
        let dir = scratch("edit-unsend-refused");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store_message(&mut store, &account, "m-peer", THREAD, PEER, 100);
        store_message(&mut store, &account, "m-plain", "plain", PEER, 300);
        let shared = Shared::new(true);
        let mut sequence = 0;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation { server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        // Someone else's message in this thread: not yours to change.
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &edit_job(1, THREAD, "m-peer", "x")), E2eeSend::not_sent(NOT_YOUR_MESSAGE));
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &unsend_job(2, THREAD, "m-peer")), E2eeSend::not_sent(NOT_YOUR_MESSAGE));
        // Unknown here, or stored in another thread.
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &edit_job(3, THREAD, "nope", "x")), E2eeSend::not_sent(UNKNOWN_MESSAGE));
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &unsend_job(4, THREAD, "m-plain")), E2eeSend::not_sent(UNKNOWN_MESSAGE));
        // Not an encrypted one-to-one thread.
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &edit_job(5, "plain", "m-plain", "x")), E2eeSend::not_sent(NOT_ENCRYPTED));
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence, &unsend_job(6, "group", "m-peer")), E2eeSend::not_sent(NOT_ONE_TO_ONE));
        // None of it reached the client.
        assert!(sender.edits.is_empty() && sender.unsends.is_empty() && sender.calls.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_disconnect_retires_every_waiter_before_an_immediate_reconnect() {
        let shared = Shared::new(true);
        let now = std::time::Instant::now();
        let request = || shared.queue_download(THREAD.into(), "m".into(), now);
        assert!(request().is_none());
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let downloads: Vec<_> = (0..MAX_PENDING_DOWNLOADS).map(|_| request().unwrap()).collect();
        assert!(request().is_none());
        let sends: Vec<_> = (0..MAX_PENDING_SENDS).map(|_| shared.queue_e2ee_text(THREAD, "test").unwrap()).collect();
        shared.set_share_activity(true);
        shared.queue_encrypted_activity(THREAD.into(), None, true);
        let (reply, answer) = mpsc::channel();
        lock(&shared.e2ee.commands).push_back(Command::SignOut { timeout: Duration::from_secs(1), reply });
        {
            let queue = lock(&shared.e2ee.commands);
            for (i, id) in sends.iter().enumerate() {
                assert!(matches!(&queue[i], Command::SendText(job) if job.request == *id));
            }
            assert_eq!(queue.len(), MAX_PENDING_DOWNLOADS + MAX_PENDING_SENDS + 2);
        }
        lock(&shared.status).e2ee.phase = E2eePhase::Connecting;
        assert!(wait_to_reconnect(&shared, Duration::ZERO));
        assert_eq!(answer.try_recv(), Ok(SignOutOutcome::NotConnected));
        for id in sends { assert_eq!(state_of(&shared,id), E2eeSend::not_sent(NOT_CONNECTED)); }
        for rx in downloads { assert!(matches!(rx.try_recv(),Err(mpsc::TryRecvError::Disconnected))); }
        assert!(lock(&shared.e2ee.commands).is_empty());
        assert!(request().is_none());
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let old = request().unwrap();
        let _fresh = shared.queue_download(THREAD.into(), "m".into(), now + DOWNLOAD_WAIT).unwrap();
        assert!(matches!(old.try_recv(),Err(mpsc::TryRecvError::Disconnected)));
        assert_eq!(lock(&shared.e2ee.commands).len(), 1);
        let unsent = shared.queue_e2ee_text(THREAD, "test").unwrap();
        lock(&shared.status).e2ee.fail("closed");
        shared.retire_encrypted_commands();
        assert_eq!(lock(&shared.status).e2ee.phase, E2eePhase::Failed);
        assert_eq!(state_of(&shared,unsent), E2eeSend::not_sent(NOT_CONNECTED));
        assert!(lock(&shared.e2ee.commands).is_empty());
    }

    #[test]
    fn a_queued_send_does_not_survive_a_lost_connection_or_a_stop() {
        let shared = Shared::new(true);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let request = shared.queue_e2ee_text(THREAD, "synthetic").unwrap();
        // The connection is gone; the wait before the next attempt takes the command off the queue.
        lock(&shared.status).e2ee.phase = E2eePhase::Connecting;
        assert!(wait_to_reconnect(&shared, Duration::from_millis(30)));
        assert_eq!(state_of(&shared, request), E2eeSend::not_sent(NOT_CONNECTED));
        assert!(lock(&shared.e2ee.commands).is_empty(), "nothing is left to run after the reconnect");
        // The same while waiting for the registration tap.
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        let again = shared.queue_e2ee_text(THREAD, "synthetic").unwrap();
        lock(&shared.e2ee.commands).push_back(Command::Register);
        shared.e2ee.stop.store(true, Ordering::Release);
        assert!(!wait_for_tap(&shared));
        assert_eq!(lock(&shared.e2ee.commands).len(), 2, "a stopping session leaves the queue to be dropped with it");
        let _ = again;
    }

    #[test]
    fn the_send_status_is_bounded_and_content_free() {
        let mut status = E2eeStatus::new();
        for request in 0..(MAX_TRACKED_SENDS as u64 + 10) { status.track_send(request, E2eeSend::Confirmed); }
        assert_eq!(status.sends.len(), MAX_TRACKED_SENDS);
        assert_eq!(*status.sends.keys().next().unwrap(), 10);
        let json = status.to_value();
        assert_eq!(json["sends"].as_array().unwrap().len(), MAX_TRACKED_SENDS);
        assert_eq!(json["sends"][0], serde_json::json!({ "request": 10, "state": "confirmed", "reason": null, "code": null }));
    }

    // --- large files ------------------------------------------------------------------------

    use std::sync::Arc;

    fn large(kind: MediaKind, length: u64) -> LargeFile {
        let mut meta = upload(kind);
        meta.bytes = Zeroizing::new(Vec::new());
        LargeFile { meta, source: Box::new(std::io::empty()), length, directory: std::env::temp_dir(), forwarded: false, reply: None }
    }

    fn sending_shared() -> Arc<Shared> {
        let shared = Arc::new(Shared::new(true));
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        shared
    }

    /// An upload that runs until the test says how it ended.
    fn held_upload(shared: &Arc<Shared>, caption: &str) -> (Option<u64>, mpsc::Sender<Option<MediaStub>>) {
        let (end, wait) = mpsc::channel();
        let request = shared.queue_large_with(THREAD, caption, large(MediaKind::Video, 9_000_000),
            move |_, _, _| wait.recv().ok().flatten());
        (request, end)
    }

    fn uploaded() -> MediaStub {
        MediaStub { kind: Some(MediaKind::Video), transport_payload: b"synthetic".to_vec(), ..MediaStub::default() }
    }

    /// The worker holds the session until it is done with it.
    fn finish_upload(shared: &Arc<Shared>, end: &mpsc::Sender<Option<MediaStub>>, result: Option<MediaStub>) {
        let _ = end.send(result);
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while Arc::strong_count(shared) > 1 {
            assert!(std::time::Instant::now() < deadline, "the upload did not end");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn queued_sends(shared: &Shared) -> usize {
        lock(&shared.e2ee.commands).iter().filter(|c| matches!(c, Command::SendText(_))).count()
    }

    #[test]
    fn a_forwarded_text_and_file_are_marked_for_the_reader_and_here() {
        // The stand-in gives every send the same ID, so each has an inbox of its own.
        let fresh = |name: &str| { let dir = scratch(name); (inbox_for_sends(&dir), dir) };
        let shared = sending_shared();
        let account = ACCOUNT.to_string();
        let ran = |store: &mut InboxStore, sender: &mut Scripted| {
            let Some(Command::SendText(job)) = lock(&shared.e2ee.commands).pop_front() else { panic!("not queued") };
            execute_send(sender, store, &shared, &account, &mut 0, &job)
        };
        let forwarded = |store: &InboxStore| store.message_detail("7000000000000000042").unwrap().forwarded;
        for (name, file) in [("forwarded-text", None), ("forwarded-file", Some(upload(MediaKind::Image)))] {
            let (mut store, dir) = fresh(name);
            let mut sender = Scripted::new(confirmed_now());
            shared.enqueue(THREAD, "synthetic", file, true).unwrap();
            assert_eq!(ran(&mut store, &mut sender), E2eeSend::Confirmed);
            assert_eq!(sender.forwards, [true]);
            assert!(forwarded(&store));
            drop(store);
            let _ = std::fs::remove_dir_all(dir);
        }
        // Pictures sent together are known as such here too.
        let (mut store, dir) = fresh("sent-set");
        let mut file = upload(MediaKind::Image);
        file.set = messenger_protocol::e2ee_message::PhotoSet::new("SET", 3, 2);
        shared.enqueue(THREAD, "", Some(file), false).unwrap();
        assert_eq!(ran(&mut store, &mut Scripted::new(confirmed_now())), E2eeSend::Confirmed);
        assert_eq!(store.message_detail("7000000000000000042").unwrap().set, Some(("SET".to_owned(), 2)));
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
        let (mut store, dir) = fresh("forwarded-large");
        // A large one keeps the mark across its upload.
        let mut file = large(MediaKind::Video, 9_000_000);
        file.forwarded = true;
        shared.queue_large_with(THREAD, "", file, |_, _, _| Some(uploaded())).unwrap();
        finish_upload(&shared, &mpsc::channel().0, None);
        let mut sender = Scripted::new(confirmed_now());
        assert_eq!(ran(&mut store, &mut sender), E2eeSend::Confirmed);
        assert!(sender.forwards == [true] && forwarded(&store));
        // One of our own says nothing, and a view-once file is never passed on.
        shared.queue_e2ee_text(THREAD, "synthetic").unwrap();
        ran(&mut store, &mut sender);
        assert_eq!(sender.forwards, [true, false]);
        let mut once = upload(MediaKind::Image);
        once.view_once = true;
        assert_eq!(shared.enqueue(THREAD, "", Some(once), true), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_linked_text_is_kept_with_its_card() {
        let dir = scratch("linked");
        let mut store = inbox_for_sends(&dir);
        let account = ACCOUNT.to_string();
        let shared = sending_shared();
        store_message(&mut store, &account, "theirs", THREAD, PEER, 1);
        let linked = |width: u32, reply: Option<&str>| Linked {
            card: Share { target_type: 2000, title: Some("Title".into()), actions: vec![(Some("https://example.org/a".into()), None)],
                message_text: reply.map(|_| "see example.org/a".into()), ..Share::default() },
            picture: Some(Upload { width, ..upload(MediaKind::Image) }), reply: reply.map(str::to_owned) };
        let mut sender = Scripted::new(confirmed_now());
        let mut ran = |store: &mut InboxStore, sender: &mut Scripted, linked| {
            shared.queue_e2ee_linked(THREAD, "see example.org/a", linked).unwrap();
            let Some(Command::SendText(job)) = lock(&shared.e2ee.commands).pop_front() else { panic!("not queued") };
            execute_send(sender, store, &shared, &account, &mut 0, &job)
        };
        assert_eq!(ran(&mut store, &mut sender, linked(4, Some("missing"))), E2eeSend::not_sent(UNKNOWN_MESSAGE));
        assert!(sender.cards.is_empty());
        assert_eq!(ran(&mut store, &mut sender, linked(4, Some("theirs"))), E2eeSend::Confirmed);
        assert_eq!(sender.cards[0].0.preview.as_deref(), Some(&b"descriptor"[..]));
        assert_eq!(sender.cards[0].1, Some(("theirs".to_owned(), PEER.to_owned())));
        let kept = store.message_detail("7000000000000000042").unwrap();
        assert_eq!(kept.reply.unwrap().message_id, "theirs");
        let card = kept.card.unwrap();
        assert_eq!((card.title.as_str(), card.host.as_str(), card.sealed, card.shared), ("Title", "example.org", true, false));
        assert_eq!(store.message("7000000000000000042").unwrap().unwrap().body, "see example.org/a");
        // Without its picture the message still goes. A link alone is kept as others see it: the card only.
        sender.outcome = confirmed_now();
        store_message(&mut store, &account, "between", THREAD, PEER, 3);
        assert_eq!(ran(&mut store, &mut sender, linked(0, None)), E2eeSend::Confirmed);
        assert_eq!(sender.cards[1].0.preview, None);
        assert_eq!(shared.queue_e2ee_linked(THREAD, " ", linked(4, None)), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_and_a_place_reply_to_a_live_message_of_the_same_chat() {
        let dir = scratch("file-reply");
        let mut store = inbox_for_sends(&dir);
        let account = ACCOUNT.to_string();
        let shared = sending_shared();
        store_message(&mut store, &account, "theirs", THREAD, PEER, 1);
        store_message(&mut store, &account, "gone", THREAD, PEER, 2);
        store_message(&mut store, &account, "elsewhere", "plain", PEER, 3);
        store.apply_unsend(&account, "gone", PEER).unwrap();
        let ran = |store: &mut InboxStore, sender: &mut Scripted| {
            let Some(Command::SendText(job)) = lock(&shared.e2ee.commands).pop_front() else { panic!("not queued") };
            execute_send(sender, store, &shared, &account, &mut 0, &job)
        };
        let mut sender = Scripted::new(confirmed_now());
        assert_eq!(shared.enqueue_reply(THREAD, "", upload(MediaKind::Image), String::new()), None);
        for target in ["gone", "elsewhere", "missing"] {
            shared.enqueue_reply(THREAD, "", upload(MediaKind::Image), target.into()).unwrap();
            assert_eq!(ran(&mut store, &mut sender), E2eeSend::not_sent(UNKNOWN_MESSAGE), "{target}");
        }
        assert!(sender.calls.is_empty() && sender.quotes.is_empty(), "nothing is uploaded for it");
        shared.enqueue_reply(THREAD, "words", upload(MediaKind::Image), "theirs".into()).unwrap();
        assert_eq!(ran(&mut store, &mut sender), E2eeSend::Confirmed);
        let quoted = Some(("theirs".to_owned(), PEER.to_owned()));
        assert_eq!(sender.quotes, [quoted.clone()]);
        assert_eq!(store.message_detail("7000000000000000042").unwrap().reply.unwrap().message_id, "theirs");
        // A large one keeps it across the upload, a place has it too, and the next file has none.
        let mut file = large(MediaKind::Video, 9_000_000);
        file.reply = Some("theirs".into());
        shared.queue_large_with(THREAD, "", file, |_, _, _| Some(uploaded())).unwrap();
        finish_upload(&shared, &mpsc::channel().0, None);
        ran(&mut store, &mut sender);
        shared.queue_e2ee_location(THREAD, 1.0, 2.0, Some("theirs".into())).unwrap();
        assert_eq!(ran(&mut store, &mut sender), E2eeSend::Confirmed);
        assert_eq!(store.message_detail("7000000000000000046").unwrap().reply.unwrap().message_id, "theirs");
        shared.enqueue(THREAD, "", Some(upload(MediaKind::Image)), false).unwrap();
        ran(&mut store, &mut sender);
        assert_eq!(sender.quotes, [quoted.clone(), quoted.clone(), quoted, None]);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_large_file_is_uploaded_once_and_then_sent_once() {
        let dir = scratch("large-send");
        let mut store = inbox_for_sends(&dir);
        let shared = sending_shared();
        let (request, end) = held_upload(&shared, "synthetic words");
        let request = request.unwrap();
        assert_eq!(state_of(&shared, request), E2eeSend::Sending);
        assert_eq!(shared.upload_progress(request), Some((0, 0)));
        // One at a time, and texts still go while it runs.
        assert_eq!(held_upload(&shared, "").0, None);
        assert_eq!(queued_sends(&shared), 0, "no message before the upload ended");

        finish_upload(&shared, &end, Some(uploaded()));
        assert_eq!(state_of(&shared, request), E2eeSend::Queued);
        assert_eq!(shared.upload_progress(request), None);
        assert!(!shared.cancel_upload(request), "past giving up");
        let Some(Command::SendText(job)) = lock(&shared.e2ee.commands).pop_front() else { panic!("not queued") };
        assert!(queued_sends(&shared) == 0 && job.request == request);

        let mut sender = Scripted::new(confirmed_now());
        let mut sequence = 100;
        let state = execute_send(&mut sender, &mut store, &shared, &ACCOUNT.to_string(), &mut sequence, &job);
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(sender.calls, [(PEER.to_owned(), "synthetic words".len())]);
        assert_eq!(store.message(SENT).unwrap().unwrap().body, "synthetic words");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_stops_an_upload_means_it_is_never_sent() {
        type Stop = fn(&Arc<Shared>, u64);
        let cases: [(Stop, (&str, u32)); 6] = [
            (|shared, request| assert!(shared.cancel_upload(request)), CANCELLED),
            (|shared, _| shared.retire_encrypted_commands(), NOT_CONNECTED),
            (|shared, _| shared.set_sending_allowed(false), NOT_CONNECTED),
            (|shared, _| shared.stop.store(true, Ordering::Release), NOT_CONNECTED),
            (|shared, _| lock(&shared.status).e2ee.phase = E2eePhase::Connecting, NOT_CONNECTED),
            (|shared, _| shared.e2ee.finished.store(true, Ordering::Release), NOT_CONNECTED),
        ];
        for (case, (stop, why)) in cases.into_iter().enumerate() {
            let shared = sending_shared();
            let (request, end) = held_upload(&shared, "");
            let request = request.unwrap();
            stop(&shared, request);
            // The upload finishing afterwards, even well, changes nothing; nor does a reconnect.
            if case == 1 { lock(&shared.status).e2ee.phase = E2eePhase::Online; }
            finish_upload(&shared, &end, Some(uploaded()));
            assert_eq!(state_of(&shared, request), E2eeSend::not_sent(why), "case {case}");
            assert_eq!(queued_sends(&shared), 0, "case {case}");
            assert_eq!(shared.upload_progress(request), None, "case {case}");
        }
        // The upload itself failing.
        let shared = sending_shared();
        let (request, end) = held_upload(&shared, "");
        finish_upload(&shared, &end, None);
        assert_eq!(state_of(&shared, request.unwrap()), E2eeSend::not_sent(UPLOAD_FAILED));
        assert_eq!(queued_sends(&shared), 0);
    }

    #[test]
    fn a_large_send_needs_the_same_permission_and_a_usable_size() {
        let refused = |shared: &Arc<Shared>, thread: &str, caption: &str, file: LargeFile| {
            let queued = shared.queue_large_with(thread, caption, file, |_, _, _| panic!("uploaded"));
            assert_eq!(queued, None);
            assert!(lock(&shared.uploads).is_empty() && lock(&shared.status).e2ee.sends.is_empty());
        };
        let off = Arc::new(Shared::new(false));
        lock(&off.status).e2ee.phase = E2eePhase::Online;
        refused(&off, THREAD, "", large(MediaKind::Video, 9));
        refused(&Arc::new(Shared::new(true)), THREAD, "", large(MediaKind::Video, 9));
        let shared = sending_shared();
        refused(&shared, "", "", large(MediaKind::Video, 9));
        refused(&shared, THREAD, "", large(MediaKind::Video, 0));
        refused(&shared, THREAD, "", large(MediaKind::Video, media::MAX_LARGE_SEND + 1));
        refused(&shared, THREAD, "  ", large(MediaKind::Video, 9));
        refused(&shared, THREAD, "words", large(MediaKind::Document, 9));
        // Nobody to ask where to upload to.
        assert!(Shared::new(true).media_connection().is_none());
    }

    #[test]
    fn a_confirmed_place_goes_once_to_an_encrypted_chat_and_is_saved_as_the_same_card() {
        use messenger_core::sqlite::inbox::{InboxReader, PageRequest};
        let dir = scratch("send-location");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let mut sequence = 100;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation {
            server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        let place = || SendAction::Location(Point::new(-10.25, 106.5).unwrap());
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
            &SendJob { action: place(), ..job(1, "plain", "") });
        assert_eq!(state, E2eeSend::not_sent(NOT_ENCRYPTED));
        assert!(sender.places.is_empty());
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
            &SendJob { action: place(), ..job(2, THREAD, "") });
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(sender.places, [(PEER.to_owned(), Point::new(-10.25, 106.5).unwrap())]);
        assert!(sender.calls.is_empty());
        let page = InboxReader::default()
            .conversation_page(&dir.join("inbox.sqlite"), &account, PageRequest::History(THREAD), None, 10).unwrap();
        let detail = &page.details["7000000000000000046"];
        assert_eq!(detail.kind, MessageKind::Location);
        let saved = detail.place.as_ref().unwrap();
        assert_eq!((saved.latitude_e7, saved.longitude_e7, saved.live, saved.name.as_str()),
            (-102_500_000, 1_065_000_000, false, ""));

        // An unconfirmed send saves nothing and is not repeated.
        sender.outcome = SendOutcome::Unconfirmed(messenger_e2ee::send::UnconfirmedReason::TimedOut);
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
            &SendJob { action: place(), ..job(3, THREAD, "") });
        assert_eq!(state, E2eeSend::Unconfirmed { reason: "timed_out" });
        assert_eq!(sender.places.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_answer_to_a_note_or_story_is_sent_once_and_saved_as_what_it_says() {
        let dir = scratch("send-note-reply");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let mut sequence = 100;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation {
            server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        let note = || SendAction::NoteReply(Box::new(NoteReply { quoted: "the note".into(), ends_ms: 9_000 }));
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
            &SendJob { action: note(), ..job(1, THREAD, "an answer") });
        assert_eq!(state, E2eeSend::Confirmed);
        assert_eq!(sender.notes, [(PEER.to_owned(), "an answer".to_owned(), "the note".to_owned(), 9_000)]);
        assert_eq!(store.message(SENT).unwrap().unwrap().body, "an answer");
        sender.outcome = SendOutcome::Unconfirmed(messenger_e2ee::send::UnconfirmedReason::TimedOut);
        let state = execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
            &SendJob { action: note(), ..job(2, THREAD, "an answer") });
        assert_eq!(state, E2eeSend::Unconfirmed { reason: "timed_out" });
        assert_eq!(sender.notes.len(), 2, "never repeated");
        let _ = std::fs::remove_dir_all(dir);

        let shared = Shared::new(true);
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        assert!(shared.queue_e2ee_note_reply(THREAD, "x", NoteReply { quoted: String::new(), ends_ms: 1 }).is_none());
        assert!(shared.queue_e2ee_note_reply(THREAD, " ", NoteReply { quoted: "a".into(), ends_ms: 1 }).is_none());
        assert!(shared.queue_e2ee_note_reply(THREAD, "x", NoteReply { quoted: "a".into(), ends_ms: 1 }).is_some());
    }

    #[test]
    fn an_answer_to_a_story_says_so_whoever_sent_it() {
        use messenger_core::sqlite::inbox::{InboxReader, PageRequest};
        let dir = scratch("story-answer");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let mut sequence = 100;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation {
            server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        let card = || Share { target_type: messenger_protocol::e2ee_message::share::STORY_REPLY, message_text: Some("nice".into()),
            story: Some(messenger_protocol::e2ee_message::share::Story { card: "55".into(), expires: 900, sent_with: "x".into() }), ..Share::default() };
        let action = SendAction::Linked(Box::new(Linked { card: card(), picture: None, reply: None }));
        assert_eq!(execute_send(&mut sender, &mut store, &shared, &account, &mut sequence,
            &SendJob { action, ..job(1, THREAD, "nice") }), E2eeSend::Confirmed);
        let row = InboxMessage { id: "theirs".into(), thread_id: THREAD.into(), sender_id: PEER.into(), body: "nice".into(),
            timestamp_ms: 1_700_000_000_000 };
        web_connector::persist_expiring(&mut store, &account, &[], &[row], (&[], 0), &mut sequence, "e2ee").unwrap();
        let content = Content::Share(card());
        web_connector::cards::save(&mut store, &account, &[web_connector::cards::Received { thread: THREAD.into(), id: "theirs".into(),
            card: web_connector::cards::sealed(&content).unwrap().0,
            story: web_connector::cards::story(&content).map(|id| (id.into(), PEER.into())) }]);
        let page = InboxReader::default()
            .conversation_page(&dir.join("inbox.sqlite"), &account, PageRequest::History(THREAD), None, 10).unwrap();
        for (id, line) in [(SENT, "You replied to their story"), ("theirs", "Replied to your story")] {
            assert_eq!(page.details[id].reply_line.as_deref(), Some(line));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_bump_names_the_author_and_is_saved_as_a_row_that_points_at_the_message() {
        use messenger_core::sqlite::inbox::{InboxReader, PageRequest};
        let dir = scratch("send-bump");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        let shared = Shared::new(true);
        let mut sequence = 100;
        let mut sender = Scripted::new(SendOutcome::Confirmed(Confirmation {
            server_time: Some(1_700_000_050), server_id: None, devices_stale: false }));
        let message = |id: &str, who: &str| InboxMessage { id: id.into(), thread_id: THREAD.into(), sender_id: who.into(),
            body: "hello".into(), timestamp_ms: 1_700_000_000_000 };
        web_connector::persist_expiring(&mut store, &account, &[], &[message("theirs", PEER), message("mine", &account)],
            (&[], 0), &mut sequence, "e2ee").unwrap();
        let mut bump = |request, target: &str, sender: &mut Scripted, store: &mut InboxStore| execute_send(sender, store, &shared,
            &account, &mut sequence, &SendJob { action: SendAction::Bump(target.into()), ..job(request, THREAD, "") });
        assert_eq!(bump(1, "nobody", &mut sender, &mut store), E2eeSend::not_sent(UNKNOWN_MESSAGE));
        assert!(sender.bumps.is_empty());
        assert_eq!(bump(2, "mine", &mut sender, &mut store), E2eeSend::Confirmed);
        assert_eq!(bump(3, "theirs", &mut sender, &mut store), E2eeSend::Confirmed);
        let key = |author: &str, id: &str, own| MessageKey { remote_jid: Some(format!("{author}@msgr")), from_me: Some(own),
            id: Some(id.into()), participant: None };
        assert_eq!(sender.bumps, [(PEER.to_owned(), key(&account, "mine", true)), (PEER.to_owned(), key(PEER, "theirs", false))]);
        let page = InboxReader::default()
            .conversation_page(&dir.join("inbox.sqlite"), &account, PageRequest::History(THREAD), None, 10).unwrap();
        let detail = &page.details["7000000000000000047"];
        assert_eq!(detail.kind, MessageKind::Bumped);
        assert!(detail.reply.is_some(), "it points at the message");

        sender.outcome = SendOutcome::Unconfirmed(messenger_e2ee::send::UnconfirmedReason::TimedOut);
        assert_eq!(bump(4, "theirs", &mut sender, &mut store), E2eeSend::Unconfirmed { reason: "timed_out" });
        assert_eq!(sender.bumps.len(), 3, "never repeated");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_place_is_queued_only_with_sending_on_a_connection_and_a_real_point() {
        let off = Shared::new(false);
        lock(&off.status).e2ee.phase = E2eePhase::Online;
        assert_eq!(off.queue_e2ee_location(THREAD, 1.0, 2.0, None), None, "sending off");
        let shared = Shared::new(true);
        assert_eq!(shared.queue_e2ee_location(THREAD, 1.0, 2.0, None), None, "not connected");
        lock(&shared.status).e2ee.phase = E2eePhase::Online;
        for (latitude, longitude) in [(0.0, 0.0), (f64::NAN, 1.0), (91.0, 0.0), (0.0, 181.0)] {
            assert_eq!(shared.queue_e2ee_location(THREAD, latitude, longitude, None), None);
        }
        assert_eq!(shared.queue_e2ee_location("", 1.0, 2.0, None), None);
        assert!(shared.queue_e2ee_location(THREAD, 1.0, 2.0, None).is_some());
        assert_eq!(shared.take_commands(), 1);
    }

    #[test]
    fn group_notices_leave_lines_once_and_change_nothing_else() {
        use messenger_core::sqlite::inbox::{ContactName, InboxReader, PageRequest, ParticipantChange, ThreadMeta};
        use messenger_e2ee::group_notice::GroupEvent;
        const GROUP: &str = "2234567890123456";
        const BEN: &str = "100000000000003";
        let dir = scratch("group-lines");
        let account = ACCOUNT.to_string();
        let mut store = inbox_for_sends(&dir);
        store.upsert_threads(&account, &[ThreadMeta { thread_id: GROUP.into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 5_000, unread_count: Some(2), has_messages: true }]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: GROUP.into(), contact_id: who.into() };
        store.apply_participants(&account, &[add(&account), add(PEER)]).unwrap();
        store.upsert_contacts(&account, &[ContactName { contact_id: PEER.into(), name: Some("Ann".into()) }]).unwrap();
        store_message(&mut store, &account, "m1", GROUP, PEER, 5_000);
        let shared = Shared::new(true);
        let notice = |group: &str, id: &str, actor: &str, changes: Vec<GroupEvent>| ClientEvent::Group(Box::new(GroupNotice {
            group: group.into(), id: id.into(), actor: actor.into(), timestamp: 1_700_000_000,
            changes: changes.into_iter().enumerate().collect() }));
        let mut sequence = 100;
        let mut pump = |store: &mut InboxStore, event: ClientEvent| {
            let mut incoming = Incoming::default();
            absorb(&mut lock(&shared.status).e2ee, event, 1_700_000_001_000, &mut incoming);
            assert!(!incoming.is_empty());
            save_incoming(store, &account, &mut sequence, incoming).unwrap()
        };
        let summary = || InboxReader::default()
            .thread_summaries_page(&dir.join("inbox.sqlite"), &account, None, 20).unwrap()
            .rows.into_iter().find(|row| row.thread.thread_id == GROUP).unwrap();
        let before = summary();

        let added = || notice(GROUP, "n1", PEER, vec![GroupEvent::Added(vec![BEN.into()]),
            GroupEvent::Renamed("Trip".into())]);
        let saved = pump(&mut store, added());
        assert!(saved.lined && !saved.unlined && saved.inserted == 0);
        // Delivered again: nothing new.
        assert!(!pump(&mut store, added()).lined);
        assert!(pump(&mut store, notice(GROUP, "n2", &account, vec![GroupEvent::Left])).lined);

        let page = InboxReader::default()
            .conversation_page(&dir.join("inbox.sqlite"), &account, PageRequest::History(GROUP), None, 10).unwrap();
        let mut lines: Vec<(&str, u64)> = page.page.received.messages.iter()
            .filter(|m| page.details.get(&m.id).is_some_and(|d| d.event))
            .map(|m| (m.body.as_str(), m.timestamp_ms)).collect();
        lines.sort();
        assert_eq!(lines, [("Ann added someone to the group.", 1_700_000_000_000),
            ("Ann named the group Trip.", 1_700_000_000_000), ("You left the group.", 1_700_000_000_000)]);
        let after = summary();
        assert_eq!(after.latest.map(|p| p.excerpt), before.latest.map(|p| p.excerpt));
        assert_eq!((after.thread.unread_count, after.thread.last_activity_ms),
            (before.thread.unread_count, before.thread.last_activity_ms));

        // A plain chat's lines come from the web session; a line that cannot be stored costs only itself.
        assert!(!pump(&mut store, notice("plain", "n3", PEER, vec![GroupEvent::Left])).lined);
        let broken = pump(&mut store, notice(GROUP, "n4", "bad\nid", vec![GroupEvent::Left]));
        assert!(broken.unlined && !broken.lined);
        let _ = std::fs::remove_dir_all(dir);
    }
}
