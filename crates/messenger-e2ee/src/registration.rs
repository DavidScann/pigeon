//! Device registration, at most once.
//!
//! Registration creates a device on the account that its contacts can see,
//! and every retry creates *another* one. The flow therefore guards itself:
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
//! The CAT is refreshed through the `MAWCatQuery` when the page's token has
//! expired, or when the server answers 401 to the first, harmless fetch.

use crate::device::{DeviceState, IcdcRecord, RegistrationStatus, StateStore, StoreError, persist};
use crate::jid::Jid;
use crate::proto::Writer;
use messenger_protocol::{
    connector::HttpError,
    web_session::{
        BootstrapPage, CatRefreshError, IcdcCookies, IcdcFetchResponse, IcdcRegistration,
        IcdcRequestError, IcdcResponseError, RequestBuildError, WebHost, WebSessionCookies,
        parse_cat_refresh_response, parse_icdc_fetch_response, parse_icdc_register_response,
        prepare_cat_refresh_request, prepare_icdc_fetch_request, prepare_icdc_register_request,
    },
};
use rand::{CryptoRng, RngCore};
use sha2::{Digest, Sha256};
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

// --- the signed identity list -----------------------------------------------

/// The identity list to publish, ready to send.
#[derive(Clone, PartialEq, Eq)]
pub struct IdentityListBuild {
    /// Serialised `SignedICDCIdentityList{details, signature}`.
    pub signed_list: Vec<u8>,
    pub seq: u64,
    pub timestamp: i64,
    pub devices: Vec<[u8; 32]>,
    /// First 10 bytes of SHA-256 over all device keys, sorted bytewise.
    pub ihash: [u8; 10],
}

impl fmt::Debug for IdentityListBuild {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityListBuild")
            .field("seq", &self.seq)
            .field("devices", &self.devices.len())
            .finish_non_exhaustive()
    }
}

/// `ihash`: first 10 bytes of SHA-256 over the concatenation of all device
/// keys sorted bytewise.
pub fn identities_hash(devices: &[[u8; 32]]) -> [u8; 10] {
    let mut sorted = devices.to_vec();
    sorted.sort_unstable();
    let mut hasher = Sha256::new();
    for key in &sorted {
        hasher.update(key);
    }
    let digest = hasher.finalize();
    let mut out = [0u8; 10];
    out.copy_from_slice(&digest[..10]);
    out
}

/// Builds and signs the identity list: `existing` is the server's list; our
/// key is appended (and `existing_seq` incremented) when it is not there.
pub fn build_identity_list<R: RngCore + CryptoRng>(
    state: &DeviceState,
    existing: &[[u8; 32]],
    existing_seq: u64,
    now_unix: i64,
    rng: &mut R,
) -> IdentityListBuild {
    let own = *state.identity_public().raw();
    let mut devices = existing.to_vec();
    let mut seq = existing_seq;
    let index = match devices.iter().position(|key| *key == own) {
        Some(index) => index,
        None => {
            devices.push(own);
            seq += 1;
            devices.len() - 1
        }
    };
    // ICDCIdentityList { seq = 1, timestamp = 2, devices = 3 (repeated),
    // signingDeviceIndex = 4 }.
    let mut details = Writer::new();
    details.varint(1, seq).varint(2, now_unix.max(0) as u64);
    for key in &devices {
        details.bytes(3, key);
    }
    details.varint(4, index as u64);
    let details_bytes = details.finish();
    let signature = state.sign(&details_bytes, rng);
    let mut signed = Writer::new();
    signed.bytes(1, &details_bytes).bytes(2, &signature);
    IdentityListBuild {
        signed_list: signed.finish(),
        seq,
        timestamp: now_unix,
        ihash: identities_hash(&devices),
        devices,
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
    /// The identity fetch failed. Nothing was registered.
    FetchTransport(HttpError),
    Fetch(IcdcResponseError),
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
            Self::FetchTransport(error) => write!(f, "identity fetch failed: {error}"),
            Self::Fetch(error) => write!(f, "identity fetch was not usable: {error}"),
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

fn fetch_identities(
    http: &dyn E2eeHttp,
    web: &mut WebSession,
    state: &DeviceState,
    options: &RegistrationOptions,
    now: i64,
    refreshed: &mut bool,
) -> Result<IcdcFetchResponse, RegistrationError> {
    loop {
        let request = match prepare_icdc_fetch_request(
            web.host,
            &web.cookies,
            &web.page,
            state.facebook_uuid(),
            now,
            options.cookies,
        ) {
            Ok(request) => request,
            Err(IcdcRequestError::TokenExpired) if !*refreshed => {
                refresh_cat(http, web, now, true).map_err(RegistrationError::Cat)?;
                *refreshed = true;
                continue;
            }
            Err(error) => return Err(RegistrationError::Request(error)),
        };
        let headers = header_pairs!(request.headers());
        let reply = http
            .post(request.url(), &headers, request.body())
            .map_err(RegistrationError::FetchTransport)?;
        match parse_icdc_fetch_response(reply.status, &reply.body) {
            Ok(response) => return Ok(response),
            Err(IcdcResponseError::Unauthorized) if !*refreshed => {
                refresh_cat(http, web, now, true).map_err(RegistrationError::Cat)?;
                *refreshed = true;
            }
            Err(error) => return Err(RegistrationError::Fetch(error)),
        }
    }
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
    rng: &mut R,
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

    let mut refreshed = false;
    let fetched = fetch_identities(http, web, state, options, now_unix, &mut refreshed)?;
    let list = build_identity_list(
        state,
        fetched.device_identities(),
        fetched.icdc_seq(),
        now_unix,
        rng,
    );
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
        signed_icdc_list: &list.signed_list,
        icdc_timestamp: list.timestamp,
        icdc_seq: list.seq,
        identities_hash: &list.ihash,
    };
    // Built before the marker: a request that cannot be built sends nothing
    // and leaves no marker.
    let request = prepare_icdc_register_request(
        web.host,
        &web.cookies,
        &web.page,
        state.facebook_uuid(),
        &registration,
        now_unix,
        options.cookies,
    )
    .map_err(RegistrationError::Request)?;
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
            state.mark_registered(
                wa_device_id,
                IcdcRecord {
                    seq: list.seq,
                    timestamp: list.timestamp,
                    devices: list.devices.clone(),
                },
            );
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
    use crate::{
        device::MemoryStateStore,
        proto::{Fields, WireValue, last_bytes},
    };
    use messenger_protocol::web_session::parse_bootstrap_page;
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

    fn fetch_answer(devices: &[[u8; 32]], seq: u64) -> Result<PostResponse, HttpError> {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let list: Vec<String> = devices.iter().map(|d| URL_SAFE_NO_PAD.encode(d)).collect();
        ok(json!({"status": 200, "device_identities": list, "icdc_seq": seq}))
    }

    fn register_answer(device: u16) -> Result<PostResponse, HttpError> {
        ok(json!({"status": 200, "product": "msgr", "type": "new", "wa_device_id": device}))
    }

    fn new_state() -> DeviceState {
        DeviceState::generate(ACCOUNT, &mut OsRng)
    }

    /// Script for the happy path: fetch lists `existing`, register gives `id`.
    fn happy(existing: Vec<[u8; 32]>, seq: u64, id: u16) -> Script {
        Box::new(move |url| {
            if url.ends_with("fb_icdc_fetch") {
                fetch_answer(&existing, seq)
            } else if url.ends_with("fb_register_v2") {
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
        let http = FakeHttp::new(&store, happy(vec![[7; 32]], 4, 9));
        let outcome = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap();
        assert_eq!(outcome.wa_device_id, 9);
        assert_eq!(outcome.jid.to_string(), format!("{ACCOUNT}:9@msgr"));
        assert!(!outcome.cat_refreshed);
        assert_eq!(state.status(), RegistrationStatus::Registered);
        // Persisted: a reload from storage sees the device.
        let reloaded = store.load_state().unwrap().unwrap();
        assert_eq!(reloaded.wa_device_id(), Some(9));
        assert_eq!(reloaded.status(), RegistrationStatus::Registered);
        assert_eq!(reloaded.icdc().unwrap().seq, 5, "our key was appended");
        assert_eq!(reloaded.icdc().unwrap().devices.len(), 2);
        assert_eq!(http.count("fb_icdc_fetch"), 1);
        assert_eq!(http.count("fb_register_v2"), 1);
        // A second call is refused without any request.
        assert_eq!(
            run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err(),
            RegistrationError::AlreadyRegistered
        );
        assert_eq!(http.urls().len(), 2);
    }

    #[test]
    fn the_marker_is_persisted_before_the_register_request_leaves() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let http = FakeHttp::new(&store, happy(vec![], 0, 3));
        run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap();
        let log = http.log.borrow();
        let fetch = log.iter().find(|r| r.url.ends_with("fb_icdc_fetch")).unwrap();
        let register = log.iter().find(|r| r.url.ends_with("fb_register_v2")).unwrap();
        assert_eq!(fetch.status_at_send, None, "nothing stored before the fetch");
        assert!(
            matches!(
                register.status_at_send,
                Some(RegistrationStatus::Attempted { since_unix }) if since_unix == NOW
            ),
            "marker must be on disk when the request leaves: {:?}",
            register.status_at_send
        );
        // The form carries what the notes list.
        for field in ["e_regid=", "e_ident=", "e_skey_sig=", "icdc_list=", "ihash=", "icdc_seq=1"] {
            assert!(register.body.contains(field), "{field}");
        }
    }

    #[test]
    fn a_failed_marker_write_sends_nothing() {
        let mut store = MemoryStateStore::new();
        store.fail_saves(true);
        let mut state = new_state();
        let http = FakeHttp::new(&store, happy(vec![], 0, 3));
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
        assert!(matches!(error, RegistrationError::MarkerNotPersisted(_)));
        assert_eq!(http.count("fb_register_v2"), 0);
        assert_eq!(state.status(), RegistrationStatus::NotRegistered);
    }

    #[test]
    fn a_crash_between_request_and_response_never_registers_twice() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        // The register call dies (connection lost / process killed).
        let http = FakeHttp::new(
            &store,
            Box::new(|url| {
                if url.ends_with("fb_icdc_fetch") {
                    fetch_answer(&[], 0)
                } else {
                    Err(HttpError::Connection)
                }
            }),
        );
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
        assert_eq!(
            error,
            RegistrationError::Uncertain(Uncertain::Transport(HttpError::Connection))
        );
        assert_eq!(http.count("fb_register_v2"), 1);

        // "Restart": reload from storage into a fresh process with a fresh
        // fake server that would happily register.
        let mut reloaded = store.load_state().unwrap().unwrap();
        assert!(matches!(
            reloaded.status(),
            RegistrationStatus::Attempted { .. }
        ));
        let second = FakeHttp::new(&store, happy(vec![], 0, 11));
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
            Box::new(|url| {
                if url.ends_with("fb_icdc_fetch") {
                    fetch_answer(&[], 0)
                } else {
                    status(503)
                }
            }),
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
        let again = FakeHttp::new(&store, happy(vec![], 0, 12));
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
                Box::new(move |url| {
                    if url.ends_with("fb_icdc_fetch") {
                        fetch_answer(&[], 0)
                    } else {
                        refusal.take().unwrap()
                    }
                }),
            );
            let error =
                run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
            assert!(matches!(error, RegistrationError::Rejected(_)), "{error:?}");
            assert_eq!(state.status(), RegistrationStatus::NotRegistered);
            assert_eq!(*state.identity_public(), identity);
            assert_eq!(
                store.load_state().unwrap().unwrap().status(),
                RegistrationStatus::NotRegistered
            );
        }
    }

    #[test]
    fn an_expired_cat_is_refreshed_before_the_fetch() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let mut inner = happy(vec![], 0, 5);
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
        assert!(urls[0].contains("/api/graphql"), "{urls:?}");
        assert_eq!(web.cat().unwrap().as_str(), "new-cat");
        let log = http.log.borrow();
        assert!(log[0].body.contains("doc_id=29559957360285299"));
        assert!(log[1].body.contains("fb_cat=new-cat"), "fetch uses the new CAT");
        assert!(log[2].body.contains("fb_cat=new-cat"), "register too");
    }

    #[test]
    fn a_401_on_the_fetch_refreshes_the_cat_once_then_retries_the_fetch() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let mut fetches = 0;
        let http = FakeHttp::new(
            &store,
            Box::new(move |url| {
                if url.contains("/api/graphql") {
                    cat_answer("renewed", NOW + 90_000)
                } else if url.ends_with("fb_icdc_fetch") {
                    fetches += 1;
                    if fetches == 1 { status(401) } else { fetch_answer(&[], 0) }
                } else {
                    register_answer(2)
                }
            }),
        );
        let outcome = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap();
        assert!(outcome.cat_refreshed);
        assert_eq!(http.count("fb_icdc_fetch"), 2);
        assert_eq!(http.count("/api/graphql"), 1);
        assert_eq!(http.count("fb_register_v2"), 1);
    }

    #[test]
    fn a_persistent_401_on_the_fetch_stops_without_a_marker() {
        let mut store = MemoryStateStore::new();
        let mut state = new_state();
        let http = FakeHttp::new(
            &store,
            Box::new(|url| {
                if url.contains("/api/graphql") {
                    cat_answer("renewed", NOW + 90_000)
                } else {
                    status(401)
                }
            }),
        );
        let error = run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err();
        assert_eq!(error, RegistrationError::Fetch(IcdcResponseError::Unauthorized));
        assert_eq!(http.count("fb_register_v2"), 0);
        assert_eq!(http.count("/api/graphql"), 1, "one refresh, no loop");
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
        let http = FakeHttp::new(&store, happy(vec![], 0, 1));
        assert_eq!(
            run(&mut state, &mut store, &http, &mut web_session(NOW + 10_000)).unwrap_err(),
            RegistrationError::AccountMismatch
        );
        assert!(http.urls().is_empty());
    }

    #[test]
    fn identity_list_layout_hash_and_signature() {
        let state = new_state();
        let others = [[0xBB; 32], [0xAA; 32]];
        let list = build_identity_list(&state, &others, 6, 1_800_000_123, &mut OsRng);
        assert_eq!(list.seq, 7);
        assert_eq!(list.devices.len(), 3);
        assert_eq!(list.devices[2], *state.identity_public().raw());
        // SignedICDCIdentityList { details = 1, signature = 2 }.
        let details = last_bytes(&list.signed_list, 1).unwrap().unwrap();
        let signature = last_bytes(&list.signed_list, 2).unwrap().unwrap();
        state.identity_public().verify(details, signature).unwrap();
        let (mut seq, mut ts, mut index, mut devices) = (0, 0, 99, Vec::new());
        for field in Fields::new(details) {
            match field.unwrap() {
                (1, WireValue::Varint(v)) => seq = v,
                (2, WireValue::Varint(v)) => ts = v,
                (3, WireValue::Bytes(v)) => devices.push(v.to_vec()),
                (4, WireValue::Varint(v)) => index = v,
                other => panic!("{other:?}"),
            }
        }
        assert_eq!((seq, ts, index), (7, 1_800_000_123, 2));
        assert_eq!(devices.len(), 3);
        assert_eq!(devices[0], vec![0xBB; 32], "server order is kept");
        // ihash is order independent and 10 bytes of SHA-256 over sorted keys.
        let mut sorted = list.devices.clone();
        sorted.sort_unstable();
        let expected = Sha256::digest(sorted.concat());
        assert_eq!(list.ihash[..], expected[..10]);
        let mut reversed = list.devices.clone();
        reversed.reverse();
        assert_eq!(identities_hash(&reversed), list.ihash);

        // Already listed: no append, no increment, index points at us.
        let mut with_us = others.to_vec();
        with_us.insert(1, *state.identity_public().raw());
        let again = build_identity_list(&state, &with_us, 6, 1, &mut OsRng);
        assert_eq!((again.seq, again.devices.len()), (6, 3));
        let details = last_bytes(&again.signed_list, 1).unwrap().unwrap();
        assert_eq!(
            Fields::new(details)
                .map(Result::unwrap)
                .find(|(n, _)| *n == 4)
                .unwrap()
                .1,
            WireValue::Varint(1)
        );
    }

    #[test]
    fn debug_output_hides_session_and_response_content() {
        let web = web_session(NOW);
        let shown = format!("{web:?}");
        assert!(!shown.contains("old-cat") && !shown.contains("synthetic"));
        let list = build_identity_list(&new_state(), &[], 0, 1, &mut OsRng);
        assert!(!format!("{list:?}").contains("signed_list"));
    }
}
