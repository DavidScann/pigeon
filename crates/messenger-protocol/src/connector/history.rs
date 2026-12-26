//! Older messages of a plain chat and older chats of the list.
//!
//! **Unverified on a live account.** Both requests are read only. Each is one
//! task on its own one-off stream. The answer's rows are ordinary records and
//! may also arrive on a sync stream, so the caller matches them by their range.

use super::core::{Connector, ConnectorError, ConnectorEvent, PendingKind};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use crate::{
    gateway::{
        request::RequestError,
        task::{FetchMessages, FetchThreads},
    },
    lightspeed::Record,
};

/// The sync group of plain chats.
const PLAIN: i64 = 1;

/// About when a plain message was sent, in Unix milliseconds, as its ID says: `mid.$` and 21
/// bytes in URL-safe Base64, the last 57 bits of them the time and 16 others. It is the clock of the
/// sender's device, mostly within seconds of the server's and now and then hours off.
pub fn sent_about(message_id: &str) -> Option<i64> {
    let bytes = URL_SAFE_NO_PAD.decode(message_id.strip_prefix("mid.$")?.get(..28)?).ok()?;
    let tail = u64::from_be_bytes(bytes.get(13..21)?.try_into().ok()?);
    let ms = i64::try_from(tail >> 16 & ((1 << 41) - 1)).ok()?;
    (ms > 0).then_some(ms)
}

impl Connector {
    /// Ask for the messages just before the given one. Returns the task ID that
    /// [`ConnectorEvent::HistoryAnswered`] names.
    pub fn fetch_older_messages(
        &mut self,
        thread_key: i64,
        before_ms: i64,
        before_id: &str,
    ) -> Result<i64, ConnectorError> {
        self.fetch_messages(FetchMessages::before, thread_key, before_ms, before_id)
    }

    /// Ask for the messages that follow the last one of a loaded range. The range of the answer
    /// starts at `after_ms`.
    pub fn fetch_newer_messages(
        &mut self,
        thread_key: i64,
        after_ms: i64,
        after_id: &str,
    ) -> Result<i64, ConnectorError> {
        self.fetch_messages(FetchMessages::after, thread_key, after_ms, after_id)
    }

    fn fetch_messages(
        &mut self,
        way: fn(i64, i64, String, String) -> FetchMessages,
        thread_key: i64,
        ms: i64,
        id: &str,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        if ms <= 0 || id.is_empty() {
            return Err(RequestError::InvalidField("reference_message_id").into());
        }
        let task = way(thread_key, ms, id.to_owned(), self.sync_cursor(PLAIN));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_id_says_about_when_its_message_was_sent() {
        let id = |ms: u64| {
            let mut bytes = vec![0x80; 13];
            bytes.extend((5 << 57 | ms << 16 | 0xabcd).to_be_bytes());
            format!("mid.${}x", URL_SAFE_NO_PAD.encode(bytes))
        };
        assert_eq!(sent_about(&id(1_764_943_857_991)), Some(1_764_943_857_991));
        for other in ["", "mid.$", "mid.$short", "7000000000000000001", &id(0), "mid.$éééééééééééééééééééé"] {
            assert_eq!(sent_about(other), None, "{other}");
        }
    }
}
