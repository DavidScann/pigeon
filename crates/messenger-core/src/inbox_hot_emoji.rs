//! The size of a quick reaction that its sender held to send larger.
//!
//! One additive table, `inbox_hot_emoji`, sits beside `inbox_messages`: the size 1 to 3 that a
//! received plain-chat message asked for. It only decorates the message, so saving one never
//! changes message order, unread state or paging. An inbox made before the table gains it the next
//! time a writer opens it, with every message kept; readers of an inbox that has not been
//! migrated simply see messages of the ordinary size. A message that is edited, unsent or removed
//! loses its row, and the row is only kept for a short text of an unedited message of a chat
//! without end-to-end encryption.

use super::{InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::collections::HashMap;

pub(super) const DDL: &str = "CREATE TABLE inbox_hot_emoji(message_id TEXT PRIMARY KEY,size INTEGER NOT NULL CHECK(size BETWEEN 1 AND 3)) STRICT";

/// The largest size a quick reaction is held to.
pub const MAX_HOT_EMOJI_SIZE: u8 = 3;
/// Longest text, in bytes, that keeps a size. The same bound the sender applies.
pub const MAX_HOT_EMOJI_BYTES: usize = 64;
/// Most messages one [`InboxStore::store_hot_emoji`] call accepts.
pub const MAX_HOT_EMOJI_UPDATES: usize = 1_000;
/// Most rows kept. The oldest make room; their messages keep their text.
const MAX_ROWS: i64 = 100_000;

/// A received message that was sent larger.
#[derive(Clone, PartialEq, Eq)]
pub struct HotEmoji {
    pub thread_id: String,
    pub message_id: String,
    /// 1 to [`MAX_HOT_EMOJI_SIZE`].
    pub size: u8,
}

impl std::fmt::Debug for HotEmoji {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HotEmoji").field("size", &self.size).finish_non_exhaustive()
    }
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_hot_emoji", DDL)
}

/// Forget the size of a message that is going away or no longer says what it did.
pub(super) fn forget(tx: &Transaction<'_>, message_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.prepare_cached("DELETE FROM inbox_hot_emoji WHERE message_id=?1")?.execute([message_id])?;
    }
    Ok(())
}

/// Forget the sizes of a whole chat. Runs before its messages are deleted.
pub(super) fn forget_thread(tx: &Transaction<'_>, thread_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.execute(
            "DELETE FROM inbox_hot_emoji WHERE message_id IN (SELECT id FROM inbox_messages WHERE thread_id=?1)",
            [thread_id],
        )?;
    }
    Ok(())
}

/// Add each listed message's size to its details, in one lookup.
pub(super) fn fill(
    connection: &Connection,
    ids: &[String],
    found: &mut HashMap<String, super::MessageDetail>,
) -> Result<(), StorageError> {
    if ids.is_empty() || !available(connection)? {
        return Ok(());
    }
    let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
    let mut query = connection.prepare(&format!(
        "SELECT h.message_id,h.size FROM inbox_hot_emoji h LEFT JOIN inbox_message_state s ON s.message_id=h.message_id
         WHERE h.message_id IN ({placeholders}) AND coalesce(s.unsent,0)=0 AND s.edited_at_ms IS NULL"
    ))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        let size: i64 = row.get(1)?;
        if let Ok(size @ 1..=MAX_HOT_EMOJI_SIZE) = u8::try_from(size) {
            found.entry(row.get(0)?).or_default().hot_emoji_size = Some(size);
        }
    }
    Ok(())
}

impl InboxStore {
    /// Save the sizes of messages already stored. A message that is not stored in that chat, is in
    /// a chat with end-to-end encryption, is edited or unsent, or has text that is empty or longer
    /// than [`MAX_HOT_EMOJI_BYTES`] is skipped. Returns how many rows were added or changed.
    pub fn store_hot_emoji(&mut self, account: &str, items: &[HotEmoji]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if items.len() > MAX_HOT_EMOJI_UPDATES {
            return Err(error("input_invalid", "Too many held emoji"));
        }
        for item in items {
            valid_id(&item.thread_id)?;
            valid_id(&item.message_id)?;
            if !(1..=MAX_HOT_EMOJI_SIZE).contains(&item.size) {
                return Err(error("input_invalid", "Invalid held emoji size"));
            }
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? || super::threads_schema(&tx)?.is_none() {
            return Err(error("schema_unsupported", "Inbox held emoji unavailable"));
        }
        let mut changed = 0;
        {
            let mut put = tx.prepare(
                "INSERT INTO inbox_hot_emoji(message_id,size)
                 SELECT m.id,?3 FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
                 LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2 AND t.encrypted=0 AND coalesce(s.unsent,0)=0
                   AND s.edited_at_ms IS NULL AND length(CAST(m.body AS BLOB)) BETWEEN 1 AND ?4
                 ON CONFLICT(message_id) DO UPDATE SET size=excluded.size WHERE size<>excluded.size",
            )?;
            for item in items {
                changed += put.execute(rusqlite::params![
                    item.message_id,
                    item.thread_id,
                    item.size,
                    MAX_HOT_EMOJI_BYTES as i64
                ])?;
            }
        }
        tx.execute(
            "DELETE FROM inbox_hot_emoji WHERE rowid IN (SELECT rowid FROM inbox_hot_emoji ORDER BY rowid
             LIMIT max(0,(SELECT count(*) FROM inbox_hot_emoji)-?1))",
            [MAX_ROWS],
        )?;
        tx.commit()?;
        Ok(changed)
    }
}
