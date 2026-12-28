//! Where a chat sits on the account and who runs a group: archive, unarchive, mark unread and
//! admins.
//!
//! **Unverified on a live account.** As in [`super::manage`], each request is one task on its own
//! one-off stream, sent at most once and never retried, and answered by
//! [`super::core::ConnectorEvent::ManageResult`]. All but archive and unarchive, told that the
//! chat is encrypted, refuse a thread the connection knows as encrypted.
//!
//! Archiving lives here, away from deleting: the two share a task number and nothing else. See
//! [`crate::gateway::archive`].

use super::core::{Connector, ConnectorError, PendingKind};
use crate::gateway::{
    admin::{ResetInviteLink, SetAdmin, SetApproval},
    archive::{ArchiveThread, UnarchiveThread},
    share_contact::ShareContact,
    task::MarkThreadRead,
    unread::MarkThreadUnread,
};

impl Connector {
    /// Move a chat to the archived folder. Has a server effect. `encrypted` says whether the
    /// saved chat is encrypted; without it, an encrypted thread this connection knows is refused.
    pub fn archive_thread(&mut self, thread_key: i64, encrypted: bool) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        self.open_task(
            &ArchiveThread { thread_key, encrypted },
            PendingKind::Manage { thread_key },
        )
    }

    /// Bring an archived chat back. Has a server effect.
    pub fn unarchive_thread(&mut self, thread_key: i64, encrypted: bool) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        self.open_task(
            &UnarchiveThread { thread_key, encrypted },
            PendingKind::Manage { thread_key },
        )
    }

    /// Mark an encrypted chat read on the account, through `watermark`. Has a server effect: the
    /// account's other apps stop showing it as unread. The other person's "Seen" is an encrypted
    /// receipt, which this does not send.
    pub fn mark_encrypted_read(&mut self, thread_key: i64, watermark: i64) -> Result<(), ConnectorError> {
        self.check_chat(thread_key, true)?;
        let otid = self.time_ids.next_now().map_err(|_| ConnectorError::Clock)?;
        let task = MarkThreadRead { encrypted: Some(otid), ..MarkThreadRead::new(thread_key, watermark) };
        self.open_task(&task, PendingKind::Other).map(|_| ())
    }

    /// Mark a chat unread on the account, given its last activity. Has a server effect.
    /// `encrypted` says whether the saved chat is encrypted, as for [`Self::archive_thread`].
    /// It tells the other people nothing.
    pub fn mark_thread_unread(
        &mut self,
        thread_key: i64,
        last_activity_ms: i64,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        let otid = if encrypted {
            Some(self.time_ids.next_now().map_err(|_| ConnectorError::Clock)?)
        } else {
            None
        };
        let task = MarkThreadUnread {
            thread_key,
            last_activity_ms,
            encrypted: otid,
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

    /// Send a person's contact card into a plain chat. Has a server effect.
    pub fn share_contact(&mut self, thread_key: i64, contact_id: i64) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(
            &ShareContact { thread_key, contact_id },
            PendingKind::Manage { thread_key },
        )
    }

    /// Whether an admin must approve new members. Has a server effect. The caller checks that
    /// the account is an admin.
    pub fn set_thread_approval(&mut self, thread_key: i64, on: bool) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(&SetApproval { thread_key, on }, PendingKind::Manage { thread_key })
    }

    /// Replace a group's invite link. Has a server effect. The caller checks that the account
    /// is an admin. The new link is not in the answer; it arrives in the thread rows.
    pub fn reset_thread_invite_link(&mut self, thread_key: i64) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(&ResetInviteLink { thread_key }, PendingKind::Manage { thread_key })
    }
}
