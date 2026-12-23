//! Asking the server for a plain chat's photos, files or links.
//!
//! **Unverified on a live account.** The request is read only. Each is one task on its own
//! one-off stream, never retried. Its answer is matched by that stream and request, and only
//! the chat's attachment rows are taken from it: see [`crate::lightspeed::thread_media_page`].

use super::core::{Connector, ConnectorError, ConnectorEvent, PendingKind};
use crate::{
    gateway::{
        media::{FetchAttachments, MediaGroup},
        response::parse_publish_response,
    },
    lightspeed::{self, Record},
};

#[cfg(feature = "shape-recorder")]
use crate::lightspeed::shape;

/// The sync database of plain chats.
const PLAIN: i64 = 1;

impl Connector {
    /// Ask for one page: everything before `before`, the time and message of the oldest
    /// attachment already received, or the newest page. Returns the task ID that
    /// [`ConnectorEvent::MediaFound`] names.
    pub fn fetch_thread_attachments(
        &mut self,
        thread_key: i64,
        group: MediaGroup,
        before: Option<(i64, &str)>,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let cursor = self.sync_cursor(PLAIN);
        let task = FetchAttachments {
            thread_key,
            group,
            before,
            cursor: &cursor,
        };
        self.open_task(&task, PendingKind::Media { thread_key })
    }
}

/// The event for the answer `bytes`. The page is `None` when the answer is for another request,
/// cannot be read or says the task failed.
pub(super) fn found(task_id: i64, request_id: u16, thread_key: i64, bytes: &[u8]) -> ConnectorEvent {
    let page = (|| {
        let envelope = parse_publish_response(bytes).map_err(|e| {
            #[cfg(feature = "shape-recorder")]
            shape::table().unreadable(shape::Source::OlderMedia, shape::Stage::Envelope,
                super::envelope_error_name(&e), bytes.len());
            e
        });
        let envelope = envelope.ok().filter(|e| e.answers(request_id))?;
        let steps = lightspeed::decode_payload(envelope.payload()?, envelope.dependencies()).map_err(|e| {
            #[cfg(feature = "shape-recorder")]
            shape::table().unreadable(shape::Source::OlderMedia, shape::Stage::Payload,
                shape::decode_error_name(&e), bytes.len());
            e
        });
        let steps = steps.ok()?;
        #[cfg(feature = "shape-recorder")]
        shape::table().calls(shape::Source::OlderMedia, &steps.calls);
        // Only the task's own signals are read from the other rows.
        let signals: Vec<Record> = steps
            .calls
            .iter()
            .filter_map(|call| Record::from_call(call).ok())
            .filter(|record| matches!(record, Record::Task(_)))
            .collect();
        (!super::people::failed(task_id, &signals))
            .then(|| lightspeed::thread_media_page(&steps.calls, thread_key))
    })();
    ConnectorEvent::MediaFound { task_id, page }
}
