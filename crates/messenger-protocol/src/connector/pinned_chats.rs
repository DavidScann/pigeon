//! Pinning a chat on an open connection. **Unverified on a live account.** One task on its own
//! one-off stream, sent at most once and never retried; its answer is a
//! [`ConnectorEvent::ManageResult`](super::core::ConnectorEvent::ManageResult).

use super::core::{Connector, ConnectorError, PendingKind};
use crate::gateway::pin_chat::PinThread;

impl Connector {
    /// Pin a chat as of `pinned_ms`, or unpin it with `None`. Has a server effect that only the
    /// account itself sees. The caller says whether the saved chat is encrypted; without that,
    /// this refuses encrypted threads it knows. Returns the task's id.
    pub fn set_chat_pinned(
        &mut self,
        thread_key: i64,
        pinned_ms: Option<i64>,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        let offline_threading_id = self
            .time_ids
            .next_now()
            .map_err(|_| ConnectorError::Clock)?;
        self.open_task(
            &PinThread { thread_key, pinned_ms, offline_threading_id },
            PendingKind::Manage { thread_key },
        )
    }
}
