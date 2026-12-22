//! Per-chat nicknames for the web inbox.
//!
//! One additive table, `inbox_nicknames`, sits beside `inbox_participants`: what a person is
//! called in one chat. Where a row exists it is that person's name there: on their messages, on
//! a one-to-one chat's title, in notifications, "Seen by" and the member list. Removing the row
//! brings the contact name back. Rows change through [`ParticipantChange::Nickname`], in order
//! with the participant rows that carry them. Names are personal data: nothing here logs or
//! formats one outside a returned value.
//!
//! [`ParticipantChange::Nickname`]: super::ParticipantChange::Nickname

use super::{MAX_NAME_BYTES, StorageError, state};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

pub(super) const DDL: &str = "CREATE TABLE inbox_nicknames(thread_id TEXT NOT NULL,contact_id TEXT NOT NULL,name TEXT NOT NULL CHECK(length(name)>0),PRIMARY KEY(thread_id,contact_id)) STRICT, WITHOUT ROWID";

/// Most rows kept. A nickname past the cap is dropped, never an error.
const MAX_ROWS: i64 = 100_000;

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// False for a store that has not been migrated: it shows contact names.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_nicknames", DDL)
}

/// A blank name, one too long or one with control characters is no nickname. It clears the old
/// one and never fails the batch it arrived in.
fn usable(name: Option<&str>) -> Option<&str> {
    name.filter(|name| {
        !name.trim().is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control)
    })
}

/// Set or clear one nickname. Returns how many rows changed.
pub(super) fn apply(
    tx: &Transaction<'_>,
    thread: &str,
    contact: &str,
    name: Option<&str>,
) -> Result<usize, StorageError> {
    let Some(name) = usable(name) else {
        return Ok(tx
            .prepare_cached("DELETE FROM inbox_nicknames WHERE thread_id=?1 AND contact_id=?2")?
            .execute([thread, contact])?);
    };
    let updated = tx
        .prepare_cached(
            "UPDATE inbox_nicknames SET name=?3 WHERE thread_id=?1 AND contact_id=?2 AND name<>?3",
        )?
        .execute(params![thread, contact, name])?;
    if updated > 0 {
        return Ok(updated);
    }
    let count: i64 = tx.query_row("SELECT count(*) FROM inbox_nicknames", [], |r| r.get(0))?;
    if count >= MAX_ROWS {
        return Ok(0);
    }
    Ok(tx
        .prepare_cached(
            "INSERT OR IGNORE INTO inbox_nicknames(thread_id,contact_id,name) VALUES(?1,?2,?3)",
        )?
        .execute(params![thread, contact, name])?)
}

/// The nickname of one person in one chat.
pub(super) fn of(
    connection: &Connection,
    thread: &str,
    contact: &str,
) -> Result<Option<String>, StorageError> {
    if !available(connection)? {
        return Ok(None);
    }
    Ok(connection
        .prepare_cached("SELECT name FROM inbox_nicknames WHERE thread_id=?1 AND contact_id=?2")?
        .query_row([thread, contact], |r| r.get::<_, String>(0))
        .optional()?
        .filter(|name| usable(Some(name)).is_some()))
}

/// The nickname that titles a one-to-one chat: the other person's.
pub(super) fn of_peer(
    connection: &Connection,
    account: &str,
    thread: &str,
) -> Result<Option<String>, StorageError> {
    if !available(connection)? {
        return Ok(None);
    }
    Ok(connection
        .prepare_cached(
            "SELECT name FROM inbox_nicknames WHERE thread_id=?1 AND contact_id<>?2
             ORDER BY contact_id LIMIT 1",
        )?
        .query_row([thread, account], |r| r.get::<_, String>(0))
        .optional()?
        .filter(|name| usable(Some(name)).is_some()))
}
