//! Joining a group by its invite link (label 433).
//!
//! **Unverified on a live account.** The label, queue name and payload keys are read from the
//! reference app's stored procedures; the request has not crossed the wire from this project.

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_JOIN_BY_LINK: &str = "433";
const JOIN_QUEUE: &str = "join_thread_via_invite_link";

/// Local bounds on a link's hash, not protocol limits.
const MIN_HASH: usize = 4;
const MAX_HASH: usize = 64;

/// The addresses a group's link is written as, before its hash.
const PREFIXES: [&str; 3] = [
    "https://m.me/j/",
    "https://www.messenger.com/j/",
    "https://messenger.com/j/",
];

/// A short hash of letters, digits, `-` and `_`.
pub fn valid_link_hash(hash: &str) -> bool {
    (MIN_HASH..=MAX_HASH).contains(&hash.len())
        && hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// The hash of a group's invite link, or `None` for any other address. A query, a fragment and
/// a closing slash are not part of it.
pub fn invite_hash(link: &str) -> Option<&str> {
    let rest = PREFIXES.iter().find_map(|prefix| link.strip_prefix(prefix))?;
    let path = rest.split(['?', '#']).next().unwrap_or_default();
    let hash = path.strip_suffix('/').unwrap_or(path);
    valid_link_hash(hash).then_some(hash)
}

/// Join the group a link leads to. The link's hash lets anyone join, so it is not formatted.
pub struct JoinByLink<'a> {
    pub link_hash: &'a str,
}

impl fmt::Debug for JoinByLink<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JoinByLink").finish_non_exhaustive()
    }
}

impl Task for JoinByLink<'_> {
    fn label(&self) -> &'static str {
        LABEL_JOIN_BY_LINK
    }

    fn queue_name(&self) -> String {
        JOIN_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if !valid_link_hash(self.link_hash) {
            return Err(RequestError::InvalidField("link_hash"));
        }
        // Joining, never a request to join. What else the reference app says of where the tap
        // came from is left empty.
        Ok(JsonObject::new()
            .string("link_hash", self.link_hash)
            .null("entry_point")
            .null("thread_id")
            .null("invite_link_xma_attachment_fbid")
            .raw("is_request_to_join", "false")
            .null("send_source")
            .null("join_source")
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_join_payload_names_the_hash_and_nothing_else() {
        let task = JoinByLink { link_hash: "AbC_-123" };
        assert_eq!(
            (task.label(), task.queue_name().as_str()),
            ("433", "join_thread_via_invite_link")
        );
        assert_eq!(
            task.payload().unwrap(),
            r#"{"link_hash":"AbC_-123","entry_point":null,"thread_id":null,"invite_link_xma_attachment_fbid":null,"is_request_to_join":false,"send_source":null,"join_source":null}"#
        );
        assert_eq!(format!("{task:?}"), "JoinByLink { .. }");
    }

    #[test]
    fn only_a_short_hash_of_safe_characters_is_taken() {
        let long = "a".repeat(MAX_HASH + 1);
        for bad in ["", "abc", &long, "abcd/e", "abcd e", "abcd\"", "abcd%20", "abc\u{e9}"] {
            assert!(!valid_link_hash(bad), "{bad:?}");
            assert!(JoinByLink { link_hash: bad }.payload().is_err());
        }
        assert!(valid_link_hash("abcd") && valid_link_hash(&long[..MAX_HASH]));
    }

    #[test]
    fn a_hash_is_read_only_from_a_group_link() {
        for link in [
            "https://m.me/j/AbCd1234",
            "https://m.me/j/AbCd1234/",
            "https://www.messenger.com/j/AbCd1234/?ref=x",
            "https://messenger.com/j/AbCd1234#x",
        ] {
            assert_eq!(invite_hash(link), Some("AbCd1234"), "{link}");
        }
        for link in [
            "http://m.me/j/AbCd1234",
            "https://m.me/AbCd1234",
            "https://m.me/ch/AbCd1234",
            "https://m.me.example.org/j/AbCd1234",
            "https://example.org/j/AbCd1234",
            "https://m.me/j/AbCd1234/more",
            "https://m.me/j/",
        ] {
            assert_eq!(invite_hash(link), None, "{link}");
        }
    }
}
