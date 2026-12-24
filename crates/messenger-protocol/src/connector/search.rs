//! Searching one unencrypted chat, or all of them, on the server.
//!
//! The request is read only. Each is one
//! task on its own one-off stream, never retried. The answer is matched by that
//! stream, and its rows are also checked against the query and chat.

use super::core::{Connector, ConnectorError, ConnectorEvent, PendingKind};
use crate::{
    gateway::search::SearchMessages,
    lightspeed::{self, Record},
};
use zeroize::Zeroizing;

impl Connector {
    /// Ask for one page of matches. Returns the task ID that
    /// [`ConnectorEvent::MessagesFound`] names.
    pub fn search_messages(
        &mut self,
        thread_key: Option<i64>,
        query: &str,
        cursor: Option<&str>,
    ) -> Result<i64, ConnectorError> {
        if let Some(key) = thread_key {
            self.check_plain(key)?;
        }
        self.open_task(
            &SearchMessages {
                query,
                thread_key,
                cursor,
            },
            PendingKind::MessageSearch {
                thread_key,
                query: Zeroizing::new(query.to_owned()),
            },
        )
    }
}

/// `records` is `None` when the answer could not be read.
pub(super) fn found(
    task_id: i64,
    thread_key: Option<i64>,
    query: &str,
    records: Option<&[Record]>,
) -> ConnectorEvent {
    let page = records
        .filter(|records| !super::people::failed(task_id, records))
        .map(|records| lightspeed::message_search_page(records, query, thread_key));
    ConnectorEvent::MessagesFound { task_id, page }
}
