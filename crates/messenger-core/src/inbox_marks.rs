//! Chats the owner marked unread on this device.
//!
//! A mark sits beside the server's unread count and never changes it, so a sync neither removes a
//! mark nor brings one back. Nothing about a mark leaves the device.

use super::{InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::collections::HashSet;

pub(super) const DDL: &str = "CREATE TABLE inbox_unread_marks(thread_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// False for a store that has not been migrated: it has no marks.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_unread_marks", DDL)
}

/// Every marked chat, read once for a whole page of the list. Only the owner adds them.
pub(super) fn all(connection: &Connection) -> Result<HashSet<String>, StorageError> {
    if !available(connection)? {
        return Ok(HashSet::new());
    }
    let mut statement = connection.prepare_cached("SELECT thread_id FROM inbox_unread_marks")?;
    let found = statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok(found)
}

/// Live pushes can contain a message without a new thread row. Count only
/// incoming rows past a known read position. A zero count at a known time
/// also establishes a read position. Never infer one from an empty history.
/// Shared by the unread filter (before LIMIT) and each displayed badge.
pub(super) const INCOMING: &str = "FROM inbox_messages m
    WHERE m.thread_id=t.thread_id
      AND m.timestamp_ms>max(coalesce(r.local_ms,0),CASE WHEN t.unread_count=0 THEN t.last_activity_ms ELSE 0 END)
      AND (r.local_ms>0 OR (t.unread_count=0 AND t.last_activity_ms>0))
      AND m.sender_id<>(SELECT account FROM inbox_meta WHERE singleton=1)
      AND NOT EXISTS(SELECT 1 FROM inbox_message_state s WHERE s.message_id=m.id AND s.unsent=1)";

pub(super) fn incoming_available(tx: &Transaction<'_>) -> Result<bool, StorageError> {
    Ok(super::receipts::available(tx)? && state::available(tx)?)
}

pub(super) fn count_sql() -> String {
    format!("SELECT (SELECT count(*) {INCOMING}) FROM inbox_threads t
        LEFT JOIN inbox_read_state r ON r.thread_id=t.thread_id WHERE t.thread_id=?1")
}

pub(super) fn unread_sql() -> String {
    format!("UNION SELECT t.thread_id FROM inbox_threads t
        LEFT JOIN inbox_read_state r ON r.thread_id=t.thread_id
        WHERE coalesce(t.unread_count,0)=0 AND EXISTS(SELECT 1 {INCOMING})")
}

impl InboxStore {
    /// Marks one saved chat unread, or removes its mark. True when something changed; a chat
    /// that is not saved is never marked.
    pub fn set_unread_mark(&mut self, account: &str, thread: &str, unread: bool) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Unread marks are unavailable"));
        }
        let changed = if unread {
            tx.execute(
                "INSERT OR IGNORE INTO inbox_unread_marks(thread_id) SELECT ?1
                 WHERE EXISTS(SELECT 1 FROM inbox_threads WHERE thread_id=?1)
                    OR EXISTS(SELECT 1 FROM inbox_messages WHERE thread_id=?1)",
                [thread],
            )?
        } else {
            tx.execute("DELETE FROM inbox_unread_marks WHERE thread_id=?1", [thread])?
        };
        tx.commit()?;
        Ok(changed > 0)
    }

    /// Every chat marked unread on this device.
    pub fn unread_marks(&self, account: &str) -> Result<HashSet<String>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        all(&self.connection)
    }

    /// The chat's newest activity, from its row and its saved messages, in Unix milliseconds: what
    /// a mark unread on the account is placed just before. 0 when neither is saved.
    pub fn last_activity_ms(&self, account: &str, thread: &str) -> Result<i64, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        Ok(self.connection.query_row(
            "SELECT max(coalesce((SELECT last_activity_ms FROM inbox_threads WHERE thread_id=?1),0),
                        coalesce((SELECT max(timestamp_ms) FROM inbox_messages WHERE thread_id=?1),0))",
            [thread],
            |row| row.get(0),
        )?)
    }

    /// The newest saved message of a chat, which "Mark as read" reports as seen. None for a chat
    /// without one.
    pub fn newest_message_id(&self, account: &str, thread: &str) -> Result<Option<String>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let mut statement = self.connection.prepare_cached(
            "SELECT id FROM inbox_messages WHERE thread_id=?1 ORDER BY timestamp_ms DESC,id DESC LIMIT 1")?;
        let mut rows = statement.query([thread])?;
        Ok(rows.next()?.map(|row| row.get(0)).transpose()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{InboxReader, ThreadFolder, ThreadList, ThreadMeta};

    #[test]
    fn the_unread_list_pages_every_unread_or_marked_chat_of_the_main_list_and_no_other() {
        let dir = std::env::temp_dir().join(format!("messengpui-unread-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, "7").unwrap();
        // Ids 100 to 129, newest last. Every third has a count, every fifth of the rest a mark.
        let chats: Vec<_> = (100..130).map(|id: u64| ThreadMeta { thread_id: id.to_string(), name: None, kind: 1,
            encrypted: false, last_activity_ms: id, unread_count: Some(u32::from(id % 3 == 0)), has_messages: false })
            .collect();
        store.upsert_threads("7", &chats).unwrap();
        for id in (100..130).filter(|id| id % 3 != 0 && id % 5 == 0) {
            assert!(store.set_unread_mark("7", &id.to_string(), true).unwrap());
        }
        assert!(!store.set_unread_mark("7", "999", true).unwrap(), "no such chat");
        // A request is not in the main list, however unread it is; an archived chat is not either.
        store.set_thread_folders("7", &[("129".into(), ThreadFolder::Requests), ("126".into(), ThreadFolder::Archived)])
            .unwrap();
        drop(store);
        let expected: Vec<String> = (100..129).rev().filter(|id| *id != 126 && (id % 3 == 0 || id % 5 == 0))
            .map(|id: u64| id.to_string()).collect();
        let mut reader = InboxReader::default();
        let (mut seen, mut cursor) = (Vec::new(), None::<String>);
        loop {
            let page = reader.thread_summaries_in_list(&path, "7", ThreadList::Unread, cursor.as_deref(), 4).unwrap();
            assert!(page.rows.len() == 4 || page.next_cursor.is_none(), "full pages of unread chats");
            seen.extend(page.rows.into_iter().map(|row| row.thread.thread_id));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        assert_eq!(seen, expected);
        // A cursor belongs to its list.
        let chats = reader.thread_summaries_in_list(&path, "7", ThreadList::Chats, None, 4).unwrap().next_cursor.unwrap();
        let unread = reader.thread_summaries_in_list(&path, "7", ThreadList::Unread, None, 4).unwrap().next_cursor.unwrap();
        assert!(reader.thread_summaries_in_list(&path, "7", ThreadList::Unread, Some(&chats), 4).is_err());
        assert!(reader.thread_summaries_in_list(&path, "7", ThreadList::Chats, Some(&unread), 4).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_answer_of_ours_reads_what_came_before_it_and_the_list_knows_the_account_mute() {
        use super::super::{InboxBatch, InboxMessage};
        let dir = std::env::temp_dir().join(format!("messengpui-answered-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, "7").unwrap();
        let chat = |id: &str| ThreadMeta { thread_id: id.into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads("7", &[chat("40"), chat("41")]).unwrap();
        store.apply_mutes("7", &[("40".into(), -1), ("41".into(), 5)]).unwrap();
        // Chat 40 has a known read position, chat 41 has none.
        store.sync_read("7", "40", 1).unwrap();
        let mut step = 0;
        let mut save = |store: &mut InboxStore, id: &str, thread: &str, sender: &str, at: u64| {
            step += 1;
            store.apply_batch(&InboxBatch { account: "7".into(), expected_checkpoint: (step > 1).then(|| (step - 1).to_string()),
                next_checkpoint: step.to_string(), messages: vec![InboxMessage { id: id.into(), thread_id: thread.into(),
                    sender_id: sender.into(), body: "words".into(), timestamp_ms: at }] }).unwrap();
        };
        let counts = || {
            let mut rows: Vec<_> = InboxReader::default().thread_summaries_page(&path, "7", None, 9).unwrap().rows.into_iter()
                .map(|row| (row.thread.thread_id, row.thread.unread_count.unwrap_or(0), row.muted)).collect();
            rows.sort();
            rows
        };
        save(&mut store, "a", "40", "8", 10);
        save(&mut store, "b", "40", "8", 11);
        save(&mut store, "c", "41", "8", 10);
        assert_eq!(counts(), [("40".into(), 2, true), ("41".into(), 0, false)]);
        save(&mut store, "d", "40", "7", 12);
        save(&mut store, "e", "41", "7", 5);
        assert_eq!(counts(), [("40".into(), 0, true), ("41".into(), 0, false)], "an old answer starts no count");
        save(&mut store, "f", "40", "8", 13);
        // An older answer that arrives late reads nothing newer.
        save(&mut store, "g", "40", "7", 9);
        assert_eq!(counts()[0].1, 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Run by name in a release build; it prints and asserts no time.
    #[test]
    #[ignore = "timing"]
    fn time_the_list_read_for_300_chats() {
        use super::super::{InboxBatch, InboxMessage};
        let dir = std::env::temp_dir().join(format!("messengpui-list-time-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, "7").unwrap();
        let chats: Vec<_> = (0..300u64).map(|id| ThreadMeta { thread_id: (1000 + id).to_string(),
            name: Some(format!("Chat {id}")), kind: 1, encrypted: false, last_activity_ms: 1_000 + id,
            unread_count: Some(u32::from(id % 10 == 0)), has_messages: false }).collect();
        store.upsert_threads("7", &chats).unwrap();
        // 100 messages in each chat.
        for round in 0..30u64 {
            let messages = (0..1000u64).map(|i| InboxMessage { id: format!("m{round}-{i}"),
                thread_id: (1000 + i % 300).to_string(), sender_id: "8".into(), body: "synthetic words".into(),
                timestamp_ms: 1 + round * 1000 + i }).collect();
            let expected_checkpoint = store.checkpoint().unwrap();
            store.apply_batch(&InboxBatch { account: "7".into(), expected_checkpoint,
                next_checkpoint: format!("c{round}"), messages }).unwrap();
        }
        for id in (5..300).step_by(50) {
            store.set_unread_mark("7", &(1000 + id).to_string(), true).unwrap();
        }
        drop(store);
        let mut reader = InboxReader::default();
        for (name, list) in [("chats", ThreadList::Chats), ("unread", ThreadList::Unread)] {
            let mut first = Vec::new();
            let (mut rows, mut pages) = (0, 0);
            for _ in 0..101 {
                let start = std::time::Instant::now();
                let page = reader.thread_summaries_in_list(&path, "7", list, None, 50).unwrap();
                first.push(start.elapsed());
                rows = page.rows.len();
            }
            let start = std::time::Instant::now();
            let mut cursor = None::<String>;
            loop {
                let page = reader.thread_summaries_in_list(&path, "7", list, cursor.as_deref(), 50).unwrap();
                pages += 1;
                cursor = page.next_cursor;
                if cursor.is_none() { break; }
            }
            first.sort();
            println!("{name}: first page {rows} rows, median {:?}, max {:?}; all {pages} pages {:?}",
                first[50], first[100], start.elapsed());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
