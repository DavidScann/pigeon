//! Read watermarks and one-to-one receipts. A delayed screen callback must
//! never mark a newer message read. Neither typing nor message text is stored here.

use super::{InboxStore, StorageError, ThreadPeer, error, read_progress, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

const DDL: &str = "CREATE TABLE inbox_read_state(thread_id TEXT PRIMARY KEY,local_ms INTEGER NOT NULL DEFAULT 0 CHECK(local_ms>=0),seen_id TEXT,seen_by TEXT) STRICT";

/// How far each other member of a group has read, by message time.
const GROUP_DDL: &str = "CREATE TABLE inbox_group_reads(thread_id TEXT NOT NULL,contact_id TEXT NOT NULL,through_ms INTEGER NOT NULL CHECK(through_ms>0),PRIMARY KEY(thread_id,contact_id)) STRICT";
/// Most names spelled out under one message.
const NAMED_READERS: usize = 3;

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

pub struct VisibleHead {
    pub timestamp_ms: i64,
    pub changed: bool,
    pub incoming: bool,
}

/// One member's reading position in a group.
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
        let changed = advance(&tx, thread, timestamp_ms)?;
        let started = super::expiry::read_through(&tx, thread, timestamp_ms, super::expiry::now_ms())?;
        let changed = changed || started > 0;
        tx.commit()?;
        Ok(Some(VisibleHead {
            timestamp_ms,
            changed,
            incoming: sender != account,
        }))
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

    /// Record a marker only for the last outgoing message actually covered
    /// by this receipt, from the single other participant in that chat.
    pub fn note_seen(&mut self, account: &str, receipt: Receipt<'_>) -> Result<bool, StorageError> {
        let (thread, contact, encrypted) = match &receipt {
            Receipt::Plain {
                thread, contact, ..
            } => (thread.to_string(), *contact, false),
            Receipt::Encrypted { contact, ids } => {
                if ids.is_empty() || ids.len() > 50 {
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
        let head: Option<(String, i64)> = tx
            .query_row(
                "SELECT m.id,m.timestamp_ms FROM inbox_messages m
             JOIN inbox_threads t ON t.thread_id=m.thread_id
             WHERE m.thread_id=?1 AND m.sender_id=?2 AND t.encrypted=?3 AND t.kind=?4
             ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT 1",
                params![thread, account, encrypted, if encrypted { 15 } else { 1 }],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((head, stamp)) = head else {
            return Ok(false);
        };
        let covered = match receipt {
            Receipt::Plain { through_ms, .. } => stamp > 0 && stamp <= through_ms,
            Receipt::Encrypted { ids, .. } => ids.contains(&head),
        };
        if !covered {
            return Ok(false);
        }
        let changed=tx.execute(
            "INSERT INTO inbox_read_state(thread_id,seen_id,seen_by) VALUES(?1,?2,?3)
             ON CONFLICT(thread_id) DO UPDATE SET seen_id=?2,seen_by=?3 WHERE seen_id IS NOT ?2 OR seen_by IS NOT ?3",
            params![thread,head,contact])? > 0;
        tx.commit()?;
        Ok(changed)
    }
}

/// At most one indicator per conversation, including when history is paged.
pub(super) fn seen_ids(conn: &Connection, ids: &[String]) -> Result<Vec<String>, StorageError> {
    if ids.is_empty() || !available(conn)? || !super::directory::available(conn)? {
        return Ok(Vec::new());
    }
    let placeholders = std::iter::repeat_n("?", ids.len())
        .collect::<Vec<_>>()
        .join(",");
    let mut stmt = conn.prepare(&format!(
        "SELECT m.id FROM inbox_messages m JOIN inbox_read_state r ON r.thread_id=m.thread_id AND r.seen_id=m.id
         JOIN inbox_threads t ON t.thread_id=m.thread_id
         WHERE m.id IN ({placeholders}) AND ((t.kind=15 AND t.encrypted=1) OR (t.kind=1 AND t.encrypted=0))
           AND (SELECT count(*) FROM inbox_participants p WHERE p.thread_id=m.thread_id)=2
           AND EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=m.thread_id AND p.contact_id=r.seen_by)
           AND EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=m.thread_id AND p.contact_id=m.sender_id)
           AND NOT EXISTS(SELECT 1 FROM inbox_messages newer WHERE newer.thread_id=m.thread_id
               AND newer.sender_id=m.sender_id AND (newer.timestamp_ms,newer.id)>(m.timestamp_ms,m.id))"))?;
    let rows = stmt.query_map(rusqlite::params_from_iter(ids), |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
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

/// Who has read our newest message of each group among `ids`, as one line.
/// People who left the group are not counted.
pub(super) fn group_lines(conn: &Connection, account: &str, ids: &[String]) -> Result<Vec<(String, String)>, StorageError> {
    if ids.is_empty() || !group_reads(conn)? || !super::directory::available(conn)? {
        return Ok(Vec::new());
    }
    let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
    let mut heads = conn.prepare(&format!(
        "SELECT m.id,m.thread_id,m.timestamp_ms FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
         WHERE m.id IN ({placeholders}) AND m.sender_id=? AND ((t.kind=16 AND t.encrypted=1) OR (t.kind=2 AND t.encrypted=0))
           AND NOT EXISTS(SELECT 1 FROM inbox_messages newer WHERE newer.thread_id=m.thread_id
               AND newer.sender_id=m.sender_id AND (newer.timestamp_ms,newer.id)>(m.timestamp_ms,m.id))"))?;
    let bound = ids.iter().map(String::as_str).chain([account]);
    let heads = heads
        .query_map(rusqlite::params_from_iter(bound), |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut lines = Vec::new();
    for (id, thread, at) in heads {
        // Earliest reader first; the names lead with whoever has one.
        let mut query = conn.prepare_cached(if super::nicknames::available(conn)? {
            "SELECT coalesce(n.name,c.name) FROM inbox_group_reads r
             JOIN inbox_participants p ON p.thread_id=r.thread_id AND p.contact_id=r.contact_id
             LEFT JOIN inbox_contacts c ON c.contact_id=r.contact_id
             LEFT JOIN inbox_nicknames n ON n.thread_id=r.thread_id AND n.contact_id=r.contact_id
             WHERE r.thread_id=?1 AND r.through_ms>=?2 AND r.contact_id<>?3 ORDER BY r.through_ms,r.contact_id"
        } else {
            "SELECT c.name FROM inbox_group_reads r
             JOIN inbox_participants p ON p.thread_id=r.thread_id AND p.contact_id=r.contact_id
             LEFT JOIN inbox_contacts c ON c.contact_id=r.contact_id
             WHERE r.thread_id=?1 AND r.through_ms>=?2 AND r.contact_id<>?3 ORDER BY r.through_ms,r.contact_id"
        })?;
        let readers = query
            .query_map(params![thread, at, account], |r| r.get::<_, Option<String>>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        if readers.is_empty() {
            continue;
        }
        let others: i64 = conn.query_row(
            "SELECT count(*) FROM inbox_participants WHERE thread_id=?1 AND contact_id<>?2", [&thread, account], |r| r.get(0))?;
        let names: Vec<_> = readers.iter().flatten().take(NAMED_READERS).cloned().collect();
        lines.push((id, readers_line(&names, readers.len(), others as usize)));
    }
    Ok(lines)
}
