//! Where a chat sits on the account and who runs a group: archive, unarchive, mark unread and
//! admins.
//!
//! **Unverified on a live account.** As in [`super::manage`], each request is one task on its own
//! one-off stream, sent at most once and never retried, and answered by
//! [`super::core::ConnectorEvent::ManageResult`]. Every one of them refuses a thread the
//! connection knows as encrypted.
//!
//! Archiving lives here, away from deleting: the two share a task number and nothing else. See
//! [`crate::gateway::archive`].

use super::core::{Connector, ConnectorError, PendingKind};
use crate::gateway::{
    admin::{SetAdmin, SetApproval},
    archive::{ArchiveThread, UnarchiveThread},
    unread::MarkThreadUnread,
};

impl Connector {
    /// Move a chat to the archived folder. Has a server effect.
    pub fn archive_thread(&mut self, thread_key: i64) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(
            &ArchiveThread { thread_key },
            PendingKind::Manage { thread_key },
        )
    }

    /// Bring an archived chat back. Has a server effect.
    pub fn unarchive_thread(&mut self, thread_key: i64) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(
            &UnarchiveThread { thread_key },
            PendingKind::Manage { thread_key },
        )
    }

    /// Mark a chat unread on the account, given its last activity. Has a server effect.
    pub fn mark_thread_unread(
        &mut self,
        thread_key: i64,
        last_activity_ms: i64,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = MarkThreadUnread {
            thread_key,
            last_activity_ms,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Make a member of a group an admin, or take that away. Has a server effect. The caller
    /// checks that the account is an admin and the person still in the group.
    pub fn set_thread_admin(
        &mut self,
        thread_key: i64,
        contact_id: i64,
        admin: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = SetAdmin {
            thread_key,
            contact_id,
            admin,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Whether an admin must approve new members. Has a server effect. The caller checks that
    /// the account is an admin.
    pub fn set_thread_approval(&mut self, thread_key: i64, on: bool) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(&SetApproval { thread_key, on }, PendingKind::Manage { thread_key })
    }
}
