//! Gateway removals affect only the account's local copy. A sender's
//! unsend is a separate event that leaves a visible notice.
//!
//! An encrypted message has no server task for this, so its removal from this
//! device is remembered for good and every later write of it is ignored.
//!
//! Deleting the newest row lets SQLite reuse its rowid. Retain the largest
//! removed ID so later inserts stay above every existing pagination ceiling.

use super::{
    InboxStore, MAX_CHANGES, StorageError, directory, error, events, folders, history, manage, nicknames, pictures, polls,
    read_progress, receipts, state, themes, valid_id, withdrawals,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

const FLOOR: &str = "CREATE TABLE inbox_message_floor(singleton INTEGER PRIMARY KEY CHECK(singleton=1),last_row INTEGER NOT NULL CHECK(last_row>0)) STRICT";
const CLEARS: &str = "CREATE TABLE inbox_plain_clears(thread_id TEXT PRIMARY KEY,through_ms INTEGER NOT NULL CHECK(through_ms>=0)) STRICT";
// Keyed by message ID alone: an encrypted message can arrive under the peer's
// account ID before it is moved into its thread.
pub(super) const LOCAL: &str = "CREATE TABLE inbox_local_removals(message_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    for (name, ddl) in [
        ("inbox_message_floor", FLOOR),
        ("inbox_plain_clears", CLEARS),
        ("inbox_local_removals", LOCAL),
    ] {
        if !state::exact(tx, name, ddl)? {
            tx.execute_batch(ddl)?;
        }
    }
    super::sealed::migrate(tx)
}

/// Only needed if a saved cursor exceeds the largest surviving row.
/// Legacy stores do not have a floor.
pub(super) fn floor(db: &Connection) -> Result<i64, StorageError> {
    if !state::exact(db, "inbox_message_floor", FLOOR)? {
        return Ok(0);
    }
    Ok(db
        .query_row(
            "SELECT last_row FROM inbox_message_floor WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

/// Whether this device removed the message itself. It must not be stored,
/// edited or reacted to again.
pub(super) fn removed_here(db: &Connection, id: &str) -> Result<bool, StorageError> {
    Ok(db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_local_removals WHERE message_id=?1)")?
        .query_row([id], |r| r.get(0))?)
}

/// Delete one saved message and everything that hangs off it.
pub(super) fn retire_message(tx: &Transaction<'_>, thread: &str, id: &str) -> Result<usize, StorageError> {
    for sql in [
        "DELETE FROM inbox_reactions WHERE message_id=?1",
        "DELETE FROM inbox_message_state WHERE message_id=?1",
        "DELETE FROM inbox_edit_versions WHERE message_id=?1",
        "DELETE FROM inbox_replies WHERE message_id=?1",
        "DELETE FROM inbox_expiry WHERE message_id=?1",
        "DELETE FROM inbox_delivered WHERE message_id=?1",
    ] {
        tx.prepare_cached(sql)?.execute([id])?;
    }
    super::mentions::forget(tx, id)?;
    super::reaction_news::forget(tx, id)?;
    super::cards::forget(tx, id)?;
    super::hot_emoji::forget(tx, id)?;
    super::pins::forget(tx, thread, id)?;
    tx.execute(
        "UPDATE inbox_read_state SET seen_id=NULL,seen_by=NULL WHERE thread_id=?1 AND seen_id=?2",
        [thread, id],
    )?;
    Ok(tx.execute(
        "DELETE FROM inbox_messages WHERE thread_id=?1 AND id=?2",
        [thread, id],
    )?)
}

/// Remember a removal, so nothing stores this ID again.
pub(super) fn mark(tx: &Transaction<'_>, id: &str) -> Result<(), StorageError> {
    tx.prepare_cached("INSERT OR IGNORE INTO inbox_local_removals(message_id) VALUES(?1)")?
        .execute([id])?;
    super::extras::forget_target(tx, id)?;
    Ok(())
}

/// Forget one saved message of a chat for good: the badge, the row and
/// everything that hangs off it, and every later copy. False without a row.
pub(super) fn forget(
    tx: &Transaction<'_>,
    account: &str,
    thread: &str,
    id: &str,
) -> Result<bool, StorageError> {
    let row: Option<(String, i64)> = tx
        .query_row(
            "SELECT sender_id,timestamp_ms FROM inbox_messages WHERE thread_id=?1 AND id=?2",
            [thread, id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((sender, at)) = row else {
        return Ok(false);
    };
    // No server row will correct the badge, so take an unread message out of
    // it: one of the newest `unread_count` incoming ones, past what was read.
    if sender != account {
        tx.execute(
            "UPDATE inbox_threads SET unread_count=unread_count-1
            WHERE thread_id=?1 AND unread_count>0
            AND NOT EXISTS(SELECT 1 FROM inbox_read_state WHERE thread_id=?1 AND local_ms>=?3)
            AND (SELECT count(*) FROM inbox_messages
                 WHERE thread_id=?1 AND sender_id<>?4 AND (timestamp_ms,id)>=(?3,?2))<=unread_count",
            params![thread, id, at, account],
        )?;
    }
    let max_row = last_row(tx)?;
    mark(tx, id)?;
    retire_message(tx, thread, id)?;
    keep_floor(tx, max_row)?;
    Ok(true)
}

pub(super) fn last_row(db: &Connection) -> Result<i64, StorageError> {
    Ok(db.query_row(
        "SELECT coalesce(max(rowid),0) FROM inbox_messages",
        [],
        |r| r.get(0),
    )?)
}

pub(super) fn keep_floor(tx: &Transaction<'_>, max_row: i64) -> Result<(), StorageError> {
    tx.execute(
        "INSERT INTO inbox_message_floor(singleton,last_row) VALUES(1,?1)
        ON CONFLICT(singleton) DO UPDATE SET last_row=?1 WHERE last_row<?1",
        [max_row],
    )?;
    Ok(())
}

pub(super) fn clears(db: &Connection) -> Result<bool, StorageError> {
    state::exact(db, "inbox_plain_clears", CLEARS)
}

/// Do not let a replayed metadata row reopen a cleared conversation.
/// A cutover always wins, even without an activity timestamp.
pub(super) fn stale(db: &Connection, thread: &str, at: i64) -> Result<bool, StorageError> {
    Ok(db
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM inbox_plain_clears WHERE thread_id=?1 AND through_ms>=?2)",
        )?
        .query_row(params![thread, at], |r| r.get(0))?)
}

pub enum PlainRemoval<'a> {
    Message { thread: &'a str, id: &'a str },
    Thread { thread: &'a str },
}

impl InboxStore {
    /// Apply only to ordinary plain conversations. Missing messages get an
    /// exact replay guard. An unknown thread never authorizes bulk deletion.
    pub fn remove_plain(
        &mut self,
        account: &str,
        items: &[PlainRemoval<'_>],
    ) -> Result<usize, StorageError> {
        if self.account != account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if items.len() > MAX_CHANGES {
            return Err(error("input_invalid", "Too many inbox removals"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if read_progress(&tx, account)?.is_some() {
            return Err(error(
                "mode_conflict",
                "Sequence inbox does not accept gateway deletions",
            ));
        }
        withdrawals::check(&tx)?;
        if !state::exact(&tx, "inbox_message_floor", FLOOR)?
            || !clears(&tx)?
            || !state::exact(&tx, "inbox_replies", state::REPLIES_TABLE)?
            || !state::exact(&tx, "inbox_edit_versions", state::EDITS_TABLE)?
            || !state::exact(&tx, "inbox_pictures", pictures::PICTURES_TABLE)?
            || !state::exact(&tx, "inbox_themes", themes::THEMES_TABLE)?
            || !state::exact(&tx, "inbox_quick_emoji", super::quick_emoji::DDL)?
            || !state::exact(&tx, "inbox_history_spans", history::DDL)?
            || !directory::available(&tx)?
            || !receipts::available(&tx)?
            || !folders::available(&tx)?
            || !state::exact(&tx, "inbox_mutes", manage::MUTES_TABLE)?
            || !nicknames::available(&tx)?
            || !events::available(&tx)?
        {
            return Err(error(
                "schema_unsupported",
                "Inbox deletion state unavailable",
            ));
        }
        let mut changed = 0;
        let max_row = last_row(&tx)?;
        for item in items {
            let (thread, id) = match *item {
                PlainRemoval::Message { thread, id } => {
                    valid_id(id)?;
                    (thread, Some(id))
                }
                PlainRemoval::Thread { thread } => (thread, None),
            };
            valid_id(thread)?;
            let meta = super::read_thread(&tx, thread)?;
            if meta
                .as_ref()
                .is_some_and(|t| t.encrypted || !matches!(t.kind, 1 | 2))
            {
                continue;
            }
            if let Some(id) = id {
                // Never touch a different chat's row with the same ID.
                let saved: Option<String> = tx
                    .query_row(
                        "SELECT thread_id FROM inbox_messages WHERE id=?1",
                        [id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if saved.as_deref().is_some_and(|actual| actual != thread) {
                    continue;
                }
                if saved.is_some() && meta.is_none() {
                    continue;
                }
                changed += tx.execute(
                    "DELETE FROM inbox_events WHERE thread_id=?1 AND message_id=?2",
                    [thread, id],
                )?;
                changed += polls::retire_message(&tx, thread, id)?;
                changed += super::pins::forget(&tx, thread, id)?;
                tx.execute(
                    "INSERT OR IGNORE INTO inbox_plain_withdrawals(thread_id,message_id) VALUES(?1,?2)",
                    [thread,id],
                )?;
                if saved.is_none() {
                    continue;
                }
                changed += retire_message(&tx, thread, id)?;
            } else if let Some(meta) = meta {
                let through:i64=tx.query_row(
                    // An event line can be the newest thing in the chat.
                    "SELECT max(?2,coalesce(max(timestamp_ms),0)) FROM (
                        SELECT timestamp_ms FROM inbox_messages WHERE thread_id=?1
                        UNION ALL SELECT timestamp_ms FROM inbox_events WHERE thread_id=?1)",
                    params![thread,meta.last_activity_ms as i64],|r|r.get(0),
                )?;
                tx.execute(
                    "INSERT INTO inbox_plain_clears(thread_id,through_ms) VALUES(?1,?2)
                    ON CONFLICT(thread_id) DO UPDATE SET through_ms=max(through_ms,?2)",
                    params![thread, through],
                )?;
                for table in [
                    "inbox_reactions",
                    "inbox_message_state",
                    "inbox_edit_versions",
                    "inbox_replies",
                    "inbox_delivered",
                ] {
                    tx.execute(
                        &format!(
                            "DELETE FROM {table} WHERE message_id IN
                        (SELECT id FROM inbox_messages WHERE thread_id=?1)"
                        ),
                        [thread],
                    )?;
                }
                super::mentions::forget_thread(&tx, thread)?;
                super::reaction_news::forget_thread(&tx, thread)?;
                polls::retire_thread(&tx, thread)?;
                super::cards::forget_thread(&tx, thread)?;
                super::hot_emoji::forget_thread(&tx, thread)?;
                super::pins::forget_thread(&tx, thread)?;
                super::pinned_chats::forget(&tx, thread)?;
                for sql in [
                    "DELETE FROM inbox_messages WHERE thread_id=?1",
                    "DELETE FROM inbox_participants WHERE thread_id=?1",
                    "DELETE FROM inbox_nicknames WHERE thread_id=?1",
                    "DELETE FROM inbox_events WHERE thread_id=?1",
                    "DELETE FROM inbox_read_state WHERE thread_id=?1",
                    "DELETE FROM inbox_group_reads WHERE thread_id=?1",
                    "DELETE FROM inbox_delivery WHERE thread_id=?1",
                    "DELETE FROM inbox_pictures WHERE kind=0 AND id=?1",
                    "DELETE FROM inbox_themes WHERE thread_id=?1",
                    "DELETE FROM inbox_quick_emoji WHERE thread_id=?1",
                    "DELETE FROM inbox_history_spans WHERE thread_id=?1",
                    "DELETE FROM inbox_folders WHERE thread_id=?1",
                    "DELETE FROM inbox_mutes WHERE thread_id=?1",
                    "DELETE FROM inbox_unread_marks WHERE thread_id=?1",
                    "DELETE FROM inbox_threads WHERE thread_id=?1",
                ] {
                    tx.execute(sql, [thread])?;
                }
                changed += 1;
            }
        }
        if changed > 0 && max_row > 0 {
            keep_floor(&tx, max_row)?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Remove one message of an encrypted chat from this device only. It stays
    /// removed however it arrives again. False, with nothing changed, unless
    /// the chat is encrypted and holds that message and it was not unsent.
    pub fn remove_local(
        &mut self,
        account: &str,
        thread: &str,
        id: &str,
    ) -> Result<bool, StorageError> {
        if self.account != account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        valid_id(id)?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !super::read_thread(&tx, thread)?.is_some_and(|t| t.encrypted) {
            return Ok(false);
        }
        let kept: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_messages m
            LEFT JOIN inbox_message_state s ON s.message_id=m.id
            WHERE m.thread_id=?1 AND m.id=?2 AND coalesce(s.unsent,0)=0)",
            [thread, id],
            |r| r.get(0),
        )?;
        if !kept || !forget(&tx, account, thread, id)? {
            return Ok(false);
        }
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::inbox::{
        ChangeOutcome, InboxBatch, InboxChange, InboxMessage, InboxReader, MessageKind, ReplyLink,
        ThreadMeta, ThreadPeer,
    };
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);

    struct Directory(PathBuf);
    impl Directory {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "inbox-removals-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).unwrap();
            Self(path)
        }
        fn path(&self) -> PathBuf {
            self.0.join("db")
        }
        fn open(&self) -> InboxStore {
            InboxStore::open(&self.path(), "7").unwrap()
        }
    }
    impl Drop for Directory {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn meta(id: &str, kind: i64, at: u64) -> ThreadMeta {
        ThreadMeta {
            thread_id: id.into(),
            name: Some("fixture".into()),
            kind,
            encrypted: kind == 15,
            last_activity_ms: at,
            unread_count: Some(1),
            has_messages: false,
        }
    }
    fn message(id: &str, thread: &str, at: u64) -> InboxMessage {
        InboxMessage {
            id: id.into(),
            thread_id: thread.into(),
            sender_id: "8".into(),
            body: format!("sample {id}"),
            timestamp_ms: at,
        }
    }
    fn insert(store: &mut InboxStore, rows: Vec<InboxMessage>, cursor: &str) {
        store
            .apply_batch(&InboxBatch {
                account: "7".into(),
                expected_checkpoint: store.checkpoint().unwrap(),
                next_checkpoint: cursor.into(),
                messages: rows,
            })
            .unwrap();
    }
    fn delete<'a>(thread: &'a str, id: &'a str) -> PlainRemoval<'a> {
        PlainRemoval::Message { thread, id }
    }

    #[test]
    fn delete_for_viewer_removes_history_search_previews_replies_reactions_and_alerts() {
        let dir = Directory::new();
        let mut db = dir.open();
        db.upsert_threads("7", &[meta("42", 1, 1), meta("43", 2, 1)])
            .unwrap();
        insert(
            &mut db,
            vec![message("older", "42", 1), message("answer", "42", 2)],
            "a",
        );
        db.insert_attachment("7", &message("remove", "42", 3), MessageKind::Image)
            .unwrap();
        db.apply_reaction("7", "remove", "9", "👍", 5).unwrap();
        db.link_replies(
            "7",
            &[ReplyLink {
                thread_id: "42".into(),
                message_id: "answer".into(),
                target_id: "remove".into(),
            }],
        )
        .unwrap();
        let mut reader = InboxReader::default();
        let alerts = |r: &mut InboxReader| {
            r.active_incoming(&dir.path(), "7", &["remove".into()])
                .unwrap()
                .len()
        };
        assert_eq!(alerts(&mut reader), 1);
        assert!(db.message_detail("answer").unwrap().reply.is_some());
        assert_eq!(db.remove_plain("7", &[delete("43", "remove")]).unwrap(), 0);
        assert!(db.remove_plain("other", &[delete("42", "remove")]).is_err());
        assert_eq!(db.remove_plain("7", &[delete("42", "remove")]).unwrap(), 1);
        assert_eq!(db.remove_plain("7", &[delete("42", "remove")]).unwrap(), 0);
        assert_eq!(alerts(&mut reader), 0);
        assert!(db.message("remove").unwrap().is_none());
        assert_eq!(db.message_detail("remove").unwrap(), Default::default());
        assert!(db.message_detail("answer").unwrap().reply.is_none());
        assert!(
            reader
                .attachment_kind(&dir.path(), "7", "42", "remove")
                .unwrap()
                .is_none()
        );
        assert!(
            db.search_page("7", "remove", None, 10)
                .unwrap()
                .messages
                .is_empty()
        );
        assert_eq!(
            db.history_page("7", "42", None, 10).unwrap().messages.len(),
            2
        );
        let rows = reader
            .thread_summaries_page(&dir.path(), "7", None, 10)
            .unwrap()
            .rows;
        assert_eq!(
            rows.iter()
                .find(|r| r.thread.thread_id == "42")
                .unwrap()
                .latest
                .as_ref()
                .unwrap()
                .excerpt,
            "sample answer"
        );
        let mut late = vec![message("remove", "42", 4), message("remove", "43", 5)];
        dir.open().filter_plain_messages("7", &mut late).unwrap();
        assert_eq!(late, vec![message("remove", "43", 5)]);
    }

    #[test]
    fn removing_the_highest_row_does_not_break_other_cursors_or_admit_backfill() {
        let dir = Directory::new();
        let mut db = dir.open();
        db.upsert_threads("7", &[meta("42", 1, 1), meta("43", 1, 1)])
            .unwrap();
        insert(
            &mut db,
            vec![
                message("head", "42", 7),
                message("next", "42", 2),
                message("other", "43", 8),
            ],
            "a",
        );
        let cursor = db
            .history_page("7", "42", None, 1)
            .unwrap()
            .next_cursor
            .unwrap();
        assert_eq!(db.remove_plain("7", &[delete("43", "other")]).unwrap(), 1);
        assert_eq!(
            db.history_page("7", "42", Some(&cursor), 5)
                .unwrap()
                .messages
                .len(),
            1
        );
        drop(db);
        let mut db = dir.open();
        insert(&mut db, vec![message("late", "42", 4)], "b");
        assert_eq!(
            db.history_page("7", "42", Some(&cursor), 5)
                .unwrap()
                .messages,
            vec![message("next", "42", 2)]
        );
        assert_eq!(
            db.history_page("7", "42", None, 5).unwrap().messages.len(),
            3
        );
        assert_eq!(db.remove_plain("7", &[delete("42", "head")]).unwrap(), 1);
        assert!(db.history_page("7", "42", Some(&cursor), 5).is_err());
    }

    #[test]
    fn sequence_mode_and_a_foreign_guard_cannot_authorize_deletion() {
        let dir = Directory::new();
        let mut db = dir.open();
        db.initialize_sequence("7", 0).unwrap();
        db.upsert_threads("7", &[meta("42", 1, 1)]).unwrap();
        assert_eq!(
            db.remove_plain("7", &[PlainRemoval::Thread { thread: "42" }])
                .unwrap_err()
                .code(),
            "mode_conflict"
        );
        assert!(db.thread_meta("42").unwrap().is_some());
        drop(db);
        let raw = Connection::open(dir.path()).unwrap();
        raw.execute_batch(
            "DROP TABLE inbox_message_floor; CREATE TABLE inbox_message_floor(unexpected TEXT);",
        )
        .unwrap();
        drop(raw);
        assert_eq!(
            InboxStore::open(&dir.path(), "7").err().unwrap().code(),
            "schema_unsupported"
        );
    }

    #[test]
    fn a_clear_is_atomic_and_scoped_to_the_last_plain_history() {
        let dir = Directory::new();
        let mut db = dir.open();
        db.upsert_threads(
            "7",
            &[meta("42", 2, 2), meta("43", 15, 3), meta("44", 0, 4)],
        )
        .unwrap();
        insert(
            &mut db,
            vec![
                message("first", "42", 1),
                message("last", "42", 5),
                message("sealed", "43", 2),
                message("odd", "44", 4),
                message("orphan", "45", 5),
            ],
            "a",
        );
        let clear = |thread| PlainRemoval::Thread { thread };
        assert!(
            db.remove_plain("7", &[clear("42"), delete("", "x")])
                .is_err()
        );
        assert!(db.message("last").unwrap().is_some());
        assert_eq!(
            db.remove_plain(
                "7",
                &[
                    clear("42"),
                    clear("43"),
                    clear("44"),
                    clear("45"),
                    delete("43", "sealed")
                ]
            )
            .unwrap(),
            1
        );
        assert!(db.message("last").unwrap().is_none());
        for id in ["sealed", "odd", "orphan"] {
            assert!(db.message(id).unwrap().is_some());
        }
        assert_eq!(
            db.thread_route("7", "42").unwrap().peer,
            ThreadPeer::Unknown
        );
        db.upsert_threads("7", &[meta("42", 2, 5)]).unwrap();
        assert!(db.thread_meta("42").unwrap().is_none());
        db.upsert_threads("7", &[meta("42", 2, 6)]).unwrap();
        assert!(db.thread_meta("42").unwrap().is_some());
        let mut rows = vec![
            message("other", "42", 1),
            message("last", "42", 5),
            message("fresh", "42", 6),
        ];
        db.filter_plain_messages("7", &mut rows).unwrap();
        assert_eq!(rows, vec![message("fresh", "42", 6)]);
        db.remove_plain("7", &[clear("42")]).unwrap();
        db.upsert_threads("7", &[meta("42", 15, 0)]).unwrap();
        assert!(db.thread_meta("42").unwrap().unwrap().encrypted);
    }

    fn unread(store: &InboxStore, thread: &str) -> Option<u32> {
        store.thread_meta(thread).unwrap().unwrap().unread_count
    }

    #[test]
    fn a_device_removal_lasts_through_restart_redelivery_and_every_change() {
        let dir = Directory::new();
        let mut db = dir.open();
        let sealed = ThreadMeta {
            unread_count: Some(2),
            ..meta("43", 15, 3)
        };
        db.upsert_threads("7", std::slice::from_ref(&sealed)).unwrap();
        db.insert_attachment("7", &message("remove", "43", 3), MessageKind::Image)
            .unwrap();
        let mine = InboxMessage {
            sender_id: "7".into(),
            ..message("answer", "43", 2)
        };
        let batch = InboxBatch {
            account: "7".into(),
            expected_checkpoint: None,
            next_checkpoint: "a".into(),
            messages: vec![message("older", "43", 1), mine],
        };
        db.apply_batch(&batch).unwrap();
        db.apply_reaction("7", "remove", "9", "👍", 5).unwrap();
        db.link_replies(
            "7",
            &[ReplyLink {
                thread_id: "43".into(),
                message_id: "answer".into(),
                target_id: "remove".into(),
            }],
        )
        .unwrap();
        let mut reader = InboxReader::default();
        let mut alerts = || {
            reader
                .active_incoming(&dir.path(), "7", &["remove".into()])
                .unwrap()
                .len()
        };
        assert_eq!(alerts(), 1);

        assert!(db.remove_local("other", "43", "remove").is_err());
        assert!(!db.remove_local("7", "42", "remove").unwrap());
        assert!(db.remove_local("7", "43", "remove").unwrap());
        assert!(!db.remove_local("7", "43", "remove").unwrap());
        assert_eq!(alerts(), 0);
        assert_eq!(unread(&db, "43"), Some(1));
        assert!(db.message_detail("answer").unwrap().reply.is_none());
        assert!(
            db.search_page("7", "remove", None, 10)
                .unwrap()
                .messages
                .is_empty()
        );
        let rows = InboxReader::default()
            .thread_summaries_page(&dir.path(), "7", None, 10)
            .unwrap()
            .rows;
        assert_eq!(rows[0].latest.as_ref().unwrap().excerpt, "sample answer");

        drop(db);
        let mut db = dir.open();
        // The same message again, its first text or a later one, under either thread.
        for (cursor, row) in [
            ("b", message("remove", "43", 3)),
            (
                "c",
                InboxMessage {
                    body: "changed".into(),
                    ..message("remove", "8", 3)
                },
            ),
        ] {
            insert(&mut db, vec![row], cursor);
        }
        assert_eq!(
            db.insert_attachment("7", &message("remove", "43", 3), MessageKind::Image)
                .unwrap(),
            ChangeOutcome::Unchanged
        );
        let changes = [
            InboxChange::Attachment {
                message: message("remove", "43", 3),
                kind: MessageKind::Image,
            },
            InboxChange::Edit {
                message_id: "remove".into(),
                sender_id: "8".into(),
                text: "edited".into(),
                edited_at_ms: 9,
            },
            InboxChange::Reaction {
                message_id: "remove".into(),
                sender_id: "9".into(),
                emoji: "👍".into(),
                timestamp_ms: 9,
            },
            InboxChange::Unsend {
                message_id: "remove".into(),
                sender_id: "8".into(),
            },
        ];
        assert_eq!(
            db.apply_changes("7", &changes).unwrap(),
            [ChangeOutcome::Unchanged; 4]
        );
        assert!(db.message("remove").unwrap().is_none());
        assert_eq!(db.message_detail("remove").unwrap(), Default::default());
        assert_eq!(db.history_page("7", "43", None, 10).unwrap().messages.len(), 2);
    }

    #[test]
    fn a_committed_batch_may_be_repeated_after_one_of_its_rows_was_removed() {
        let dir = Directory::new();
        let mut db = dir.open();
        db.upsert_threads("7", &[meta("43", 15, 2)]).unwrap();
        let batch = InboxBatch {
            account: "7".into(),
            expected_checkpoint: None,
            next_checkpoint: "a".into(),
            messages: vec![message("older", "43", 1), message("remove", "43", 2)],
        };
        db.apply_batch(&batch).unwrap();
        assert!(db.remove_local("7", "43", "remove").unwrap());
        assert_eq!(db.apply_batch(&batch).unwrap().inserted, 0);
        assert!(db.message("remove").unwrap().is_none());
    }

    #[test]
    fn a_device_removal_only_lowers_the_badge_for_an_unread_incoming_message() {
        let dir = Directory::new();
        let mut db = dir.open();
        db.upsert_threads("7", &[meta("43", 15, 4), meta("42", 1, 4)])
            .unwrap();
        let mine = InboxMessage {
            sender_id: "7".into(),
            ..message("mine", "43", 4)
        };
        insert(
            &mut db,
            vec![
                message("seen", "43", 1),
                message("gone", "43", 2),
                message("new", "43", 3),
                mine,
                message("plain", "42", 4),
            ],
            "a",
        );
        // A plain chat has a server task, and an unsent message stays as a notice.
        assert!(!db.remove_local("7", "42", "plain").unwrap());
        db.apply_changes(
            "7",
            &[InboxChange::Unsend {
                message_id: "gone".into(),
                sender_id: "8".into(),
            }],
        )
        .unwrap();
        assert!(!db.remove_local("7", "43", "gone").unwrap());
        assert_eq!(unread(&db, "43"), Some(1));
        assert!(db.remove_local("7", "43", "mine").unwrap());
        assert_eq!(unread(&db, "43"), Some(1));
        assert!(db.remove_local("7", "43", "seen").unwrap());
        assert_eq!(unread(&db, "43"), Some(1));
        assert!(db.remove_local("7", "43", "new").unwrap());
        assert_eq!(unread(&db, "43"), Some(0));
        assert_eq!(unread(&db, "42"), Some(1));
    }

    #[test]
    fn removing_the_newest_encrypted_row_keeps_older_pages_stable() {
        let dir = Directory::new();
        let mut db = dir.open();
        db.upsert_threads("7", &[meta("43", 15, 9)]).unwrap();
        insert(
            &mut db,
            vec![message("next", "43", 2), message("head", "43", 7)],
            "a",
        );
        let cursor = db
            .history_page("7", "43", None, 1)
            .unwrap()
            .next_cursor
            .unwrap();
        insert(&mut db, vec![message("top", "43", 8)], "b");
        assert!(db.remove_local("7", "43", "top").unwrap());
        insert(&mut db, vec![message("late", "43", 4)], "c");
        assert_eq!(
            db.history_page("7", "43", Some(&cursor), 5)
                .unwrap()
                .messages,
            vec![message("next", "43", 2)]
        );
    }
}
