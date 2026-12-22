//! Literal search on the existing append-only inbox, without schema changes.

use super::{INBOX_SCHEMA, InboxMessage, MessageRef, StorageError, valid_id};
use rusqlite::{Connection, ToSql, params, params_from_iter};
use std::collections::{BTreeMap, HashSet};

#[cfg(test)]
#[path = "inbox_search_tests.rs"]
mod tests;

// Bound both the cost of preparing a compound statement and the number of
// index cursors held by SQLite. Many short threads use the global key sort.
const MAX_THREADS: usize = 64;
// Once an ordered search has inspected this many messages without filling
// a page, a sequential pass costs less than merging long, sparse ranges.
const PREFIX: usize = 512;
const BY_ROWID: &str =
    "SELECT id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages WHERE rowid=?1";
const GLOBAL: &str = "SELECT rowid FROM inbox_messages
    WHERE rowid<=?1 AND (?2 IS NULL OR (timestamp_ms,id)<(?2,?3))
    ORDER BY timestamp_ms DESC,id DESC";

// Jump from each distinct thread to the next using the leftmost index column.
// Do not filter by ceiling here. An extra thread added later is harmless
// because each message range checks the original snapshot's rowid ceiling.
const THREAD_IDS: &str = "WITH RECURSIVE ids(id) AS (
    SELECT (SELECT thread_id FROM inbox_messages ORDER BY thread_id LIMIT 1)
    UNION ALL
    SELECT (SELECT thread_id FROM inbox_messages WHERE thread_id>ids.id ORDER BY thread_id LIMIT 1)
    FROM ids WHERE id IS NOT NULL LIMIT ?1
) SELECT id FROM ids";

fn standard_order(db: &Connection) -> Result<bool, StorageError> {
    // The bounded scans assume the original unique ID, binary text ordering,
    // non-null keys and the existing thread/time/ID index. Preserve the old
    // read and validation order on legacy or partially rebuilt databases.
    let mut query = db.prepare(
        "SELECT sql FROM sqlite_schema
        WHERE name IN ('inbox_thread_messages','inbox_messages')",
    )?;
    let mut rows = query.query([])?;
    let mut count = 0;
    while let Some(row) = rows.next()? {
        let Ok(sql) = row.get_ref(0)?.as_str() else {
            return Ok(false);
        };
        if !INBOX_SCHEMA.split_terminator(';').any(|s| s.trim() == sql) {
            return Ok(false);
        }
        count += 1;
    }
    // Rust string comparisons use UTF-8, including for equal timestamps.
    Ok(
        count == 2
            && db.pragma_query_value(None, "encoding", |r| r.get::<_, String>(0))? == "UTF-8",
    )
}

fn indexed_threads(db: &Connection) -> Result<Vec<String>, StorageError> {
    let mut query = db.prepare(THREAD_IDS)?;
    let mut rows = query.query([MAX_THREADS as i64 + 1])?;
    let mut threads = Vec::new();
    while let Some(row) = rows.next()? {
        let value = row.get_ref(0)?;
        if value == rusqlite::types::ValueRef::Null {
            break;
        }
        // Preserve the global scan's validation order on a malformed database.
        let Ok(id) = value.as_str() else {
            return Ok(Vec::new());
        };
        if threads.len() == MAX_THREADS || valid_id(id).is_err() {
            return Ok(Vec::new());
        }
        threads.push(id.to_owned());
    }
    Ok(threads)
}

fn keys(count: usize, continued: bool) -> String {
    if count == 0 {
        return GLOBAL.to_owned();
    }
    // All IDs are parameters. The merge needs only the rowid and order keys.
    let mut sql = String::new();
    for i in 0..count {
        if i != 0 {
            sql.push_str(" UNION ALL ");
        }
        sql.push_str(
            "SELECT rowid,timestamp_ms,id FROM inbox_messages WHERE rowid<=?1 AND thread_id=?",
        );
        sql.push_str(&(i + 4).to_string());
        if continued {
            sql.push_str(" AND (timestamp_ms,id)<(?2,?3)");
        }
    }
    sql.push_str(" ORDER BY timestamp_ms DESC,id DESC");
    sql
}

pub(super) fn collect(
    db: &Connection,
    ceiling: i64,
    anchor: Option<(i64, &str)>,
    needle: &str,
    titled: &HashSet<String>,
    limit: usize,
    messages: &mut Vec<InboxMessage>,
) -> Result<bool, StorageError> {
    let search = Search {
        db,
        ceiling,
        needle,
        titled,
        limit,
    };
    if ceiling > PREFIX as i64 && standard_order(db)? {
        if let Some(more) = search.ordered(anchor, messages, true)? {
            return Ok(more);
        }
        // An out-of-order read encountered damaged data. The original scanner
        // will validate in order, stopping exactly at the first extra match.
        messages.clear();
    }
    // Small inboxes avoid the schema probe and compound statement entirely.
    Ok(search
        .ordered(anchor, messages, false)?
        .expect("ordered scan has no fallback"))
}

struct Search<'a> {
    db: &'a Connection,
    ceiling: i64,
    needle: &'a str,
    /// Messages whose card title matches, found once for the whole search.
    titled: &'a HashSet<String>,
    limit: usize,
}

impl Search<'_> {
    fn ordered(
        &self,
        anchor: Option<(i64, &str)>,
        messages: &mut Vec<InboxMessage>,
        bounded: bool,
    ) -> Result<Option<bool>, StorageError> {
        let Self {
            db,
            ceiling,
            needle,
            titled,
            limit,
        } = *self;
        let threads = if bounded {
            indexed_threads(db)?
        } else {
            Vec::new()
        };
        let (time, id) = anchor.unzip();
        let mut args: Vec<&dyn ToSql> = vec![&ceiling, &time, &id];
        args.extend(threads.iter().map(|s| s as &dyn ToSql));
        let mut sql = keys(threads.len(), anchor.is_some());
        if bounded && threads.is_empty() {
            sql.push_str(&format!(" LIMIT {PREFIX}"));
        }
        let mut statement = db.prepare(&sql)?;
        let mut lookup = db.prepare(BY_ROWID)?;
        let mut rows = statement.query(params_from_iter(args))?;
        let mut seen = 0;
        while let Some(row) = rows.next()? {
            let mut result = lookup.query([row.get::<_, i64>(0)?])?;
            let message = MessageRef::checked_row(
                result.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?,
            )?;
            let boundary = (message.timestamp_ms as i64, message.id);
            if message.body.to_lowercase().contains(needle) || titled.contains(message.id) {
                if messages.len() == limit {
                    return Ok(Some(true));
                }
                messages.push(message.into_owned());
            }
            seen += 1;
            if bounded && seen == PREFIX {
                drop(rows);
                return self.remaining(boundary, messages);
            }
        }
        Ok(Some(false))
    }

    // Stream the remaining bodies once and retain only the best keys.
    // The full message bodies never enter the candidate map.
    fn remaining(
        &self,
        boundary: (i64, &str),
        messages: &mut Vec<InboxMessage>,
    ) -> Result<Option<bool>, StorageError> {
        let Self {
            db,
            ceiling,
            needle,
            titled,
            limit,
        } = *self;
        let needed = limit - messages.len();
        let mut best: BTreeMap<(u64, String), i64> = BTreeMap::new();
        let mut statement = db.prepare(
            "SELECT id,thread_id,sender_id,body,timestamp_ms,rowid FROM inbox_messages
            WHERE rowid<=?1 AND (timestamp_ms,id)<(?2,?3)",
        )?;
        let mut rows = statement.query(params![ceiling, boundary.0, boundary.1])?;
        while let Some(row) = rows.next()? {
            let Ok(message) = MessageRef::checked_row(row) else {
                return Ok(None);
            };
            if best.len() > needed {
                let (time, id) = best.first_key_value().unwrap().0;
                if (message.timestamp_ms, message.id) <= (*time, id.as_str()) {
                    continue;
                }
            }
            if message.body.to_lowercase().contains(needle) || titled.contains(message.id) {
                best.insert((message.timestamp_ms, message.id.to_owned()), row.get(5)?);
                if best.len() > needed + 1 {
                    best.pop_first();
                }
            }
        }
        let more = best.len() > needed;
        let mut lookup = db.prepare(BY_ROWID)?;
        for rid in best.into_values().rev().take(needed) {
            let mut rows = lookup.query([rid])?;
            messages.push(
                MessageRef::checked_row(rows.next()?.ok_or(rusqlite::Error::QueryReturnedNoRows)?)?
                    .into_owned(),
            );
        }
        Ok(Some(more))
    }
}
