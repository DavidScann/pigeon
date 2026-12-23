//! Pinning a chat to the top of the account's chat list, and unpinning it. (A pinned *message*
//! is [`super::manage::PinMessage`], another task altogether.)
//!
//! **Unverified on a live account.** The label, queue and payload keys are wire facts read from
//! public protocol sources; neither task has crossed the wire from this project. Neither carries
//! a sync group, so a plain and an end-to-end encrypted chat are written alike.

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

/// One label for both; the payload tells them apart by the time, which only a pin carries.
pub const LABEL_PIN_THREAD: &str = "158";
const QUEUE: &str = "pin_thread";

pub struct PinThread {
    pub thread_key: i64,
    /// When it was pinned (Unix milliseconds), or `None` to unpin.
    pub pinned_ms: Option<i64>,
    pub offline_threading_id: i64,
}

impl fmt::Debug for PinThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinThread").finish_non_exhaustive()
    }
}

impl Task for PinThread {
    fn label(&self) -> &'static str {
        LABEL_PIN_THREAD
    }

    fn queue_name(&self) -> String {
        QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        if self.offline_threading_id <= 0 {
            return Err(RequestError::InvalidField("offline_threading_id"));
        }
        let mut payload = JsonObject::new().int("thread_key", self.thread_key);
        if let Some(at) = self.pinned_ms {
            if at <= 0 {
                return Err(RequestError::InvalidField("pinned_timestamp"));
            }
            payload = payload.int("pinned_timestamp", at);
        }
        Ok(payload.string("offline_threading_id", &self.offline_threading_id.to_string()).finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic values only.
    const THREAD: i64 = 800_000_000_000_001;

    #[test]
    fn pin_and_unpin_exact_bytes() {
        let pin = PinThread { thread_key: THREAD, pinned_ms: Some(1_700_000_000_000), offline_threading_id: 42 };
        assert_eq!((pin.label(), pin.queue_name(), pin.payload().unwrap()), (
            "158", "pin_thread".to_owned(),
            r#"{"thread_key":800000000000001,"pinned_timestamp":1700000000000,"offline_threading_id":"42"}"#.to_owned(),
        ));
        let unpin = PinThread { pinned_ms: None, ..pin };
        assert_eq!((unpin.label(), unpin.queue_name(), unpin.payload().unwrap()), (
            "158", "pin_thread".to_owned(),
            r#"{"thread_key":800000000000001,"offline_threading_id":"42"}"#.to_owned(),
        ));
    }

    #[test]
    fn unusable_input_is_refused_and_nothing_identifies_the_chat_in_debug() {
        let good = || PinThread { thread_key: THREAD, pinned_ms: Some(1), offline_threading_id: 1 };
        for task in [
            PinThread { thread_key: 0, ..good() },
            PinThread { thread_key: -1, ..good() },
            PinThread { pinned_ms: Some(0), ..good() },
            PinThread { offline_threading_id: 0, ..good() },
        ] {
            assert!(task.payload().is_err());
        }
        assert!(!format!("{:?}", good()).contains("8000000"));
    }
}
