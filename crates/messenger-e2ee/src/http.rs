//! The real HTTP POST behind [`E2eeHttp`]: blocking `reqwest`, HTTPS only,
//! no redirects, a timeout, and a capped response body.

use crate::registration::{E2eeHttp, PostResponse};
use messenger_protocol::connector::HttpError;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::{io::Read, time::Duration};

/// Largest response body accepted. The registration and CAT answers are a
/// few hundred bytes; the CAT page of the web session is not fetched here.
pub const MAX_BODY_BYTES: usize = 512 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

pub struct ReqwestPost {
    client: reqwest::blocking::Client,
}

impl ReqwestPost {
    pub fn new() -> Result<Self, HttpError> {
        let client = reqwest::blocking::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| HttpError::Other)?;
        Ok(Self { client })
    }
}

impl E2eeHttp for ReqwestPost {
    fn post(
        &self,
        url: &str,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<PostResponse, HttpError> {
        if !url.starts_with("https://") {
            return Err(HttpError::InsecureUrl);
        }
        let mut map = HeaderMap::new();
        for (name, value) in headers {
            let name = HeaderName::from_bytes(name.as_bytes()).map_err(|_| HttpError::Other)?;
            let mut value = HeaderValue::from_str(value).map_err(|_| HttpError::Other)?;
            value.set_sensitive(true);
            map.insert(name, value);
        }
        let response = self
            .client
            .post(url)
            .headers(map)
            .body(body.to_vec())
            .send()
            .map_err(|error| {
                if error.is_timeout() {
                    HttpError::Timeout
                } else if error.is_connect() {
                    HttpError::Connection
                } else {
                    HttpError::Other
                }
            })?;
        let status = response.status().as_u16();
        let mut bytes = Vec::new();
        response
            .take(MAX_BODY_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| HttpError::Connection)?;
        if bytes.len() > MAX_BODY_BYTES {
            return Err(HttpError::BodyTooLarge);
        }
        Ok(PostResponse {
            status,
            body: bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_and_bad_headers_are_refused_before_any_network_use() {
        let http = ReqwestPost::new().unwrap();
        assert_eq!(
            http.post("http://reg-e2ee.facebook.com/v2/fb_register_v2", &[], b"x")
                .unwrap_err(),
            HttpError::InsecureUrl
        );
        let bad = [("bad name".to_owned(), "v".to_owned())];
        assert_eq!(
            http.post("https://reg-e2ee.facebook.com/", &bad, b"x")
                .unwrap_err(),
            HttpError::Other
        );
    }
}
