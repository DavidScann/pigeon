#![cfg(feature = "sqlite")]
//! Contact names and participants in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    ContactName, InboxReader, InboxStore, ParticipantChange, ThreadMeta, ThreadPeer, MAX_ADOPTED_KEYS, MAX_DIRECTORY_UPDATES,
};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const ME: &str = "account-a";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-directory-{}-{}",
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
    /// A store created before thread metadata and contact names existed.
    fn old(&self) {
        Connection::open(self.path())
            .unwrap()
            .execute_batch(
                "CREATE TABLE inbox_meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),account TEXT NOT NULL,checkpoint TEXT,revision INTEGER NOT NULL CHECK(revision>=0),last_expected TEXT,last_ids TEXT NOT NULL) STRICT;
                 CREATE TABLE inbox_messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,sender_id TEXT NOT NULL,body TEXT NOT NULL,timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0)) STRICT;
                 CREATE TABLE inbox_checkpoints(cursor TEXT PRIMARY KEY) STRICT;
                 CREATE INDEX inbox_thread_messages ON inbox_messages(thread_id,timestamp_ms,id);
                 INSERT INTO inbox_meta VALUES(1,'account-a',NULL,0,NULL,'[]');
                 INSERT INTO inbox_messages VALUES('m1','t1','s','hello',5);
                 PRAGMA application_id=1296517454;
                 PRAGMA user_version=1;",
            )
            .unwrap();
    }
    fn tables(&self) -> i64 {
        Connection::open(self.path())
            .unwrap()
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name IN ('inbox_contacts','inbox_participants')",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn contact(id: &str, name: Option<&str>) -> ContactName {
    ContactName { contact_id: id.into(), name: name.map(str::to_owned) }
}
fn add(thread: &str, contact: &str) -> ParticipantChange {
    ParticipantChange::Add { thread_id: thread.into(), contact_id: contact.into() }
}
fn thread(id: &str, name: Option<&str>, kind: i64, encrypted: bool, activity: u64) -> ThreadMeta {
    ThreadMeta {
        thread_id: id.into(),
        name: name.map(str::to_owned),
        kind,
        encrypted,
        last_activity_ms: activity,
        unread_count: None,
        has_messages: false,
    }
}
fn titles(db: &Database) -> Vec<(String, Option<String>)> {
    InboxReader::default()
        .thread_metas_page(&db.path(), ME, None, 100)
        .unwrap()
        .threads
        .into_iter()
        .map(|t| (t.thread_id, t.name))
        .collect()
}
fn title(db: &Database, id: &str) -> Option<String> {
    titles(db).into_iter().find(|(thread, _)| thread == id).unwrap().1
}

#[test]
fn fresh_and_old_stores_gain_the_tables_additively() {
    let db = Database::new();
    drop(db.open());
    assert_eq!(db.tables(), 2);
    for existing in [false, true] {
        let db = Database::new();
        db.old();
        assert_eq!(db.tables(), 0);
        let mut store = if existing {
            InboxStore::open_existing(&db.path(), ME).unwrap()
        } else {
            db.open()
        };
        assert_eq!(db.tables(), 2);
        assert_eq!(store.upsert_contacts(ME, &[contact("c1", Some("Ada Synthetic"))]).unwrap(), 1);
        assert_eq!(store.message("m1").unwrap().unwrap().body, "hello");
        let version: i64 = Connection::open(db.path())
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 1);
    }
}

#[test]
fn read_only_open_of_an_old_store_has_no_names_and_does_not_migrate() {
    let db = Database::new();
    db.old();
    let before = fs::read(db.path()).unwrap();
    let store = InboxStore::open_read_only(&db.path(), ME).unwrap();
    assert_eq!(store.contact_name("c1").unwrap(), None);
    drop(store);
    let mut reader = InboxReader::default();
    assert!(reader.contact_names(&db.path(), ME, &["c1".into()]).unwrap().is_empty());
    assert_eq!(title(&db, "t1"), None);
    assert_eq!(fs::read(db.path()).unwrap(), before);
    assert_eq!(db.tables(), 0);
}

#[test]
fn a_foreign_table_definition_is_refused() {
    let db = Database::new();
    db.old();
    Connection::open(db.path()).unwrap().execute_batch("CREATE TABLE inbox_contacts(x)").unwrap();
    assert_eq!(InboxStore::open_existing(&db.path(), ME).err().unwrap().code(), "schema_unsupported");
}

#[test]
fn contact_names_are_monotonic() {
    let db = Database::new();
    let mut store = db.open();
    assert_eq!(store.upsert_contacts(ME, &[contact("c1", None)]).unwrap(), 1);
    assert_eq!(store.contact_name("c1").unwrap(), None);
    assert_eq!(store.upsert_contacts(ME, &[contact("c1", Some("Ada Synthetic"))]).unwrap(), 1);
    assert_eq!(store.upsert_contacts(ME, &[contact("c1", Some("Ada Synthetic"))]).unwrap(), 0);
    // A missing, empty or blank name never erases a known one.
    for blank in [None, Some(""), Some("   ")] {
        assert_eq!(store.upsert_contacts(ME, &[contact("c1", blank)]).unwrap(), 0);
        assert_eq!(store.contact_name("c1").unwrap().as_deref(), Some("Ada Synthetic"));
    }
    assert_eq!(store.upsert_contacts(ME, &[contact("c1", Some("Ada S. Synthetic"))]).unwrap(), 1);
    assert_eq!(store.contact_name("c1").unwrap().as_deref(), Some("Ada S. Synthetic"));
    // A blank name for an unseen contact stores no name at all.
    store.upsert_contacts(ME, &[contact("c2", Some("  "))]).unwrap();
    assert_eq!(store.contact_name("c2").unwrap(), None);
}

#[test]
fn bounds_and_owner_are_enforced_atomically() {
    let db = Database::new();
    let mut store = db.open();
    assert_eq!(
        store.upsert_contacts("account-b", &[contact("c1", Some("x"))]).unwrap_err().code(),
        "owner_mismatch"
    );
    assert_eq!(store.apply_participants("account-b", &[add("t", "c")]).unwrap_err().code(), "owner_mismatch");
    let many: Vec<_> = (0..=MAX_DIRECTORY_UPDATES).map(|i| contact(&format!("c{i}"), None)).collect();
    assert_eq!(store.upsert_contacts(ME, &many).unwrap_err().code(), "input_invalid");
    let long = "n".repeat(513);
    assert_eq!(
        store
            .upsert_contacts(ME, &[contact("good", Some("Fine")), contact("bad", Some(&long))])
            .unwrap_err()
            .code(),
        "input_invalid"
    );
    assert_eq!(store.contact_name("good").unwrap(), None);
    assert_eq!(store.upsert_contacts(ME, &[contact("", None)]).unwrap_err().code(), "input_invalid");
    let too_many: Vec<_> = (0..=MAX_DIRECTORY_UPDATES).map(|i| add("t", &format!("c{i}"))).collect();
    assert_eq!(store.apply_participants(ME, &too_many).unwrap_err().code(), "input_invalid");
    assert_eq!(
        store.apply_participants(ME, &[add("t", "ok"), add("t", "")]).unwrap_err().code(),
        "input_invalid"
    );
    assert_eq!(
        Connection::open(db.path())
            .unwrap()
            .query_row("SELECT count(*) FROM inbox_participants", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn participants_add_remove_and_clear_in_order() {
    let db = Database::new();
    let mut store = db.open();
    let changed = store
        .apply_participants(ME, &[add("t", "c1"), add("t", "c2"), add("t", "c1"), add("u", "c1")])
        .unwrap();
    assert_eq!(changed, 3);
    let remove = ParticipantChange::Remove { thread_id: "t".into(), contact_id: "c1".into() };
    assert_eq!(store.apply_participants(ME, &[remove.clone(), remove]).unwrap(), 1);
    // Clear then re-add in one call keeps only the re-added rows.
    let clear = ParticipantChange::Clear { thread_id: "t".into() };
    assert_eq!(store.apply_participants(ME, &[clear, add("t", "c3")]).unwrap(), 2);
    let raw = Connection::open(db.path()).unwrap();
    let mut statement = raw.prepare("SELECT thread_id,contact_id FROM inbox_participants ORDER BY rowid").unwrap();
    let rows: Vec<(String, String)> = statement
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(rows, [("u".into(), "c1".into()), ("t".into(), "c3".into())]);
}

#[test]
fn one_thread_keeps_a_bounded_number_of_participants() {
    let db = Database::new();
    let mut store = db.open();
    let mut stored = 0;
    for start in (0..2_100).step_by(MAX_DIRECTORY_UPDATES) {
        let end = (start + MAX_DIRECTORY_UPDATES).min(2_100);
        let batch: Vec<_> = (start..end).map(|i| add("big", &format!("c{i}"))).collect();
        stored += store.apply_participants(ME, &batch).unwrap();
    }
    assert_eq!(stored, 2_000);
    // Other threads are unaffected by one full thread.
    assert_eq!(store.apply_participants(ME, &[add("small", "c1")]).unwrap(), 1);
}

#[test]
fn unnamed_threads_are_titled_from_other_participants() {
    let db = Database::new();
    let mut store = db.open();
    store
        .upsert_threads(
            ME,
            &[
                thread("dm", None, 1, false, 50),
                thread("group", None, 2, false, 40),
                thread("named", Some("Real name"), 2, false, 30),
                thread("secret", None, 15, true, 20),
                thread("unknown", None, 1, false, 10),
                thread("blank", Some("  "), 1, false, 5),
            ],
        )
        .unwrap();
    store
        .upsert_contacts(
            ME,
            &[
                contact(ME, Some("Me Synthetic")),
                contact("ann", Some("Ann Synthetic")),
                contact("bob", Some("Bob Synthetic")),
                contact("cy", Some("Cy Synthetic")),
                contact("di", Some("Di Synthetic")),
                contact("mute", None),
            ],
        )
        .unwrap();
    store
        .apply_participants(
            ME,
            &[
                add("dm", ME), add("dm", "ann"),
                add("group", "ann"), add("group", ME), add("group", "bob"), add("group", "cy"), add("group", "di"),
                add("named", "ann"),
                add("secret", "bob"), add("secret", ME),
                add("unknown", "mute"),
                add("blank", "di"),
            ],
        )
        .unwrap();
    assert_eq!(title(&db, "dm").as_deref(), Some("Ann Synthetic"));
    // Up to three names, never the account, in the order the participants arrived.
    assert_eq!(title(&db, "group").as_deref(), Some("Ann Synthetic, Bob Synthetic, Cy Synthetic"));
    // A name the server sent wins and is never rewritten.
    assert_eq!(title(&db, "named").as_deref(), Some("Real name"));
    // Encrypted threads are named too.
    assert_eq!(title(&db, "secret").as_deref(), Some("Bob Synthetic"));
    // Nothing known: the caller falls back to the ID.
    assert_eq!(title(&db, "unknown"), None);
    assert_eq!(title(&db, "blank").as_deref(), Some("Di Synthetic"));
    // The stored rows are unchanged.
    assert_eq!(store.thread_meta("dm").unwrap().unwrap().name, None);
}

#[test]
fn a_private_thread_without_participant_rows_uses_the_contact_with_its_id() {
    let db = Database::new();
    let mut store = db.open();
    store.upsert_threads(ME, &[thread("ann", None, 1, false, 5)]).unwrap();
    store.upsert_contacts(ME, &[contact("ann", Some("Ann Synthetic"))]).unwrap();
    // A thread known only from its messages is titled too.
    let raw = Connection::open(db.path()).unwrap();
    raw.execute_batch("INSERT INTO inbox_messages VALUES('m1','bob','bob','hi',9)").unwrap();
    drop(raw);
    store.upsert_contacts(ME, &[contact("bob", Some("Bob Synthetic"))]).unwrap();
    assert_eq!(title(&db, "ann").as_deref(), Some("Ann Synthetic"));
    assert_eq!(title(&db, "bob").as_deref(), Some("Bob Synthetic"));
}

#[test]
fn a_chat_with_yourself_is_titled_with_your_own_name() {
    let db = Database::new();
    let mut store = db.open();
    store.upsert_contacts(ME, &[contact(ME, Some("Me Synthetic")), contact("ann", Some("Ann Synthetic"))]).unwrap();
    // Encrypted and plain one-to-one chats whose only member is the account.
    store.upsert_threads(ME, &[thread("1000000000000071", None, 15, true, 9), thread("1000000000000072", None, 1, false, 8)]).unwrap();
    store.apply_participants(ME, &[add("1000000000000071", ME), add("1000000000000072", ME)]).unwrap();
    // A plain thread keyed by the account's own ID, listed once it holds a message.
    store.upsert_threads(ME, &[thread(ME, None, 1, false, 7)]).unwrap();
    say(&db, "mid.own", ME, 7);
    assert_eq!(title(&db, "1000000000000071").as_deref(), Some("Me Synthetic"));
    assert_eq!(title(&db, "1000000000000072").as_deref(), Some("Me Synthetic"));
    assert_eq!(title(&db, ME).as_deref(), Some("Me Synthetic"));
    // A named chat keeps the server's name, and other chats are untouched.
    store.upsert_threads(ME, &[thread("1000000000000073", Some("Notes"), 15, true, 6), thread("1000000000000074", None, 15, true, 5)]).unwrap();
    store.apply_participants(ME, &[add("1000000000000073", ME), add("1000000000000074", ME), add("1000000000000074", "ann")]).unwrap();
    assert_eq!(title(&db, "1000000000000073").as_deref(), Some("Notes"));
    assert_eq!(title(&db, "1000000000000074").as_deref(), Some("Ann Synthetic"));
    // A group with only the account in it is not a chat with yourself.
    store.upsert_threads(ME, &[thread("1000000000000075", None, 2, false, 4)]).unwrap();
    store.apply_participants(ME, &[add("1000000000000075", ME)]).unwrap();
    assert_eq!(title(&db, "1000000000000075"), None);
}

#[test]
fn a_chat_with_yourself_without_a_row_is_titled_when_opened_too() {
    let db = Database::new();
    let mut store = db.open();
    store.upsert_contacts(ME, &[contact(ME, Some("Me Synthetic")), contact("bob", Some("Bob Synthetic"))]).unwrap();
    let raw = Connection::open(db.path()).unwrap();
    raw.execute_batch("INSERT INTO inbox_messages VALUES('m1','account-a','account-a','sample note',9)").unwrap();
    drop(raw);
    let mut reader = InboxReader::default();
    assert_eq!(title(&db, ME).as_deref(), Some("Me Synthetic"));
    assert_eq!(reader.chat_heading(&db.path(), ME, ME).unwrap().as_deref(), Some("Me Synthetic"));
    // Only the account's own ID gets that: another unknown thread has no heading.
    assert_eq!(reader.chat_heading(&db.path(), ME, "bob").unwrap(), None);
}

#[test]
fn paging_with_derived_titles_keeps_cursors_stable() {
    let db = Database::new();
    let mut store = db.open();
    let threads: Vec<_> = (1..=5).map(|i| thread(&format!("t{i}"), None, 1, false, i * 10)).collect();
    store.upsert_threads(ME, &threads).unwrap();
    store.upsert_contacts(ME, &[contact("t3", Some("Cy Synthetic"))]).unwrap();
    let mut reader = InboxReader::default();
    let first = reader.thread_metas_page(&db.path(), ME, None, 2).unwrap();
    let cursor = first.next_cursor.clone().expect("more");
    let rest = reader.thread_metas_page(&db.path(), ME, Some(&cursor), 10).unwrap();
    let all: Vec<_> = first.threads.iter().chain(&rest.threads).map(|t| t.thread_id.as_str()).collect();
    assert_eq!(all, ["t5", "t4", "t3", "t2", "t1"]);
    assert_eq!(rest.threads[0].name.as_deref(), Some("Cy Synthetic"));
}

#[test]
fn sender_names_resolve_known_contacts_only() {
    let db = Database::new();
    let mut store = db.open();
    store.upsert_contacts(ME, &[contact("ann", Some("Ann Synthetic")), contact("mute", None)]).unwrap();
    let mut reader = InboxReader::default();
    let ids: Vec<String> = ["ann", "mute", "ghost"].map(String::from).to_vec();
    let found = reader.contact_names(&db.path(), ME, &ids).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found["ann"], "Ann Synthetic");
    assert!(reader.contact_names(&db.path(), ME, &[]).unwrap().is_empty());
    let over: Vec<String> = (0..101).map(|i| format!("c{i}")).collect();
    assert!(reader.contact_names(&db.path(), ME, &over).is_err());
    assert!(reader.contact_names(&db.path(), "account-b", &ids).is_err());
    assert!(reader.contact_names(&db.path(), ME, &["".into()]).is_err());
}

/// An encrypted chat thread as the web sync stores it, with its participants.
fn chat(store: &mut InboxStore, id: &str, encrypted: bool, members: &[&str]) {
    store.upsert_threads(ME, &[thread(id, None, if encrypted { 15 } else { 1 }, encrypted, 5)]).unwrap();
    let changes: Vec<_> = members.iter().map(|member| add(id, member)).collect();
    store.apply_participants(ME, &changes).unwrap();
}
fn say(db: &Database, id: &str, thread: &str, at: u64) {
    Connection::open(db.path())
        .unwrap()
        .execute("INSERT INTO inbox_messages VALUES(?1,?2,'peer','hello',?3)", (id, thread, at as i64))
        .unwrap();
}
fn ids(store: &InboxStore, thread: &str) -> Vec<String> {
    let page = store.history_page(ME, thread, None, 50).unwrap();
    page.messages.into_iter().map(|m| m.id).collect()
}
fn owner_of(db: &Database, id: &str) -> String {
    Connection::open(db.path())
        .unwrap()
        .query_row("SELECT thread_id FROM inbox_messages WHERE id=?1", [id], |r| r.get(0))
        .unwrap()
}

#[test]
fn orphan_messages_move_into_the_one_encrypted_private_thread() {
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, "1234567890123456", true, &[ME, "100000000000001"]);
    say(&db, "m1", "100000000000001", 10);
    say(&db, "m2", "100000000000001", 20);
    say(&db, "m3", "1234567890123456", 5);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 2);
    assert_eq!(ids(&store, "1234567890123456"), ["m2", "m1", "m3"]);
    assert!(ids(&store, "100000000000001").is_empty());
    // The thread list now holds one entry carrying the newest message time.
    let page = InboxReader::default().thread_metas_page(&db.path(), ME, None, 10).unwrap();
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].thread_id, "1234567890123456");
    assert_eq!(page.threads[0].last_activity_ms, 20);
    assert!(page.threads[0].has_messages);
    // Nothing is left to move.
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
}

#[test]
fn a_chat_opened_before_it_has_a_row_is_named_and_found_again() {
    let db = Database::new();
    let mut store = db.open();
    let mut reader = InboxReader::default();
    let peer = "100000000000001";
    say(&db, "m1", peer, 10);
    assert_eq!(reader.chat_heading(&db.path(), ME, peer).unwrap(), None);
    store.upsert_contacts(ME, &[ContactName { contact_id: peer.into(), name: Some("Ada".into()) }]).unwrap();
    assert_eq!(reader.chat_heading(&db.path(), ME, peer).unwrap().as_deref(), Some("Ada"));
    assert_eq!(reader.chat_home(&db.path(), ME, peer).unwrap(), None);
    chat(&mut store, "1234567890123456", true, &[ME, peer]);
    assert_eq!(reader.chat_home(&db.path(), ME, peer).unwrap().as_deref(), Some("1234567890123456"));
    assert_eq!(reader.chat_home(&db.path(), ME, "1234567890123456").unwrap(), None);
}

/// The messages of a chat started on another device can come without any row for it.
#[test]
fn a_chat_known_by_its_messages_alone_can_be_answered() {
    let db = Database::new();
    let mut store = db.open();
    let peer = "100000000000001";
    store.upsert_contacts(ME, &[ContactName { contact_id: peer.into(), name: Some("Ada".into()) }]).unwrap();
    let from = |id: &str, thread: &str, who: &str| {
        Connection::open(db.path()).unwrap()
            .execute("INSERT INTO inbox_messages VALUES(?1,?2,?3,'hello',10)", (id, thread, who)).unwrap();
    };
    let route = |store: &InboxStore, id: &str| store.thread_route(ME, id).unwrap().peer;
    let shares = |store: &InboxStore| store.may_share_activity(ME, peer, &Default::default()).unwrap();
    assert_eq!(route(&store, peer), ThreadPeer::Unknown, "a person alone is no chat");
    assert_eq!(store.thread_with_peer(ME, peer).unwrap(), None);

    from("1", peer, peer);
    assert_eq!(route(&store, peer), ThreadPeer::Peer(peer.into()));
    assert!(!shares(&store), "it may be a request until it is answered");
    from("2", peer, ME);
    assert!(shares(&store));
    assert_eq!(store.thread_with_peer(ME, peer).unwrap().as_deref(), Some(peer));
    let call = store.call_target(ME, peer).unwrap().unwrap();
    assert_eq!((call.peer.as_str(), call.encrypted, call.title.as_deref()), (peer, true, Some("Ada")));
    let page = InboxReader::default().thread_metas_page(&db.path(), ME, None, 10).unwrap();
    assert_eq!((page.threads[0].kind, page.threads[0].encrypted, page.threads[0].name.as_deref()), (15, true, Some("Ada")));

    let info = InboxReader::default().chat_info(&db.path(), ME, peer).unwrap().unwrap();
    assert_eq!((info.described, info.kind, info.encrypted, info.peer.as_deref()), (false, 15, true, Some(peer)));
    assert_eq!(info.members[0].name.as_deref(), Some("Ada"));

    // A plain chat, a group and a chat someone else wrote in are not taken for one.
    from("mid.1", "100000000000002", "100000000000002");
    from("3", "100000000000003", ME);
    from("4", "100000000000004", "100000000000004");
    from("5", "100000000000004", "100000000000005");
    for id in ["100000000000002", "100000000000003", "100000000000004", ME] {
        assert_eq!(route(&store, id), ThreadPeer::Unknown, "{id}");
    }

    // Its row decides once it is there, and what was written before moves along.
    chat(&mut store, "1234567890123456", true, &[ME, peer]);
    assert_eq!(store.thread_with_peer(ME, peer).unwrap().as_deref(), Some("1234567890123456"));
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 2);
    assert_eq!(route(&store, peer), ThreadPeer::Unknown);
}

#[test]
fn a_blocked_person_is_not_written_to_in_a_chat_without_a_row() {
    let db = Database::new();
    let mut store = db.open();
    let peer = "100000000000001";
    Connection::open(db.path()).unwrap().execute("INSERT INTO inbox_messages VALUES('1',?1,?1,'hello',10)", [peer]).unwrap();
    store.set_blocked(ME, &[(peer.into(), true)]).unwrap();
    assert!(store.thread_route(ME, peer).unwrap().blocked);
}

#[test]
fn messages_filed_under_our_own_id_move_into_the_one_chat_with_ourselves() {
    let db = Database::new();
    let mut store = db.open();
    say(&db, "m1", ME, 10);
    say(&db, "m2", ME, 20);
    // No thread yet.
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    chat(&mut store, "1234567890123456", true, &[ME]);
    // A chat with someone else never takes them.
    chat(&mut store, "other", true, &[ME, "peer"]);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 2);
    assert_eq!(ids(&store, "1234567890123456"), ["m2", "m1"]);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
}

#[test]
fn messages_under_our_own_id_stay_when_the_chat_with_ourselves_is_not_exactly_one() {
    let db = Database::new();
    let mut store = db.open();
    say(&db, "m1", ME, 10);
    chat(&mut store, "t-a", true, &[ME]);
    chat(&mut store, "t-b", true, &[ME]);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    assert_eq!(owner_of(&db, "m1"), ME);
    // A plain thread alone is not a destination, and an encrypted row with the account's ID keeps its own.
    let db = Database::new();
    let mut store = db.open();
    say(&db, "m1", ME, 10);
    chat(&mut store, "t-plain", false, &[ME]);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    chat(&mut store, "t-self", true, &[ME]);
    store.upsert_threads(ME, &[thread(ME, None, 1, true, 7)]).unwrap();
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    assert_eq!(owner_of(&db, "m1"), ME);
}

/// The server also sends a plain row with the account's own ID, and nothing in it.
#[test]
fn an_empty_plain_row_does_not_split_the_chat_with_ourselves() {
    let db = Database::new();
    let mut store = db.open();
    let listed = |db: &Database| {
        let mut ids: Vec<String> = titles(db).into_iter().map(|(id, _)| id).collect();
        ids.sort();
        ids
    };
    store.upsert_threads(ME, &[thread(ME, None, 1, false, 7)]).unwrap();
    assert_eq!(listed(&db), [ME], "alone, the plain row is the chat");
    say(&db, "7541", ME, 10);
    chat(&mut store, "1234567890123456", true, &[ME]);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 1);
    assert_eq!(ids(&store, "1234567890123456"), ["7541"]);
    assert_eq!(listed(&db), ["1234567890123456"]);
    // A plain message belongs to the plain row, which is then listed.
    say(&db, "mid.1", ME, 20);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    assert_eq!(owner_of(&db, "mid.1"), ME);
    assert_eq!(listed(&db), ["1234567890123456", ME]);
}

#[test]
fn orphans_stay_when_the_match_is_not_exactly_one_encrypted_private_thread() {
    let db = Database::new();
    let mut store = db.open();
    // Not encrypted.
    chat(&mut store, "t-plain", false, &[ME, "p1"]);
    // A third participant.
    chat(&mut store, "t-group", true, &[ME, "p2", "someone"]);
    // The account is not a participant.
    chat(&mut store, "t-other", true, &["p3", "someone"]);
    // Only the peer.
    chat(&mut store, "t-solo", true, &["p4"]);
    // Two candidates.
    chat(&mut store, "t-a", true, &[ME, "p5"]);
    chat(&mut store, "t-b", true, &["p5", ME]);
    for (n, key) in ["p1", "p2", "p3", "p4", "p5", "nobody"].into_iter().enumerate() {
        say(&db, &format!("m{n}"), key, 10);
    }
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    for (n, key) in ["p1", "p2", "p3", "p4", "p5", "nobody"].into_iter().enumerate() {
        assert_eq!(owner_of(&db, &format!("m{n}")), key);
    }
}

#[test]
fn messages_of_a_thread_with_a_row_are_never_moved() {
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, "t-enc", true, &[ME, "peer"]);
    // The peer key also has a thread row, so its messages belong to it.
    store.upsert_threads(ME, &[thread("peer", None, 1, false, 7)]).unwrap();
    say(&db, "m1", "peer", 10);
    say(&db, "m2", "t-enc", 11);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    assert_eq!(owner_of(&db, "m1"), "peer");
    assert_eq!(owner_of(&db, "m2"), "t-enc");
}

#[test]
fn adoption_waits_for_the_participants_and_then_follows_a_late_thread() {
    let db = Database::new();
    let mut store = db.open();
    say(&db, "m1", "peer", 10);
    // No thread table content at all.
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    chat(&mut store, "t-enc", true, &[ME]);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    store.apply_participants(ME, &[add("t-enc", "peer")]).unwrap();
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 1);
    assert_eq!(owner_of(&db, "m1"), "t-enc");
}

#[test]
fn unresolvable_history_cannot_starve_a_late_valid_match() {
    let db = Database::new();
    let mut store = db.open();
    Connection::open(db.path()).unwrap().execute(
        "WITH RECURSIVE n(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM n WHERE i<?1)
         INSERT INTO inbox_messages SELECT 'm'||i,'a'||i,'other','fixture',i FROM n",
        [MAX_ADOPTED_KEYS as i64]).unwrap();
    chat(&mut store, "destination", true, &[ME, "z"]);
    say(&db, "last", "z", 100);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 1);
    assert_eq!(owner_of(&db, "last"), "destination");
    assert_eq!(owner_of(&db, "m0"), "a0");
}

#[test]
fn adoption_is_bounded_and_checks_the_owner() {
    let db = Database::new();
    let mut store = db.open();
    assert!(store.adopt_orphan_messages("account-b").is_err());
    let count = MAX_ADOPTED_KEYS + 5;
    let mut changes = Vec::new();
    let mut threads = Vec::new();
    for i in 0..count {
        let id = format!("t{i}");
        threads.push(thread(&id, None, 15, true, 5));
        changes.push(add(&id, ME));
        changes.push(add(&id, &format!("p{i}")));
    }
    for chunk in threads.chunks(500) {
        store.upsert_threads(ME, chunk).unwrap();
    }
    for chunk in changes.chunks(MAX_DIRECTORY_UPDATES) {
        store.apply_participants(ME, chunk).unwrap();
    }
    for i in 0..count {
        say(&db, &format!("m{i}"), &format!("p{i}"), 10);
    }
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), MAX_ADOPTED_KEYS);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 5);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
}

#[test]
fn an_old_store_without_directory_tables_adopts_nothing() {
    let db = Database::new();
    db.old();
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
}

#[test]
fn the_peer_of_an_encrypted_one_to_one_thread_is_found_and_nothing_else_is_one() {
    use messenger_core::sqlite::inbox::ThreadPeer;
    let db = Database::new();
    let mut store = db.open();
    // No thread table content yet.
    assert_eq!(store.encrypted_peer(ME, "t-enc").unwrap(), ThreadPeer::Unknown);
    chat(&mut store, "t-enc", true, &[ME, "peer"]);
    chat(&mut store, "t-plain", false, &[ME, "peer"]);
    chat(&mut store, "t-group", true, &[ME, "p1", "p2"]);
    chat(&mut store, "t-alone", true, &[ME]);
    chat(&mut store, "t-others", true, &["p1", "p2"]);
    chat(&mut store, "t-late", true, &[]);
    assert_eq!(store.encrypted_peer(ME, "t-enc").unwrap(), ThreadPeer::Peer("peer".into()));
    assert_eq!(store.encrypted_peer(ME, "t-plain").unwrap(), ThreadPeer::NotEncrypted);
    assert_eq!(store.encrypted_peer(ME, "t-group").unwrap(), ThreadPeer::NotOneToOne);
    assert_eq!(store.encrypted_peer(ME, "t-alone").unwrap(), ThreadPeer::Itself);
    // Alone, but without the account: nobody to send to.
    chat(&mut store, "t-stranger", true, &["peer"]);
    assert_eq!(store.encrypted_peer(ME, "t-stranger").unwrap(), ThreadPeer::NotOneToOne);
    // The same list in a thread that is not an encrypted one-to-one.
    chat(&mut store, "t-plain-alone", false, &[ME]);
    assert_eq!(store.encrypted_peer(ME, "t-plain-alone").unwrap(), ThreadPeer::NotEncrypted);
    assert_eq!(store.encrypted_peer(ME, "t-others").unwrap(), ThreadPeer::NotOneToOne);
    assert_eq!(store.encrypted_peer(ME, "t-late").unwrap(), ThreadPeer::Unknown);
    assert_eq!(store.encrypted_peer(ME, "missing").unwrap(), ThreadPeer::Unknown);
    // A group is one by its kind, and only while the account is in it.
    for (id, members) in [("g-ours", &[ME, "p1", "p2"][..]), ("g-left", &["p1", "p2"]), ("g-late", &[])] {
        store.upsert_threads(ME, &[thread(id, None, 16, true, 1)]).unwrap();
        store.apply_participants(ME, &members.iter().map(|m| add(id, m)).collect::<Vec<_>>()).unwrap();
    }
    assert_eq!(store.encrypted_peer(ME, "g-ours").unwrap(), ThreadPeer::Group);
    assert!(store.is_participant(ME, "g-ours", "p2").unwrap());
    assert!(!store.is_participant(ME, "g-ours", "p3").unwrap());
    assert!(!store.is_participant(ME, "g-late", "p1").unwrap());
    assert!(store.is_participant("account-b", "g-ours", "p1").is_err());
    assert_eq!(store.encrypted_peer(ME, "g-left").unwrap(), ThreadPeer::NotOneToOne);
    assert_eq!(store.encrypted_peer(ME, "g-late").unwrap(), ThreadPeer::Unknown);
    // Another account's view, or a bad id, is an error and reveals nothing.
    assert!(store.encrypted_peer("account-b", "t-enc").is_err());
    assert!(store.encrypted_peer(ME, "").is_err());
}

#[test]
fn a_partial_group_cannot_receive_private_history_or_be_a_call_target() {
    use messenger_core::sqlite::inbox::ThreadPeer;
    let db = Database::new();
    let mut store = db.open();
    for (id, kind, encrypted) in [("group",16,true), ("plain",2,false), ("unknown",0,true),
            ("cutover",1,true), ("other",15,false)] {
        store.upsert_threads(ME,&[thread(id,None,kind,encrypted,1)]).unwrap();
        store.apply_participants(ME,&[add(id,ME),add(id,"peer")]).unwrap();
        assert_eq!(store.call_target(ME,id).unwrap(),None);
        assert!(!matches!(store.encrypted_peer(ME,id).unwrap(),ThreadPeer::Peer(_)));
    }
    say(&db,"one","peer",10);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(),0);
    assert_eq!(store.thread_with_peer(ME,"peer").unwrap(),None);
    chat(&mut store,"private",true,&[ME,"peer"]);
    assert_eq!(store.thread_with_peer(ME,"peer").unwrap().as_deref(),Some("private"));
    assert_eq!(store.thread_with_peer(ME,ME).unwrap(),None);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(),1);
    assert_eq!(owner_of(&db,"one"),"private");
}

#[test]
fn a_call_target_is_the_other_person_of_a_one_to_one_thread_plain_or_encrypted() {
    use messenger_core::sqlite::inbox::CallTarget;
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, "t-enc", true, &[ME, "peer"]);
    chat(&mut store, "t-plain", false, &["peer", ME]);
    chat(&mut store, "t-group", false, &[ME, "p1", "p2"]);
    chat(&mut store, "t-late", true, &[]);
    store.upsert_contacts(ME, &[ContactName { contact_id: "peer".into(), name: Some("Pat".into()) }]).unwrap();
    assert_eq!(store.call_target(ME, "t-enc").unwrap(), Some(CallTarget { peer: "peer".into(), encrypted: true, title: Some("Pat".into()) }));
    assert_eq!(store.call_target(ME, "t-plain").unwrap().map(|t| (t.peer, t.encrypted)), Some(("peer".into(), false)));
    assert_eq!(store.call_target(ME, "t-group").unwrap(), None);
    assert_eq!(store.call_target(ME, "t-late").unwrap(), None);
    assert_eq!(store.call_target(ME, "missing").unwrap(), None);
    assert!(store.call_target("account-b", "t-enc").is_err());
    // An incoming call maps to the encrypted one-to-one chat first, and never to a group.
    assert_eq!(store.thread_with_peer(ME, "peer").unwrap().as_deref(), Some("t-enc"));
    assert_eq!(store.thread_with_peer(ME, "p1").unwrap(), None);
    assert_eq!(store.thread_with_peer(ME, "stranger").unwrap(), None);
    assert!(store.thread_with_peer("account-b", "peer").is_err());
}

#[test]
fn cutover_marker_keeps_its_send_guard_but_the_private_chat_owns_the_history() {
    let db = Database::new();
    let mut store = db.open();
    let marker = thread("peer", None, 0, true, 0);
    store.upsert_threads(ME, &[marker.clone()]).unwrap();
    store.upsert_contacts(ME, &[contact("peer", Some("Alex")), contact("other", Some("Alex"))]).unwrap();
    say(&db, "incoming", "peer", 20);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    assert_eq!(titles(&db).len(), 1);
    chat(&mut store, "private", true, &[ME, "peer"]);
    chat(&mut store, "different", true, &[ME, "other"]);
    say(&db, "previous", "private", 10);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 1);
    assert_eq!(ids(&store, "private"), ["incoming", "previous"]);
    assert_eq!(store.thread_meta("peer").unwrap(), Some(marker));
    let mut reader = InboxReader::default();
    let first = reader.thread_summaries_page(&db.path(), ME, None, 1).unwrap();
    assert_eq!(first.rows[0].thread.thread_id, "private");
    let second = reader.thread_summaries_page(&db.path(), ME, first.next_cursor.as_deref(), 1).unwrap();
    assert_eq!(second.rows[0].thread.thread_id, "different");
    assert!(second.next_cursor.is_none());
    assert_eq!(reader.search_chats(&db.path(), ME, "Alex", None, 10).unwrap().rows.len(), 2);
    say(&db, "later", "peer", 30);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 1);
    assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0);
    assert_eq!(ids(&store, "private"), ["later", "incoming", "previous"]);
}

#[test]
fn ambiguous_or_independent_histories_under_a_cutover_key_stay_visible() {
    for case in ["multiple", "member", "plain", "sender", "named", "active"] {
        let db = Database::new();
        let mut store = db.open();
        chat(&mut store, "private", true, &[ME, "peer"]);
        let marker = thread("peer", (case == "named").then_some("Alex"), 0, true, u64::from(case == "active"));
        store.upsert_threads(ME, &[marker]).unwrap();
        if case == "multiple" { chat(&mut store, "second", true, &[ME, "peer"]); }
        if case == "member" { store.apply_participants(ME, &[add("peer", "other")]).unwrap(); }
        say(&db, if case == "plain" { "mid.old" } else { "encrypted" }, "peer", 10);
        if case == "sender" {
            Connection::open(db.path()).unwrap().execute("UPDATE inbox_messages SET sender_id='third'", []).unwrap();
        }
        assert_eq!(store.adopt_orphan_messages(ME).unwrap(), 0, "{case}");
        assert!(titles(&db).iter().any(|(key, _)| key == "peer"), "{case}");
    }
}
