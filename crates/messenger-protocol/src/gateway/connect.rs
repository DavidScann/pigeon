//! Websocket URL, request headers, close codes and reconnect delay for the
//! gateway LightSpeed socket. No connection is made here.
//!
//! Facts taken from the protocol reference (see `docs/web-session-connector.md`):
//!
//! - The socket lives at `/ws/lightspeed` on `gateway.<site>`. The site is
//!   `facebook.com` or `messenger.com`, matching where the cookies came from.
//! - The query carries `x-dgw-appid` (the bootstrap `DGWWebConfig.appId`),
//!   `x-dgw-appversion=0`, `x-dgw-authtype`, `x-dgw-version=5`, `x-dgw-uuid`
//!   (the account ID), `x-dgw-tier=prod`, an optional random
//!   `x-dgw-loggingid`, `x-dgw-deviceid` (the bootstrap `MqttWebDeviceID`
//!   client ID, or a fresh UUID) and an optional `x-dgw-app-stream-group`.
//! - `x-dgw-authtype` is `1:0` for every Facebook-family web session. That
//!   includes messenger.com cookies. The value `6:0` is used only by the
//!   reference's Instagram client.
//! - The query is form-encoded with keys in byte order, so `:` becomes `%3A`.
//! - Headers are the cookie string, a browser user agent, the site origin and
//!   `sec-fetch-dest: empty`, `sec-fetch-mode: websocket`,
//!   `sec-fetch-site: same-site`.
//! - Close codes 4000 to 4005 are gateway-specific. The reference stops for
//!   good only on 4003 (unauthorized) and retries everything else with an
//!   exponential delay: 2 s, doubling, capped at 5 min, and reset to an
//!   immediate retry after a connection that lasted over 2 min.

use std::{fmt, time::Duration};
use zeroize::Zeroizing;

const MAX_COOKIE_BYTES: usize = 16 * 1024;
const MAX_USER_AGENT_BYTES: usize = 1024;
const MAX_ID_BYTES: usize = 128;

/// Which site's cookies the session holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatewaySite {
    Facebook,
    Messenger,
}

impl GatewaySite {
    fn domain(self) -> &'static str {
        match self {
            Self::Facebook => "facebook.com",
            Self::Messenger => "messenger.com",
        }
    }

    /// `wss://gateway.<site>/ws/<line>`, without the query.
    pub fn socket_base(self, line: Line) -> String {
        format!("wss://gateway.{}/ws/{}", self.domain(), line.path())
    }

    /// The `Origin` header: `https://www.<site>`.
    pub fn origin(self) -> String {
        format!("https://www.{}", self.domain())
    }
}

/// What the socket is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    LightSpeed,
    /// Where a call rings, is answered and ends: see the `messenger-call` crate.
    Calls,
}

impl Line {
    fn path(self) -> &'static str {
        match self {
            Self::LightSpeed => "lightspeed",
            Self::Calls => "rpsignaling",
        }
    }
}

/// The `x-dgw-authtype` value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthType {
    /// `1:0`, for facebook.com and messenger.com web sessions alike.
    FacebookWeb,
    /// `6:0`, seen only in the reference's Instagram client.
    InstagramWeb,
}

impl AuthType {
    pub fn value(self) -> &'static str {
        match self {
            Self::FacebookWeb => "1:0",
            Self::InstagramWeb => "6:0",
        }
    }
}

/// Inputs for the socket request. Every value comes from the stored session
/// or the bootstrap page. Nothing here has a default.
pub struct ConnectParams<'a> {
    pub site: GatewaySite,
    pub line: Line,
    pub auth_type: AuthType,
    /// `DGWWebConfig.appId` from the bootstrap page.
    pub gateway_app_id: &'a str,
    /// The decimal account ID (`c_user`).
    pub user_id: &'a str,
    /// `MqttWebDeviceID.clientID`, or a stable UUID from [`super::ids::new_uuid_v4`].
    pub device_id: &'a str,
    /// The reference sends a fresh random UUID on every connection.
    pub logging_id: Option<&'a str>,
    pub app_stream_group: Option<&'a str>,
    /// The complete `Cookie` header value.
    pub cookie_header: &'a str,
    /// The same desktop browser user agent used for the bootstrap page.
    pub user_agent: &'a str,
}

impl fmt::Debug for ConnectParams<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectParams")
            .field("site", &self.site)
            .field("auth_type", &self.auth_type)
            .field("values", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectError {
    InvalidAppId,
    InvalidUserId,
    InvalidDeviceId,
    InvalidLoggingId,
    InvalidAppStreamGroup,
    InvalidCookie,
    InvalidUserAgent,
}

impl fmt::Display for ConnectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "gateway connection parameters rejected: {self:?}")
    }
}
impl std::error::Error for ConnectError {}

/// A ready websocket upgrade request. The URL holds the account and device
/// IDs and the headers hold the cookies, so `Debug` shows neither.
pub struct ConnectRequest {
    url: String,
    headers: Vec<(&'static str, Zeroizing<String>)>,
}

impl ConnectRequest {
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Lowercase header names with their values, in sending order.
    pub fn headers(&self) -> impl ExactSizeIterator<Item = (&'static str, &str)> {
        self.headers
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
    }
}

impl fmt::Debug for ConnectRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<_> = self.headers.iter().map(|(name, _)| *name).collect();
        f.debug_struct("ConnectRequest")
            .field("url", &"[REDACTED]")
            .field("headers", &names)
            .finish()
    }
}

/// Validate the inputs and build the URL and headers.
pub fn build_connect_request(params: &ConnectParams<'_>) -> Result<ConnectRequest, ConnectError> {
    if !is_decimal(params.gateway_app_id, 32) {
        return Err(ConnectError::InvalidAppId);
    }
    // The reference refuses to connect as account "0".
    if !is_decimal(params.user_id, 20) || params.user_id.bytes().all(|b| b == b'0') {
        return Err(ConnectError::InvalidUserId);
    }
    if !is_token(params.device_id) {
        return Err(ConnectError::InvalidDeviceId);
    }
    if params.logging_id.is_some_and(|value| !is_token(value)) {
        return Err(ConnectError::InvalidLoggingId);
    }
    if params
        .app_stream_group
        .is_some_and(|value| !is_token(value))
    {
        return Err(ConnectError::InvalidAppStreamGroup);
    }
    if !is_header_value(params.cookie_header, MAX_COOKIE_BYTES) {
        return Err(ConnectError::InvalidCookie);
    }
    if !is_header_value(params.user_agent, MAX_USER_AGENT_BYTES) {
        return Err(ConnectError::InvalidUserAgent);
    }

    let mut query = vec![
        ("x-dgw-appid", params.gateway_app_id),
        ("x-dgw-appversion", "0"),
        ("x-dgw-authtype", params.auth_type.value()),
        // Gateway protocol version 5 ("big IDs").
        ("x-dgw-version", "5"),
        ("x-dgw-uuid", params.user_id),
        ("x-dgw-tier", "prod"),
        ("x-dgw-deviceid", params.device_id),
    ];
    if let Some(logging_id) = params.logging_id {
        query.push(("x-dgw-loggingid", logging_id));
    }
    if let Some(group) = params.app_stream_group {
        query.push(("x-dgw-app-stream-group", group));
    }
    if params.line == Line::Calls {
        query.push(("x-dgw-app-useUnifiedStream", "true"));
    }
    query.sort_by(|a, b| a.0.cmp(b.0));

    let mut url = params.site.socket_base(params.line);
    for (index, (key, value)) in query.iter().enumerate() {
        url.push(if index == 0 { '?' } else { '&' });
        form_encode_into(&mut url, key);
        url.push('=');
        form_encode_into(&mut url, value);
    }

    let headers = vec![
        ("cookie", Zeroizing::new(params.cookie_header.to_owned())),
        ("user-agent", Zeroizing::new(params.user_agent.to_owned())),
        ("origin", Zeroizing::new(params.site.origin())),
        ("sec-fetch-dest", Zeroizing::new("empty".to_owned())),
        ("sec-fetch-mode", Zeroizing::new("websocket".to_owned())),
        ("sec-fetch-site", Zeroizing::new("same-site".to_owned())),
    ];
    Ok(ConnectRequest { url, headers })
}

fn is_decimal(value: &str, max_len: usize) -> bool {
    !value.is_empty() && value.len() <= max_len && value.bytes().all(|b| b.is_ascii_digit())
}

fn is_token(value: &str) -> bool {
    !value.is_empty() && value.len() <= MAX_ID_BYTES && value.bytes().all(|b| b.is_ascii_graphic())
}

/// Visible ASCII and spaces, no leading or trailing space, no control bytes.
fn is_header_value(value: &str, max_len: usize) -> bool {
    !value.is_empty()
        && value.len() <= max_len
        && !value.starts_with(' ')
        && !value.ends_with(' ')
        && value.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
}

/// HTML form encoding: unreserved bytes pass, space becomes `+`, the rest
/// become uppercase `%XX`.
fn form_encode_into(out: &mut String, value: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(byte))
            }
            b' ' => out.push('+'),
            _ => {
                out.push('%');
                out.push(char::from(HEX[usize::from(byte >> 4)]));
                out.push(char::from(HEX[usize::from(byte & 0x0F)]));
            }
        }
    }
}

/// What the client should do after the socket closes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Disposition {
    /// Reconnect after the backoff delay.
    Retry,
    /// Stop. The session must be signed in again or revalidated first.
    Permanent,
}

/// Gateway-specific websocket close codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatewayCloseCode {
    GracefulClose,
    KeepaliveTimeout,
    ServerError,
    Unauthorized,
    Rejected,
    BadRequest,
}

impl GatewayCloseCode {
    pub fn from_code(code: u16) -> Option<Self> {
        Some(match code {
            4000 => Self::GracefulClose,
            4001 => Self::KeepaliveTimeout,
            4002 => Self::ServerError,
            4003 => Self::Unauthorized,
            4004 => Self::Rejected,
            4005 => Self::BadRequest,
            _ => return None,
        })
    }

    pub fn code(self) -> u16 {
        match self {
            Self::GracefulClose => 4000,
            Self::KeepaliveTimeout => 4001,
            Self::ServerError => 4002,
            Self::Unauthorized => 4003,
            Self::Rejected => 4004,
            Self::BadRequest => 4005,
        }
    }

    /// Only unauthorized is permanent, as in the reference. Rejected and bad
    /// request are retried there too; live traffic may show they should not be.
    pub fn disposition(self) -> Disposition {
        match self {
            Self::Unauthorized => Disposition::Permanent,
            _ => Disposition::Retry,
        }
    }
}

/// Classify any close, including a dropped connection with no close code.
pub fn classify_close(code: Option<u16>) -> Disposition {
    code.and_then(GatewayCloseCode::from_code)
        .map_or(Disposition::Retry, GatewayCloseCode::disposition)
}

pub const MAX_RECONNECT_DELAY: Duration = Duration::from_secs(5 * 60);
const FIRST_RECONNECT_DELAY: Duration = Duration::from_secs(2);
const LONG_CONNECTION: Duration = Duration::from_secs(2 * 60);

/// Reconnect delay schedule. Feed it how each connection attempt ended.
#[derive(Clone, Debug, Default)]
pub struct ReconnectBackoff {
    delay: Duration,
    failures: u32,
}

impl ReconnectBackoff {
    pub fn new() -> Self {
        Self::default()
    }

    /// Consecutive attempts since the last long-lived connection.
    pub fn failures(&self) -> u32 {
        self.failures
    }

    /// `lifetime` is how long the attempt ran. `was_connected` says whether
    /// the client has ever finished connecting in this session.
    pub fn next_delay(&mut self, lifetime: Duration, was_connected: bool) -> Duration {
        if was_connected && lifetime > LONG_CONNECTION {
            self.delay = Duration::ZERO;
            self.failures = 0;
            return self.delay;
        }
        self.failures = self.failures.saturating_add(1);
        self.delay = if self.delay.is_zero() {
            FIRST_RECONNECT_DELAY
        } else {
            self.delay.saturating_mul(2).min(MAX_RECONNECT_DELAY)
        };
        self.delay
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params<'a>(cookie: &'a str) -> ConnectParams<'a> {
        ConnectParams {
            site: GatewaySite::Facebook,
            line: Line::LightSpeed,
            auth_type: AuthType::FacebookWeb,
            gateway_app_id: "1000000000000001",
            user_id: "100000000000042",
            device_id: "00000000-0000-4000-8000-000000000001",
            logging_id: Some("00000000-0000-4000-8000-000000000002"),
            app_stream_group: None,
            cookie_header: cookie,
            user_agent: "Mozilla/5.0 (X11; Linux x86_64) Synthetic/1.0",
        }
    }

    #[test]
    fn gateway_url_has_sorted_form_encoded_query() {
        let request = build_connect_request(&params("c_user=1; xs=synthetic")).unwrap();
        assert_eq!(
            request.url(),
            "wss://gateway.facebook.com/ws/lightspeed\
             ?x-dgw-appid=1000000000000001\
             &x-dgw-appversion=0\
             &x-dgw-authtype=1%3A0\
             &x-dgw-deviceid=00000000-0000-4000-8000-000000000001\
             &x-dgw-loggingid=00000000-0000-4000-8000-000000000002\
             &x-dgw-tier=prod\
             &x-dgw-uuid=100000000000042\
             &x-dgw-version=5"
        );
    }

    #[test]
    fn gateway_url_optional_fields_and_sites() {
        let mut p = params("c_user=1");
        p.site = GatewaySite::Messenger;
        p.auth_type = AuthType::InstagramWeb;
        p.logging_id = None;
        p.app_stream_group = Some("grp:1");
        let request = build_connect_request(&p).unwrap();
        assert!(request.url().starts_with(
            "wss://gateway.messenger.com/ws/lightspeed?x-dgw-app-stream-group=grp%3A1&x-dgw-appid="
        ));
        assert!(request.url().contains("&x-dgw-authtype=6%3A0&"));
        assert!(!request.url().contains("loggingid"));
        let origin = request
            .headers()
            .find(|(name, _)| *name == "origin")
            .unwrap()
            .1;
        assert_eq!(origin, "https://www.messenger.com");
    }

    #[test]
    fn calls_have_a_socket_of_their_own() {
        let mut p = params("c_user=1");
        (p.line, p.app_stream_group) = (Line::Calls, Some("group1"));
        let request = build_connect_request(&p).unwrap();
        assert!(request.url().starts_with(
            "wss://gateway.facebook.com/ws/rpsignaling?x-dgw-app-stream-group=group1&x-dgw-app-useUnifiedStream=true&x-dgw-appid="
        ));
    }

    #[test]
    fn gateway_headers_in_order_and_debug_redacted() {
        let request = build_connect_request(&params("c_user=1; xs=SECRET_SENTINEL")).unwrap();
        let headers: Vec<_> = request.headers().collect();
        assert_eq!(
            headers,
            [
                ("cookie", "c_user=1; xs=SECRET_SENTINEL"),
                (
                    "user-agent",
                    "Mozilla/5.0 (X11; Linux x86_64) Synthetic/1.0"
                ),
                ("origin", "https://www.facebook.com"),
                ("sec-fetch-dest", "empty"),
                ("sec-fetch-mode", "websocket"),
                ("sec-fetch-site", "same-site"),
            ]
        );
        let shown = format!("{request:?} {:?}", params("c_user=1; xs=SECRET_SENTINEL"));
        assert!(!shown.contains("SECRET_SENTINEL"));
        assert!(!shown.contains("100000000000042"));
    }

    #[test]
    fn gateway_connect_inputs_are_validated() {
        let check = |edit: fn(&mut ConnectParams<'static>), expected| {
            let mut p = params("c_user=1");
            edit(&mut p);
            assert_eq!(build_connect_request(&p).unwrap_err(), expected);
        };
        check(|p| p.gateway_app_id = "", ConnectError::InvalidAppId);
        check(|p| p.gateway_app_id = "12a", ConnectError::InvalidAppId);
        check(|p| p.user_id = "0", ConnectError::InvalidUserId);
        check(|p| p.user_id = "", ConnectError::InvalidUserId);
        check(
            |p| p.user_id = "123456789012345678901",
            ConnectError::InvalidUserId,
        );
        check(|p| p.device_id = "", ConnectError::InvalidDeviceId);
        check(|p| p.device_id = "has space", ConnectError::InvalidDeviceId);
        check(|p| p.logging_id = Some(""), ConnectError::InvalidLoggingId);
        check(
            |p| p.app_stream_group = Some("a\u{e9}"),
            ConnectError::InvalidAppStreamGroup,
        );
        check(|p| p.cookie_header = "", ConnectError::InvalidCookie);
        check(
            |p| p.cookie_header = "a=b\r\nx-injected: 1",
            ConnectError::InvalidCookie,
        );
        check(|p| p.cookie_header = "a=b\0", ConnectError::InvalidCookie);
        check(|p| p.user_agent = " padded", ConnectError::InvalidUserAgent);
        let long_cookie = "a".repeat(MAX_COOKIE_BYTES + 1);
        let mut p = params(&long_cookie);
        assert_eq!(
            build_connect_request(&p).unwrap_err(),
            ConnectError::InvalidCookie
        );
        p.cookie_header = &long_cookie[..MAX_COOKIE_BYTES];
        assert!(build_connect_request(&p).is_ok());
    }

    #[test]
    fn gateway_close_codes_classify_permanent_and_retry() {
        let expected = [
            (4000, GatewayCloseCode::GracefulClose, Disposition::Retry),
            (4001, GatewayCloseCode::KeepaliveTimeout, Disposition::Retry),
            (4002, GatewayCloseCode::ServerError, Disposition::Retry),
            (4003, GatewayCloseCode::Unauthorized, Disposition::Permanent),
            (4004, GatewayCloseCode::Rejected, Disposition::Retry),
            (4005, GatewayCloseCode::BadRequest, Disposition::Retry),
        ];
        for (code, kind, disposition) in expected {
            assert_eq!(GatewayCloseCode::from_code(code), Some(kind));
            assert_eq!(kind.code(), code);
            assert_eq!(kind.disposition(), disposition);
            assert_eq!(classify_close(Some(code)), disposition);
        }
        for other in [1000, 1006, 3999, 4006] {
            assert_eq!(GatewayCloseCode::from_code(other), None);
            assert_eq!(classify_close(Some(other)), Disposition::Retry);
        }
        assert_eq!(classify_close(None), Disposition::Retry);
    }

    #[test]
    fn gateway_backoff_doubles_caps_and_resets_after_long_connection() {
        let mut backoff = ReconnectBackoff::new();
        let short = Duration::from_secs(1);
        let delays: Vec<u64> = (0..10)
            .map(|_| backoff.next_delay(short, false).as_secs())
            .collect();
        assert_eq!(delays, [2, 4, 8, 16, 32, 64, 128, 256, 300, 300]);
        assert_eq!(backoff.failures(), 10);
        // A long connection that never finished connecting still backs off.
        assert_eq!(
            backoff.next_delay(Duration::from_secs(600), false),
            MAX_RECONNECT_DELAY
        );
        assert_eq!(
            backoff.next_delay(Duration::from_secs(121), true),
            Duration::ZERO
        );
        assert_eq!(backoff.failures(), 0);
        assert_eq!(backoff.next_delay(short, true), Duration::from_secs(2));
    }
}
