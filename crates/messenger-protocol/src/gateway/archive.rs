//! Putting a chat into the archived folder of the account, and bringing it back.
//!
//! **Unverified on a live account.** The labels, queue and payload keys are wire facts read from
//! public protocol sources; neither task has crossed the wire from this project.
//!
//! | Label | Queue | Purpose |
//! | --- | --- | --- |
//! | `146` | the thread key | archive (`remove_type` 1) |
//! | `242` | `unarchive_thread` | unarchive |
//!
//! **Archive is the same task number that deletes a chat**, told apart by `remove_type` alone: 0
//! deletes it with its history, 1 archives it. So nothing here is shared with
//! [`super::manage::DeleteThread`]: not the type, not the label constant, not a payload builder and
//! not a number passed in. [`ArchiveThread`] writes its own `1` and has no field that could change
//! it.

use super::{json::JsonObject, manage::sync_group, request::RequestError, task::Task};
use std::fmt;

/// The same number as the delete task's label, on purpose written out again.
pub const LABEL_ARCHIVE_THREAD: &str = "146";
pub const LABEL_UNARCHIVE_THREAD: &str = "242";
const UNARCHIVE_QUEUE: &str = "unarchive_thread";

/// Move a chat to the account's archived folder. Its history stays.
pub struct ArchiveThread {
    pub thread_key: i64,
    /// An end-to-end encrypted chat, whose tasks go in sync group 95.
    pub encrypted: bool,
}

/// Bring an archived chat back to the inbox.
pub struct UnarchiveThread {
    pub thread_key: i64,
    pub encrypted: bool,
}

impl fmt::Debug for ArchiveThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ArchiveThread").finish_non_exhaustive()
    }
}

impl fmt::Debug for UnarchiveThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnarchiveThread").finish_non_exhaustive()
    }
}

impl Task for ArchiveThread {
    fn label(&self) -> &'static str {
        LABEL_ARCHIVE_THREAD
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            // 1 archives. 0 would delete the chat and its history.
            .int("remove_type", 1)
            .int("sync_group", sync_group(self.encrypted))
            .string("offline_threading_id", "")
            .finish())
    }
}

impl Task for UnarchiveThread {
    fn label(&self) -> &'static str {
        LABEL_UNARCHIVE_THREAD
    }

    fn queue_name(&self) -> String {
        UNARCHIVE_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        // This task names the chat `thread_id`, not `thread_key`.
        Ok(JsonObject::new()
            .int("thread_id", self.thread_key)
            .int("sync_group", sync_group(self.encrypted))
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{manage::DeleteThread, task::TaskBatch};

    // Synthetic values only.
    const THREAD: i64 = 800_000_000_000_001;

    fn parts(task: &dyn Task) -> (&'static str, String, String) {
        (task.label(), task.queue_name(), task.payload().unwrap())
    }

    #[test]
    fn archive_and_delete_exact_bytes_differ_in_remove_type_alone() {
        assert_eq!(
            parts(&ArchiveThread { thread_key: THREAD, encrypted: false }),
            (
                "146",
                "800000000000001".into(),
                r#"{"thread_key":800000000000001,"remove_type":1,"sync_group":1,"offline_threading_id":""}"#
                    .into()
            )
        );
        assert_eq!(
            parts(&DeleteThread { thread_key: THREAD }),
            (
                "146",
                "800000000000001".into(),
                r#"{"thread_key":800000000000001,"remove_type":0,"sync_group":1}"#.into()
            )
        );
    }

    #[test]
    fn unarchive_exact_bytes() {
        assert_eq!(
            parts(&UnarchiveThread { thread_key: THREAD, encrypted: false }),
            (
                "242",
                "unarchive_thread".into(),
                r#"{"thread_id":800000000000001,"sync_group":1}"#.into()
            )
        );
        for thread_key in [0, -1, i64::MIN] {
            assert!(UnarchiveThread { thread_key, encrypted: false }.payload().is_err());
        }
    }

    #[test]
    fn an_encrypted_chat_differs_in_its_sync_group_alone() {
        assert_eq!(
            parts(&ArchiveThread { thread_key: THREAD, encrypted: true }),
            (
                "146",
                "800000000000001".into(),
                r#"{"thread_key":800000000000001,"remove_type":1,"sync_group":95,"offline_threading_id":""}"#
                    .into()
            )
        );
        assert_eq!(
            parts(&UnarchiveThread { thread_key: THREAD, encrypted: true }),
            (
                "242",
                "unarchive_thread".into(),
                r#"{"thread_id":800000000000001,"sync_group":95}"#.into()
            )
        );
    }

    #[test]
    fn no_archive_input_can_ever_encode_a_delete() {
        // The only input is the thread key: the edges, keys made of the digits that matter, and a
        // spread over the whole range.
        let mut keys = vec![i64::MIN, -1, 0, 1, 2, 10, 100, 146, i64::MAX - 1, i64::MAX, THREAD];
        let mut key: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..20_000 {
            key = key.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            keys.push((key >> 1) as i64);
        }
        for (thread_key, encrypted) in keys.iter().flat_map(|key| [(*key, false), (*key, true)]) {
            let task = ArchiveThread { thread_key, encrypted };
            let Ok(payload) = task.payload() else {
                assert!(thread_key <= 0, "a usable key is refused: {thread_key}");
                continue;
            };
            let read: serde_json::Value = serde_json::from_str(&payload).unwrap();
            assert_eq!(read["remove_type"].as_i64(), Some(1), "{payload}");
            assert_eq!(payload.matches("remove_type").count(), 1, "{payload}");
            assert!(!payload.contains(r#""remove_type":0"#), "{payload}");
            assert_eq!(read["thread_key"].as_i64(), Some(thread_key));
        }
    }

    #[test]
    fn the_encoded_batch_carries_the_archive_and_not_a_delete() {
        let batch = |task: &dyn Task| {
            let mut batch = TaskBatch::new();
            batch.push(task, 0).unwrap();
            batch.encode(1, 1, None).unwrap()
        };
        for encrypted in [false, true] {
            let archive = batch(&ArchiveThread { thread_key: THREAD, encrypted });
            assert!(archive.contains(r#"\"remove_type\":1,"#), "{archive}");
            assert!(!archive.contains(r#"\"remove_type\":0"#), "{archive}");
        }
        assert!(batch(&DeleteThread { thread_key: THREAD }).contains(r#"\"remove_type\":0,"#));
    }

    #[test]
    fn keys_stay_out_of_debug() {
        let shown = format!(
            "{:?} {:?}",
            ArchiveThread { thread_key: THREAD, encrypted: false },
            UnarchiveThread { thread_key: THREAD, encrypted: false }
        );
        assert!(!shown.contains("8000000"), "{shown}");
    }
}
