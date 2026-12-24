//! Disappearing messages of encrypted chats, honoured on this device only.
//! These rules are implementation choices and are unverified live.
//!
//! A sender's timer becomes a deadline that is saved in the same transaction as
//! its message. A due message is removed the way "remove for you" removes one,
//! so its ID stays known and no later delivery can bring it back. Its files are
//! the caller's: the row is kept, marked, until they are erased.

use super::{
    InboxMessage, InboxReader, InboxStore, StorageError, error, read_progress, reader, removals,
    state, valid_id,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// `deadline_ms` is NULL while a message waits to be read and [`GONE`] once it
/// was removed and only its files are left to erase.
const MESSAGES: &str = "CREATE TABLE inbox_expiry(message_id TEXT PRIMARY KEY,thread_id TEXT,deadline_ms INTEGER CHECK(deadline_ms>=-1),read_window_ms INTEGER CHECK(read_window_ms>0)) STRICT, WITHOUT ROWID";
/// Each chat's current setting. `lifetime_secs` 0 is off.
const CHATS: &str = "CREATE TABLE inbox_chat_timers(thread_id TEXT PRIMARY KEY,lifetime_secs INTEGER NOT NULL CHECK(lifetime_secs>=0),after_read INTEGER NOT NULL CHECK(after_read IN(0,1)),set_ms INTEGER NOT NULL CHECK(set_ms>=0)) STRICT, WITHOUT ROWID";
/// The same setting as the message stated it, to state again on what is sent into the chat: the
/// seconds, its own time in the sender's unit, and the kind. A separate table, so that files made
/// before it stay readable.
const STATED: &str = "CREATE TABLE inbox_chat_timer_stated(thread_id TEXT PRIMARY KEY,lifetime_secs INTEGER NOT NULL CHECK(lifetime_secs>=0),set_at INTEGER,kind INTEGER NOT NULL CHECK(kind>=0)) STRICT, WITHOUT ROWID";
const INDEX: &str =
    "CREATE INDEX IF NOT EXISTS inbox_expiry_deadline ON inbox_expiry(deadline_ms)";

const GONE: i64 = -1;
/// The longest timer publicly known to be offered. A longer one is shortened to it.
pub const MAX_LIFETIME_SECS: u32 = 90 * 24 * 60 * 60;
/// How long a "seen once" message stays after it was read here.
pub const SEEN_ONCE_SECS: u32 = 5 * 60;
const SEEN_ONCE_KIND: u32 = 1;
/// A setting stated later than this after now is not believed.
const MAX_FUTURE_MS: u64 = 24 * 60 * 60 * 1000;
/// Numbers below this are read as seconds, not milliseconds.
const SECONDS_BELOW: i64 = 100_000_000_000;
const SWEEP_BATCH: i64 = 200;
/// Tells a read that something is due, so it is removed before anything is returned.
const DUE: &str = "expiry_due";

/// A sender's setting as a message stated it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Ephemeral {
    /// Seconds. 0 when the message states none.
    pub lifetime_secs: u32,
    /// When the chat was given this setting, in the sender's unit.
    pub set_at: Option<i64>,
    /// 0 unknown, 1 seen once, 2 timed from being seen, 3 timed from sending.
    pub kind: u32,
}

/// When one saved message must go. `Debug` hides both IDs.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageTimer {
    pub message_id: String,
    /// The timer only applies to a row of this sender.
    pub sender_id: String,
    /// None until it is read, for a "seen once" message.
    pub deadline_ms: Option<u64>,
    pub read_window_ms: Option<u64>,
}

impl std::fmt::Debug for MessageTimer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageTimer")
            .field("deadline_ms", &self.deadline_ms)
            .field("read_window_ms", &self.read_window_ms)
            .finish_non_exhaustive()
    }
}

/// A chat's setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatTimer {
    /// 0 is off.
    pub lifetime_secs: u32,
    pub after_read: bool,
    pub set_ms: u64,
}

impl Ephemeral {
    /// What this setting means for the message it came with. A kind that is not
    /// known, and a timer from being seen, count from sending: the earlier end.
    pub fn message_timer(
        &self,
        message: &InboxMessage,
        from_me: bool,
        now_ms: u64,
    ) -> Option<MessageTimer> {
        let window = self.own_window_ms();
        // A sender cannot lengthen a timer with a time in the future.
        let start = match message.timestamp_ms {
            0 => now_ms,
            sent => sent.min(now_ms),
        };
        let window = window?;
        // Our own message was read when it was written.
        let (deadline_ms, read_window_ms) = if self.kind == SEEN_ONCE_KIND && !from_me {
            (None, Some(window))
        } else {
            (Some(start.saturating_add(window)), None)
        };
        Some(MessageTimer {
            message_id: message.id.clone(),
            sender_id: message.sender_id.clone(),
            deadline_ms: deadline_ms.map(|at| at.min(i64::MAX as u64)),
            read_window_ms,
        })
    }

    /// How long one of our own messages under this setting lasts. None when it does not disappear.
    pub fn own_window_ms(&self) -> Option<u64> {
        let secs = if self.kind == SEEN_ONCE_KIND {
            self.seen_once_secs()
        } else {
            self.lifetime_secs.min(MAX_LIFETIME_SECS)
        };
        (secs > 0).then(|| u64::from(secs) * 1000)
    }

    /// The chat's setting as this states it. `sent_ms` orders it when it has no
    /// believable time of its own.
    pub fn chat_timer(&self, sent_ms: u64, now_ms: u64) -> ChatTimer {
        let stated = self
            .set_at
            .filter(|at| *at > 0)
            .map(|at| {
                if at < SECONDS_BELOW {
                    at as u64 * 1000
                } else {
                    at as u64
                }
            })
            .filter(|at| *at <= now_ms.saturating_add(MAX_FUTURE_MS));
        let after_read = self.kind == SEEN_ONCE_KIND;
        ChatTimer {
            lifetime_secs: if after_read {
                self.seen_once_secs()
            } else {
                self.lifetime_secs.min(MAX_LIFETIME_SECS)
            },
            after_read,
            set_ms: stated
                .unwrap_or_else(|| sent_ms.min(now_ms))
                .min(i64::MAX as u64),
        }
    }

    fn seen_once_secs(&self) -> u32 {
        match self.lifetime_secs {
            0 => SEEN_ONCE_SECS,
            stated => stated.min(SEEN_ONCE_SECS),
        }
    }
}

pub(super) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(MESSAGES)?;
    }
    if !chats_available(tx)? {
        tx.execute_batch(CHATS)?;
    }
    if !stated_available(tx)? {
        tx.execute_batch(STATED)?;
    }
    tx.execute_batch(INDEX)?;
    Ok(())
}

pub(super) fn available(conn: &Connection) -> Result<bool, StorageError> {
    state::exact(conn, "inbox_expiry", MESSAGES)
}

fn chats_available(conn: &Connection) -> Result<bool, StorageError> {
    state::exact(conn, "inbox_chat_timers", CHATS)
}

fn stated_available(conn: &Connection) -> Result<bool, StorageError> {
    state::exact(conn, "inbox_chat_timer_stated", STATED)
}

/// Whether any message is past its deadline. One indexed lookup.
fn due(conn: &Connection, now_ms: u64) -> Result<bool, StorageError> {
    if !available(conn)? {
        return Ok(false);
    }
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM inbox_expiry WHERE deadline_ms>=0 AND deadline_ms<=?1)",
        )?
        .query_row([now_ms as i64], |r| r.get(0))?)
}

/// Fails a read while something is due. See [`InboxStore::open_existing`], which removes it.
pub(super) fn refuse_due(conn: &Connection) -> Result<(), StorageError> {
    if due(conn, now_ms())? {
        return Err(error(DUE, "A message is due to disappear"));
    }
    Ok(())
}

pub(super) fn is_due_signal(error: &StorageError) -> bool {
    error.code() == DUE
}

/// Whether this one message is past its deadline.
pub(super) fn is_due(conn: &Connection, id: &str) -> Result<bool, StorageError> {
    if !available(conn)? {
        return Ok(false);
    }
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM inbox_expiry
             WHERE message_id=?1 AND deadline_ms>=0 AND deadline_ms<=?2)",
        )?
        .query_row(params![id, now_ms() as i64], |r| r.get(0))?)
}

fn row_of(conn: &Connection, id: &str) -> Result<Option<(String, String)>, StorageError> {
    Ok(conn
        .prepare_cached("SELECT thread_id,sender_id FROM inbox_messages WHERE id=?1")?
        .query_row([id], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?)
}

pub(super) fn mark_gone(tx: &Transaction<'_>, id: &str, thread: Option<&str>) -> Result<(), StorageError> {
    tx.prepare_cached(
        "INSERT OR REPLACE INTO inbox_expiry(message_id,thread_id,deadline_ms,read_window_ms)
         VALUES(?1,?2,?3,NULL)",
    )?
    .execute(params![id, thread, GONE])?;
    Ok(())
}

/// Call before a message is stored. One that is past its deadline already is
/// forgotten here, so the insert that follows skips it.
pub(super) fn arriving(
    tx: &Transaction<'_>,
    account: &str,
    timer: &MessageTimer,
    now_ms: u64,
) -> Result<(), StorageError> {
    if !timer.deadline_ms.is_some_and(|at| at <= now_ms) {
        return Ok(());
    }
    let id = timer.message_id.as_str();
    match row_of(tx, id)? {
        // Another sender's message under the same ID is not this timer's to remove.
        Some((_, sender)) if sender != timer.sender_id => return Ok(()),
        Some((thread, _)) => {
            removals::forget(tx, account, &thread, id)?;
            mark_gone(tx, id, Some(&thread))?;
        }
        None if removals::removed_here(tx, id)? => (),
        None => {
            removals::mark(tx, id)?;
            mark_gone(tx, id, None)?;
        }
    }
    Ok(())
}

/// Call after a message is stored. A repeat never moves a deadline later.
pub(super) fn record(tx: &Transaction<'_>, timer: &MessageTimer) -> Result<(), StorageError> {
    tx.prepare_cached(
        "INSERT INTO inbox_expiry(message_id,thread_id,deadline_ms,read_window_ms)
         SELECT id,NULL,?2,?3 FROM inbox_messages WHERE id=?1 AND sender_id=?4
         ON CONFLICT(message_id) DO UPDATE SET
           deadline_ms=coalesce(min(deadline_ms,excluded.deadline_ms),deadline_ms,excluded.deadline_ms),
           read_window_ms=CASE WHEN deadline_ms IS NULL AND excluded.deadline_ms IS NULL
             THEN min(read_window_ms,excluded.read_window_ms) END",
    )?
    .execute(params![
        timer.message_id,
        timer.deadline_ms.map(|at| at as i64),
        timer.read_window_ms.map(|window| window as i64),
        timer.sender_id,
    ])?;
    Ok(())
}

/// Start the clock of every message up to `through_ms` that waited to be read.
pub(super) fn read_through(
    tx: &Transaction<'_>,
    thread: &str,
    through_ms: i64,
    now_ms: u64,
) -> Result<usize, StorageError> {
    if !available(tx)? {
        return Ok(0);
    }
    Ok(tx
        .prepare_cached(
            "UPDATE inbox_expiry SET deadline_ms=?1+read_window_ms,read_window_ms=NULL
             WHERE deadline_ms IS NULL AND EXISTS(SELECT 1 FROM inbox_messages m
               WHERE m.id=inbox_expiry.message_id AND m.thread_id=?2 AND m.timestamp_ms<=?3)",
        )?
        .execute(params![now_ms as i64, thread, through_ms])?)
}

/// Keeps `timer` for the chat if it is newer than the saved one. A tie changes nothing.
fn keep_chat(
    tx: &Transaction<'_>,
    thread: &str,
    timer: ChatTimer,
    stated: Option<&Ephemeral>,
) -> Result<bool, StorageError> {
    let changed = tx
        .prepare_cached(
            "INSERT INTO inbox_chat_timers(thread_id,lifetime_secs,after_read,set_ms)
             VALUES(?1,?2,?3,?4)
             ON CONFLICT(thread_id) DO UPDATE SET lifetime_secs=excluded.lifetime_secs,
               after_read=excluded.after_read,set_ms=excluded.set_ms
             WHERE excluded.set_ms>set_ms",
        )?
        .execute(params![
            thread,
            timer.lifetime_secs.min(MAX_LIFETIME_SECS),
            timer.after_read,
            timer.set_ms.min(i64::MAX as u64) as i64,
        ])?
        > 0;
    if changed {
        // What was stated before belongs to the setting that was just replaced.
        tx.prepare_cached("DELETE FROM inbox_chat_timer_stated WHERE thread_id=?1")?
            .execute([thread])?;
        if let Some(stated) = stated {
            tx.prepare_cached(
                "INSERT INTO inbox_chat_timer_stated(thread_id,lifetime_secs,set_at,kind)
                 VALUES(?1,?2,?3,?4)",
            )?
            .execute(params![thread, stated.lifetime_secs, stated.set_at, stated.kind])?;
        }
    }
    Ok(changed)
}

fn stated_of(conn: &Connection, thread: &str) -> Result<Option<Ephemeral>, StorageError> {
    if !stated_available(conn)? {
        return Ok(None);
    }
    Ok(conn
        .prepare_cached(
            "SELECT lifetime_secs,set_at,kind FROM inbox_chat_timer_stated WHERE thread_id=?1",
        )?
        .query_row([thread], |r| {
            Ok(Ephemeral {
                lifetime_secs: r.get(0)?,
                set_at: r.get(1)?,
                kind: r.get(2)?,
            })
        })
        .optional()?)
}

/// A chat moved to another thread ID takes its setting along. The newer one wins.
pub(super) fn move_chat(tx: &Transaction<'_>, from: &str, to: &str) -> Result<(), StorageError> {
    if let Some(timer) = chat_timer(tx, from)? {
        keep_chat(tx, to, timer, stated_of(tx, from)?.as_ref())?;
    }
    for table in ["inbox_chat_timers", "inbox_chat_timer_stated"] {
        tx.execute(&format!("DELETE FROM {table} WHERE thread_id=?1"), [from])?;
    }
    Ok(())
}

pub(super) fn chat_timer(
    conn: &Connection,
    thread: &str,
) -> Result<Option<ChatTimer>, StorageError> {
    if !chats_available(conn)? {
        return Ok(None);
    }
    Ok(conn
        .prepare_cached(
            "SELECT lifetime_secs,after_read,set_ms FROM inbox_chat_timers WHERE thread_id=?1",
        )?
        .query_row([thread], |r| {
            Ok(ChatTimer {
                lifetime_secs: r.get::<_, i64>(0)?.clamp(0, i64::from(MAX_LIFETIME_SECS)) as u32,
                after_read: r.get(1)?,
                set_ms: r.get::<_, i64>(2)?.max(0) as u64,
            })
        })
        .optional()?)
}

impl InboxStore {
    fn expiry_tx(&mut self, account: &str) -> Result<Transaction<'_>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        Ok(tx)
    }

    /// Remove every message that is past its deadline at `now_ms`. Returns how
    /// many went. Writes nothing when none is due.
    pub fn sweep_expired(&mut self, account: &str, now_ms: u64) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let mut removed = 0;
        while due(&self.connection, now_ms)? {
            let tx = self.expiry_tx(account)?;
            let ids: Vec<String> = tx
                .prepare_cached(
                    "SELECT message_id FROM inbox_expiry WHERE deadline_ms>=0 AND deadline_ms<=?1
                     ORDER BY deadline_ms LIMIT ?2",
                )?
                .query_map(params![now_ms as i64, SWEEP_BATCH], |r| r.get(0))?
                .collect::<Result<_, _>>()?;
            for id in &ids {
                let thread = match row_of(&tx, id)? {
                    Some((thread, _)) => {
                        removals::forget(&tx, account, &thread, id)?;
                        Some(thread)
                    }
                    None => {
                        removals::mark(&tx, id)?;
                        None
                    }
                };
                mark_gone(&tx, id, thread.as_deref())?;
            }
            tx.commit()?;
            removed += ids.len();
        }
        Ok(removed)
    }

    /// Removed messages whose files are still to be erased, as thread and ID.
    /// The thread is empty when the message never had a row.
    pub fn expired_files(&self) -> Result<Vec<(String, String)>, StorageError> {
        if !available(&self.connection)? {
            return Ok(Vec::new());
        }
        Ok(self
            .connection
            .prepare_cached(
                "SELECT coalesce(thread_id,''),message_id FROM inbox_expiry
                 WHERE deadline_ms=?1 LIMIT ?2",
            )?
            .query_map(params![GONE, SWEEP_BATCH], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    pub fn expired_files_erased(
        &mut self,
        account: &str,
        ids: &[&str],
    ) -> Result<(), StorageError> {
        let tx = self.expiry_tx(account)?;
        for id in ids {
            tx.prepare_cached("DELETE FROM inbox_expiry WHERE message_id=?1 AND deadline_ms=?2")?
                .execute(params![id, GONE])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The earliest deadline, if any message has one.
    pub fn next_expiry(&self) -> Result<Option<u64>, StorageError> {
        if !available(&self.connection)? {
            return Ok(None);
        }
        let next: Option<i64> = self.connection.query_row(
            "SELECT min(deadline_ms) FROM inbox_expiry WHERE deadline_ms>=0",
            [],
            |r| r.get(0),
        )?;
        Ok(next.map(|at| at.max(0) as u64))
    }

    /// The person saw this chat up to `head_id`. Returns how many clocks started.
    pub fn seen_here(
        &mut self,
        account: &str,
        thread: &str,
        head_id: &str,
        now_ms: u64,
    ) -> Result<usize, StorageError> {
        valid_id(thread)?;
        valid_id(head_id)?;
        let tx = self.expiry_tx(account)?;
        let through: Option<i64> = tx
            .query_row(
                "SELECT timestamp_ms FROM inbox_messages WHERE thread_id=?1 AND id=?2",
                [thread, head_id],
                |r| r.get(0),
            )
            .optional()?;
        let Some(through) = through else {
            return Ok(0);
        };
        let started = read_through(&tx, thread, through, now_ms)?;
        tx.commit()?;
        Ok(started)
    }

    /// Keep a chat's setting if it is newer than the one saved. A tie changes nothing.
    /// `stated` is the setting as its message had it, for [`Self::send_setting`].
    pub fn set_chat_timer(
        &mut self,
        account: &str,
        thread: &str,
        timer: ChatTimer,
        stated: Option<&Ephemeral>,
    ) -> Result<bool, StorageError> {
        valid_id(thread)?;
        let tx = self.expiry_tx(account)?;
        let changed = keep_chat(&tx, thread, timer, stated)?;
        tx.commit()?;
        Ok(changed)
    }

    /// The setting to state on a message sent into a chat now, or None when it has none or it is
    /// off. `keys` are the IDs the chat's setting can be saved under: its thread, and for one
    /// person the account ID it was filed under before the two were matched. The newest one wins.
    ///
    /// The seconds, time and kind are those that arrived. A setting saved before they were kept
    /// is stated from what was: the seconds and whether it is "seen once", with no time.
    pub fn send_setting(
        &self,
        account: &str,
        keys: &[&str],
    ) -> Result<Option<Ephemeral>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        // One snapshot: the two tables are written together.
        let tx = self.connection.unchecked_transaction()?;
        let mut newest: Option<(&str, ChatTimer)> = None;
        for key in keys {
            if let Some(timer) = chat_timer(&tx, key)?
                && newest.is_none_or(|(_, held)| timer.set_ms > held.set_ms)
            {
                newest = Some((key, timer));
            }
        }
        let Some((key, timer)) = newest.filter(|(_, timer)| timer.lifetime_secs > 0) else {
            return Ok(None);
        };
        Ok(Some(stated_of(&tx, key)?.unwrap_or(Ephemeral {
            lifetime_secs: timer.lifetime_secs,
            set_at: None,
            kind: if timer.after_read { SEEN_ONCE_KIND } else { 0 },
        })))
    }

    pub fn chat_timer(&self, thread: &str) -> Result<Option<ChatTimer>, StorageError> {
        chat_timer(&self.connection, thread)
    }
}

/// What a timer needs to know, read without writing anything.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ExpiryPeek {
    /// A message is due, or a removed one still has files.
    pub work: bool,
    /// A "seen once" message waits to be read.
    pub waiting: bool,
    pub next_ms: Option<u64>,
    /// The setting of the chat that was asked about.
    pub chat: Option<ChatTimer>,
}

impl InboxReader {
    /// A few indexed lookups and no integrity scan: cheap enough to ask after
    /// every change. It returns no message content.
    pub fn expiry_peek(
        path: &Path,
        account: &str,
        thread: Option<&str>,
    ) -> Result<ExpiryPeek, StorageError> {
        valid_id(account)?;
        let db = reader::open_read_only(path)?;
        InboxStore::validate(&db, account, false)?;
        let mut peek = ExpiryPeek::default();
        if let Some(thread) = thread {
            peek.chat = chat_timer(&db, thread)?;
        }
        if !available(&db)? {
            return Ok(peek);
        }
        let exists = |sql: &str, value: i64| -> Result<bool, StorageError> {
            Ok(db.query_row(sql, [value], |r| r.get(0))?)
        };
        peek.work = due(&db, now_ms())?
            || exists("SELECT EXISTS(SELECT 1 FROM inbox_expiry WHERE deadline_ms=?1)", GONE)?;
        peek.waiting = exists(
            "SELECT EXISTS(SELECT 1 FROM inbox_expiry WHERE deadline_ms IS NULL AND ?1)",
            1,
        )?;
        let next: Option<i64> = db.query_row(
            "SELECT min(deadline_ms) FROM inbox_expiry WHERE deadline_ms>=0",
            [],
            |r| r.get(0),
        )?;
        peek.next_ms = next.map(|at| at.max(0) as u64);
        Ok(peek)
    }
}

#[cfg(test)]
#[path = "inbox_expiry_tests.rs"]
mod tests;
