//! Crypto auth token (CAT) refresh: the `MAWCatQuery` GraphQL operation.
//!
//! The CAT in the messages page expires after about a day. The web client
//! asks for a new one with a persisted query that takes no variables and
//! answers `data.secure_message_over_wa_cat_query`. This module builds that
//! POST and reads its answer. It sends nothing.

use std::fmt;

use serde_json::Value;

use super::{
    cookies::WebSessionCookies,
    graphql::{GraphqlOperation, GraphqlRequest, prepare_graphql_request_with},
    json::{JsonFault, Scrubbed, decode_bounded},
    page::{BootstrapPage, CryptoAuthToken, MAX_CAT_BYTES, is_visible_ascii},
    request::{RequestBuildError, WebHost},
};

/// Persisted document id of `MAWCatQuery`.
pub const MAW_CAT_QUERY_DOC_ID: &str = "29559957360285299";
pub const MAW_CAT_QUERY_NAME: &str = "MAWCatQuery";
/// The document asks for `__jssesw=1` next to the usual form fields.
const JSSESW: (&str, &str) = ("__jssesw", "1");
const ANTI_JSON_PREFIX: &[u8] = b"for (;;);";

pub const MAX_CAT_RESPONSE_BYTES: usize = 256 * 1024;
const RESPONSE_DEPTH: usize = 32;

/// Describe the POST that asks for a fresh CAT. `request_counter` is the
/// session's running request count, as for any GraphQL call. Whether a
/// refresh is due is the caller's call; see [`CryptoAuthToken::may_refresh`].
pub fn prepare_cat_refresh_request(
    host: WebHost,
    cookies: &WebSessionCookies,
    page: &BootstrapPage,
    request_counter: u32,
) -> Result<GraphqlRequest, RequestBuildError> {
    let operation = GraphqlOperation {
        doc_id: MAW_CAT_QUERY_DOC_ID,
        friendly_name: MAW_CAT_QUERY_NAME,
        variables_json: "{}",
        caller_class: None,
    };
    prepare_graphql_request_with(host, cookies, page, request_counter, &operation, &[JSSESW])
}

/// Why a CAT refresh answer was not usable. None carries response content,
/// apart from the server's numeric error code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatRefreshError {
    InputTooLarge,
    /// Not one JSON document, or not a JSON object.
    MalformedJson,
    RepeatedJsonKey,
    NestingTooDeep,
    /// The server answered with an error and no token. `code` is the numeric
    /// `error` member when it sent one; 1357001 asks for a new login and
    /// 1357004 for a page reload.
    Rejected {
        code: Option<i64>,
    },
    /// No `secure_message_over_wa_cat_query` token, and no error either.
    MissingToken,
    MalformedToken,
    MissingExpiry,
    MalformedExpiry,
}

impl fmt::Display for CatRefreshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge => f.write_str("CAT response exceeds local size limit"),
            Self::MalformedJson => f.write_str("CAT response is not a JSON object"),
            Self::RepeatedJsonKey => f.write_str("CAT response repeats a JSON key"),
            Self::NestingTooDeep => f.write_str("CAT response exceeds local nesting limit"),
            Self::Rejected { code: Some(code) } => {
                write!(f, "CAT refresh was rejected with error {code}")
            }
            Self::Rejected { code: None } => f.write_str("CAT refresh was rejected"),
            Self::MissingToken => f.write_str("CAT response carries no token"),
            Self::MalformedToken => f.write_str("CAT response has a malformed token"),
            Self::MissingExpiry => f.write_str("CAT response carries no expiry"),
            Self::MalformedExpiry => f.write_str("CAT response has a malformed expiry"),
        }
    }
}

impl std::error::Error for CatRefreshError {}

/// Read the body of a `MAWCatQuery` answer, with or without Meta's
/// `for (;;);` guard. Both the token and its expiry are required.
pub fn parse_cat_refresh_response(body: &[u8]) -> Result<CryptoAuthToken, CatRefreshError> {
    if body.len() > MAX_CAT_RESPONSE_BYTES {
        return Err(CatRefreshError::InputTooLarge);
    }
    let body = body.trim_ascii_start();
    let body = body.strip_prefix(ANTI_JSON_PREFIX).unwrap_or(body);
    let document = decode_bounded(body.trim_ascii(), RESPONSE_DEPTH)
        .map(Scrubbed)
        .map_err(|fault| match fault {
            JsonFault::Syntax => CatRefreshError::MalformedJson,
            JsonFault::RepeatedKey => CatRefreshError::RepeatedJsonKey,
            JsonFault::TooDeep => CatRefreshError::NestingTooDeep,
        })?;
    let root = document
        .0
        .as_object()
        .ok_or(CatRefreshError::MalformedJson)?;
    let query = root
        .get("data")
        .and_then(|data| data.get("secure_message_over_wa_cat_query"));
    let fields = match query {
        Some(Value::Object(fields)) => fields,
        Some(Value::Null) | None => return Err(missing_or_rejected(root)),
        Some(_) => return Err(CatRefreshError::MalformedToken),
    };
    let token = match fields.get("encrypted_serialized_cat") {
        None | Some(Value::Null) => return Err(missing_or_rejected(root)),
        Some(Value::String(text)) if text.is_empty() => return Err(missing_or_rejected(root)),
        Some(Value::String(text)) if is_visible_ascii(text, MAX_CAT_BYTES) => text,
        Some(_) => return Err(CatRefreshError::MalformedToken),
    };
    let expires_at = match fields.get("expiration_time_in_seconds") {
        None | Some(Value::Null) => return Err(CatRefreshError::MissingExpiry),
        Some(value) => match value.as_i64() {
            Some(seconds) if seconds > 0 => seconds,
            _ => return Err(CatRefreshError::MalformedExpiry),
        },
    };
    Ok(CryptoAuthToken::new(token.clone(), Some(expires_at)))
}

/// With no token to read, an `error` code or a non-empty `errors` list means
/// the server refused; anything else is just an empty answer.
fn missing_or_rejected(root: &serde_json::Map<String, Value>) -> CatRefreshError {
    let code = root
        .get("error")
        .and_then(Value::as_i64)
        .filter(|c| *c != 0);
    let listed = root
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errors| !errors.is_empty());
    if code.is_some() || listed {
        CatRefreshError::Rejected { code }
    } else {
        CatRefreshError::MissingToken
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::web_session::parse_bootstrap_page;

    const ACCOUNT: &str = "100000000000001";

    fn cookies() -> WebSessionCookies {
        WebSessionCookies::from_cookie_header(&format!(
            "c_user={ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
        ))
        .unwrap()
    }

    fn page() -> BootstrapPage {
        let define = |name: &str, config: Value| json!([name, [], config, 7]);
        let script = json!({"require": [["ScheduledServerJS", "handle", null, [{"__bbox": {"define": [
            define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
            define("LSD", json!({"token": "synthetic-lsd"})),
            define("CurrentUserInitialData", json!({"USER_ID": ACCOUNT, "ACCOUNT_ID": ACCOUNT, "APP_ID": "1000000000000099"})),
            define("DGWWebConfig", json!({"appId": "1000000000000098"})),
            define("MqttWebDeviceID", json!({"clientID": "synthetic-client"})),
            define("LSPlatformMessengerSyncParams", json!({"mailbox": "{}", "contact": "{}", "e2ee": "{}"})),
            define("SprinkleConfig", json!({"param_name": "jazoest"})),
        ]}}]]]});
        let html = format!(
            "<script type=\"application/json\">{script}</script>\
             <script id=\"__eqmc\">{{\"u\":\"/ajax/qm/?__comet_req=15&jazoest=25123\"}}</script>"
        );
        parse_bootstrap_page(html.as_bytes(), &cookies()).unwrap()
    }

    fn answer(cat: Value) -> String {
        json!({"data": {"secure_message_over_wa_cat_query": cat}, "extensions": {"is_final": true}})
            .to_string()
    }

    #[test]
    fn refresh_request_is_the_maw_cat_query_with_no_variables() {
        let request =
            prepare_cat_refresh_request(WebHost::Facebook, &cookies(), &page(), 5).unwrap();
        assert_eq!(request.method(), "POST");
        assert_eq!(request.url(), "https://www.facebook.com/api/graphql/");
        assert_eq!(
            std::str::from_utf8(request.body()).unwrap(),
            "__a=1&__aaid=0&__comet_req=15&__jssesw=1&__req=5&__user=100000000000001\
             &doc_id=29559957360285299&fb_api_caller_class=RelayModern\
             &fb_api_req_friendly_name=MAWCatQuery&fb_dtsg=synthetic-dtsg&jazoest=25123\
             &lsd=synthetic-lsd&server_timestamps=true&variables=%7B%7D"
        );
        assert_eq!(request.headers()["x-fb-friendly-name"], "MAWCatQuery");
        assert_eq!(request.headers()["x-fb-lsd"], "synthetic-lsd");
        let debug = format!("{request:?}");
        assert!(!debug.contains("synthetic-dtsg") && !debug.contains("synthetic-xs"));
    }

    #[test]
    fn refresh_request_refuses_another_accounts_cookies() {
        let other = WebSessionCookies::from_cookie_header(
            "c_user=100000000000002; xs=synthetic-xs; datr=synthetic-datr",
        )
        .unwrap();
        assert_eq!(
            prepare_cat_refresh_request(WebHost::Facebook, &other, &page(), 1).unwrap_err(),
            RequestBuildError::AccountMismatch
        );
    }

    #[test]
    fn answer_yields_the_new_token_and_expiry() {
        let body = answer(
            json!({"encrypted_serialized_cat": "synthetic-new-cat", "expiration_time_in_seconds": 1_800_086_400_i64}),
        );
        for text in [
            body.clone(),
            format!("for (;;);{body}"),
            format!("  \n{body}\n"),
        ] {
            let token = parse_cat_refresh_response(text.as_bytes()).unwrap();
            assert_eq!(token.as_str(), "synthetic-new-cat");
            assert_eq!(token.expires_at(), Some(1_800_086_400));
            assert!(!token.is_expired(1_800_000_000));
            assert!(token.is_expired(1_800_086_400));
            assert!(!format!("{token:?}").contains("synthetic-new-cat"));
        }
    }

    #[test]
    fn answer_without_a_token_is_missing_or_rejected() {
        let missing = |text: String| parse_cat_refresh_response(text.as_bytes()).unwrap_err();
        for body in [
            json!({"data": {}}),
            json!({"data": {"secure_message_over_wa_cat_query": null}}),
            json!({"data": {"secure_message_over_wa_cat_query": {}}}),
            json!({"data": {"secure_message_over_wa_cat_query": {"encrypted_serialized_cat": ""}}}),
            json!({}),
        ] {
            assert_eq!(missing(body.to_string()), CatRefreshError::MissingToken);
        }
        assert_eq!(
            missing(json!({"error": 1357001, "errorSummary": "synthetic"}).to_string()),
            CatRefreshError::Rejected {
                code: Some(1357001)
            }
        );
        assert_eq!(
            missing(json!({"data": null, "errors": [{"message": "synthetic"}]}).to_string()),
            CatRefreshError::Rejected { code: None }
        );
    }

    #[test]
    fn malformed_answers_are_named() {
        let parse = |text: &str| parse_cat_refresh_response(text.as_bytes()).unwrap_err();
        let cat = |token: Value, expiry: Value| {
            answer(json!({"encrypted_serialized_cat": token, "expiration_time_in_seconds": expiry}))
        };
        assert_eq!(parse(""), CatRefreshError::MalformedJson);
        assert_eq!(parse("not json"), CatRefreshError::MalformedJson);
        assert_eq!(parse("[]"), CatRefreshError::MalformedJson);
        assert_eq!(parse(r#"{"a":1,"a":2}"#), CatRefreshError::RepeatedJsonKey);
        assert_eq!(
            parse(&format!("{}1{}", "[".repeat(40), "]".repeat(40))),
            CatRefreshError::NestingTooDeep
        );
        assert_eq!(
            parse(&answer(json!("synthetic-cat"))),
            CatRefreshError::MalformedToken
        );
        for token in [
            json!(7),
            json!("has space"),
            json!("x".repeat(MAX_CAT_BYTES + 1)),
        ] {
            assert_eq!(
                parse(&cat(token, json!(1_800_000_000))),
                CatRefreshError::MalformedToken
            );
        }
        for expiry in [
            json!(0),
            json!(-4),
            json!("1800000000"),
            json!(2.5),
            json!(true),
        ] {
            assert_eq!(
                parse(&cat(json!("synthetic-cat"), expiry)),
                CatRefreshError::MalformedExpiry
            );
        }
        assert_eq!(
            parse(&answer(
                json!({"encrypted_serialized_cat": "synthetic-cat"})
            )),
            CatRefreshError::MissingExpiry
        );
        let big = vec![b' '; MAX_CAT_RESPONSE_BYTES + 1];
        assert_eq!(
            parse_cat_refresh_response(&big).unwrap_err(),
            CatRefreshError::InputTooLarge
        );
    }

    #[test]
    fn errors_do_not_echo_response_content() {
        let error = parse_cat_refresh_response(
            answer(json!({"encrypted_serialized_cat": "synthetic-secret-cat", "expiration_time_in_seconds": 0}))
                .as_bytes(),
        )
        .unwrap_err();
        assert!(!format!("{error:?} {error}").contains("synthetic"));
    }
}
