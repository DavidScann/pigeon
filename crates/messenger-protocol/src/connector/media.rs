//! Asking for a chat's older media, files and links.
//!
//! The answer itself only says that the request was taken. The attachments and how far back they
//! reach follow on the sync stream, as [`crate::lightspeed::Record::Attachment`] and
//! [`crate::lightspeed::AttachmentRange`]. Seen on a live account in December 2026.

use super::core::{Connector, ConnectorError, PendingKind};
use crate::gateway::media::{FetchAttachments, MediaGroup};

const PLAIN: i64 = 1;

impl Connector {
    /// Ask for one page of a chat's attachments sent before `before_ms`, or the newest page.
    /// Returns the task ID that [`super::ConnectorEvent::HistoryAnswered`] names.
    pub fn fetch_thread_attachments(
        &mut self,
        thread_key: i64,
        group: MediaGroup,
        before_ms: Option<i64>,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let cursor = self.sync_cursor(PLAIN);
        let task = FetchAttachments {
            thread_key,
            group,
            before_ms,
            cursor: &cursor,
        };
        self.open_task(&task, PendingKind::History)
    }
}
