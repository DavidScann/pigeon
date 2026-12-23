//! Marking a chat unread on the account.
//!
//! **Unverified on a live account.** Label `49` on the thread-key queue, with the read watermark
//! put one millisecond before the chat's last activity. Two public sources agree on the label and
//! fields, and one of them on that value.

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_MARK_THREAD_UNREAD: &str = "49";

/// Move the account's read watermark back to before the newest activity of a chat.
pub struct MarkThreadUnread {
    pub thread_key: i64,
    /// The chat's last activity, in Unix milliseconds.
    pub last_activity_ms: i64,
}

impl fmt::Debug for MarkThreadUnread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MarkThreadUnread").finish_non_exhaustive()
    }
}

impl Task for MarkThreadUnread {
    fn label(&self) -> &'static str {
        LABEL_MARK_THREAD_UNREAD
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        // A chat without known activity has nothing to be unread, and 0 or less is no watermark.
        if self.last_activity_ms <= 1 {
            return Err(RequestError::InvalidField("last_read_watermark_timestamp_ms"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("last_read_watermark_timestamp_ms", self.last_activity_ms - 1)
            .int("sync_group", 1)
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic values only.
    const THREAD: i64 = 800_000_000_000_001;

    #[test]
    fn mark_unread_exact_bytes_and_bounds() {
        let task = |thread_key, last_activity_ms| MarkThreadUnread { thread_key, last_activity_ms };
        let sent = task(THREAD, 1_797_638_400_000);
        assert_eq!(
            (sent.label(), sent.queue_name(), sent.payload().unwrap()),
            (
                "49",
                "800000000000001".into(),
                r#"{"thread_key":800000000000001,"last_read_watermark_timestamp_ms":1797638399999,"sync_group":1}"#
                    .into()
            )
        );
        for (thread_key, last) in [(0, 5), (-1, 5), (THREAD, 1), (THREAD, 0), (THREAD, -1), (THREAD, i64::MIN)] {
            assert!(task(thread_key, last).payload().is_err(), "{thread_key} {last}");
        }
        assert!(!format!("{sent:?}").contains("8000000"));
    }
}
