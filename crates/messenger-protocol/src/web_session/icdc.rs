//! Device registration for end-to-end encrypted chats: the single
//! `reg-e2ee` call, `fb_register_v2`.
//!
//! It registers a new companion device and returns its `wa_device_id`. It is
//! a form POST whose body carries the CAT from the bootstrap page and the
//! device's public keys. There is no identity fetch before it: `fb_icdc_fetch`
//! answered HTTP 404 in live testing on 2026-12-20, so the protocol is one
//! call.
//!
//! Keys and the signature are produced elsewhere and arrive here as opaque
//! bytes. Nothing in this module signs, hashes or sends. Registration creates
//! a device on the account that is visible to its contacts; a caller must
//! guard against registering twice.

use std::fmt;

use base64::{Engine, engine::general_purpose::STANDARD};
use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use super::{
    cookies::WebSessionCookies,
    graphql::FormFields,
    json::{JsonFault, Scrubbed, decode_bounded},
    page::{BootstrapPage, CryptoAuthToken},
    request::{BROWSER_USER_AGENT, HeaderNames, WebHost, sensitive},
};

pub const ICDC_REGISTER_URL: &str = "https://reg-e2ee.facebook.com/v2/fb_register_v2";

const FORM_CONTENT_TYPE: &str = "application/x-www-form-urlencoded; charset=UTF-8";
/// The key-type byte of a Curve25519 ("Djb") key.
const KEY_TYPE_DJB: u8 = 0x05;
/// The registered product, as the register answer names it.
const PRODUCT: &str = "msgr";
const MAX_RESPONSE_BYTES: usize = 256 * 1024;
const RESPONSE_DEPTH: usize = 16;
const MAX_SIGNED_PREKEY_ID: u32 = 0x00FF_FFFF;

/// Whether the session cookies ride along. The notes could not establish
/// that the registration host wants them (the CAT is in the body), so the
/// caller chooses; `Omit` sends the fewest secrets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IcdcCookies {
    Omit,
    Include,
}

/// Request construction failures. None carries a token or key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IcdcRequestError {
    /// The page has no `MessengerWebInitData` at all.
    NoMessengerWebInit,
    NoAppId,
    NoCryptoAuthToken,
    /// The CAT's stated expiry is at or before `now`; refresh it first.
    TokenExpired,
    /// The page and cookies belong to different accounts.
    AccountMismatch,
    /// Not a UUID in `8-4-4-4-12` hexadecimal form.
    InvalidDeviceId,
    /// The signed pre-key id does not fit the three bytes the wire has.
    InvalidSignedPreKeyId,
    InvalidHeaderValue,
    Encode,
}

impl fmt::Display for IcdcRequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoMessengerWebInit => "bootstrap page has no MessengerWebInitData",
            Self::NoAppId => "bootstrap page has no end-to-end encryption app id",
            Self::NoCryptoAuthToken => "bootstrap page has no crypto auth token",
            Self::TokenExpired => "crypto auth token has expired",
            Self::AccountMismatch => "bootstrap page and cookies belong to different accounts",
            Self::InvalidDeviceId => "device id is not a UUID",
            Self::InvalidSignedPreKeyId => "signed pre-key id does not fit three bytes",
            Self::InvalidHeaderValue => "request header value is invalid",
            Self::Encode => "request body could not be encoded",
        })
    }
}

impl std::error::Error for IcdcRequestError {}

/// What the new device presents. Everything is opaque bytes made by the
/// caller's crypto: public keys are 32 bytes (no `0x05` type prefix), the
/// signature is 64.
pub struct IcdcRegistration<'a> {
    /// The random 32-bit registration id.
    pub registration_id: u32,
    pub identity_public: &'a [u8; 32],
    /// At most 24 bits; the wire carries its low three bytes.
    pub signed_prekey_id: u32,
    pub signed_prekey_public: &'a [u8; 32],
    pub signed_prekey_signature: &'a [u8; 64],
}

impl fmt::Debug for IcdcRegistration<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IcdcRegistration").finish_non_exhaustive()
    }
}

/// A described POST to `reg-e2ee.facebook.com`. Not sent by this crate.
pub struct IcdcRequest {
    url: &'static str,
    headers: HeaderMap,
    fields: FormFields,
    body: Zeroizing<Vec<u8>>,
}

impl IcdcRequest {
    pub fn method(&self) -> &'static str {
        "POST"
    }

    pub fn url(&self) -> &'static str {
        self.url
    }

    /// Includes the cookies under [`IcdcCookies::Include`]; treat as secret.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// The form fields in name order. Values include the CAT and keys.
    pub fn fields(&self) -> &FormFields {
        &self.fields
    }

    /// `application/x-www-form-urlencoded` bytes; treat as secret.
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}

impl fmt::Debug for IcdcRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IcdcRequest")
            .field("url", &self.url)
            .field("header_names", &HeaderNames(&self.headers))
            .field("fields", &self.fields)
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

/// Session values the request sends.
struct Session<'a> {
    fbid: String,
    cat: &'a CryptoAuthToken,
    app_id: &'a str,
}

fn session<'a>(
    cookies: &WebSessionCookies,
    page: &'a BootstrapPage,
    now: i64,
) -> Result<Session<'a>, IcdcRequestError> {
    let user_id = page.current_user().user_id();
    if user_id != cookies.account_id() {
        return Err(IcdcRequestError::AccountMismatch);
    }
    let init = page
        .messenger_web_init()
        .ok_or(IcdcRequestError::NoMessengerWebInit)?;
    let app_id = init.app_id().ok_or(IcdcRequestError::NoAppId)?;
    let cat = init
        .crypto_auth_token()
        .ok_or(IcdcRequestError::NoCryptoAuthToken)?;
    if cat.is_expired(now) {
        return Err(IcdcRequestError::TokenExpired);
    }
    Ok(Session {
        fbid: user_id.to_string(),
        cat,
        app_id,
    })
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn common_fields(session: &Session<'_>, device_id: &str) -> Result<FormFields, IcdcRequestError> {
    if !is_uuid(device_id) {
        return Err(IcdcRequestError::InvalidDeviceId);
    }
    let mut fields = FormFields::new();
    fields.push("fbid", session.fbid.as_str());
    fields.push("fb_cat", session.cat.as_str());
    fields.push("app_id", session.app_id);
    fields.push("device_id", device_id.to_ascii_lowercase());
    Ok(fields)
}

fn finish(
    host: WebHost,
    url: &'static str,
    cookies: &WebSessionCookies,
    policy: IcdcCookies,
    fields: FormFields,
) -> Result<IcdcRequest, IcdcRequestError> {
    let fields = fields.sorted();
    let body = fields.encode().map_err(|_| IcdcRequestError::Encode)?;
    let fixed = |name: &'static str, value: &'static str| {
        (
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        )
    };
    let mut headers = HeaderMap::new();
    for (name, value) in [
        fixed("content-type", FORM_CONTENT_TYPE),
        fixed("accept-language", "en-US,en;q=0.9"),
        fixed("user-agent", BROWSER_USER_AGENT),
        fixed("sec-fetch-dest", "empty"),
        fixed("sec-fetch-mode", "cors"),
        fixed("sec-fetch-site", "cross-site"),
        fixed("origin", host.origin()),
        fixed("referer", host.messages_url()),
    ] {
        headers.insert(name, value);
    }
    debug_assert!(headers.contains_key(CONTENT_TYPE));
    if policy == IcdcCookies::Include {
        headers.insert(
            HeaderName::from_static("cookie"),
            sensitive(&cookies.cookie_header())
                .map_err(|_| IcdcRequestError::InvalidHeaderValue)?,
        );
    }
    Ok(IcdcRequest {
        url,
        headers,
        fields,
        body,
    })
}

/// Describe `fb_register_v2`.
pub fn prepare_icdc_register_request(
    host: WebHost,
    cookies: &WebSessionCookies,
    page: &BootstrapPage,
    device_id: &str,
    registration: &IcdcRegistration<'_>,
    now: i64,
    cookie_policy: IcdcCookies,
) -> Result<IcdcRequest, IcdcRequestError> {
    if registration.signed_prekey_id > MAX_SIGNED_PREKEY_ID {
        return Err(IcdcRequestError::InvalidSignedPreKeyId);
    }
    let session = session(cookies, page, now)?;
    let mut fields = common_fields(&session, device_id)?;
    let b64 = |bytes: &[u8]| STANDARD.encode(bytes);
    fields.push("e_regid", b64(&registration.registration_id.to_be_bytes()));
    fields.push("e_keytype", b64(&[KEY_TYPE_DJB]));
    fields.push("e_ident", b64(registration.identity_public));
    fields.push(
        "e_skey_id",
        b64(&registration.signed_prekey_id.to_be_bytes()[1..]),
    );
    fields.push("e_skey_val", b64(registration.signed_prekey_public));
    fields.push("e_skey_sig", b64(registration.signed_prekey_signature));
    finish(host, ICDC_REGISTER_URL, cookies, cookie_policy, fields)
}

/// Why an answer from `reg-e2ee` was not usable. None carries content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IcdcResponseError {
    /// HTTP 401: the web session or the CAT is bad. Reload the session.
    Unauthorized,
    /// Any other non-2xx status.
    HttpStatus(u16),
    InputTooLarge,
    MalformedJson,
    RepeatedJsonKey,
    NestingTooDeep,
    /// The inner `status` is present and not 200.
    InnerStatus(i64),
    MissingField(&'static str),
    MalformedField(&'static str),
    /// `product` is present and not `msgr`.
    UnexpectedProduct,
}

impl fmt::Display for IcdcResponseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unauthorized => f.write_str("registration host rejected the session or CAT"),
            Self::HttpStatus(status) => write!(f, "registration host answered HTTP {status}"),
            Self::InputTooLarge => f.write_str("registration answer exceeds local size limit"),
            Self::MalformedJson => f.write_str("registration answer is not a JSON object"),
            Self::RepeatedJsonKey => f.write_str("registration answer repeats a JSON key"),
            Self::NestingTooDeep => f.write_str("registration answer exceeds local nesting limit"),
            Self::InnerStatus(status) => write!(f, "registration answer has status {status}"),
            Self::MissingField(name) => write!(f, "registration answer lacks {name}"),
            Self::MalformedField(name) => write!(f, "registration answer has malformed {name}"),
            Self::UnexpectedProduct => f.write_str("registration answer is for another product"),
        }
    }
}

impl std::error::Error for IcdcResponseError {}

fn answer_object(http_status: u16, body: &[u8]) -> Result<Scrubbed, IcdcResponseError> {
    match http_status {
        401 => return Err(IcdcResponseError::Unauthorized),
        200..=299 => {}
        other => return Err(IcdcResponseError::HttpStatus(other)),
    }
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(IcdcResponseError::InputTooLarge);
    }
    let document = decode_bounded(body.trim_ascii(), RESPONSE_DEPTH)
        .map(Scrubbed)
        .map_err(|fault| match fault {
            JsonFault::Syntax => IcdcResponseError::MalformedJson,
            JsonFault::RepeatedKey => IcdcResponseError::RepeatedJsonKey,
            JsonFault::TooDeep => IcdcResponseError::NestingTooDeep,
        })?;
    if document.0.is_object() {
        Ok(document)
    } else {
        Err(IcdcResponseError::MalformedJson)
    }
}

/// The inner `status`, when present, must be 200.
fn check_inner_status(object: &Map<String, Value>) -> Result<(), IcdcResponseError> {
    match object.get("status") {
        None | Some(Value::Null) => Ok(()),
        Some(value) => match value.as_i64() {
            Some(200) => Ok(()),
            Some(other) => Err(IcdcResponseError::InnerStatus(other)),
            None => Err(IcdcResponseError::MalformedField("status")),
        },
    }
}

/// The `fb_register_v2` answer.
#[derive(Clone, PartialEq, Eq)]
pub struct IcdcRegisterResponse {
    wa_device_id: u16,
    icdc_success: Option<bool>,
    registration_type: Option<String>,
}

impl IcdcRegisterResponse {
    /// The new device's id; with the account's fbid it forms the device JID
    /// `<fbid>:<wa_device_id>@msgr`.
    pub fn wa_device_id(&self) -> u16 {
        self.wa_device_id
    }

    /// `icdc_success`, which the server does not always send.
    pub fn icdc_success(&self) -> Option<bool> {
        self.icdc_success
    }

    /// `type`, `"new"` for a first registration.
    pub fn registration_type(&self) -> Option<&str> {
        self.registration_type.as_deref()
    }
}

impl fmt::Debug for IcdcRegisterResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IcdcRegisterResponse")
            .field("wa_device_id", &self.wa_device_id)
            .field("icdc_success", &self.icdc_success)
            .field("registration_type", &self.registration_type)
            .finish()
    }
}

/// Read the answer to `fb_register_v2`: inner `status` 200 and `wa_device_id`
/// are required; `product`, when present, must be `msgr`.
pub fn parse_icdc_register_response(
    http_status: u16,
    body: &[u8],
) -> Result<IcdcRegisterResponse, IcdcResponseError> {
    let document = answer_object(http_status, body)?;
    let object = document
        .0
        .as_object()
        .ok_or(IcdcResponseError::MalformedJson)?;
    match object.get("status") {
        None | Some(Value::Null) => return Err(IcdcResponseError::MissingField("status")),
        Some(_) => check_inner_status(object)?,
    }
    match object.get("product") {
        None | Some(Value::Null) => {}
        Some(Value::String(product)) if product == PRODUCT => {}
        Some(Value::String(_)) => return Err(IcdcResponseError::UnexpectedProduct),
        Some(_) => return Err(IcdcResponseError::MalformedField("product")),
    }
    let wa_device_id = match object.get("wa_device_id") {
        None | Some(Value::Null) => return Err(IcdcResponseError::MissingField("wa_device_id")),
        Some(value) => value
            .as_u64()
            .and_then(|id| u16::try_from(id).ok())
            .ok_or(IcdcResponseError::MalformedField("wa_device_id"))?,
    };
    let icdc_success = match object.get("icdc_success") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(flag)) => Some(*flag),
        Some(_) => return Err(IcdcResponseError::MalformedField("icdc_success")),
    };
    let registration_type = match object.get("type") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) if text.len() <= 32 && !text.chars().any(char::is_control) => {
            Some(text.clone())
        }
        Some(_) => return Err(IcdcResponseError::MalformedField("type")),
    };
    Ok(IcdcRegisterResponse {
        wa_device_id,
        icdc_success,
        registration_type,
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::web_session::parse_bootstrap_page;

    const ACCOUNT: &str = "100000000000001";
    const DEVICE: &str = "00000000-0000-4000-8000-00000000d1d0";
    const NOW: i64 = 1_799_990_000;
    const EXPIRY: i64 = 1_800_000_000;

    fn cookies() -> WebSessionCookies {
        WebSessionCookies::from_cookie_header(&format!(
            "c_user={ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
        ))
        .unwrap()
    }

    fn page_with(web_init: Option<Value>) -> BootstrapPage {
        let define = |name: &str, config: Value| json!([name, [], config, 7]);
        let mut defines = vec![
            define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
            define("LSD", json!({"token": "synthetic-lsd"})),
            define(
                "CurrentUserInitialData",
                json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": ACCOUNT, "APP_ID": "1000000000000099"}),
            ),
            define("DGWWebConfig", json!({"appId": "1000000000000098"})),
            define("MqttWebDeviceID", json!({"clientID": "synthetic-client"})),
            define(
                "LSPlatformMessengerSyncParams",
                json!({"mailbox": "{}", "contact": "{}", "e2ee": "{}"}),
            ),
        ];
        if let Some(config) = web_init {
            defines.push(define("MessengerWebInitData", config));
        }
        let script = json!({"require": [["ScheduledServerJS", "handle", null, [{"__bbox": {"define": defines}}]]]});
        let html = format!("<script type=\"application/json\">{script}</script>");
        parse_bootstrap_page(html.as_bytes(), &cookies()).unwrap()
    }

    fn init(expiry: i64) -> Value {
        json!({
            "appId": 1000000000000097_i64,
            "cryptoAuthToken": {
                "encrypted_serialized_cat": "synthetic-cat",
                "expiration_time_in_seconds": expiry,
            },
        })
    }

    fn page() -> BootstrapPage {
        page_with(Some(init(EXPIRY)))
    }

    struct Keys {
        identity: [u8; 32],
        prekey: [u8; 32],
        signature: [u8; 64],
    }

    fn keys() -> Keys {
        Keys {
            identity: [0x11; 32],
            prekey: [0x22; 32],
            signature: [0x33; 64],
        }
    }

    fn registration(keys: &Keys) -> IcdcRegistration<'_> {
        IcdcRegistration {
            registration_id: 0x0102_0304,
            identity_public: &keys.identity,
            signed_prekey_id: 0x0001_0203,
            signed_prekey_public: &keys.prekey,
            signed_prekey_signature: &keys.signature,
        }
    }

    /// Build a register request with every input chosen by the caller.
    fn build(
        host: WebHost,
        cookies: &WebSessionCookies,
        page: &BootstrapPage,
        device: &str,
        now: i64,
        policy: IcdcCookies,
    ) -> Result<IcdcRequest, IcdcRequestError> {
        let keys = keys();
        prepare_icdc_register_request(
            host,
            cookies,
            page,
            device,
            &registration(&keys),
            now,
            policy,
        )
    }

    fn register(
        page: &BootstrapPage,
        registration: &IcdcRegistration<'_>,
        now: i64,
    ) -> Result<IcdcRequest, IcdcRequestError> {
        prepare_icdc_register_request(
            WebHost::Facebook,
            &cookies(),
            page,
            DEVICE,
            registration,
            now,
            IcdcCookies::Omit,
        )
    }

    #[test]
    fn a_refreshed_cat_replaces_the_pages_token_in_later_requests() {
        let mut page = page();
        let fresh = crate::web_session::parse_cat_refresh_response(
            br#"{"data":{"secure_message_over_wa_cat_query":
                {"encrypted_serialized_cat":"refreshed-cat","expiration_time_in_seconds":1800090000}}}"#,
        )
        .unwrap();
        assert!(page.replace_crypto_auth_token(fresh));
        let request = build(
            WebHost::Facebook,
            &cookies(),
            &page,
            DEVICE,
            EXPIRY + 5,
            IcdcCookies::Omit,
        )
        .unwrap();
        let body = std::str::from_utf8(request.body()).unwrap();
        assert!(body.contains("fb_cat=refreshed-cat"), "{body}");
        // A page without the module cannot hold a token.
        let mut bare = page_with(None);
        let again = crate::web_session::parse_cat_refresh_response(
            br#"{"data":{"secure_message_over_wa_cat_query":
                {"encrypted_serialized_cat":"x","expiration_time_in_seconds":1800090000}}}"#,
        )
        .unwrap();
        assert!(!bare.replace_crypto_auth_token(again));
    }

    #[test]
    fn register_request_is_a_form_post_with_the_expected_headers() {
        let request = build(
            WebHost::Facebook,
            &cookies(),
            &page(),
            DEVICE,
            NOW,
            IcdcCookies::Omit,
        )
        .unwrap();
        assert_eq!(request.method(), "POST");
        assert_eq!(request.url(), ICDC_REGISTER_URL);
        assert_eq!(
            request.url(),
            "https://reg-e2ee.facebook.com/v2/fb_register_v2"
        );
        let headers = request.headers();
        assert_eq!(
            headers["content-type"],
            "application/x-www-form-urlencoded; charset=UTF-8"
        );
        assert_eq!(headers["accept-language"], "en-US,en;q=0.9");
        assert_eq!(
            headers["user-agent"],
            crate::web_session::request::BROWSER_USER_AGENT
        );
        assert_eq!(headers["sec-fetch-dest"], "empty");
        assert_eq!(headers["sec-fetch-mode"], "cors");
        assert_eq!(headers["sec-fetch-site"], "cross-site");
        assert_eq!(headers["origin"], "https://www.facebook.com");
        assert_eq!(headers["referer"], "https://www.facebook.com/messages/");
        assert!(!headers.contains_key("cookie"));
    }

    #[test]
    fn cookies_ride_along_only_when_asked() {
        let request = build(
            WebHost::Messenger,
            &cookies(),
            &page(),
            DEVICE,
            NOW,
            IcdcCookies::Include,
        )
        .unwrap();
        let cookie = &request.headers()["cookie"];
        assert!(cookie.is_sensitive());
        assert!(cookie.to_str().unwrap().contains("xs=synthetic-xs"));
        assert_eq!(request.headers()["origin"], "https://www.messenger.com");
        assert_eq!(request.headers()["referer"], "https://www.messenger.com/");
    }

    #[test]
    fn device_id_is_checked_and_lowercased() {
        let build = |device: &str| {
            build(
                WebHost::Facebook,
                &cookies(),
                &page(),
                device,
                NOW,
                IcdcCookies::Omit,
            )
        };
        for bad in [
            "",
            "not-a-uuid",
            "00000000000040008000000000d1d0xx",
            &DEVICE.replace('-', "_"),
            &format!("{DEVICE}0"),
        ] {
            assert_eq!(
                build(bad).unwrap_err(),
                IcdcRequestError::InvalidDeviceId,
                "{bad}"
            );
        }
        let upper = build(&DEVICE.replace("d1d0", "D1D0")).unwrap();
        assert_eq!(upper.fields().get("device_id"), Some(DEVICE));
    }

    #[test]
    fn register_request_encodes_every_documented_field() {
        let keys = keys();
        let request = register(&page(), &registration(&keys), NOW).unwrap();
        assert_eq!(
            request.url(),
            "https://reg-e2ee.facebook.com/v2/fb_register_v2"
        );
        let fields = request.fields();
        let b64 = |bytes: &[u8]| STANDARD.encode(bytes);
        // Exactly these ten fields, in the name order the body is sorted in.
        assert_eq!(
            fields.iter().map(|(name, _)| name).collect::<Vec<_>>(),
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
        assert_eq!(fields.get("fbid"), Some(ACCOUNT));
        assert_eq!(fields.get("fb_cat"), Some("synthetic-cat"));
        assert_eq!(fields.get("app_id"), Some("1000000000000097"));
        assert_eq!(fields.get("device_id"), Some(DEVICE));
        assert_eq!(fields.get("e_regid"), Some("AQIDBA=="));
        assert_eq!(fields.get("e_keytype"), Some("BQ=="));
        assert_eq!(fields.get("e_ident"), Some(b64(&keys.identity).as_str()));
        // Three bytes, not four.
        assert_eq!(fields.get("e_skey_id"), Some("AQID"));
        assert_eq!(fields.get("e_skey_val"), Some(b64(&keys.prekey).as_str()));
        assert_eq!(
            fields.get("e_skey_sig"),
            Some(b64(&keys.signature).as_str())
        );
        // Standard base64 keeps `+`, `/` and `=`; the body percent-encodes them.
        let body = std::str::from_utf8(request.body()).unwrap();
        assert!(body.contains("e_regid=AQIDBA%3D%3D"));
        assert!(!body.contains("AQIDBA=="));
    }

    #[test]
    fn register_request_refuses_bad_inputs() {
        let keys = keys();
        let good = registration(&keys);
        let with = |change: &dyn Fn(&mut IcdcRegistration<'_>)| {
            let mut value = registration(&keys);
            change(&mut value);
            register(&page(), &value, NOW).unwrap_err()
        };
        assert!(register(&page(), &good, NOW).is_ok());
        assert_eq!(
            with(&|r| r.signed_prekey_id = 0x0100_0000),
            IcdcRequestError::InvalidSignedPreKeyId
        );
        assert!(
            register(
                &page(),
                &IcdcRegistration {
                    signed_prekey_id: 0x00FF_FFFF,
                    ..registration(&keys)
                },
                NOW
            )
            .is_ok()
        );
    }

    #[test]
    fn missing_or_expired_session_data_is_named() {
        let keys = keys();
        let try_build = |page: &BootstrapPage, now: i64| {
            build(
                WebHost::Facebook,
                &cookies(),
                page,
                DEVICE,
                now,
                IcdcCookies::Omit,
            )
            .unwrap_err()
        };
        assert_eq!(
            try_build(&page_with(None), NOW),
            IcdcRequestError::NoMessengerWebInit
        );
        assert_eq!(
            try_build(
                &page_with(Some(json!({"appId": 1000000000000097_i64}))),
                NOW
            ),
            IcdcRequestError::NoCryptoAuthToken
        );
        let mut no_app = init(EXPIRY);
        no_app.as_object_mut().unwrap().remove("appId");
        assert_eq!(
            try_build(&page_with(Some(no_app)), NOW),
            IcdcRequestError::NoAppId
        );
        // Expired exactly at, and after, the stated expiry.
        assert_eq!(try_build(&page(), EXPIRY), IcdcRequestError::TokenExpired);
        assert_eq!(
            try_build(&page(), EXPIRY + 1),
            IcdcRequestError::TokenExpired
        );
        assert_eq!(
            register(&page(), &registration(&keys), EXPIRY).unwrap_err(),
            IcdcRequestError::TokenExpired
        );
        // A token with no stated expiry is let through.
        let undated = json!({"appId": 1000000000000097_i64, "cryptoAuthToken": {"encrypted_serialized_cat": "synthetic-cat"}});
        assert!(
            build(
                WebHost::Facebook,
                &cookies(),
                &page_with(Some(undated)),
                DEVICE,
                NOW,
                IcdcCookies::Omit
            )
            .is_ok()
        );
        let other = WebSessionCookies::from_cookie_header(
            "c_user=100000000000002; xs=synthetic-xs; datr=synthetic-datr",
        )
        .unwrap();
        assert_eq!(
            build(
                WebHost::Facebook,
                &other,
                &page(),
                DEVICE,
                NOW,
                IcdcCookies::Omit
            )
            .unwrap_err(),
            IcdcRequestError::AccountMismatch
        );
    }

    #[test]
    fn debug_output_hides_tokens_keys_and_cookies() {
        let keys = keys();
        let request = prepare_icdc_register_request(
            WebHost::Facebook,
            &cookies(),
            &page(),
            DEVICE,
            &registration(&keys),
            NOW,
            IcdcCookies::Include,
        )
        .unwrap();
        let debug = format!("{request:?} {:?}", registration(&keys));
        for secret in [
            "synthetic-cat",
            "synthetic-xs",
            ACCOUNT,
            DEVICE,
            &STANDARD.encode(keys.identity),
            "AQIDBA",
        ] {
            assert!(!debug.contains(secret), "{secret} leaked into {debug}");
        }
        assert!(debug.contains("e_skey_sig"));
    }

    #[test]
    fn register_answer_yields_the_device_id() {
        let body = json!({"icdc_success": true, "product": "msgr", "status": 200, "type": "new", "wa_device_id": 12});
        let parsed = parse_icdc_register_response(200, body.to_string().as_bytes()).unwrap();
        assert_eq!(parsed.wa_device_id(), 12);
        assert_eq!(parsed.icdc_success(), Some(true));
        assert_eq!(parsed.registration_type(), Some("new"));
        // `icdc_success`, `product` and `type` are not always sent.
        let parsed =
            parse_icdc_register_response(200, br#"{"status":200,"wa_device_id":0}"#).unwrap();
        assert_eq!(parsed.wa_device_id(), 0);
        assert_eq!(parsed.icdc_success(), None);
        assert_eq!(parsed.registration_type(), None);
    }

    #[test]
    fn register_answer_failures_are_named() {
        let parse = |status: u16, body: Value| {
            parse_icdc_register_response(status, body.to_string().as_bytes()).unwrap_err()
        };
        let ok = || json!({"product": "msgr", "status": 200, "type": "new", "wa_device_id": 12});
        let with = |key: &str, value: Value| {
            let mut body = ok();
            body[key] = value;
            body
        };
        let without = |key: &str| {
            let mut body = ok();
            body.as_object_mut().unwrap().remove(key);
            body
        };
        assert_eq!(parse(401, ok()), IcdcResponseError::Unauthorized);
        assert_eq!(parse(403, ok()), IcdcResponseError::HttpStatus(403));
        assert_eq!(
            parse(200, with("status", json!(401))),
            IcdcResponseError::InnerStatus(401)
        );
        assert_eq!(
            parse(200, without("status")),
            IcdcResponseError::MissingField("status")
        );
        assert_eq!(
            parse(200, without("wa_device_id")),
            IcdcResponseError::MissingField("wa_device_id")
        );
        for id in [json!(-1), json!(65536), json!("12"), json!(1.5)] {
            assert_eq!(
                parse(200, with("wa_device_id", id)),
                IcdcResponseError::MalformedField("wa_device_id")
            );
        }
        assert_eq!(
            parse(200, with("product", json!("igd"))),
            IcdcResponseError::UnexpectedProduct
        );
        assert_eq!(
            parse(200, with("product", json!(1))),
            IcdcResponseError::MalformedField("product")
        );
        assert_eq!(
            parse(200, with("icdc_success", json!("yes"))),
            IcdcResponseError::MalformedField("icdc_success")
        );
        assert_eq!(
            parse(200, with("type", json!(1))),
            IcdcResponseError::MalformedField("type")
        );
        assert_eq!(
            parse_icdc_register_response(200, b"nope").unwrap_err(),
            IcdcResponseError::MalformedJson
        );
        let error = parse(200, with("wa_device_id", json!("synthetic-secret")));
        assert!(!format!("{error:?} {error}").contains("synthetic"));
    }
}
