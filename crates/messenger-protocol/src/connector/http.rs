//! The HTTP seam and the bootstrap fetch.

use std::{fmt, io::Read, time::Duration};

use reqwest::header::{HeaderMap, LOCATION, SET_COOKIE};

use super::ConnectorError;
use crate::web_session::{
    BootstrapError, BootstrapOutcome, BootstrapPage, BootstrapResponseMeta, GraphqlRequest,
    WebHost, WebSessionCookies, classify_bootstrap_response, parse_bootstrap_page,
    prepare_bootstrap_request,
    upload::{MAX_RESPONSE_BYTES, UploadRequest},
};

/// Largest response body accepted.
pub const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Same-site redirects followed before giving up.
const MAX_REDIRECTS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpError {
    /// The URL is not HTTPS.
    InsecureUrl,
    Timeout,
    Connection,
    /// The body is larger than [`MAX_BODY_BYTES`].
    BodyTooLarge,
    Other,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "http request failed: {self:?}")
    }
}
impl std::error::Error for HttpError {}

/// One response. Headers and body can hold session data, so `Debug` shows
/// only sizes.
pub struct HttpResponse {
    pub status: u16,
    /// Header names are lower-case. Repeated headers repeat here.
    pub headers: Vec<(String, String)>,
    /// The URL that produced the response.
    pub final_url: String,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    fn header_all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers
            .iter()
            .filter(move |(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("headers", &self.headers.len())
            .field("body_bytes", &self.body.len())
            .finish()
    }
}

/// Single-attempt HTTP operations. Never follow redirects or retry a POST.
pub trait Http {
    fn get(&self, url: &str, headers: &HeaderMap) -> Result<HttpResponse, HttpError>;

    fn post_upload(&self, _request: UploadRequest) -> Result<HttpResponse, HttpError> {
        Err(HttpError::Other)
    }

    /// One POST of a persisted query, its answer capped at `limit` bytes.
    fn post_graphql(
        &self,
        _request: &GraphqlRequest,
        _limit: usize,
    ) -> Result<HttpResponse, HttpError> {
        Err(HttpError::Other)
    }
}

/// [`Http`] over the blocking `reqwest` client: HTTPS only, no redirects,
/// 30 s timeout, body capped at [`MAX_BODY_BYTES`].
#[derive(Clone)]
pub struct ReqwestHttp {
    client: reqwest::blocking::Client,
}

impl ReqwestHttp {
    pub fn new() -> Result<Self, HttpError> {
        let client = reqwest::blocking::Client::builder()
            .https_only(true)
            .retry(reqwest::retry::never())
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| HttpError::Other)?;
        Ok(Self { client })
    }
}

impl Http for ReqwestHttp {
    fn get(&self, url: &str, headers: &HeaderMap) -> Result<HttpResponse, HttpError> {
        if !url.starts_with("https://") {
            return Err(HttpError::InsecureUrl);
        }
        read_response(
            self.client.get(url).headers(headers.clone()),
            MAX_BODY_BYTES,
        )
    }

    fn post_upload(&self, request: UploadRequest) -> Result<HttpResponse, HttpError> {
        let mut post = self.client
            .post(request.url.as_str())
            .headers(request.headers)
            .body(request.body);
        if let Some(timeout) = request.timeout {
            post = post.timeout(timeout);
        }
        read_response(post, MAX_RESPONSE_BYTES)
    }

    fn post_graphql(
        &self,
        request: &GraphqlRequest,
        limit: usize,
    ) -> Result<HttpResponse, HttpError> {
        read_response(
            self.client
                .post(request.url())
                .headers(request.headers().clone())
                .body(request.body().to_vec()),
            limit.min(MAX_BODY_BYTES),
        )
    }
}

fn read_response(
    request: reqwest::blocking::RequestBuilder,
    limit: usize,
) -> Result<HttpResponse, HttpError> {
    let response = request.send().map_err(|error| {
        if error.is_timeout() {
            HttpError::Timeout
        } else if error.is_connect() {
            HttpError::Connection
        } else {
            HttpError::Other
        }
    })?;
    let status = response.status().as_u16();
    let final_url = response.url().to_string();
    let headers = response
        .headers()
        .iter()
        .filter_map(|(name, value)| {
            Some((name.as_str().to_owned(), value.to_str().ok()?.to_owned()))
        })
        .collect();
    let mut body = Vec::new();
    response
        .take(limit as u64 + 1)
        .read_to_end(&mut body)
        .map_err(|_| HttpError::Connection)?;
    if body.len() > limit {
        return Err(HttpError::BodyTooLarge);
    }
    Ok(HttpResponse {
        status,
        headers,
        final_url,
        body,
    })
}

/// A parsed messages page plus the host it came from.
pub struct Bootstrap {
    pub host: WebHost,
    pub page: BootstrapPage,
    /// Size of the HTML the page was parsed from.
    pub page_bytes: usize,
}

impl fmt::Debug for Bootstrap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bootstrap")
            .field("host", &self.host)
            .field("page", &self.page)
            .field("page_bytes", &self.page_bytes)
            .finish()
    }
}

/// Load the messages page with `cookies` and parse it.
///
/// Signed-out and checkpoint states are distinct errors. Redirects to
/// another inbox or thread URL on the same host are followed a few times.
pub fn fetch_bootstrap(
    http: &impl Http,
    cookies: &WebSessionCookies,
    host: WebHost,
) -> Result<Bootstrap, ConnectorError> {
    let request =
        prepare_bootstrap_request(host, cookies).map_err(|_| ConnectorError::InvalidSession)?;
    let mut url = request.url().to_owned();
    for _ in 0..=MAX_REDIRECTS {
        let response = http.get(&url, request.headers())?;
        let set_cookies: Vec<&str> = response.header_all(SET_COOKIE.as_str()).collect();
        let meta = BootstrapResponseMeta {
            status: response.status,
            location: response.header(LOCATION.as_str()),
            final_url: &response.final_url,
            set_cookies: &set_cookies,
        };
        match classify_bootstrap_response(host, &meta) {
            BootstrapOutcome::SignedIn => {
                #[cfg(feature = "shape-recorder")]
                crate::lightspeed::shape::note_scripts(&response.body);
                let page =
                    parse_bootstrap_page(&response.body, cookies).map_err(|error| match error {
                        BootstrapError::LoggedOut => ConnectorError::LoggedOut,
                        BootstrapError::AccountMismatch => ConnectorError::AccountMismatch,
                        other => ConnectorError::Bootstrap(other),
                    })?;
                return Ok(Bootstrap {
                    host,
                    page,
                    page_bytes: response.body.len(),
                });
            }
            BootstrapOutcome::FollowRedirect(next) => url = next.url().to_owned(),
            BootstrapOutcome::LoggedOut(_) => return Err(ConnectorError::LoggedOut),
            BootstrapOutcome::Checkpoint(kind) => return Err(ConnectorError::Checkpoint(kind)),
            BootstrapOutcome::Unexpected(kind) => return Err(ConnectorError::Unexpected(kind)),
        }
    }
    Err(ConnectorError::TooManyRedirects)
}
