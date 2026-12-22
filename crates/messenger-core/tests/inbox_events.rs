#![cfg(feature = "sqlite")]
//! Group event lines and nicknames in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    AfterMessage, ComposeAction, InboxBatch, InboxMessage, InboxReader, InboxStore, PageRequest,
    ParticipantChange, PlainRemoval, ThreadList, ThreadMeta,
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
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-events-{}-{}",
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
        InboxStore::open(&self.path(), ME).unwrap()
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

fn line(id: &str, sender: &str, at: u64) -> InboxMessage {
    InboxMessage {
        id: id.into(),
        thread_id: CHAT.into(),
        sender_id: sender.into(),
        body: format!("synthetic line {id}"),
        timestamp_ms: at,
    }
}

fn say(store: &mut InboxStore, rows: &[InboxMessage], next: &str) {
    let expected_checkpoint = store.checkpoint().unwrap();
    store
        .apply_batch(&InboxBatch {
            account: ME.into(),
            expected_checkpoint,
            next_checkpoint: next.into(),
            messages: rows.to_vec(),
        })
        .unwrap();
}

fn chat(store: &mut InboxStore, kind: i64, name: Option<&str>) {
    store
        .upsert_threads(
            ME,
            &[ThreadMeta {
                thread_id: CHAT.into(),
                name: name.map(Into::into),
                kind,
                encrypted: false,
                last_activity_ms: 1,
                unread_count: None,
                has_messages: false,
            }],
        )
        .unwrap();
    for person in [ME, SAM] {
        store
            .apply_participants(
                ME,
                &[ParticipantChange::Add { thread_id: CHAT.into(), contact_id: person.into() }],
            )
            .unwrap();
    }
    store
        .upsert_contacts(
            ME,
            &[messenger_core::sqlite::inbox::ContactName {
                contact_id: SAM.into(),
                name: Some("Sam Sample".into()),
            }],
        )
        .unwrap();
}

fn nickname(store: &mut InboxStore, name: Option<&str>) -> usize {
    store
        .apply_participants(
            ME,
            &[ParticipantChange::Nickname {
                thread_id: CHAT.into(),
                contact_id: SAM.into(),
                name: name.map(Into::into),
            }],
        )
        .unwrap()
}

/// Three messages with event lines before, between and after them.
fn mixed(db: &Database) -> InboxStore {
    let mut store = db.open();
    chat(&mut store, 2, Some("Group"));
    say(
        &mut store,
        &[line("mid.2", SAM, 20), line("mid.4", SAM, 40), line("mid.6", SAM, 60)],
        "one",
    );
    let events = [line("mid.1", SAM, 10), line("mid.3", SAM, 30), line("mid.7", SAM, 70)];
    assert_eq!(store.store_events(ME, &events).unwrap(), 3);
    store
}

fn shown(db: &Database, request: PageRequest<'_>, cursor: Option<&str>, limit: usize) -> messenger_core::sqlite::inbox::ConversationPage {
    InboxReader::default()
        .conversation_page(&db.path(), ME, request, cursor, limit)
        .unwrap()
}

fn ids(messages: &[InboxMessage]) -> Vec<&str> {
    messages.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn history_pages_merge_lines_in_order_through_every_cursor() {
    let db = Database::new();
    let store = mixed(&db);
    // Page by page, two rows at a time, so a boundary falls on each kind of row.
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = shown(&db, PageRequest::History(CHAT), cursor.as_deref(), 2);
        for m in &page.page.received.messages {
            let event = page.details.get(&m.id).is_some_and(|d| d.event);
            assert_eq!(event, ["mid.1", "mid.3", "mid.7"].contains(&m.id.as_str()), "{}", m.id);
            seen.push(m.id.clone());
        }
        cursor = page.page.received.next_cursor.clone();
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(seen, ["mid.7", "mid.6", "mid.4", "mid.3", "mid.2", "mid.1"]);
    // Messages only, for everything that acts on a row.
    assert_eq!(ids(&store.history_page(ME, CHAT, None, 10).unwrap().messages), ["mid.6", "mid.4", "mid.2"]);
}

#[test]
fn search_anchors_and_newer_pages_keep_the_lines_and_search_skips_them() {
    let db = Database::new();
    let _store = mixed(&db);
    let page = shown(&db, PageRequest::FromMessage { thread: CHAT, id: "mid.4" }, None, 2);
    assert_eq!(ids(&page.page.received.messages), ["mid.4", "mid.3"]);
    let newer = page.page.received.newer_cursor.clone().unwrap();
    let first = shown(&db, PageRequest::Newer(CHAT), Some(&newer), 1);
    assert_eq!(ids(&first.page.received.messages), ["mid.6"]);
    let newer = first.page.received.newer_cursor.clone().unwrap();
    let second = shown(&db, PageRequest::Newer(CHAT), Some(&newer), 5);
    assert_eq!(ids(&second.page.received.messages), ["mid.7"]);
    assert!(second.page.received.newer_cursor.is_none());
    // The newest message still has a newer row: a line.
    let head = shown(&db, PageRequest::FromMessage { thread: CHAT, id: "mid.6" }, None, 1);
    assert!(head.page.received.newer_cursor.is_some());
    // A reloaded screen may anchor on the line at its top.
    let at_line = shown(&db, PageRequest::FromMessage { thread: CHAT, id: "mid.3" }, None, 5);
    assert_eq!(ids(&at_line.page.received.messages), ["mid.3", "mid.2", "mid.1"]);
    for request in [PageRequest::Search("synthetic"), PageRequest::ThreadSearch { thread: CHAT, query: "synthetic" }] {
        assert_eq!(ids(&shown(&db, request, None, 10).page.received.messages), ["mid.6", "mid.4", "mid.2"]);
    }
}

#[test]
fn a_chat_of_only_lines_still_pages() {
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, 2, None);
    store.store_events(ME, &[line("mid.1", SAM, 10), line("mid.2", SAM, 20)]).unwrap();
    let first = shown(&db, PageRequest::History(CHAT), None, 1);
    assert_eq!(ids(&first.page.received.messages), ["mid.2"]);
    let cursor = first.page.received.next_cursor.clone().unwrap();
    let rest = shown(&db, PageRequest::History(CHAT), Some(&cursor), 1);
    assert_eq!(ids(&rest.page.received.messages), ["mid.1"]);
}

#[test]
fn a_line_never_notifies_previews_moves_a_read_mark_or_takes_a_reply() {
    let db = Database::new();
    let mut store = mixed(&db);
    let mut reader = InboxReader::default();
    // Notifications: nothing after the newest message, though a line is newer.
    let after = AfterMessage { timestamp_ms: 60, id: "mid.6" };
    assert!(reader.incoming_after(&db.path(), ME, after, ME, 20).unwrap().is_empty());
    // The list preview stays on the newest message.
    let list = reader.thread_summaries_in_list(&db.path(), ME, ThreadList::Chats, None, 10).unwrap();
    assert_eq!(list.rows[0].latest.as_ref().unwrap().excerpt, "synthetic line mid.6");
    assert_eq!(list.rows[0].thread.unread_count, None);
    // Seeing the newest line moves no read mark; the newest message still does.
    assert!(store.view_head(ME, CHAT, "mid.7").unwrap().is_none());
    assert!(store.view_head(ME, CHAT, "mid.6").unwrap().is_some());
    // Reply, draft replies and the on-device markers cannot take a line.
    assert!(store.history_from_message(ME, CHAT, "mid.7", 1).is_err());
    assert!(
        reader
            .compose_with_reply(&db.path(), ME, CHAT, ComposeAction::Save { expected: 0, draft: "x" }, Some("mid.7"))
            .is_err()
    );
    assert!(reader.reply_excerpt(&db.path(), ME, CHAT, "mid.7").unwrap().is_none());
    // A line is not a stored message at all.
    assert!(store.message("mid.7").unwrap().is_none());
    assert_eq!(db.count("inbox_messages"), 3);
    // Its companion state stays empty, so no read or unread marker lands on it.
    let page = shown(&db, PageRequest::History(CHAT), None, 10);
    assert_eq!(page.page.activity.unwrap().len(), 6);
}

#[test]
fn duplicates_rewording_removal_and_clear() {
    let db = Database::new();
    let mut store = mixed(&db);
    assert_eq!(store.store_events(ME, &[line("mid.3", SAM, 30), line("mid.3", SAM, 30)]).unwrap(), 0);
    let mut reworded = line("mid.3", SAM, 30);
    reworded.body = "synthetic new wording".into();
    assert_eq!(store.store_events(ME, &[reworded]).unwrap(), 1);
    // A line with the ID of a message is not kept.
    assert_eq!(store.store_events(ME, &[line("mid.2", SAM, 20)]).unwrap(), 0);
    assert_eq!(db.count("inbox_events"), 3);
    store.remove_plain(ME, &[PlainRemoval::Message { thread: CHAT, id: "mid.3" }]).unwrap();
    assert_eq!(db.count("inbox_events"), 2);
    // A reconnect replays it; the removal holds.
    assert_eq!(store.store_events(ME, &[line("mid.3", SAM, 30)]).unwrap(), 0);
    store.withdraw_plain(ME, &[(CHAT.into(), "mid.1".into())]).unwrap();
    assert_eq!(db.count("inbox_events"), 1);
    store.remove_plain(ME, &[PlainRemoval::Thread { thread: CHAT }]).unwrap();
    assert_eq!(db.count("inbox_events"), 0);
    assert_eq!(store.store_events(ME, &[line("mid.7", SAM, 70)]).unwrap(), 0);
    assert!(store.store_events("other", &[]).is_err());
}

#[test]
fn an_older_store_gains_both_tables_and_keeps_every_row() {
    let db = Database::new();
    {
        let mut store = db.open();
        chat(&mut store, 2, Some("Group"));
        say(&mut store, &[line("mid.2", SAM, 20)], "one");
    }
    db.sql("DROP TABLE inbox_events; DROP TABLE inbox_nicknames;");
    // A read before the upgrade shows the messages and contact names unchanged.
    let page = shown(&db, PageRequest::History(CHAT), None, 10);
    assert_eq!(ids(&page.page.received.messages), ["mid.2"]);
    assert_eq!(page.names["mid.2"], "Sam Sample");
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!((db.count("inbox_events"), db.count("inbox_nicknames")), (0, 0));
    assert_eq!(ids(&store.history_page(ME, CHAT, None, 10).unwrap().messages), ["mid.2"]);
    assert_eq!((db.count("inbox_participants"), db.count("inbox_contacts")), (2, 1));
    assert_eq!(store.store_events(ME, &[line("mid.1", SAM, 10)]).unwrap(), 1);
    assert_eq!(nickname(&mut store, Some("Sammy")), 1);
    drop(store);
    let check: String = Connection::open(db.path())
        .unwrap()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
}

#[test]
fn a_foreign_table_refuses_the_whole_upgrade_and_a_failed_batch_rolls_back() {
    let db = Database::new();
    drop(db.open());
    db.sql("DROP TABLE inbox_nicknames; DROP TABLE inbox_events; CREATE TABLE inbox_events(x INTEGER);");
    assert!(InboxStore::open_existing(&db.path(), ME).is_err());
    // The table made just before the refused one was rolled back with it.
    let made: i64 = Connection::open(db.path())
        .unwrap()
        .query_row("SELECT count(*) FROM sqlite_schema WHERE name='inbox_nicknames'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(made, 0);

    let db = Database::new();
    let mut store = db.open();
    db.sql(
        "CREATE TRIGGER stop BEFORE INSERT ON inbox_events WHEN NEW.message_id='mid.2'
         BEGIN SELECT RAISE(ABORT,'synthetic'); END;",
    );
    assert!(store.store_events(ME, &[line("mid.1", SAM, 10), line("mid.2", SAM, 20)]).is_err());
    assert_eq!(db.count("inbox_events"), 0);
}

#[test]
fn a_nickname_names_the_person_in_that_chat_until_it_is_cleared() {
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, 1, Some("Sam Sample"));
    say(&mut store, &[line("mid.2", SAM, 20)], "one");
    let mut reader = InboxReader::default();
    let mut names = |store: &InboxStore| {
        let list = reader.thread_summaries_in_list(&db.path(), ME, ThreadList::Chats, None, 10).unwrap();
        let notice = reader
            .incoming_after(&db.path(), ME, AfterMessage { timestamp_ms: 0, id: "" }, ME, 5)
            .unwrap()
            .remove(0);
        let info = store.chat_info(ME, CHAT).unwrap().unwrap();
        let member = info.members.into_iter().find(|m| m.contact_id == SAM).unwrap();
        (
            [
                list.rows[0].thread.name.clone().unwrap(),
                list.rows[0].latest.as_ref().unwrap().sender_name.clone().unwrap(),
                reader.chat_heading(&db.path(), ME, CHAT).unwrap().unwrap(),
                notice.title.unwrap(),
                notice.sender_name.unwrap(),
                shown(&db, PageRequest::History(CHAT), None, 5).names["mid.2"].clone(),
                store.call_target(ME, CHAT).unwrap().unwrap().title.unwrap(),
            ],
            (member.name, member.nickname),
        )
    };
    let real = ["Sam Sample"; 7].map(String::from);
    assert_eq!(names(&store), (real.clone(), (Some("Sam Sample".into()), None)));
    assert_eq!(nickname(&mut store, Some("Sammy")), 1);
    assert_eq!(nickname(&mut store, Some("Sammy")), 0);
    let (shown_names, member) = names(&store);
    assert_eq!(shown_names, ["Sammy"; 7].map(String::from));
    assert_eq!(member, (Some("Sam Sample".into()), Some("Sammy".into())));
    // The chat is still found by either name.
    for query in ["sammy", "sample"] {
        let found = InboxReader::default().search_chats(&db.path(), ME, query, None, 5).unwrap();
        assert_eq!(found.rows.len(), 1, "{query}");
    }
    assert_eq!(nickname(&mut store, None), 1);
    assert_eq!(names(&store).0, real);
    // Text the server could not have meant as a name clears rather than fails.
    nickname(&mut store, Some("Sammy"));
    assert_eq!(nickname(&mut store, Some("a\nb")), 1);
    assert_eq!(db.count("inbox_nicknames"), 0);
}

#[test]
fn a_group_keeps_its_own_name_and_a_nickname_stays_in_its_chat() {
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, 2, None);
    nickname(&mut store, Some("Sammy"));
    let mut reader = InboxReader::default();
    assert_eq!(reader.chat_heading(&db.path(), ME, CHAT).unwrap().as_deref(), Some("Sammy"));
    chat(&mut store, 2, Some("Group"));
    assert_eq!(reader.chat_heading(&db.path(), ME, CHAT).unwrap().as_deref(), Some("Group"));
    let mut other = line("mid.9", SAM, 90);
    other.thread_id = "43".into();
    say(&mut store, &[other], "one");
    assert_eq!(shown(&db, PageRequest::History("43"), None, 5).names["mid.9"], "Sam Sample");
}
