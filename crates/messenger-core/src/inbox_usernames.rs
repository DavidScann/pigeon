//! The username a contact's full row gave, to match an `m.me/<username>` link against a chat
//! already on this phone.
//!
//! One additive table beside `inbox_contacts`. A username is kept only as the newest full contact
//! row said it, and is dropped when a newer one gives none. A link never guesses: two contacts
//! with one username, or none, is no answer. Usernames are personal data: nothing here logs or
//! formats one.

use super::{InboxReader, InboxStore, StorageError, directory, error, read_progress, state::exact, threads_schema, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::Path;

const TABLE: &str = "CREATE TABLE inbox_usernames(contact_id TEXT PRIMARY KEY,username TEXT NOT NULL) STRICT";
const INDEX: &str = "CREATE INDEX inbox_usernames_name ON inbox_usernames(username COLLATE NOCASE)";
/// Most contacts with a saved username. A new one past the cap is dropped.
const MAX_USERNAMES: i64 = 200_000;
pub const MAX_USERNAME_BYTES: usize = 64;

/// Letters, digits and periods, with at least one letter: what a link's path may hold.
fn usable(username: &str) -> bool {
    (1..=MAX_USERNAME_BYTES).contains(&username.len())
        && !username.starts_with('.')
        && username.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.')
        && username.bytes().any(|b| b.is_ascii_alphabetic())
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !exact(tx, "inbox_usernames", TABLE)? {
        tx.execute_batch(TABLE)?;
    }
    let index: Option<String> = tx
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='inbox_usernames_name' COLLATE NOCASE",
            [],
            |r| r.get(0),
        )
        .optional()?;
    match index {
        None => tx.execute_batch(INDEX)?,
        Some(sql) if sql == INDEX => {}
        Some(_) => return Err(error("schema_unsupported", "Unsupported inbox database schema")),
    }
    Ok(())
}

fn available(connection: &Connection) -> Result<bool, StorageError> {
    exact(connection, "inbox_usernames", TABLE)
}

impl InboxStore {
    /// What each contact's newest full row said, in order. `None`, or a name no link could
    /// carry, forgets the one saved. Returns how many rows changed.
    pub fn apply_usernames(&mut self, account: &str, updates: &[(String, Option<String>)])
        -> Result<usize, StorageError> {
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
            return Err(error("schema_unsupported", "Inbox usernames are unavailable"));
        }
        let mut count: i64 = tx.query_row("SELECT count(*) FROM inbox_usernames", [], |r| r.get(0))?;
        let mut changed = 0;
        for (contact, username) in updates {
            match username.as_deref().filter(|username| usable(username)) {
                None => {
                    let gone = tx.execute("DELETE FROM inbox_usernames WHERE contact_id=?1", [contact])?;
                    count -= gone as i64;
                    changed += gone;
                }
                Some(username) => {
                    let known: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM inbox_usernames WHERE contact_id=?1)",
                        [contact],
                        |r| r.get(0),
                    )?;
                    if !known && count >= MAX_USERNAMES {
                        continue;
                    }
                    changed += tx.execute(
                        "INSERT INTO inbox_usernames(contact_id,username) VALUES(?1,?2)
                         ON CONFLICT(contact_id) DO UPDATE SET username=?2 WHERE username<>?2",
                        params![contact, username],
                    )?;
                    count += i64::from(!known);
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }
}

impl InboxReader {
    /// The username the newest full row of this contact gave, for the account's own link.
    pub fn username_of(&mut self, path: &Path, account: &str, contact: &str)
        -> Result<Option<String>, StorageError> {
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            valid_id(contact)?;
            if !available(tx)? {
                return Ok(None);
            }
            Ok(tx.query_row("SELECT username FROM inbox_usernames WHERE contact_id=?1", [contact], |r| r.get(0))
                .optional()?)
        })
    }

    /// The saved one-to-one chat with the one contact who has this username, ignoring the case of
    /// its ASCII letters. `None` when no contact or more than one has it, or there is no chat.
    pub fn chat_for_username(&mut self, path: &Path, account: &str, username: &str)
        -> Result<Option<String>, StorageError> {
        self.read_checked(path, account, |tx| chat_for_username(tx, account, username))
    }
}

fn chat_for_username(tx: &Transaction<'_>, account: &str, username: &str) -> Result<Option<String>, StorageError> {
    read_progress(tx, account)?;
    if !usable(username) || !available(tx)? || !directory::available(tx)? || threads_schema(tx)?.is_none() {
        return Ok(None);
    }
    let contacts = tx
        .prepare("SELECT contact_id FROM inbox_usernames WHERE username=?1 COLLATE NOCASE LIMIT 2")?
        .query_map([username], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let [contact] = contacts.as_slice() else {
        return Ok(None);
    };
    // The plain chat carries the person's ID. An encrypted one has its own, and names its two
    // people. With both, the one last used.
    Ok(tx
        .query_row(
            "SELECT t.thread_id FROM inbox_threads t
             WHERE (t.thread_id=?1 AND t.kind IN (1,15))
                OR (t.kind=15 AND t.encrypted=1 AND ?1<>?2
                    AND (SELECT count(*) FROM inbox_participants p WHERE p.thread_id=t.thread_id)=2
                    AND EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=t.thread_id AND p.contact_id=?1)
                    AND EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=t.thread_id AND p.contact_id=?2))
             ORDER BY max(t.last_activity_ms,
                 coalesce((SELECT max(m.timestamp_ms) FROM inbox_messages m WHERE m.thread_id=t.thread_id),0)) DESC,
                 t.thread_id
             LIMIT 1",
            [contact.as_str(), account],
            |r| r.get(0),
        )
        .optional()?)
}

#[cfg(test)]
#[path = "inbox_usernames_tests.rs"]
mod tests;
