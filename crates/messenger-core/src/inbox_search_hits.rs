//! What this device knows about messages a server search named.
//!
//! Read only. A snippet from the server is never stored: it is not the message.

use super::{InboxStore, StorageError, error, read_progress, removals, valid_id, withdrawals};
use rusqlite::params;

/// The most messages looked up in one call.
pub const MAX_SEARCH_HITS: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchHit {
    /// The message is stored here, so a conversation can open at it.
    Saved,
    /// Nothing is stored for it.
    Unsaved,
    /// It was unsent, removed or cleared here. Its snippet must not be shown.
    Gone,
}

impl InboxStore {
    /// One answer for each `(message ID, timestamp)` of one chat, in order. An
    /// ID that cannot be a stored message answers [`SearchHit::Unsaved`].
    pub fn search_hits(
        &mut self,
        account: &str,
        thread: &str,
        messages: &[(&str, i64)],
    ) -> Result<Vec<SearchHit>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if messages.len() > MAX_SEARCH_HITS {
            return Err(error("input_invalid", "Too many search matches"));
        }
        valid_id(thread)?;
        let tx = self.connection.transaction()?;
        read_progress(&tx, account)?;
        withdrawals::check(&tx)?;
        let mut answers = Vec::with_capacity(messages.len());
        for &(id, timestamp_ms) in messages {
            if valid_id(id).is_err() {
                answers.push(SearchHit::Unsaved);
                continue;
            }
            let gone = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox_message_state WHERE message_id=?1 AND unsent=1)",
                [id],
                |r| r.get::<_, bool>(0),
            )? || removals::removed_here(&tx, id)?
                || tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM inbox_plain_withdrawals WHERE thread_id=?1 AND message_id=?2)",
                        [thread, id],
                        |r| r.get::<_, bool>(0),
                    )?
                || removals::stale(&tx, thread, timestamp_ms)?
                || super::sealed::cleared(&tx, thread, id, timestamp_ms)?;
            let saved = !gone
                && tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM inbox_messages WHERE thread_id=?1 AND id=?2)",
                    params![thread, id],
                    |r| r.get::<_, bool>(0),
                )?;
            answers.push(match (gone, saved) {
                (true, _) => SearchHit::Gone,
                (false, true) => SearchHit::Saved,
                (false, false) => SearchHit::Unsaved,
            });
        }
        Ok(answers)
    }
}

#[cfg(test)]
#[path = "inbox_search_hits_tests.rs"]
mod tests;
