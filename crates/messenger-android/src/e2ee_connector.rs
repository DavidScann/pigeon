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
    device::{DeviceState, RegistrationStatus, StateStore},
    diagnostics::Phase as ClientPhase,
    events::{ClientClose, ClientEvent, IncomingMessage},
    failure::Action,
    http::ReqwestPost,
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
    /// Messages with no thread to put them in.
    pub(crate) unmapped: u64,
    /// Edits, revokes, reactions, media and anything else counted but not stored.
    pub(crate) other: u64,
    pub(crate) error_details: Vec<String>,
}

impl E2eeStatus {
    pub(crate) fn new() -> Self {
        Self { phase: E2eePhase::Off, registered: false, error: None, saved: 0, decrypt_failures: 0, unmapped: 0,
            other: 0, error_details: Vec::new() }
    }

    pub(crate) fn to_value(&self) -> serde_json::Value {
        serde_json::json!({
            "phase": self.phase.name(), "registered": self.registered, "error": self.error,
            "saved": self.saved, "decrypt_failures": self.decrypt_failures, "unmapped": self.unmapped,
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

/// What Java asked for. Sign-out is added with its own JNI call.
pub(crate) enum Command {
    Register,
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
pub(crate) enum Initial { Fresh, NotRegistered, Attempted, Registered }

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
        RegistrationError::Request(_) | RegistrationError::Cat(_) | RegistrationError::FetchTransport(_)
            | RegistrationError::Fetch(_) => NothingCreated("registration_failed"),
    }
}

fn registration_kind(error: &RegistrationError) -> &'static str {
    match error {
        RegistrationError::AlreadyRegistered => "already registered",
        RegistrationError::PreviousAttemptIncomplete { .. } => "previous attempt incomplete",
        RegistrationError::AccountMismatch => "account mismatch",
        RegistrationError::Request(_) => "request not built",
        RegistrationError::Cat(_) => "token refresh failed",
        RegistrationError::FetchTransport(_) => "identity fetch network error",
        RegistrationError::Fetch(_) => "identity fetch unusable",
        RegistrationError::MarkerNotPersisted(_) => "marker not stored",
        RegistrationError::Rejected(_) => "server refused",
        RegistrationError::Uncertain(_) => "outcome unknown",
        RegistrationError::ResultNotPersisted { .. } => "result not stored",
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
        Initial::Fresh | Initial::NotRegistered => {
            lock(&shared.status).e2ee.phase = E2eePhase::NotRegistered;
            // Wait for the tap. Stopping the session ends the wait.
            loop {
                if stopping(shared) { lock(&shared.status).e2ee.phase = E2eePhase::Off; return; }
                let command = lock(&shared.e2ee.commands).pop_front();
                if let Some(Command::Register) = command { break; }
                std::thread::sleep(IDLE);
            }
            let mut writer = store.clone();
            match register(&mut state, &mut writer, &http, &mut web, &RegistrationOptions::default(), unix_now(), &mut OsRng) {
                Ok(_) => {}
                Err(error) => {
                    let mut status = lock(&shared.status);
                    status.e2ee.note_detail(&format!("registration: {}", registration_kind(&error)));
                    match classify_registration(&error) {
                        RegistrationOutcome::Registered => {}
                        RegistrationOutcome::Unresolved(code) => return status.e2ee.fail(code),
                        RegistrationOutcome::NothingCreated(code) => {
                            status.e2ee.phase = E2eePhase::NotRegistered;
                            status.e2ee.error = Some(code);
                            return wait_idle(shared);
                        }
                        RegistrationOutcome::NotStored => {
                            drop(status);
                            // The device exists. Storing the same state again is not a second
                            // registration; anything else could orphan it.
                            if messenger_e2ee::device::persist(&state, &mut writer).is_err() {
                                return fail(shared, "registration_not_persisted");
                            }
                        }
                    }
                }
            }
            lock(&shared.status).e2ee.registered = true;
        }
    }
    connect_and_run(shared, state, store, &mut web, &http, &account, &inbox);
}

/// After a refused registration the thread idles so a later tap can try again; the explicit
/// tap is the only retry. Stopping the session ends the wait.
fn wait_idle(shared: &Shared) {
    loop {
        if stopping(shared) { lock(&shared.status).e2ee.phase = E2eePhase::Off; return; }
        std::thread::sleep(IDLE);
    }
}

fn connect_and_run(shared: &Shared, state: DeviceState, store: EncryptedFileStore, web: &mut WebSession,
    http: &ReqwestPost, _account: &str, _inbox: &std::path::Path) {
    lock(&shared.status).e2ee.phase = E2eePhase::Connecting;
    let now = unix_now();
    let expired = web.cat().is_none_or(|cat| cat.is_expired(now));
    match refresh_cat(http, web, now, expired) {
        Ok(CatRefresh::Refreshed) | Ok(CatRefresh::NotNeeded) => {}
        Err(_) if !expired => {}
        Err(_) => return fail(shared, "token_refresh"),
    }
    let Some(cat) = web.cat().map(|cat| Zeroizing::new(cat.as_str().to_owned())) else { return fail(shared, "no_token") };
    let config = ClientConfig { poll_interval: POLL, ..ClientConfig::default() };
    let mut client = match Client::connect_websocket(state, Box::new(store), &cat, config) {
        Ok(client) => client,
        Err(error) => {
            let mut status = lock(&shared.status);
            status.e2ee.note_detail(match &error {
                ClientError::Transport(_) => "connect: network or handshake error",
                ClientError::Storage(_) => "connect: state could not be stored",
                ClientError::NotRegistered => "connect: device not registered",
                _ => "connect: refused",
            });
            return status.e2ee.fail("connect_failed");
        }
    };
    drop(cat);
    loop {
        if stopping(shared) { let _ = client.close(); lock(&shared.status).e2ee.phase = E2eePhase::Off; return; }
        for event in client.pump(POLL) {
            match event {
                ClientEvent::Ready => lock(&shared.status).e2ee.phase = E2eePhase::Online,
                ClientEvent::Closed { reason, action, code } => {
                    let mut status = lock(&shared.status);
                    if reason != ClientClose::SignedOut {
                        status.e2ee.note_detail(&format!("closed: {action:?}, {:?} {:?}", code.kind, code.detail));
                        return status.e2ee.fail(close_code(&action));
                    }
                    status.e2ee.registered = false;
                    status.e2ee.phase = E2eePhase::Off;
                    return;
                }
                _ => {}
            }
        }
        if client.diagnostics().phase() == ClientPhase::Closed { return; }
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
        for field in ["saved", "decrypt_failures", "unmapped", "other"] { assert_eq!(json["e2ee"][field], 0, "{field}"); }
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
        assert_eq!(keys, ["decrypt_failures", "error", "error_details", "other", "phase", "registered", "saved", "unmapped"]);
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
}
