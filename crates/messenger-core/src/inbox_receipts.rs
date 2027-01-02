//! Read watermarks and what other people's receipts say about our messages. A delayed
//! screen callback must never mark a newer message read. Neither typing nor message text
//! is stored here.

use super::{InboxStore, MessageDetail, StorageError, ThreadPeer, error, read_progress, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params, params_from_iter};
use std::collections::HashMap;

const DDL: &str = "CREATE TABLE inbox_read_state(thread_id TEXT PRIMARY KEY,local_ms INTEGER NOT NULL DEFAULT 0 CHECK(local_ms>=0),seen_id TEXT,seen_by TEXT) STRICT";

/// How far each other member of a group has read, by message time.
const GROUP_DDL: &str = "CREATE TABLE inbox_group_reads(thread_id TEXT NOT NULL,contact_id TEXT NOT NULL,through_ms INTEGER NOT NULL CHECK(through_ms>0),PRIMARY KEY(thread_id,contact_id)) STRICT";
/// How far each other person's device has received a plain chat, by message time.
const DELIVERY_DDL: &str = "CREATE TABLE inbox_delivery(thread_id TEXT NOT NULL,contact_id TEXT NOT NULL,through_ms INTEGER NOT NULL CHECK(through_ms>0),PRIMARY KEY(thread_id,contact_id)) STRICT";
/// Our encrypted messages that someone else's device has received. An encrypted receipt
/// names messages, so it says nothing about the ones around them.
const DELIVERED_DDL: &str = "CREATE TABLE inbox_delivered(message_id TEXT PRIMARY KEY) STRICT";
/// Most names spelled out under one message, and most pictures of readers.
const NAMED_READERS: usize = 3;
/// Most message IDs one receipt may name.
const MAX_RECEIPT_IDS: usize = 50;

/// Someone whose newest seen message of ours is the one that carries them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeenReader {
    pub contact_id: String,
    pub name: Option<String>,
}

fn group_reads(conn: &Connection) -> Result<bool, StorageError> {
    let sql:Option<String> = conn.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='inbox_group_reads' COLLATE NOCASE AND type IN ('table','view')",[],|r|r.get(0)).optional()?;
    match sql.as_deref() {
        None => Ok(false),
        Some(GROUP_DDL) => Ok(true),
        _ => Err(error("schema_unsupported", "Unsupported inbox group reads")),
    }
}

pub(super) fn available(conn: &Connection) -> Result<bool, StorageError> {
    let sql:Option<String> = conn.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='inbox_read_state' COLLATE NOCASE AND type IN ('table','view')",[],|r|r.get(0)).optional()?;
    match sql.as_deref() {
        None => Ok(false),
        Some(DDL) => Ok(true),
        _ => Err(error("schema_unsupported", "Unsupported inbox read state")),
    }
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    if !group_reads(tx)? {
        tx.execute_batch(GROUP_DDL)?;
    }
    for (name, ddl) in [("inbox_delivery", DELIVERY_DDL), ("inbox_delivered", DELIVERED_DDL)] {
        if !super::state::exact(tx, name, ddl)? {
            tx.execute_batch(ddl)?;
        }
    }
    Ok(())
}

/// Clear only counters covered by a local or remote watermark. A second
/// delivery of the same thread row must not bring the unread badge back.
pub(super) fn covered(conn: &Connection, thread: &str, at: u64) -> Result<bool, StorageError> {
    if at == 0 {
        return Ok(false);
    }
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM inbox_read_state WHERE thread_id=?1 AND local_ms>=?2)",
        params![thread, at as i64],
        |r| r.get(0),
    )?)
}

fn advance(tx: &Transaction<'_>, thread: &str, at: i64) -> Result<bool, StorageError> {
    if at <= 0 {
        return Ok(false);
    }
    let recorded = tx.execute(
        "INSERT INTO inbox_read_state(thread_id,local_ms)
        SELECT thread_id,?2 FROM inbox_threads WHERE thread_id=?1
        ON CONFLICT(thread_id) DO UPDATE SET local_ms=?2 WHERE local_ms<?2",
        params![thread, at],
    )?;
    Ok(tx.execute(
        "UPDATE inbox_threads SET unread_count=0
        WHERE thread_id=?1 AND last_activity_ms<=?2 AND unread_count>0",
        params![thread, at],
    )? > 0 || recorded > 0)
}

/// An answer of ours, sent from any device, means that what came before it was read. It moves a
/// known read position forward, and never starts one: old history would then count as unread.
/// Looks at one message, or at the newest of ours in the chat.
pub(super) fn answered(conn: &Connection, thread: &str, id: Option<&str>) -> Result<(), StorageError> {
    if !available(conn)? {
        return Ok(());
    }
    let at: Option<i64> = conn.prepare_cached(
        "SELECT max(timestamp_ms) FROM inbox_messages WHERE thread_id=?1 AND (?2 IS NULL OR id=?2)
         AND sender_id=(SELECT account FROM inbox_meta WHERE singleton=1)")?
        .query_row(params![thread, id], |r| r.get(0))?;
    let Some(at) = at.filter(|at| *at > 0) else { return Ok(()) };
    let moved = conn.prepare_cached(
        "UPDATE inbox_read_state SET local_ms=?2 WHERE thread_id=?1 AND local_ms>0 AND local_ms<?2")?
        .execute(params![thread, at])?;
    if moved > 0 && super::threads_schema(conn)?.is_some() {
        conn.prepare_cached("UPDATE inbox_threads SET unread_count=0
            WHERE thread_id=?1 AND last_activity_ms<=?2 AND unread_count>0")?
            .execute(params![thread, at])?;
    }
    Ok(())
}

/// A message comes along with the activity it causes, or right after it.
const ARRIVES_MS: i64 = 10_000;

/// How far a chat is read once its newest message, at `head_ms`, was seen. A reaction and a line such as
/// "Ada named the group" move the activity of a plain chat past that message, and the server counts them
/// as unread. A saved reaction carries the time of its message, not its own, so that there is one has to
/// do. A message that was unsent at once, or a reaction to someone else, leaves nothing here to explain the
/// activity. So only what is a few seconds old may be a message still to come, and stays unread.
fn seen_through(conn: &Connection, account: &str, thread: &str, head_ms: i64) -> Result<i64, StorageError> {
    let activity: Option<i64> = conn.query_row(
        "SELECT last_activity_ms FROM inbox_threads WHERE thread_id=?1 AND encrypted=0 AND last_activity_ms>?2",
        params![thread, head_ms], |r| r.get(0)).optional()?;
    let Some(activity) = activity else { return Ok(head_ms) };
    let explained = activity.saturating_add(ARRIVES_MS) < i64::try_from(super::expiry::now_ms()).unwrap_or(i64::MAX)
        || super::events::available(conn)? && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_events WHERE thread_id=?1 AND timestamp_ms=?2)",
            params![thread, activity], |r| r.get(0))?
        || super::state::available(conn)? && conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_reactions r JOIN inbox_messages m ON m.id=r.message_id
             WHERE m.thread_id=?1 AND m.sender_id=?2 AND r.sender_id<>?2 AND r.emoji<>'')",
            params![thread, account], |r| r.get(0))?;
    Ok(if explained { activity } else { head_ms })
}

pub struct VisibleHead {
    /// What was seen reaches to here: the message's time, or later. See [`seen_through`].
    pub timestamp_ms: i64,
    pub changed: bool,
    pub incoming: bool,
}

/// One person's position in a chat: how far they have read a group, or received a chat.
pub struct GroupRead {
    pub thread: String,
    pub contact: String,
    pub through_ms: i64,
}

/// What established that the peer saw an outgoing message.
pub enum Receipt<'a> {
    Plain {
        thread: &'a str,
        contact: &'a str,
        through_ms: i64,
    },
    Encrypted {
        contact: &'a str,
        ids: &'a [String],
    },
}

impl InboxStore {
    fn receipt_tx(&mut self, account: &str) -> Result<Transaction<'_>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? || super::threads_schema(&tx)?.is_none() {
            return Err(error(
                "schema_unsupported",
                "Inbox read state is unavailable",
            ));
        }
        Ok(tx)
    }

    /// Return None when the on-screen head has been replaced or the thread is unknown.
    pub fn view_head(
        &mut self,
        account: &str,
        thread: &str,
        id: &str,
    ) -> Result<Option<VisibleHead>, StorageError> {
        valid_id(thread)?;
        valid_id(id)?;
        let tx = self.receipt_tx(account)?;
        let latest: Option<(String, String, i64)> = tx
            .query_row(
                "SELECT m.id,m.sender_id,m.timestamp_ms FROM inbox_messages m
             JOIN inbox_threads t ON t.thread_id=m.thread_id
             WHERE m.thread_id=?1 ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT 1",
                [thread],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((head, sender, timestamp_ms)) = latest else {
            return Ok(None);
        };
        if head != id || timestamp_ms <= 0 {
            return Ok(None);
        }
        let through = seen_through(&tx, account, thread, timestamp_ms)?;
        let changed = advance(&tx, thread, through)?;
        let started = super::expiry::read_through(&tx, thread, timestamp_ms, super::expiry::now_ms())?;
        let changed = changed || started > 0;
        tx.commit()?;
        Ok(Some(VisibleHead {
            timestamp_ms: through,
            changed,
            incoming: sender != account,
        }))
    }

    /// How far the account is told an encrypted chat is read once its newest message, at `head_ms`,
    /// was seen. Encrypted messages carry whole seconds and the chat's activity on the server
    /// milliseconds, so the message's own time would leave the chat unread. Later activity counts
    /// too, under the rule of [`seen_through`], but only when `caught_up`: until then a message may
    /// be waiting for the encrypted connection.
    pub fn encrypted_read_through(&self, thread: &str, head_ms: i64, caught_up: bool) -> Result<i64, StorageError> {
        valid_id(thread)?;
        let second = head_ms - head_ms.rem_euclid(1000) + 999;
        let settled = i64::try_from(super::expiry::now_ms()).unwrap_or(i64::MAX).saturating_sub(ARRIVES_MS);
        let activity: Option<i64> = self.connection.query_row(
            "SELECT last_activity_ms FROM inbox_threads WHERE thread_id=?1 AND encrypted=1 AND last_activity_ms<?2",
            params![thread, settled], |r| r.get(0)).optional()?;
        Ok(activity.filter(|_| caught_up).map_or(second, |at| at.max(second)))
    }

    /// A read on a different device only updates this device. No echo to the server.
    pub fn sync_read(
        &mut self,
        account: &str,
        thread: &str,
        at: i64,
    ) -> Result<bool, StorageError> {
        valid_id(thread)?;
        let tx = self.receipt_tx(account)?;
        let changed = advance(&tx, thread, at)?;
        tx.commit()?;
        Ok(changed)
    }

    /// Apply a batch of the viewer's own read positions in one transaction.
    /// Skip absent threads and do not queue any receipt for the peer.
    pub fn sync_read_marks(&mut self, account: &str, marks: &[(String, i64)]) -> Result<usize, StorageError> {
        if marks.len() > super::MAX_DIRECTORY_UPDATES {
            return Err(error("input_invalid", "Too many read positions"));
        }
        let tx = self.receipt_tx(account)?;
        let mut changed = 0;
        for (thread, stamp) in marks {
            valid_id(thread)?;
            if advance(&tx,thread,*stamp)? { changed += 1; }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Move other members' reading positions forward, in one transaction. Skips
    /// anything that is not a group, or not about a listed member other than us.
    pub fn note_group_reads(&mut self, account: &str, reads: &[GroupRead]) -> Result<usize, StorageError> {
        if reads.len() > super::MAX_DIRECTORY_UPDATES {
            return Err(error("input_invalid", "Too many read positions"));
        }
        let tx = self.receipt_tx(account)?;
        let mut changed = 0;
        for read in reads {
            valid_id(&read.thread)?;
            valid_id(&read.contact)?;
            if read.through_ms <= 0 || read.contact == account {
                continue;
            }
            changed += tx.prepare_cached(
                "INSERT INTO inbox_group_reads(thread_id,contact_id,through_ms)
                 SELECT p.thread_id,p.contact_id,?3 FROM inbox_participants p JOIN inbox_threads t ON t.thread_id=p.thread_id
                 WHERE p.thread_id=?1 AND p.contact_id=?2 AND ((t.kind=16 AND t.encrypted=1) OR (t.kind=2 AND t.encrypted=0))
                 ON CONFLICT(thread_id,contact_id) DO UPDATE SET through_ms=?3 WHERE through_ms<?3")?
                .execute(params![read.thread, read.contact, read.through_ms])?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// The same, from an encrypted receipt that names our messages instead of a time.
    pub fn note_group_read_ids(&mut self, account: &str, thread: &str, contact: &str, ids: &[String]) -> Result<bool, StorageError> {
        if ids.is_empty() || ids.len() > 50 {
            return Ok(false);
        }
        let mut through_ms = 0;
        for id in ids {
            if let Some(m) = self.message(id)? && m.thread_id == thread && m.sender_id == account {
                through_ms = through_ms.max(i64::try_from(m.timestamp_ms).unwrap_or(0));
            }
        }
        let read = GroupRead { thread: thread.to_owned(), contact: contact.to_owned(), through_ms };
        Ok(self.note_group_reads(account, &[read])? > 0)
    }

    /// Move other people's delivery positions in plain chats forward, in one transaction.
    /// Skips anything that is not a plain chat, or not about a listed participant other than
    /// us. Kept by time, so a position may arrive before the messages it covers.
    pub fn note_delivery(&mut self, account: &str, marks: &[GroupRead]) -> Result<usize, StorageError> {
        if marks.len() > super::MAX_DIRECTORY_UPDATES {
            return Err(error("input_invalid", "Too many delivery positions"));
        }
        let tx = self.receipt_tx(account)?;
        let mut changed = 0;
        for mark in marks {
            valid_id(&mark.thread)?;
            valid_id(&mark.contact)?;
            if mark.through_ms <= 0 || mark.contact == account {
                continue;
            }
            changed += tx.prepare_cached(
                "INSERT INTO inbox_delivery(thread_id,contact_id,through_ms)
                 SELECT p.thread_id,p.contact_id,?3 FROM inbox_participants p JOIN inbox_threads t ON t.thread_id=p.thread_id
                 WHERE p.thread_id=?1 AND p.contact_id=?2 AND t.kind IN (1,2) AND t.encrypted=0
                 ON CONFLICT(thread_id,contact_id) DO UPDATE SET through_ms=?3 WHERE through_ms<?3")?
                .execute(params![mark.thread, mark.contact, mark.through_ms])?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// An encrypted delivery receipt from `contact`. `group` is the chat a group receipt came
    /// in; without it the chat must be the one with `contact`. Only our own saved messages there
    /// are recorded.
    pub fn note_delivered(&mut self, account: &str, group: Option<&str>, contact: &str, ids: &[String]) -> Result<bool, StorageError> {
        if ids.is_empty() || ids.len() > MAX_RECEIPT_IDS || contact == account {
            return Ok(false);
        }
        valid_id(contact)?;
        let tx = self.receipt_tx(account)?;
        let mut changed = false;
        for id in ids {
            changed |= tx.prepare_cached(
                "INSERT OR IGNORE INTO inbox_delivered(message_id)
                 SELECT m.id FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
                 JOIN inbox_participants p ON p.thread_id=m.thread_id AND p.contact_id=?2
                 WHERE m.id=?1 AND m.sender_id=?3 AND t.encrypted=1 AND CASE WHEN ?4 IS NULL
                     THEN t.kind=15 AND (SELECT count(*) FROM inbox_participants q WHERE q.thread_id=m.thread_id)=2
                         AND EXISTS(SELECT 1 FROM inbox_participants me WHERE me.thread_id=m.thread_id AND me.contact_id=?3)
                     ELSE t.kind=16 AND m.thread_id=?4 END")?
                .execute(params![id, contact, account, group])? > 0;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Move the one-to-one Seen marker to the newest outgoing message this receipt covers,
    /// never back, when it is from the single other participant in that chat.
    pub fn note_seen(&mut self, account: &str, receipt: Receipt<'_>) -> Result<bool, StorageError> {
        let (thread, contact, encrypted) = match &receipt {
            Receipt::Plain {
                thread, contact, ..
            } => (thread.to_string(), *contact, false),
            Receipt::Encrypted { contact, ids } => {
                if ids.is_empty() || ids.len() > MAX_RECEIPT_IDS {
                    return Ok(false);
                }
                let Some(thread) = ids.iter().find_map(|id| {
                    self.message(id)
                        .ok()
                        .flatten()
                        .filter(|m| m.sender_id == account)
                        .map(|m| m.thread_id)
                }) else {
                    return Ok(false);
                };
                (thread, *contact, true)
            }
        };
        if contact == account {
            return Ok(false);
        }
        if encrypted {
            if !matches!(self.encrypted_peer(account,&thread)?,ThreadPeer::Peer(p) if p==contact) {
                return Ok(false);
            }
        } else if !self
            .call_target(account, &thread)?
            .is_some_and(|t| !t.encrypted && t.peer == contact)
        {
            return Ok(false);
        }
        let tx = self.receipt_tx(account)?;
        let (kind, through_ms, named) = match receipt {
            Receipt::Plain { through_ms, .. } => (1, through_ms, None),
            Receipt::Encrypted { ids, .. } => (15, i64::MAX, Some(ids)),
        };
        let mut newest = tx.prepare(
            "SELECT m.timestamp_ms,m.id FROM inbox_messages m
             JOIN inbox_threads t ON t.thread_id=m.thread_id
             WHERE m.thread_id=?1 AND m.sender_id=?2 AND t.encrypted=?3 AND t.kind=?4
               AND m.timestamp_ms>0 AND m.timestamp_ms<=?5 AND (?6 IS NULL OR m.id=?6)
             ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT 1")?;
        let mut covered: Option<(i64, String)> = None;
        let wanted: Vec<Option<&String>> = named.map_or_else(|| vec![None], |ids| ids.iter().map(Some).collect());
        for id in wanted {
            let found = newest
                .query_row(params![thread, account, encrypted, kind, through_ms, id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            covered = covered.max(found);
        }
        drop(newest);
        let Some((stamp, id)) = covered else {
            return Ok(false);
        };
        let changed=tx.execute(
            "INSERT INTO inbox_read_state(thread_id,seen_id,seen_by) VALUES(?1,?2,?3)
             ON CONFLICT(thread_id) DO UPDATE SET seen_id=?2,seen_by=?3
             WHERE (seen_id IS NOT ?2 OR seen_by IS NOT ?3) AND NOT EXISTS(SELECT 1 FROM inbox_messages old
                 WHERE old.id=inbox_read_state.seen_id AND (old.timestamp_ms,old.id)>(?4,?2))",
            params![thread,id,contact,stamp])? > 0;
        tx.commit()?;
        Ok(changed)
    }
}

fn readers_line(names: &[String], readers: usize, others: usize) -> String {
    if readers == others && others > 1 {
        return "Seen by everyone".into();
    }
    let rest = readers - names.len();
    let mut parts = names.to_vec();
    match rest {
        0 => {}
        1 if names.is_empty() => parts.push("1 person".into()),
        n if names.len() == 1 => return format!("Seen by {}, {n} more", names[0]),
        1 => parts.push("1 other".into()),
        n if names.is_empty() => parts.push(format!("{n} people")),
        n => parts.push(format!("{n} others")),
    }
    let last = parts.pop().unwrap_or_default();
    if parts.is_empty() { format!("Seen by {last}") } else { format!("Seen by {} and {last}", parts.join(", ")) }
}

struct Placed {
    id: String,
    own: bool,
    thread: String,
    at: i64,
    delivered: bool,
}

struct Reading {
    thread: String,
    contact: String,
    at: i64,
    group: bool,
    name: Option<String>,
    others: usize,
    /// The newest message on this page or later that they have read or wrote, whoever sent it.
    last: Option<String>,
}

fn placeholders(from: usize, count: usize) -> String {
    (from..from + count).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",")
}

/// What receipts say about the messages among `ids`: whose pictures go under them, and of the
/// account's own also delivered, seen and who read it in a group. Two queries for a whole page: one
/// for its messages, one for how far the others in those chats have read. An unsent message has none.
pub(super) fn fill(conn: &Connection, account: &str, ids: &[String], found: &mut HashMap<String, MessageDetail>)
    -> Result<(), StorageError> {
    if ids.is_empty() || super::threads_schema(conn)?.is_none() {
        return Ok(());
    }
    let (seen, groups, people) = (available(conn)?, group_reads(conn)?, super::directory::available(conn)?);
    let mut evidence = vec!["0"];
    if super::state::exact(conn, "inbox_delivered", DELIVERED_DDL)? {
        evidence.push("t.encrypted=1 AND EXISTS(SELECT 1 FROM inbox_delivered d WHERE d.message_id=m.id)");
    }
    if super::state::exact(conn, "inbox_delivery", DELIVERY_DDL)? {
        evidence.push("t.encrypted=0 AND EXISTS(SELECT 1 FROM inbox_delivery d
            WHERE d.thread_id=m.thread_id AND d.contact_id<>?1 AND d.through_ms>=m.timestamp_ms)");
    }
    // Someone who read it and then left the group still received it.
    if groups {
        evidence.push("EXISTS(SELECT 1 FROM inbox_group_reads g
            WHERE g.thread_id=m.thread_id AND g.contact_id<>?1 AND g.through_ms>=m.timestamp_ms)");
    }
    let page = conn.prepare(&format!(
        "SELECT m.id,m.thread_id,m.timestamp_ms,m.sender_id=?1,m.sender_id=?1 AND ({}) FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
         WHERE m.id IN ({}) AND ((t.kind IN (15,16) AND t.encrypted=1) OR (t.kind IN (1,2) AND t.encrypted=0))",
        evidence.iter().map(|one| format!("({one})")).collect::<Vec<_>>().join(" OR "),
        placeholders(2, ids.len())))?
        .query_map(params_from_iter(std::iter::once(account).chain(ids.iter().map(String::as_str))), |r| {
            Ok(Placed { id: r.get(0)?, thread: r.get(1)?, at: r.get(2)?, own: r.get(3)?, delivered: r.get(4)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let readings = if page.is_empty() || !people { Vec::new() } else { readings(conn, account, &page, seen, groups)? };
    for message in page {
        if found.get(&message.id).is_some_and(|detail| detail.unsent) {
            continue;
        }
        let read: Vec<&Reading> = readings.iter().filter(|r| message.own && r.thread == message.thread && r.at >= message.at).collect();
        let here: Vec<&Reading> = readings.iter().filter(|r| r.last.as_deref() == Some(message.id.as_str())).collect();
        if read.is_empty() && here.is_empty() && !message.delivered {
            continue;
        }
        let detail = found.entry(message.id.clone()).or_default();
        detail.delivered = message.own;
        detail.seen = !read.is_empty();
        if let Some(first) = read.first().filter(|r| r.group) {
            let names: Vec<_> = read.iter().filter_map(|r| r.name.clone()).take(NAMED_READERS).collect();
            detail.seen_by = Some(readers_line(&names, read.len(), first.others));
        }
        for reading in here {
            if detail.readers.len() < NAMED_READERS {
                detail.readers.push(SeenReader { contact_id: reading.contact.clone(), name: reading.name.clone() });
            } else {
                detail.more_readers += 1;
            }
        }
    }
    Ok(())
}

// On an older page, grouping every newer message makes receipt projection grow with the
// whole chat. If every other current participant wrote in the newest 100 rows, that bounded
// range already contains each one's exact latest timestamp. Otherwise retain the full
// range: a quiet member's older answer still counts. Repeating recent rows in the fallback
// cannot change max(timestamp_ms). Only single-chat pages use this shortcut.
const RECENT_WRITERS: &str = "
    WITH recent AS MATERIALIZED (
        SELECT thread_id,sender_id,timestamp_ms FROM inbox_messages
        WHERE thread_id=?3 AND timestamp_ms>=CAST(?2 AS INTEGER)
        ORDER BY timestamp_ms DESC,id DESC LIMIT 100
    ), source AS (
        SELECT thread_id,sender_id,timestamp_ms FROM recent
        UNION ALL
        SELECT thread_id,sender_id,timestamp_ms FROM inbox_messages
        WHERE thread_id=?3 AND timestamp_ms>=CAST(?2 AS INTEGER) AND EXISTS(
            SELECT 1 FROM inbox_participants p WHERE p.thread_id=?3 AND p.contact_id<>?1
            AND NOT EXISTS(SELECT 1 FROM recent r WHERE r.sender_id=p.contact_id)
        )
    )
    SELECT thread_id,sender_id,max(timestamp_ms) AS at FROM source
    WHERE sender_id<>?1 GROUP BY thread_id,sender_id";

/// How far each other person has read the chats of `page`, earliest reader first. A group is
/// read by current members; a one-to-one chat by its one other participant.
fn readings(conn: &Connection, account: &str, page: &[Placed], seen: bool, groups: bool)
    -> Result<Vec<Reading>, StorageError> {
    let mut threads: Vec<&str> = page.iter().map(|m| m.thread.as_str()).collect();
    threads.sort_unstable();
    threads.dedup();
    let chats = placeholders(3, threads.len());
    let mut arms = Vec::new();
    if groups {
        arms.push(format!(
            "SELECT r.thread_id AS thread_id,r.contact_id AS contact_id,r.through_ms AS at,0 AS wrote,1 AS grouped FROM inbox_group_reads r
             JOIN inbox_threads t ON t.thread_id=r.thread_id
             JOIN inbox_participants p ON p.thread_id=r.thread_id AND p.contact_id=r.contact_id
             WHERE r.thread_id IN ({chats}) AND ((t.kind=16 AND t.encrypted=1) OR (t.kind=2 AND t.encrypted=0))"));
    }
    if seen {
        arms.push(format!(
            "SELECT r.thread_id AS thread_id,r.seen_by AS contact_id,s.timestamp_ms AS at,0 AS wrote,0 AS grouped FROM inbox_read_state r
             JOIN inbox_messages s ON s.id=r.seen_id AND s.thread_id=r.thread_id
             JOIN inbox_threads t ON t.thread_id=r.thread_id
             JOIN inbox_participants p ON p.thread_id=r.thread_id AND p.contact_id=r.seen_by
             WHERE r.thread_id IN ({chats}) AND ((t.kind=15 AND t.encrypted=1) OR (t.kind=1 AND t.encrypted=0))
               AND (SELECT count(*) FROM inbox_participants q WHERE q.thread_id=r.thread_id)=2
               AND EXISTS(SELECT 1 FROM inbox_participants me WHERE me.thread_id=r.thread_id AND me.contact_id=?1)"));
    }
    // Whoever writes has read what stood above it, as Messenger counts it too. Their receipt may never come.
    let writers = if threads.len() == 1 {
        RECENT_WRITERS.to_owned()
    } else {
        format!("SELECT thread_id,sender_id,max(timestamp_ms) AS at FROM inbox_messages
                 WHERE thread_id IN ({chats}) AND timestamp_ms>=CAST(?2 AS INTEGER) AND sender_id<>?1 GROUP BY thread_id,sender_id")
    };
    arms.push(format!(
        "SELECT w.thread_id AS thread_id,w.sender_id AS contact_id,w.at-1 AS at,w.at AS wrote,t.kind IN (2,16) AS grouped FROM
             ({writers}) w
         JOIN inbox_threads t ON t.thread_id=w.thread_id
         JOIN inbox_participants p ON p.thread_id=w.thread_id AND p.contact_id=w.sender_id
         WHERE (t.kind IN (15,16) AND t.encrypted=1) OR (t.kind IN (1,2) AND t.encrypted=0)"));
    let (name, nickname) = if super::nicknames::available(conn)? {
        ("coalesce(n.name,c.name)", "LEFT JOIN inbox_nicknames n ON n.thread_id=x.thread_id AND n.contact_id=x.contact_id")
    } else {
        ("c.name", "")
    };
    // Nothing older than the page's oldest message can be on it.
    let oldest = page.iter().map(|m| m.at).min().unwrap_or(0).to_string();
    let bound = [account, oldest.as_str()].into_iter().chain(threads.iter().copied());
    let readings = conn.prepare(&format!(
        "SELECT x.thread_id,x.contact_id,x.at,x.grouped,{name},
            (SELECT count(*) FROM inbox_participants o WHERE o.thread_id=x.thread_id AND o.contact_id<>?1),
            (SELECT m.id FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
             WHERE m.thread_id=x.thread_id AND m.timestamp_ms<=max(x.at,x.wrote) AND m.timestamp_ms>=CAST(?2 AS INTEGER)
               AND (m.timestamp_ms<=x.at OR m.sender_id=x.contact_id) AND coalesce(s.unsent,0)=0
             ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT 1)
         FROM (SELECT thread_id,contact_id,max(at) AS at,max(wrote) AS wrote,max(grouped) AS grouped FROM ({}) GROUP BY thread_id,contact_id) x LEFT JOIN inbox_contacts c ON c.contact_id=x.contact_id {nickname}
         WHERE x.contact_id<>?1 ORDER BY max(x.at,x.wrote),x.contact_id", arms.join(" UNION ALL ")))?
        .query_map(params_from_iter(bound), |r| {
            Ok(Reading { thread: r.get(0)?, contact: r.get(1)?, at: r.get(2)?, group: r.get(3)?, name: r.get(4)?,
                others: r.get::<_, i64>(5)? as usize, last: r.get(6)? })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(readings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::StatementStatus;

    const ALL_WRITERS: &str = "SELECT thread_id,sender_id,max(timestamp_ms) AS at FROM inbox_messages
        WHERE thread_id=?3 AND timestamp_ms>=CAST(?2 AS INTEGER) AND sender_id<>?1
        GROUP BY thread_id,sender_id";

    fn history() -> Connection {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(super::super::INBOX_SCHEMA).unwrap();
        db.execute_batch(super::super::directory::PARTICIPANTS_TABLE).unwrap();
        db.execute_batch(
            "INSERT INTO inbox_participants VALUES('room','owner'),('room','peer'),('other','quiet');
             WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<8192)
             INSERT INTO inbox_messages SELECT printf('m%05d',i),'room',
                 CASE WHEN i%2=0 THEN 'owner' ELSE 'peer' END,'synthetic',i FROM seq;
             INSERT INTO inbox_messages VALUES('outsider','room','left','synthetic',8193);
             INSERT INTO inbox_messages VALUES('tie-z','room','owner','synthetic',8191);
             INSERT INTO inbox_messages VALUES('tie-a','room','peer','synthetic',8191);
             INSERT INTO inbox_messages VALUES('elsewhere','other','quiet','synthetic',9999);"
        ).unwrap();
        db
    }

    fn writers(db: &Connection, sql: &str, oldest: i64) -> (Vec<(String, i64)>, i32) {
        let mut statement = db.prepare(&format!(
            "SELECT w.sender_id,w.at FROM ({sql}) w JOIN inbox_participants p
             ON p.thread_id=w.thread_id AND p.contact_id=w.sender_id ORDER BY w.sender_id"
        )).unwrap();
        let rows = statement.query_map(params!["owner", oldest.to_string(), "room"], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap().collect::<Result<_, _>>().unwrap();
        (rows, statement.get_status(StatementStatus::VmStep))
    }

    #[test]
    fn recent_writers_keep_exact_latest_times_with_bounded_deep_page_work() {
        let db = history();
        for oldest in [0, 1, 4000, 8150, 8192, 9000] {
            assert_eq!(writers(&db, RECENT_WRITERS, oldest).0, writers(&db, ALL_WRITERS, oldest).0);
        }
        let (latest, deep) = (writers(&db, RECENT_WRITERS, 8094), writers(&db, RECENT_WRITERS, 1));
        assert_eq!(deep.0, vec![("peer".into(), 8191)]);
        assert!(deep.1 > 0 && deep.1 <= latest.1 * 2, "{} vs {} instructions", latest.1, deep.1);
        let full = writers(&db, ALL_WRITERS, 1).1;
        assert!(deep.1 * 10 < full, "{} vs {full} instructions", deep.1);
        db.execute("INSERT INTO inbox_participants VALUES('room','left')", []).unwrap();
        assert_eq!(writers(&db, RECENT_WRITERS, 1).0, vec![("left".into(), 8193), ("peer".into(), 8191)],
            "a newly current participant counts on the next read");
        assert_eq!(writers(&db, RECENT_WRITERS, 1).0, writers(&db, ALL_WRITERS, 1).0);
    }

    #[test]
    fn a_quiet_member_falls_back_to_the_complete_history_range() {
        let db = history();
        db.execute_batch(
            "INSERT INTO inbox_participants VALUES('room','quiet');
             INSERT INTO inbox_messages VALUES('old-answer','room','quiet','synthetic',42);"
        ).unwrap();
        for oldest in [0, 1, 42, 43, 8150, 9000] {
            assert_eq!(writers(&db, RECENT_WRITERS, oldest).0, writers(&db, ALL_WRITERS, oldest).0);
        }
        assert_eq!(writers(&db, RECENT_WRITERS, 1).0, vec![("peer".into(), 8191), ("quiet".into(), 42)]);
        db.execute("DELETE FROM inbox_messages WHERE id='old-answer'", []).unwrap();
        assert_eq!(writers(&db, RECENT_WRITERS, 1).0, writers(&db, ALL_WRITERS, 1).0,
            "a current member need not have written at all");
    }
}
