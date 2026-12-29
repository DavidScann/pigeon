//! Mention spans ("@Name") of stored group messages.
//!
//! One additive table, `inbox_mentions`, sits beside `inbox_messages`: which part of a saved
//! body names a person or everyone. Offsets and lengths count UTF-16 units, as Android does. A
//! span is only ever a decoration: one that no longer fits the body is ignored and the text
//! shows as saved. Who is named is personal data: nothing here logs or formats it.

use super::{InboxStore, StorageError, error, read_progress, state, threads_schema, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::HashSet;

pub(super) const DDL: &str = "CREATE TABLE inbox_mentions(message_id TEXT NOT NULL,offset_units INTEGER NOT NULL CHECK(offset_units>=0),length_units INTEGER NOT NULL CHECK(length_units>0),target TEXT NOT NULL,PRIMARY KEY(message_id,offset_units)) STRICT, WITHOUT ROWID";

/// Most spans kept for one message.
pub const MAX_MENTIONS: usize = 50;
/// Most messages one [`InboxStore::store_mentions`] call accepts.
pub const MAX_MENTION_UPDATES: usize = 1_000;
/// Most rows kept. A mention past the cap is dropped, never an error.
const MAX_ROWS: i64 = 100_000;

/// One mention in a message body.
#[derive(Clone, PartialEq, Eq)]
pub struct MentionSpan {
    pub offset: u32,
    pub length: u32,
    /// The person named; empty means everyone in the chat.
    pub target: String,
}

impl std::fmt::Debug for MentionSpan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MentionSpan").field("offset", &self.offset).field("length", &self.length).finish_non_exhaustive()
    }
}

/// The mentions of one stored message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageMentions {
    pub thread_id: String,
    pub message_id: String,
    pub spans: Vec<MentionSpan>,
}

/// A body ready to show, with the spans to emphasise in it.
pub(super) struct Presented {
    /// Only set when stored identifiers were replaced by names.
    pub body: Option<String>,
    /// Offset and length in UTF-16 units of the shown body.
    pub spans: Vec<(u32, u32)>,
    /// Whom each span names, in the same order. Empty for everyone.
    pub people: Vec<String>,
    /// The viewer is named personally.
    pub names_viewer: bool,
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_mentions", DDL)
}

/// Forget the mentions of one message that is going away.
pub(super) fn forget(tx: &Transaction<'_>, message_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.prepare_cached("DELETE FROM inbox_mentions WHERE message_id=?1")?.execute([message_id])?;
    }
    Ok(())
}

/// Forget the mentions of a whole chat. Runs before its messages are deleted.
pub(super) fn forget_thread(tx: &Transaction<'_>, thread_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.execute(
            "DELETE FROM inbox_mentions WHERE message_id IN (SELECT id FROM inbox_messages WHERE thread_id=?1)",
            [thread_id],
        )?;
    }
    Ok(())
}

/// Byte position of a UTF-16 offset, or `None` inside a surrogate pair or past the end.
fn byte_at(text: &str, units: u64) -> Option<usize> {
    let mut seen = 0u64;
    for (at, c) in text.char_indices() {
        if seen >= units {
            return (seen == units).then_some(at);
        }
        seen += c.len_utf16() as u64;
    }
    (seen == units).then_some(text.len())
}

/// The byte range of a span that lies on whole characters of `text`.
fn range(text: &str, offset: u32, length: u32) -> Option<(usize, usize)> {
    if length == 0 {
        return None;
    }
    let start = byte_at(text, u64::from(offset))?;
    let end = byte_at(text, u64::from(offset) + u64::from(length))?;
    Some((start, end))
}

fn stored(connection: &Connection, message_id: &str) -> Result<Vec<MentionSpan>, StorageError> {
    let mut query = connection.prepare_cached(
        "SELECT offset_units,length_units,target FROM inbox_mentions WHERE message_id=?1
         ORDER BY offset_units LIMIT ?2",
    )?;
    let rows = query.query_map(params![message_id, MAX_MENTIONS as i64], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?))
    })?;
    let mut spans = Vec::new();
    for row in rows {
        let (offset, length, target) = row?;
        if let (Ok(offset), Ok(length)) = (u32::try_from(offset), u32::try_from(length)) {
            spans.push(MentionSpan { offset, length, target });
        }
    }
    Ok(spans)
}

/// An edited or unsent message has new text, so its old spans no longer apply.
fn stale(connection: &Connection, message_id: &str) -> Result<bool, StorageError> {
    if !state::available(connection)? {
        return Ok(false);
    }
    Ok(connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM inbox_message_state WHERE message_id=?1
             AND (edited_at_ms IS NOT NULL OR unsent=1))",
        )?
        .query_row([message_id], |r| r.get(0))?)
}

/// Which of these messages have mentions stored, so that a page looks no further for the rest.
pub(super) fn among(connection: &Connection, ids: &[String]) -> Result<HashSet<String>, StorageError> {
    if ids.is_empty() || !available(connection)? {
        return Ok(HashSet::new());
    }
    let marks = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
    let mut query = connection
        .prepare(&format!("SELECT DISTINCT message_id FROM inbox_mentions WHERE message_id IN ({marks})"))?;
    let rows = query.query_map(rusqlite::params_from_iter(ids), |r| r.get(0))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// What to show for one message. `body` may be a shortened preview: spans past its end are
/// ignored. Encrypted messages from other clients can carry `@<id>` or `@<id>@msgr` where a
/// name belongs; those are replaced by the person's name in this chat when it is known.
pub(super) fn present(
    connection: &Connection,
    account: &str,
    thread_id: &str,
    message_id: &str,
    body: &str,
) -> Result<Option<Presented>, StorageError> {
    if !available(connection)? || stale(connection, message_id)? {
        return Ok(None);
    }
    let spans = stored(connection, message_id)?;
    if spans.is_empty() {
        return Ok(None);
    }
    let mut shown = Presented { body: None, spans: Vec::new(), people: Vec::new(), names_viewer: false };
    let mut text = String::new();
    let (mut copied, mut units) = (0usize, 0u32);
    let mut replaced = false;
    for span in spans {
        let Some((start, end)) = range(body, span.offset, span.length) else { continue };
        if start < copied {
            continue;
        }
        shown.names_viewer |= span.target == account;
        let word = &body[start..end];
        let placeholder = !span.target.is_empty()
            && word.strip_prefix('@').is_some_and(|rest| {
                rest == span.target || rest.strip_suffix("@msgr") == Some(span.target.as_str())
            });
        let name = if placeholder {
            InboxStore::name_in_thread(connection, thread_id, &span.target)?
        } else {
            None
        };
        let gap = &body[copied..start];
        text.push_str(gap);
        units += gap.encode_utf16().count() as u32;
        let word = match name {
            Some(name) => {
                replaced = true;
                format!("@{name}")
            }
            None => word.to_owned(),
        };
        let length = word.encode_utf16().count() as u32;
        shown.spans.push((units, length));
        shown.people.push(span.target);
        text.push_str(&word);
        units += length;
        copied = end;
    }
    if replaced {
        text.push_str(&body[copied..]);
        shown.body = Some(text);
    }
    Ok(Some(shown))
}

/// The text of one message for a preview or a quote, with stored identifiers shown as names.
/// Most text has no `@` and is returned without a query.
pub(super) fn named(
    connection: &Connection,
    account: &str,
    thread_id: &str,
    message_id: &str,
    body: String,
) -> Result<String, StorageError> {
    if !body.contains('@') {
        return Ok(body);
    }
    let shown = present(connection, account, thread_id, message_id, &body)?;
    Ok(shown.and_then(|shown| shown.body).unwrap_or(body))
}

impl InboxStore {
    /// Save the mentions of messages already stored in their chat. A message's spans are
    /// replaced as a whole. Returns how many messages changed.
    pub fn store_mentions(&mut self, account: &str, updates: &[MessageMentions]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_MENTION_UPDATES || updates.iter().any(|u| u.spans.len() > MAX_MENTIONS) {
            return Err(error("input_invalid", "Too many inbox mentions"));
        }
        if updates.is_empty() {
            return Ok(0);
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox mention state unavailable"));
        }
        let mut changed = 0;
        let mut total: i64 = tx.query_row("SELECT count(*) FROM inbox_mentions", [], |r| r.get(0))?;
        for update in updates {
            if valid_id(&update.thread_id).is_err() || valid_id(&update.message_id).is_err() {
                continue;
            }
            let body: Option<String> = tx
                .prepare_cached("SELECT body FROM inbox_messages WHERE id=?1 AND thread_id=?2")?
                .query_row([&update.message_id, &update.thread_id], |r| r.get(0))
                .optional()?;
            let Some(body) = body else { continue };
            if stale(&tx, &update.message_id)? {
                continue;
            }
            let mut spans: Vec<MentionSpan> = update
                .spans
                .iter()
                .filter(|span| {
                    range(&body, span.offset, span.length).is_some()
                        && (span.target.is_empty() || valid_id(&span.target).is_ok())
                })
                .cloned()
                .collect();
            spans.sort_by_key(|span| span.offset);
            let mut end = 0u64;
            spans.retain(|span| {
                let kept = u64::from(span.offset) >= end;
                if kept {
                    end = u64::from(span.offset) + u64::from(span.length);
                }
                kept
            });
            let old = stored(&tx, &update.message_id)?;
            if old == spans || total - old.len() as i64 + spans.len() as i64 > MAX_ROWS {
                continue;
            }
            forget(&tx, &update.message_id)?;
            let mut insert = tx.prepare_cached(
                "INSERT INTO inbox_mentions(message_id,offset_units,length_units,target) VALUES(?1,?2,?3,?4)",
            )?;
            for span in &spans {
                insert.execute(params![update.message_id, span.offset, span.length, span.target])?;
            }
            total += spans.len() as i64 - old.len() as i64;
            changed += 1;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Whether these people may be mentioned in this chat: it is a group, each person is one of
    /// its members, and everyone (an empty ID) is only used in a plain group.
    pub fn may_mention(&self, account: &str, thread_id: &str, targets: &[&str]) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if targets.is_empty() || targets.len() > MAX_MENTIONS || valid_id(thread_id).is_err() {
            return Ok(false);
        }
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        if threads_schema(&tx)?.is_none() {
            return Ok(false);
        }
        let kind: Option<i64> = tx
            .query_row("SELECT kind FROM inbox_threads WHERE thread_id=?1", [thread_id], |r| r.get(0))
            .optional()?;
        let Some(kind @ (2 | 16)) = kind else { return Ok(false) };
        let mut member = tx.prepare(
            "SELECT EXISTS(SELECT 1 FROM inbox_participants WHERE thread_id=?1 AND contact_id=?2)",
        )?;
        for target in targets {
            let ok = if target.is_empty() {
                kind == 2
            } else {
                member.query_row([thread_id, target], |r| r.get::<_, bool>(0))?
            };
            if !ok {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_span_counts_utf16_units_and_never_splits_a_character() {
        // "👋" is two units; "مرحبا" is one unit per letter, in logical order.
        let text = "👋 @Ana مرحبا";
        assert_eq!(range(text, 3, 4).map(|(a, b)| &text[a..b]), Some("@Ana"));
        assert_eq!(range(text, 8, 5).map(|(a, b)| &text[a..b]), Some("مرحبا"));
        assert_eq!(range(text, 1, 2), None, "starts inside the emoji");
        assert_eq!(range(text, 0, 1), None, "ends inside the emoji");
        assert_eq!(range(text, 12, 2), None, "past the end");
        assert_eq!(range(text, 3, 0), None);
        assert_eq!(range(text, u32::MAX, u32::MAX), None);
    }
}
