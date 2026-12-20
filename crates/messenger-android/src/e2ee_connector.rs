//! The end-to-end encrypted chat client inside the web session.
//!
//! One extra thread, started after the web session has loaded its bootstrap page. It reuses
//! that page and the same cookies. The device state lives in an encrypted file
//! ([`crate::e2ee_store`]). Nothing here registers a device unless Java asks for it, once, after
//! the person tapped the button. Nothing here sends a message.
//!
//! Java sees only [`E2eeStatus`]: a phase, a registered flag, counters, one error code and a few
//! short error details. Message text never leaves this module except into the inbox database.

use crate::{
    e2ee_store::{EncryptedFileStore, KEY_BYTES, StoreFailure},
    web_connector::{self, Shared, lock},
};
use messenger_core::sqlite::inbox::{InboxMessage, InboxStore};
use messenger_e2ee::{
    client::{Client, ClientConfig, ClientError},
    device::{DeviceState, RegistrationStatus},
    diagnostics::Phase as ClientPhase,
    events::{ClientClose, ClientEvent, DecryptFailed, IncomingMessage},
    failure::Action,
    http::ReqwestPost,
    prekeys::Activity,
    registration::{CatRefresh, RegistrationError, RegistrationOptions, WebSession, refresh_cat, register},
};
use messenger_protocol::{
    e2ee_message::Content,
    web_session::{BootstrapPage, WebHost, WebSessionCookies},
};
use rand::rngs::OsRng;
use std::{
    collections::VecDeque,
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
const MAX_ERROR_DETAIL_BYTES: usize = 200;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_ID_BYTES: usize = 512;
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

/// Content-free progress of the encrypted client.
#[derive(Debug)]
pub(crate) struct E2eeStatus {
    pub(crate) phase: E2eePhase,
    pub(crate) registered: bool,
    pub(crate) error: Option<&'static str>,
    /// Messages written to the inbox.
    pub(crate) saved: u64,
    pub(crate) decrypt_failures: u64,
    /// Connection attempts after the first, from closes and failed connects alike.
    pub(crate) reconnects: u64,
    /// Messages with no thread to put them in.
    pub(crate) unmapped: u64,
    /// Edits, revokes, reactions, media and anything else counted but not stored.
    pub(crate) other: u64,
    pub(crate) error_details: Vec<String>,
}

impl E2eeStatus {
    pub(crate) fn new() -> Self {
        Self { phase: E2eePhase::Off, registered: false, error: None, saved: 0, decrypt_failures: 0, reconnects: 0,
            unmapped: 0, other: 0, error_details: Vec::new() }
    }

    pub(crate) fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "phase": self.phase.name(), "registered": self.registered, "error": self.error,
            "saved": self.saved, "decrypt_failures": self.decrypt_failures, "reconnects": self.reconnects, "unmapped": self.unmapped,
            "other": self.other, "error_details": self.error_details,
        })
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
}

/// Cross-thread control for the encrypted client.
pub(crate) struct E2eeControl {
    commands: Mutex<VecDeque<Command>>,
    pub(crate) stop: AtomicBool,
    pub(crate) finished: AtomicBool,
    store: Mutex<Option<EncryptedFileStore>>,
}

impl E2eeControl {
    pub(crate) fn new() -> Self {
        Self { commands: Mutex::new(VecDeque::new()), stop: AtomicBool::new(false), finished: AtomicBool::new(false),
            store: Mutex::new(None) }
    }
}

impl Shared {
    /// Accepts the registration request only when the device is not registered and no request is
    /// pending. The phase moves to `registering` at once, so a second tap is refused.
    pub(crate) fn request_e2ee_registration(&self) -> bool {
        let mut status = lock(&self.status);
        if status.e2ee.phase != E2eePhase::NotRegistered || self.e2ee.finished.load(Ordering::Acquire) { return false; }
        status.e2ee.phase = E2eePhase::Registering;
        status.e2ee.error = None;
        drop(status);
        lock(&self.e2ee.commands).push_back(Command::Register);
        true
    }
}

impl Shared {
    /// Explicit sign-out: remove the device from the account when it is registered and connected,
    /// then stop the thread and erase the local state. A failed removal is reported in the result
    /// and never blocks the local erase. Blocks for up to `timeout` plus a few seconds; call it
    /// from a worker thread.
    pub(crate) fn sign_out_e2ee(&self, timeout: Duration, slack: Duration) -> i32 {
        let (registered, online) = {
            let status = lock(&self.status);
            (status.e2ee.registered, status.e2ee.phase == E2eePhase::Online)
        };
        let outcome = if !registered {
            SignOutOutcome::NotApplicable
        } else if !online || self.e2ee.finished.load(Ordering::Acquire) {
            SignOutOutcome::NotConnected
        } else {
            let (reply, answer) = mpsc::channel();
            lock(&self.e2ee.commands).push_back(Command::SignOut { timeout, reply });
            answer.recv_timeout(timeout + slack).unwrap_or(SignOutOutcome::NoAnswer)
        };
        let store = lock(&self.e2ee.store).clone();
        let mut erased = true;
        if let Some(store) = store {
            self.e2ee.stop.store(true, Ordering::Release);
            let deadline = std::time::Instant::now() + STOP_WAIT;
            while !self.e2ee.finished.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            erased = store.erase().is_ok();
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
    let worker = std::sync::Arc::clone(&shared);
    if std::thread::Builder::new().name("e2ee-session".into()).spawn(move || {
        run(start, &worker);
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

/// What one decrypted message becomes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Mapped {
    Save(InboxMessage),
    /// No usable thread key: the chat could not be tied to a conversation.
    Unmapped,
    /// Not stored: edits, revokes, reactions, media, empty or oversized text, unusable ids.
    Other,
}

fn usable_id(id: &str) -> bool { !id.is_empty() && id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control) }

/// Text with a thread key becomes an inbox message. The thread key is the chat JID's user part.
/// For a one-to-one chat that is the other person's account ID, not the LightSpeed thread key of
/// the same conversation, so the message is stored under a key with no thread row until
/// [`adopt`] moves it into its encrypted thread. Anything else is only counted.
pub(crate) fn map_message(message: &IncomingMessage, now_ms: u64) -> Mapped {
    let Some(thread) = message.thread_key.as_deref().filter(|key| usable_id(key)) else { return Mapped::Unmapped };
    let text = match &message.content {
        Content::Text(_) | Content::ExtendedText(_) => message.content.plain_text(),
        // Edits, revokes and reactions are counted until the inbox can apply them.
        Content::Edit(_) | Content::Revoke(_) | Content::Reaction(_) | Content::Media(_) | Content::Unsupported(_) => None,
    };
    let Some(text) = text.filter(|text| !text.is_empty() && text.len() <= MAX_BODY_BYTES) else { return Mapped::Other };
    let sender = message.sender.user.as_str();
    if !usable_id(&message.message_id) || !usable_id(sender) { return Mapped::Other; }
    let timestamp_ms = message.timestamp.map_or(now_ms, |seconds| seconds.saturating_mul(1000));
    Mapped::Save(InboxMessage { id: message.message_id.clone(), thread_id: thread.to_owned(), sender_id: sender.to_owned(),
        body: text.to_owned(), timestamp_ms })
}

/// Folds one client event into the status and collects messages to save. Open and close are the
/// caller's business.
pub(crate) fn absorb(status: &mut E2eeStatus, event: ClientEvent, now_ms: u64, out: &mut Vec<InboxMessage>) {
    match event {
        ClientEvent::Message(message) => match map_message(&message, now_ms) {
            Mapped::Save(saved) => out.push(saved),
            Mapped::Unmapped => status.unmapped += 1,
            Mapped::Other => status.other += 1,
        },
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

/// One message per id: a later copy replaces an earlier one, as in the web connector.
pub(crate) fn dedupe(messages: Vec<InboxMessage>) -> Vec<InboxMessage> {
    let mut seen = std::collections::HashSet::new();
    let mut latest: Vec<InboxMessage> = messages.into_iter().rev().filter(|m| seen.insert(m.id.clone())).collect();
    latest.reverse();
    latest
}

/// Drops messages that adoption already moved: the same id is stored under another thread with
/// the same content. A redelivered copy would otherwise conflict with the moved row.
pub(crate) fn without_moved(messages: Vec<InboxMessage>, stored: impl Fn(&str) -> Option<InboxMessage>) -> Vec<InboxMessage> {
    messages.into_iter().filter(|message| !stored(&message.id).is_some_and(|old|
        old.thread_id != message.thread_id && InboxMessage { thread_id: message.thread_id.clone(), ..old } == *message)).collect()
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

fn now_ms() -> u64 {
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
        match lock(&shared.e2ee.commands).pop_front() {
            Some(Command::Register) => return true,
            Some(Command::SignOut { reply, .. }) => { let _ = reply.send(SignOutOutcome::NotApplicable); }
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
    /// Give up with this code. A removed device is never registered again on its own.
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

/// A current token. `force` refreshes even a valid one. Records the failure and gives `None` when
/// there is no usable token: a refresh that fails matters only if the token it would replace is gone.
fn fresh_cat(shared: &Shared, http: &ReqwestPost, web: &mut WebSession, force: bool) -> Option<Zeroizing<String>> {
    let now = unix_now();
    let expired = force || web.cat().is_none_or(|cat| cat.is_expired(now));
    match refresh_cat(http, web, now, expired) {
        Ok(CatRefresh::Refreshed) | Ok(CatRefresh::NotNeeded) => {}
        Err(_) if !expired => {}
        Err(_) => { fail(shared, "token_refresh"); return None; }
    }
    let cat = web.cat().map(|cat| Zeroizing::new(cat.as_str().to_owned()));
    if cat.is_none() { fail(shared, "no_token"); }
    cat
}

/// Waits `total` in short slices. Returns `false` when the session is stopping. A sign-out asked
/// for meanwhile is answered as "not connected", as when the phase is not online.
fn wait_to_reconnect(shared: &Shared, total: Duration) -> bool {
    let deadline = std::time::Instant::now() + total;
    loop {
        if stopping(shared) { lock(&shared.status).e2ee.phase = E2eePhase::Off; return false; }
        let command = lock(&shared.e2ee.commands).pop_front();
        if let Some(Command::SignOut { reply, .. }) = command { let _ = reply.send(SignOutOutcome::NotConnected); }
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
}

/// Connects, and connects again after any close the server's own advice allows, until the session
/// stops, the device is signed out or removed, or something that waiting will not fix happens.
/// Device state is reloaded from the store for each attempt: the client consumes the state it is
/// given and saves it as it goes, so the stored copy is the current one.
fn connect_and_run(shared: &Shared, state: DeviceState, store: EncryptedFileStore, web: &mut WebSession,
    http: &ReqwestPost, account: &str, inbox: &std::path::Path) {
    let account_id = state.account_id();
    let mut state = Some(state);
    let mut sink = Sink { store: open_inbox(shared, inbox, account), sequence: 0 };
    let (mut failures, mut force_refresh, mut first) = (0u32, false, true);
    loop {
        lock(&shared.status).e2ee.phase = E2eePhase::Connecting;
        if !first { lock(&shared.status).e2ee.reconnects += 1; }
        first = false;
        let Some(cat) = fresh_cat(shared, http, web, force_refresh) else { return };
        force_refresh = false;
        let device = match state.take() {
            Some(device) => device,
            None => match load_state(&store, account_id) {
                Ok(Some(device)) => device,
                Ok(None) => return fail(shared, "device_removed"),
                Err(code) => return fail(shared, code),
            },
        };
        // Active, as the official clients are while open: the server pushes new messages only to an
        // active device and holds them for a passive one until its next connect (seen live).
        let config = ClientConfig { poll_interval: POLL, activity: Activity::Active, ..ClientConfig::default() };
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
                if !retry_connect(&error) { return status.e2ee.fail("connect_failed"); }
            }
            Ok(mut client) => {
                drop(cat);
                match session(shared, &mut client, &mut sink, inbox, account) {
                    Ended::Finished => return,
                    Ended::Closed { action, detail, online_for } => {
                        let lasted = attempt.elapsed();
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

/// Pumps one connection until it closes, saving what arrives.
fn session(shared: &Shared, client: &mut Client<messenger_e2ee::websocket::E2eeWebSocket>, sink: &mut Sink,
    inbox: &std::path::Path, account: &str) -> Ended {
    let mut online_since: Option<std::time::Instant> = None;
    loop {
        if stopping(shared) { let _ = client.close(); lock(&shared.status).e2ee.phase = E2eePhase::Off; return Ended::Finished; }
        let command = lock(&shared.e2ee.commands).pop_front();
        if let Some(Command::SignOut { timeout, reply }) = command {
            // Sends the removal request and waits for the answer. On success the client erases its
            // store and queues a `SignedOut` close, which the next pump returns.
            let outcome = sign_out_outcome(client.sign_out(timeout));
            let _ = reply.send(outcome);
        }
        let mut messages = Vec::new();
        let mut closed = None;
        {
            let events = client.pump(POLL);
            let mut status = lock(&shared.status);
            for event in events {
                match event {
                    ClientEvent::Ready => {
                        status.e2ee.phase = E2eePhase::Online;
                        online_since.get_or_insert_with(std::time::Instant::now);
                    }
                    ClientEvent::Closed { reason, action, code } => closed = Some((reason, action, code)),
                    other => absorb(&mut status.e2ee, other, now_ms(), &mut messages),
                }
            }
        }
        // Save before looking at a close: messages that arrived with it are already acknowledged.
        if !messages.is_empty() {
            let saved = dedupe(messages);
            if sink.store.is_none() { sink.store = open_inbox(shared, inbox, account); }
            let result = match sink.store.as_mut() {
                Some(store) => {
                    let fresh = without_moved(saved, |id| store.message(id).ok().flatten());
                    web_connector::persist_labelled(store, account, &[], &fresh, &mut sink.sequence, "e2ee")
                }
                None => Err(("open", "unavailable")),
            };
            let adopted = match (&result, sink.store.as_mut()) {
                (Ok(_), Some(store)) => adopt(store, account).err(),
                _ => None,
            };
            let mut status = lock(&shared.status);
            if let Some(code) = adopted { status.e2ee.note_detail(&format!("storage: adopt {code}")); }
            match result {
                Ok(inserted) => status.e2ee.saved += inserted as u64,
                Err((step, code)) => {
                    status.e2ee.note_detail(&format!("storage: {step} {code}"));
                    let _ = client.close();
                    return { status.e2ee.fail("storage"); Ended::Finished };
                }
            }
        }
        if let Some((reason, action, code)) = closed {
            let mut status = lock(&shared.status);
            match reason {
                ClientClose::SignedOut => { status.e2ee.registered = false; status.e2ee.phase = E2eePhase::Off; return Ended::Finished; }
                ClientClose::Storage => { status.e2ee.fail("state_io"); return Ended::Finished; }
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
        for field in ["saved", "decrypt_failures", "reconnects", "unmapped", "other"] { assert_eq!(json["e2ee"][field], 0, "{field}"); }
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
        assert_eq!(keys, ["decrypt_failures", "error", "error_details", "other", "phase", "reconnects", "registered", "saved", "unmapped"]);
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
    use messenger_protocol::e2ee_message::{Edit, ExtendedText, Reaction, Revoke};

    fn incoming(thread_key: Option<&str>, content: Content) -> IncomingMessage {
        IncomingMessage { chat: Jid::new("200", "msgr"), thread_key: thread_key.map(Into::into),
            sender: Jid::messenger("100000000000002", 3), message_id: "3EB0SYNTHETIC".into(), timestamp: Some(1_700_000_000),
            from_me: false, is_group: false, content }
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
    fn events_move_the_counters_and_nothing_else() {
        let mut status = E2eeStatus::new();
        let mut out = Vec::new();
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
        assert_eq!(out.len(), 1);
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
        let again = without_moved(vec![message.clone()], |id| store.message(id).ok().flatten());
        assert!(again.is_empty());
        assert_eq!(web_connector::persist_labelled(&mut store, &account, &[], &again, &mut sequence, "e2ee"), Ok(0));
        // A different message with a reused id is not hidden.
        let clash = InboxMessage { body: "synthetic other".into(), ..message };
        assert_eq!(without_moved(vec![clash.clone()], |id| store.message(id).ok().flatten()), vec![clash]);
        assert_eq!(adopt(&mut store, &account), Ok(0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_close_is_retried_only_when_the_server_advice_allows() {
        assert_eq!(next_step(&Action::Reconnect), Next::Reconnect);
        assert_eq!(next_step(&Action::RefreshCatThenReconnect), Next::RefreshThenReconnect);
        // A removed device is never registered again on its own.
        assert_eq!(next_step(&Action::RegisterNewDevice), Next::Stop("device_removed"));
        assert_eq!(next_step(&Action::StopLoggedOut), Next::Stop("logged_out"));
        assert_eq!(next_step(&Action::Stop), Next::Stop("closed"));
        assert!(retry_connect(&ClientError::Transport(messenger_protocol::connector::TransportError::Closed { code: None })));
        for error in [ClientError::NotRegistered, ClientError::NotOnline, ClientError::Closed] { assert!(!retry_connect(&error)); }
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
        let store = EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[1; KEY_BYTES]).unwrap();
        assert_eq!(store.path().file_name().unwrap(), "e2ee-device-100000000000001.bin");
        let wait = Duration::from_millis(100);
        for (outcome, code) in [(Some(SignOutOutcome::Removed), 1), (Some(SignOutOutcome::Refused), 3), (None, 4)] {
            let shared = std::sync::Arc::new(Shared::new(false));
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
        let store = EncryptedFileStore::new(&dir, &ACCOUNT.to_string(), &[1; KEY_BYTES]).unwrap();
        let wait = Duration::from_millis(50);
        // Registered, but the client is failed, connecting, or its thread has ended.
        for (phase, finished) in [(E2eePhase::Failed, false), (E2eePhase::Connecting, false), (E2eePhase::Online, true)] {
            let shared = Shared::new(false);
            store.write(b"synthetic").unwrap();
            registered(&shared, phase, Some(&store));
            shared.e2ee.finished.store(finished || phase != E2eePhase::Online, Ordering::Release);
            assert_eq!(shared.sign_out_e2ee(wait, wait), 2, "{phase:?}");
            assert!(store.read().unwrap().is_none());
            assert!(lock(&shared.e2ee.commands).is_empty(), "no request is queued without a connection");
        }
        // Not registered: nothing to remove, but a leftover state file is still erased.
        let shared = Shared::new(false);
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
}
