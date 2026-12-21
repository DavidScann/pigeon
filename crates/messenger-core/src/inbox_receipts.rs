//! Read watermarks and one-to-one receipts. A delayed screen callback must
//! never mark a newer message read. Neither typing nor message text is stored here.

use super::{InboxStore, StorageError, ThreadPeer, error, read_progress, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

const DDL: &str = "CREATE TABLE inbox_read_state(thread_id TEXT PRIMARY KEY,local_ms INTEGER NOT NULL DEFAULT 0 CHECK(local_ms>=0),seen_id TEXT,seen_by TEXT) STRICT";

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
