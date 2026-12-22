//! The task behind searching the text of one unencrypted chat on the server.
//!
//! **Unverified on a live account.** The label, queue name and payload keys
//! are wire facts read from one public protocol source. None has crossed the
//! wire from this project.
//!
//! | Label | Queue | Payload |
//! | --- | --- | --- |
//! | `107` | `message_search` | `query`, `type`, `thread_key`, `next_page_cursor` |

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_SEARCH_MESSAGES: &str = "107";
pub const QUEUE_SEARCH_MESSAGES: &str = "message_search";
/// Local limits on the search text, in characters. Not protocol limits.
pub const MIN_QUERY_CHARS: usize = 2;
pub const MAX_QUERY_CHARS: usize = 128;
/// Local cap on a page cursor the server handed back.
pub const MAX_CURSOR_BYTES: usize = 4_096;

/// The `type` of the chat being searched.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchKind {
    OneToOne = 1,
    Group = 2,
    Page = 3,
}

/// Whether `query`, already trimmed, is something to ask the server for.
pub fn valid_query(query: &str) -> bool {
    query.trim() == query
        && (MIN_QUERY_CHARS..=MAX_QUERY_CHARS).contains(&query.chars().count())
        && !query.chars().any(char::is_control)
}

/// Search one chat (label 107). The query and the chat are private, so
/// `Debug` shows neither.
pub struct SearchMessages<'a> {
    pub query: &'a str,
    pub kind: SearchKind,
    pub thread_key: i64,
    /// `None` for the first page.
    pub cursor: Option<&'a str>,
}

impl fmt::Debug for SearchMessages<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchMessages")
            .field("first_page", &self.cursor.is_none())
            .finish_non_exhaustive()
    }
}

impl Task for SearchMessages<'_> {
    fn label(&self) -> &'static str {
        LABEL_SEARCH_MESSAGES
    }

    fn queue_name(&self) -> String {
        QUEUE_SEARCH_MESSAGES.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if !valid_query(self.query) {
            return Err(RequestError::InvalidField("query"));
        }
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        if self
            .cursor
            .is_some_and(|cursor| cursor.is_empty() || cursor.len() > MAX_CURSOR_BYTES)
        {
            return Err(RequestError::InvalidField("next_page_cursor"));
        }
        Ok(JsonObject::new()
            .string("query", self.query)
            .int("type", self.kind as i64)
            .int("thread_key", self.thread_key)
            .optional_string("next_page_cursor", self.cursor)
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::task::TaskBatch;

    // Synthetic values only.
    fn task(query: &str) -> SearchMessages<'_> {
        SearchMessages {
            query,
            kind: SearchKind::Group,
            thread_key: 900_000_000_000_007,
            cursor: None,
        }
    }

    #[test]
    fn gateway_search_messages_exact_json() {
        let first = task("syn \"Q\" é");
        assert_eq!(first.label(), "107");
        assert_eq!(first.queue_name(), "message_search");
        assert_eq!(
            first.payload().unwrap(),
            concat!(
                r#"{"query":"syn \"Q\" é","type":2,"thread_key":900000000000007,"#,
                r#""next_page_cursor":null}"#
            )
        );
        let next = SearchMessages {
            kind: SearchKind::OneToOne,
            cursor: Some("synthetic-cursor"),
            ..task("syn")
        };
        assert_eq!(
            next.payload().unwrap(),
            concat!(
                r#"{"query":"syn","type":1,"thread_key":900000000000007,"#,
                r#""next_page_cursor":"synthetic-cursor"}"#
            )
        );
        assert_eq!(SearchKind::Page as i64, 3);
        let mut batch = TaskBatch::new();
        batch.push(&first, 0).unwrap();
        assert!(!format!("{first:?} {batch:?}").contains("syn"));
        assert!(!format!("{first:?}").contains("900000000000007"));
    }

    #[test]
    fn gateway_search_messages_bounds_its_fields() {
        let long = "é".repeat(MAX_QUERY_CHARS);
        assert!(task("ab").payload().is_ok());
        assert!(task(&long).payload().is_ok());
        for bad in ["", "a", "é", " ab", "ab ", "a\nb", &(long.clone() + "é")] {
            assert_eq!(
                task(bad).payload(),
                Err(RequestError::InvalidField("query")),
                "{bad:?}"
            );
        }
        for key in [0, -1] {
            assert!(SearchMessages { thread_key: key, ..task("ab") }.payload().is_err());
        }
        let huge = "c".repeat(MAX_CURSOR_BYTES + 1);
        for cursor in ["", huge.as_str()] {
            assert!(
                SearchMessages { cursor: Some(cursor), ..task("ab") }
                    .payload()
                    .is_err()
            );
        }
    }
}
