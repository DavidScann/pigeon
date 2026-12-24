//! Chat management on an open connection: rename, members, quick emoji, group
//! photo, theme, delete, mute, new groups, pinned messages, accepting a message request and
//! blocking or restricting a person.
//!
//! **Unverified on a live account.** Each request is one task on its own
//! one-off stream, sent at most once and never retried. The queues and labels
//! are listed in [`crate::gateway::manage`].

use super::{
    core::{Connector, ConnectorError, ConnectorEvent, PendingKind},
    people::{ChatOutcome, failed},
};
use crate::{
    gateway::{
        ids::new_uuid_v4,
        manage::{
            AcceptMessageRequest, AddParticipants, CreateGroup, DeleteThread, MuteThread, PinMessage,
            RemoveMessage, RemoveParticipant, RenameThread, SetNickname, SetQuickEmoji,
            SetThreadImage, SetThreadTheme, SetUserBlock, SetUserRestriction,
        },
    },
    lightspeed::{Record, TaskSignal, Value},
};

/// The procedure that maps a new group's temporary key to its real one.
const REPLACE_OPTIMISTIC_THREAD: &str = "replaceOptimisticThread";

impl Connector {
    /// Rename a group. Has a server effect. The caller checks that the thread
    /// is a group the account is in and says whether its saved chat is encrypted;
    /// without that, this refuses encrypted threads it knows.
    pub fn rename_thread(
        &mut self,
        thread_key: i64,
        name: &str,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        self.open_task(
            &RenameThread { thread_key, name },
            PendingKind::Manage { thread_key },
        )
    }

    /// Set or clear (empty) one person's nickname in a chat. Has a server effect.
    pub fn set_nickname(
        &mut self,
        thread_key: i64,
        contact_id: i64,
        nickname: &str,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        let task = SetNickname {
            thread_key,
            contact_id,
            nickname,
            encrypted,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Set the chat's quick emoji for everyone. Has a server effect.
    pub fn set_quick_emoji(
        &mut self,
        thread_key: i64,
        emoji: &str,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        let task = SetQuickEmoji { thread_key, emoji, encrypted };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Set a group's photo to an uploaded image. Has a server effect. The caller
    /// checks the thread as for [`Self::rename_thread`]. The image is an ordinary
    /// upload, also for an encrypted group.
    pub fn set_thread_image(
        &mut self,
        thread_key: i64,
        image_id: i64,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        let task = SetThreadImage {
            thread_key,
            image_id,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Set the chat's theme for everyone. Has a server effect.
    pub fn set_thread_theme(
        &mut self,
        thread_key: i64,
        theme_id: i64,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_chat(thread_key, encrypted)?;
        let task = SetThreadTheme {
            thread_key,
            theme_id,
            encrypted,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    pub fn add_participants(
        &mut self,
        thread_key: i64,
        contact_ids: &[i64],
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = AddParticipants {
            thread_key,
            contact_ids,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Remove a member, or leave when `contact_id` is the account.
    pub fn remove_participant(
        &mut self,
        thread_key: i64,
        contact_id: i64,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = RemoveParticipant {
            thread_key,
            contact_id,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Delete the account's copy of a chat. It does not leave a group.
    pub fn delete_thread(&mut self, thread_key: i64) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        self.open_task(
            &DeleteThread { thread_key },
            PendingKind::Manage { thread_key },
        )
    }

    /// Remove one message from this account's copy of a plain chat. Has a server
    /// effect. The caller checks that the stored message belongs to this thread;
    /// this refuses encrypted threads it knows. The answer is
    /// [`ConnectorEvent::RemovalResult`], and the server's own row for the removal
    /// arrives as [`crate::lightspeed::Record::MessageDeleted`].
    pub fn remove_message(
        &mut self,
        thread_key: i64,
        message_id: &str,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = RemoveMessage {
            thread_key,
            message_id,
        };
        self.open_task(&task, PendingKind::Removal)
    }

    /// Pin or unpin one message for everyone in a plain chat. Has a server effect. The caller
    /// checks that the message belongs to the thread; this refuses encrypted threads it knows.
    pub fn pin_message(
        &mut self,
        thread_key: i64,
        message_id: &str,
        pinned: bool,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = PinMessage {
            thread_key,
            message_id,
            pinned,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Set the account-wide mute. See [`crate::gateway::manage::MuteThread`].
    pub fn mute_thread(
        &mut self,
        thread_key: i64,
        expire_time_ms: i64,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = MuteThread {
            thread_key,
            expire_time_ms,
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Accept a message request. Has a server effect. The caller checks that the
    /// thread is held as a request. A thread this connection knows to be
    /// encrypted is accepted as one, whatever the caller says.
    pub fn accept_request(
        &mut self,
        thread_key: i64,
        encrypted: bool,
    ) -> Result<i64, ConnectorError> {
        let task = AcceptMessageRequest {
            thread_key,
            encrypted: encrypted || !self.allows_plain(thread_key),
        };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Block or unblock a person on the account. Has a server effect.
    pub fn set_user_block(&mut self, contact_id: i64, block: bool) -> Result<i64, ConnectorError> {
        let request_id = new_uuid_v4(&mut rand::thread_rng());
        let task = SetUserBlock {
            contact_id,
            block,
            request_id: &request_id,
        };
        self.open_task(&task, PendingKind::Block { contact_id, block })
    }

    /// Restrict or unrestrict a person on the account. Has a server effect.
    pub fn set_user_restriction(&mut self, contact_id: i64, restrict: bool) -> Result<i64, ConnectorError> {
        let request_id = new_uuid_v4(&mut rand::thread_rng());
        let task = SetUserRestriction {
            contact_id,
            restrict,
            request_id: &request_id,
        };
        self.open_task(&task, PendingKind::Restrict)
    }

    /// Create a group with these people. Returns the task ID and the temporary
    /// thread key the server is asked to replace.
    pub fn create_group(&mut self, participants: &[i64]) -> Result<(i64, i64), ConnectorError> {
        let mut next = || self.time_ids.next_now().map_err(|_| ConnectorError::Clock);
        let (thread_id, otid) = (next()?, next()?);
        let task = CreateGroup {
            participants,
            thread_id,
            otid,
        };
        let task_id = self.open_task(
            &task,
            PendingKind::Manage {
                thread_key: thread_id,
            },
        )?;
        Ok((task_id, thread_id))
    }
}

/// The real key of a group created under `temporary`, when the records say.
pub fn replaced_thread(records: &[Record], temporary: i64) -> Option<i64> {
    records.iter().find_map(|record| match record {
        Record::Unhandled { name, args } if name == REPLACE_OPTIMISTIC_THREAD => {
            match (args.first(), args.get(1)) {
                (Some(Value::I64(old)), Some(Value::I64(real)))
                    if *old == temporary && *real > 0 =>
                {
                    Some(*real)
                }
                _ => None,
            }
        }
        _ => None,
    })
}

/// Only a successful status row for this contact and action confirms. A task
/// signal alone does not.
pub(super) fn block_answered(
    task_id: i64,
    contact_id: i64,
    block: bool,
    records: Option<&[Record]>,
) -> ConnectorEvent {
    let outcome = match records {
        None => ChatOutcome::Unanswered,
        Some(records) if failed(task_id, records) => ChatOutcome::Rejected,
        Some(records) => records
            .iter()
            .find_map(|record| match record {
                Record::UserBlockStatus(row)
                    if row.contact_id == contact_id && row.action == i64::from(block) =>
                {
                    Some(if row.success {
                        ChatOutcome::Confirmed
                    } else {
                        ChatOutcome::Rejected
                    })
                }
                _ => None,
            })
            .unwrap_or(ChatOutcome::Answered),
    };
    ConnectorEvent::ManageResult {
        task_id,
        outcome,
        created: None,
    }
}

/// What a restrict or unrestrict request came to. **The one place to change** once a live check
/// shows what Messenger answers: no row that says a restriction is known for this connection, so
/// the task the server says it completed is taken as success.
pub(super) fn restrict_answered(task_id: i64, records: Option<&[Record]>) -> ConnectorEvent {
    let outcome = match records {
        None => ChatOutcome::Unanswered,
        Some(records) if failed(task_id, records) => ChatOutcome::Rejected,
        Some(records) if completed(task_id, records) => ChatOutcome::Confirmed,
        Some(_) => ChatOutcome::Answered,
    };
    ConnectorEvent::ManageResult { task_id, outcome, created: None }
}

/// A completed task or nothing: the removal row is matched by the caller.
pub(super) fn removal_answered(task_id: i64, records: Option<&[Record]>) -> ConnectorEvent {
    let outcome = match records {
        None => ChatOutcome::Unanswered,
        Some(records) if failed(task_id, records) => ChatOutcome::Rejected,
        Some(records) if completed(task_id, records) => ChatOutcome::Confirmed,
        Some(_) => ChatOutcome::Answered,
    };
    ConnectorEvent::RemovalResult { task_id, outcome }
}

fn completed(task: i64, records: &[Record]) -> bool {
    records.iter().any(|record| {
        matches!(record, Record::Task(TaskSignal::Completed { task_id, success })
            if *task_id == task && *success)
    })
}

pub(super) fn answered(
    task_id: i64,
    thread_key: i64,
    records: Option<&[Record]>,
) -> ConnectorEvent {
    let mut real = None;
    let outcome = match records {
        None => ChatOutcome::Unanswered,
        Some(records) if failed(task_id, records) => ChatOutcome::Rejected,
        Some(records) => {
            real = replaced_thread(records, thread_key);
            let done = real.is_some()
                || records.iter().any(|record| {
                    matches!(record, Record::Task(TaskSignal::Completed { task_id: id, success })
                        if *id == task_id && *success)
                });
            let removed = |record: &Record| {
                matches!(record, Record::Task(TaskSignal::Removed { task_id: id }) if *id == task_id)
            };
            if done {
                ChatOutcome::Confirmed
            } else if records.iter().any(removed) {
                ChatOutcome::Dequeued
            } else {
                ChatOutcome::Answered
            }
        }
    };
    ConnectorEvent::ManageResult {
        task_id,
        outcome,
        created: real,
    }
}
