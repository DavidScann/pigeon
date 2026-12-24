#![cfg(feature = "sqlite")]
//! The size of a held quick reaction in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    ConversationPage, HotEmoji, InboxBatch, InboxMessage, InboxReader, InboxStore, MAX_HOT_EMOJI_UPDATES, PageRequest,
    PlainEdit, PlainRemoval, ThreadMeta,
};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const ME: &str = "900";
const SAM: &str = "8";
const CHAT: &str = "42";
const SEALED: &str = "43";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-hot-emoji-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    /// A plain chat and an encrypted one.
    fn open(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.path(), ME).unwrap();
        let meta = |id: &str, kind: i64| ThreadMeta {
            thread_id: id.into(),
            name: Some("Chat".into()),
            kind,
            encrypted: kind == 15,
            last_activity_ms: 1,
            unread_count: None,
            has_messages: false,
        };
        store.upsert_threads(ME, &[meta(CHAT, 1), meta(SEALED, 15)]).unwrap();
        store
    }
    fn sql(&self, sql: &str) {
        Connection::open(self.path()).unwrap().execute_batch(sql).unwrap();
    }
    fn count(&self, table: &str) -> i64 {
        Connection::open(self.path())
            .unwrap()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn message(thread: &str, id: &str, at: u64, body: &str) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: SAM.into(), body: body.into(), timestamp_ms: at }
}

fn save(store: &mut InboxStore, messages: Vec<InboxMessage>) {
    let expected = store.checkpoint().unwrap();
    let next = if expected.is_some() { "two" } else { "one" };
    let batch = InboxBatch { account: ME.into(), expected_checkpoint: expected, next_checkpoint: next.into(), messages };
    store.apply_batch(&batch).unwrap();
}

fn held(thread: &str, id: &str, size: u8) -> HotEmoji {
    HotEmoji { thread_id: thread.into(), message_id: id.into(), size }
}

fn page(db: &Database) -> ConversationPage {
    InboxReader::default().conversation_page(&db.path(), ME, PageRequest::History(CHAT), None, 20).unwrap()
}

fn size(db: &Database, id: &str) -> Option<u8> {
    page(db).details.get(id).and_then(|d| d.hot_emoji_size)
}

fn one(db: &Database) -> InboxStore {
    let mut store = db.open();
    save(&mut store, vec![message(CHAT, "a", 10, "👍")]);
    assert_eq!(store.store_hot_emoji(ME, &[held(CHAT, "a", 2)]).unwrap(), 1);
    assert_eq!(size(db, "a"), Some(2));
    store
}

#[test]
fn a_size_round_trips_and_a_repeat_changes_nothing() {
    let db = Database::new();
    let mut store = one(&db);
    assert_eq!(store.store_hot_emoji(ME, &[held(CHAT, "a", 2)]).unwrap(), 0);
    assert_eq!(store.store_hot_emoji(ME, &[held(CHAT, "a", 3)]).unwrap(), 1);
    assert_eq!(size(&db, "a"), Some(3));
    assert_eq!(db.count("inbox_hot_emoji"), 1);
    // A message without a row stays of the ordinary size and gets no detail at all.
    save(&mut store, vec![message(CHAT, "b", 20, "👍")]);
    assert_eq!(size(&db, "b"), None);
    assert!(!page(&db).details.contains_key("b"));
    assert_eq!(format!("{:?}", held(CHAT, "private-id", 2)), "HotEmoji { size: 2, .. }");
}

#[test]
fn only_a_stored_unedited_short_message_of_a_plain_chat_keeps_a_size() {
    let db = Database::new();
    let mut store = db.open();
    save(
        &mut store,
        vec![
            message(CHAT, "long", 10, &"👍".repeat(17)),
            message(CHAT, "plain", 11, "👍"),
            message(SEALED, "sealed", 12, "👍"),
        ],
    );
    let rows = [
        held(CHAT, "long", 1),
        held(CHAT, "missing", 1),
        held(CHAT, "sealed", 1),
        held(SEALED, "sealed", 1),
        held(CHAT, "plain", 1),
    ];
    assert_eq!(store.store_hot_emoji(ME, &rows).unwrap(), 1);
    assert_eq!(db.count("inbox_hot_emoji"), 1);
    assert_eq!(size(&db, "plain"), Some(1));
    for bad in [0, 4, 255] {
        assert_eq!(store.store_hot_emoji(ME, &[held(CHAT, "plain", bad)]).unwrap_err().code(), "input_invalid");
    }
    assert_eq!(store.store_hot_emoji(ME, &[held(CHAT, "", 1)]).unwrap_err().code(), "input_invalid");
    assert_eq!(store.store_hot_emoji("1", &[held(CHAT, "plain", 1)]).unwrap_err().code(), "owner_mismatch");
    let many = vec![held(CHAT, "plain", 1); MAX_HOT_EMOJI_UPDATES + 1];
    assert_eq!(store.store_hot_emoji(ME, &many).unwrap_err().code(), "input_invalid");
    assert_eq!(size(&db, "plain"), Some(1));
}

#[test]
fn editing_unsending_and_removing_forget_the_size() {
    let gone: [fn(&mut InboxStore); 5] = [
        |s| {
            let edit = PlainEdit { message_id: "a", original: None, version: 1, text: "😀" };
            assert_eq!(s.apply_plain_edits(ME, &[edit]).unwrap(), 1);
        },
        |s| {
            s.apply_unsend(ME, "a", SAM).unwrap();
        },
        |s| {
            s.withdraw_plain(ME, &[(CHAT.into(), "a".into())]).unwrap();
        },
        |s| {
            s.remove_plain(ME, &[PlainRemoval::Message { thread: CHAT, id: "a" }]).unwrap();
        },
        |s| {
            s.remove_plain(ME, &[PlainRemoval::Thread { thread: CHAT }]).unwrap();
        },
    ];
    for (at, remove) in gone.into_iter().enumerate() {
        let db = Database::new();
        let mut store = one(&db);
        remove(&mut store);
        assert_eq!(db.count("inbox_hot_emoji"), 0, "removal {at}");
        assert_eq!(size(&db, "a"), None, "removal {at}");
        // A replay of the row cannot bring it back.
        let _ = store.store_hot_emoji(ME, &[held(CHAT, "a", 2)]);
        assert_eq!(db.count("inbox_hot_emoji"), 0, "replay {at}");
    }
}

#[test]
fn an_existing_inbox_gains_the_table_and_keeps_every_row() {
    let db = Database::new();
    let mut store = db.open();
    save(&mut store, vec![message(CHAT, "a", 10, "👍")]);
    drop(store);
    db.sql("DROP TABLE inbox_hot_emoji;");
    // Reads before the upgrade work as they did, with the ordinary size.
    assert_eq!(size(&db, "a"), None);
    assert_eq!(page(&db).page.received.messages.len(), 1);
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!((db.count("inbox_hot_emoji"), db.count("inbox_messages")), (0, 1));
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("one"));
    assert_eq!(store.store_hot_emoji(ME, &[held(CHAT, "a", 1)]).unwrap(), 1);
    drop(store);
    assert_eq!(size(&db, "a"), Some(1));
    let check: String = Connection::open(db.path()).unwrap().query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(check, "ok");
}
