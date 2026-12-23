//! Whether a received photo may be saved to the phone's gallery without a tap. Only reads.
//!
//! It answers yes for one case: a live image someone else sent, in a chat that is not held,
//! dated no earlier than the switch was turned on, with no disappearing deadline of its own and
//! in a chat that has none set. Anything unknown is a no. View-once and camera media are not
//! images here and are never loaded.

use super::{InboxReader, MessageKind, StorageError, chat_facts, expiry, folders, read_progress, state, threads_schema, valid_id};
use rusqlite::{OptionalExtension, Transaction, params};
use std::path::Path;

fn savable(tx: &Transaction<'_>, account: &str, thread: &str, id: &str, since_ms: u64) -> Result<bool, StorageError> {
    valid_id(thread)?;
    valid_id(id)?;
    read_progress(tx, account)?;
    // Without the tables that say what disappears, nothing is known to be safe to keep.
    if !state::available(tx)? || !expiry::available(tx)? || threads_schema(tx)?.is_none() {
        return Ok(false);
    }
    let since = i64::try_from(since_ms).unwrap_or(i64::MAX);
    let found: Option<bool> = tx
        .query_row(
            "SELECT s.kind=?4 AND s.unsent=0 AND m.sender_id<>?3 AND m.timestamp_ms>=?5
              AND NOT EXISTS(SELECT 1 FROM inbox_expiry e WHERE e.message_id=m.id)
              AND NOT EXISTS(SELECT 1 FROM inbox_chat_timers c WHERE c.thread_id=m.thread_id AND c.lifetime_secs>0)
             FROM inbox_messages m JOIN inbox_message_state s ON s.message_id=m.id
             WHERE m.id=?1 AND m.thread_id=?2",
            params![id, thread, account, MessageKind::Image.code(), since],
            |row| row.get(0),
        )
        .optional()?;
    Ok(found == Some(true)
        && !chat_facts::read(tx, thread)?.disappearing
        && folders::read(tx, thread)?.reachable())
}

impl InboxReader {
    /// See the module. A message that is due to disappear is removed before this answers.
    pub fn photo_savable(&mut self, path: &Path, account: &str, thread: &str, id: &str, since_ms: u64)
        -> Result<bool, StorageError> {
        self.read_checked(path, account, |tx| savable(tx, account, thread, id, since_ms))
    }
}
