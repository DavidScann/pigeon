//! Asking for the whole row of one contact, as the web client does where it only has a short one. A
//! question about someone else: it says nothing about this account and changes nothing.

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_FETCH_CONTACT: &str = "207";
const QUEUE: &str = "cpq_v2";

pub struct FetchContact {
    pub contact_id: i64,
}

impl fmt::Debug for FetchContact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchContact").finish_non_exhaustive()
    }
}

impl Task for FetchContact {
    fn label(&self) -> &'static str {
        LABEL_FETCH_CONTACT
    }

    fn queue_name(&self) -> String {
        QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.contact_id <= 0 {
            return Err(RequestError::InvalidField("contact_id"));
        }
        Ok(JsonObject::new().raw("contact_id", &self.contact_id.to_string()).finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_bytes_and_bounds() {
        let task = FetchContact { contact_id: 100_000_000_000_002 };
        assert_eq!((task.label(), task.queue_name(), task.payload().unwrap()),
            ("207", "cpq_v2".to_owned(), r#"{"contact_id":100000000000002}"#.to_owned()));
        assert!(!format!("{task:?}").contains("1000000"));
        assert!(FetchContact { contact_id: 0 }.payload().is_err());
    }
}
