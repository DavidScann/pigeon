//! Creating a poll and voting on an open connection. **Unverified on a live account.** Each
//! request is one task on its own one-off stream, sent at most once and never retried; its
//! answer is a [`super::core::ConnectorEvent::ManageResult`].

use super::core::{Connector, ConnectorError, PendingKind};
use crate::gateway::polls::{CreatePoll, VotePoll};

impl Connector {
    /// Create a poll in a group. Has a server effect. The caller checks that the thread is a
    /// group the account is in; this refuses encrypted threads it knows.
    pub fn create_poll(
        &mut self,
        thread_key: i64,
        question: &str,
        options: &[String],
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = CreatePoll { thread_key, question, options };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Replace the account's votes on a poll. Has a server effect.
    pub fn vote_poll(
        &mut self,
        thread_key: i64,
        poll_id: i64,
        selected: &[i64],
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let task = VotePoll { thread_key, poll_id, selected, added: &[] };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }

    /// Add one option to a poll. `selected` is the account's current selection, which the
    /// request replaces, so that the vote stays as it was. Has a server effect.
    pub fn add_poll_option(
        &mut self,
        thread_key: i64,
        poll_id: i64,
        selected: &[i64],
        option: &str,
    ) -> Result<i64, ConnectorError> {
        self.check_plain(thread_key)?;
        let added = [option.to_owned()];
        let task = VotePoll { thread_key, poll_id, selected, added: &added };
        self.open_task(&task, PendingKind::Manage { thread_key })
    }
}
