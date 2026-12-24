//! Making a member of an unencrypted group an admin, or taking that away.
//!
//! **Unverified on a live account.** Label `25` on the `admin_status` queue, from two public
//! sources; one of them also sends `sync_group`, as every other task of this kind here does.

use super::{json::JsonObject, request::RequestError, task::Task};
use std::fmt;

pub const LABEL_SET_ADMIN: &str = "25";
/// Whether an admin must approve new members. One public source. Unverified live.
pub const LABEL_SET_APPROVAL: &str = "28";
/// Replace a group's invite link with a new one. One public source, confidence 2. Unverified live.
pub const LABEL_RESET_INVITE_LINK: &str = "427";
const RESET_INVITE_QUEUE: &str = "reset_thread_invite_link";
const APPROVAL_QUEUE: &str = "set_needs_admin_approval_for_new_participant";
const ADMIN_QUEUE: &str = "admin_status";

pub struct SetAdmin {
    pub thread_key: i64,
    pub contact_id: i64,
    pub admin: bool,
}

impl fmt::Debug for SetAdmin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetAdmin").finish_non_exhaustive()
    }
}

impl Task for SetAdmin {
    fn label(&self) -> &'static str {
        LABEL_SET_ADMIN
    }

    fn queue_name(&self) -> String {
        ADMIN_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        if self.contact_id <= 0 {
            return Err(RequestError::InvalidField("contact_id"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("contact_id", self.contact_id)
            .int("is_admin", i64::from(self.admin))
            .int("sync_group", 1)
            .finish())
    }
}

pub struct SetApproval {
    pub thread_key: i64,
    pub on: bool,
}

impl fmt::Debug for SetApproval {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetApproval").finish_non_exhaustive()
    }
}

impl Task for SetApproval {
    fn label(&self) -> &'static str {
        LABEL_SET_APPROVAL
    }

    fn queue_name(&self) -> String {
        APPROVAL_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("enabled", i64::from(self.on))
            .int("sync_group", 1)
            .finish())
    }
}

/// Make the group's current invite link stop working. The new link is not in the answer: it
/// comes back in the thread rows, as any other change of the link does. Unlike the tasks above,
/// the payload carries no `sync_group`.
pub struct ResetInviteLink {
    pub thread_key: i64,
}

impl fmt::Debug for ResetInviteLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResetInviteLink").finish_non_exhaustive()
    }
}

impl Task for ResetInviteLink {
    fn label(&self) -> &'static str {
        LABEL_RESET_INVITE_LINK
    }

    fn queue_name(&self) -> String {
        RESET_INVITE_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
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
    fn approval_exact_bytes_and_bounds() {
        for (on, wire) in [(true, 1), (false, 0)] {
            let sent = SetApproval { thread_key: THREAD, on };
            assert_eq!(
                (sent.label(), sent.queue_name(), sent.payload().unwrap()),
                (
                    "28",
                    "set_needs_admin_approval_for_new_participant".into(),
                    format!(r#"{{"thread_key":800000000000001,"enabled":{wire},"sync_group":1}}"#)
                )
            );
            assert!(!format!("{sent:?}").contains("8000000"));
        }
        for thread_key in [0, -1] {
            assert!(SetApproval { thread_key, on: true }.payload().is_err());
        }
    }

    #[test]
    fn reset_invite_link_exact_bytes_and_bounds() {
        let sent = ResetInviteLink { thread_key: THREAD };
        assert_eq!(
            (sent.label(), sent.queue_name(), sent.payload().unwrap()),
            (
                "427",
                "reset_thread_invite_link".into(),
                r#"{"thread_key":800000000000001}"#.into()
            )
        );
        assert!(!format!("{sent:?}").contains("8000000"));
        for thread_key in [0, -1] {
            assert!(ResetInviteLink { thread_key }.payload().is_err());
        }
    }

    #[test]
    fn set_admin_exact_bytes_and_bounds() {
        let task = |thread_key, contact_id, admin| SetAdmin { thread_key, contact_id, admin };
        for (admin, wire) in [(true, 1), (false, 0)] {
            let sent = task(THREAD, PERSON, admin);
            assert_eq!(
                (sent.label(), sent.queue_name(), sent.payload().unwrap()),
                (
                    "25",
                    "admin_status".into(),
                    format!(
                        r#"{{"thread_key":800000000000001,"contact_id":900000000000007,"is_admin":{wire},"sync_group":1}}"#
                    )
                )
            );
            let shown = format!("{sent:?}");
            assert!(!shown.contains("8000000") && !shown.contains("9000000"), "{shown}");
        }
        for (thread_key, contact_id) in [(0, PERSON), (-1, PERSON), (THREAD, 0), (THREAD, -1)] {
            assert!(task(thread_key, contact_id, true).payload().is_err());
        }
    }
}
