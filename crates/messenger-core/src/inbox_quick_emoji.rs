//! Optional per-conversation emoji from thread metadata. These server values
//! never override the viewer's device preference. Android validates against
//! the local picker before offering a choice.
use super::{
    InboxStore, MAX_EMOJI_BYTES, MAX_THEME_ROWS, MAX_THEME_UPDATES, StorageError, error,
    read_progress, state, valid_id,
};
use rusqlite::{Transaction, TransactionBehavior, params};

pub(super) const DDL: &str = "CREATE TABLE inbox_quick_emoji(thread_id TEXT PRIMARY KEY,symbol TEXT NOT NULL CHECK(length(symbol)>0)) STRICT";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !state::exact(tx, "inbox_quick_emoji", DDL)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

pub fn valid_quick_emoji(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_EMOJI_BYTES
        && !value.is_ascii()
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c.is_ascii_alphabetic())
}

impl InboxStore {
    pub fn apply_quick_emoji(
        &mut self,
        account: &str,
        updates: &[(String, Option<String>)],
    ) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_THEME_UPDATES {
            return Err(error("input_invalid", "Too many chat emoji updates"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !state::exact(&tx, "inbox_quick_emoji", DDL)? {
            return Err(error("schema_unsupported", "Chat emoji unavailable"));
        }
        let mut count: i64 =
            tx.query_row("SELECT count(*) FROM inbox_quick_emoji", [], |r| r.get(0))?;
        let mut changed = 0;
        for (thread, emoji) in updates {
            valid_id(thread)?;
            let Some(value) = emoji else {
                let removed =
                    tx.execute("DELETE FROM inbox_quick_emoji WHERE thread_id=?1", [thread])?;
                count -= removed as i64;
                changed += removed;
                continue;
            };
            if !valid_quick_emoji(value) {
                return Err(error("input_invalid", "Invalid chat emoji"));
            }
            let inserted = if count < MAX_THEME_ROWS {
                tx.execute(
                    "INSERT OR IGNORE INTO inbox_quick_emoji(thread_id,symbol) VALUES(?1,?2)",
                    params![thread, value],
                )?
            } else {
                0
            };
            count += inserted as i64;
            changed += if inserted != 0 {
                inserted
            } else {
                tx.execute(
                    "UPDATE inbox_quick_emoji SET symbol=?2 WHERE thread_id=?1 AND symbol<>?2",
                    params![thread, value],
                )?
            };
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn stored_quick_emoji(&self, account: &str) -> Result<Vec<(String, String)>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        if !state::exact(&tx, "inbox_quick_emoji", DDL)? {
            return Ok(Vec::new());
        }
        let mut result = Vec::new();
        {
            let mut statement = tx.prepare(
                "SELECT thread_id,symbol FROM inbox_quick_emoji ORDER BY rowid DESC LIMIT ?1",
            )?;
            let mut rows = statement.query([MAX_THEME_ROWS])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                let value: String = row.get(1)?;
                if valid_id(&id).is_ok() && valid_quick_emoji(&value) {
                    result.push((id, value));
                }
            }
        }
        tx.commit()?;
        Ok(result)
    }
}
