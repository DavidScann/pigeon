use super::*;
use crate::sqlite::inbox::{
    ChatTimer, InboxBatch, InboxChange, InboxMessage, MessageKind, MessageTimer, ParticipantChange, ReplyLink,
    ThreadList, ThreadMeta,
};
use rusqlite::types::Value;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

/// The chats: an encrypted one-to-one with 8 (thread 100), one with 9 (200), a group (300), the
/// chat with ourselves (400), a plain chat with 8 keyed by 8's own ID, and another plain one.
const CHATS: [(&str, char); 6] = [("100", 'a'), ("200", 'b'), ("300", 'c'), ("400", 'd'), ("8", 'e'), ("10", 'f')];

struct Fixture {
    directory: PathBuf,
    db: InboxStore,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

fn meta(id: &str, kind: i64, at: u64) -> ThreadMeta {
    ThreadMeta { thread_id: id.into(), name: Some(format!("chat {id}")), kind, encrypted: kind > 2,
        last_activity_ms: at, unread_count: Some(2), has_messages: false }
}

fn message(id: &str, thread: &str, sender: &str, at: u64) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: sender.into(), body: format!("sample {id}"),
        timestamp_ms: at }
}

/// Plain messages are `mid.`, as the server names them.
fn name(letter: char, thread: &str, n: u64) -> String {
    if matches!(thread, "8" | "10") { format!("mid.{letter}{n}") } else { format!("{letter}-{n}") }
}

impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("inbox-sealed-{}-{}", std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir(&directory).unwrap();
        let mut db = InboxStore::open(&directory.join("db"), "7").unwrap();
        db.upsert_threads("7", &[meta("100", 15, 30), meta("200", 15, 30), meta("300", 16, 30), meta("400", 15, 30),
            meta("8", 1, 30), meta("10", 1, 30)]).unwrap();
        let members = [("100", vec!["7", "8"]), ("200", vec!["7", "9"]), ("300", vec!["7", "8", "9"]),
            ("400", vec!["7"]), ("8", vec!["7", "8"]), ("10", vec!["7", "11"])];
        let changes: Vec<_> = members.iter().flat_map(|(thread, people)| people.iter().map(|person|
            ParticipantChange::Add { thread_id: (*thread).into(), contact_id: (*person).into() })).collect();
        db.apply_participants("7", &changes).unwrap();
        for (thread, letter) in CHATS {
            let other = match thread { "200" => "9", "400" => "7", "10" => "11", _ => "8" };
            let id = |n| name(letter, thread, n);
            let rows = vec![message(&id(1), thread, other, 10_000), message(&id(2), thread, "7", 20_000),
                message(&id(3), thread, other, 30_000)];
            let timers = [MessageTimer { message_id: id(2), sender_id: "7".into(), deadline_ms: Some(u64::MAX >> 2),
                read_window_ms: None }];
            db.apply_batch_expiring(&InboxBatch { account: "7".into(), expected_checkpoint: db.checkpoint().unwrap(),
                next_checkpoint: format!("after {thread}"), messages: rows }, &timers, 1).unwrap();
            db.insert_attachment("7", &message(&id(4), thread, other, 30_000), MessageKind::Image).unwrap();
            db.apply_reaction("7", &id(1), "7", "👍", 5).unwrap();
            db.apply_edit("7", &id(3), other, "changed", 31_000).unwrap();
            db.link_replies("7", &[ReplyLink { thread_id: thread.into(), message_id: id(3), target_id: id(1) }]).unwrap();
            db.set_chat_timer("7", thread, ChatTimer { lifetime_secs: 60, after_read: false, set_ms: 1 }, None).unwrap();
            db.set_unread_mark("7", thread, true).unwrap();
            db.store_events("7", &[message(&format!("mid.line-{letter}"), thread, other, 15_000)]).unwrap();
            for sql in [
                "INSERT INTO inbox_pins VALUES(?1,?2,1)",
                "INSERT INTO inbox_read_state(thread_id,local_ms,seen_id,seen_by) VALUES(?1,1,?2,'8')",
                "INSERT INTO inbox_delivered VALUES(?2) ON CONFLICT DO NOTHING",
                "INSERT INTO inbox_hot_emoji VALUES(?2,1)",
            ] {
                let both = sql.contains("?1");
                let id = id(3);
                if both { db.connection.execute(sql, params![thread, id]).unwrap(); }
                else { db.connection.execute(&sql.replace("?2", "?1"), [id]).unwrap(); }
            }
            for sql in [
                "INSERT INTO inbox_group_reads VALUES(?1,'8',1)",
                "INSERT INTO inbox_delivery VALUES(?1,'8',1)",
                "INSERT INTO inbox_history_spans VALUES(?1,1,'x',2,0)",
                "INSERT INTO inbox_pinned_chats VALUES(?1,1)",
                "INSERT OR IGNORE INTO inbox_mutes(thread_id) VALUES(?1)",
            ] {
                // Some of these have other columns; the ones that do not fit are left out.
                let _ = db.connection.execute(sql, [thread]);
            }
        }
        Self { directory, db }
    }

    /// Every row of every table, as text.
    fn rows(&self) -> BTreeSet<(String, Vec<String>)> {
        let db = &self.db.connection;
        let tables: Vec<String> = db.prepare("SELECT name FROM sqlite_schema WHERE type='table' AND name LIKE 'inbox_%'")
            .unwrap().query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        let mut found = BTreeSet::new();
        for table in tables {
            let mut statement = db.prepare(&format!("SELECT * FROM {table}")).unwrap();
            let columns = statement.column_count();
            let mut rows = statement.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let values = (0..columns).map(|i| match row.get::<_, Value>(i).unwrap() {
                    Value::Text(text) => text,
                    Value::Integer(number) => format!("#{number}"),
                    other => format!("{other:?}"),
                }).collect();
                found.insert((table.clone(), values));
            }
        }
        found
    }

    fn ids(&self, thread: &str) -> Vec<String> {
        self.db.connection.prepare("SELECT id FROM inbox_messages WHERE thread_id=?1 ORDER BY timestamp_ms,id").unwrap()
            .query_map([thread], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
    }

    fn listed(&self, list: ThreadList) -> Vec<String> {
        let tx = self.db.connection.unchecked_transaction().unwrap();
        InboxStore::thread_metas_in_transaction(&tx, "7", list, None, 50, true).unwrap()
            .threads.into_iter().map(|t| t.thread_id).collect()
    }
}

/// Every row that went or came is one of the chat's own: it names one of `keys` or a message that
/// starts with `prefix`.
fn only_that_chat(before: &BTreeSet<(String, Vec<String>)>, after: &BTreeSet<(String, Vec<String>)>,
    keys: &[&str], prefix: &[&str]) {
    for (table, row) in before.symmetric_difference(after) {
        // Which keys are remembered as deleted is asked for by name, with `remembered`.
        if table == "inbox_message_floor" || table == "inbox_deleted_chats" { continue; }
        let own = row.iter().any(|value| keys.contains(&value.as_str()) || prefix.iter().any(|p| value.starts_with(p)));
        assert!(own, "another chat's row changed in {table}: {row:?}");
    }
}

/// The keys remembered as deleted, each with whether it is only where messages arrive.
fn remembered(fixture: &Fixture) -> Vec<(String, bool)> {
    fixture.db.connection.prepare("SELECT thread_id,alias FROM inbox_deleted_chats ORDER BY thread_id").unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().collect::<Result<_, _>>().unwrap()
}

#[test]
fn deleting_one_chat_leaves_every_other_chats_data_alone() {
    let mut fixture = Fixture::new();
    // One of its messages has not been moved into the thread yet, and one of the plain chat
    // that shares that ID is newer than anything here.
    assert!(fixture.db.insert_attachment("7", &message("a-5", "8", "8", 30_000), MessageKind::Image).is_ok());
    assert!(fixture.db.insert_attachment("7", &message("mid.e9", "8", "8", 90_000), MessageKind::Image).is_ok());
    let before = fixture.rows();
    let (name, deleted) = fixture.db.delete_sealed_thread("7", "100").unwrap().unwrap();
    assert!((name.id.as_str(), name.group) == ("8", false));
    assert!(deleted.emptied);
    assert_eq!((deleted.threads.as_slice(), deleted.through_ms), (&["100".to_owned()][..], 30_000));
    let after = fixture.rows();
    // "8" is the plain chat's ID too: only the unmoved encrypted row may go from under it.
    only_that_chat(&before, &after, &["100"], &["a-", "mid.line-a"]);
    assert_eq!(remembered(&fixture), [("100".to_owned(), false), ("8".to_owned(), true)]);
    assert_eq!(fixture.ids("100"), Vec::<String>::new());
    assert_eq!(fixture.ids("8"), ["mid.e1", "mid.e2", "mid.e3", "mid.e4", "mid.e9"]);
    for table in ["inbox_messages", "inbox_events", "inbox_pins", "inbox_read_state", "inbox_unread_marks",
        "inbox_group_reads", "inbox_delivery", "inbox_history_spans", "inbox_pinned_chats"] {
        let left: i64 = fixture.db.connection.query_row(
            &format!("SELECT count(*) FROM {table} WHERE thread_id='100'"), [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "{table}");
    }
    for table in ["inbox_reactions", "inbox_edit_versions", "inbox_replies", "inbox_delivered", "inbox_hot_emoji"] {
        let left: i64 = fixture.db.connection.query_row(
            &format!("SELECT count(*) FROM {table} WHERE message_id GLOB 'a-*'"), [], |r| r.get(0)).unwrap();
        assert_eq!(left, 0, "{table}");
    }
    // The sealed files of exactly these messages wait to be erased.
    let mut files = fixture.db.expired_files().unwrap();
    files.sort();
    let expected: Vec<_> = (1..=5).map(|n| (if n == 5 { "8" } else { "100" }.to_owned(), format!("a-{n}"))).collect();
    let mut expected = expected;
    expected.sort();
    assert_eq!(files, expected);
    // The thread and its members stay, for what comes later.
    assert!(fixture.db.thread_meta("100").unwrap().is_some());
}

#[test]
fn a_deleted_chat_leaves_the_lists_and_comes_back_with_a_later_message_alone() {
    let mut fixture = Fixture::new();
    assert!(fixture.listed(ThreadList::Chats).contains(&"100".to_owned()));
    fixture.db.delete_sealed_thread("7", "100").unwrap().unwrap();
    for list in [ThreadList::Chats, ThreadList::Unread] {
        let shown = fixture.listed(list);
        assert!(!shown.contains(&"100".to_owned()), "{list:?}: {shown:?}");
        assert!(shown.contains(&"200".to_owned()), "{list:?}: {shown:?}");
    }
    assert!(InboxReader::sealed_chat_gone(&fixture.directory.join("db"), "7", "100").unwrap());
    assert!(!InboxReader::sealed_chat_gone(&fixture.directory.join("db"), "7", "200").unwrap());

    // Neither a resend under either key, nor an old message never seen here, nor an old group line.
    for (id, thread) in [("a-1", "100"), ("a-1", "8"), ("a-never", "8"), ("a-never", "100")] {
        fixture.db.insert_attachment("7", &message(id, thread, "8", 30_000), MessageKind::Image).unwrap();
        assert!(fixture.db.message(id).unwrap().is_none(), "{id} under {thread}");
    }
    assert_eq!(fixture.db.store_events("7", &[message("mid.line-old", "100", "8", 30_000)]).unwrap(), 0);
    fixture.db.adopt_orphan_messages("7").unwrap();
    assert!(!fixture.listed(ThreadList::Chats).contains(&"100".to_owned()));
    // The server's row for the chat does not bring it back.
    fixture.db.upsert_threads("7", &[meta("100", 15, 30_000)]).unwrap();
    assert!(!fixture.listed(ThreadList::Chats).contains(&"100".to_owned()));
    // The plain chat that shares the alias keeps taking its own old messages.
    fixture.db.insert_attachment("7", &message("mid.e-old", "8", "8", 5_000), MessageKind::Image).unwrap();
    assert!(fixture.db.message("mid.e-old").unwrap().is_some());

    fixture.db.insert_attachment("7", &message("a-new", "100", "8", 30_001), MessageKind::Image).unwrap();
    assert!(fixture.listed(ThreadList::Chats).contains(&"100".to_owned()));
    assert!(!InboxReader::sealed_chat_gone(&fixture.directory.join("db"), "7", "100").unwrap());
    assert_eq!(fixture.ids("100"), ["a-new"]);
}

#[test]
fn another_devices_deletion_takes_only_what_is_no_newer_than_it_says() {
    let mut fixture = Fixture::new();
    let before = fixture.rows();
    let deleted = fixture.db.delete_sealed_chat("7", SealedChat::Person("8"), 20_000).unwrap().unwrap();
    assert!(!deleted.emptied);
    assert_eq!(deleted.threads, ["100"]);
    assert_eq!(fixture.ids("100"), ["a-3", "a-4"]);
    only_that_chat(&before, &fixture.rows(), &["100"], &["a-", "mid.line-a"]);
    // What is left keeps its chat: the pin of the chat and the read state stay.
    let kept: i64 = fixture.db.connection.query_row(
        "SELECT count(*) FROM inbox_pinned_chats WHERE thread_id='100'", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 1);
    assert!(fixture.listed(ThreadList::Chats).contains(&"100".to_owned()));
    let emptied = fixture.db.delete_sealed_chat("7", SealedChat::Person("8"), 30_000).unwrap().unwrap();
    assert!(emptied.emptied);
    assert!(!fixture.listed(ThreadList::Chats).contains(&"100".to_owned()));
}

#[test]
fn each_name_of_a_chat_reaches_that_chat_alone() {
    for (chat, thread, prefix, alias) in [(SealedChat::Person("9"), "200", "b-", Some("9")),
        (SealedChat::Group("300"), "300", "c-", None), (SealedChat::Person("7"), "400", "d-", Some("7"))] {
        let mut fixture = Fixture::new();
        let before = fixture.rows();
        let deleted = fixture.db.delete_sealed_chat("7", chat, 30_000).unwrap().unwrap();
        assert_eq!(deleted.threads, [thread]);
        assert!(fixture.ids(thread).is_empty());
        let line = format!("mid.line-{}", &prefix[..1]);
        only_that_chat(&before, &fixture.rows(), &[thread], &[prefix, &line]);
        let mut keys = vec![(thread.to_owned(), false)];
        keys.extend(alias.map(|id| (id.to_owned(), true)));
        keys.sort();
        assert_eq!(remembered(&fixture), keys);
        assert_eq!(fixture.ids("8").len(), 4);
    }
}

#[test]
fn a_thread_names_its_chat_only_when_it_is_surely_an_encrypted_one() {
    let fixture = Fixture::new();
    for (thread, id, group) in [("100", "8", false), ("200", "9", false), ("300", "300", true), ("400", "7", false)] {
        let name = fixture.db.sealed_name("7", thread).unwrap().unwrap();
        assert_eq!((name.id.as_str(), name.group), (id, group), "{thread}");
    }
    for thread in ["8", "10", "999"] {
        assert!(fixture.db.sealed_name("7", thread).unwrap().is_none(), "{thread}");
    }
}

#[test]
fn a_chat_that_is_not_surely_an_encrypted_one_is_left_alone() {
    let mut fixture = Fixture::new();
    let before = fixture.rows();
    // A plain chat, one unknown, and a one-to-one named as a group.
    for thread in ["8", "10", "999"] {
        assert_eq!(fixture.db.delete_sealed_thread("7", thread).unwrap().map(|_| thread), None);
    }
    for id in ["8", "10", "100"] {
        assert!(fixture.db.delete_sealed_chat("7", SealedChat::Group(id), u64::MAX).unwrap().is_none(), "{id}");
    }
    assert!(before == fixture.rows(), "nothing changed");
    // A person with a plain chat and no encrypted one: only encrypted rows under their ID could
    // go, and there are none.
    fixture.db.delete_sealed_chat("7", SealedChat::Person("11"), u64::MAX).unwrap().unwrap();
    assert_eq!(fixture.ids("10").len(), 4);
    assert_eq!(fixture.ids("100").len(), 4);
    assert!(fixture.db.delete_sealed_thread("other", "100").is_err());
}

#[test]
fn another_devices_message_deletion_must_name_the_message_it_means() {
    let mut fixture = Fixture::new();
    let before = fixture.rows();
    let gone = |db: &mut InboxStore, chat, id: &str, from_me, author| db.delete_sealed_message("7", chat, id, from_me, author).unwrap();
    // Another chat's, the wrong side of it, the wrong author, and a plain one.
    for (chat, id, from_me, author) in [
        (SealedChat::Person("9"), "a-1", false, None),
        (SealedChat::Group("300"), "a-1", false, None),
        (SealedChat::Person("8"), "b-1", false, None),
        (SealedChat::Person("8"), "a-1", true, None),
        (SealedChat::Person("8"), "a-2", false, None),
        (SealedChat::Group("300"), "c-1", false, Some("9")),
        (SealedChat::Person("8"), "mid.e1", false, None),
        (SealedChat::Person("11"), "mid.f1", false, None),
    ] {
        assert!(!gone(&mut fixture.db, chat, id, from_me, author), "{id}");
    }
    assert!(before == fixture.rows(), "nothing changed");
    assert!(gone(&mut fixture.db, SealedChat::Person("8"), "a-1", false, None));
    assert!(gone(&mut fixture.db, SealedChat::Person("8"), "a-2", true, None));
    assert!(gone(&mut fixture.db, SealedChat::Group("300"), "c-1", false, Some("8")));
    assert_eq!(fixture.ids("100"), ["a-3", "a-4"]);
    only_that_chat(&before, &fixture.rows(), &["100", "300"], &["a-", "c-"]);
    // One that has not arrived is refused when it does.
    assert!(!gone(&mut fixture.db, SealedChat::Person("8"), "a-later", false, None));
    fixture.db.insert_attachment("7", &message("a-later", "100", "8", 90_000), MessageKind::Image).unwrap();
    assert!(fixture.db.message("a-later").unwrap().is_none());
    assert!(fixture.db.apply_changes("7", &[InboxChange::Reaction { message_id: "a-1".into(), sender_id: "8".into(),
        emoji: "👍".into(), timestamp_ms: 99 }]).unwrap().len() == 1);
}
