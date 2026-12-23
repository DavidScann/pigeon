//! Asking who is active now. **It only asks about others: nothing here says anything about this
//! account**, and the task that reports the app's own state (123) is not built anywhere.
//!
//! **Unverified on a live account.** The label, queue and payload key are wire facts read from
//! public protocol sources. Whether the web gateway answers it, and with which rows, has not been
//! seen.

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_FETCH_PRESENCE: &str = "184";
const QUEUE: &str = "ls_presence_on_demand_fetch";
/// The most people one request names.
pub const MAX_PRESENCE_IDS: usize = 100;

pub struct FetchPresence<'a> {
    pub contact_ids: &'a [i64],
}

impl fmt::Debug for FetchPresence<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchPresence").finish_non_exhaustive()
    }
}

impl Task for FetchPresence<'_> {
    fn label(&self) -> &'static str {
        LABEL_FETCH_PRESENCE
    }

    fn queue_name(&self) -> String {
        QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        let ids = self.contact_ids;
        if ids.is_empty() || ids.len() > MAX_PRESENCE_IDS || ids.iter().any(|id| *id <= 0) {
            return Err(RequestError::InvalidField("contact_ids"));
        }
        let ids: Vec<_> = ids.iter().map(i64::to_string).collect();
        Ok(JsonObject::new().raw("contact_ids", &format!("[{}]", ids.join(","))).finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_bytes_and_bounds() {
        let task = FetchPresence { contact_ids: &[100_000_000_000_002, 100_000_000_000_003] };
        assert_eq!((task.label(), task.queue_name(), task.payload().unwrap()), (
            "184", "ls_presence_on_demand_fetch".to_owned(),
            r#"{"contact_ids":[100000000000002,100000000000003]}"#.to_owned(),
        ));
        assert!(!format!("{task:?}").contains("1000000"));
        assert!(FetchPresence { contact_ids: &[] }.payload().is_err());
        assert!(FetchPresence { contact_ids: &[1, 0] }.payload().is_err());
        assert!(FetchPresence { contact_ids: &[-1] }.payload().is_err());
        assert!(FetchPresence { contact_ids: &[1; MAX_PRESENCE_IDS] }.payload().is_ok());
        assert!(FetchPresence { contact_ids: &[1; MAX_PRESENCE_IDS + 1] }.payload().is_err());
    }
}
