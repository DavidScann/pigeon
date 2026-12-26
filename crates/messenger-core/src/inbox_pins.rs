//! Pinned messages, as the server's rows say. An unencrypted chat's pin names a plain message ID;
//! an encrypted chat's names the encrypted message's offline threading ID, and only such a pin is
//! kept or listed there.
//!
//! One additive table. A pin names a message and nothing more: the sender and the words are read
//! from the saved message when the list is shown, and a message that is not saved here stays on
//! the list without them. A pin goes with its message, when that is unsent, removed for the
//! account or expires, and with its chat.

use super::{
    InboxReader, InboxStore, MessageKind, StorageError, error, expiry, read_progress, read_thread,
    removals, state, valid_id,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;

pub(super) const DDL: &str = "CREATE TABLE inbox_pins(thread_id TEXT NOT NULL,message_id TEXT NOT NULL,pinned_at INTEGER NOT NULL CHECK(pinned_at>=0),PRIMARY KEY(thread_id,message_id)) STRICT, WITHOUT ROWID";

/// Most pins kept and listed for one chat. A local cap, not the server's limit.
pub const MAX_PINS_PER_CHAT: usize = 100;
/// Most rows accepted by one call. No decoded response holds more.
pub const MAX_PIN_UPDATES: usize = 100_000;
/// Most pins kept in all. One past a cap is dropped, never an error.
const MAX_PIN_ROWS: i64 = 10_000;

/// One change to a chat's pins, applied in the order given.
#[derive(Clone, PartialEq, Eq)]
pub enum PinUpdate {
    /// `pinned_at` only orders the list.
    Set { thread_id: String, message_id: String, pinned_at: i64 },
    Remove { thread_id: String, message_id: String },
    /// Every plain pin of the chat. The ones that stay are set again after it. An encrypted
    /// chat's pins are only taken back one by one.
    Clear { thread_id: String },
}

/// Whether `id` can be an offline threading ID, the only kind an encrypted chat's pin names.
pub fn is_sealed_pin_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 32 && id.bytes().all(|byte| byte.is_ascii_digit())
}

/// The saved message a pin names.
#[derive(Clone, PartialEq, Eq)]
pub struct PinnedMessage {
    pub sender_id: String,
    pub sender_name: Option<String>,
    /// A short excerpt of the text or caption; empty for an attachment without one.
    pub body: String,
    pub kind: MessageKind,
    pub timestamp_ms: u64,
}

/// One row of a chat's pinned list.
#[derive(Clone, PartialEq, Eq)]
pub struct Pin {
    pub message_id: String,
    /// `None` when the message is not saved here.
    pub message: Option<PinnedMessage>,
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// False for a store from before the table: it has no pins.
pub(super) fn available(db: &Connection) -> Result<bool, StorageError> {
    state::exact(db, "inbox_pins", DDL)
}

/// A message was removed or taken back.
pub(super) fn forget(tx: &Transaction<'_>, thread: &str, id: &str) -> Result<usize, StorageError> {
    if !available(tx)? {
        return Ok(0);
    }
    Ok(tx
        .prepare_cached("DELETE FROM inbox_pins WHERE thread_id=?1 AND message_id=?2")?
        .execute([thread, id])?)
}

/// [`forget`] for a caller that knows the saved message and not its chat.
pub(super) fn forget_message(tx: &Transaction<'_>, id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.prepare_cached(
            "DELETE FROM inbox_pins WHERE message_id=?1
             AND thread_id=(SELECT thread_id FROM inbox_messages WHERE id=?1)",
        )?
        .execute([id])?;
    }
    Ok(())
}

pub(super) fn forget_thread(tx: &Transaction<'_>, thread: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.execute("DELETE FROM inbox_pins WHERE thread_id=?1", [thread])?;
    }
    Ok(())
}

/// The pinned message IDs of one chat, for the rows of a history page. At most
/// [`MAX_PINS_PER_CHAT`].
pub(super) fn of_chat(db: &Connection, thread: &str) -> Result<HashSet<String>, StorageError> {
    if !available(db)? {
        return Ok(HashSet::new());
    }
    let mut query = db.prepare_cached("SELECT message_id FROM inbox_pins WHERE thread_id=?1")?;
    let ids = query.query_map([thread], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(ids)
}

/// The chat of a saved message and whether it was unsent.
fn saved(db: &Connection, id: &str) -> Result<Option<(String, bool)>, StorageError> {
    Ok(db
        .prepare_cached(
            "SELECT m.thread_id,coalesce(s.unsent,0) FROM inbox_messages m
             LEFT JOIN inbox_message_state s ON s.message_id=m.id WHERE m.id=?1",
        )?
        .query_row([id], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? != 0)))
        .optional()?)
}

/// Whether a pin of this message must not be kept: the chat is deleted, the message is gone,
/// taken back, or another chat's, or the chat is encrypted and the ID is not an encrypted one.
fn refused(tx: &Transaction<'_>, thread: &str, id: &str) -> Result<bool, StorageError> {
    let meta = read_thread(tx, thread)?;
    if meta.as_ref().is_some_and(|meta| meta.encrypted) && !is_sealed_pin_id(id)
        || meta.is_none() && removals::stale(tx, thread, 0)?
        || super::polls::withdrawn(tx, thread, id)?
    {
        return Ok(true);
    }
    Ok(saved(tx, id)?.is_some_and(|(chat, unsent)| chat != thread || unsent))
}

fn snapshot(tx: &Transaction<'_>, thread: &str) -> Result<Vec<(String, i64)>, StorageError> {
    let mut query = tx.prepare_cached(
        "SELECT message_id,pinned_at FROM inbox_pins WHERE thread_id=?1 ORDER BY message_id",
    )?;
    let rows = query
        .query_map([thread], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

impl InboxStore {
    /// Apply pin rows in order, all or nothing. Rows of a deleted chat, of a message that is gone
    /// and, in an encrypted chat, of anything but an encrypted message are ignored. Returns how many chats' lists now differ, so a clear
    /// followed by the same pins reports nothing.
    pub fn store_pins(&mut self, account: &str, updates: &[PinUpdate]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_PIN_UPDATES {
            return Err(error("input_invalid", "Too many pin rows"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox pins are unavailable"));
        }
        let mut rows: i64 = tx.query_row("SELECT count(*) FROM inbox_pins", [], |r| r.get(0))?;
        let mut before = BTreeMap::<&str, Vec<(String, i64)>>::new();
        for update in updates {
            let thread = match update {
                PinUpdate::Set { thread_id, .. }
                | PinUpdate::Remove { thread_id, .. }
                | PinUpdate::Clear { thread_id } => thread_id.as_str(),
            };
            if valid_id(thread).is_err() {
                continue;
            }
            if !before.contains_key(thread) {
                before.insert(thread, snapshot(&tx, thread)?);
            }
            match update {
                PinUpdate::Clear { .. } => {
                    // Not the offline threading IDs of an encrypted chat: see `is_sealed_pin_id`.
                    rows -= tx.execute(
                        "DELETE FROM inbox_pins WHERE thread_id=?1 AND message_id GLOB '*[^0-9]*'",
                        [thread],
                    )? as i64;
                }
                PinUpdate::Remove { message_id, .. } => {
                    rows -= forget(&tx, thread, message_id)? as i64;
                }
                PinUpdate::Set { message_id, pinned_at, .. } => {
                    if valid_id(message_id).is_err() || *pinned_at < 0 || refused(&tx, thread, message_id)? {
                        continue;
                    }
                    let updated = tx
                        .prepare_cached(
                            "UPDATE inbox_pins SET pinned_at=?3 WHERE thread_id=?1 AND message_id=?2",
                        )?
                        .execute(params![thread, message_id, pinned_at])?;
                    let of_chat: i64 = tx
                        .prepare_cached("SELECT count(*) FROM inbox_pins WHERE thread_id=?1")?
                        .query_row([thread], |r| r.get(0))?;
                    if updated == 0 && rows < MAX_PIN_ROWS && of_chat < MAX_PINS_PER_CHAT as i64 {
                        rows += tx
                            .prepare_cached(
                                "INSERT INTO inbox_pins(thread_id,message_id,pinned_at) VALUES(?1,?2,?3)",
                            )?
                            .execute(params![thread, message_id, pinned_at])? as i64;
                    }
                }
            }
        }
        let mut changed = 0;
        for (thread, old) in before {
            changed += usize::from(snapshot(&tx, thread)? != old);
        }
        tx.commit()?;
        Ok(changed)
    }

    /// The pins of a plain chat whose messages are not saved here, the latest pinned first.
    pub fn unsaved_pins(&self, account: &str, thread: &str) -> Result<Vec<String>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let db = &self.connection;
        if !available(db)? || read_thread(db, thread)?.is_none_or(|meta| meta.encrypted) {
            return Ok(Vec::new());
        }
        Ok(db
            .prepare_cached(
                "SELECT message_id FROM inbox_pins p WHERE thread_id=?1
                 AND NOT EXISTS(SELECT 1 FROM inbox_messages m WHERE m.id=p.message_id)
                 ORDER BY pinned_at DESC,message_id LIMIT ?2",
            )?
            .query_map(params![thread, MAX_PINS_PER_CHAT as i64], |r| r.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// Whether `id` is a saved message of this chat that can be pinned, and whether it is
    /// pinned: what a request to pin or unpin it is checked against. A message that was taken back
    /// or is set to disappear cannot be pinned, nor in an encrypted chat one without an offline
    /// threading ID.
    pub fn pin_state(&self, account: &str, thread: &str, id: &str) -> Result<(bool, bool), StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        valid_id(id)?;
        if !available(&self.connection)? {
            return Ok((false, false));
        }
        pin_state(&self.connection, thread, id)
    }
}

fn pin_state(db: &Connection, thread: &str, id: &str) -> Result<(bool, bool), StorageError> {
    let sealed = read_thread(db, thread)?.is_some_and(|meta| meta.encrypted);
    let pinnable = saved(db, id)?.is_some_and(|(chat, unsent)| chat == thread && !unsent)
        && (!sealed || is_sealed_pin_id(id))
        && !(expiry::available(db)?
            && db
                .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_expiry WHERE message_id=?1)")?
                .query_row([id], |r| r.get::<_, bool>(0))?);
    let pinned = db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_pins WHERE thread_id=?1 AND message_id=?2)")?
        .query_row([thread, id], |r| r.get(0))?;
    Ok((pinnable, pinned))
}

impl InboxReader {
    /// [`InboxStore::pin_state`] for a caller that only reads.
    pub fn pin_state(&mut self, path: &Path, account: &str, thread: &str, id: &str)
        -> Result<(bool, bool), StorageError> {
        valid_id(thread)?;
        valid_id(id)?;
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            if !available(tx)? {
                return Ok((false, false));
            }
            pin_state(tx, thread, id)
        })
    }

    /// The pinned messages of a chat, the latest pinned first. Bounded by
    /// [`MAX_PINS_PER_CHAT`]. An encrypted chat lists its encrypted messages alone, not what was
    /// pinned before it was encrypted.
    pub fn pins(&mut self, path: &Path, account: &str, thread: &str) -> Result<Vec<Pin>, StorageError> {
        valid_id(thread)?;
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            if !available(tx)? {
                return Ok(Vec::new());
            }
            let sealed = read_thread(tx, thread)?.is_some_and(|meta| meta.encrypted);
            let ids: Vec<String> = tx
                .prepare(
                    "SELECT message_id FROM inbox_pins WHERE thread_id=?1
                     AND (?3=0 OR message_id NOT GLOB '*[^0-9]*')
                     ORDER BY pinned_at DESC,message_id LIMIT ?2",
                )?
                .query_map(params![thread, MAX_PINS_PER_CHAT as i64, sealed], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            let mut row = tx.prepare(
                "SELECT m.sender_id,substr(m.body,1,161),m.timestamp_ms,coalesce(s.kind,0),coalesce(s.unsent,0)
                 FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2",
            )?;
            let mut pins = Vec::with_capacity(ids.len());
            for id in ids {
                let found = row
                    .query_row([id.as_str(), thread], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, i64>(4)? != 0,
                        ))
                    })
                    .optional()?;
                let message = match found {
                    None => None,
                    Some((_, _, _, _, true)) => continue,
                    Some((sender_id, body, at, kind, false)) => {
                        let kind = MessageKind::from_code(kind).unwrap_or_default();
                        let mut body = super::mentions::named(tx, account, thread, &id, body)?;
                        if body.is_empty() && kind == MessageKind::Text {
                            body = super::cards::label_of(tx, &id)?.unwrap_or_default();
                        }
                        if !body.is_empty() {
                            body = super::compose::excerpt(&body);
                        }
                        let sender_name = InboxStore::name_in_thread(tx, thread, &sender_id)?;
                        Some(PinnedMessage {
                            sender_id,
                            sender_name,
                            body,
                            kind,
                            timestamp_ms: at.max(0) as u64,
                        })
                    }
                };
                pins.push(Pin { message_id: id, message });
            }
            Ok(pins)
        })
    }
}

#[cfg(test)]
#[path = "inbox_pins_tests.rs"]
mod tests;
