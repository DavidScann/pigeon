//! Themes this account has received in chat rows, each with the outgoing bubble colour that came in
//! the same row. A theme chooser offers only these, shown by that colour. Nothing is tied to a chat.
//!
//! One additive table, `inbox_theme_choices`, keyed by theme ID.

use super::{InboxReader, InboxStore, StorageError, error, read_progress, state};
use rusqlite::{Transaction, TransactionBehavior, params};
use std::path::Path;

pub(super) const DDL: &str = "CREATE TABLE inbox_theme_choices(theme_id INTEGER NOT NULL PRIMARY KEY CHECK(theme_id>0),bubble INTEGER NOT NULL CHECK(bubble BETWEEN -2147483648 AND 2147483647 AND bubble<>0)) STRICT";

/// Most themes kept. Later ones are not remembered.
pub const MAX_THEME_CHOICES: i64 = 100;

/// Creates the table when it is absent. Older stores gain it on their next writable open.
pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !state::exact(tx, "inbox_theme_choices", DDL)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// `(theme ID, colour)`, ordered by ID so a chooser lists them the same way each time.
fn choices(tx: &Transaction<'_>) -> Result<Vec<(i64, i32)>, StorageError> {
    if !state::exact(tx, "inbox_theme_choices", DDL)? {
        return Ok(Vec::new());
    }
    let mut statement = tx
        .prepare("SELECT theme_id,bubble FROM inbox_theme_choices ORDER BY theme_id LIMIT ?1")?;
    let rows = statement.query_map([MAX_THEME_CHOICES], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
    })?;
    Ok(rows
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .filter_map(|(id, color)| i32::try_from(color).ok().map(|color| (id, color)))
        .collect())
}

impl InboxStore {
    /// Remember themes with their colour; the latest colour of a theme wins. A zero colour or a
    /// non-positive ID is refused. Returns how many rows were added or changed.
    pub fn apply_theme_choices(
        &mut self,
        account: &str,
        seen: &[(i64, i32)],
    ) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if seen.len() > super::MAX_THEME_UPDATES
            || seen.iter().any(|(id, color)| *id <= 0 || *color == 0)
        {
            return Err(error("input_invalid", "Invalid theme choices"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !state::exact(&tx, "inbox_theme_choices", DDL)? {
            return Err(error("schema_unsupported", "Theme choices are unavailable"));
        }
        let mut count: i64 =
            tx.query_row("SELECT count(*) FROM inbox_theme_choices", [], |r| r.get(0))?;
        let mut changed = 0;
        for (id, color) in seen {
            let updated = tx.execute(
                "UPDATE inbox_theme_choices SET bubble=?2 WHERE theme_id=?1 AND bubble<>?2",
                params![id, color],
            )?;
            changed += updated;
            if updated == 0 && count < MAX_THEME_CHOICES {
                let added = tx.execute(
                    "INSERT OR IGNORE INTO inbox_theme_choices(theme_id,bubble) VALUES(?1,?2)",
                    params![id, color],
                )?;
                count += added as i64;
                changed += added;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn theme_choices(&self, account: &str) -> Result<Vec<(i64, i32)>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        let found = choices(&tx)?;
        tx.commit()?;
        Ok(found)
    }
}

impl InboxReader {
    /// [`InboxStore::theme_choices`] through the reader's integrity watch.
    pub fn theme_choices(
        &mut self,
        path: &Path,
        account: &str,
    ) -> Result<Vec<(i64, i32)>, StorageError> {
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            choices(tx)
        })
    }
}
