//! What the answer to a message search holds: messages of one chat, or chats.
//!
//! The column positions were read from one public protocol source and from Meta's Android app, and
//! seen live December 25, 2026:
//!
//! | `insertMessageSearchResult` | | `updateMessageSearchQueryStatus` | |
//! | --- | --- | --- | --- |
//! | 0 | query | 0 | query |
//! | 1 | result index | 1 | search type |
//! | 2 | thread key | 2 | status |
//! | 5 | sender name | 3 | has more |
//! | 6 | message ID | 4 | next page cursor |
//! | 7 | timestamp in ms | 5 | thread key |
//! | 8 | snippet | | |
//! | 9 | picture URL (not read) | | |
//! | 11, 12 | highlight offset, length (not read) | | |
//! | 13 | matches in the chat | | |
//!
//! In a search of all chats each row is a chat: 5 is its name, 6 is null unless one message matches,
//! 8 is then its text, and the status row names no chat.
//!
//! A row that does not check out is skipped and counted. A readable row for
//! another query or chat is ignored and counted apart. Neither rejects the
//! response. Rows stay [`Record::Unhandled`] in [`super::records`].

use super::{Record, Value};
use std::{collections::HashSet, fmt};

pub const INSERT_MESSAGE_SEARCH_RESULT: &str = "insertMessageSearchResult";
pub const UPDATE_MESSAGE_SEARCH_QUERY_STATUS: &str = "updateMessageSearchQueryStatus";
/// Local caps, not protocol limits.
pub const MAX_MESSAGE_HITS: usize = 100;
const MAX_ID_BYTES: usize = 512;
const MAX_SENDER_BYTES: usize = 256;
const MAX_SNIPPET_BYTES: usize = 4_096;
const MAX_CURSOR_BYTES: usize = crate::gateway::search::MAX_CURSOR_BYTES;

/// One matching message. Everything in it is private, so `Debug` shows nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageHit {
    pub message_id: String,
    pub timestamp_ms: i64,
    pub sender: Option<String>,
    /// Part of the text around the match. It is not the message.
    pub snippet: String,
}

impl fmt::Debug for MessageHit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MessageHit")
    }
}

/// A chat with matching messages. Everything in it is private, so `Debug` shows nothing.
#[derive(Clone, PartialEq, Eq)]
pub struct ChatHits {
    pub thread_key: i64,
    /// Of the newest match.
    pub timestamp_ms: i64,
    pub name: Option<String>,
    /// How many messages match, at least 1.
    pub count: i64,
    /// The message and part of its text, when only one matches.
    pub only: Option<(String, String)>,
}

impl fmt::Debug for ChatHits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ChatHits")
    }
}

/// What one answer says about one query, in one chat or in all.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct MessageSearchPage {
    /// In server order, without repeats.
    pub hits: Vec<MessageHit>,
    /// In place of `hits` when all chats were searched.
    pub chats: Vec<ChatHits>,
    /// Set only when the server said there is more and gave a usable cursor.
    pub next_cursor: Option<String>,
    /// Whether a status row for this query and chat was read.
    pub status_seen: bool,
    /// Search rows that could not be read.
    pub unreadable: usize,
    /// Readable search rows for another query or chat.
    pub unrelated: usize,
}

impl MessageSearchPage {
    /// Whether the answer says anything about this search. Without this it
    /// must not be read as "nothing found".
    pub fn answered(&self) -> bool {
        self.status_seen || !self.hits.is_empty() || !self.chats.is_empty()
    }
}

impl fmt::Debug for MessageSearchPage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageSearchPage")
            .field("hits", &self.hits.len())
            .field("chats", &self.chats.len())
            .field("more", &self.next_cursor.is_some())
            .field("status_seen", &self.status_seen)
            .field("unreadable", &self.unreadable)
            .field("unrelated", &self.unrelated)
            .finish()
    }
}

/// Whether this record is a search result or status row, readable or not.
pub fn is_message_search_row(record: &Record) -> bool {
    matches!(record, Record::Unhandled { name, .. }
        if name == INSERT_MESSAGE_SEARCH_RESULT || name == UPDATE_MESSAGE_SEARCH_QUERY_STATUS)
}

/// The rows of one response that belong to `query` in chat `thread_key`, or in all chats.
pub fn message_search_page(records: &[Record], query: &str, thread_key: Option<i64>) -> MessageSearchPage {
    let mut page = MessageSearchPage::default();
    let mut seen = HashSet::new();
    for record in records {
        let Record::Unhandled { name, args } = record else {
            continue;
        };
        let column = |index: usize| args.get(index).unwrap_or(&Value::Undefined);
        let thread_column = match name.as_str() {
            INSERT_MESSAGE_SEARCH_RESULT => 2,
            UPDATE_MESSAGE_SEARCH_QUERY_STATUS => 5,
            _ => continue,
        };
        let of_thread = column(thread_column).as_i64();
        let Some(of_query) = column(0).as_str().filter(|_| thread_key.is_none() || of_thread.is_some()) else {
            page.unreadable += 1;
            continue;
        };
        if of_query != query || thread_key.is_some_and(|key| of_thread != Some(key)) {
            page.unrelated += 1;
            continue;
        }
        if name == INSERT_MESSAGE_SEARCH_RESULT && thread_key.is_none() {
            match chat(&column) {
                Some(chat) => {
                    if page.chats.len() < MAX_MESSAGE_HITS && !page.chats.iter().any(|c| c.thread_key == chat.thread_key) {
                        page.chats.push(chat);
                    }
                }
                None => page.unreadable += 1,
            }
        } else if name == INSERT_MESSAGE_SEARCH_RESULT {
            match hit(&column) {
                Some(hit) => {
                    if page.hits.len() < MAX_MESSAGE_HITS && seen.insert(hit.message_id.clone()) {
                        page.hits.push(hit);
                    }
                }
                None => page.unreadable += 1,
            }
        } else {
            let Some(more) = column(3).as_bool() else {
                page.unreadable += 1;
                continue;
            };
            page.status_seen = true;
            page.next_cursor = column(4)
                .as_str()
                .filter(|cursor| more && !cursor.is_empty() && cursor.len() <= MAX_CURSOR_BYTES)
                .map(str::to_owned);
        }
    }
    page
}

fn chat<'a>(column: &impl Fn(usize) -> &'a Value) -> Option<ChatHits> {
    let count = column(13).as_i64().filter(|n| *n > 0)?;
    Some(ChatHits {
        thread_key: column(2).as_i64().filter(|key| *key > 0)?,
        timestamp_ms: column(7).as_i64().filter(|ms| *ms > 0)?,
        name: name(column(5)),
        count,
        only: message_id(column(6)).zip(snippet(column(8))).filter(|_| count == 1),
    })
}

fn hit<'a>(column: &impl Fn(usize) -> &'a Value) -> Option<MessageHit> {
    Some(MessageHit {
        message_id: message_id(column(6))?,
        timestamp_ms: column(7).as_i64().filter(|ms| *ms > 0)?,
        sender: name(column(5)),
        snippet: snippet(column(8))?,
    })
}

fn message_id(value: &Value) -> Option<String> {
    value.as_str()
        .filter(|id| !id.is_empty() && id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control))
        .map(str::to_owned)
}

fn snippet(value: &Value) -> Option<String> {
    value.as_str().filter(|text| {
        !text.trim().is_empty()
            && text.len() <= MAX_SNIPPET_BYTES
            // Message text has line breaks and tabs.
            && !text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    }).map(str::to_owned)
}

fn name(value: &Value) -> Option<String> {
    value.as_str().filter(|name| {
        !name.trim().is_empty() && name.len() <= MAX_SENDER_BYTES && !name.chars().any(char::is_control)
    }).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic values only.
    const THREAD: i64 = 900_000_000_000_007;

    fn string(text: &str) -> Value {
        Value::String(text.into())
    }

    fn row(fields: &[(usize, Value)]) -> Record {
        let mut args = vec![Value::Undefined; 14];
        for (index, value) in [
            (0, string("syn")),
            (1, Value::I64(0)),
            (2, Value::I64(THREAD)),
            (5, string("Synthetic Sender")),
            (6, string("mid.synthetic.1")),
            (7, Value::I64(1_700_000_000_000)),
            (8, string("a synthetic\nsnippet")),
        ] {
            args[index] = value;
        }
        for (index, value) in fields {
            args[*index] = value.clone();
        }
        Record::Unhandled {
            name: INSERT_MESSAGE_SEARCH_RESULT.into(),
            args,
        }
    }

    fn status(query: &str, thread: i64, more: Value, cursor: Value) -> Record {
        Record::Unhandled {
            name: UPDATE_MESSAGE_SEARCH_QUERY_STATUS.into(),
            args: vec![
                string(query),
                Value::I64(1),
                Value::I64(1),
                more,
                cursor,
                Value::I64(thread),
            ],
        }
    }

    fn page(records: &[Record]) -> MessageSearchPage {
        message_search_page(records, "syn", Some(THREAD))
    }

    #[test]
    fn rows_and_status_read_the_listed_columns() {
        let found = page(&[
            row(&[]),
            status("syn", THREAD, Value::Bool(true), string("next")),
        ]);
        assert_eq!(
            found.hits,
            [MessageHit {
                message_id: "mid.synthetic.1".into(),
                timestamp_ms: 1_700_000_000_000,
                sender: Some("Synthetic Sender".into()),
                snippet: "a synthetic\nsnippet".into(),
            }]
        );
        assert_eq!(found.next_cursor.as_deref(), Some("next"));
        assert!(found.status_seen && found.answered());
        assert_eq!((found.unreadable, found.unrelated), (0, 0));
        assert!(!format!("{found:?} {:?}", found.hits).contains("synthetic"));
        assert!(is_message_search_row(&row(&[])));
    }

    #[test]
    fn malformed_rows_are_skipped_and_counted() {
        let long = "x".repeat(MAX_SNIPPET_BYTES + 1);
        let id = "x".repeat(MAX_ID_BYTES + 1);
        let bad = [
            vec![(0, Value::Undefined)],
            vec![(2, string("900000000000007"))],
            vec![(6, Value::Undefined)],
            vec![(6, string(""))],
            vec![(6, string(&id))],
            vec![(6, string("a\u{0}"))],
            vec![(7, Value::I64(0))],
            vec![(7, string("1"))],
            vec![(8, Value::Undefined)],
            vec![(8, string("  "))],
            vec![(8, string("a\u{0}b"))],
            vec![(8, string(&long))],
        ];
        let mut records: Vec<Record> = bad.iter().map(|fields| row(fields)).collect();
        records.push(Record::Unhandled {
            name: INSERT_MESSAGE_SEARCH_RESULT.into(),
            args: Vec::new(),
        });
        records.push(status("syn", THREAD, Value::I64(1), string("next")));
        records.push(row(&[(6, string("mid.synthetic.2"))]));
        let found = page(&records);
        assert_eq!(found.hits.len(), 1);
        assert_eq!(found.hits[0].message_id, "mid.synthetic.2");
        assert_eq!((found.unreadable, found.unrelated), (bad.len() + 2, 0));
        assert!(!found.status_seen);
        // A bad sender name costs the name, not the message.
        let long = "x".repeat(MAX_SENDER_BYTES + 1);
        for name in [Value::Undefined, Value::I64(3), string(&long)] {
            let found = page(&[row(&[(5, name)])]);
            assert_eq!(found.hits[0].sender, None);
        }
    }

    #[test]
    fn rows_for_another_query_or_chat_are_ignored() {
        let found = page(&[
            row(&[(0, string("other"))]),
            row(&[(0, string("Syn"))]),
            row(&[(2, Value::I64(THREAD + 1))]),
            status("other", THREAD, Value::Bool(true), string("next")),
            status("syn", THREAD + 1, Value::Bool(true), string("next")),
        ]);
        assert!(found.hits.is_empty() && found.next_cursor.is_none());
        assert_eq!((found.unrelated, found.unreadable), (5, 0));
        assert!(!found.answered(), "nothing here is about this search");
    }

    #[test]
    fn a_cursor_counts_only_when_there_is_more() {
        let long = "x".repeat(MAX_CURSOR_BYTES + 1);
        for (more, cursor) in [
            (false, string("next")),
            (true, string("")),
            (true, Value::Null),
            (true, string(&long)),
        ] {
            let found = page(&[status("syn", THREAD, Value::Bool(more), cursor)]);
            assert!(found.status_seen && found.answered());
            assert_eq!(found.next_cursor, None);
        }
    }

    #[test]
    fn a_page_is_deduplicated_and_capped() {
        let mut records = vec![row(&[]), row(&[])];
        records.extend((0..200).map(|n| row(&[(6, string(&format!("mid.{n}")))])));
        let found = page(&records);
        assert_eq!(found.hits.len(), MAX_MESSAGE_HITS);
        assert_eq!(found.hits[1].message_id, "mid.0");
    }

    #[test]
    fn a_search_of_all_chats_reads_chats() {
        let all = |records: &[Record]| message_search_page(records, "syn", None);
        let mut done = status("syn", THREAD, Value::Bool(false), Value::Null);
        if let Record::Unhandled { args, .. } = &mut done {
            args[5] = Value::Null;
        }
        let found = all(&[
            row(&[(6, Value::Null), (13, Value::I64(62))]),
            row(&[(2, Value::I64(THREAD + 1)), (13, Value::I64(1))]),
            row(&[(2, Value::I64(THREAD)), (13, Value::I64(3))]),
            row(&[(2, Value::I64(THREAD + 2)), (13, Value::I64(0))]),
            row(&[(0, string("other")), (13, Value::I64(3))]),
            done,
        ]);
        let chats: Vec<_> = found.chats.iter().map(|c| (c.thread_key, c.count, c.only.is_some())).collect();
        assert_eq!(chats, [(THREAD, 62, false), (THREAD + 1, 1, true)]);
        assert!(found.status_seen && found.hits.is_empty());
        assert_eq!((found.unreadable, found.unrelated), (1, 1));
        assert!(!format!("{found:?} {:?}", found.chats).contains("ynthetic"));
    }
}
