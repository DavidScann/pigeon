//! Latest outgoing bubble color per thread for the web inbox.
//!
//! One additive table, `inbox_themes`, sits beside `inbox_pictures`. A resumed sync mostly delivers
//! changes, so a color seen in an earlier launch must survive a restart. The value is an Android
//! `int` with alpha 0xFF; the caller decides what counts as a color, the store only keeps it.

use super::{InboxStore, StorageError, error, read_progress, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub(super) const THEMES_TABLE: &str = "CREATE TABLE inbox_themes(thread_id TEXT NOT NULL PRIMARY KEY,bubble INTEGER NOT NULL CHECK(bubble BETWEEN -2147483648 AND 2147483647 AND bubble<>0)) STRICT";

/// Most rows accepted by one call.
pub const MAX_THEME_UPDATES: usize = 1_000;
/// Most rows kept, and most returned by one read.
pub const MAX_THEME_ROWS: i64 = 2_000;

/// `color: None` clears the thread's stored color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeUpdate {
    pub thread_id: String,
    pub color: Option<i32>,
}

fn exact(connection: &Connection) -> Result<bool, StorageError> {
    let schema: Option<String> = connection.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='inbox_themes' COLLATE NOCASE AND type IN ('table','view')",
        [], |r| r.get(0),
    ).optional()?;
    match schema.as_deref() {
        None => Ok(false),
        Some(sql) if sql == THEMES_TABLE => Ok(true),
        Some(_) => Err(error("schema_unsupported", "Unsupported inbox database schema")),
    }
}

/// Creates the table when it is absent. Older stores gain it on their next writable open.
pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !exact(tx)? { tx.execute_batch(THEMES_TABLE)?; }
    Ok(())
}

impl InboxStore {
    /// Apply colors in order: the last update per thread wins. A zero color is refused, because
    /// zero means "none" to the display. Returns how many rows were inserted, changed or removed.
    pub fn apply_themes(&mut self, account: &str, updates: &[ThemeUpdate]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if updates.len() > MAX_THEME_UPDATES { return Err(error("input_invalid", "Too many inbox theme updates")); }
        for update in updates {
            valid_id(&update.thread_id)?;
            if update.color == Some(0) { return Err(error("input_invalid", "Invalid inbox theme color")); }
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !exact(&tx)? { return Err(error("schema_unsupported", "Inbox themes are unavailable")); }
        let mut count: i64 = tx.query_row("SELECT count(*) FROM inbox_themes", [], |r| r.get(0))?;
        let mut changed = 0;
        for update in updates {
            let known: Option<i64> = tx.query_row(
                "SELECT bubble FROM inbox_themes WHERE thread_id=?1", [&update.thread_id], |r| r.get(0)).optional()?;
            match (known, update.color) {
                (None, None) => {}
                (None, Some(_)) if count >= MAX_THEME_ROWS => {}
                (None, Some(color)) => {
                    tx.execute("INSERT INTO inbox_themes(thread_id,bubble) VALUES(?1,?2)", params![update.thread_id, color])?;
                    count += 1;
                    changed += 1;
                }
                (Some(_), None) => {
                    tx.execute("DELETE FROM inbox_themes WHERE thread_id=?1", [&update.thread_id])?;
                    count -= 1;
                    changed += 1;
                }
                (Some(old), Some(color)) if old != i64::from(color) => {
                    tx.execute("UPDATE inbox_themes SET bubble=?2 WHERE thread_id=?1", params![update.thread_id, color])?;
                    changed += 1;
                }
                (Some(_), Some(_)) => {}
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Everything remembered, at most [`MAX_THEME_ROWS`] rows.
    pub fn stored_themes(&self, account: &str) -> Result<Vec<(String, i32)>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        if !exact(&tx)? { return Ok(Vec::new()); }
        let mut statement = tx.prepare("SELECT thread_id,bubble FROM inbox_themes ORDER BY rowid DESC LIMIT ?1")?;
        let rows = statement.query_map([MAX_THEME_ROWS], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        let found = rows.collect::<Result<Vec<_>, _>>()?.into_iter()
            .filter_map(|(id, color)| i32::try_from(color).ok().filter(|c| *c != 0).map(|c| (id, c))).collect();
        drop(statement);
        tx.commit()?;
        Ok(found)
    }
}
