//! Group event lines: "someone added someone", a new name, color or emoji, a missed call.
//!
//! They are stored history, not messages. One additive table, `inbox_events`, holds them apart
//! from `inbox_messages`, so nothing that reads messages (notifications, unread and read marks,
//! receipts, previews, search, reply, forward, removal, sending) can ever pick one up. Only the
//! history pages a screen shows merge the two, by the same time and ID order. The line is plain
//! text from the server and is personal data: nothing here logs or formats it.

use super::{InboxMessage, InboxStore, StorageError, error, read_progress, removals, state, validate_message};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};

pub(super) const DDL: &str = "CREATE TABLE inbox_events(message_id TEXT NOT NULL UNIQUE,thread_id TEXT NOT NULL,timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0),sender_id TEXT NOT NULL,body TEXT NOT NULL,PRIMARY KEY(thread_id,timestamp_ms,message_id)) STRICT, WITHOUT ROWID";

/// Most events accepted by one call.
pub const MAX_EVENTS: usize = 1_000;

pub(super) fn migrate(tx: &rusqlite::Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_events", DDL)
}

fn row(row: &rusqlite::Row<'_>) -> rusqlite::Result<InboxMessage> {
    Ok(InboxMessage {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        sender_id: row.get(2)?,
        body: row.get(3)?,
        timestamp_ms: row.get::<_, i64>(4)?.max(0) as u64,
    })
}

fn checked(found: InboxMessage) -> Result<InboxMessage, StorageError> {
    validate_message(&found).map_err(|_| error("storage_corrupt", "Invalid stored inbox event"))?;
    Ok(found)
}

/// One event of one thread.
pub(super) fn find(db: &Connection, thread: &str, id: &str) -> Result<Option<InboxMessage>, StorageError> {
    if !available(db)? {
        return Ok(None);
    }
    db.prepare_cached(
        "SELECT message_id,thread_id,sender_id,body,timestamp_ms FROM inbox_events
         WHERE message_id=?1 AND thread_id=?2",
    )?
    .query_row([id, thread], row)
    .optional()?
    .map(checked)
    .transpose()
}

/// Up to `count` events strictly beyond `(time, id)`, in page order: newest first, or oldest
/// first when `newer`. Without a boundary, the newest ones. A message always wins over an event
/// with its ID.
pub(super) fn beside(
    db: &Connection,
    thread: &str,
    boundary: Option<(i64, &str)>,
    newer: bool,
    count: usize,
) -> Result<Vec<InboxMessage>, StorageError> {
    if !available(db)? || newer && boundary.is_none() {
        return Ok(Vec::new());
    }
    let (compare, order) = if newer { (">", "ASC") } else { ("<", "DESC") };
    let range = if boundary.is_some() {
        format!("AND (timestamp_ms,message_id){compare}(?2,?3)")
    } else {
        "AND ?2 IS NULL AND ?3 IS NULL".to_owned()
    };
    let mut statement = db.prepare_cached(&format!(
        "SELECT message_id,thread_id,sender_id,body,timestamp_ms FROM inbox_events e
         WHERE thread_id=?1 {range}
         AND NOT EXISTS(SELECT 1 FROM inbox_messages m WHERE m.id=e.message_id)
         ORDER BY timestamp_ms {order},message_id {order} LIMIT ?4"
    ))?;
    let (time, id) = boundary.unzip();
    let found = statement
        .query_map(params![thread, time, id, count as i64], row)?
        .collect::<Result<Vec<_>, _>>()?;
    found.into_iter().map(checked).collect()
}

/// Which of these rows of a page are events.
pub(super) fn among<'a>(db: &Connection, ids: &'a [String]) -> Result<Vec<&'a str>, StorageError> {
    if !available(db)? {
        return Ok(Vec::new());
    }
    let mut lookup = db.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM inbox_events WHERE message_id=?1)
         AND NOT EXISTS(SELECT 1 FROM inbox_messages WHERE id=?1)",
    )?;
    let mut found = Vec::new();
    for id in ids {
        if lookup.query_row([id], |r| r.get::<_, bool>(0))? {
            found.push(id.as_str());
        }
    }
    Ok(found)
}

/// The last sign of a call that goes on in a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GroupCall {
    /// When someone last went into it.
    pub at_ms: i64,
    pub video: bool,
}

/// What a line of a group says of its call: that one goes on, or `Some(None)` that it ended. The server gives such a
/// line no kind, only its words, so this knows those of accounts in English.
fn call_said(line: &str) -> Option<Option<bool>> {
    let says = |ends: &[&str]| ends.iter().any(|end| line.ends_with(end));
    if matches!(line, "The call ended." | "The video call ended." | "The audio call ended.") {
        Some(None)
    } else if says(&[" joined the video call.", " started a video call."]) {
        Some(Some(true))
    } else if says(&[" joined the call.", " joined the audio call.", " started a call.", " started an audio call."]) {
        Some(Some(false))
    } else {
        None
    }
}

/// The call that goes on in this group, unless its last line says that it ended.
pub(super) fn call(db: &Connection, thread: &str) -> Result<Option<GroupCall>, StorageError> {
    if !available(db)? {
        return Ok(None);
    }
    let mut lines = db.prepare_cached(
        "SELECT body,timestamp_ms FROM inbox_events WHERE thread_id=?1 AND body LIKE '%call%'
         ORDER BY timestamp_ms DESC,message_id DESC LIMIT 20",
    )?;
    let mut lines = lines.query([thread])?;
    while let Some(line) = lines.next()? {
        if let Some(said) = call_said(&line.get::<_, String>(0)?) {
            let at_ms = line.get(1)?;
            return Ok(said.map(|video| GroupCall { at_ms, video }));
        }
    }
    Ok(None)
}

impl InboxStore {
    /// Keep event lines. `body` is the server's text and `sender_id` who caused it. A repeat
    /// changes nothing unless the server reworded the line. An event of a chat cleared since, or
    /// removed or withdrawn, is ignored. Returns how many rows were added or changed.
    pub fn store_events(&mut self, account: &str, events: &[InboxMessage]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if events.len() > MAX_EVENTS {
            return Err(error("input_invalid", "Too many inbox events"));
        }
        for event in events {
            validate_message(event)?;
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox events are unavailable"));
        }
        let mut changed = 0;
        for event in events {
            let refused: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox_messages WHERE id=?2)
                 OR EXISTS(SELECT 1 FROM inbox_plain_withdrawals WHERE thread_id=?1 AND message_id=?2)
                 OR EXISTS(SELECT 1 FROM inbox_plain_clears WHERE thread_id=?1 AND through_ms>=?3)",
                params![event.thread_id, event.id, event.timestamp_ms as i64],
                |r| r.get(0),
            )?;
            if refused || removals::removed_here(&tx, &event.id)?
                || super::sealed::cleared(&tx, &event.thread_id, &event.id, event.timestamp_ms as i64)? {
                continue;
            }
            let reworded = tx.execute(
                "UPDATE inbox_events SET body=?2 WHERE message_id=?1 AND body<>?2",
                params![event.id, event.body],
            )?;
            changed += reworded;
            if reworded == 0 {
                changed += tx.execute(
                    "INSERT OR IGNORE INTO inbox_events(message_id,thread_id,timestamp_ms,sender_id,body)
                     VALUES(?1,?2,?3,?4,?5)",
                    params![event.id, event.thread_id, event.timestamp_ms as i64, event.sender_id, event.body],
                )?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }
}
