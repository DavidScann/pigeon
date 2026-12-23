//! Joining a group by its invite link on an open connection.
//!
//! **Unverified on a live account.** The request is one task on its own one-off
//! stream, sent at most once and never retried. The rows of its answer go
//! through the ordinary record pipeline, like any other change.

use super::{
    core::{Connector, ConnectorError, ConnectorEvent, PendingKind},
    people::{ChatOutcome, failed},
};
use crate::{
    gateway::join::JoinByLink,
    lightspeed::{Record, TaskSignal, ThreadType},
};

/// The type of a group without end-to-end encryption.
const GROUP: ThreadType = ThreadType(2);

impl Connector {
    /// Join the group a link leads to. Has a server effect. Its answer is a
    /// [`ConnectorEvent::ManageResult`] whose `created` is the one group the
    /// answer's rows name, when they name exactly one.
    pub fn join_group(&mut self, link_hash: &str) -> Result<i64, ConnectorError> {
        self.open_task(&JoinByLink { link_hash }, PendingKind::Join)
    }
}

pub(super) fn answered(task_id: i64, records: Option<&[Record]>) -> ConnectorEvent {
    let mut named = None;
    let outcome = match records {
        None => ChatOutcome::Unanswered,
        Some(records) if failed(task_id, records) => ChatOutcome::Rejected,
        Some(records) => {
            let mut groups: Vec<i64> = records
                .iter()
                .filter_map(|record| match record {
                    Record::Thread(t) if t.thread_key > 0 && t.thread_type == Some(GROUP) => {
                        Some(t.thread_key)
                    }
                    _ => None,
                })
                .collect();
            groups.sort_unstable();
            groups.dedup();
            if let [only] = groups[..] {
                named = Some(only);
            }
            if records.iter().any(|record| {
                matches!(record, Record::Task(TaskSignal::Completed { task_id: id, success })
                    if *id == task_id && *success)
            }) {
                ChatOutcome::Confirmed
            } else {
                ChatOutcome::Answered
            }
        }
    };
    ConnectorEvent::ManageResult {
        task_id,
        outcome,
        created: named,
    }
}
