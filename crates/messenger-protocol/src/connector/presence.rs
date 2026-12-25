//! Asking who is active on an open connection. **Unverified on a live account.** One task on its
//! own one-off stream, never retried. It is not a send: a lost or refused one is not an error and
//! is told only as [`ConnectorEvent::PresenceAnswered`].

use super::core::{Connector, ConnectorError, ConnectorEvent, PendingKind};
use super::people::failed;
use crate::{gateway::{contact::FetchContact, presence::FetchPresence}, lightspeed::Record};

impl Connector {
    /// Ask whether these people are active now. The rows arrive as
    /// [`ConnectorEvent::Records`]. Nothing about this account is said.
    pub fn request_presence(&mut self, contact_ids: &[i64]) -> Result<i64, ConnectorError> {
        self.open_task(&FetchPresence { contact_ids }, PendingKind::Presence)
    }

    /// Ask for one person's whole contact row, on the same terms. It arrives as [`ConnectorEvent::Records`].
    pub fn request_contact(&mut self, contact_id: i64) -> Result<i64, ConnectorError> {
        self.open_task(&FetchContact { contact_id }, PendingKind::Presence)
    }
}

/// `answered` when the server replied and did not call the task a failure.
pub(super) fn answered(task_id: i64, records: Option<&[Record]>) -> ConnectorEvent {
    ConnectorEvent::PresenceAnswered {
        task_id,
        answered: records.is_some_and(|records| !failed(task_id, records)),
    }
}
