//! The first name Messenger gives for a contact, for the line of the chat list that says who wrote.
//!
//! One additive table beside `inbox_contacts`. Never cut from the full name: which word is the first
//! name differs between languages. A name is personal data: nothing here logs or formats one.

use super::{InboxStore, StorageError, error, read_progress, state::exact, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

const TABLE: &str = "CREATE TABLE inbox_first_names(contact_id TEXT PRIMARY KEY,name TEXT NOT NULL) STRICT";
/// Most contacts with a saved first name. A new one past the cap is dropped.
const MAX_FIRST_NAMES: i64 = 200_000;

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !exact(tx, "inbox_first_names", TABLE)? {
        tx.execute_batch(TABLE)?;
    }
    Ok(())
}

pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    exact(connection, "inbox_first_names", TABLE)
}

/// `full`, or `first` where that is part of it. A first name that is not, as after a change of name, is not used.
pub(super) fn shorter(full: String, first: Option<String>) -> String {
    let Some(first) = first else { return full };
    let words: Vec<&str> = full.split_whitespace().collect();
    let part: Vec<&str> = first.split_whitespace().collect();
    if !part.is_empty() && words.windows(part.len()).any(|run| run == part) { part.join(" ") } else { full }
}

impl InboxStore {
    /// What a line about a person calls them in one chat: their nickname there, else their first name, else the whole.
    pub(super) fn short_name_in_thread(connection: &Connection, thread: &str, contact: &str)
        -> Result<Option<String>, StorageError> {
        if let Some(name) = super::nicknames::of(connection, thread, contact)? { return Ok(Some(name)); }
        let Some(full) = Self::name_in_thread(connection, thread, contact)? else { return Ok(None) };
        if !available(connection)? { return Ok(Some(full)); }
        let first = connection.prepare_cached("SELECT name FROM inbox_first_names WHERE contact_id=?1")?
            .query_row([contact], |r| r.get(0)).optional()?;
        Ok(Some(shorter(full, first)))
    }

    pub fn has_first_name(&self, contact: &str) -> Result<bool, StorageError> {
        Ok(available(&self.connection)? && self.connection
            .prepare_cached("SELECT 1 FROM inbox_first_names WHERE contact_id=?1")?.exists([contact])?)
    }

    /// Who the list names by first name, where none is saved: the last writers in the newest groups, and in chats of
    /// two whose newest message has no words. The newest first.
    pub fn writers_without_first_name(&self, account: &str) -> Result<Vec<String>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if !available(&self.connection)? {
            return Ok(Vec::new());
        }
        let mut query = self.connection.prepare_cached(
            "SELECT m.sender_id FROM (SELECT thread_id,kind FROM inbox_threads
                ORDER BY last_activity_ms DESC LIMIT 100) t
             JOIN inbox_messages m ON m.id=(SELECT id FROM inbox_messages WHERE thread_id=t.thread_id
                ORDER BY timestamp_ms DESC,id DESC LIMIT 1)
             WHERE m.sender_id<>?1 AND (t.kind IN (2,16) OR m.body='') AND NOT EXISTS(SELECT 1 FROM inbox_first_names f WHERE f.contact_id=m.sender_id)
             GROUP BY m.sender_id ORDER BY max(m.timestamp_ms) DESC")?;
        Ok(query.query_map([account], |r| r.get(0))?.collect::<Result<_, _>>()?)
    }

    /// What contact rows said, in order. Returns how many rows changed.
    pub fn apply_first_names(&mut self, account: &str, updates: &[(String, String)]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > super::MAX_DIRECTORY_UPDATES {
            return Err(error("input_invalid", "Too many inbox contact updates"));
        }
        for (contact, _) in updates {
            valid_id(contact)?;
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox first names are unavailable"));
        }
        let mut count: i64 = tx.query_row("SELECT count(*) FROM inbox_first_names", [], |r| r.get(0))?;
        let mut changed = 0;
        for (contact, name) in updates {
            let name = name.trim();
            if name.is_empty() || name.len() > super::MAX_NAME_BYTES {
                continue;
            }
            let known: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox_first_names WHERE contact_id=?1)", [contact], |r| r.get(0))?;
            if !known && count >= MAX_FIRST_NAMES {
                continue;
            }
            changed += tx.execute(
                "INSERT INTO inbox_first_names(contact_id,name) VALUES(?1,?2)
                 ON CONFLICT(contact_id) DO UPDATE SET name=?2 WHERE name<>?2",
                params![contact, name],
            )?;
            count += i64::from(!known);
        }
        tx.commit()?;
        Ok(changed)
    }
}

#[cfg(test)]
#[path = "inbox_first_names_tests.rs"]
mod tests;
