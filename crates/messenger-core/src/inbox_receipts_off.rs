//! Chats whose read receipts the owner turned off on this device.
//!
//! A row only ever takes something away: it stops this device from telling anyone that the
//! chat was read. It is checked where a receipt leaves, on the plain and the encrypted route,
//! and it outlives a deleted chat, so a chat that returns stays as the person left it.

use super::{InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior};

pub(super) const DDL: &str = "CREATE TABLE inbox_receipts_off(thread_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// False for a store that has not been migrated: nobody turned anything off in it.
fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_receipts_off", DDL)
}

impl InboxStore {
    /// Turns one chat's read receipts off, or back to the account's setting. True when it changed.
    pub fn set_receipts_off(&mut self, account: &str, thread: &str, off: bool) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Receipt choices are unavailable"));
        }
        let changed = if off {
            tx.execute("INSERT OR IGNORE INTO inbox_receipts_off(thread_id) VALUES(?1)", [thread])?
        } else {
            tx.execute("DELETE FROM inbox_receipts_off WHERE thread_id=?1", [thread])?
        };
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Whether this chat's read receipts are off. An error says nothing is known, so a caller
    /// about to send a receipt must not send it.
    pub fn receipts_off(&self, account: &str, thread: &str) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        if !available(&self.connection)? {
            return Ok(false);
        }
        Ok(self.connection
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_receipts_off WHERE thread_id=?1)")?
            .query_row([thread], |row| row.get(0))?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_stays_off_until_turned_on_and_a_foreign_table_answers_nothing() {
        let dir = std::env::temp_dir().join(format!("messengpui-receipts-off-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "7").unwrap();
        assert!(!store.receipts_off("7", "11").unwrap(), "on by default");
        assert!(store.set_receipts_off("7", "11", true).unwrap());
        assert!(!store.set_receipts_off("7", "11", true).unwrap(), "nothing new");
        assert!(store.receipts_off("7", "11").unwrap() && !store.receipts_off("7", "13").unwrap());
        assert!(store.receipts_off("8", "11").is_err() && store.set_receipts_off("8", "11", false).is_err());
        drop(store);
        let mut store = InboxStore::open(&path, "7").unwrap();
        assert!(store.receipts_off("7", "11").unwrap(), "it survives a restart");
        assert!(store.set_receipts_off("7", "11", false).unwrap() && !store.receipts_off("7", "11").unwrap());
        let db = Connection::open(&path).unwrap();
        db.execute_batch("DROP TABLE inbox_receipts_off").unwrap();
        assert!(!store.receipts_off("7", "11").unwrap(), "an inbox from before has none off");
        db.execute_batch("CREATE TABLE inbox_receipts_off(thread_id TEXT)").unwrap();
        assert!(store.receipts_off("7", "11").is_err(), "an unknown table is not read as on");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
