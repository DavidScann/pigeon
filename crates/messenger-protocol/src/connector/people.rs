//! Person search and chat creation on an open connection.
//!
//! **Unverified on a live account.** Each request is one task on its own
//! one-off stream, answered at most once and never retried. The answer is
//! matched by that stream, so a late answer to an earlier search can never
//! be read as a newer one.

use super::core::{Connector, ConnectorError, ConnectorEvent, PendingKind};
use crate::{
    gateway::people::{CreateEncryptedThread, CreateThread, SearchPeople},
    lightspeed::{self, Record, TaskSignal},
};
use std::time::{SystemTime, UNIX_EPOCH};

/// The procedure that asks the client to run another task.
const ISSUE_NEW_TASK: &str = "issueNewTask";
const MAX_FOLLOWUPS: usize = 8;

/// How the server answered one create-chat request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatOutcome {
    /// The task completed, or the chat's row came back.
    Confirmed,
    /// The server took the task off the queue and reported no failure, nor said it succeeded. Only
    /// for a chat management task.
    Dequeued,
    /// A readable answer that reports neither success nor failure.
    Answered,
    /// The server said the task failed.
    Rejected,
    /// No readable answer. Whether anything happened is unknown.
    Unanswered,
}

impl Connector {
    /// Search for people. Read only. Returns the task ID that
    /// [`ConnectorEvent::PeopleFound`] names.
    pub fn search_people(&mut self, query: &str) -> Result<i64, ConnectorError> {
        let task = SearchPeople {
            query,
            timestamp_ms: now_millis()?,
        };
        self.open_task(&task, PendingKind::Search)
    }

    /// Ask for the one-to-one chat with a person (label 209). Has a server effect.
    pub fn create_thread(&mut self, user_id: i64) -> Result<i64, ConnectorError> {
        self.open_task(&CreateThread { user_id }, PendingKind::Chat { user_id })
    }

    /// Ask for the encrypted one-to-one chat with a person (label 388). Has a
    /// server effect.
    pub fn create_encrypted_thread(&mut self, user_id: i64) -> Result<i64, ConnectorError> {
        let offline_thread_key = self
            .time_ids
            .next_now()
            .map_err(|_| ConnectorError::Clock)?;
        let task = CreateEncryptedThread {
            user_id,
            offline_thread_key,
            bump_timestamp_ms: now_millis()?,
        };
        self.open_task(&task, PendingKind::Chat { user_id })
    }
}

fn now_millis() -> Result<i64, ConnectorError> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|elapsed| i64::try_from(elapsed.as_millis()).ok())
        .ok_or(ConnectorError::Clock)
}

pub(super) fn found(task_id: i64, records: Option<&[Record]>) -> ConnectorEvent {
    let people = records
        .filter(|records| !failed(task_id, records))
        .map(lightspeed::people);
    ConnectorEvent::PeopleFound { task_id, people }
}

pub(super) fn answered(task_id: i64, user_id: i64, records: Option<&[Record]>) -> ConnectorEvent {
    let mut followups = Vec::new();
    let outcome = match records {
        None => ChatOutcome::Unanswered,
        Some(records) if failed(task_id, records) => ChatOutcome::Rejected,
        Some(records) => {
            for record in records {
                if let Record::Unhandled { name, args } = record
                    && name == ISSUE_NEW_TASK
                    && followups.len() < MAX_FOLLOWUPS
                    && let Some(label) = args.get(1).and_then(lightspeed::Value::as_i64)
                {
                    followups.push(label);
                }
            }
            let done = records.iter().any(|record| match record {
                Record::Task(TaskSignal::Completed {
                    task_id: id,
                    success,
                }) => *id == task_id && *success,
                Record::Thread(thread) => thread.thread_key == user_id,
                Record::ThreadVerified(thread) => thread.thread_key == user_id,
                _ => false,
            });
            if done {
                ChatOutcome::Confirmed
            } else {
                ChatOutcome::Answered
            }
        }
    };
    ConnectorEvent::ChatRequest {
        task_id,
        outcome,
        followups,
    }
}

pub(super) fn failed(task: i64, records: &[Record]) -> bool {
    records.iter().any(|record| match record {
        Record::Task(TaskSignal::Completed { task_id, success }) => *task_id == task && !success,
        Record::Task(TaskSignal::Failed(f)) => f.task_id == task,
        Record::Task(TaskSignal::Error(e)) => e.task_id == task,
        _ => false,
    })
}
