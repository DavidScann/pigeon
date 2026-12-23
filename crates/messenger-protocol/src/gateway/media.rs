//! The task behind asking the server for one chat's photos, files or links.
//!
//! **Unverified on a live account.** The label, queue name and payload keys were read from the
//! reference app's stored procedures. None has crossed the wire from this project.
//!
//! | Label | Queue | Payload |
//! | --- | --- | --- |
//! | `105` | `arq` | `thread_key`, `media_group`, `max_timestamp_ms`, `cursor`, `sync_group`, `last_loaded_message_id` |

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_FETCH_ATTACHMENTS: &str = "105";
pub const QUEUE_FETCH_ATTACHMENTS: &str = "arq";
/// What a first page asks for: everything before this time.
pub const FIRST_PAGE_TIMESTAMP_MS: i64 = 9_999_999_999_999;
const MAX_ID_BYTES: usize = 512;

/// The `media_group` of a request. What 1 and 2 mean is inferred.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaGroup {
    /// Photos, videos and GIFs.
    Media = 0,
    Files = 1,
    Links = 2,
}

/// One page of a plain chat's attachments (label 105). The chat is private, so `Debug` shows
/// only the group.
pub struct FetchAttachments<'a> {
    pub thread_key: i64,
    pub group: MediaGroup,
    /// The time and message of the oldest attachment received; `None` for the first page.
    pub before: Option<(i64, &'a str)>,
    /// The connection's current sync cursor.
    pub cursor: &'a str,
}

impl fmt::Debug for FetchAttachments<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchAttachments")
            .field("group", &self.group)
            .field("first_page", &self.before.is_none())
            .finish_non_exhaustive()
    }
}

impl Task for FetchAttachments<'_> {
    fn label(&self) -> &'static str {
        LABEL_FETCH_ATTACHMENTS
    }

    fn queue_name(&self) -> String {
        QUEUE_FETCH_ATTACHMENTS.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        let (before_ms, before_id) = match self.before {
            Some((ms, id)) => {
                if ms <= 0 || ms >= FIRST_PAGE_TIMESTAMP_MS {
                    return Err(RequestError::InvalidField("max_timestamp_ms"));
                }
                if id.is_empty() || id.len() > MAX_ID_BYTES || id.chars().any(char::is_control) {
                    return Err(RequestError::InvalidField("last_loaded_message_id"));
                }
                (ms, Some(id))
            }
            None => (FIRST_PAGE_TIMESTAMP_MS, None),
        };
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("media_group", self.group as i64)
            .int("max_timestamp_ms", before_ms)
            .string("cursor", self.cursor)
            .int("sync_group", 1)
            .optional_string("last_loaded_message_id", before_id)
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::task::TaskBatch;

    // Synthetic values only.
    fn task() -> FetchAttachments<'static> {
        FetchAttachments {
            thread_key: 900_000_000_000_007,
            group: MediaGroup::Media,
            before: None,
            cursor: "synthetic-cursor",
        }
    }

    #[test]
    fn gateway_fetch_attachments_exact_json() {
        let first = task();
        assert_eq!((first.label(), first.queue_name().as_str()), ("105", "arq"));
        assert_eq!(
            first.payload().unwrap(),
            concat!(
                r#"{"thread_key":900000000000007,"media_group":0,"max_timestamp_ms":9999999999999,"#,
                r#""cursor":"synthetic-cursor","sync_group":1,"last_loaded_message_id":null}"#
            )
        );
        let next = FetchAttachments {
            group: MediaGroup::Links,
            before: Some((1_700_000_000_000, "mid.synthetic")),
            cursor: "",
            ..task()
        };
        assert_eq!(
            next.payload().unwrap(),
            concat!(
                r#"{"thread_key":900000000000007,"media_group":2,"max_timestamp_ms":1700000000000,"#,
                r#""cursor":"","sync_group":1,"last_loaded_message_id":"mid.synthetic"}"#
            )
        );
        assert_eq!(MediaGroup::Files as i64, 1);
        let mut batch = TaskBatch::new();
        batch.push(&next, 0).unwrap();
        let shown = format!("{next:?} {batch:?}");
        assert!(!shown.contains("synthetic") && !shown.contains("900000000000007"), "{shown}");
    }

    #[test]
    fn gateway_fetch_attachments_bounds_its_fields() {
        for key in [0, -1] {
            assert!(FetchAttachments { thread_key: key, ..task() }.payload().is_err());
        }
        for before in [(0, "a"), (-1, "a"), (FIRST_PAGE_TIMESTAMP_MS, "a"), (5, ""), (5, "a\nb")] {
            let asked = FetchAttachments { before: Some(before), ..task() };
            assert!(asked.payload().is_err(), "{before:?}");
        }
    }
}
