//! Chats pinned to the top of the main list. (Pinned *messages* are in `inbox_pins.rs`.)
//!
//! A pin is saved here the moment it is chosen, with its time, and the main list shows pinned
//! chats first, latest pinned first. A pin made on another device is not known: nothing readable
//! says so yet. Archiving or deleting a chat ends its pin here.

use super::{InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::HashSet;

pub(super) const DDL: &str = "CREATE TABLE inbox_pinned_chats(thread_id TEXT PRIMARY KEY,pinned_ms INTEGER NOT NULL CHECK(pinned_ms>0)) STRICT, WITHOUT ROWID";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// False for a store that has not been migrated: it has no pins.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_pinned_chats", DDL)
}

/// Whether anything is pinned. With nothing pinned, the list is queried as it always was.
pub(super) fn any(connection: &Connection) -> Result<bool, StorageError> {
    Ok(connection.query_row("SELECT EXISTS(SELECT 1 FROM inbox_pinned_chats)", [], |r| r.get(0))?)
}

/// Every pinned chat, read once for a whole page of the list. Only the owner adds them.
pub(super) fn all(connection: &Connection) -> Result<HashSet<String>, StorageError> {
    if !available(connection)? {
        return Ok(HashSet::new());
    }
    let mut statement = connection.prepare_cached("SELECT thread_id FROM inbox_pinned_chats")?;
    let found = statement.query_map([], |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok(found)
}

/// The pinned chats of one list, latest pinned first. It starts from the pins alone, so it costs
/// the same however many chats are saved. `condition` is the list's own, on `p.thread_id`; `?1`
/// and `?2` are the time and chat of the last one already shown, `?3` how many to read.
pub(super) fn section_sql(condition: &str) -> String {
    format!("WITH pinned AS (
       SELECT p.thread_id,t.name,coalesce(t.kind,0) AS kind,coalesce(t.encrypted,0) AS encrypted,t.unread_count,
              EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=p.thread_id) AS has_messages,
              max(coalesce(t.last_activity_ms,0),
                  coalesce((SELECT max(timestamp_ms) FROM inbox_messages m WHERE m.thread_id=p.thread_id),0)) AS activity,
              t.thread_id IS NOT NULL AS described,p.pinned_ms
         FROM inbox_pinned_chats p LEFT JOIN inbox_threads t ON t.thread_id=p.thread_id
        WHERE {condition}
     )
     SELECT thread_id,name,kind,encrypted,activity,unread_count,has_messages,pinned_ms FROM pinned
     WHERE (described OR has_messages) AND (?1 IS NULL OR (pinned_ms,thread_id)<(?1,?2))
     ORDER BY pinned_ms DESC,thread_id DESC LIMIT ?3")
}

/// The condition that keeps a pinned chat out of the rest of the list: one primary key lookup.
pub(super) fn unpinned(thread: &str) -> String {
    format!("NOT EXISTS(SELECT 1 FROM inbox_pinned_chats q WHERE q.thread_id={thread})")
}

/// Ends a chat's pin with the chat: it was archived or deleted.
pub(super) fn forget(tx: &Transaction<'_>, thread: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.prepare_cached("DELETE FROM inbox_pinned_chats WHERE thread_id=?1")?.execute([thread])?;
    }
    Ok(())
}

fn pinned_at(connection: &Connection, thread: &str) -> Result<Option<i64>, StorageError> {
    Ok(connection
        .query_row("SELECT pinned_ms FROM inbox_pinned_chats WHERE thread_id=?1", [thread], |r| r.get(0))
        .optional()?)
}

fn write(tx: &Transaction<'_>, thread: &str, at: Option<i64>) -> Result<(), StorageError> {
    match at {
        Some(at) => tx.execute(
            "INSERT INTO inbox_pinned_chats(thread_id,pinned_ms) VALUES(?1,?2)
             ON CONFLICT(thread_id) DO UPDATE SET pinned_ms=?2",
            params![thread, at],
        )?,
        None => tx.execute("DELETE FROM inbox_pinned_chats WHERE thread_id=?1", [thread])?,
    };
    Ok(())
}

impl InboxStore {
    fn pin_transaction(&mut self, account: &str, thread: &str) -> Result<Transaction<'_>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Pinned chats are unavailable"));
        }
        Ok(tx)
    }

    /// Pins a saved chat as of `at` (Unix milliseconds), or unpins it with `None`. Returns the
    /// time it was pinned at before.
    pub fn set_chat_pin(&mut self, account: &str, thread: &str, at: Option<i64>) -> Result<Option<i64>, StorageError> {
        if at.is_some_and(|at| at <= 0) {
            return Err(error("input_invalid", "Invalid pin time"));
        }
        let tx = self.pin_transaction(account, thread)?;
        let before = pinned_at(&tx, thread)?;
        if at.is_some() {
            let saved: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM inbox_threads WHERE thread_id=?1)
                     OR EXISTS(SELECT 1 FROM inbox_messages WHERE thread_id=?1)",
                [thread],
                |r| r.get(0),
            )?;
            if !saved {
                return Err(error("input_invalid", "No such chat to pin"));
            }
        }
        write(&tx, thread, at)?;
        tx.commit()?;
        Ok(before)
    }

    /// Takes back a refused change: only while the chat is still as that change left it, so an
    /// older refusal never undoes a newer choice. True when something changed.
    pub fn revert_chat_pin(&mut self, account: &str, thread: &str, left: Option<i64>, before: Option<i64>)
        -> Result<bool, StorageError> {
        let tx = self.pin_transaction(account, thread)?;
        if left == before || pinned_at(&tx, thread)? != left {
            return Ok(false);
        }
        write(&tx, thread, before)?;
        tx.commit()?;
        Ok(true)
    }

    /// When the chat was pinned here, if it is pinned.
    pub fn chat_pin(&self, account: &str, thread: &str) -> Result<Option<i64>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        if !available(&self.connection)? {
            return Ok(None);
        }
        pinned_at(&self.connection, thread)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{InboxBatch, InboxMessage, InboxReader, InboxStore, PlainRemoval, ThreadFolder, ThreadList, ThreadMeta};
    use std::path::PathBuf;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("messengpui-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn db(&self) -> PathBuf {
            self.0.join("inbox.sqlite")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn meta(id: u64) -> ThreadMeta {
        ThreadMeta { thread_id: id.to_string(), name: None, kind: 1, encrypted: false,
            last_activity_ms: id, unread_count: Some(u32::from(id % 3 == 0)), has_messages: false }
    }

    /// Chats 100 to 129, newest last.
    fn store(dir: &Dir) -> InboxStore {
        let mut store = InboxStore::open(&dir.db(), "7").unwrap();
        store.upsert_threads("7", &(100..130).map(meta).collect::<Vec<_>>()).unwrap();
        store
    }

    /// Every page of a list, with the page size asked for. Each page but the last is full.
    fn pages(dir: &Dir, list: ThreadList, limit: usize) -> Vec<(u64, bool)> {
        let mut reader = InboxReader::default();
        let (mut seen, mut cursor) = (Vec::new(), None::<String>);
        loop {
            let page = reader.thread_summaries_in_list(&dir.db(), "7", list, cursor.as_deref(), limit).unwrap();
            assert!(page.rows.len() == limit || page.next_cursor.is_none(), "a short page in the middle");
            seen.extend(page.rows.iter().map(|row| (row.thread.thread_id.parse().unwrap(), row.pinned)));
            match page.next_cursor {
                Some(next) => cursor = Some(next),
                None => return seen,
            }
        }
    }

    #[test]
    fn pinned_chats_come_first_latest_pin_first_and_no_page_loses_or_repeats_one() {
        let dir = Dir::new("pin-pages");
        let mut store = store(&dir);
        // The order of pinning, not of activity; two at the same moment go by id.
        for (id, at) in [(103, 50), (128, 40), (110, 70), (101, 40), (120, 60)] {
            assert_eq!(store.set_chat_pin("7", &id.to_string(), Some(at)).unwrap(), None);
        }
        drop(store);
        let pins = [110, 120, 103, 128, 101];
        let mut expected: Vec<(u64, bool)> = pins.iter().map(|id| (*id, true)).collect();
        expected.extend((100..130).rev().filter(|id| !pins.contains(id)).map(|id| (id, false)));
        // Page ends before, at and after the last pin.
        for limit in [1, 2, 3, 4, 5, 6, 7, 29, 30, 31] {
            assert_eq!(pages(&dir, ThreadList::Chats, limit), expected, "pages of {limit}");
        }
        // A pin survives a restart.
        let store = InboxStore::open(&dir.db(), "7").unwrap();
        assert_eq!(store.chat_pin("7", "110").unwrap(), Some(70));
        assert_eq!(store.chat_pin("7", "111").unwrap(), None);
    }

    #[test]
    fn exactly_as_many_chats_as_a_page_end_there() {
        let dir = Dir::new("pin-exact");
        let mut store = InboxStore::open(&dir.db(), "7").unwrap();
        store.upsert_threads("7", &[meta(100), meta(101)]).unwrap();
        store.set_chat_pin("7", "100", Some(1)).unwrap();
        store.set_chat_pin("7", "101", Some(2)).unwrap();
        let page = InboxReader::default().thread_summaries_page(&dir.db(), "7", None, 2).unwrap();
        assert_eq!((page.rows.len(), page.next_cursor), (2, None));
        // One page of pins, one more chat behind them.
        store.upsert_threads("7", &[meta(99)]).unwrap();
        assert_eq!(pages(&dir, ThreadList::Chats, 2), [(101, true), (100, true), (99, false)]);
    }

    #[test]
    fn a_pinned_chat_keeps_its_row_and_other_lists_keep_their_order() {
        let dir = Dir::new("pin-lists");
        let mut store = store(&dir);
        store.set_thread_folders("7", &[("105".into(), ThreadFolder::Requests)]).unwrap();
        for id in [102, 105, 108] {
            store.set_chat_pin("7", &id.to_string(), Some(id)).unwrap();
        }
        // The row of a pinned chat is the row it always was.
        let page = InboxReader::default().thread_summaries_page(&dir.db(), "7", None, 2).unwrap();
        let first = &page.rows[0];
        assert_eq!((first.thread.thread_id.as_str(), first.thread.unread_count, first.thread.last_activity_ms, first.pinned),
            ("108", Some(1), 108, true));
        // A held chat is not lifted out of its own list.
        assert!(!pages(&dir, ThreadList::Chats, 7).iter().any(|(id, _)| *id == 105));
        assert_eq!(pages(&dir, ThreadList::Requests, 7), [(105, true)]);
        // The unread filter and search keep the order of activity, and still say which are pinned.
        let unread: Vec<_> = pages(&dir, ThreadList::Unread, 4);
        assert_eq!(unread, (100..130).rev().filter(|id| id % 3 == 0 && *id != 105)
            .map(|id| (id, id == 108 || id == 102)).collect::<Vec<_>>());
        let found = InboxReader::default().search_chats(&dir.db(), "7", "10", None, 100).unwrap();
        let found: Vec<u64> = found.rows.iter().map(|row| row.thread.thread_id.parse().unwrap()).collect();
        assert!(found.windows(2).all(|pair| pair[0] > pair[1]), "{found:?}");
        // The plain read used for suggestions keeps the order of activity.
        assert_eq!(store.thread_metas("7", None, 1).unwrap().threads[0].thread_id, "129");
        // A cursor among the pins is refused by every list without them.
        let among = InboxReader::default().thread_summaries_page(&dir.db(), "7", None, 1).unwrap().next_cursor.unwrap();
        let mut reader = InboxReader::default();
        for list in [ThreadList::Requests, ThreadList::Unread, ThreadList::Archived] {
            assert!(reader.thread_summaries_in_list(&dir.db(), "7", list, Some(&among), 1).is_err());
        }
        assert!(reader.search_chats(&dir.db(), "7", "1", Some(&among), 1).is_err());
        assert!(store.thread_metas("7", Some(&among), 1).is_err());
    }

    #[test]
    fn a_restricted_persons_chat_stays_out_even_when_pinned() {
        let dir = Dir::new("pin-restricted");
        let mut store = store(&dir);
        for id in [102, 105] {
            store.set_chat_pin("7", &id.to_string(), Some(id)).unwrap();
        }
        store.set_restricted("7", "105", true).unwrap();
        store.set_restricted("7", "110", true).unwrap();
        for limit in [1, 2, 7] {
            let shown = pages(&dir, ThreadList::Chats, limit);
            assert_eq!(shown[0], (102, true));
            assert_eq!(shown.len(), 28);
            assert!(!shown.iter().any(|(id, _)| [105, 110].contains(id)));
        }
        store.set_restricted("7", "105", false).unwrap();
        assert_eq!(pages(&dir, ThreadList::Chats, 7)[0], (105, true));
    }

    #[test]
    fn a_page_taken_among_the_pins_reads_on_when_the_last_pin_has_gone() {
        let dir = Dir::new("pin-gone");
        let mut store = store(&dir);
        for id in [102, 105] {
            store.set_chat_pin("7", &id.to_string(), Some(id)).unwrap();
        }
        let mut reader = InboxReader::default();
        let among = reader.thread_summaries_page(&dir.db(), "7", None, 1).unwrap().next_cursor.unwrap();
        for id in ["102", "105"] {
            store.set_chat_pin("7", id, None).unwrap();
        }
        let next = reader.thread_summaries_page(&dir.db(), "7", Some(&among), 2).unwrap();
        assert_eq!(next.rows.iter().map(|row| row.thread.thread_id.as_str()).collect::<Vec<_>>(), ["129", "128"]);
    }

    #[test]
    fn archiving_or_deleting_a_chat_ends_its_pin() {
        let dir = Dir::new("pin-end");
        let mut store = store(&dir);
        for id in [102, 105, 108] {
            store.set_chat_pin("7", &id.to_string(), Some(id)).unwrap();
        }
        store.set_thread_folders("7", &[("108".into(), ThreadFolder::Archived)]).unwrap();
        assert_eq!(store.chat_pin("7", "108").unwrap(), None);
        // Brought back, it is not pinned again.
        store.set_thread_folders("7", &[("108".into(), ThreadFolder::Inbox)]).unwrap();
        assert_eq!(store.chat_pin("7", "108").unwrap(), None);
        // Another move is not an archive.
        store.set_thread_folders("7", &[("105".into(), ThreadFolder::Requests)]).unwrap();
        assert_eq!(store.chat_pin("7", "105").unwrap(), Some(105));
        store.remove_plain("7", &[PlainRemoval::Thread { thread: "102" }]).unwrap();
        assert_eq!(store.chat_pin("7", "102").unwrap(), None);
    }

    #[test]
    fn a_refusal_takes_back_only_what_is_still_as_the_change_left_it() {
        let dir = Dir::new("pin-revert");
        let mut store = store(&dir);
        assert!(store.set_chat_pin("7", "999", Some(5)).is_err(), "no such chat");
        assert!(store.set_chat_pin("7", "100", Some(0)).is_err());
        assert!(store.set_chat_pin("8", "100", Some(5)).is_err());
        // A refused pin is removed.
        store.set_chat_pin("7", "100", Some(5)).unwrap();
        assert!(store.revert_chat_pin("7", "100", Some(5), None).unwrap());
        assert_eq!(store.chat_pin("7", "100").unwrap(), None);
        // A refused unpin comes back with its old time.
        store.set_chat_pin("7", "100", Some(5)).unwrap();
        assert_eq!(store.set_chat_pin("7", "100", None).unwrap(), Some(5));
        assert!(store.revert_chat_pin("7", "100", None, Some(5)).unwrap());
        assert_eq!(store.chat_pin("7", "100").unwrap(), Some(5));
        // An older refusal does not undo a newer choice.
        store.set_chat_pin("7", "100", None).unwrap();
        store.set_chat_pin("7", "100", Some(9)).unwrap();
        assert!(!store.revert_chat_pin("7", "100", Some(5), None).unwrap());
        assert!(!store.revert_chat_pin("7", "100", None, Some(5)).unwrap());
        assert_eq!(store.chat_pin("7", "100").unwrap(), Some(9));
    }

    #[test]
    fn a_store_from_before_pins_gains_the_table_and_loses_nothing() {
        let dir = Dir::new("pin-migrate");
        let mut store = store(&dir);
        store.set_thread_folders("7", &[("105".into(), ThreadFolder::Archived)]).unwrap();
        store.set_unread_mark("7", "104", true).unwrap();
        drop(store);
        let db = rusqlite::Connection::open(dir.db()).unwrap();
        db.execute_batch("DROP TABLE inbox_pinned_chats").unwrap();
        drop(db);
        // Read without migrating: no pins, and the list as before.
        let page = InboxReader::default().thread_summaries_page(&dir.db(), "7", None, 100).unwrap();
        assert!(page.rows.len() == 29 && page.rows.iter().all(|row| !row.pinned));
        assert_eq!(InboxStore::open_read_only(&dir.db(), "7").unwrap().chat_pin("7", "104").unwrap(), None);
        let mut store = InboxStore::open(&dir.db(), "7").unwrap();
        assert_eq!(store.thread_folder("7", "105").unwrap(), ThreadFolder::Archived);
        assert!(store.unread_marks("7").unwrap().contains("104"));
        store.set_chat_pin("7", "104", Some(1)).unwrap();
        assert_eq!(pages(&dir, ThreadList::Chats, 100)[0], (104, true));
        assert_eq!(pages(&dir, ThreadList::Chats, 100).len(), 29);
    }

    #[test]
    fn the_pinned_section_starts_from_the_pins_and_never_scans_the_messages() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(super::DDL).unwrap();
        db.execute_batch("CREATE TABLE inbox_threads(thread_id TEXT PRIMARY KEY,name TEXT,kind INTEGER,encrypted INTEGER,last_activity_ms INTEGER,unread_count INTEGER);
            CREATE TABLE inbox_messages(id TEXT PRIMARY KEY,thread_id TEXT,timestamp_ms INTEGER);
            CREATE INDEX inbox_messages_thread ON inbox_messages(thread_id,timestamp_ms,id)").unwrap();
        let plan: Vec<String> = db.prepare(&format!("EXPLAIN QUERY PLAN {}", super::section_sql("1"))).unwrap()
            .query_map(rusqlite::params![rusqlite::types::Null, rusqlite::types::Null, 51], |row| row.get(3)).unwrap()
            .collect::<Result<_, _>>().unwrap();
        for step in &plan {
            assert!(!step.starts_with("SCAN m") && !step.starts_with("SCAN t") && !step.starts_with("SCAN inbox_"), "{plan:?}");
        }
    }

    /// Run by name in a release build; it prints and asserts no time.
    #[test]
    #[ignore = "timing"]
    fn time_the_main_list_for_5000_chats() {
        let dir = std::env::temp_dir().join(format!("messengpui-pinned-time-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, "7").unwrap();
        let chats: Vec<_> = (0..5000u64).map(|id| ThreadMeta { thread_id: (10_000 + id).to_string(),
            name: Some(format!("Chat {id}")), kind: 1, encrypted: false, last_activity_ms: 1_000 + id,
            unread_count: Some(u32::from(id % 10 == 0)), has_messages: false }).collect();
        for part in chats.chunks(100) {
            store.upsert_threads("7", part).unwrap();
        }
        // Ten messages in each chat.
        for round in 0..50u64 {
            let messages = (0..1000u64).map(|i| InboxMessage { id: format!("m{round}-{i}"),
                thread_id: (10_000 + (round * 1000 + i) % 5000).to_string(), sender_id: "8".into(),
                body: "synthetic words".into(), timestamp_ms: 1 + round * 1000 + i }).collect();
            let expected_checkpoint = store.checkpoint().unwrap();
            store.apply_batch(&InboxBatch { account: "7".into(), expected_checkpoint,
                next_checkpoint: format!("c{round}"), messages }).unwrap();
        }
        time(&path, "no pins");
        for id in (0..5000u64).step_by(250) {
            store.set_chat_pin("7", &(10_000 + id).to_string(), Some(1 + id as i64)).unwrap();
        }
        time(&path, "20 pins");
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn time(path: &std::path::Path, label: &str) {
        let mut reader = InboxReader::default();
        let mut first = Vec::new();
        let mut rows = 0;
        for _ in 0..101 {
            let start = std::time::Instant::now();
            let page = reader.thread_summaries_in_list(path, "7", ThreadList::Chats, None, 50).unwrap();
            first.push(start.elapsed());
            rows = page.rows.len();
        }
        let start = std::time::Instant::now();
        let (mut cursor, mut pages, mut seen) = (None::<String>, 0, std::collections::HashSet::new());
        loop {
            let page = reader.thread_summaries_in_list(path, "7", ThreadList::Chats, cursor.as_deref(), 50).unwrap();
            pages += 1;
            for row in page.rows {
                assert!(seen.insert(row.thread.thread_id), "a chat came twice");
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(seen.len(), 5000);
        first.sort();
        println!("{label}: first page {rows} rows, median {:?}, max {:?}; all {pages} pages {:?}",
            first[50], first[100], start.elapsed());
    }
}
