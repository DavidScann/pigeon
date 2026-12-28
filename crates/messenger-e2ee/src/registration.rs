//! Device registration, at most once.
//!
//! Registration creates a device on the account that its contacts can see,
//! and every retry creates *another* one. The flow therefore guards itself:
//!
//! Registration is a single call. There is no identity fetch before it: the
//! old `fb_icdc_fetch` endpoint answered HTTP 404 in live testing on
//! 2026-12-20 and was removed from the protocol.
//!
//! 1. Everything that can be checked offline is checked first: the
//!    registration state, the account, and the request itself is built.
//! 2. A `RegistrationStatus::Attempted` marker is written to storage. If that
//!    write fails nothing is sent.
//! 3. Only then is `fb_register_v2` posted.
//! 4. The answer is written to storage at once.
//!
//! If a run dies between 3 and 4, the next [`register`] call finds the
//! marker without a device id and returns
//! [`RegistrationError::PreviousAttemptIncomplete`]. It sends nothing. The
//! caller must decide, and tell the user, before calling
//! [`abandon_attempt`], which discards the keys so a later attempt starts
//! clean (and may leave an orphan device on the account).
//!
//! Only two answers are treated as a definitive "no device was created":
//! HTTP 401 and an inner `status` other than 200. They clear the marker.
//! Every other failure after the request left (timeouts, 5xx, garbled
//! bodies) keeps it.
//!
//! The CAT is refreshed through the `MAWCatQuery`, once, when the page's
//! token has expired and the request cannot be built. A 401 from
//! `fb_register_v2` is a refusal, not a cue to retry: the call may create a
//! device, so it is never repeated.
//!
//! A new login outlives the device of the one before: others then refuse its calls. [`renew`]
//! registers it again, a few times for each login at most.

use crate::device::{
    DeviceState, IcdcRecord, MemoryStateStore, RegistrationStatus, StateStore, StoreError, persist,
};
use crate::jid::Jid;
use messenger_protocol::{
    connector::HttpError,
    web_session::{
        BootstrapPage, CatRefreshError, IcdcCookies, IcdcRegistration, IcdcRequestError,
        IcdcResponseError, RequestBuildError, WebHost, WebSessionCookies, parse_cat_refresh_response,
        parse_icdc_register_response, prepare_cat_refresh_request, prepare_icdc_register_request,
    },
};
use rand::{CryptoRng, RngCore};
use std::fmt;

/// A response to a POST. `Debug` shows sizes only.
pub struct PostResponse {
    pub status: u16,
    pub body: Vec<u8>,
}

impl fmt::Debug for PostResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PostResponse")
            .field("status", &self.status)
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

/// The HTTP seam for registration and CAT refresh: one POST. Implementations
/// must use HTTPS only, follow no redirects and cap the body size. Headers
/// and bodies carry secrets; never log them.
pub trait E2eeHttp {
    fn post(
        &self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<PostResponse, HttpError>;
}

/// The signed-in web session registration needs: cookies and the parsed
/// bootstrap page that holds the CAT.
pub struct WebSession {
    pub host: WebHost,
    pub cookies: WebSessionCookies,
    pub page: BootstrapPage,
    request_counter: u32,
}

impl WebSession {
    pub fn new(host: WebHost, cookies: WebSessionCookies, page: BootstrapPage) -> Self {
        Self {
            host,
            cookies,
            page,
            request_counter: 0,
        }
    }

    /// The current CAT, when the page carries one.
    pub fn cat(&self) -> Option<&messenger_protocol::web_session::CryptoAuthToken> {
        self.page
            .messenger_web_init()
            .and_then(|init| init.crypto_auth_token())
    }
}

impl fmt::Debug for WebSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WebSession")
            .field("host", &self.host)
            .field("secrets", &"[REDACTED]")
            .finish()
    }
}

macro_rules! header_pairs {
    ($map:expr) => {
        $map.iter()
            .filter_map(|(name, value)| {
                Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
            })
            .collect::<Vec<(String, String)>>()
    };
}

// --- CAT refresh -----------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatError {
    Request(RequestBuildError),
    Http(HttpError),
    Status(u16),
    Response(CatRefreshError),
    /// The page has no `MessengerWebInitData` to hold a token.
    NoTokenSlot,
}

impl fmt::Display for CatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(_) => f.write_str("cannot build the CAT refresh request"),
            Self::Http(error) => write!(f, "CAT refresh request failed: {error}"),
            Self::Status(status) => write!(f, "CAT refresh answered HTTP {status}"),
            Self::Response(error) => write!(f, "CAT refresh failed: {error}"),
            Self::NoTokenSlot => f.write_str("bootstrap page has no place for a CAT"),
        }
    }
}

impl std::error::Error for CatError {}

/// What [`refresh_cat`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatRefresh {
    Refreshed,
    /// The token has more than 23 h left and `force` was false; the server
    /// may object to needless refreshes, so nothing was sent.
    NotNeeded,
}

/// Refreshes the CAT with the `MAWCatQuery` and installs it in the page.
/// `force` skips the "still fresh" check; use it when the server said the
/// token is bad (connect failure 413/414).
pub fn refresh_cat(
    http: &dyn E2eeHttp,
    web: &mut WebSession,
    now_unix: i64,
    force: bool,
) -> Result<CatRefresh, CatError> {
    if !force && web.cat().is_some_and(|cat| !cat.may_refresh(now_unix)) {
        return Ok(CatRefresh::NotNeeded);
    }
    web.request_counter += 1;
    let request =
        prepare_cat_refresh_request(web.host, &web.cookies, &web.page, web.request_counter)
            .map_err(CatError::Request)?;
    let headers = header_pairs!(request.headers());
    let reply = http
        .post(request.url(), &headers, request.body())
        .map_err(CatError::Http)?;
    if !(200..300).contains(&reply.status) {
        return Err(CatError::Status(reply.status));
    }
    let token = parse_cat_refresh_response(&reply.body).map_err(CatError::Response)?;
    if web.page.replace_crypto_auth_token(token) {
        Ok(CatRefresh::Refreshed)
    } else {
        Err(CatError::NoTokenSlot)
    }
}

// --- the flow ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RegistrationOptions {
    /// Whether session cookies ride along to `reg-e2ee`. The notes could not
    /// tell; `Omit` sends the fewest secrets.
    pub cookies: IcdcCookies,
}

impl Default for RegistrationOptions {
    fn default() -> Self {
        Self {
            cookies: IcdcCookies::Omit,
        }
    }
}

/// Why the register call's outcome is not known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Uncertain {
    Transport(HttpError),
    Response(IcdcResponseError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistrationError {
    AlreadyRegistered,
    /// A previous attempt wrote the marker and never recorded a device id.
    /// Nothing was sent. The caller must decide: see [`abandon_attempt`].
    PreviousAttemptIncomplete {
        since_unix: i64,
    },
    /// The page's account is not the state's account.
    AccountMismatch,
    /// A request could not be built. Nothing was sent.
    Request(IcdcRequestError),
    Cat(CatError),
    /// The marker could not be stored, so nothing was sent.
    MarkerNotPersisted(StoreError),
    /// The server refused (HTTP 401 or an inner non-200 status). The marker
    /// is cleared; keys are kept.
    Rejected(IcdcResponseError),
    /// The request may have created a device. The marker stays; see
    /// [`abandon_attempt`].
    Uncertain(Uncertain),
    /// The device exists and `state` holds its id, but storing it failed.
    /// Persist `state` again before doing anything else.
    ResultNotPersisted {
        wa_device_id: u16,
        error: StoreError,
    },
}

impl fmt::Display for RegistrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyRegistered => f.write_str("this device is already registered"),
            Self::PreviousAttemptIncomplete { .. } => f.write_str(
                "a previous registration attempt has no recorded result; \
                 it may have created a device",
            ),
            Self::AccountMismatch => f.write_str("session and device state are for different accounts"),
            Self::Request(error) => write!(f, "cannot build registration request: {error}"),
            Self::Cat(error) => error.fmt(f),
            Self::MarkerNotPersisted(error) => error.fmt(f),
            Self::Rejected(error) => write!(f, "registration was refused: {error}"),
            Self::Uncertain(_) => f.write_str("registration outcome is unknown"),
            Self::ResultNotPersisted { error, .. } => {
                write!(f, "device registered but not stored: {error}")
            }
        }
    }
}

impl std::error::Error for RegistrationError {}

/// A successful registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationOutcome {
    pub wa_device_id: u16,
    pub jid: Jid,
    /// Whether the CAT was refreshed on the way (the caller's page now holds
    /// the new token).
    pub cat_refreshed: bool,
}

/// Registers the device, at most once per state. See the module docs.
///
/// `store` receives the state at every step that matters. `now_unix` is the
/// current time in seconds.
pub fn register<R: RngCore + CryptoRng>(
    state: &mut DeviceState,
    store: &mut dyn StateStore,
    http: &dyn E2eeHttp,
    web: &mut WebSession,
    options: &RegistrationOptions,
    now_unix: i64,
    _rng: &mut R,
) -> Result<RegistrationOutcome, RegistrationError> {
    match state.status() {
        RegistrationStatus::Registered => return Err(RegistrationError::AlreadyRegistered),
        RegistrationStatus::Attempted { since_unix } => {
            return Err(RegistrationError::PreviousAttemptIncomplete { since_unix });
        }
        RegistrationStatus::NotRegistered => {}
    }
    if web.page.current_user().user_id() != state.account_id() {
        return Err(RegistrationError::AccountMismatch);
    }

    let signature: [u8; 64] = state
        .signed_prekey()
        .signature
        .as_slice()
        .try_into()
        .map_err(|_| RegistrationError::Request(IcdcRequestError::Encode))?;
    let identity_public = *state.identity_public().raw();
    let signed_prekey_public = *state.signed_prekey().key.public().raw();
    let registration = IcdcRegistration {
        registration_id: state.registration_id(),
        identity_public: &identity_public,
        signed_prekey_id: state.signed_prekey().id,
        signed_prekey_public: &signed_prekey_public,
        signed_prekey_signature: &signature,
    };
    // Built before the marker: a request that cannot be built sends nothing
    // and leaves no marker. An expired CAT is refreshed once, then the
    // request is built again.
    let mut refreshed = false;
    let request = loop {
        match prepare_icdc_register_request(
            web.host,
            &web.cookies,
            &web.page,
            state.facebook_uuid(),
            &registration,
            now_unix,
            options.cookies,
        ) {
            Ok(request) => break request,
            Err(IcdcRequestError::TokenExpired) if !refreshed => {
                refresh_cat(http, web, now_unix, true).map_err(RegistrationError::Cat)?;
                refreshed = true;
            }
            Err(error) => return Err(RegistrationError::Request(error)),
        }
    };
    let headers = header_pairs!(request.headers());

    // The marker goes to storage before the request leaves the device.
    state.mark_attempted(now_unix);
    if let Err(error) = persist(state, store) {
        state.clear_attempt();
        return Err(RegistrationError::MarkerNotPersisted(error));
    }

    let reply = match http.post(request.url(), &headers, request.body()) {
        Ok(reply) => reply,
        Err(error) => return Err(RegistrationError::Uncertain(Uncertain::Transport(error))),
    };
    match parse_icdc_register_response(reply.status, &reply.body) {
        Ok(answer) => {
            let wa_device_id = answer.wa_device_id();
            // No identity list is published or fetched any more, so there is
            // nothing to record beyond the time of registration.
            state.mark_registered(
                wa_device_id,
                IcdcRecord {
                    seq: 0,
                    timestamp: now_unix,
                    devices: Vec::new(),
                },
            );
            state.set_login(web.cookies.logged_in_at());
            persist(state, store).map_err(|error| RegistrationError::ResultNotPersisted {
                wa_device_id,
                error,
            })?;
            Ok(RegistrationOutcome {
                wa_device_id,
                jid: Jid::messenger(state.account_id().to_string(), wa_device_id),
                cat_refreshed: refreshed,
            })
        }
        Err(
            error @ (IcdcResponseError::Unauthorized | IcdcResponseError::InnerStatus(_)),
        ) => {
            state.clear_attempt();
            // If clearing cannot be stored the marker stays on disk, which
            // is the safe direction.
            let _ = persist(state, store);
            Err(RegistrationError::Rejected(error))
        }
        Err(error) => Err(RegistrationError::Uncertain(Uncertain::Response(error))),
    }
}

/// Registers a device again that a newer login has outlived (see [`DeviceState::outlived_by`]),
/// under the identity it has. `state` and `store` keep the old device until the server has given
/// the new one, so a failure leaves them as they were, apart from the count of tries, which is
/// stored before anything is sent.
pub fn renew<R: RngCore + CryptoRng>(
    state: &mut DeviceState,
    store: &mut dyn StateStore,
    http: &dyn E2eeHttp,
    web: &mut WebSession,
    options: &RegistrationOptions,
    now_unix: i64,
    rng: &mut R,
) -> Result<RegistrationOutcome, RegistrationError> {
    let login = web.cookies.logged_in_at().filter(|login| state.outlived_by(*login));
    let Some(login) = login else {
        return Err(RegistrationError::AlreadyRegistered);
    };
    state.count_renewal(login);
    persist(state, store).map_err(RegistrationError::MarkerNotPersisted)?;
    let mut next = state.renewed(rng);
    // The marker of an attempt must not replace a device that still works.
    let outcome = register(&mut next, &mut MemoryStateStore::new(), http, web, options, now_unix, rng)?;
    *state = next;
    persist(state, store).map_err(|error| RegistrationError::ResultNotPersisted {
        wa_device_id: outcome.wa_device_id,
        error,
    })?;
    Ok(outcome)
}

/// Why [`abandon_attempt`] did nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AbandonError {
    /// Only an `Attempted` state can be abandoned.
    NotAttempted,
    Store(StoreError),
}

/// The explicit caller action after [`RegistrationError::PreviousAttemptIncomplete`]
/// or [`RegistrationError::Uncertain`]: throw away the keys of the unknown
/// attempt and start over. The next [`register`] registers a *new* device;
/// the earlier one, if the server created it, stays on the account as an
/// orphan until the user removes it. Never call this without telling the user.
pub fn abandon_attempt<R: RngCore + CryptoRng>(
    state: &mut DeviceState,
    store: &mut dyn StateStore,
    rng: &mut R,
) -> Result<(), AbandonError> {
    if !matches!(state.status(), RegistrationStatus::Attempted { .. }) {
        return Err(AbandonError::NotAttempted);
    }
    let fresh = DeviceState::generate(state.account_id(), rng);
    persist(&fresh, store).map_err(AbandonError::Store)?;
    *state = fresh;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::MemoryStateStore;
    use messenger_protocol::web_session::{ICDC_REGISTER_URL, parse_bootstrap_page};
    use rand::rngs::OsRng;
    use serde_json::{Value, json};
    use std::{cell::RefCell, collections::VecDeque};

    const ACCOUNT: u64 = 100_000_000_000_001;
    const NOW: i64 = 1_799_990_000;

    pub(crate) fn cookies() -> WebSessionCookies {
        WebSessionCookies::from_cookie_header(&format!(
            "c_user={ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
        ))
        .unwrap()
    }

    /// A bootstrap page whose CAT expires at `cat_expiry`.
    pub(crate) fn web_session(cat_expiry: i64) -> WebSession {
        let define = |name: &str, config: Value| json!([name, [], config, 7]);
        let defines = vec![
            define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
            define("LSD", json!({"token": "synthetic-lsd"})),
            define(
                "CurrentUserInitialData",
                json!({"USER_ID": ACCOUNT.to_string(), "ACCOUNT_ID": ACCOUNT.to_string(), "APP_ID": "1000000000000099"}),
            ),
            define("DGWWebConfig", json!({"appId": "1000000000000098"})),
            define("MqttWebDeviceID", json!({"clientID": "synthetic-client"})),
            define(
                "LSPlatformMessengerSyncParams",
                json!({"mailbox": "{}", "contact": "{}", "e2ee": "{}"}),
            ),
            define(
                "MessengerWebInitData",
                json!({"appId": 1000000000000097_i64, "cryptoAuthToken": {
                    "encrypted_serialized_cat": "old-cat",
                    "expiration_time_in_seconds": cat_expiry}}),
            ),
        ];
        let script = json!({"require": [["ScheduledServerJS", "handle", null, [{"__bbox": {"define": defines}}]]]});
        let html = format!(
            "<script type=\"application/json\">{script}</script>\
             <script id=\"__eqmc\">{{\"u\":\"/ajax/qm/?__comet_req=15&jazoest=25123\"}}</script>"
        );
        let page = parse_bootstrap_page(html.as_bytes(), &cookies()).unwrap();
        WebSession::new(WebHost::Facebook, cookies(), page)
    }

    #[derive(Debug, Clone)]
    struct Recorded {
        url: String,
        body: String,
        /// The persisted registration status when the request was made.
        status_at_send: Option<RegistrationStatus>,
    }

    type Script = Box<dyn FnMut(&str) -> Result<PostResponse, HttpError>>;

    /// Records requests and answers from a script keyed by URL.
    struct FakeHttp {
        log: RefCell<Vec<Recorded>>,
        store: MemoryStateStore,
        script: RefCell<Script>,
    }

    impl FakeHttp {
        fn new(store: &MemoryStateStore, script: Script) -> Self {
            Self {
                log: RefCell::new(Vec::new()),
                store: store.clone(),
                script: RefCell::new(script),
            }
        }

        fn urls(&self) -> Vec<String> {
            self.log.borrow().iter().map(|r| r.url.clone()).collect()
        }

        fn count(&self, needle: &str) -> usize {
            self.urls().iter().filter(|u| u.contains(needle)).count()
        }
    }

    impl E2eeHttp for FakeHttp {
        fn post(
            &self,
            url: &str,
            _headers: &[(String, String)],
            body: &[u8],
        ) -> Result<PostResponse, HttpError> {
            self.log.borrow_mut().push(Recorded {
                url: url.to_owned(),
                body: String::from_utf8_lossy(body).into_owned(),
                status_at_send: self.store.load_state().unwrap().map(|s| s.status()),
            });
            (self.script.borrow_mut())(url)
        }
    }

    fn ok(body: Value) -> Result<PostResponse, HttpError> {
        Ok(PostResponse {
            status: 200,
            body: body.to_string().into_bytes(),
        })
    }

    fn status(code: u16) -> Result<PostResponse, HttpError> {
        Ok(PostResponse {
            status: code,
            body: Vec::new(),
        })
    }

    fn cat_answer(token: &str, expiry: i64) -> Result<PostResponse, HttpError> {
        ok(json!({"data": {"secure_message_over_wa_cat_query":
            {"encrypted_serialized_cat": token, "expiration_time_in_seconds": expiry}}}))
    }

    fn register_answer(device: u16) -> Result<PostResponse, HttpError> {
        ok(json!({"status": 200, "product": "msgr", "type": "new", "wa_device_id": device}))
    }

    fn new_state() -> DeviceState {
        DeviceState::generate(ACCOUNT, &mut OsRng)
    }

    /// Script for the happy path: the one register call gives `id`. Any other
    /// URL is a test failure.
    fn happy(id: u16) -> Script {
        Box::new(move |url| {
            if url == ICDC_REGISTER_URL {
                register_answer(id)
            } else {
                panic!("unexpected url {url}")
            }
        })
    }

    fn run(
        state: &mut DeviceState,
        store: &mut MemoryStateStore,
        http: &FakeHttp,
        web: &mut WebSession,
    ) -> Result<RegistrationOutcome, RegistrationError> {
        register(
            state,
            store,
            http,
            web,
            &RegistrationOptions::default(),
            NOW,
            &mut OsRng,
        )
    }

    #[test]
    fn registers_once_and_persists_the_result() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let http = FakeHttp::new(&store, happy(9));
        let outcome = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap();
        assert_eq!(outcome.wa_device_id, 9);
        assert_eq!(outcome.jid.to_string(), format!("{ACCOUNT}:9@msgr"));
        assert!(!outcome.cat_refreshed);
        assert_eq!(state.status(), RegistrationStatus::Registered);
        // Persisted: a reload from storage sees the device.
        let reloaded = store.load_state().unwrap().unwrap();
        assert_eq!(reloaded.wa_device_id(), Some(9));
        assert_eq!(reloaded.status(), RegistrationStatus::Registered);
        // Exactly one POST, to the register endpoint.
        assert_eq!(http.urls(), [ICDC_REGISTER_URL]);
        // A second call is refused without any request.
        assert_eq!(
            run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err(),
            RegistrationError::AlreadyRegistered
        );
        assert_eq!(http.urls().len(), 1);
    }

    fn login(at: i64) -> WebSession {
        let mut web = web_session(NOW + 10_000);
        web.cookies = WebSessionCookies::from_cookie_header(&format!(
            "c_user={ACCOUNT}; xs=1%3Asynthetic-xs%3A2%3A{at}; datr=synthetic-datr"
        ))
        .unwrap();
        web
    }

    fn renew_at(
        state: &mut DeviceState,
        store: &mut MemoryStateStore,
        http: &FakeHttp,
        at: i64,
    ) -> Result<RegistrationOutcome, RegistrationError> {
        renew(state, store, http, &mut login(at), &RegistrationOptions::default(), NOW, &mut OsRng)
    }

    #[test]
    fn a_failed_renewal_keeps_the_old_device_and_is_tried_a_few_times() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let first = FakeHttp::new(&store, happy(3));
        run(&mut state, &mut store, &first, &mut login(NOW)).unwrap();
        let noise = *state.noise_key_pair().public();
        let http = FakeHttp::new(&store, Box::new(|_| Err(HttpError::Timeout)));
        for _ in 0..3 {
            let error = renew_at(&mut state, &mut store, &http, NOW + 60).unwrap_err();
            assert!(matches!(error, RegistrationError::Uncertain(_)));
            state = store.load_state().unwrap().unwrap();
            assert_eq!((state.status(), state.wa_device_id()), (RegistrationStatus::Registered, Some(3)));
            assert_eq!(*state.noise_key_pair().public(), noise);
        }
        assert_eq!(renew_at(&mut state, &mut store, &http, NOW + 60), Err(RegistrationError::AlreadyRegistered));
        assert_eq!(http.urls().len(), 3);
        // Nothing is sent when the try cannot be counted.
        store.fail_saves(true);
        assert!(matches!(renew_at(&mut state, &mut store, &http, NOW + 90), Err(RegistrationError::MarkerNotPersisted(_))));
        assert_eq!(http.urls().len(), 3);
    }

    #[test]
    fn a_renewed_device_is_registered_with_the_same_identity_under_the_new_login() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let http = FakeHttp::new(&store, happy(3));
        run(&mut state, &mut store, &http, &mut login(NOW - 60)).unwrap();
        // The login counts, not the later moment of registering.
        assert!(!state.outlived_by(NOW - 60) && state.outlived_by(NOW - 59));

        let http_again = FakeHttp::new(&store, happy(9));
        renew_at(&mut state, &mut store, &http_again, NOW + 60).unwrap();
        // Only the UUID differs: with the old one the server gives the old number back.
        let sent = |http: &FakeHttp| -> (Vec<String>, String) {
            let body = http.log.borrow()[0].body.clone();
            let (uuid, rest) = body.split('&').map(str::to_owned).partition(|pair: &String| pair.starts_with("device_id="));
            let uuid: Vec<String> = uuid;
            (rest, uuid.concat())
        };
        let (first, again) = (sent(&http), sent(&http_again));
        assert_eq!(first.0, again.0);
        assert_ne!(first.1, again.1);
        let kept = store.load_state().unwrap().unwrap();
        assert_eq!(kept.wa_device_id(), Some(9));
        assert!(!kept.outlived_by(NOW + 60));
    }

    #[test]
    fn the_marker_is_persisted_before_the_register_request_leaves() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let http = FakeHttp::new(&store, happy(3));
        run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap();
        let log = http.log.borrow();
        assert_eq!(log.len(), 1);
        let register = &log[0];
        assert_eq!(register.url, ICDC_REGISTER_URL);
        assert!(
            matches!(
                register.status_at_send,
                Some(RegistrationStatus::Attempted { since_unix }) if since_unix == NOW
            ),
            "marker must be on disk when the request leaves: {:?}",
            register.status_at_send
        );
        // The form carries exactly the ten documented fields.
        let mut names: Vec<&str> = register
            .body
            .split('&')
            .map(|pair| pair.split('=').next().unwrap())
            .collect();
        names.sort_unstable();
        assert_eq!(
            names,
            [
                "app_id",
                "device_id",
                "e_ident",
                "e_keytype",
                "e_regid",
                "e_skey_id",
                "e_skey_sig",
                "e_skey_val",
                "fb_cat",
                "fbid",
            ]
        );
    }

    #[test]
    fn a_failed_marker_write_sends_nothing() {
        let mut store = MemoryStateStore::new();
        store.fail_saves(true);
        let mut state = new_state();
        let http = FakeHttp::new(&store, happy(3));
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
        assert!(matches!(error, RegistrationError::MarkerNotPersisted(_)));
        assert!(http.urls().is_empty());
        assert_eq!(state.status(), RegistrationStatus::NotRegistered);
    }

    #[test]
    fn a_crash_between_request_and_response_never_registers_twice() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        // The register call dies (connection lost / process killed).
        let http = FakeHttp::new(
            &store,
            Box::new(|_| Err(HttpError::Connection)),
        );
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
        assert_eq!(
            error,
            RegistrationError::Uncertain(Uncertain::Transport(HttpError::Connection))
        );
        assert_eq!(http.urls(), [ICDC_REGISTER_URL]);

        // "Restart": reload from storage into a fresh process with a fresh
        // fake server that would happily register.
        let mut reloaded = store.load_state().unwrap().unwrap();
        assert!(matches!(
            reloaded.status(),
            RegistrationStatus::Attempted { .. }
        ));
        let second = FakeHttp::new(&store, happy(11));
        let error = run(&mut reloaded, &mut store, &second, &mut web_session(NOW + 10_000))
            .unwrap_err();
        assert_eq!(
            error,
            RegistrationError::PreviousAttemptIncomplete { since_unix: NOW }
        );
        assert!(second.urls().is_empty(), "no request at all after a crash");
        // Still blocked after another reload, and no device id was invented.
        assert_eq!(store.load_state().unwrap().unwrap().wa_device_id(), None);
    }

    #[test]
    fn abandoning_an_attempt_is_explicit_and_starts_with_fresh_keys() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let old_identity = *state.identity_public();
        let http = FakeHttp::new(
            &store,
            Box::new(|_| status(503)),
        );
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
        assert!(matches!(
            error,
            RegistrationError::Uncertain(Uncertain::Response(IcdcResponseError::HttpStatus(503)))
        ));
        abandon_attempt(&mut state, &mut store, &mut OsRng).unwrap();
        assert_eq!(state.status(), RegistrationStatus::NotRegistered);
        assert_ne!(*state.identity_public(), old_identity);
        assert_eq!(
            store.load_state().unwrap().unwrap().status(),
            RegistrationStatus::NotRegistered
        );
        assert_eq!(
            abandon_attempt(&mut state, &mut store, &mut OsRng).unwrap_err(),
            AbandonError::NotAttempted
        );
        let again = FakeHttp::new(&store, happy(12));
        assert_eq!(
            run(&mut state, &mut store, &again, &mut web_session(NOW + 10_000))
                .unwrap()
                .wa_device_id,
            12
        );
    }

    #[test]
    fn a_definitive_refusal_clears_the_marker_and_keeps_the_keys() {
        for refusal in [status(401), ok(json!({"status": 400}))] {
            let mut store = MemoryStateStore::new();
            let mut state = new_state();
            let identity = *state.identity_public();
            let mut refusal = Some(refusal);
            let http = FakeHttp::new(
                &store,
                Box::new(move |_| refusal.take().unwrap()),
            );
            let error =
                run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
            assert!(matches!(error, RegistrationError::Rejected(_)), "{error:?}");
            // One POST: a refusal is never retried, with a refreshed CAT or not.
            assert_eq!(http.urls(), [ICDC_REGISTER_URL]);
            assert_eq!(state.status(), RegistrationStatus::NotRegistered);
            assert_eq!(*state.identity_public(), identity);
            assert_eq!(
                store.load_state().unwrap().unwrap().status(),
                RegistrationStatus::NotRegistered
            );
        }
    }

    #[test]
    fn an_expired_cat_is_refreshed_once_before_the_register_call() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let mut inner = happy(5);
        let http = FakeHttp::new(
            &store,
            Box::new(move |url| {
                if url.contains("/api/graphql") {
                    cat_answer("new-cat", NOW + 90_000)
                } else {
                    inner(url)
                }
            }),
        );
        let mut web = web_session(NOW - 1); // expired
        let outcome = run(&mut state, &mut store, &http, &mut web).unwrap();
        assert!(outcome.cat_refreshed);
        let urls = http.urls();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls[0].contains("/api/graphql"), "{urls:?}");
        assert_eq!(urls[1], ICDC_REGISTER_URL);
        assert_eq!(web.cat().unwrap().as_str(), "new-cat");
        let log = http.log.borrow();
        assert!(log[0].body.contains("doc_id=29559957360285299"));
        assert!(log[1].body.contains("fb_cat=new-cat"), "register uses the new CAT");
        // The refresh happens before the marker is written.
        assert_eq!(log[0].status_at_send, None);
        assert!(matches!(
            log[1].status_at_send,
            Some(RegistrationStatus::Attempted { .. })
        ));
    }

    #[test]
    fn a_fresh_cat_is_not_refreshed() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let http = FakeHttp::new(&store, happy(5));
        let mut web = web_session(NOW + 10_000);
        let outcome = run(&mut state, &mut store, &http, &mut web).unwrap();
        assert!(!outcome.cat_refreshed);
        assert_eq!(http.count("/api/graphql"), 0);
    }

    #[test]
    fn a_failed_cat_refresh_stops_without_a_marker_or_a_register_call() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let http = FakeHttp::new(&store, Box::new(|_| status(500)));
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW - 1)).unwrap_err();
        assert_eq!(error, RegistrationError::Cat(CatError::Status(500)));
        assert_eq!(http.count("/api/graphql"), 1, "one refresh, no loop");
        assert_eq!(http.count("fb_register_v2"), 0);
        assert_eq!(state.status(), RegistrationStatus::NotRegistered);
        assert!(store.load_state().unwrap().is_none(), "nothing persisted");
    }

    #[test]
    fn a_cat_that_is_still_expired_after_one_refresh_is_not_refreshed_again() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        // The "fresh" token is already expired.
        let http = FakeHttp::new(&store, Box::new(|_| cat_answer("stale", NOW - 5)));
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW - 1)).unwrap_err();
        assert_eq!(error, RegistrationError::Request(IcdcRequestError::TokenExpired));
        assert_eq!(http.count("/api/graphql"), 1, "one refresh, no loop");
        assert_eq!(http.count("fb_register_v2"), 0);
        assert!(store.load_state().unwrap().is_none(), "nothing persisted");
    }

    #[test]
    fn refresh_cat_skips_a_fresh_token_unless_forced() {
        let store = MemoryStateStore::new();
        let mut queue: VecDeque<_> = [cat_answer("a", NOW + 90_000), status(500)].into();
        let http = FakeHttp::new(&store, Box::new(move |_| queue.pop_front().unwrap()));
        let mut web = web_session(NOW + 30 * 3600);
        assert_eq!(refresh_cat(&http, &mut web, NOW, false), Ok(CatRefresh::NotNeeded));
        assert!(http.urls().is_empty());
        assert_eq!(refresh_cat(&http, &mut web, NOW, true), Ok(CatRefresh::Refreshed));
        assert_eq!(web.cat().unwrap().as_str(), "a");
        assert_eq!(
            refresh_cat(&http, &mut web, NOW, true),
            Err(CatError::Status(500))
        );
    }

    #[test]
    fn a_session_for_another_account_is_refused_before_any_request() {
        let mut store = MemoryStateStore::new();
        let mut state = DeviceState::generate(ACCOUNT + 1, &mut OsRng);
        let http = FakeHttp::new(&store, happy(1));
        assert_eq!(
            run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err(),
            RegistrationError::AccountMismatch
        );
        assert!(http.urls().is_empty());
    }

    #[test]
    fn debug_output_hides_session_and_response_content() {
        let web = web_session(NOW);
        let shown = format!("{web:?}");
        assert!(!shown.contains("old-cat") && !shown.contains("synthetic"));
    }
}
