#![cfg(feature = "sqlite")]
//! Server folders: which list a chat belongs to, and what a chat outside Chats may not do.

use messenger_core::sqlite::inbox::{
    AfterMessage, InboxBatch, InboxMessage, InboxReader, InboxStore, PlainRemoval, ThreadFolder,
    ThreadList, ThreadMeta,
};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const OWNER: &str = "7";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-folders-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    fn open(&self) -> InboxStore {
        InboxStore::open(&self.path(), OWNER).unwrap()
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn thread(id: &str, activity: u64) -> ThreadMeta {
    ThreadMeta {
        thread_id: id.into(),
        name: Some(format!("sample {id}")),
        kind: 1,
        encrypted: false,
        last_activity_ms: activity,
        unread_count: Some(1),
        has_messages: false,
    }
}

fn message(id: &str, thread: &str, at: u64) -> InboxMessage {
    InboxMessage {
        id: id.into(),
        thread_id: thread.into(),
        sender_id: "8".into(),
        body: "sample words".into(),
        timestamp_ms: at,
    }
}

fn insert(store: &mut InboxStore, rows: Vec<InboxMessage>, cursor: &str) {
    store
        .apply_batch(&InboxBatch {
            account: OWNER.into(),
            expected_checkpoint: store.checkpoint().unwrap(),
            next_checkpoint: cursor.into(),
            messages: rows,
        })
        .unwrap();
}

fn changes(list: &[(&str, ThreadFolder)]) -> Vec<(String, ThreadFolder)> {
    list.iter().map(|(id, folder)| ((*id).to_owned(), *folder)).collect()
}

/// Two chats in each folder and two in the inbox, one message apiece.
fn filled(db: &Database) -> InboxStore {
    let mut store = db.open();
    let names = [
        "inbox-a", "request-a", "spam-a", "archived-a", "hidden-a",
        "inbox-b", "request-b", "spam-b", "archived-b", "hidden-b",
    ];
    let threads: Vec<_> = names.iter().enumerate().map(|(i, id)| thread(id, 100 - i as u64)).collect();
    store.upsert_threads(OWNER, &threads).unwrap();
    let filed: Vec<_> = names
        .iter()
        .filter_map(|id| {
            let folder = match id.split('-').next().unwrap() {
                "request" => ThreadFolder::Requests,
                "spam" => ThreadFolder::Spam,
                "archived" => ThreadFolder::Archived,
                "hidden" => ThreadFolder::Hidden,
                _ => return None,
            };
            Some(((*id).to_owned(), folder))
        })
        .collect();
    store.set_thread_folders(OWNER, &filed).unwrap();
    let rows = names.iter().enumerate().map(|(i, id)| message(&format!("m-{id}"), id, 100 - i as u64)).collect();
    insert(&mut store, rows, "first");
    store
}

/// Every thread of one list, read two at a time so the filter must hold across pages.
fn listed(store: &InboxStore, list: ThreadList) -> Vec<String> {
    let mut found = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = store.thread_metas_in_list(OWNER, list, cursor.as_deref(), 2).unwrap();
        assert!(page.threads.len() == 2 || page.next_cursor.is_none(), "a short page only at the end");
        found.extend(page.threads.into_iter().map(|t| t.thread_id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            return found;
        }
    }
}

#[test]
fn server_folder_names_map_to_lists_and_unknown_ones_stay_in_the_inbox() {
    use ThreadFolder::*;
    for (folder, names) in [
        (Requests, &["pending", "e2ee_cutover_pending"][..]),
        (Spam, &["spam", "other", "e2ee_cutover_other"]),
        (Archived, &["archived", "e2ee_cutover_archived"]),
        (Hidden, &["hidden", "blocked", "restricted"]),
        (Inbox, &["inbox", "e2ee_cutover", "interop", "community", "a_folder_added_later", "Pending", ""]),
    ] {
        for name in names {
            assert_eq!(ThreadFolder::from_server(name), folder, "{name}");
        }
        assert_eq!(folder.reachable(), matches!(folder, Inbox | Archived), "{folder:?}");
    }
}

#[test]
fn the_last_change_wins_and_returning_to_the_inbox_clears_the_row() {
    let db = Database::new();
    let mut store = filled(&db);
    let batch = changes(&[
        ("inbox-a", ThreadFolder::Requests),
        ("inbox-a", ThreadFolder::Inbox),
        ("inbox-b", ThreadFolder::Inbox),
        ("inbox-b", ThreadFolder::Spam),
        ("request-a", ThreadFolder::Requests),
        ("", ThreadFolder::Spam),
    ]);
    assert_eq!(store.set_thread_folders(OWNER, &batch).unwrap(), 1, "only inbox-b really moved");
    assert_eq!(store.thread_folder(OWNER, "inbox-a").unwrap(), ThreadFolder::Inbox);
    assert_eq!(store.thread_folder(OWNER, "inbox-b").unwrap(), ThreadFolder::Spam);
    assert_eq!(store.thread_folder(OWNER, "never-seen").unwrap(), ThreadFolder::Inbox);
    let accepted = changes(&[("request-a", ThreadFolder::Inbox)]);
    assert_eq!(store.set_thread_folders(OWNER, &accepted).unwrap(), 1);
    assert!(listed(&store, ThreadList::Chats).contains(&"request-a".to_owned()));
    let kept: i64 = Connection::open(db.path())
        .unwrap()
        .query_row("SELECT count(*) FROM inbox_folders WHERE thread_id IN('inbox-a','request-a')", [], |r| r.get(0))
        .unwrap();
    assert_eq!(kept, 0);
    assert!(store.set_thread_folders("8", &accepted).is_err());
}

#[test]
fn each_list_pages_only_its_own_chats_in_activity_order() {
    let db = Database::new();
    let store = filled(&db);
    assert_eq!(listed(&store, ThreadList::Chats), ["inbox-a", "inbox-b"]);
    assert_eq!(listed(&store, ThreadList::Requests), ["request-a", "request-b"]);
    assert_eq!(listed(&store, ThreadList::Spam), ["spam-a", "spam-b"]);
    assert_eq!(listed(&store, ThreadList::Archived), ["archived-a", "archived-b"]);
    // A first page is full although most rows between its two members belong elsewhere.
    let page = store.thread_metas_in_list(OWNER, ThreadList::Chats, None, 2).unwrap();
    assert_eq!(page.threads.len(), 2);
}

#[test]
fn a_cursor_continues_only_the_list_that_made_it() {
    let db = Database::new();
    let store = filled(&db);
    let lists = [ThreadList::Chats, ThreadList::Requests, ThreadList::Spam, ThreadList::Archived];
    for made in lists {
        let cursor = store.thread_metas_in_list(OWNER, made, None, 1).unwrap().next_cursor.unwrap();
        for used in lists {
            let read = store.thread_metas_in_list(OWNER, used, Some(&cursor), 1);
            assert_eq!(read.is_ok(), made == used, "{made:?} cursor on {used:?}");
        }
    }
}

#[test]
fn a_chat_known_only_by_its_messages_is_filed_too() {
    let db = Database::new();
    let mut store = db.open();
    insert(&mut store, vec![message("a", "bare-request", 2), message("b", "bare-inbox", 1)], "first");
    store.set_thread_folders(OWNER, &changes(&[("bare-request", ThreadFolder::Requests)])).unwrap();
    drop(store);
    let mut reader = InboxReader::default();
    for (list, expected) in [(ThreadList::Chats, "bare-inbox"), (ThreadList::Requests, "bare-request")] {
        let page = reader.thread_summaries_in_list(&db.path(), OWNER, list, None, 20).unwrap();
        let found: Vec<_> = page.rows.iter().map(|row| row.thread.thread_id.as_str()).collect();
        assert_eq!(found, [expected], "{list:?}");
    }
}

#[test]
fn a_store_without_the_table_keeps_every_chat_in_the_inbox() {
    let db = Database::new();
    drop(filled(&db));
    Connection::open(db.path()).unwrap().execute_batch("DROP TABLE inbox_folders").unwrap();
    let store = InboxStore::open_read_only(&db.path(), OWNER).unwrap();
    assert_eq!(listed(&store, ThreadList::Chats).len(), 10);
    for list in [ThreadList::Requests, ThreadList::Spam, ThreadList::Archived] {
        assert!(listed(&store, list).is_empty(), "{list:?}");
    }
    assert_eq!(store.thread_folder(OWNER, "request-a").unwrap(), ThreadFolder::Inbox);
    assert_eq!(store.thread_route(OWNER, "request-a").unwrap().held, None);
    let mut reader = InboxReader::default();
    let page = reader.thread_summaries_page(&db.path(), OWNER, None, 20).unwrap();
    assert_eq!(page.rows.len(), 10);
    let found = reader.search_chats(&db.path(), OWNER, "request", None, 20).unwrap();
    assert_eq!(found.rows.len(), 2);
    let notices = reader
        .notice_snapshot(&db.path(), OWNER, &["m-request-a".into()], AfterMessage { timestamp_ms: 0, id: "" }, 20, false)
        .unwrap();
    assert_eq!((notices.active.len(), notices.incoming.len()), (1, 10));
    // Opening for writing adds the table again and files nothing by itself.
    drop(store);
    assert_eq!(listed(&db.open(), ThreadList::Chats).len(), 10);
}

#[test]
fn chat_search_covers_inbox_and_archived_only() {
    let db = Database::new();
    drop(filled(&db));
    let mut reader = InboxReader::default();
    let mut found = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let page = reader.search_chats(&db.path(), OWNER, "sample", cursor.as_deref(), 3).unwrap();
        found.extend(page.rows.into_iter().map(|row| row.thread.thread_id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(found, ["inbox-a", "archived-a", "inbox-b", "archived-b"]);
    // Full message search is unchanged.
    let messages = reader.search_page(&db.path(), OWNER, "sample words", None, 20).unwrap();
    assert_eq!(messages.messages.len(), 10);
}

#[test]
fn requests_spam_and_hidden_chats_never_notify_while_archived_ones_do() {
    let db = Database::new();
    let mut store = filled(&db);
    let mut reader = InboxReader::default();
    let posted: Vec<String> = ["m-inbox-a", "m-request-a", "m-spam-a", "m-archived-a", "m-hidden-a"]
        .map(str::to_owned)
        .into();
    let snapshot = |reader: &mut InboxReader| {
        let found = reader
            .notice_snapshot(&db.path(), OWNER, &posted, AfterMessage { timestamp_ms: 0, id: "" }, 20, true)
            .unwrap();
        let ids = |rows: Vec<messenger_core::sqlite::inbox::IncomingNotice>| {
            let mut ids: Vec<_> = rows.into_iter().map(|row| row.thread_id).collect();
            ids.sort();
            ids
        };
        (ids(found.active), ids(found.incoming))
    };
    let (active, incoming) = snapshot(&mut reader);
    assert_eq!(active, ["archived-a", "inbox-a"]);
    assert_eq!(incoming, ["archived-a", "archived-b", "inbox-a", "inbox-b"]);
    // A notice already posted is withdrawn once its chat moves to Spam.
    store.set_thread_folders(OWNER, &changes(&[("inbox-a", ThreadFolder::Spam)])).unwrap();
    assert_eq!(snapshot(&mut reader).0, ["archived-a"]);
}

#[test]
fn a_held_chat_is_marked_on_its_route() {
    let db = Database::new();
    let store = filled(&db);
    for (id, held) in [
        ("inbox-a", None),
        ("archived-a", None),
        ("request-a", Some(ThreadFolder::Requests)),
        ("spam-a", Some(ThreadFolder::Spam)),
        ("hidden-a", Some(ThreadFolder::Hidden)),
    ] {
        assert_eq!(store.thread_route(OWNER, id).unwrap().held, held, "{id}");
    }
}

#[test]
fn removing_a_chat_removes_its_folder() {
    let db = Database::new();
    let mut store = filled(&db);
    store.remove_plain(OWNER, &[PlainRemoval::Thread { thread: "request-a" }]).unwrap();
    assert_eq!(store.thread_folder(OWNER, "request-a").unwrap(), ThreadFolder::Inbox);
    assert_eq!(listed(&store, ThreadList::Requests), ["request-b"]);
    let left: i64 = Connection::open(db.path())
        .unwrap()
        .query_row("SELECT count(*) FROM inbox_folders WHERE thread_id='request-a'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(left, 0);
}
