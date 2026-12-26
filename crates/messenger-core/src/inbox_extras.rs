//! What a message's own row says about where it came from: that it was forwarded, which pictures
//! it was sent together with, and what the message it answers said, for when that one is not saved
//! here.
//!
//! Three additive tables sit beside `inbox_messages`, keyed by message ID. Triggers remove a
//! message's rows with the message and on unsend, whichever code path does it. A quote goes too
//! when the message it repeats is removed, expires or is unsent here, or is taken back before it
//! was ever saved, so no copy of a text outlives the text. A quote is only shown while the
//! answered message is not saved: a saved one always speaks for itself.
//!
//! Quoted texts are message content: nothing here logs or formats one.

use super::{InboxStore, StorageError, error, read_progress, readable, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};
use std::collections::HashMap;

const FORWARDED: &str = "CREATE TABLE inbox_forwarded(message_id TEXT PRIMARY KEY) STRICT";
const SETS: &str = "CREATE TABLE inbox_sets(message_id TEXT PRIMARY KEY,set_id TEXT NOT NULL,place INTEGER NOT NULL) STRICT";
const QUOTES: &str = "CREATE TABLE inbox_quotes(message_id TEXT PRIMARY KEY,target_id TEXT NOT NULL,sender_id TEXT NOT NULL,excerpt TEXT NOT NULL,line TEXT NOT NULL) STRICT";
const QUOTES_INDEX: &str = "CREATE INDEX inbox_quotes_target ON inbox_quotes(target_id)";

/// Most items one call accepts.
pub const MAX_EXTRAS: usize = 1_000;
/// Most rows kept in each table. The oldest make room.
const MAX_ROWS: i64 = 100_000;
const MAX_LINE_CHARS: usize = 200;

/// The message, note or story that a reply answers, in the words of the reply's own row.
#[derive(Clone, PartialEq, Eq)]
pub struct ReplyExtra {
    pub thread_id: String,
    pub message_id: String,
    pub target_id: String,
    /// Empty when the row does not say.
    pub sender_id: String,
    /// The answered text or what stands for it. Empty when nothing is known of it.
    pub excerpt: String,
    /// A heading of its own for what is not a message of the chat, or empty.
    pub line: String,
}

/// That a saved message is one of several pictures sent together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SetPlace {
    pub thread_id: String,
    pub message_id: String,
    pub set_id: String,
    /// Its place among them, from 0.
    pub index: u32,
}

impl std::fmt::Debug for ReplyExtra {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplyExtra").finish_non_exhaustive()
    }
}

/// An earlier text of an edited message, as the server lists it.
#[derive(Clone, Copy)]
pub struct EarlierUpdate<'a> {
    pub thread_id: &'a str,
    pub message_id: &'a str,
    pub text: &'a str,
}

fn triggers() -> [(&'static str, String); 6] {
    let body = |id: &str| {
        format!("BEGIN DELETE FROM inbox_forwarded WHERE message_id={id}; DELETE FROM inbox_quotes WHERE message_id={id} OR target_id={id}; END")
    };
    // Beside the older ones, which a saved inbox already has as they are.
    let set = |id: &str| format!("BEGIN DELETE FROM inbox_sets WHERE message_id={id}; END");
    let on = |name: &'static str, when: &str, body: String| (name, format!("CREATE TRIGGER {name} AFTER {when} {body}"));
    [
        on("inbox_extras_deleted", "DELETE ON inbox_messages", body("OLD.id")),
        on("inbox_extras_unsent_added", "INSERT ON inbox_message_state WHEN NEW.unsent=1", body("NEW.message_id")),
        on("inbox_extras_unsent_set", "UPDATE OF unsent ON inbox_message_state WHEN NEW.unsent=1", body("NEW.message_id")),
        on("inbox_sets_deleted", "DELETE ON inbox_messages", set("OLD.id")),
        on("inbox_sets_unsent_added", "INSERT ON inbox_message_state WHEN NEW.unsent=1", set("NEW.message_id")),
        on("inbox_sets_unsent_set", "UPDATE OF unsent ON inbox_message_state WHEN NEW.unsent=1", set("NEW.message_id")),
    ]
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    for (name, ddl) in [("inbox_forwarded", FORWARDED), ("inbox_quotes", QUOTES), ("inbox_sets", SETS)] {
        if !state::exact(tx, name, ddl)? {
            tx.execute_batch(ddl)?;
        }
    }
    if !readable::schema_matches(tx, "index", "inbox_quotes_target", QUOTES_INDEX)? {
        tx.execute_batch(QUOTES_INDEX)?;
    }
    for (name, ddl) in triggers() {
        if !readable::schema_matches(tx, "trigger", name, &ddl)? {
            tx.execute_batch(&ddl)?;
        }
    }
    Ok(())
}

fn available(connection: &Connection) -> Result<bool, StorageError> {
    Ok(state::exact(connection, "inbox_forwarded", FORWARDED)? && state::exact(connection, "inbox_quotes", QUOTES)?
        && state::exact(connection, "inbox_sets", SETS)?)
}

/// Drop the quotes of a message that is taken back, whether or not it was ever saved here.
pub(super) fn forget_target(tx: &Transaction<'_>, target: &str) -> Result<usize, StorageError> {
    if !available(tx)? {
        return Ok(0);
    }
    Ok(tx.prepare_cached("DELETE FROM inbox_quotes WHERE target_id=?1")?.execute([target])?)
}

/// Adds the forwarded mark, and the quote of each reply that has none from a saved message.
pub(super) fn fill(connection: &Connection, ids: &[String], found: &mut HashMap<String, super::MessageDetail>)
    -> Result<(), StorageError> {
    if ids.is_empty() || !available(connection)? {
        return Ok(());
    }
    let listed = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
    let mut query = connection.prepare(&format!("SELECT message_id FROM inbox_forwarded WHERE message_id IN ({listed})"))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        found.entry(row.get(0)?).or_default().forwarded = true;
    }
    let mut query = connection.prepare(&format!("SELECT message_id,set_id,place FROM inbox_sets WHERE message_id IN ({listed})"))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        found.entry(row.get(0)?).or_default().set = Some((row.get(1)?, row.get(2)?));
    }
    let mut query = connection.prepare(&format!(
        "SELECT q.message_id,q.sender_id,q.excerpt,q.line,m.thread_id FROM inbox_quotes q
         JOIN inbox_messages m ON m.id=q.message_id
         WHERE q.message_id IN ({listed}) AND NOT EXISTS(SELECT 1 FROM inbox_messages t WHERE t.id=q.target_id)"
    ))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        let detail = found.entry(row.get(0)?).or_default();
        if detail.unsent || detail.reply.is_some() {
            continue;
        }
        let sender_id: String = row.get(1)?;
        let line: String = row.get(3)?;
        let sender_name = match sender_id.is_empty() {
            true => None,
            false => InboxStore::short_name_in_thread(connection, &row.get::<_, String>(4)?, &sender_id)?,
        };
        // No ID: there is nothing saved to open.
        detail.reply = Some(super::ReplyTarget { message_id: String::new(), sender_id, excerpt: row.get(2)?, sender_name });
        detail.reply_line = (!line.is_empty()).then_some(line);
    }
    Ok(())
}

impl InboxStore {
    fn extras(&mut self, account: &str, items: usize) -> Result<Transaction<'_>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if items > MAX_EXTRAS {
            return Err(error("input_invalid", "Too many message extras"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox message extras unavailable"));
        }
        Ok(tx)
    }

    /// Mark saved messages as forwarded: chat and message. Others are skipped.
    pub fn mark_forwarded(&mut self, account: &str, items: &[(String, String)]) -> Result<usize, StorageError> {
        let tx = self.extras(account, items.len())?;
        let mut changed = 0;
        for (thread, id) in items {
            valid_id(thread)?;
            valid_id(id)?;
            changed += tx.prepare_cached(
                "INSERT OR IGNORE INTO inbox_forwarded(message_id)
                 SELECT m.id FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2 AND coalesce(s.unsent,0)=0")?.execute([id, thread])?;
        }
        trim(&tx, "inbox_forwarded")?;
        tx.commit()?;
        Ok(changed)
    }

    /// Keep which pictures were sent together. Messages that are not saved are skipped.
    pub fn mark_sets(&mut self, account: &str, items: &[SetPlace]) -> Result<usize, StorageError> {
        let tx = self.extras(account, items.len())?;
        let mut changed = 0;
        for item in items {
            for id in [&item.thread_id, &item.message_id, &item.set_id] {
                valid_id(id)?;
            }
            changed += tx.prepare_cached(
                "INSERT OR IGNORE INTO inbox_sets(message_id,set_id,place)
                 SELECT m.id,?3,?4 FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2 AND coalesce(s.unsent,0)=0")?
                .execute(params![item.message_id, item.thread_id, item.set_id, item.index])?;
        }
        trim(&tx, "inbox_sets")?;
        tx.commit()?;
        Ok(changed)
    }

    /// Save what replies quote. Skipped are replies that are not saved, and those whose answered
    /// message is saved, was removed here, or was taken back.
    pub fn store_quotes(&mut self, account: &str, items: &[ReplyExtra]) -> Result<usize, StorageError> {
        let tx = self.extras(account, items.len())?;
        let removed = state::exact(&tx, "inbox_local_removals", super::removals::LOCAL)?;
        let withdrawn = super::withdrawals::available(&tx)?;
        let mut changed = 0;
        for item in items {
            for id in [&item.thread_id, &item.message_id, &item.target_id] {
                valid_id(id)?;
            }
            if !item.sender_id.is_empty() {
                valid_id(&item.sender_id)?;
            }
            let gone = |known: bool, table: &str| -> Result<bool, StorageError> {
                Ok(known && tx.prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE message_id=?1)"))?
                    .query_row([&item.target_id], |r| r.get(0))?)
            };
            if gone(removed, "inbox_local_removals")? || gone(withdrawn, "inbox_plain_withdrawals")? {
                continue;
            }
            let line: String = item.line.chars().filter(|c| !c.is_control()).take(MAX_LINE_CHARS).collect();
            changed += tx.prepare_cached(
                "INSERT INTO inbox_quotes(message_id,target_id,sender_id,excerpt,line)
                 SELECT m.id,?3,?4,?5,?6 FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2 AND m.id<>?3 AND coalesce(s.unsent,0)=0
                   AND NOT EXISTS(SELECT 1 FROM inbox_messages t WHERE t.id=?3)
                 ON CONFLICT(message_id) DO UPDATE SET sender_id=excluded.sender_id,excerpt=excluded.excerpt,line=excluded.line
                   WHERE sender_id<>excluded.sender_id OR excerpt<>excluded.excerpt OR line<>excluded.line")?
                .execute(params![item.message_id, item.thread_id, item.target_id, item.sender_id,
                    super::compose::excerpt(&item.excerpt), line])?;
        }
        trim(&tx, "inbox_quotes")?;
        tx.commit()?;
        Ok(changed)
    }

    /// Add earlier texts the server lists, oldest first, to edited messages of chats without
    /// end-to-end encryption. A text already kept, or the one the message has now, adds nothing.
    pub fn add_earlier_texts(&mut self, account: &str, items: &[EarlierUpdate<'_>]) -> Result<usize, StorageError> {
        let tx = self.extras(account, items.len())?;
        let mut changed = 0;
        for item in items {
            valid_id(item.thread_id)?;
            valid_id(item.message_id)?;
            if item.text.is_empty() || item.text.len() > super::MAX_BODY_BYTES {
                continue;
            }
            changed += readable::add_earlier(&tx, item.thread_id, item.message_id, item.text)?;
        }
        tx.commit()?;
        Ok(changed)
    }
}

fn trim(tx: &Transaction<'_>, table: &str) -> Result<(), StorageError> {
    tx.execute(
        &format!("DELETE FROM {table} WHERE rowid IN (SELECT rowid FROM {table} ORDER BY rowid
            LIMIT max(0,(SELECT count(*) FROM {table})-?1))"),
        [MAX_ROWS],
    )?;
    Ok(())
}

#[cfg(test)]
#[path = "inbox_extras_tests.rs"]
mod tests;
