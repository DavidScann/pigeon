//! Decide what the bootstrap navigation's response means before its body is read.
//!
//! Meta signals an unusable session by sending the browser elsewhere: to the
//! login page, to a checkpoint or challenge flow, to a consent screen or to a
//! suspension notice. It may also expire the `xs` cookie outright. This module
//! looks only at the status, the `Location` header, the final URL and any
//! `Set-Cookie` headers. A `SignedIn` result means the page is worth parsing;
//! [`super::parse_bootstrap_page`] still makes the final call, because a
//! logged-out messenger.com serves its login form at the inbox URL.

use std::fmt;

use reqwest::Url;

use super::request::WebHost;

/// The parts of one HTTP response that classification needs.
pub struct BootstrapResponseMeta<'a> {
    pub status: u16,
    pub location: Option<&'a str>,
    /// The URL that produced this response, after any redirects the
    /// transport already followed.
    pub final_url: &'a str,
    /// Raw `Set-Cookie` header values, one per header.
    pub set_cookies: &'a [&'a str],
}

impl fmt::Debug for BootstrapResponseMeta<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Redirect targets can carry one-time tokens; cookies always do.
        f.debug_struct("BootstrapResponseMeta")
            .field("status", &self.status)
            .field("has_location", &self.location.is_some())
            .field("set_cookie_count", &self.set_cookies.len())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoggedOutReason {
    /// Sent to `/login.php` or a `/login/…` page.
    LoginPage,
    /// The response expired the `xs` session cookie.
    SessionCookieCleared,
}

/// Account states that need the person to act in Meta's own web UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckpointKind {
    Checkpoint,
    Challenge,
    Consent,
    Suspended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnexpectedResponse {
    InvalidUrl,
    InsecureUrl,
    /// A host other than the expected `www` host of this front end.
    OffSite,
    /// A redirect status with no `Location`.
    MissingLocation,
    /// A same-site page that is not the inbox or a thread.
    UnrecognizedLocation,
    RateLimited,
    ServerError(u16),
    Status(u16),
}

/// A redirect to another inbox or thread URL on the same host. The transport
/// may follow it with the same request headers, within its own hop limit.
#[derive(Clone, PartialEq, Eq)]
pub struct SameSiteRedirect {
    url: Url,
}

impl SameSiteRedirect {
    pub fn url(&self) -> &str {
        self.url.as_str()
    }
}

impl fmt::Debug for SameSiteRedirect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SameSiteRedirect")
            .field("path", &self.url.path())
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BootstrapOutcome {
    SignedIn,
    FollowRedirect(SameSiteRedirect),
    LoggedOut(LoggedOutReason),
    Checkpoint(CheckpointKind),
    Unexpected(UnexpectedResponse),
}

/// Classify one response to [`super::BootstrapRequest`].
pub fn classify_bootstrap_response(
    host: WebHost,
    response: &BootstrapResponseMeta<'_>,
) -> BootstrapOutcome {
    use BootstrapOutcome::{FollowRedirect, LoggedOut, SignedIn, Unexpected};

    let Ok(current) = Url::parse(response.final_url) else {
        return Unexpected(UnexpectedResponse::InvalidUrl);
    };
    if response
        .set_cookies
        .iter()
        .any(|header| expires_session(header))
    {
        return LoggedOut(LoggedOutReason::SessionCookieCleared);
    }
    if let Some(outcome) = account_flow(current.path()) {
        return outcome;
    }
    if matches!(response.status, 301 | 302 | 303 | 307 | 308) {
        let Some(location) = response.location else {
            return Unexpected(UnexpectedResponse::MissingLocation);
        };
        let Ok(target) = current.join(location) else {
            return Unexpected(UnexpectedResponse::InvalidUrl);
        };
        if let Some(outcome) = account_flow(target.path()) {
            return outcome;
        }
        if let Err(problem) = on_expected_site(host, &target) {
            return Unexpected(problem);
        }
        if !host.is_messages_path(target.path()) {
            return Unexpected(UnexpectedResponse::UnrecognizedLocation);
        }
        return FollowRedirect(SameSiteRedirect { url: target });
    }
    match response.status {
        200 => {}
        429 => return Unexpected(UnexpectedResponse::RateLimited),
        500..=599 => return Unexpected(UnexpectedResponse::ServerError(response.status)),
        other => return Unexpected(UnexpectedResponse::Status(other)),
    }
    if let Err(problem) = on_expected_site(host, &current) {
        return Unexpected(problem);
    }
    if !host.is_messages_path(current.path()) {
        return Unexpected(UnexpectedResponse::UnrecognizedLocation);
    }
    SignedIn
}

fn on_expected_site(host: WebHost, url: &Url) -> Result<(), UnexpectedResponse> {
    if url.scheme() != "https" {
        return Err(UnexpectedResponse::InsecureUrl);
    }
    if url.host_str() != Some(host.authority()) || url.port().is_some() {
        return Err(UnexpectedResponse::OffSite);
    }
    Ok(())
}

/// Paths that mean the session cannot load the inbox, on any Meta host.
/// Checked in this order: challenge, suspension, consent, checkpoint, login.
fn account_flow(path: &str) -> Option<BootstrapOutcome> {
    let wrapped = format!("/{}/", path.trim_matches('/'));
    let kind = if wrapped.contains("/challenge/")
        || wrapped.contains("/auth_platform/")
        || wrapped == "/accounts/scraping_warning/"
        || wrapped == "/accounts/update_risky_contactpoint/"
    {
        CheckpointKind::Challenge
    } else if wrapped == "/accounts/suspended/" {
        CheckpointKind::Suspended
    } else if wrapped == "/consent/" || wrapped.starts_with("/privacy/consent/") {
        CheckpointKind::Consent
    } else if wrapped.contains("/checkpoint/") {
        CheckpointKind::Checkpoint
    } else if wrapped == "/login.php/" || wrapped.starts_with("/login/") {
        return Some(BootstrapOutcome::LoggedOut(LoggedOutReason::LoginPage));
    } else {
        return None;
    };
    Some(BootstrapOutcome::Checkpoint(kind))
}

/// True when a `Set-Cookie` header expires `xs` with `Max-Age` zero or below.
fn expires_session(header: &str) -> bool {
    let mut parts = header.split(';');
    let named_xs = parts
        .next()
        .and_then(|pair| pair.split_once('='))
        .is_some_and(|(name, _)| name.trim() == "xs");
    named_xs
        && parts.any(|attribute| {
            attribute.split_once('=').is_some_and(|(key, value)| {
                key.trim().eq_ignore_ascii_case("max-age")
                    && value.trim().parse::<i64>().is_ok_and(|age| age <= 0)
            })
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(status: u16, location: Option<&str>, final_url: &str) -> BootstrapOutcome {
        classify_bootstrap_response(
            WebHost::Facebook,
            &BootstrapResponseMeta {
                status,
                location,
                final_url,
                set_cookies: &[],
            },
        )
    }

    const INBOX: &str = "https://www.facebook.com/messages/";

    #[test]
    fn inbox_and_thread_pages_are_signed_in() {
        assert_eq!(classify(200, None, INBOX), BootstrapOutcome::SignedIn);
        assert_eq!(
            classify(
                200,
                None,
                "https://www.facebook.com/messages/t/100000000000002/?x=1"
            ),
            BootstrapOutcome::SignedIn
        );
        assert_eq!(
            classify_bootstrap_response(
                WebHost::Messenger,
                &BootstrapResponseMeta {
                    status: 200,
                    location: None,
                    final_url: "https://www.messenger.com/",
                    set_cookies: &["fr=synthetic-fr; Max-Age=7776000; path=/"],
                },
            ),
            BootstrapOutcome::SignedIn
        );
    }

    #[test]
    fn login_redirects_are_logged_out() {
        for location in [
            "https://www.facebook.com/login.php?next=https%3A%2F%2Fwww.facebook.com%2Fmessages%2F",
            "/login/?next=%2Fmessages%2F",
            "https://m.facebook.com/login/device-based/regular/login/",
        ] {
            assert_eq!(
                classify(302, Some(location), INBOX),
                BootstrapOutcome::LoggedOut(LoggedOutReason::LoginPage),
                "{location}"
            );
        }
        assert_eq!(
            classify(200, None, "https://www.facebook.com/login.php"),
            BootstrapOutcome::LoggedOut(LoggedOutReason::LoginPage)
        );
    }

    #[test]
    fn expired_xs_cookie_is_logged_out() {
        let outcome = classify_bootstrap_response(
            WebHost::Facebook,
            &BootstrapResponseMeta {
                status: 200,
                location: None,
                final_url: INBOX,
                set_cookies: &[
                    "sb=synthetic-sb; Max-Age=34560000",
                    "xs=deleted; expires=Thu, 01-Jan-1970 00:00:01 GMT; Max-Age=0; path=/",
                ],
            },
        );
        assert_eq!(
            outcome,
            BootstrapOutcome::LoggedOut(LoggedOutReason::SessionCookieCleared)
        );
        assert!(!expires_session("xs=new-value; Max-Age=31536000; path=/"));
        assert!(!expires_session("xsx=deleted; Max-Age=0"));
        assert!(expires_session("xs=deleted; max-age=-1"));
    }

    #[test]
    fn checkpoints_and_challenges_are_detected_in_redirects_and_final_urls() {
        let cases = [
            ("/checkpoint/1501092823525282/", CheckpointKind::Checkpoint),
            (
                "https://www.facebook.com/checkpoint/?next",
                CheckpointKind::Checkpoint,
            ),
            ("/challenge/action/", CheckpointKind::Challenge),
            ("/auth_platform/codesubmit/", CheckpointKind::Challenge),
            ("/accounts/scraping_warning/", CheckpointKind::Challenge),
            (
                "/accounts/update_risky_contactpoint",
                CheckpointKind::Challenge,
            ),
            ("/accounts/suspended/", CheckpointKind::Suspended),
            ("/consent/", CheckpointKind::Consent),
            (
                "/privacy/consent/user_cookie_choice/",
                CheckpointKind::Consent,
            ),
        ];
        for (location, kind) in cases {
            assert_eq!(
                classify(302, Some(location), INBOX),
                BootstrapOutcome::Checkpoint(kind),
                "{location}"
            );
        }
        assert_eq!(
            classify(
                200,
                None,
                "https://www.facebook.com/checkpoint/828281030927956/"
            ),
            BootstrapOutcome::Checkpoint(CheckpointKind::Checkpoint)
        );
    }

    #[test]
    fn same_site_inbox_redirect_can_be_followed() {
        let BootstrapOutcome::FollowRedirect(redirect) =
            classify(302, Some("/messages/t/100000000000002/"), INBOX)
        else {
            panic!("expected redirect");
        };
        assert_eq!(
            redirect.url(),
            "https://www.facebook.com/messages/t/100000000000002/"
        );
        assert!(!format!("{redirect:?}").contains("https://"));
    }

    #[test]
    fn everything_else_is_unexpected() {
        use UnexpectedResponse::*;
        let cases = [
            (302, None, INBOX, MissingLocation),
            (302, Some("https://evil.example/messages/"), INBOX, OffSite),
            (
                302,
                Some("http://www.facebook.com/messages/"),
                INBOX,
                InsecureUrl,
            ),
            (
                302,
                Some("https://web.facebook.com/messages/"),
                INBOX,
                OffSite,
            ),
            (302, Some("/home.php"), INBOX, UnrecognizedLocation),
            (200, None, "https://www.facebook.com/", UnrecognizedLocation),
            (200, None, "https://www.messenger.com/", OffSite),
            (
                200,
                None,
                "https://www.facebook.com:8443/messages/",
                OffSite,
            ),
            (429, None, INBOX, RateLimited),
            (500, None, INBOX, ServerError(500)),
            (503, None, INBOX, ServerError(503)),
            (404, None, INBOX, Status(404)),
            (304, None, INBOX, Status(304)),
            (200, None, "not a url", InvalidUrl),
        ];
        for (status, location, final_url, expected) in cases {
            assert_eq!(
                classify(status, location, final_url),
                BootstrapOutcome::Unexpected(expected),
                "{status} {location:?} {final_url}"
            );
        }
    }

    #[test]
    fn debug_hides_location_and_cookies() {
        let meta = BootstrapResponseMeta {
            status: 302,
            location: Some("/checkpoint/?token=synthetic-secret"),
            final_url: INBOX,
            set_cookies: &["xs=synthetic-xs; Max-Age=0"],
        };
        let debug = format!("{meta:?}");
        assert!(!debug.contains("synthetic-secret"));
        assert!(!debug.contains("synthetic-xs"));
    }
}
