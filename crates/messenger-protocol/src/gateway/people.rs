//! Tasks behind "New message": search for a person, then ask for a chat.
//!
//! **Unverified on a live account.** Labels, queue names and payload keys are
//! wire facts read from public protocol sources. None has crossed the wire
//! from this project.
//!
//! | Label | Queue | Purpose |
//! | --- | --- | --- |
//! | `30` | `["search_primary",<unix ms>]` | search people |
//! | `209` | the user ID | get or create the one-to-one chat |
//! | `388` | the offline thread key | get or create the encrypted one-to-one chat |
//!
//! The official client also repeats the search as label `31` on
//! `search_secondary`. Its answer is not needed, so it is not sent.

use super::{
    json::{JsonObject, push_string},
    request::RequestError,
    task::Task,
};
use std::fmt;

pub const LABEL_SEARCH_PEOPLE: &str = "30";
pub const LABEL_CREATE_THREAD: &str = "209";
pub const LABEL_CREATE_ENCRYPTED_THREAD: &str = "388";
/// Local cap on the search text, in characters. Not a protocol limit.
pub const MAX_QUERY_CHARS: usize = 64;
/// The result kinds the official client asks for.
const SUPPORTED_TYPES: &str = "[1,3,4,2,6,7,8,9,13]";
const SURFACE_TYPE: i64 = 5;
/// Encrypted one-to-one thread type and the inbox folder.
const ENCRYPTED_ONE_TO_ONE: i64 = 15;
const INBOX_FOLDER: i64 = 0;

/// Whether `query` is something to search for: not blank, short, no control characters.
pub fn valid_query(query: &str) -> bool {
    !query.trim().is_empty()
        && query.chars().count() <= MAX_QUERY_CHARS
        && !query.chars().any(char::is_control)
}

/// Search people by name (label 30). The query is private, so `Debug` omits it.
pub struct SearchPeople<'a> {
    pub query: &'a str,
    pub timestamp_ms: i64,
}

impl fmt::Debug for SearchPeople<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SearchPeople").finish_non_exhaustive()
    }
}

impl Task for SearchPeople<'_> {
    fn label(&self) -> &'static str {
        LABEL_SEARCH_PEOPLE
    }

    fn queue_name(&self) -> String {
        let mut name = String::from("[");
        push_string(&mut name, "search_primary");
        name.push_str(&format!(",{}]", self.timestamp_ms));
        name
    }

    fn payload(&self) -> Result<String, RequestError> {
        if !valid_query(self.query) {
            return Err(RequestError::InvalidField("query"));
        }
        if self.timestamp_ms <= 0 {
            return Err(RequestError::InvalidField("timestamp_ms"));
        }
        Ok(JsonObject::new()
            .string("query", self.query)
            .raw("supported_types", SUPPORTED_TYPES)
            .null("session_id")
            .int("surface_type", SURFACE_TYPE)
            .null("selected_participants")
            .null("group_id")
            .null("community_id")
            .null("query_id")
            .finish())
    }
}

/// Get or create the one-to-one thread with a person (label 209).
pub struct CreateThread {
    pub user_id: i64,
}

impl fmt::Debug for CreateThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateThread").finish_non_exhaustive()
    }
}

impl Task for CreateThread {
    fn label(&self) -> &'static str {
        LABEL_CREATE_THREAD
    }

    fn queue_name(&self) -> String {
        self.user_id.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_user(self.user_id)?;
        Ok(JsonObject::new()
            .int("thread_fbid", self.user_id)
            .int("force_upsert", 0)
            .int("use_open_messenger_transport", 0)
            .int("sync_group", 1)
            .int("metadata_only", 0)
            .int("preview_only", 0)
            .finish())
    }
}

/// Get or create the encrypted one-to-one thread with a person (label 388).
pub struct CreateEncryptedThread {
    pub user_id: i64,
    /// From [`super::ids::TimeIdGenerator`].
    pub offline_thread_key: i64,
    pub bump_timestamp_ms: i64,
}

impl fmt::Debug for CreateEncryptedThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreateEncryptedThread")
            .finish_non_exhaustive()
    }
}

impl Task for CreateEncryptedThread {
    fn label(&self) -> &'static str {
        LABEL_CREATE_ENCRYPTED_THREAD
    }

    fn queue_name(&self) -> String {
        self.offline_thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_user(self.user_id)?;
        if self.offline_thread_key <= 0 {
            return Err(RequestError::InvalidField("offline_thread_key"));
        }
        if self.bump_timestamp_ms <= 0 {
            return Err(RequestError::InvalidField("bump_timestamp_ms"));
        }
        Ok(JsonObject::new()
            .int("wa_jid", self.user_id)
            .int("offline_thread_key", self.offline_thread_key)
            .int("thread_type", ENCRYPTED_ONE_TO_ONE)
            .int("folder_type", INBOX_FOLDER)
            .int("bump_timestamp_ms", self.bump_timestamp_ms)
            .int("tam_thread_subtype", 0)
            .finish())
    }
}

fn check_user(id: i64) -> Result<(), RequestError> {
    if id <= 0 {
        return Err(RequestError::InvalidField("user_id"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::task::TaskBatch;

    // Synthetic values only.
    const USER: i64 = 900_000_000_000_007;

    #[test]
    fn gateway_search_people_exact_json() {
        let task = SearchPeople {
            query: "Sam \"Q\"",
            timestamp_ms: 1_797_638_400_000,
        };
        assert_eq!(task.label(), "30");
        assert_eq!(task.queue_name(), r#"["search_primary",1797638400000]"#);
        assert_eq!(
            task.payload().unwrap(),
            concat!(
                r#"{"query":"Sam \"Q\"","supported_types":[1,3,4,2,6,7,8,9,13],"session_id":null,"#,
                r#""surface_type":5,"selected_participants":null,"group_id":null,"#,
                r#""community_id":null,"query_id":null}"#
            )
        );
        assert!(!format!("{task:?}").contains("Sam"));
    }

    #[test]
    fn gateway_search_people_bounds_the_query() {
        let at = |query: &str| {
            SearchPeople {
                query,
                timestamp_ms: 1,
            }
            .payload()
        };
        let long = "é".repeat(MAX_QUERY_CHARS);
        assert!(at(&long).is_ok());
        for bad in ["", "   ", "a\nb", "a\u{0}", &(long.clone() + "é")] {
            assert_eq!(at(bad), Err(RequestError::InvalidField("query")), "{bad:?}");
        }
        assert!(
            SearchPeople {
                query: "a",
                timestamp_ms: 0
            }
            .payload()
            .is_err()
        );
    }

    #[test]
    fn gateway_create_thread_exact_json() {
        let task = CreateThread { user_id: USER };
        assert_eq!((task.label(), task.queue_name()), ("209", USER.to_string()));
        assert_eq!(
            task.payload().unwrap(),
            concat!(
                r#"{"thread_fbid":900000000000007,"force_upsert":0,"#,
                r#""use_open_messenger_transport":0,"sync_group":1,"#,
                r#""metadata_only":0,"preview_only":0}"#
            )
        );
        assert!(!format!("{task:?}").contains(&USER.to_string()));
        assert!(CreateThread { user_id: 0 }.payload().is_err());
    }

    #[test]
    fn gateway_create_encrypted_thread_exact_json() {
        let task = CreateEncryptedThread {
            user_id: USER,
            offline_thread_key: 7_539_841_931_673_600_042,
            bump_timestamp_ms: 1_797_638_400_123,
        };
        assert_eq!(
            (task.label(), task.queue_name()),
            ("388", "7539841931673600042".to_owned())
        );
        assert_eq!(
            task.payload().unwrap(),
            concat!(
                r#"{"wa_jid":900000000000007,"offline_thread_key":7539841931673600042,"#,
                r#""thread_type":15,"folder_type":0,"bump_timestamp_ms":1797638400123,"#,
                r#""tam_thread_subtype":0}"#
            )
        );
        let bad = |edit: fn(&mut CreateEncryptedThread)| {
            let mut task = CreateEncryptedThread {
                user_id: USER,
                offline_thread_key: 1,
                bump_timestamp_ms: 1,
            };
            edit(&mut task);
            task.payload().is_err()
        };
        assert!(bad(|t| t.user_id = 0));
        assert!(bad(|t| t.offline_thread_key = 0));
        assert!(bad(|t| t.bump_timestamp_ms = 0));
        let mut batch = TaskBatch::new();
        batch.push(&task, 0).unwrap();
        assert!(!format!("{task:?} {batch:?}").contains("1797638400123"));
    }
}
