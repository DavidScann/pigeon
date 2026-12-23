//! Sending a person's contact card into a plain chat.
//!
//! **Unverified on a live account.** Label, queue and payload keys are one public source's (a
//! community client); the task has not crossed the wire from this project. The text beside the
//! card is sent empty. No row is known to name the card that was sent, so the task's own answer
//! is all that settles it. There is no encrypted form.

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_SHARE_CONTACT: &str = "359";
const QUEUE: &str = "messenger_contact_sharing";

/// Send one person's card into a chat (label 359).
pub struct ShareContact {
    pub thread_key: i64,
    pub contact_id: i64,
}

impl fmt::Debug for ShareContact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ShareContact").finish_non_exhaustive()
    }
}

impl Task for ShareContact {
    fn label(&self) -> &'static str {
        LABEL_SHARE_CONTACT
    }

    fn queue_name(&self) -> String {
        QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        if self.contact_id <= 0 {
            return Err(RequestError::InvalidField("contact_id"));
        }
        Ok(JsonObject::new()
            .int("contact_id", self.contact_id)
            .int("thread_id", self.thread_key)
            .string("text", "")
            .int("sync_group", 1)
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic values only.
    const THREAD: i64 = 800_000_000_000_001;
    const PERSON: i64 = 900_000_000_000_007;

    #[test]
    fn share_contact_exact_bytes_and_bounds() {
        let task = ShareContact { thread_key: THREAD, contact_id: PERSON };
        assert_eq!(
            (task.label(), task.queue_name(), task.payload().unwrap()),
            (
                "359",
                "messenger_contact_sharing".into(),
                r#"{"contact_id":900000000000007,"thread_id":800000000000001,"text":"","sync_group":1}"#
                    .into()
            )
        );
        for (thread_key, contact_id) in [(0, PERSON), (-1, PERSON), (THREAD, 0), (THREAD, -5)] {
            assert!(ShareContact { thread_key, contact_id }.payload().is_err());
        }
        assert!(!format!("{task:?}").contains('9'));
    }
}
