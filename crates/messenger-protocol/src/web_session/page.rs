//! Session data embedded in the messages page.
//!
//! Meta renders configuration into inline `<script type="application/json">`
//! blocks. Each holds `{"require":[[module, method, deps, args], …]}`. The
//! entries read here are `ScheduledServerJS` / `ScheduledServerJSWithCSS`
//! calls with method `handle`; their `args` is a list of items, and each item
//! is either a list of module definitions or
//! `{"__bbox":{"define":[…],"require":[…]}}`.
//!
//! A definition is `[name, deps, config, config_id]`. It counts only when
//! `config_id` is a positive integer. Inside `__bbox.require`,
//! `RelayPrefetchedStreamCache` entries carry prefetched GraphQL results, one of
//! which is the initial LightSpeed sync. `CometPlatformRootClient` entries list
//! the GraphQL preloaders; the LightSpeed one names the schema version.
//! A separate `<script id="__eqmc">` holds an AJAX URL whose query carries
//! `jazoest` and `__comet_req`.
//!
//! Lookup is tolerant: unrelated modules and shapes are skipped. Extraction
//! is strict: a field this module returns must be present, well-formed and
//! identical wherever it appears, or parsing fails with that field's name.

use std::fmt;

use reqwest::Url;
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use super::{
    cookies::{WebSessionCookies, parse_account_id},
    json::{JsonFault, Scrubbed, decode_bounded, scrub},
};

pub const MAX_BOOTSTRAP_PAGE_BYTES: usize = 8 * 1024 * 1024;
/// Nested arrays and objects allowed in one script's JSON, the outermost included.
pub const MAX_JSON_DEPTH: usize = 100;
pub const MAX_JSON_SCRIPTS: usize = 4096;
pub const MAX_LIGHTSPEED_PAYLOADS: usize = 16;

const MAX_TOKEN_BYTES: usize = 1024;
const MAX_NUMERIC_ID_BYTES: usize = 32;
const MAX_CLIENT_ID_BYTES: usize = 128;
const MAX_NAME_BYTES: usize = 1024;
const MAX_SYNC_PARAM_BYTES: usize = 16 * 1024;
const MAX_URL_BYTES: usize = 2048;
const MAX_LABEL_BYTES: usize = 64;
pub(super) const MAX_CAT_BYTES: usize = 4096;

/// The logged-out page renders the current user as `"0"`.
const LOGGED_OUT_MARKER: &[u8] = br#""USER_ID":"0""#;
const LIGHTSPEED_QUERY: &str = "LSPlatformGraphQLLightspeedRequestQuery";
const LIGHTSPEED_PRELOADER_PREFIX: &str = "adp_LSPlatformGraphQLLightspeedRequest";

/// A field the parser reads, named by its location in the page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootstrapField {
    DtsgToken,
    LsdToken,
    UserId,
    AccountId,
    AppId,
    Name,
    GatewayAppId,
    GatewayEndpoint,
    GatewayVersion,
    GatewayAppVersion,
    GatewayAuthType,
    MqttClientId,
    SyncMailbox,
    SyncContact,
    SyncE2ee,
    SprinkleParamName,
    SprinkleRandomize,
    SprinkleVersion,
    AjaxUrl,
    Jazoest,
    CometReq,
    AjaxUser,
    LightspeedVersion,
    LightspeedPayload,
    LightspeedDependencies,
    E2eeAppId,
    E2eeUserId,
    E2eeSessionId,
    E2eeLogoutToken,
    E2eeAccountKey,
    E2eeAccountKeyV2,
    CryptoAuthToken,
    CryptoAuthTokenValue,
    CryptoAuthTokenExpiry,
}

impl BootstrapField {
    pub const fn path(self) -> &'static str {
        match self {
            Self::DtsgToken => "DTSGInitialData.token",
            Self::LsdToken => "LSD.token",
            Self::UserId => "CurrentUserInitialData.USER_ID",
            Self::AccountId => "CurrentUserInitialData.ACCOUNT_ID",
            Self::AppId => "CurrentUserInitialData.APP_ID",
            Self::Name => "CurrentUserInitialData.NAME",
            Self::GatewayAppId => "DGWWebConfig.appId",
            Self::GatewayEndpoint => "DGWWebConfig.endpoint",
            Self::GatewayVersion => "DGWWebConfig.dgwVersion",
            Self::GatewayAppVersion => "DGWWebConfig.appVersion",
            Self::GatewayAuthType => "DGWWebConfig.authType",
            Self::MqttClientId => "MqttWebDeviceID.clientID",
            Self::SyncMailbox => "LSPlatformMessengerSyncParams.mailbox",
            Self::SyncContact => "LSPlatformMessengerSyncParams.contact",
            Self::SyncE2ee => "LSPlatformMessengerSyncParams.e2ee",
            Self::SprinkleParamName => "SprinkleConfig.param_name",
            Self::SprinkleRandomize => "SprinkleConfig.should_randomize",
            Self::SprinkleVersion => "SprinkleConfig.version",
            Self::AjaxUrl => "__eqmc.u",
            Self::Jazoest => "__eqmc.u?jazoest",
            Self::CometReq => "__eqmc.u?__comet_req",
            Self::AjaxUser => "__eqmc.u?__user",
            Self::LightspeedVersion => {
                "CometPlatformRootClient.expectedPreloaders.variables.requestPayload.version"
            }
            Self::LightspeedPayload => {
                "RelayPrefetchedStreamCache.data.viewer.lightspeed_web_request.payload"
            }
            Self::LightspeedDependencies => {
                "RelayPrefetchedStreamCache.data.viewer.lightspeed_web_request.dependencies"
            }
            Self::E2eeAppId => "MessengerWebInitData.appId",
            Self::E2eeUserId => "MessengerWebInitData.userId",
            Self::E2eeSessionId => "MessengerWebInitData.sessionId",
            Self::E2eeLogoutToken => "MessengerWebInitData.logoutToken",
            Self::E2eeAccountKey => "MessengerWebInitData.accountKey",
            Self::E2eeAccountKeyV2 => "MessengerWebInitData.accountKeyV2",
            Self::CryptoAuthToken => "MessengerWebInitData.cryptoAuthToken",
            Self::CryptoAuthTokenValue => {
                "MessengerWebInitData.cryptoAuthToken.encrypted_serialized_cat"
            }
            Self::CryptoAuthTokenExpiry => {
                "MessengerWebInitData.cryptoAuthToken.expiration_time_in_seconds"
            }
        }
    }
}

/// Page parsing failures. None carries page content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootstrapError {
    InputTooLarge,
    /// A `<script>` start tag or element was not closed.
    MalformedHtml,
    TooManyScripts,
    NestingTooDeep,
    RepeatedJsonKey,
    TooManyLightspeedPayloads,
    /// The page was rendered for a signed-out visitor.
    LoggedOut,
    /// The page's user or account is not the `c_user` of the cookies used.
    AccountMismatch,
    MissingField(BootstrapField),
    MalformedField(BootstrapField),
    /// The field appears more than once with different values.
    ConflictingField(BootstrapField),
}

impl fmt::Display for BootstrapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge => f.write_str("bootstrap page exceeds local size limit"),
            Self::MalformedHtml => f.write_str("bootstrap page has an unterminated script"),
            Self::TooManyScripts => f.write_str("bootstrap page exceeds local script limit"),
            Self::NestingTooDeep => f.write_str("bootstrap script exceeds local nesting limit"),
            Self::RepeatedJsonKey => f.write_str("bootstrap script repeats a JSON key"),
            Self::TooManyLightspeedPayloads => {
                f.write_str("bootstrap page exceeds local LightSpeed payload limit")
            }
            Self::LoggedOut => f.write_str("bootstrap page is signed out"),
            Self::AccountMismatch => f.write_str("bootstrap page belongs to another account"),
            Self::MissingField(field) => write!(f, "bootstrap page lacks {}", field.path()),
            Self::MalformedField(field) => {
                write!(f, "bootstrap page has malformed {}", field.path())
            }
            Self::ConflictingField(field) => {
                write!(f, "bootstrap page has conflicting {}", field.path())
            }
        }
    }
}

impl std::error::Error for BootstrapError {}

/// `CurrentUserInitialData`. `user_id` and `account_id` both equal the
/// cookie `c_user` once parsing succeeds.
pub struct CurrentUser {
    user_id: u64,
    account_id: u64,
    app_id: String,
    name: Option<String>,
}

impl CurrentUser {
    pub fn user_id(&self) -> u64 {
        self.user_id
    }

    pub fn account_id(&self) -> u64 {
        self.account_id
    }

    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
}

impl fmt::Debug for CurrentUser {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CurrentUser")
            .field("app_id", &self.app_id)
            .field("has_name", &self.name.is_some())
            .finish_non_exhaustive()
    }
}

/// `DGWWebConfig`: what the gateway socket needs from the page. Empty
/// optional strings are reported as absent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GatewayConfig {
    app_id: String,
    endpoint: Option<String>,
    dgw_version: Option<String>,
    app_version: Option<String>,
    auth_type: Option<String>,
}

impl GatewayConfig {
    pub fn app_id(&self) -> &str {
        &self.app_id
    }

    pub fn endpoint(&self) -> Option<&str> {
        self.endpoint.as_deref()
    }

    pub fn dgw_version(&self) -> Option<&str> {
        self.dgw_version.as_deref()
    }

    pub fn app_version(&self) -> Option<&str> {
        self.app_version.as_deref()
    }

    pub fn auth_type(&self) -> Option<&str> {
        self.auth_type.as_deref()
    }
}

/// A CAT is worth refreshing only when less than this many seconds remain.
/// A fresher token is still good for about a day, and the server may object
/// to needless refreshes.
pub const CAT_REFRESH_WINDOW_SECS: i64 = 23 * 60 * 60;

/// The crypto auth token (CAT) that registers an end-to-end encrypted chat
/// device and authorises its socket. The value is opaque and secret.
#[derive(Clone, PartialEq, Eq)]
pub struct CryptoAuthToken {
    token: Zeroizing<String>,
    expires_at: Option<i64>,
}

impl CryptoAuthToken {
    pub(crate) fn new(token: String, expires_at: Option<i64>) -> Self {
        Self {
            token: Zeroizing::new(token),
            expires_at,
        }
    }

    /// `encrypted_serialized_cat`.
    pub fn as_str(&self) -> &str {
        &self.token
    }

    /// `expiration_time_in_seconds`, Unix seconds, when the source gave one.
    pub fn expires_at(&self) -> Option<i64> {
        self.expires_at
    }

    /// Whether `now` (Unix seconds) is at or past the expiry. A token with no
    /// stated expiry is never reported expired.
    pub fn is_expired(&self, now: i64) -> bool {
        self.expires_at.is_some_and(|expiry| now >= expiry)
    }

    /// Whether a refresh is worth asking for at `now`: the token is expired,
    /// within [`CAT_REFRESH_WINDOW_SECS`] of expiry, or has no stated expiry.
    pub fn may_refresh(&self, now: i64) -> bool {
        self.expires_at
            .is_none_or(|expiry| expiry.saturating_sub(now) <= CAT_REFRESH_WINDOW_SECS)
    }
}

impl fmt::Debug for CryptoAuthToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CryptoAuthToken")
            .field("token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// `MessengerWebInitData`: what end-to-end encrypted chat registration needs
/// from the page. Every field is optional, but one that is present must be
/// well-formed.
#[derive(Clone, PartialEq, Eq)]
pub struct MessengerWebInit {
    app_id: Option<String>,
    crypto_auth_token: Option<CryptoAuthToken>,
    user_id: Option<u64>,
    session_id: Option<Zeroizing<String>>,
    logout_token: Option<Zeroizing<String>>,
    account_key: Option<Zeroizing<String>>,
    account_key_v2: Option<Zeroizing<String>>,
}

impl MessengerWebInit {
    /// `appId`, as decimal text. A different value from `DGWWebConfig.appId`.
    pub fn app_id(&self) -> Option<&str> {
        self.app_id.as_deref()
    }

    pub fn crypto_auth_token(&self) -> Option<&CryptoAuthToken> {
        self.crypto_auth_token.as_ref()
    }

    /// `userId`; equals the cookie `c_user` when present.
    pub fn user_id(&self) -> Option<u64> {
        self.user_id
    }

    pub fn session_id(&self) -> Option<&str> {
        self.session_id.as_ref().map(|value| value.as_str())
    }

    /// Secret.
    pub fn logout_token(&self) -> Option<&str> {
        self.logout_token.as_ref().map(|value| value.as_str())
    }

    pub fn account_key(&self) -> Option<&str> {
        self.account_key.as_ref().map(|value| value.as_str())
    }

    pub fn account_key_v2(&self) -> Option<&str> {
        self.account_key_v2.as_ref().map(|value| value.as_str())
    }
}

impl fmt::Debug for MessengerWebInit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessengerWebInit")
            .field("app_id", &self.app_id)
            .field("crypto_auth_token", &self.crypto_auth_token)
            .field("has_user_id", &self.user_id.is_some())
            .field("has_session_id", &self.session_id.is_some())
            .field("has_logout_token", &self.logout_token.is_some())
            .field("has_account_key", &self.account_key.is_some())
            .field("has_account_key_v2", &self.account_key_v2.is_some())
            .finish()
    }
}

/// `LSPlatformMessengerSyncParams`. Each value is JSON text that LightSpeed
/// sync requests embed verbatim; it is not decoded here.
pub struct SyncParams {
    mailbox: String,
    contact: String,
    e2ee: String,
}

impl SyncParams {
    pub fn mailbox(&self) -> &str {
        &self.mailbox
    }

    pub fn contact(&self) -> &str {
        &self.contact
    }

    pub fn e2ee(&self) -> &str {
        &self.e2ee
    }
}

impl fmt::Debug for SyncParams {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncParams").finish_non_exhaustive()
    }
}

/// `SprinkleConfig`: names the form parameter that carries the anti-forgery
/// digest of `fb_dtsg`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SprinkleConfig {
    param_name: String,
    should_randomize: Option<bool>,
    version: Option<i64>,
}

impl SprinkleConfig {
    pub fn param_name(&self) -> &str {
        &self.param_name
    }

    pub fn should_randomize(&self) -> Option<bool> {
        self.should_randomize
    }

    pub fn version(&self) -> Option<i64> {
        self.version
    }
}

/// One prefetched `LSPlatformGraphQLLightspeedRequestQuery` result, left
/// undecoded for the LightSpeed decoder.
pub struct InitialLightspeedPayload {
    preloader_id: String,
    complete: Option<bool>,
    payload: Zeroizing<String>,
    dependencies: Value,
}

impl InitialLightspeedPayload {
    pub fn preloader_id(&self) -> &str {
        &self.preloader_id
    }

    /// The `__bbox.complete` flag, when the page states one.
    pub fn complete(&self) -> Option<bool> {
        self.complete
    }

    /// `lightspeed_web_request.payload`: JSON text holding the step tree.
    pub fn payload_json(&self) -> &str {
        &self.payload
    }

    /// `lightspeed_web_request.dependencies`, a JSON array as found. Items
    /// have the shape `{"name": …, "value": {"__dr": …}}`.
    pub fn dependencies(&self) -> &Value {
        &self.dependencies
    }
}

impl fmt::Debug for InitialLightspeedPayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InitialLightspeedPayload")
            .field("preloader_id", &self.preloader_id)
            .field("complete", &self.complete)
            .field("payload_bytes", &self.payload.len())
            .field(
                "dependency_count",
                &self.dependencies.as_array().map_or(0, Vec::len),
            )
            .finish()
    }
}

#[derive(Clone, PartialEq, Eq)]
struct AjaxParams {
    jazoest: Option<String>,
    comet_req: Option<String>,
}

/// Everything the session needs from the messages page.
pub struct BootstrapPage {
    fb_dtsg: Zeroizing<String>,
    lsd: Zeroizing<String>,
    user: CurrentUser,
    gateway: GatewayConfig,
    mqtt_client_id: String,
    sync_params: SyncParams,
    sprinkle: Option<SprinkleConfig>,
    messenger_web: Option<MessengerWebInit>,
    ajax: Option<AjaxParams>,
    lightspeed_version: Option<i64>,
    initial_lightspeed: Vec<InitialLightspeedPayload>,
    skipped_scripts: usize,
}

impl BootstrapPage {
    pub fn fb_dtsg(&self) -> &str {
        &self.fb_dtsg
    }

    pub fn lsd(&self) -> &str {
        &self.lsd
    }

    pub fn current_user(&self) -> &CurrentUser {
        &self.user
    }

    pub fn gateway(&self) -> &GatewayConfig {
        &self.gateway
    }

    /// `MqttWebDeviceID.clientID`, the gateway device ID.
    pub fn mqtt_client_id(&self) -> &str {
        &self.mqtt_client_id
    }

    pub fn sync_params(&self) -> &SyncParams {
        &self.sync_params
    }

    pub fn sprinkle(&self) -> Option<&SprinkleConfig> {
        self.sprinkle.as_ref()
    }

    /// `MessengerWebInitData`, when the page carries that module.
    pub fn messenger_web_init(&self) -> Option<&MessengerWebInit> {
        self.messenger_web.as_ref()
    }

    /// Installs a refreshed CAT (see [`super::parse_cat_refresh_response`]) so
    /// later registration requests carry it. Returns `false`, changing
    /// nothing, when the page has no `MessengerWebInitData` to hold it.
    pub fn replace_crypto_auth_token(&mut self, token: CryptoAuthToken) -> bool {
        match self.messenger_web.as_mut() {
            Some(init) => {
                init.crypto_auth_token = Some(token);
                true
            }
            None => false,
        }
    }

    /// The page's own `jazoest` value from `__eqmc`. Not computed locally.
    pub fn jazoest(&self) -> Option<&str> {
        self.ajax.as_ref()?.jazoest.as_deref()
    }

    pub fn comet_req(&self) -> Option<&str> {
        self.ajax.as_ref()?.comet_req.as_deref()
    }

    /// LightSpeed schema version from the page's preloader, when present.
    pub fn lightspeed_version(&self) -> Option<i64> {
        self.lightspeed_version
    }

    pub fn initial_lightspeed(&self) -> &[InitialLightspeedPayload] {
        &self.initial_lightspeed
    }

    /// `application/json` scripts skipped because they were not valid JSON.
    pub fn skipped_scripts(&self) -> usize {
        self.skipped_scripts
    }
}

impl fmt::Debug for BootstrapPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BootstrapPage")
            .field("tokens", &"[REDACTED]")
            .field("user", &self.user)
            .field("gateway", &self.gateway)
            .field("sprinkle", &self.sprinkle)
            .field("messenger_web", &self.messenger_web)
            .field("has_jazoest", &self.jazoest().is_some())
            .field("lightspeed_version", &self.lightspeed_version)
            .field("initial_lightspeed", &self.initial_lightspeed)
            .field("skipped_scripts", &self.skipped_scripts)
            .finish_non_exhaustive()
    }
}

/// Parse the messages page fetched with `cookies`. The page must belong to
/// the account in `c_user`.
pub fn parse_bootstrap_page(
    html: &[u8],
    cookies: &WebSessionCookies,
) -> Result<BootstrapPage, BootstrapError> {
    if html.len() > MAX_BOOTSTRAP_PAGE_BYTES {
        return Err(BootstrapError::InputTooLarge);
    }
    if find(html, LOGGED_OUT_MARKER).is_some() {
        return Err(BootstrapError::LoggedOut);
    }
    let mut found = Found::default();
    let mut scripts = 0usize;
    for_each_script(html, |tag| {
        let ajax = tag.id == Some(b"__eqmc".as_slice());
        if !ajax && !tag.json_type {
            return Ok(());
        }
        scripts += 1;
        if scripts > MAX_JSON_SCRIPTS {
            return Err(BootstrapError::TooManyScripts);
        }
        let body = tag.body.trim_ascii();
        if body.is_empty() {
            return Ok(());
        }
        let mut document = match decode_bounded(body, MAX_JSON_DEPTH) {
            Ok(value) => Scrubbed(value),
            Err(JsonFault::Syntax) if ajax => {
                return Err(BootstrapError::MalformedField(BootstrapField::AjaxUrl));
            }
            Err(JsonFault::Syntax) => {
                found.skipped_scripts += 1;
                return Ok(());
            }
            Err(JsonFault::RepeatedKey) => return Err(BootstrapError::RepeatedJsonKey),
            Err(JsonFault::TooDeep) => return Err(BootstrapError::NestingTooDeep),
        };
        if ajax {
            found.ajax.push(std::mem::take(&mut document.0));
            Ok(())
        } else {
            found.walk_document(&document.0)
        }
    })?;
    found.assemble(cookies)
}

/// Module definitions the parser keeps.
#[derive(Clone, Copy)]
enum Module {
    DtsgInitialData,
    DtsgInitData,
    Lsd,
    CurrentUser,
    Gateway,
    MqttDeviceId,
    SyncParams,
    Sprinkle,
    MessengerWebInit,
}

impl Module {
    const COUNT: usize = 9;

    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "DTSGInitialData" => Self::DtsgInitialData,
            "DTSGInitData" => Self::DtsgInitData,
            "LSD" => Self::Lsd,
            "CurrentUserInitialData" => Self::CurrentUser,
            "DGWWebConfig" => Self::Gateway,
            "MqttWebDeviceID" => Self::MqttDeviceId,
            "LSPlatformMessengerSyncParams" => Self::SyncParams,
            "SprinkleConfig" => Self::Sprinkle,
            "MessengerWebInitData" => Self::MessengerWebInit,
            _ => return None,
        })
    }
}

#[derive(Default)]
struct Found {
    definitions: [Vec<Value>; Module::COUNT],
    ajax: Vec<Value>,
    lightspeed: Vec<InitialLightspeedPayload>,
    lightspeed_versions: Vec<i64>,
    skipped_scripts: usize,
}

impl Drop for Found {
    fn drop(&mut self) {
        self.definitions
            .iter_mut()
            .flatten()
            .chain(self.ajax.iter_mut())
            .for_each(scrub);
    }
}

/// `[name, rest…]` with a string name.
fn call_parts(entry: &Value) -> Option<(&str, &[Value])> {
    let (name, rest) = entry.as_array()?.split_first()?;
    Some((name.as_str()?, rest))
}

/// `adp_<Query>RelayPreloader_<suffix>` names the query `<Query>`.
fn preloaded_query(preloader_id: &str) -> &str {
    let id = preloader_id.strip_prefix("adp_").unwrap_or(preloader_id);
    id.split_once("RelayPreloader_")
        .map_or(id, |(query, _)| query)
}

impl Found {
    fn walk_document(&mut self, root: &Value) -> Result<(), BootstrapError> {
        let Some(calls) = root.get("require").and_then(Value::as_array) else {
            return Ok(());
        };
        for call in calls {
            let Some((module, rest)) = call_parts(call) else {
                continue;
            };
            let server_js = matches!(module, "ScheduledServerJS" | "ScheduledServerJSWithCSS");
            if !server_js || rest.first().and_then(Value::as_str) != Some("handle") {
                continue;
            }
            let Some(items) = rest.get(2).and_then(Value::as_array) else {
                continue;
            };
            for item in items {
                self.walk_server_js_item(item)?;
            }
        }
        Ok(())
    }

    fn walk_server_js_item(&mut self, item: &Value) -> Result<(), BootstrapError> {
        match item {
            Value::Array(definitions) => definitions.iter().for_each(|d| self.keep_definition(d)),
            Value::Object(fields) => {
                let Some(bbox) = fields.get("__bbox").and_then(Value::as_object) else {
                    return Ok(());
                };
                let list = |key| {
                    bbox.get(key)
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                };
                for call in list("require") {
                    self.walk_bbox_call(call)?;
                }
                list("define").for_each(|d| self.keep_definition(d));
            }
            _ => {}
        }
        Ok(())
    }

    fn keep_definition(&mut self, definition: &Value) {
        let Some((name, rest)) = call_parts(definition) else {
            return;
        };
        let Some(module) = Module::named(name) else {
            return;
        };
        let registered = rest.get(2).and_then(Value::as_i64).is_some_and(|id| id > 0);
        if let (true, Some(config)) = (registered, rest.get(1)) {
            self.definitions[module as usize].push(config.clone());
        }
    }

    fn walk_bbox_call(&mut self, call: &Value) -> Result<(), BootstrapError> {
        let Some((module, rest)) = call_parts(call) else {
            return Ok(());
        };
        if module == "RelayPrefetchedStreamCache" {
            self.keep_prefetched_lightspeed(rest)
        } else if module == "CometPlatformRootClient"
            || module.starts_with("CometPlatformRootClient@")
        {
            self.keep_lightspeed_version(rest)
        } else {
            Ok(())
        }
    }

    /// `["RelayPrefetchedStreamCache", method, deps, [preloader_id, {"__bbox": {…}}]]`.
    fn keep_prefetched_lightspeed(&mut self, rest: &[Value]) -> Result<(), BootstrapError> {
        use BootstrapField::{LightspeedDependencies, LightspeedPayload};

        let Some(args) = rest.get(2).and_then(Value::as_array) else {
            return Ok(());
        };
        let (Some(preloader_id), Some(holder)) =
            (args.first().and_then(Value::as_str), args.get(1))
        else {
            return Ok(());
        };
        if preloaded_query(preloader_id) != LIGHTSPEED_QUERY {
            return Ok(());
        }
        let Some(bbox) = holder.get("__bbox").and_then(Value::as_object) else {
            return Ok(());
        };
        let request = match bbox
            .get("result")
            .and_then(|result| result.pointer("/data/viewer/lightspeed_web_request"))
        {
            None | Some(Value::Null) => return Ok(()),
            Some(Value::Object(request)) => request,
            Some(_) => return Err(BootstrapError::MalformedField(LightspeedPayload)),
        };
        let payload = match request.get("payload") {
            None | Some(Value::Null) => return Ok(()),
            Some(Value::String(text)) if text.is_empty() => return Ok(()),
            Some(Value::String(text)) => text,
            Some(_) => return Err(BootstrapError::MalformedField(LightspeedPayload)),
        };
        let dependencies = match request.get("dependencies") {
            Some(list @ Value::Array(_)) => list.clone(),
            None | Some(Value::Null) => {
                return Err(BootstrapError::MissingField(LightspeedDependencies));
            }
            Some(_) => return Err(BootstrapError::MalformedField(LightspeedDependencies)),
        };
        if self.lightspeed.len() >= MAX_LIGHTSPEED_PAYLOADS {
            return Err(BootstrapError::TooManyLightspeedPayloads);
        }
        self.lightspeed.push(InitialLightspeedPayload {
            preloader_id: preloader_id.to_owned(),
            complete: bbox.get("complete").and_then(Value::as_bool),
            payload: Zeroizing::new(payload.clone()),
            dependencies,
        });
        Ok(())
    }

    /// `["CometPlatformRootClient", "init", deps, [_, _, _, _, preloaders]]` or
    /// `["CometPlatformRootClient", "initialize", deps, [{"expectedPreloaders": preloaders}]]`.
    fn keep_lightspeed_version(&mut self, rest: &[Value]) -> Result<(), BootstrapError> {
        let malformed = BootstrapError::MalformedField(BootstrapField::LightspeedVersion);
        let args = rest.get(2);
        let preloaders = match rest.first().and_then(Value::as_str) {
            Some("init") => args.and_then(|args| args.get(4)),
            Some("initialize") => args
                .and_then(|args| args.get(0))
                .and_then(|first| first.get("expectedPreloaders")),
            _ => None,
        };
        let Some(preloaders) = preloaders.and_then(Value::as_array) else {
            return Ok(());
        };
        for preloader in preloaders {
            let Some(id) = preloader.get("preloaderID").and_then(Value::as_str) else {
                continue;
            };
            if !id.starts_with(LIGHTSPEED_PRELOADER_PREFIX) {
                continue;
            }
            let text = preloader
                .pointer("/variables/requestPayload")
                .and_then(Value::as_str)
                .ok_or(malformed)?;
            let request =
                Scrubbed(decode_bounded(text.as_bytes(), MAX_JSON_DEPTH).map_err(|_| malformed)?);
            match request.0.get("version") {
                None | Some(Value::Null) => {}
                Some(version) => match version.as_i64() {
                    Some(0) => {}
                    Some(version) if version > 0 => self.lightspeed_versions.push(version),
                    _ => return Err(malformed),
                },
            }
            break;
        }
        Ok(())
    }

    /// Read one field from every kept definition of `module`. Absent, null and
    /// empty-string values are skipped; differing values are a conflict.
    fn agreed<'v, T: PartialEq>(
        &'v self,
        module: Module,
        key: &str,
        field: BootstrapField,
        read: impl Fn(&'v Value) -> Option<T>,
    ) -> Result<Option<T>, BootstrapError> {
        let mut agreed = None;
        for config in &self.definitions[module as usize] {
            let fields: &Map<String, Value> = config
                .as_object()
                .ok_or(BootstrapError::MalformedField(field))?;
            let value = match fields.get(key) {
                None | Some(Value::Null) => continue,
                Some(Value::String(text)) if text.is_empty() => continue,
                Some(value) => read(value).ok_or(BootstrapError::MalformedField(field))?,
            };
            match &agreed {
                Some(previous) if *previous != value => {
                    return Err(BootstrapError::ConflictingField(field));
                }
                Some(_) => {}
                None => agreed = Some(value),
            }
        }
        Ok(agreed)
    }

    fn text(
        &self,
        module: Module,
        key: &str,
        field: BootstrapField,
    ) -> Result<Option<&str>, BootstrapError> {
        self.agreed(module, key, field, Value::as_str)
    }

    fn checked_text(
        &self,
        module: Module,
        key: &str,
        field: BootstrapField,
        valid: impl Fn(&str) -> bool,
    ) -> Result<Option<String>, BootstrapError> {
        match self.text(module, key, field)? {
            Some(text) if valid(text) => Ok(Some(text.to_owned())),
            Some(_) => Err(BootstrapError::MalformedField(field)),
            None => Ok(None),
        }
    }

    fn required_text(
        &self,
        module: Module,
        key: &str,
        field: BootstrapField,
        valid: impl Fn(&str) -> bool,
    ) -> Result<String, BootstrapError> {
        self.checked_text(module, key, field, valid)?
            .ok_or(BootstrapError::MissingField(field))
    }

    fn account(&self, key: &str, field: BootstrapField) -> Result<u64, BootstrapError> {
        match self.text(Module::CurrentUser, key, field)? {
            None => Err(BootstrapError::MissingField(field)),
            Some("0") => Err(BootstrapError::LoggedOut),
            Some(text) => parse_account_id(text).ok_or(BootstrapError::MalformedField(field)),
        }
    }

    fn dtsg_token(&self) -> Result<Zeroizing<String>, BootstrapError> {
        let field = BootstrapField::DtsgToken;
        // The token is published under two module names; either will do, but
        // two different tokens leave no safe choice.
        let token = match (
            self.text(Module::DtsgInitialData, "token", field)?,
            self.text(Module::DtsgInitData, "token", field)?,
        ) {
            (Some(current), Some(legacy)) if current != legacy => {
                return Err(BootstrapError::ConflictingField(field));
            }
            (Some(token), _) | (None, Some(token)) => token,
            (None, None) => return Err(BootstrapError::MissingField(field)),
        };
        if !is_visible_ascii(token, MAX_TOKEN_BYTES) {
            return Err(BootstrapError::MalformedField(field));
        }
        Ok(Zeroizing::new(token.to_owned()))
    }

    fn sprinkle(&self) -> Result<Option<SprinkleConfig>, BootstrapError> {
        use BootstrapField::{SprinkleParamName, SprinkleRandomize, SprinkleVersion};

        if self.definitions[Module::Sprinkle as usize].is_empty() {
            return Ok(None);
        }
        Ok(Some(SprinkleConfig {
            param_name: self.required_text(
                Module::Sprinkle,
                "param_name",
                SprinkleParamName,
                is_label,
            )?,
            should_randomize: self.agreed(
                Module::Sprinkle,
                "should_randomize",
                SprinkleRandomize,
                Value::as_bool,
            )?,
            version: self.agreed(Module::Sprinkle, "version", SprinkleVersion, Value::as_i64)?,
        }))
    }

    /// `None` when the page has no `MessengerWebInitData`. When it does, each
    /// field may be absent but must be well-formed if present.
    fn messenger_web_init(
        &self,
        account_id: u64,
    ) -> Result<Option<MessengerWebInit>, BootstrapError> {
        use BootstrapField as F;

        let module = Module::MessengerWebInit;
        if self.definitions[module as usize].is_empty() {
            return Ok(None);
        }
        // `appId` and `userId` are numbers on Facebook and strings elsewhere.
        let number_or_text = |value: &Value| match value {
            Value::String(text) => Some(text.clone()),
            Value::Number(number) => number.as_u64().map(|number| number.to_string()),
            _ => None,
        };
        let decimal = |max: usize| move |text: &String| is_decimal(text, max);
        let app_id = self
            .agreed(module, "appId", F::E2eeAppId, number_or_text)?
            .map(|text| decimal(MAX_NUMERIC_ID_BYTES)(&text).then_some(text))
            .map(|text| text.ok_or(BootstrapError::MalformedField(F::E2eeAppId)))
            .transpose()?;
        let user_id = match self.agreed(module, "userId", F::E2eeUserId, number_or_text)? {
            None => None,
            Some(text) => {
                let id =
                    parse_account_id(&text).ok_or(BootstrapError::MalformedField(F::E2eeUserId))?;
                if id != account_id {
                    return Err(BootstrapError::AccountMismatch);
                }
                Some(id)
            }
        };
        let opaque = |key, field| -> Result<Option<Zeroizing<String>>, BootstrapError> {
            Ok(self
                .checked_text(module, key, field, |text| {
                    text.len() <= MAX_TOKEN_BYTES && !text.chars().any(char::is_control)
                })?
                .map(Zeroizing::new))
        };
        Ok(Some(MessengerWebInit {
            app_id,
            crypto_auth_token: self.crypto_auth_token()?,
            user_id,
            session_id: opaque("sessionId", F::E2eeSessionId)?,
            logout_token: opaque("logoutToken", F::E2eeLogoutToken)?,
            account_key: opaque("accountKey", F::E2eeAccountKey)?,
            account_key_v2: opaque("accountKeyV2", F::E2eeAccountKeyV2)?,
        }))
    }

    /// `cryptoAuthToken: {encrypted_serialized_cat, expiration_time_in_seconds}`.
    /// An expiry without a token is malformed; a token may lack an expiry.
    fn crypto_auth_token(&self) -> Result<Option<CryptoAuthToken>, BootstrapError> {
        use BootstrapField::{
            CryptoAuthToken as Object, CryptoAuthTokenExpiry, CryptoAuthTokenValue,
        };

        let Some(fields) = self.agreed(
            Module::MessengerWebInit,
            "cryptoAuthToken",
            Object,
            Value::as_object,
        )?
        else {
            return Ok(None);
        };
        let token = match fields.get("encrypted_serialized_cat") {
            None | Some(Value::Null) => None,
            Some(Value::String(text)) if text.is_empty() => None,
            Some(Value::String(text)) if is_visible_ascii(text, MAX_CAT_BYTES) => Some(text),
            Some(_) => return Err(BootstrapError::MalformedField(CryptoAuthTokenValue)),
        };
        let expires_at = match fields.get("expiration_time_in_seconds") {
            None | Some(Value::Null) => None,
            Some(value) => match value.as_i64() {
                Some(seconds) if seconds > 0 => Some(seconds),
                _ => return Err(BootstrapError::MalformedField(CryptoAuthTokenExpiry)),
            },
        };
        match (token, expires_at) {
            (Some(token), expires_at) => Ok(Some(CryptoAuthToken::new(token.clone(), expires_at))),
            (None, None) => Ok(None),
            (None, Some(_)) => Err(BootstrapError::MalformedField(CryptoAuthTokenValue)),
        }
    }

    fn ajax_params(&self, account_id: u64) -> Result<Option<AjaxParams>, BootstrapError> {
        let mut agreed: Option<AjaxParams> = None;
        for script in &self.ajax {
            let url = script
                .get("u")
                .and_then(Value::as_str)
                .filter(|url| !url.is_empty() && url.len() <= MAX_URL_BYTES)
                .ok_or(BootstrapError::MalformedField(BootstrapField::AjaxUrl))?;
            let params = parse_ajax_url(url, account_id)?;
            match &agreed {
                Some(previous) if *previous != params => {
                    return Err(BootstrapError::ConflictingField(BootstrapField::AjaxUrl));
                }
                Some(_) => {}
                None => agreed = Some(params),
            }
        }
        Ok(agreed)
    }

    fn lightspeed_version(&self) -> Result<Option<i64>, BootstrapError> {
        let mut versions = self.lightspeed_versions.iter().copied();
        let first = versions.next();
        if versions.any(|version| Some(version) != first) {
            return Err(BootstrapError::ConflictingField(
                BootstrapField::LightspeedVersion,
            ));
        }
        Ok(first)
    }

    fn assemble(mut self, cookies: &WebSessionCookies) -> Result<BootstrapPage, BootstrapError> {
        use BootstrapField as F;

        // Identity first: a page for another account must never yield tokens.
        let expected = cookies.account_id();
        let user_id = self.account("USER_ID", F::UserId)?;
        let account_id = self.account("ACCOUNT_ID", F::AccountId)?;
        if user_id != expected || account_id != expected {
            return Err(BootstrapError::AccountMismatch);
        }
        let ajax = self.ajax_params(expected)?;

        let decimal = |max: usize| move |text: &str| is_decimal(text, max);
        let sync = |text: &str| text.len() <= MAX_SYNC_PARAM_BYTES;
        let gateway_label = |key, field| self.checked_text(Module::Gateway, key, field, is_label);

        let user = CurrentUser {
            user_id,
            account_id,
            app_id: self.required_text(
                Module::CurrentUser,
                "APP_ID",
                F::AppId,
                decimal(MAX_NUMERIC_ID_BYTES),
            )?,
            name: self.checked_text(Module::CurrentUser, "NAME", F::Name, |text| {
                text.len() <= MAX_NAME_BYTES && !text.chars().any(char::is_control)
            })?,
        };
        let fb_dtsg = self.dtsg_token()?;
        let lsd = Zeroizing::new(self.required_text(Module::Lsd, "token", F::LsdToken, |t| {
            is_visible_ascii(t, MAX_TOKEN_BYTES)
        })?);
        let gateway = GatewayConfig {
            app_id: self.required_text(
                Module::Gateway,
                "appId",
                F::GatewayAppId,
                decimal(MAX_NUMERIC_ID_BYTES),
            )?,
            endpoint: self.checked_text(Module::Gateway, "endpoint", F::GatewayEndpoint, |t| {
                is_visible_ascii(t, MAX_URL_BYTES)
            })?,
            dgw_version: gateway_label("dgwVersion", F::GatewayVersion)?,
            app_version: gateway_label("appVersion", F::GatewayAppVersion)?,
            auth_type: gateway_label("authType", F::GatewayAuthType)?,
        };
        let mqtt_client_id =
            self.required_text(Module::MqttDeviceId, "clientID", F::MqttClientId, |t| {
                is_visible_ascii(t, MAX_CLIENT_ID_BYTES)
            })?;
        let sync_params = SyncParams {
            mailbox: self.required_text(Module::SyncParams, "mailbox", F::SyncMailbox, sync)?,
            contact: self.required_text(Module::SyncParams, "contact", F::SyncContact, sync)?,
            e2ee: self.required_text(Module::SyncParams, "e2ee", F::SyncE2ee, sync)?,
        };
        let sprinkle = self.sprinkle()?;
        let messenger_web = self.messenger_web_init(expected)?;
        let lightspeed_version = self.lightspeed_version()?;
        Ok(BootstrapPage {
            fb_dtsg,
            lsd,
            user,
            gateway,
            mqtt_client_id,
            sync_params,
            sprinkle,
            messenger_web,
            ajax,
            lightspeed_version,
            initial_lightspeed: std::mem::take(&mut self.lightspeed),
            skipped_scripts: self.skipped_scripts,
        })
    }
}

/// Read `jazoest`, `__comet_req` and `__user` from the `__eqmc` AJAX URL.
fn parse_ajax_url(url: &str, account_id: u64) -> Result<AjaxParams, BootstrapError> {
    use BootstrapField::{AjaxUrl, AjaxUser, CometReq, Jazoest};

    // Only the query matters; the base just lets relative URLs resolve.
    let resolved = Url::parse("https://www.facebook.com/")
        .and_then(|base| base.join(url))
        .map_err(|_| BootstrapError::MalformedField(AjaxUrl))?;
    let (mut jazoest, mut comet_req, mut user) = (None, None, None);
    for (key, value) in resolved.query_pairs() {
        let (slot, field) = match key.as_ref() {
            "jazoest" => (&mut jazoest, Jazoest),
            "__comet_req" => (&mut comet_req, CometReq),
            "__user" => (&mut user, AjaxUser),
            _ => continue,
        };
        if slot.is_some() || !is_decimal(&value, MAX_NUMERIC_ID_BYTES) {
            return Err(BootstrapError::MalformedField(field));
        }
        *slot = Some(value.into_owned());
    }
    if user.is_some_and(|user| parse_account_id(&user) != Some(account_id)) {
        return Err(BootstrapError::AccountMismatch);
    }
    Ok(AjaxParams { jazoest, comet_req })
}

pub(super) fn is_visible_ascii(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && text.bytes().all(|byte| byte.is_ascii_graphic())
}

fn is_decimal(text: &str, max: usize) -> bool {
    !text.is_empty() && text.len() <= max && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_label(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= MAX_LABEL_BYTES
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn find_ignoring_case(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window.eq_ignore_ascii_case(needle))
}

struct ScriptTag<'a> {
    id: Option<&'a [u8]>,
    json_type: bool,
    body: &'a [u8],
}

/// Visit each `<script>` element in document order. Comments are skipped.
/// Script bodies are raw text that ends at the first `</script`, as in HTML.
/// Attribute values are compared without entity decoding.
fn for_each_script<'a>(
    html: &'a [u8],
    mut visit: impl FnMut(ScriptTag<'a>) -> Result<(), BootstrapError>,
) -> Result<(), BootstrapError> {
    let mut at = 0;
    while let Some(offset) = html[at..].iter().position(|&byte| byte == b'<') {
        let start = at + offset;
        let rest = &html[start..];
        if rest.starts_with(b"<!--") {
            match find(&rest[4..], b"-->") {
                Some(end) => {
                    at = start + 4 + end + 3;
                    continue;
                }
                None => return Ok(()),
            }
        }
        let opens_script = rest.len() > 7
            && rest[..7].eq_ignore_ascii_case(b"<script")
            && (rest[7].is_ascii_whitespace() || matches!(rest[7], b'>' | b'/'));
        if !opens_script {
            at = start + 1;
            continue;
        }
        let (id, json_type, body_start) = read_script_attributes(html, start + 7)?;
        let body_len = find_ignoring_case(&html[body_start..], b"</script")
            .ok_or(BootstrapError::MalformedHtml)?;
        visit(ScriptTag {
            id,
            json_type,
            body: &html[body_start..body_start + body_len],
        })?;
        at = body_start + body_len + b"</script".len();
    }
    Ok(())
}

/// Read attributes from just after `<script` to the closing `>`. Returns the
/// first `id`, whether the first `type` is `application/json`, and the offset
/// after `>`.
fn read_script_attributes(
    html: &[u8],
    mut at: usize,
) -> Result<(Option<&[u8]>, bool, usize), BootstrapError> {
    let (mut id, mut kind): (Option<&[u8]>, Option<&[u8]>) = (None, None);
    let skip_space = |at: &mut usize| {
        while html.get(*at).is_some_and(u8::is_ascii_whitespace) {
            *at += 1;
        }
    };
    loop {
        while html
            .get(at)
            .is_some_and(|byte| byte.is_ascii_whitespace() || *byte == b'/')
        {
            at += 1;
        }
        match html.get(at) {
            None => return Err(BootstrapError::MalformedHtml),
            Some(b'>') => {
                let json_type = kind.is_some_and(|kind| {
                    kind.trim_ascii().eq_ignore_ascii_case(b"application/json")
                });
                return Ok((id, json_type, at + 1));
            }
            Some(_) => {}
        }
        let name_start = at;
        while html
            .get(at)
            .is_some_and(|byte| !byte.is_ascii_whitespace() && !matches!(byte, b'=' | b'>' | b'/'))
        {
            at += 1;
        }
        let name = &html[name_start..at];
        skip_space(&mut at);
        let mut value: &[u8] = b"";
        if html.get(at) == Some(&b'=') {
            at += 1;
            skip_space(&mut at);
            match html.get(at) {
                Some(&quote @ (b'"' | b'\'')) => {
                    let close = html[at + 1..]
                        .iter()
                        .position(|&byte| byte == quote)
                        .ok_or(BootstrapError::MalformedHtml)?;
                    value = &html[at + 1..at + 1 + close];
                    at += close + 2;
                }
                Some(_) => {
                    let value_start = at;
                    while html
                        .get(at)
                        .is_some_and(|byte| !byte.is_ascii_whitespace() && *byte != b'>')
                    {
                        at += 1;
                    }
                    value = &html[value_start..at];
                }
                None => return Err(BootstrapError::MalformedHtml),
            }
        }
        if name.eq_ignore_ascii_case(b"id") && id.is_none() {
            id = Some(value);
        } else if name.eq_ignore_ascii_case(b"type") && kind.is_none() {
            kind = Some(value);
        }
    }
}

#[cfg(test)]
mod tests;
