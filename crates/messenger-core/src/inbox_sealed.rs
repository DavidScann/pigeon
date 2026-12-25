//! Deleting from this device what the person, here or on another device of the account, deleted
//! in an encrypted chat. Plain chats are never touched. Implementation choices, unverified live.
//!
//! An encrypted chat has two keys here: its thread, and the ID its messages arrive under before
//! [`InboxStore::adopt_orphan_messages`] moves them (the other person's account ID, or the
//! account's own for the chat with yourself). Under that second key only encrypted messages of
//! the two are this chat's: a plain chat can share the ID, and its rows are `mid.`. A group has
//! one key.
//!
//! The thread, its members and its settings stay, so a later message can still be filed and
//! answered. The chat leaves the lists while it has nothing to show. Every deleted message ID
//! stays refused as a single removal does, and anything else from before the deletion is refused
//! by its time, so neither a resend nor a moved key brings old messages back.

use super::{
    InboxReader, InboxStore, StorageError, cards, error, expiry, hot_emoji, mentions, pinned_chats, pins, polls,
    reaction_news, read_progress, reader, removals, state, valid_id,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::Path;

const DELETED: &str = "CREATE TABLE inbox_deleted_chats(thread_id TEXT PRIMARY KEY,through_ms INTEGER NOT NULL CHECK(through_ms>=0),alias INTEGER NOT NULL CHECK(alias IN(0,1))) STRICT, WITHOUT ROWID";

/// An encrypted chat as a message names it.
#[derive(Clone, Copy)]
pub enum SealedChat<'a> {
    /// The one-to-one with this account ID; the account's own ID is the chat with yourself.
    Person(&'a str),
    Group(&'a str),
}

/// Which encrypted chat a thread is, in the terms another device is told.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedName {
    /// The other person, the account itself for the chat with yourself, or the group.
    pub id: String,
    pub group: bool,
}

/// What deleting a chat took.
#[derive(Clone, PartialEq, Eq)]
pub struct SealedDeletion {
    /// The chat's own thread IDs, for what is kept about them outside the inbox.
    pub threads: Vec<String>,
    /// Nothing of the chat is left.
    pub emptied: bool,
    /// The time up to which messages went.
    pub through_ms: u64,
}

fn name_of(db: &Connection, account: &str, thread: &str) -> Result<Option<SealedName>, StorageError> {
    let Some(meta) = super::read_thread(db, thread)?.filter(|t| t.encrypted) else { return Ok(None) };
    Ok(match meta.kind {
        15 => {
            let members = members(db, thread)?;
            members.iter().find(|m| *m != account).or(members.first())
                .filter(|peer| pairs(&members, account, peer))
                .map(|peer| SealedName { id: peer.clone(), group: false })
        }
        16 => Some(SealedName { id: thread.to_owned(), group: true }),
        _ => None,
    })
}

/// One key of a chat. `alias` is the second kind of the module's notes.
struct Key {
    id: String,
    alias: bool,
}

/// The messages of a key up to a time: `?1` the key, `?2` the time, `?3` whether it is an alias,
/// `?4` the account, `?5` the other person.
const OF_KEY: &str = "thread_id=?1 AND timestamp_ms<=?2 AND (?3=0 OR id NOT GLOB 'mid.*' AND sender_id IN (?4,?5))";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DELETED)?;
    }
    Ok(())
}

pub(super) fn available(db: &Connection) -> Result<bool, StorageError> {
    state::exact(db, "inbox_deleted_chats", DELETED)
}

/// Whether a row of `thread` is from before the chat was deleted. It must not be stored again.
pub(super) fn cleared(db: &Connection, thread: &str, id: &str, at_ms: i64) -> Result<bool, StorageError> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM inbox_deleted_chats
             WHERE thread_id=?1 AND through_ms>=?3 AND (alias=0 OR ?2 NOT GLOB 'mid.*'))",
        )?
        .query_row(params![thread, id, at_ms], |r| r.get(0))?)
}

/// What makes a deleted chat gone: `d` is its row, and nothing has come since.
const EMPTY: &str = "d.alias=0
         AND NOT EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=d.thread_id)
         AND NOT EXISTS(SELECT 1 FROM inbox_events e WHERE e.thread_id=d.thread_id)";

/// SQL that is true for a thread that was deleted and has had nothing since. Only where
/// [`available`].
pub(super) fn gone(thread: &str) -> String {
    format!("EXISTS(SELECT 1 FROM inbox_deleted_chats d WHERE d.thread_id={thread} AND {EMPTY})")
}

/// Whether any chat is [`gone`]. Asked once, it spares a list the check on every row.
pub(super) fn any_gone(db: &Connection) -> Result<bool, StorageError> {
    Ok(db
        .prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM inbox_deleted_chats d WHERE {EMPTY})"))?
        .query_row([], |r| r.get(0))?)
}

/// The members of a thread, at most three.
fn members(db: &Connection, thread: &str) -> Result<Vec<String>, StorageError> {
    let mut statement = db.prepare_cached("SELECT contact_id FROM inbox_participants WHERE thread_id=?1 LIMIT 3")?;
    let found = statement.query_map([thread], |r| r.get(0))?.collect::<Result<_, _>>()?;
    Ok(found)
}

/// Whether a one-to-one with these members is the chat with `peer`.
fn pairs(members: &[String], account: &str, peer: &str) -> bool {
    match members {
        [only] => peer == account && only == account,
        [a, b] => peer != account && (a == account && b == peer || b == account && a == peer),
        _ => false,
    }
}

/// Every key of the chat as another device names it. Empty when this device cannot tell which
/// rows are its.
fn keys(db: &Connection, account: &str, chat: SealedChat<'_>) -> Result<Vec<Key>, StorageError> {
    match chat {
        SealedChat::Group(id) => {
            let other = super::read_thread(db, id)?.is_some_and(|t| !t.encrypted || t.kind == 15);
            Ok(if other { Vec::new() } else { vec![Key { id: id.to_owned(), alias: false }] })
        }
        SealedChat::Person(peer) => {
            let mut statement = db.prepare(
                "SELECT t.thread_id FROM inbox_threads t JOIN inbox_participants p ON p.thread_id=t.thread_id
                 WHERE p.contact_id=?1 AND t.encrypted=1 AND t.kind=15",
            )?;
            let threads: Vec<String> = statement.query_map([peer], |r| r.get(0))?.collect::<Result<_, _>>()?;
            let mut keys = Vec::new();
            for id in threads {
                if pairs(&members(db, &id)?, account, peer) {
                    keys.push(Key { id, alias: false });
                }
            }
            add_alias(db, &mut keys, account, peer)?;
            Ok(keys)
        }
    }
}

/// The key the chat's messages arrive under, unless the thread is that key or it lists anyone else.
fn add_alias(db: &Connection, keys: &mut Vec<Key>, account: &str, peer: &str) -> Result<(), StorageError> {
    let strangers: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM inbox_participants WHERE thread_id=?1 AND contact_id NOT IN (?1,?2))",
        [peer, account],
        |r| r.get(0),
    )?;
    if !strangers && keys.iter().all(|key| key.id != peer) {
        keys.push(Key { id: peer.to_owned(), alias: true });
    }
    Ok(())
}

/// The time of the newest thing in the chat, or of its last activity while it holds nothing.
fn newest(db: &Connection, account: &str, peer: &str, keys: &[Key]) -> Result<i64, StorageError> {
    let mut newest = 0;
    let sql = format!("SELECT coalesce(max(timestamp_ms),0) FROM inbox_messages WHERE {OF_KEY}");
    for key in keys {
        let at: i64 = db.query_row(&sql, params![key.id, i64::MAX, key.alias, account, peer], |r| r.get(0))?;
        newest = newest.max(at);
        if !key.alias {
            let at: i64 = db.query_row(
                "SELECT coalesce(max(timestamp_ms),0) FROM inbox_events WHERE thread_id=?1", [&key.id], |r| r.get(0))?;
            newest = newest.max(at);
        }
    }
    if newest == 0 {
        for key in keys.iter().filter(|key| !key.alias) {
            newest = newest.max(super::read_thread(db, &key.id)?.map_or(0, |t| t.last_activity_ms as i64));
        }
    }
    Ok(newest)
}

/// Delete everything of the chat up to `through`. Nothing is read or written for another chat.
fn delete(tx: &Transaction<'_>, account: &str, peer: &str, keys: &[Key], through: i64) -> Result<SealedDeletion, StorageError> {
    let max_row = removals::last_row(tx)?;
    let mut emptied = true;
    for key in keys {
        tx.execute(
            "INSERT INTO inbox_deleted_chats(thread_id,through_ms,alias) VALUES(?1,?2,?3)
             ON CONFLICT(thread_id) DO UPDATE SET through_ms=max(through_ms,?2),alias=min(alias,?3)",
            params![key.id, through, key.alias],
        )?;
        let ids: Vec<String> = tx
            .prepare_cached(&format!("SELECT id FROM inbox_messages WHERE {OF_KEY}"))?
            .query_map(params![key.id, through, key.alias, account, peer], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        for id in &ids {
            removals::mark(tx, id)?;
            polls::retire_message(tx, &key.id, id)?;
            removals::retire_message(tx, &key.id, id)?;
            // Kept until its sealed files are erased, as for a message that disappeared.
            expiry::mark_gone(tx, id, Some(&key.id))?;
        }
        let left: bool = tx.query_row(
            &format!("SELECT EXISTS(SELECT 1 FROM inbox_messages WHERE {OF_KEY})"),
            params![key.id, i64::MAX, key.alias, account, peer],
            |r| r.get(0),
        )?;
        emptied &= !left;
        if key.alias {
            continue;
        }
        tx.execute("DELETE FROM inbox_events WHERE thread_id=?1 AND timestamp_ms<=?2", params![key.id, through])?;
        let lines: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_events WHERE thread_id=?1)", [&key.id], |r| r.get(0))?;
        emptied &= !lines;
        if left {
            tx.execute(
                "UPDATE inbox_threads SET unread_count=min(unread_count,
                    (SELECT count(*) FROM inbox_messages WHERE thread_id=?1 AND sender_id<>?2))
                 WHERE thread_id=?1 AND unread_count>0",
                [key.id.as_str(), account],
            )?;
        }
    }
    if emptied {
        for key in keys.iter().filter(|key| !key.alias) {
            let thread = key.id.as_str();
            mentions::forget_thread(tx, thread)?;
            reaction_news::forget_thread(tx, thread)?;
            polls::retire_thread(tx, thread)?;
            cards::forget_thread(tx, thread)?;
            hot_emoji::forget_thread(tx, thread)?;
            pins::forget_thread(tx, thread)?;
            pinned_chats::forget(tx, thread)?;
            for sql in [
                "DELETE FROM inbox_read_state WHERE thread_id=?1",
                "DELETE FROM inbox_group_reads WHERE thread_id=?1",
                "DELETE FROM inbox_delivery WHERE thread_id=?1",
                "DELETE FROM inbox_unread_marks WHERE thread_id=?1",
                "DELETE FROM inbox_history_spans WHERE thread_id=?1",
                "UPDATE inbox_threads SET unread_count=NULL WHERE thread_id=?1",
            ] {
                tx.execute(sql, [thread])?;
            }
        }
    }
    if max_row > 0 {
        removals::keep_floor(tx, max_row)?;
    }
    Ok(SealedDeletion {
        threads: keys.iter().filter(|key| !key.alias).map(|key| key.id.clone()).collect(),
        emptied,
        through_ms: through.max(0) as u64,
    })
}

impl InboxStore {
    fn sealed_tx(&mut self, account: &str) -> Result<Transaction<'_>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox deletion state unavailable"));
        }
        Ok(tx)
    }

    /// The chat `thread` is. `None` unless it is an encrypted one-to-one with known members or a
    /// group.
    pub fn sealed_name(&self, account: &str, thread: &str) -> Result<Option<SealedName>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        name_of(&self.connection, account, thread)
    }

    /// The time of the oldest saved message of a chat.
    pub fn oldest_message_ms(&self, account: &str, thread: &str) -> Result<Option<u64>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(thread)?;
        let oldest: Option<i64> = self.connection
            .prepare_cached("SELECT min(timestamp_ms) FROM inbox_messages WHERE thread_id=?1 AND timestamp_ms>0")?
            .query_row([thread], |r| r.get(0))?;
        Ok(oldest.and_then(|ms| u64::try_from(ms).ok()))
    }

    /// The person deletes the encrypted chat `thread` from this device, up to its newest message.
    /// `None`, with nothing changed, where [`InboxStore::sealed_name`] is.
    pub fn delete_sealed_thread(&mut self, account: &str, thread: &str)
        -> Result<Option<(SealedName, SealedDeletion)>, StorageError> {
        valid_id(thread)?;
        let tx = self.sealed_tx(account)?;
        let Some(name) = name_of(&tx, account, thread)? else { return Ok(None) };
        let mut keys = vec![Key { id: thread.to_owned(), alias: false }];
        if !name.group {
            add_alias(&tx, &mut keys, account, &name.id)?;
        }
        let through = newest(&tx, account, &name.id, &keys)?;
        let deleted = delete(&tx, account, &name.id, &keys, through)?;
        tx.commit()?;
        Ok(Some((name, deleted)))
    }

    /// Another device of the account deleted the chat up to `through_ms`. Newer messages stay.
    /// `None`, with nothing changed, when this device holds no encrypted chat that is surely that
    /// one.
    pub fn delete_sealed_chat(&mut self, account: &str, chat: SealedChat<'_>, through_ms: u64)
        -> Result<Option<SealedDeletion>, StorageError> {
        let (SealedChat::Person(peer) | SealedChat::Group(peer)) = chat;
        valid_id(peer)?;
        let tx = self.sealed_tx(account)?;
        let keys = keys(&tx, account, chat)?;
        if keys.is_empty() {
            return Ok(None);
        }
        let through = through_ms.min(i64::MAX as u64) as i64;
        let deleted = delete(&tx, account, peer, &keys, through)?;
        tx.commit()?;
        Ok(Some(deleted))
    }

    /// Another device of the account deleted one message of the chat for the account. A message
    /// that is stored must be in that chat and be what the key says it is. One that is not stored
    /// is refused when it comes. `mid.` messages belong to plain chats and are left alone. True
    /// when a stored message went.
    pub fn delete_sealed_message(&mut self, account: &str, chat: SealedChat<'_>, id: &str, from_me: bool,
        author: Option<&str>) -> Result<bool, StorageError> {
        let (SealedChat::Person(peer) | SealedChat::Group(peer)) = chat;
        valid_id(peer)?;
        valid_id(id)?;
        if id.starts_with("mid.") {
            return Ok(false);
        }
        let tx = self.sealed_tx(account)?;
        let keys = keys(&tx, account, chat)?;
        let row: Option<(String, String)> = tx
            .query_row("SELECT thread_id,sender_id FROM inbox_messages WHERE id=?1", [id],
                |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let found = match row {
            Some((thread, sender)) => {
                let here = keys.iter().any(|key| key.id == thread
                    && (!key.alias || sender == account || sender == peer));
                if !here || from_me != (sender == account) || !from_me && author.is_some_and(|a| a != sender) {
                    return Ok(false);
                }
                polls::retire_message(&tx, &thread, id)?;
                removals::forget(&tx, account, &thread, id)?;
                expiry::mark_gone(&tx, id, Some(&thread))?;
                true
            }
            None => {
                if keys.is_empty() {
                    return Ok(false);
                }
                removals::mark(&tx, id)?;
                expiry::mark_gone(&tx, id, None)?;
                false
            }
        };
        tx.commit()?;
        Ok(found)
    }
}

impl InboxReader {
    /// Whether the chat was deleted and nothing has come since.
    pub fn sealed_chat_gone(path: &Path, account: &str, thread: &str) -> Result<bool, StorageError> {
        valid_id(account)?;
        valid_id(thread)?;
        let db = reader::open_read_only(path)?;
        InboxStore::validate(&db, account, false)?;
        if !available(&db)? {
            return Ok(false);
        }
        Ok(db.query_row(&format!("SELECT {}", gone("?1")), [thread], |r| r.get(0))?)
    }
}

#[cfg(test)]
#[path = "inbox_sealed_tests.rs"]
mod tests;
