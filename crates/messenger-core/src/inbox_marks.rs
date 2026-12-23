//! Chats the owner marked unread on this device.
//!
//! A mark sits beside the server's unread count and never changes it, so a sync neither removes a
//! mark nor brings one back. Nothing about a mark leaves the device.

use super::{InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::collections::HashSet;

pub(super) const DDL: &str = "CREATE TABLE inbox_unread_marks(thread_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// False for a store that has not been migrated: it has no marks.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_unread_marks", DDL)
}

/// Every marked chat, read once for a whole page of the list. Only the owner adds them.
pub(super) fn all(connection: &Connection) -> Result<HashSet<String>, StorageError> {
    if !available(connection)? {
        return Ok(HashSet::new());
    }
    let mut statement = connection.prepare_cached("SELECT thread_id FROM inbox_unread_marks")?;
    let found = statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok(found)
}

impl InboxStore {
    /// Marks one saved chat unread, or removes its mark. True when something changed; a chat
    /// that is not saved is never marked.
    pub fn set_unread_mark(&mut self, account: &str, thread: &str, unread: bool) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Unread marks are unavailable"));
        }
        let changed = if unread {
            tx.execute(
                "INSERT OR IGNORE INTO inbox_unread_marks(thread_id) SELECT ?1
                 WHERE EXISTS(SELECT 1 FROM inbox_threads WHERE thread_id=?1)
                    OR EXISTS(SELECT 1 FROM inbox_messages WHERE thread_id=?1)",
                [thread],
            )?
        } else {
            tx.execute("DELETE FROM inbox_unread_marks WHERE thread_id=?1", [thread])?
        };
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Every chat marked unread on this device.
    pub fn unread_marks(&self, account: &str) -> Result<HashSet<String>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        all(&self.connection)
    }

    /// The newest saved message of a chat, which "Mark as read" reports as seen. None for a chat
    /// without one.
    pub fn newest_message_id(&self, account: &str, thread: &str) -> Result<Option<String>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let mut statement = self.connection.prepare_cached(
            "SELECT id FROM inbox_messages WHERE thread_id=?1 ORDER BY timestamp_ms DESC,id DESC LIMIT 1")?;
        let mut rows = statement.query([thread])?;
        Ok(rows.next()?.map(|row| row.get(0)).transpose()?)
    }
}
