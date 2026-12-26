//! A file of a plain chat that is asked for by its ID. The address a file came with is good for about a day.
//! Each row that brings one also names a page of the site which sends whoever may see the file on to an
//! address of today.
//!
//! **Checked on a live account** for photos, videos and the stills of videos: 302, with the address in
//! `Location`.

use super::{
    cookies::WebSessionCookies,
    request::{FetchKind, RequestBuildError, WebHost, browser_headers},
};
use reqwest::header::HeaderMap;
use std::fmt;

const PAGE: &str = "/messaging/lightspeed/media_fallback/?entity_id=";
const MAX_BYTES: usize = 512;

/// Whether this is that page and nothing else on the site.
pub fn valid(path: &str) -> bool {
    path.len() <= MAX_BYTES
        && path.strip_prefix(PAGE).is_some_and(|rest| {
            rest.starts_with(|c: char| c.is_ascii_digit())
                && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"&=_-.%".contains(&b))
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Photo,
    Video,
    /// A GIF, which is kept as a short video.
    Moving,
}

/// What the site's own client asks for when a row did not say: the file, or a smaller still of it.
pub fn page(id: &str, kind: FileKind, still: bool) -> Option<String> {
    let rest = match (kind, still) {
        (FileKind::Photo, false) => "3&width=2048&height=200",
        (FileKind::Photo, true) => "4&width=480&height=360",
        (FileKind::Moving, false) => "5",
        (FileKind::Moving, true) => "6",
        (FileKind::Video, false) => "7",
        (FileKind::Video, true) => "8&width=480&height=360",
    };
    (!id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("{PAGE}{id}&entity_type={rest}"))
}

/// What the request carries. Includes the session's cookies: only for [`FileAddress::url`], and the answer is
/// a redirect that must not be followed with them.
pub struct FileAddress {
    host: WebHost,
    headers: HeaderMap,
}

impl fmt::Debug for FileAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FileAddress").finish_non_exhaustive()
    }
}

impl FileAddress {
    pub fn new(host: WebHost, cookies: &WebSessionCookies) -> Result<Self, RequestBuildError> {
        Ok(Self { host, headers: browser_headers(FetchKind::Navigation, cookies, None)? })
    }

    pub fn url(&self, path: &str) -> Option<String> {
        valid(path).then(|| format!("{}{path}", self.host.origin()))
    }

    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_page_for_files_is_asked() {
        for kind in [FileKind::Photo, FileKind::Video, FileKind::Moving] {
            assert!(valid(&page("100000000000001", kind, false).unwrap()) && valid(&page("1", kind, true).unwrap()));
        }
        assert!(page("", FileKind::Video, false).is_none() && page("12&x=1", FileKind::Video, false).is_none());
        for bad in ["", "/logout.php", "/messaging/lightspeed/media_fallback/?entity_id=", "https://example.invalid/",
            "/messaging/lightspeed/media_fallback/?entity_id=1#x", "/messaging/lightspeed/media_fallback/?entity_id=1/../..",
            "/messaging/lightspeed/media_fallback/?entity_id=1 2", "@example.invalid/messaging/lightspeed/media_fallback/?entity_id=1"] {
            assert!(!valid(bad), "{bad}");
        }
        let cookies = WebSessionCookies::from_cookie_header("c_user=100000000000001; xs=synthetic-xs; datr=synthetic-datr").unwrap();
        let ask = FileAddress::new(WebHost::Facebook, &cookies).unwrap();
        assert_eq!(ask.url(&page("7", FileKind::Video, false).unwrap()).unwrap(),
            "https://www.facebook.com/messaging/lightspeed/media_fallback/?entity_id=7&entity_type=7");
        assert!(ask.url("/me").is_none());
        assert!(!format!("{ask:?}").contains("synthetic"));
    }
}
