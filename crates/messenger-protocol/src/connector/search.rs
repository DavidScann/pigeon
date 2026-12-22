//! Searching one unencrypted chat on the server.
//!
//! **Unverified on a live account.** The request is read only. Each is one
//! task on its own one-off stream, never retried. The answer is matched by that
//! stream, and its rows are also checked against the query and chat.

use super::core::{Connector, ConnectorError, ConnectorEvent, PendingKind};
use crate::{
    gateway::search::{SearchKind, SearchMessages},
    lightspeed::{self, Record},
};
use zeroize::Zeroizing;

impl Connector {
    /// Ask for one page of matches. Returns the task ID that
    /// [`ConnectorEvent::MessagesFound`] names.
    pub fn search_messages(
        &mut self,
        thread_key: i64,
        kind: SearchKind,
        query: &str,
        cursor: Option<&str>,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(
            &SearchMessages {
                query,
                kind,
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
    thread_key: i64,
    query: &str,
    records: Option<&[Record]>,
) -> ConnectorEvent {
    let page = records
        .filter(|records| !super::people::failed(task_id, records))
        .map(|records| lightspeed::message_search_page(records, query, thread_key));
    ConnectorEvent::MessagesFound { task_id, page }
}
