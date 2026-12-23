//! `/api/graphql/` POST bodies built from a bootstrapped web session.
//!
//! The web client sends its session context as form fields next to each
//! operation: the anti-forgery token `fb_dtsg`, the `lsd` token, the
//! account in `__user`, and a per-request counter in `__req`. `jazoest` is
//! copied from the page; it is never derived here. Optional browser
//! telemetry fields (`__dyn`, `__csr`, `__hs`, `__rev`, `__s`, `__hsi`,
//! `__spin_*`, `dpr`, `__ccg`) are not sent.

use std::fmt;

use reqwest::header::{CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue, ORIGIN, REFERER};
use serde_json::Value;
use zeroize::Zeroizing;

use super::{
    cookies::WebSessionCookies,
    json::{Scrubbed, decode_bounded},
    page::BootstrapPage,
    request::{FetchKind, HeaderNames, RequestBuildError, WebHost, browser_headers},
};
use crate::auth_form::encode_pairs;

/// Used when an operation names no caller class.
pub const DEFAULT_CALLER_CLASS: &str = "RelayModern";
pub const MAX_VARIABLES_BYTES: usize = 256 * 1024;

const MAX_DOC_ID_BYTES: usize = 32;
const MAX_NAME_BYTES: usize = 128;
const VARIABLES_DEPTH: usize = 64;
const SPRINKLE_PARAM: &str = "jazoest";

/// One persisted GraphQL query or mutation.
pub struct GraphqlOperation<'a> {
    pub doc_id: &'a str,
    pub friendly_name: &'a str,
    /// A JSON object, sent verbatim.
    pub variables_json: &'a str,
    pub caller_class: Option<&'a str>,
}

impl fmt::Debug for GraphqlOperation<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphqlOperation")
            .field("doc_id", &self.doc_id)
            .field("friendly_name", &self.friendly_name)
            .field("variables_bytes", &self.variables_json.len())
            .field("caller_class", &self.caller_class)
            .finish()
    }
}

/// Named form fields in name order. Values include tokens; `Debug` shows
/// names only.
pub struct FormFields {
    fields: Vec<(&'static str, Zeroizing<String>)>,
}

impl FormFields {
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        self.fields
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.iter()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, value)| value)
    }

    /// `application/x-www-form-urlencoded` bytes.
    pub fn encode(&self) -> Result<Zeroizing<Vec<u8>>, RequestBuildError> {
        let body = encode_pairs(self.iter().map(|(name, value)| (name, Some(value))))
            .map_err(|_| RequestBuildError::InvalidOperation)?;
        Ok(Zeroizing::new(body.into_bytes()))
    }

    pub(crate) fn new() -> Self {
        Self { fields: Vec::new() }
    }

    pub(crate) fn push(&mut self, name: &'static str, value: impl Into<String>) {
        self.fields.push((name, Zeroizing::new(value.into())));
    }

    pub(crate) fn sorted(mut self) -> Self {
        self.fields.sort_by_key(|(name, _)| *name);
        self
    }
}

impl fmt::Debug for FormFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormFields")
            .field(
                "names",
                &self.fields.iter().map(|(n, _)| n).collect::<Vec<_>>(),
            )
            .finish_non_exhaustive()
    }
}

/// Session fields every web GraphQL POST carries. `request_counter` is the
/// caller's running count of requests on this page load; it is sent in base
/// 36 as `__req`.
pub fn common_form_fields(
    page: &BootstrapPage,
    request_counter: u32,
) -> Result<FormFields, RequestBuildError> {
    if page
        .sprinkle()
        .is_some_and(|sprinkle| sprinkle.param_name() != SPRINKLE_PARAM)
    {
        return Err(RequestBuildError::UnsupportedSprinkleParam);
    }
    let mut fields = FormFields { fields: Vec::new() };
    fields.push("__a", "1");
    fields.push("__aaid", "0");
    fields.push("__req", base36(request_counter));
    fields.push("__user", page.current_user().user_id().to_string());
    fields.push("fb_dtsg", page.fb_dtsg());
    fields.push("lsd", page.lsd());
    if let Some(comet_req) = page.comet_req() {
        fields.push("__comet_req", comet_req);
    }
    if let Some(jazoest) = page.jazoest() {
        fields.push(SPRINKLE_PARAM, jazoest);
    }
    Ok(fields.sorted())
}

/// A described POST to [`WebHost::graphql_url`]. Not sent by this crate.
pub struct GraphqlRequest {
    host: WebHost,
    headers: HeaderMap,
    body: Zeroizing<Vec<u8>>,
}

impl GraphqlRequest {
    pub fn method(&self) -> &'static str {
        "POST"
    }

    pub fn url(&self) -> &'static str {
        self.host.graphql_url()
    }

    /// Includes cookies and the `lsd` token; treat as secret.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }

    /// Includes `fb_dtsg`; treat as secret.
    pub fn body(&self) -> &[u8] {
        &self.body
    }
}

impl fmt::Debug for GraphqlRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphqlRequest")
            .field("url", &self.url())
            .field("header_names", &HeaderNames(&self.headers))
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

/// Describe one GraphQL POST for `operation`, using `page` from the same
/// session as `cookies`.
pub fn prepare_graphql_request(
    host: WebHost,
    cookies: &WebSessionCookies,
    page: &BootstrapPage,
    request_counter: u32,
    operation: &GraphqlOperation<'_>,
) -> Result<GraphqlRequest, RequestBuildError> {
    prepare_graphql_request_with(host, cookies, page, request_counter, operation, &[])
}

/// [`prepare_graphql_request`] plus per-operation form fields the persisted
/// document wants, such as `__jssesw`.
pub(crate) fn prepare_graphql_request_with(
    host: WebHost,
    cookies: &WebSessionCookies,
    page: &BootstrapPage,
    request_counter: u32,
    operation: &GraphqlOperation<'_>,
    extra_fields: &[(&'static str, &str)],
) -> Result<GraphqlRequest, RequestBuildError> {
    GraphqlSession::new(host, cookies, page)?.request_with(request_counter, operation, extra_fields)
}

/// The session context one page load puts on every query, kept for later
/// queries: the page itself can move on to the encrypted client.
pub struct GraphqlSession {
    host: WebHost,
    headers: HeaderMap,
    fields: FormFields,
}

impl fmt::Debug for GraphqlSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GraphqlSession").finish_non_exhaustive()
    }
}

impl GraphqlSession {
    pub fn new(
        host: WebHost,
        cookies: &WebSessionCookies,
        page: &BootstrapPage,
    ) -> Result<Self, RequestBuildError> {
        if page.current_user().user_id() != cookies.account_id() {
            return Err(RequestBuildError::AccountMismatch);
        }
        let mut headers = browser_headers(FetchKind::SameOriginApi, cookies, Some(page.lsd()))?;
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_static("application/x-www-form-urlencoded"),
        );
        headers.insert(ORIGIN, HeaderValue::from_static(host.origin()));
        headers.insert(REFERER, HeaderValue::from_static(host.messages_url()));
        // The counter is replaced for each query.
        let fields = common_form_fields(page, 0)?;
        Ok(Self {
            host,
            headers,
            fields,
        })
    }

    /// Describe one POST for `operation`. Not sent by this crate.
    pub fn request(
        &self,
        request_counter: u32,
        operation: &GraphqlOperation<'_>,
    ) -> Result<GraphqlRequest, RequestBuildError> {
        self.request_with(request_counter, operation, &[])
    }

    fn request_with(
        &self,
        request_counter: u32,
        operation: &GraphqlOperation<'_>,
        extra_fields: &[(&'static str, &str)],
    ) -> Result<GraphqlRequest, RequestBuildError> {
        let caller_class = operation.caller_class.unwrap_or(DEFAULT_CALLER_CLASS);
        let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
        let identifier = |text: &str| {
            text.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
        };
        let bounded = |text: &str, max| !text.is_empty() && text.len() <= max;
        if !(bounded(operation.doc_id, MAX_DOC_ID_BYTES) && digits(operation.doc_id))
            || !(bounded(operation.friendly_name, MAX_NAME_BYTES)
                && identifier(operation.friendly_name))
            || !(bounded(caller_class, MAX_NAME_BYTES) && identifier(caller_class))
        {
            return Err(RequestBuildError::InvalidOperation);
        }
        if operation.variables_json.len() > MAX_VARIABLES_BYTES {
            return Err(RequestBuildError::RequestTooLarge);
        }
        let variables = decode_bounded(operation.variables_json.as_bytes(), VARIABLES_DEPTH)
            .map(Scrubbed)
            .map_err(|_| RequestBuildError::InvalidOperation)?;
        if !matches!(variables.0, Value::Object(_)) {
            return Err(RequestBuildError::InvalidOperation);
        }

        let mut fields = FormFields::new();
        let counter = base36(request_counter);
        for (name, value) in self.fields.iter() {
            fields.push(name, if name == "__req" { counter.as_str() } else { value });
        }
        fields.push("doc_id", operation.doc_id);
        fields.push("fb_api_caller_class", caller_class);
        fields.push("fb_api_req_friendly_name", operation.friendly_name);
        fields.push("server_timestamps", "true");
        fields.push("variables", operation.variables_json);
        for &(name, value) in extra_fields {
            fields.push(name, value);
        }
        let body = fields.sorted().encode()?;

        let mut headers = self.headers.clone();
        headers.insert(
            HeaderName::from_static("x-fb-friendly-name"),
            HeaderValue::from_str(operation.friendly_name)
                .map_err(|_| RequestBuildError::InvalidHeaderValue)?,
        );
        Ok(GraphqlRequest {
            host: self.host,
            headers,
            body,
        })
    }
}

pub(super) fn base36(mut value: u32) -> String {
    const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut reversed = Vec::new();
    loop {
        reversed.push(DIGITS[(value % 36) as usize]);
        value /= 36;
        if value == 0 {
            break;
        }
    }
    reversed
        .iter()
        .rev()
        .map(|&digit| char::from(digit))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_session::parse_bootstrap_page;
    use serde_json::json;

    const ACCOUNT: &str = "100000000000001";

    fn cookies() -> WebSessionCookies {
        WebSessionCookies::from_cookie_header(&format!(
            "c_user={ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
        ))
        .unwrap()
    }

    fn page_with(sprinkle: &str, eqmc: Option<&str>) -> BootstrapPage {
        let define = |name: &str, config: Value| json!([name, [], config, 7]);
        let script = json!({"require": [["ScheduledServerJS", "handle", null, [{"__bbox": {"define": [
            define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
            define("LSD", json!({"token": "synthetic-lsd"})),
            define("CurrentUserInitialData", json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": ACCOUNT, "APP_ID": "1000000000000099"})),
            define("DGWWebConfig", json!({"appId": "1000000000000098"})),
            define("MqttWebDeviceID", json!({"clientID": "synthetic-client"})),
            define("LSPlatformMessengerSyncParams", json!({"mailbox": "{}", "contact": "{}", "e2ee": "{}"})),
            define("SprinkleConfig", json!({"param_name": sprinkle})),
        ]}}]]]});
        let mut html = format!("<script type=\"application/json\">{script}</script>");
        if let Some(url) = eqmc {
            html += &format!(r#"<script id="__eqmc">{{"u":"{url}"}}</script>"#);
        }
        parse_bootstrap_page(html.as_bytes(), &cookies()).unwrap()
    }

    fn page() -> BootstrapPage {
        page_with(
            "jazoest",
            Some("/ajax/qm/?__a=1&__comet_req=15&jazoest=25123"),
        )
    }

    fn operation(variables_json: &str) -> GraphqlOperation<'_> {
        GraphqlOperation {
            doc_id: "1000000000000042",
            friendly_name: "SyntheticQuery",
            variables_json,
            caller_class: None,
        }
    }

    #[test]
    fn common_fields_carry_session_context_in_name_order() {
        let fields = common_form_fields(&page(), 2).unwrap();
        assert_eq!(
            fields.iter().collect::<Vec<_>>(),
            [
                ("__a", "1"),
                ("__aaid", "0"),
                ("__comet_req", "15"),
                ("__req", "2"),
                ("__user", ACCOUNT),
                ("fb_dtsg", "synthetic-dtsg"),
                ("jazoest", "25123"),
                ("lsd", "synthetic-lsd"),
            ]
        );
    }

    #[test]
    fn jazoest_is_omitted_when_the_page_has_none() {
        let fields = common_form_fields(&page_with("jazoest", None), 1).unwrap();
        assert_eq!(fields.get("jazoest"), None);
        assert_eq!(fields.get("__comet_req"), None);
        assert_eq!(fields.get("fb_dtsg"), Some("synthetic-dtsg"));
    }

    #[test]
    fn unknown_sprinkle_parameter_is_refused() {
        let page = page_with("other_param", Some("/ajax/qm/?jazoest=1"));
        assert_eq!(
            common_form_fields(&page, 1).unwrap_err(),
            RequestBuildError::UnsupportedSprinkleParam
        );
    }

    #[test]
    fn request_counter_is_base36() {
        assert_eq!(base36(0), "0");
        assert_eq!(base36(35), "z");
        assert_eq!(base36(36), "10");
        assert_eq!(base36(u32::MAX), "1z141z3");
    }

    #[test]
    fn graphql_request_is_a_same_origin_form_post() {
        let request = prepare_graphql_request(
            WebHost::Facebook,
            &cookies(),
            &page(),
            37,
            &operation(r#"{"id":"100000000000002","note":"a b&c"}"#),
        )
        .unwrap();
        assert_eq!(request.method(), "POST");
        assert_eq!(request.url(), "https://www.facebook.com/api/graphql/");
        let body = std::str::from_utf8(request.body()).unwrap();
        assert_eq!(
            body,
            "__a=1&__aaid=0&__comet_req=15&__req=11&__user=100000000000001\
             &doc_id=1000000000000042&fb_api_caller_class=RelayModern\
             &fb_api_req_friendly_name=SyntheticQuery&fb_dtsg=synthetic-dtsg&jazoest=25123\
             &lsd=synthetic-lsd&server_timestamps=true\
             &variables=%7B%22id%22%3A%22100000000000002%22%2C%22note%22%3A%22a+b%26c%22%7D"
        );
        let headers = request.headers();
        assert_eq!(headers["content-type"], "application/x-www-form-urlencoded");
        assert_eq!(headers["origin"], "https://www.facebook.com");
        assert_eq!(headers["referer"], "https://www.facebook.com/messages/");
        assert_eq!(headers["x-fb-friendly-name"], "SyntheticQuery");
        assert_eq!(headers["x-fb-lsd"], "synthetic-lsd");
        assert!(headers["x-fb-lsd"].is_sensitive());
        assert_eq!(headers["accept"], "*/*");
        assert_eq!(headers["sec-fetch-dest"], "empty");
        assert_eq!(headers["sec-fetch-mode"], "cors");
        assert_eq!(headers["sec-fetch-site"], "same-origin");
        assert!(!headers.contains_key("sec-fetch-user"));
        assert!(
            headers["cookie"]
                .to_str()
                .unwrap()
                .contains("xs=synthetic-xs")
        );
    }

    #[test]
    fn messenger_host_posts_to_its_own_origin() {
        let request =
            prepare_graphql_request(WebHost::Messenger, &cookies(), &page(), 1, &operation("{}"))
                .unwrap();
        assert_eq!(request.url(), "https://www.messenger.com/api/graphql/");
        assert_eq!(request.headers()["origin"], "https://www.messenger.com");
        assert_eq!(request.headers()["referer"], "https://www.messenger.com/");
    }

    #[test]
    fn invalid_operations_and_mismatched_cookies_are_refused() {
        let page = page();
        let jar = cookies();
        let build = |op: &GraphqlOperation<'_>| {
            prepare_graphql_request(WebHost::Facebook, &jar, &page, 1, op).unwrap_err()
        };
        for variables in ["[]", "not json", r#"{"a":1,"a":2}"#] {
            assert_eq!(
                build(&operation(variables)),
                RequestBuildError::InvalidOperation
            );
        }
        let big = format!(r#"{{"a":"{}"}}"#, "x".repeat(MAX_VARIABLES_BYTES));
        assert_eq!(build(&operation(&big)), RequestBuildError::RequestTooLarge);
        let mut bad = operation("{}");
        bad.doc_id = "12a";
        assert_eq!(build(&bad), RequestBuildError::InvalidOperation);
        let mut bad = operation("{}");
        bad.friendly_name = "Has Space";
        assert_eq!(build(&bad), RequestBuildError::InvalidOperation);
        let mut bad = operation("{}");
        bad.caller_class = Some("");
        assert_eq!(build(&bad), RequestBuildError::InvalidOperation);

        let other = WebSessionCookies::from_cookie_header(
            "c_user=100000000000002; xs=synthetic-xs; datr=synthetic-datr",
        )
        .unwrap();
        assert_eq!(
            prepare_graphql_request(WebHost::Facebook, &other, &page, 1, &operation("{}"))
                .unwrap_err(),
            RequestBuildError::AccountMismatch
        );
    }

    #[test]
    fn debug_output_hides_tokens() {
        let fields = common_form_fields(&page(), 1).unwrap();
        let request =
            prepare_graphql_request(WebHost::Facebook, &cookies(), &page(), 1, &operation("{}"))
                .unwrap();
        let debug = format!("{fields:?} {request:?}");
        for secret in [
            "synthetic-dtsg",
            "synthetic-lsd",
            "synthetic-xs",
            "25123",
            ACCOUNT,
        ] {
            assert!(!debug.contains(secret), "{secret} leaked into {debug}");
        }
    }
}
