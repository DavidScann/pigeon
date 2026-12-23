#![cfg(feature = "sqlite")]
//! People suggested from saved chats. All data is synthetic.

use messenger_core::sqlite::inbox::{
    ContactName, InboxReader, InboxStore, MAX_SUGGESTED, ParticipantChange, SuggestedPerson, ThreadFolder, ThreadMeta,
};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const ME: &str = "100";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-suggested-{}-{}",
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
    fn read(&self, groups: bool, limit: usize) -> Vec<SuggestedPerson> {
        InboxReader::default().suggested_people(&self.path(), ME, groups, limit).unwrap()
    }
    fn ids(&self, groups: bool) -> Vec<String> {
        self.read(groups, MAX_SUGGESTED).into_iter().map(|p| p.user_id).collect()
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A chat with these members, last active at `at`. `kind` is the server's thread type.
fn chat(store: &mut InboxStore, id: &str, kind: i64, at: u64, members: &[&str]) {
    let thread = ThreadMeta {
        thread_id: id.into(),
        name: None,
        kind,
        encrypted: kind == 15 || kind == 16,
        last_activity_ms: at,
        unread_count: None,
        has_messages: false,
    };
    store.upsert_threads(ME, &[thread]).unwrap();
    let changes: Vec<_> = members
        .iter()
        .map(|member| ParticipantChange::Add { thread_id: id.into(), contact_id: (*member).into() })
        .collect();
    store.apply_participants(ME, &changes).unwrap();
}

fn names(store: &mut InboxStore, people: &[(&str, &str)]) {
    let rows: Vec<_> = people
        .iter()
        .map(|(id, name)| ContactName { contact_id: (*id).into(), name: Some((*name).into()) })
        .collect();
    store.upsert_contacts(ME, &rows).unwrap();
}

fn person(id: &str, name: &str, thread: Option<&str>) -> SuggestedPerson {
    SuggestedPerson { user_id: id.into(), name: name.into(), thread: thread.map(str::to_owned) }
}

#[test]
fn one_to_one_people_come_newest_first_and_group_people_only_after_them_when_asked() {
    let db = Database::new();
    let mut store = db.open();
    names(&mut store, &[("201", "Ada"), ("202", "Bo"), ("203", "Cy"), ("204", "Dee")]);
    chat(&mut store, "201", 1, 10, &[ME, "201"]);
    chat(&mut store, "g", 2, 90, &[ME, "203", "201", "204"]);
    chat(&mut store, "e", 15, 50, &["202", ME]);
    assert_eq!(db.read(false, MAX_SUGGESTED), [person("202", "Bo", Some("e")), person("201", "Ada", Some("201"))]);
    assert_eq!(
        db.read(true, MAX_SUGGESTED),
        [
            person("202", "Bo", Some("e")),
            person("201", "Ada", Some("201")),
            person("203", "Cy", None),
            person("204", "Dee", None),
        ]
    );
    // A newer saved message moves the chat up, as in the chat list.
    Connection::open(db.path())
        .unwrap()
        .execute("INSERT INTO inbox_messages VALUES('m','201','201','hi',99)", [])
        .unwrap();
    assert_eq!(db.ids(false), ["201", "202"]);
}

#[test]
fn a_person_with_two_chats_is_listed_once_with_the_newer_one() {
    let db = Database::new();
    let mut store = db.open();
    names(&mut store, &[("201", "Ada")]);
    chat(&mut store, "201", 1, 10, &[ME, "201"]);
    chat(&mut store, "e", 15, 20, &[ME, "201"]);
    assert_eq!(db.read(true, MAX_SUGGESTED), [person("201", "Ada", Some("e"))]);
}

#[test]
fn blocked_people_nameless_people_self_and_unreachable_folders_are_left_out() {
    let db = Database::new();
    let mut store = db.open();
    names(&mut store, &[("201", "Blocked"), ("202", "202"), ("204", "Request"), ("205", "Spam"), ("206", "Archived")]);
    names(&mut store, &[(ME, "Me"), ("207", "Hidden"), ("208", "Shown"), ("209", "Left group")]);
    chat(&mut store, "201", 1, 90, &[ME, "201"]);
    // A name that is only the account number, and no name at all.
    chat(&mut store, "202", 1, 80, &[ME, "202"]);
    chat(&mut store, "203", 1, 70, &[ME, "203"]);
    chat(&mut store, "204", 1, 60, &[ME, "204"]);
    chat(&mut store, "205", 1, 55, &[ME, "205"]);
    chat(&mut store, "206", 1, 50, &[ME, "206"]);
    chat(&mut store, "207", 1, 45, &[ME, "207"]);
    chat(&mut store, "self", 1, 40, &[ME]);
    chat(&mut store, "208", 1, 30, &[ME, "208"]);
    chat(&mut store, "g", 2, 20, &[ME, "201", "202", "203"]);
    chat(&mut store, "gone", 2, 10, &["209", "201"]);
    store.set_blocked(ME, &[("201".into(), true)]).unwrap();
    store
        .set_thread_folders(ME, &[
            ("204".into(), ThreadFolder::Requests),
            ("205".into(), ThreadFolder::Spam),
            ("206".into(), ThreadFolder::Archived),
            ("207".into(), ThreadFolder::Hidden),
        ])
        .unwrap();
    assert_eq!(db.read(true, MAX_SUGGESTED), [person("208", "Shown", Some("208"))]);
}

#[test]
fn the_number_of_people_chats_and_members_is_bounded() {
    let db = Database::new();
    let mut store = db.open();
    let people: Vec<(String, String)> = (0..140).map(|i| (format!("{}", 1000 + i), format!("Person {i}"))).collect();
    let rows: Vec<(&str, &str)> = people.iter().map(|(id, name)| (id.as_str(), name.as_str())).collect();
    names(&mut store, &rows);
    // Newest first: 101 chats without a named person, then one that has one.
    for i in 0..101u64 {
        let id = format!("{}", 5000 + i);
        chat(&mut store, &id, 1, 1000 - i, &[ME, &id]);
    }
    chat(&mut store, "1000", 1, 1, &[ME, "1000"]);
    assert_eq!(db.ids(false), Vec::<String>::new(), "only the newest hundred chats are looked at");
    // Members past the fiftieth of one group are not looked at.
    let mut members = vec![ME];
    members.extend(people.iter().take(60).map(|(id, _)| id.as_str()));
    chat(&mut store, "g", 2, 5000, &members);
    let found = db.read(true, MAX_SUGGESTED);
    assert_eq!(found.len(), MAX_SUGGESTED);
    assert_eq!(found[0].user_id, "1000");
    assert_eq!(db.read(true, 3).len(), 3);
    let mut reader = InboxReader::default();
    for limit in [0, MAX_SUGGESTED + 1] {
        assert_eq!(reader.suggested_people(&db.path(), ME, true, limit).unwrap_err().code(), "input_invalid");
    }
    assert!(reader.suggested_people(&db.path(), "999", true, 5).is_err(), "another account reads nothing");
}

#[test]
fn members_past_the_bound_of_a_group_are_not_looked_at() {
    let db = Database::new();
    let mut store = db.open();
    names(&mut store, &[("201", "Past the bound")]);
    let others: Vec<String> = (0..49).map(|i| format!("{}", 3000 + i)).collect();
    let mut members = vec![ME];
    members.extend(others.iter().map(String::as_str));
    members.push("201");
    chat(&mut store, "g", 2, 5, &members);
    assert!(db.ids(true).is_empty());
}

#[test]
fn the_account_s_own_name_is_read_only_when_it_is_a_name() {
    let db = Database::new();
    let mut store = db.open();
    let own = || InboxReader::default().account_name(&db.path(), ME).unwrap();
    assert_eq!(own(), None);
    names(&mut store, &[("200", "Someone Else")]);
    assert_eq!(own(), None);
    for number in [ME, "4471"] {
        names(&mut store, &[(ME, number)]);
        assert_eq!(own(), None, "a number is not a name");
    }
    names(&mut store, &[(ME, "My Own Name")]);
    assert_eq!(own().as_deref(), Some("My Own Name"));
}

#[test]
fn a_persons_shared_groups_are_the_ones_both_are_in() {
    let db = Database::new();
    let mut store = db.open();
    names(&mut store, &[("7", "Sample Seven"), ("8", "Sample Eight")]);
    chat(&mut store, "plain", 2, 10, &[ME, "7", "8"]);
    chat(&mut store, "sealed", 16, 30, &[ME, "7"]);
    chat(&mut store, "one", 1, 40, &[ME, "7"]);
    chat(&mut store, "theirs", 2, 50, &["7", "8"]);
    chat(&mut store, "without", 2, 60, &[ME, "8"]);
    chat(&mut store, "asked", 2, 70, &[ME, "7"]);
    store.set_thread_folders(ME, &[("asked".into(), ThreadFolder::Requests)]).unwrap();
    let mut reader = InboxReader::default();
    let found = reader.person(&db.path(), ME, "7").unwrap();
    assert_eq!((found.name.as_str(), found.blocked), ("Sample Seven", false));
    let threads: Vec<_> = found.groups.iter().map(|(thread, _)| thread.as_str()).collect();
    assert_eq!(threads, ["sealed", "plain"]);
    assert!(found.groups.iter().all(|(_, title)| !title.is_empty()));
    assert!(reader.person(&db.path(), ME, ME).unwrap().groups.is_empty());
    assert!(reader.person(&db.path(), "999", "7").is_err(), "another account reads nothing");
}
