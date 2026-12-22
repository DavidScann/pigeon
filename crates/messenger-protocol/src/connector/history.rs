//! Older messages of a plain chat and older chats of the list.
//!
//! **Unverified on a live account.** Both requests are read only. Each is one
//! task on its own one-off stream. The answer's rows are ordinary records and
//! may also arrive on a sync stream, so the caller matches them by their range.

use super::core::{Connector, ConnectorError, ConnectorEvent, PendingKind};
use crate::{
    gateway::{
        request::RequestError,
        task::{FetchMessages, FetchThreads},
    },
    lightspeed::Record,
};

/// The sync group of plain chats.
const PLAIN: i64 = 1;

impl Connector {
    /// Ask for the messages just before the given one. Returns the task ID that
    /// [`ConnectorEvent::HistoryAnswered`] names.
    pub fn fetch_older_messages(
        &mut self,
        thread_key: i64,
        before_ms: i64,
        before_id: &str,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        if before_ms <= 0 || before_id.is_empty() {
            return Err(RequestError::InvalidField("reference_message_id").into());
        }
        let task = FetchMessages::before(
            thread_key,
            before_ms,
            before_id.to_owned(),
            self.sync_cursor(PLAIN),
        );
        self.open_task(&task, PendingKind::History)
    }

    /// Ask for the chats last active before the end of a loaded thread range.
    pub fn fetch_older_threads(
        &mut self,
        sync_group: i64,
        parent_thread_key: i64,
        before_thread_key: i64,
        before_ms: i64,
    ) -> Result<i64, ConnectorError> {
        let task = FetchThreads {
            is_after: false,
            parent_thread_key,
            reference_thread_key: before_thread_key,
            reference_activity_timestamp: before_ms,
            additional_pages_to_fetch: 0,
            cursor: Some(self.sync_cursor(sync_group)),
            sync_group,
        };
        self.open_task(&task, PendingKind::History)
    }
}

/// `None` means the answer could not be read.
pub(super) fn answered(task_id: i64, records: Option<&[Record]>) -> ConnectorEvent {
    ConnectorEvent::HistoryAnswered {
        task_id,
        accepted: records.is_some_and(|records| !super::people::failed(task_id, records)),
    }
}
