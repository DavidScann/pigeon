//! Plain-conversation attachment uploads. All requests are built from the
//! same account and origin as the bootstrap page. One file, one response.
//! The server fields follow the public protocol reference. No live upload
//! or recipient rendering is implied by the offline fixtures.

use std::{
    fmt,
    io::{Cursor, Read},
    sync::atomic::{AtomicU32, Ordering},
    time::Duration,
};

use rand::{Rng, distributions::Alphanumeric};
use reqwest::{
    Url,
    blocking::Body,
    header::{CONTENT_TYPE, HeaderMap, HeaderValue, ORIGIN, REFERER},
};
use serde_json::Value;
use zeroize::Zeroizing;

use super::{
    BootstrapPage, FormFields, WebHost, WebSessionCookies,
    graphql::{base36, common_form_fields},
    json::{Scrubbed, decode_bounded},
    request::{FetchKind, browser_headers, sensitive},
};
use crate::connector::{Http, HttpError};

pub const MAX_UPLOAD_BYTES: usize = 8 * 1024 * 1024;
/// The largest file sent from disk in the same single request. The mautrix-meta bridge states
/// 25 MB for unencrypted chats; that is its figure, not one Messenger's request names.
pub const MAX_UPLOAD_FILE: u64 = 25 * 1000 * 1000;
pub(crate) const MAX_RESPONSE_BYTES: usize = 256 * 1024;

/// Upload errors deliberately omit all request and response data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UploadError {
    AccountMismatch,
    InvalidRequest,
    Http(HttpError),
    InvalidResponse,
}

/// Owns just the session context used by the upload worker. The page itself
/// (including the initial sync) can move to the encrypted client.
pub struct PlainUploads {
    host: WebHost,
    headers: HeaderMap,
    fields: FormFields,
    next: AtomicU32,
}

impl fmt::Debug for PlainUploads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PlainUploads").finish_non_exhaustive()
    }
}

/// Each part is read in sequence so uploading a large file doesn't need a
/// second full-size buffer. The file bytes are cleared when the reader drops.
pub struct UploadRequest {
    pub(crate) url: Zeroizing<String>,
    pub(crate) headers: HeaderMap,
    pub(crate) body: Body,
    /// Longer than the client's own, for a body that takes longer to send.
    pub(crate) timeout: Option<Duration>,
}

impl fmt::Debug for UploadRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadRequest").finish_non_exhaustive()
    }
}

impl PlainUploads {
    pub fn new(
        host: WebHost,
        cookies: &WebSessionCookies,
        page: &BootstrapPage,
    ) -> Result<Self, UploadError> {
        if page.current_user().user_id() != cookies.account_id()
            || page.current_user().account_id() != cookies.account_id()
        {
            return Err(UploadError::AccountMismatch);
        }
        let mut headers = browser_headers(FetchKind::SameOriginApi, cookies, Some(page.lsd()))
            .map_err(|_| UploadError::InvalidRequest)?;
        headers.insert(ORIGIN, HeaderValue::from_static(host.origin()));
        let fields = common_form_fields(page, 1).map_err(|_| UploadError::InvalidRequest)?;
        Ok(Self {
            host,
            headers,
            fields,
            next: AtomicU32::new(1),
        })
    }

    /// Sends a single multipart POST. No retries, redirects or caller-provided URL.
    pub fn upload(
        &self,
        http: &impl Http,
        thread_key: i64,
        name: &str,
        mime: &str,
        voice_note: bool,
        bytes: Zeroizing<Vec<u8>>,
    ) -> Result<i64, UploadError> {
        if !valid_file(name, mime, voice_note, bytes.len()) {
            return Err(UploadError::InvalidRequest);
        }
        let length = bytes.len() as u64;
        self.post(http, thread_key, name, mime, voice_note, Cursor::new(bytes), length, None)
    }

    /// The same request for exactly `length` bytes read from `source` as they are sent.
    #[allow(clippy::too_many_arguments)]
    pub fn upload_from(
        &self,
        http: &impl Http,
        thread_key: i64,
        name: &str,
        mime: &str,
        voice_note: bool,
        source: impl Read + Send + 'static,
        length: u64,
    ) -> Result<i64, UploadError> {
        if !valid_large_file(name, mime, voice_note, length) {
            return Err(UploadError::InvalidRequest);
        }
        // A slow line must be able to finish: at least 50 kB a second.
        let timeout = Some(Duration::from_secs(30 + length / 50_000));
        self.post(http, thread_key, name, mime, voice_note, source, length, timeout)
    }

    #[allow(clippy::too_many_arguments)]
    fn post(
        &self,
        http: &impl Http,
        thread_key: i64,
        name: &str,
        mime: &str,
        voice_note: bool,
        source: impl Read + Send + 'static,
        length: u64,
        timeout: Option<Duration>,
    ) -> Result<i64, UploadError> {
        if thread_key <= 0 {
            return Err(UploadError::InvalidRequest);
        }
        let url = format!("{}/ajax/mercury/upload.php", self.host.origin());
        let referer = format!("{}t/{thread_key}/", self.host.messages_url());
        let fields: &[(&str, &str)] = if voice_note { &[("voice_clip", "true")] } else { &[] };
        let body = self.multipart(http, &url, &referer, fields, (name, mime), source, length, timeout)?;
        uploaded_id(&body).ok_or(UploadError::InvalidResponse)
    }

    /// Uploads the photo of a story, as the page's own composer does, and returns its number. It is
    /// shown to nobody until a story is made of it. One POST, never repeated.
    pub fn story_photo(&self, http: &impl Http, account: &str, jpeg: Zeroizing<Vec<u8>>) -> Result<String, UploadError> {
        if !(1..=MAX_UPLOAD_BYTES).contains(&jpeg.len()) || self.host != WebHost::Facebook {
            return Err(UploadError::InvalidRequest);
        }
        let length = jpeg.len() as u64;
        let url = format!("https://upload.facebook.com/ajax/react_composer/attachments/photo/upload?av={account}");
        let fields = [("source", "8"), ("profile_id", account), ("waterfallxapp", "comet_stories")];
        let timeout = Some(Duration::from_secs(30 + length / 50_000));
        let body = self.multipart(http, &url, &format!("{}/", self.host.origin()), &fields,
            ("story.jpg", "image/jpeg"), Cursor::new(jpeg), length, timeout)?;
        photo_id(&body).ok_or(UploadError::InvalidResponse)
    }

    /// One file after `fields`, with what every request of the page states in the address.
    #[allow(clippy::too_many_arguments)]
    fn multipart(
        &self,
        http: &impl Http,
        address: &str,
        referer: &str,
        fields: &[(&str, &str)],
        (name, mime): (&str, &str),
        source: impl Read + Send + 'static,
        length: u64,
        timeout: Option<Duration>,
    ) -> Result<Zeroizing<Vec<u8>>, UploadError> {
        let mut url = Url::parse(address).map_err(|_| UploadError::InvalidRequest)?;
        let req = base36(self.next.fetch_add(1, Ordering::Relaxed));
        {
            let mut query = url.query_pairs_mut();
            for (key, value) in self.fields.iter() {
                query.append_pair(key, if key == "__req" { &req } else { value });
            }
        }
        let same_origin = address.starts_with(self.host.origin());
        let url = Zeroizing::new(String::from(url));
        let mut headers = self.headers.clone();
        if !same_origin {
            headers.insert("sec-fetch-site", HeaderValue::from_static("same-site"));
        }
        headers.insert(
            REFERER,
            sensitive(referer).map_err(|_| UploadError::InvalidRequest)?,
        );
        let boundary: String = rand::thread_rng()
            .sample_iter(&Alphanumeric)
            .take(40)
            .map(char::from)
            .collect();
        headers.insert(
            CONTENT_TYPE,
            HeaderValue::from_str(&format!("multipart/form-data; boundary={boundary}"))
                .map_err(|_| UploadError::InvalidRequest)?,
        );
        let mut prefix = String::new();
        for (field, value) in fields {
            prefix.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{field}\"\r\n\r\n{value}\r\n"));
        }
        prefix.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"farr\"; filename=\"{name}\"\r\nContent-Type: {mime}\r\n\r\n"));
        let suffix = format!("\r\n--{boundary}--\r\n");
        let len = prefix.len() as u64 + length + suffix.len() as u64;
        let reader = Cursor::new(prefix)
            .chain(source.take(length))
            .chain(Cursor::new(suffix));
        let request = UploadRequest {
            url: url.clone(),
            headers,
            body: Body::sized(reader, len),
            timeout,
        };
        let response = http.post_upload(request).map_err(UploadError::Http)?;
        let body = Zeroizing::new(response.body);
        if response.status != 200 || response.final_url != *url {
            return Err(UploadError::InvalidResponse);
        }
        Ok(body)
    }
}

/// Only a base filename and a concrete media type may enter a multipart header.
pub fn valid_file(name: &str, mime: &str, voice_note: bool, size: usize) -> bool {
    (1..=MAX_UPLOAD_BYTES).contains(&size) && valid_name(name, mime, voice_note)
}

/// [`valid_file`] for one sent from disk.
pub fn valid_large_file(name: &str, mime: &str, voice_note: bool, size: u64) -> bool {
    (1..=MAX_UPLOAD_FILE).contains(&size) && valid_name(name, mime, voice_note)
}

fn valid_name(name: &str, mime: &str, voice_note: bool) -> bool {
    if name.trim().is_empty()
        || name.len() > 512
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '"' | '/' | '\\'))
        || mime.len() > 128
    {
        return false;
    }
    if voice_note {
        return matches!(mime, "audio/ogg; codecs=opus" | "audio/mp4");
    }
    let token = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$&^_.+-".contains(&b))
    };
    mime.split_once('/')
        .is_some_and(|(kind, sub)| token(kind) && token(sub))
}

/// The answer to a story's photo: `payload.photoID`.
fn photo_id(bytes: &[u8]) -> Option<String> {
    let decoded = accepted(bytes)?;
    let id = match decoded.0.get("payload")?.get("photoID")? {
        Value::String(id) => id.clone(),
        id => id.as_u64()?.to_string(),
    };
    ((1..=20).contains(&id.len()) && id != "0" && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

/// The answer, unless it is an error or sends elsewhere.
fn accepted(bytes: &[u8]) -> Option<Scrubbed> {
    if bytes.is_empty() || bytes.len() > MAX_RESPONSE_BYTES {
        return None;
    }
    let json = bytes.strip_prefix(b"for (;;);").unwrap_or(bytes);
    let decoded = Scrubbed(decode_bounded(json, 24).ok()?);
    let root = decoded.0.as_object()?;
    if root.get("error").is_some_and(|v| v.as_i64() != Some(0))
        || root.get("redirect").is_some_and(|v| v.as_str() != Some(""))
    {
        return None;
    }
    Some(decoded)
}

fn uploaded_id(bytes: &[u8]) -> Option<i64> {
    let decoded = accepted(bytes)?;
    let root = decoded.0.as_object()?;
    let entry = match root.get("payload")?.get("metadata")? {
        Value::Array(items) if items.len() == 1 => items.first()?,
        Value::Object(index) if index.len() == 1 => index.get("0")?,
        _ => return None,
    };
    let mut result = None;
    for key in ["video_id", "audio_id", "image_id", "gif_id", "file_id"] {
        let Some(value) = entry.get(key) else {
            continue;
        };
        let id = match value {
            Value::String(s)
                if !s.is_empty() && s.len() <= 19 && s.bytes().all(|b| b.is_ascii_digit()) =>
            {
                s.parse::<i64>().ok()?
            }
            _ => value.as_i64()?,
        };
        if id < 0 || (id > 0 && result.replace(id).is_some_and(|previous| previous != id)) {
            return None;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_complete_numeric_ids_and_both_metadata_shapes() {
        for key in ["video_id", "audio_id", "image_id", "gif_id", "file_id"] {
            for id in ["9223372036854775807", "\"9223372036854775807\""] {
                let item = format!(r#"{{"{key}":{id}}}"#);
                for metadata in [format!("[{item}]"), format!(r#"{{"0":{item}}}"#)] {
                    let json =
                        format!(r#"for (;;);{{"payload":{{"metadata":{metadata}}},"error":0}}"#);
                    assert_eq!(uploaded_id(json.as_bytes()), Some(i64::MAX));
                    assert_eq!(uploaded_id(&json.as_bytes()[9..]), Some(i64::MAX));
                }
            }
        }
    }

    #[test]
    fn a_story_photo_is_known_by_its_number_only() {
        let id = |json: &str| photo_id(json.as_bytes());
        assert_eq!(id(r#"for (;;);{"payload":{"photoID":"122"}}"#).as_deref(), Some("122"));
        assert_eq!(id(r#"{"payload":{"photoID":122},"error":0}"#).as_deref(), Some("122"));
        for refused in [r#"{"payload":{"photoID":"122"},"error":1}"#, r#"{"payload":{"photoID":""}}"#, r#"{"payload":{"photoID":"0"}}"#,
            r#"{"payload":{"photoID":"1 2"}}"#, r#"{"payload":{}}"#, ""] {
            assert_eq!(id(refused), None, "{refused}");
        }
    }

    #[test]
    fn refuses_malformed_or_ambiguous_uploads() {
        for metadata in [
            r#"[]"#,
            "{}",
            "null",
            r#"{"1":{"image_id":1}}"#,
            r#"[{"image_id":1},{"image_id":2}]"#,
            r#"[{"file_id":2,"video_id":3}]"#,
            r#"[{"file_id":2,"file_id":2}]"#,
            r#"[{"fbid":123}]"#,
        ] {
            assert_eq!(
                uploaded_id(format!(r#"{{"payload":{{"metadata":{metadata}}}}}"#).as_bytes()),
                None
            );
        }
        for id in [
            "-1",
            "0",
            "false",
            "null",
            "1.0",
            "1e3",
            "\"+45\"",
            "\"9223372036854775808\"",
            "\"1 2\"",
            "[]",
            "{}",
        ] {
            assert_eq!(
                uploaded_id(
                    format!(r#"{{"payload":{{"metadata":[{{"image_id":{id}}}]}}}}"#).as_bytes()
                ),
                None
            );
        }
        for prefix in [
            r#""error":1,"#,
            r#""error":false,"#,
            r#""redirect":"elsewhere","#,
        ] {
            assert_eq!(
                uploaded_id(
                    format!(r#"{{{prefix}"payload":{{"metadata":[{{"file_id":42}}]}}}}"#)
                        .as_bytes()
                ),
                None
            );
        }
        assert_eq!(uploaded_id(&vec![b' '; MAX_RESPONSE_BYTES + 1]), None);
    }

    #[test]
    fn multipart_headers_cannot_be_injected_or_pass_paths() {
        for name in ["", " ", "a\n", "x\r", "../a", "a\\b", "a\"b"] {
            assert!(!valid_file(name, "image/png", false, 1));
        }
        for mime in [
            "image/*",
            "text",
            "image/png\r\nX: 1",
            "video/mp4; x=y",
            "/png",
            "a/b/c",
        ] {
            assert!(!valid_file("x", mime, false, 1));
        }
        assert!(valid_file(
            "photo.png",
            "image/png",
            false,
            MAX_UPLOAD_BYTES
        ));
        assert!(!valid_file(
            "photo.png",
            "image/png",
            false,
            MAX_UPLOAD_BYTES + 1
        ));
        assert!(valid_file("note.ogg", "audio/ogg; codecs=opus", true, 10));
        assert!(!valid_file("note.ogg", "image/png", true, 10));
    }
}
