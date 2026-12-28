//! Which stretches of a plain chat's history are stored without a hole.
//!
//! The server describes each page it delivers as a range. After time offline
//! the newest page can leave a hole above the older rows, so stored rows alone
//! do not show where to continue. Ranges that touch are joined; asking for
//! older messages always continues from the bottom of the newest one.

use super::{InboxReader, InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use std::path::Path;

pub(super) const DDL: &str = "CREATE TABLE inbox_history_spans(thread_id TEXT NOT NULL,min_ms INTEGER NOT NULL CHECK(min_ms>0),min_id TEXT NOT NULL,max_ms INTEGER NOT NULL CHECK(max_ms>=min_ms),more INTEGER NOT NULL CHECK(more IN (0,1)),PRIMARY KEY(thread_id,min_ms)) STRICT";
/// Separate stretches kept for one chat. The oldest are forgotten first,
/// which only means that their messages are asked for again.
const MAX_SPANS: usize = 16;
/// Most spans accepted in one call.
pub const MAX_HISTORY_SPANS: usize = 1_000;

/// One stretch of messages without a hole.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySpan {
    pub thread: String,
    pub min_ms: i64,
    pub min_id: String,
    pub max_ms: i64,
    /// Whether the server has messages before the first one.
    pub more: bool,
}

/// Where older messages of one chat would continue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OlderHistory {
    /// Not a plain chat, or nothing to continue from.
    Unavailable,
    /// The screen has not reached the end of the newest stretch, which is at
    /// `floor_ms`. Rows below that may be missing.
    Stored {
        floor_ms: i64,
    },
    /// The first message of the chat is stored.
    Complete,
    Before {
        timestamp_ms: i64,
        id: String,
    },
}

/// The stretch around one message of a chat: where to continue in each direction.
/// `None` when nothing is missing that way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HistoryEdges {
    /// The first message of the stretch, unless it is the first of the chat.
    pub older: Option<(i64, String)>,
    /// The last message of the stretch, unless it goes on to the newest.
    pub newer: Option<(i64, String)>,
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !state::exact(tx, "inbox_history_spans", DDL)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

fn spans(tx: &Transaction<'_>, thread: &str) -> Result<Vec<HistorySpan>, StorageError> {
    let mut statement = tx.prepare_cached(
        "SELECT min_ms,min_id,max_ms,more FROM inbox_history_spans WHERE thread_id=?1 ORDER BY max_ms DESC",
    )?;
    let rows = statement.query_map([thread], |r| {
        Ok(HistorySpan {
            thread: thread.to_owned(),
            min_ms: r.get(0)?,
            min_id: r.get(1)?,
            max_ms: r.get(2)?,
            more: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The last message the server knows at or before a time. Local rows have other IDs.
fn last_until(tx: &Transaction<'_>, thread: &str, ms: i64) -> Result<Option<(i64, String)>, StorageError> {
    Ok(tx
        .query_row(
            "SELECT timestamp_ms,id FROM inbox_messages WHERE thread_id=?1 AND timestamp_ms BETWEEN 1 AND ?2
            AND substr(id,1,4)='mid.' ORDER BY timestamp_ms DESC,id DESC LIMIT 1",
            params![thread, ms],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

fn plain(tx: &Transaction<'_>, thread: &str) -> Result<bool, StorageError> {
    Ok(super::read_thread(tx, thread)?.is_some_and(|t| !t.encrypted && matches!(t.kind, 1 | 2)))
}

impl InboxStore {
    fn history_tx(&mut self, account: &str) -> Result<Transaction<'_>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !state::exact(&tx, "inbox_history_spans", DDL)? {
            return Err(error("schema_unsupported", "Inbox history unavailable"));
        }
        Ok(tx)
    }

    /// Record delivered ranges. Call it only after their messages are stored,
    /// so that a failure in between leaves a range unrecorded and not a hole.
    pub fn save_history(
        &mut self,
        account: &str,
        items: &[HistorySpan],
    ) -> Result<(), StorageError> {
        if items.len() > MAX_HISTORY_SPANS {
            return Err(error("input_invalid", "Too many history ranges"));
        }
        let tx = self.history_tx(account)?;
        Self::join_spans(&tx, items)?;
        tx.commit()?;
        Ok(())
    }

    /// Record a range delivered for a place further back, `to_newest` when the server has nothing
    /// after it. The newest stretch is where older history continues, so it is recorded first when
    /// it is not known: this range must not be taken for it.
    pub fn save_history_around(
        &mut self,
        account: &str,
        item: &HistorySpan,
        to_newest: bool,
    ) -> Result<(), StorageError> {
        let tx = self.history_tx(account)?;
        let mut item = item.clone();
        let mut newest = spans(&tx, &item.thread)?.first().map(|span| span.max_ms);
        if newest.is_none()
            && let Some((ms, id)) = last_until(&tx, &item.thread, i64::MAX)?
        {
            let head =
                HistorySpan { thread: item.thread.clone(), min_ms: ms, min_id: id, max_ms: ms, more: true };
            Self::join_spans(&tx, &[head])?;
            newest = Some(ms);
        }
        if to_newest {
            item.max_ms = item.max_ms.max(newest.unwrap_or(0));
        }
        Self::join_spans(&tx, &[item])?;
        tx.commit()?;
        Ok(())
    }

    /// Where history continues around the message sent at `at_ms`, or `None` for a chat that
    /// cannot be asked about.
    pub fn history_around(
        &mut self,
        account: &str,
        thread: &str,
        at_ms: i64,
    ) -> Result<Option<HistoryEdges>, StorageError> {
        valid_id(thread)?;
        let tx = self.history_tx(account)?;
        if !plain(&tx, thread)? {
            return Ok(None);
        }
        let spans = spans(&tx, thread)?;
        let Some(index) = spans.iter().position(|s| s.min_ms <= at_ms && at_ms <= s.max_ms) else {
            let alone = last_until(&tx, thread, at_ms)?;
            return Ok(alone.map(|at| HistoryEdges { older: Some(at.clone()), newer: Some(at) }));
        };
        let span = &spans[index];
        Ok(Some(HistoryEdges {
            older: span.more.then(|| (span.min_ms, span.min_id.clone())),
            newer: if index == 0 {
                None
            } else {
                let id = last_until(&tx, thread, span.max_ms)?.map_or_else(|| span.min_id.clone(), |(_, id)| id);
                Some((span.max_ms, id))
            },
        }))
    }

    fn join_spans(tx: &Transaction<'_>, items: &[HistorySpan]) -> Result<(), StorageError> {
        for item in items {
            valid_id(&item.thread)?;
            valid_id(&item.min_id)?;
            if item.min_ms <= 0 || item.max_ms < item.min_ms {
                return Err(error("input_invalid", "Invalid history range"));
            }
            if !plain(tx, &item.thread)? {
                continue;
            }
            let mut joined = item.clone();
            let mut kept = 1;
            // Newest first, so a join that reaches lower meets the next one in turn.
            for old in spans(tx, &item.thread)? {
                if old.min_ms > joined.max_ms || joined.min_ms > old.max_ms {
                    kept += 1;
                    if kept <= MAX_SPANS {
                        continue;
                    }
                } else {
                    if old.min_ms < joined.min_ms {
                        joined.min_ms = old.min_ms;
                        joined.min_id = old.min_id;
                        joined.more = old.more;
                    }
                    joined.max_ms = joined.max_ms.max(old.max_ms);
                }
                tx.execute(
                    "DELETE FROM inbox_history_spans WHERE thread_id=?1 AND min_ms=?2",
                    params![item.thread, old.min_ms],
                )?;
            }
            tx.execute(
                "INSERT INTO inbox_history_spans(thread_id,min_ms,min_id,max_ms,more) VALUES(?1,?2,?3,?4,?5)",
                params![joined.thread, joined.min_ms, joined.min_id, joined.max_ms, joined.more],
            )?;
        }
        Ok(())
    }

    /// Where to continue once the screen shows messages down to `shown_ms`.
    pub fn older_history(
        &mut self,
        account: &str,
        thread: &str,
        shown_ms: i64,
    ) -> Result<OlderHistory, StorageError> {
        valid_id(thread)?;
        let tx = self.history_tx(account)?;
        if !plain(&tx, thread)? {
            return Ok(OlderHistory::Unavailable);
        }
        if let Some(newest) = spans(&tx, thread)?.into_iter().next() {
            return Ok(if !newest.more {
                OlderHistory::Complete
            } else if shown_ms > newest.min_ms {
                OlderHistory::Stored {
                    floor_ms: newest.min_ms,
                }
            } else {
                OlderHistory::Before {
                    timestamp_ms: newest.min_ms,
                    id: newest.min_id,
                }
            });
        }
        // No range was ever recorded, so any stored row may have a hole below
        // it. Only the newest is a safe start. Local rows have other IDs.
        let newest = tx
            .query_row(
                "SELECT timestamp_ms,id FROM inbox_messages WHERE thread_id=?1 AND timestamp_ms>0
                AND substr(id,1,4)='mid.' ORDER BY timestamp_ms DESC,id DESC LIMIT 1",
                [thread],
                |r| {
                    let timestamp_ms = r.get(0)?;
                    Ok(if shown_ms > timestamp_ms {
                        OlderHistory::Stored {
                            floor_ms: timestamp_ms,
                        }
                    } else {
                        OlderHistory::Before {
                            timestamp_ms,
                            id: r.get(1)?,
                        }
                    })
                },
            )
            .optional()?;
        Ok(newest.unwrap_or(OlderHistory::Unavailable))
    }
}

impl InboxReader {
    /// Where the saved stretch around `at_ms` starts and ends, zero for the first and the newest message of
    /// the chat; the newest stretch without a time. Zeros too where nothing is known about holes.
    pub fn history_edges(&mut self, path: &Path, account: &str, thread: &str, at_ms: Option<i64>)
        -> Result<(i64, i64), StorageError> {
        valid_id(thread)?;
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            if !state::exact(tx, "inbox_history_spans", DDL)? || !plain(tx, thread)? {
                return Ok((0, 0));
            }
            let spans = spans(tx, thread)?;
            let Some(newest) = spans.first() else { return Ok((0, 0)) };
            let start = |span: &HistorySpan| if span.more { span.min_ms } else { 0 };
            let Some(at) = at_ms.filter(|at| *at < newest.min_ms) else { return Ok((start(newest), 0)) };
            Ok(spans.iter().find(|span| (span.min_ms..=span.max_ms).contains(&at))
                .map_or((at, at), |span| (start(span), span.max_ms)))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::inbox::{InboxBatch, InboxMessage, PlainRemoval, ThreadMeta};

    struct Fixture(std::path::PathBuf, Option<InboxStore>);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!(
                "inbox-history-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir(&root).unwrap();
            let mut db = InboxStore::open(&root.join("db"), "7").unwrap();
            db.upsert_threads("7", &[meta("42", 1), meta("43", 15)])
                .unwrap();
            Self(root, Some(db))
        }
        fn db(&mut self) -> &mut InboxStore {
            self.1.as_mut().unwrap()
        }
        fn save(&mut self, min: i64, max: i64, more: bool) {
            self.db()
                .save_history("7", &[span("42", min, max, more)])
                .unwrap();
        }
        fn older(&mut self, shown: i64) -> OlderHistory {
            self.db().older_history("7", "42", shown).unwrap()
        }
        fn all(&mut self) -> Vec<(i64, i64, bool)> {
            let tx = self.db().history_tx("7").unwrap();
            spans(&tx, "42")
                .unwrap()
                .into_iter()
                .map(|s| (s.min_ms, s.max_ms, s.more))
                .collect()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            self.1 = None;
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn meta(id: &str, kind: i64) -> ThreadMeta {
        ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted: kind == 15,
            last_activity_ms: 1,
            unread_count: None,
            has_messages: false,
        }
    }
    fn span(thread: &str, min: i64, max: i64, more: bool) -> HistorySpan {
        HistorySpan {
            thread: thread.into(),
            min_ms: min,
            min_id: format!("mid.{min}"),
            max_ms: max,
            more,
        }
    }
    fn before(ms: i64) -> OlderHistory {
        OlderHistory::Before {
            timestamp_ms: ms,
            id: format!("mid.{ms}"),
        }
    }

    #[test]
    fn a_hole_is_filled_before_older_stored_messages_continue() {
        let mut f = Fixture::new();
        f.save(100, 200, true);
        f.save(500, 600, true); // After time offline.
        assert_eq!(f.all(), [(500, 600, true), (100, 200, true)]);
        assert_eq!(f.older(550), OlderHistory::Stored { floor_ms: 500 });
        assert_eq!(f.older(100), before(500));
        f.save(300, 500, true);
        assert_eq!(f.older(100), before(300));
        f.save(150, 300, true);
        assert_eq!(f.all(), [(100, 600, true)]);
        assert_eq!(f.older(100), before(100));
        f.save(100, 100, false);
        assert_eq!(f.all(), [(100, 600, false)]);
        assert_eq!(f.older(100), OlderHistory::Complete);
        // The same first page again must not reopen a finished chat.
        f.save(500, 600, true);
        assert_eq!(f.older(100), OlderHistory::Complete);
    }

    #[test]
    fn one_range_can_join_several_and_the_oldest_are_forgotten_first() {
        let mut f = Fixture::new();
        for n in 1..=20 {
            f.save(n * 10, n * 10 + 5, true);
        }
        let all = f.all();
        assert_eq!((all.len(), all[0].0, all[15].0), (MAX_SPANS, 200, 50));
        f.save(100, 200, true);
        assert_eq!(f.all()[0], (100, 205, true));
        assert_eq!(f.all().len(), 6);
    }

    #[test]
    fn without_a_range_the_newest_server_message_is_the_start() {
        let mut f = Fixture::new();
        assert_eq!(f.older(1), OlderHistory::Unavailable);
        let row = |id: &str, at| InboxMessage {
            id: id.into(),
            thread_id: "42".into(),
            sender_id: "8".into(),
            body: "sample".into(),
            timestamp_ms: at,
        };
        let messages = vec![row("mid.10", 10), row("mid.20", 20), row("local-1", 30)];
        f.db()
            .apply_batch(&InboxBatch {
                account: "7".into(),
                expected_checkpoint: None,
                next_checkpoint: "a".into(),
                messages,
            })
            .unwrap();
        assert_eq!(f.older(10), before(20));
        assert_eq!(f.older(i64::MAX), OlderHistory::Stored { floor_ms: 20 });
    }

    #[test]
    fn only_valid_ranges_of_known_plain_chats_are_kept() {
        let mut f = Fixture::new();
        f.db()
            .save_history("7", &[span("43", 1, 2, true), span("44", 1, 2, true)])
            .unwrap();
        for id in ["43", "44"] {
            assert_eq!(
                f.db().older_history("7", id, 1).unwrap(),
                OlderHistory::Unavailable
            );
        }
        assert!(f.db().save_history("7", &[span("42", 5, 4, true)]).is_err());
        assert!(f.db().save_history("7", &[span("42", 0, 4, true)]).is_err());
        assert!(f.db().save_history("8", &[]).is_err());
        assert!(f.db().older_history("8", "42", 1).is_err());
        assert!(f.all().is_empty());
    }

    #[test]
    fn deleting_a_chat_forgets_its_ranges() {
        let mut f = Fixture::new();
        f.save(100, 200, false);
        f.db()
            .remove_plain("7", &[PlainRemoval::Thread { thread: "42" }])
            .unwrap();
        assert!(f.all().is_empty());
    }

    #[test]
    fn a_reader_learns_where_the_holes_are() {
        let mut f = Fixture::new();
        let path = f.0.join("db");
        let edges = |at| InboxReader::default().history_edges(&path, "7", "42", at).unwrap();
        assert_eq!(edges(None), (0, 0), "nothing is known");
        f.save(100, 200, true);
        f.save(900, 990, true);
        assert_eq!(edges(None), (900, 0));
        assert_eq!(edges(Some(2_000)), (900, 0), "what came since goes on to the newest");
        assert_eq!(edges(Some(150)), (100, 200));
        assert_eq!(edges(Some(500)), (500, 500), "one that was saved alone");
        f.save(1, 900, false);
        assert_eq!(edges(None), (0, 0), "all of it is here");
    }
}
