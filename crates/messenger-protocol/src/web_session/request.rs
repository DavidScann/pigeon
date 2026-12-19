//! Browser-shaped request descriptions. Nothing here opens a connection.
//!
//! The header set mirrors a desktop Chrome navigation, because Meta serves the
//! full bootloader data only to requests that look like one. Header values are
//! fixed strings below; the user agent is a constant so that every request
//! from one session presents the same browser.

use std::fmt;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

use super::cookies::WebSessionCookies;

/// Desktop Chrome on Linux. Kept in step with the `sec-ch-ua` values below.
pub const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

const CLIENT_HINT_BRANDS: &str =
    r#""Chromium";v="141", "Google Chrome";v="141", "Not-A.Brand";v="99""#;
const CLIENT_HINT_FULL_VERSIONS: &str = r#""Chromium";v="141.0.7390.122", "Google Chrome";v="141.0.7390.122", "Not-A.Brand";v="99.0.0.0""#;
const CLIENT_HINT_PLATFORM: &str = r#""Linux""#;
const CLIENT_HINT_EMPTY: &str = r#""""#;
const DOCUMENT_ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,\
     image/avif,image/webp,image/apng,*/*;q=0.8,application/signed-exchange;v=b3;q=0.7";
const ACCEPT_LANGUAGE: &str = "en-US,en;q=0.9";
const DEVICE_PIXEL_RATIO: &str = "1";
const ASBD_ID: &str = "359341";
const FALLBACK_VIEWPORT_WIDTH: &str = "1920";

/// Which Meta web front end the session cookies belong to. Cookies are scoped
/// to their domain, so a jar from one host is never sent to the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WebHost {
    Facebook,
    Messenger,
}

impl WebHost {
    pub const fn authority(self) -> &'static str {
        match self {
            Self::Facebook => "www.facebook.com",
            Self::Messenger => "www.messenger.com",
        }
    }

    pub const fn origin(self) -> &'static str {
        match self {
            Self::Facebook => "https://www.facebook.com",
            Self::Messenger => "https://www.messenger.com",
        }
    }

    /// The page whose inline data bootstraps the session.
    pub const fn messages_url(self) -> &'static str {
        match self {
            Self::Facebook => "https://www.facebook.com/messages/",
            Self::Messenger => "https://www.messenger.com/",
        }
    }

    pub const fn graphql_url(self) -> &'static str {
        match self {
            Self::Facebook => "https://www.facebook.com/api/graphql/",
            Self::Messenger => "https://www.messenger.com/api/graphql/",
        }
    }

    /// Whether `path` is the inbox or one thread on this host:
    /// facebook.com `/messages/`, `/messages/e2ee/`, `/messages/t/<id>/`,
    /// `/messages/e2ee/t/<id>/`; messenger.com the same below `/`.
    /// A trailing slash is optional after a thread ID.
    pub fn is_messages_path(self, path: &str) -> bool {
        let rest = match self {
            Self::Facebook => match path.strip_prefix("/messages") {
                Some("") => return true,
                Some(rest) => rest,
                None => return false,
            },
            Self::Messenger => path,
        };
        let Some(rest) = rest.strip_prefix('/') else {
            return false;
        };
        let rest = rest.strip_prefix("e2ee/").unwrap_or(rest);
        if rest.is_empty() {
            return true;
        }
        let Some(thread) = rest.strip_prefix("t/") else {
            return false;
        };
        let thread = thread.strip_suffix('/').unwrap_or(thread);
        !thread.is_empty() && thread.bytes().all(|byte| byte.is_ascii_digit())
    }
}

/// Request construction failures. None carries a cookie or token value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestBuildError {
    /// A value could not be placed in an HTTP header.
    InvalidHeaderValue,
    /// A GraphQL operation field failed validation.
    InvalidOperation,
    /// The bootstrap page belongs to a different account than the cookies.
    AccountMismatch,
    /// The page names a form parameter other than `jazoest` for the
    /// anti-forgery digest, which this builder does not know how to send.
    UnsupportedSprinkleParam,
    RequestTooLarge,
}

impl fmt::Display for RequestBuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::InvalidHeaderValue => "request header value is invalid",
            Self::InvalidOperation => "GraphQL operation is invalid",
            Self::AccountMismatch => "bootstrap page and cookies belong to different accounts",
            Self::UnsupportedSprinkleParam => "page requires an unsupported anti-forgery parameter",
            Self::RequestTooLarge => "request exceeds local size limit",
        })
    }
}

impl std::error::Error for RequestBuildError {}

/// Navigation loads a document; API calls are same-origin script fetches.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum FetchKind {
    Navigation,
    SameOriginApi,
}

/// The header set shared by every request on a web session. `lsd` adds the
/// `x-fb-lsd` header that API calls carry; navigations never send it.
pub(crate) fn browser_headers(
    kind: FetchKind,
    cookies: &WebSessionCookies,
    lsd: Option<&str>,
) -> Result<HeaderMap, RequestBuildError> {
    let mut headers = HeaderMap::new();
    let fixed = |name: &'static str, value: &'static str| {
        (
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        )
    };
    let accept = match kind {
        FetchKind::Navigation => DOCUMENT_ACCEPT,
        FetchKind::SameOriginApi => "*/*",
    };
    for (name, value) in [
        fixed("accept", accept),
        fixed("accept-language", ACCEPT_LANGUAGE),
        fixed("dpr", DEVICE_PIXEL_RATIO),
        fixed("user-agent", BROWSER_USER_AGENT),
        fixed("sec-ch-ua", CLIENT_HINT_BRANDS),
        fixed("sec-ch-ua-full-version-list", CLIENT_HINT_FULL_VERSIONS),
        fixed("sec-ch-ua-mobile", "?0"),
        fixed("sec-ch-ua-model", CLIENT_HINT_EMPTY),
        fixed("sec-ch-ua-platform", CLIENT_HINT_PLATFORM),
        fixed("sec-ch-ua-platform-version", CLIENT_HINT_EMPTY),
        fixed("sec-ch-prefers-color-scheme", "light"),
        fixed("x-asbd-id", ASBD_ID),
    ] {
        headers.insert(name, value);
    }
    let fetch: &[(&'static str, &'static str)] = match kind {
        FetchKind::Navigation => &[
            ("sec-fetch-dest", "document"),
            ("sec-fetch-mode", "navigate"),
            // A navigation typed into the address bar; Meta omits some
            // bootloader data when this is absent.
            ("sec-fetch-site", "none"),
            ("sec-fetch-user", "?1"),
            ("upgrade-insecure-requests", "1"),
        ],
        FetchKind::SameOriginApi => &[
            ("sec-fetch-dest", "empty"),
            ("sec-fetch-mode", "cors"),
            ("sec-fetch-site", "same-origin"),
        ],
    };
    for &(name, value) in fetch {
        headers.insert(
            HeaderName::from_static(name),
            HeaderValue::from_static(value),
        );
    }
    let width = cookies.viewport_width().unwrap_or(FALLBACK_VIEWPORT_WIDTH);
    headers.insert(
        HeaderName::from_static("viewport-width"),
        HeaderValue::from_str(width).map_err(|_| RequestBuildError::InvalidHeaderValue)?,
    );
    headers.insert(
        HeaderName::from_static("cookie"),
        sensitive(&cookies.cookie_header())?,
    );
    if let Some(lsd) = lsd {
        headers.insert(HeaderName::from_static("x-fb-lsd"), sensitive(lsd)?);
    }
    Ok(headers)
}

pub(crate) fn sensitive(value: &str) -> Result<HeaderValue, RequestBuildError> {
    let mut value =
        HeaderValue::from_str(value).map_err(|_| RequestBuildError::InvalidHeaderValue)?;
    value.set_sensitive(true);
    Ok(value)
}

/// Describes the GET that loads the messages page. The transport must keep
/// TLS verification on, send the cookie header only to [`WebHost::authority`],
/// and stop at the first redirect so that [`super::classify_bootstrap_response`]
/// sees every hop.
pub struct BootstrapRequest {
    host: WebHost,
    headers: HeaderMap,
}

impl BootstrapRequest {
    pub fn host(&self) -> WebHost {
        self.host
    }

    pub fn method(&self) -> &'static str {
        "GET"
    }

    pub fn url(&self) -> &'static str {
        self.host.messages_url()
    }

    /// Includes the session cookies; treat as secret.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }
}

impl fmt::Debug for BootstrapRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BootstrapRequest")
            .field("host", &self.host)
            .field("url", &self.url())
            .field("header_names", &HeaderNames(&self.headers))
            .finish()
    }
}

pub(crate) struct HeaderNames<'a>(pub(crate) &'a HeaderMap);

impl fmt::Debug for HeaderNames<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.0.keys().map(HeaderName::as_str))
            .finish()
    }
}

/// Build the request that loads [`WebHost::messages_url`] with `cookies`.
pub fn prepare_bootstrap_request(
    host: WebHost,
    cookies: &WebSessionCookies,
) -> Result<BootstrapRequest, RequestBuildError> {
    Ok(BootstrapRequest {
        host,
        headers: browser_headers(FetchKind::Navigation, cookies, None)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookies() -> WebSessionCookies {
        WebSessionCookies::from_cookie_header(
            "c_user=100000000000001; xs=synthetic-xs; datr=synthetic-datr; wd=1366x768",
        )
        .unwrap()
    }

    #[test]
    fn bootstrap_request_is_a_document_navigation() {
        let request = prepare_bootstrap_request(WebHost::Facebook, &cookies()).unwrap();
        assert_eq!(request.method(), "GET");
        assert_eq!(request.url(), "https://www.facebook.com/messages/");
        let headers = request.headers();
        assert_eq!(headers["user-agent"], BROWSER_USER_AGENT);
        assert!(
            headers["accept"]
                .to_str()
                .unwrap()
                .starts_with("text/html,")
        );
        assert_eq!(headers["accept-language"], "en-US,en;q=0.9");
        assert_eq!(headers["sec-fetch-dest"], "document");
        assert_eq!(headers["sec-fetch-mode"], "navigate");
        assert_eq!(headers["sec-fetch-site"], "none");
        assert_eq!(headers["sec-fetch-user"], "?1");
        assert_eq!(headers["upgrade-insecure-requests"], "1");
        assert_eq!(headers["sec-ch-ua-mobile"], "?0");
        assert_eq!(headers["sec-ch-ua-platform"], "\"Linux\"");
        assert_eq!(headers["viewport-width"], "1366");
        assert_eq!(headers["x-asbd-id"], "359341");
        assert_eq!(
            headers["cookie"],
            "c_user=100000000000001; xs=synthetic-xs; datr=synthetic-datr; wd=1366x768"
        );
        assert!(headers["cookie"].is_sensitive());
        assert!(!headers.contains_key("x-fb-lsd"));
    }

    #[test]
    fn messenger_host_variant_uses_its_own_origin() {
        let request = prepare_bootstrap_request(WebHost::Messenger, &cookies()).unwrap();
        assert_eq!(request.url(), "https://www.messenger.com/");
        assert_eq!(WebHost::Messenger.origin(), "https://www.messenger.com");
        assert_eq!(
            WebHost::Messenger.graphql_url(),
            "https://www.messenger.com/api/graphql/"
        );
        assert_eq!(WebHost::Facebook.authority(), "www.facebook.com");
    }

    #[test]
    fn viewport_width_falls_back_without_a_usable_wd_cookie() {
        for header in [
            "c_user=100000000000001; xs=x; datr=d",
            "c_user=100000000000001; xs=x; datr=d; wd=wide",
        ] {
            let jar = WebSessionCookies::from_cookie_header(header).unwrap();
            let request = prepare_bootstrap_request(WebHost::Facebook, &jar).unwrap();
            assert_eq!(request.headers()["viewport-width"], "1920");
        }
    }

    #[test]
    fn messages_paths_match_inbox_and_threads_only() {
        for path in [
            "/messages",
            "/messages/",
            "/messages/e2ee/",
            "/messages/t/123",
            "/messages/t/123/",
            "/messages/e2ee/t/456/",
        ] {
            assert!(WebHost::Facebook.is_messages_path(path), "{path}");
        }
        for path in [
            "/",
            "/login.php",
            "/messagesx",
            "/messages/t/",
            "/messages/t/abc/",
        ] {
            assert!(!WebHost::Facebook.is_messages_path(path), "{path}");
        }
        for path in ["/", "/e2ee/", "/t/123/", "/e2ee/t/9"] {
            assert!(WebHost::Messenger.is_messages_path(path), "{path}");
        }
        for path in ["/messages/", "/login/", ""] {
            assert!(!WebHost::Messenger.is_messages_path(path), "{path}");
        }
    }

    #[test]
    fn debug_omits_header_values() {
        let request = prepare_bootstrap_request(WebHost::Facebook, &cookies()).unwrap();
        let debug = format!("{request:?}");
        assert!(debug.contains("\"cookie\""));
        assert!(!debug.contains("synthetic-xs"));
        assert!(!debug.contains("100000000000001"));
    }
}
