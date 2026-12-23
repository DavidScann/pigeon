use super::*;
use crate::sqlite::inbox::{InboxBatch, InboxMessage, ParticipantChange, ThreadMeta};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
const ME: &str = "7";

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "inbox-usernames-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn db(&self) -> PathBuf {
        self.0.join("db")
    }

    fn find(&self, username: &str) -> Option<String> {
        InboxReader::default().chat_for_username(&self.db(), ME, username).unwrap()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn thread(id: &str, kind: i64, encrypted: bool, at: u64) -> ThreadMeta {
    ThreadMeta {
        thread_id: id.into(),
        name: None,
        kind,
        encrypted,
        last_activity_ms: at,
        unread_count: None,
        has_messages: false,
    }
}

fn name(contact: &str, username: Option<&str>) -> (String, Option<String>) {
    (contact.into(), username.map(Into::into))
}

fn members(store: &mut InboxStore, chat: &str, people: &[&str]) {
    let changes: Vec<_> = people
        .iter()
        .map(|who| ParticipantChange::Add { thread_id: chat.into(), contact_id: (*who).into() })
        .collect();
    store.apply_participants(ME, &changes).unwrap();
}

#[test]
fn one_exact_match_opens_that_persons_chat_and_anything_else_none() {
    let dir = Dir::new();
    let mut store = InboxStore::open(&dir.db(), ME).unwrap();
    store
        .upsert_threads(ME, &[thread("8", 1, false, 5), thread("9", 1, false, 5), thread("10", 2, false, 5)])
        .unwrap();
    let saved = [name("8", Some("sample.one")), name("9", Some("sample.two")), name("10", Some("sample.group"))];
    assert_eq!(store.apply_usernames(ME, &saved).unwrap(), 3);
    assert_eq!(dir.find("sample.one"), Some("8".into()));
    assert_eq!(dir.find("SAMPLE.One"), Some("8".into()));
    // Not a part of one, not one with more, and periods count.
    for other in ["sample", "sample.on", "sample.onee", "sampleone", "sample.one ", "", "8", "sample.one%", "sample._ne"] {
        assert_eq!(dir.find(other), None, "{other:?}");
    }
    // A group's ID is not a person.
    assert_eq!(dir.find("sample.group"), None);
    // Two contacts with one name is no answer, even when only one has a chat.
    store.apply_usernames(ME, &[name("11", Some("Sample.One"))]).unwrap();
    assert_eq!(dir.find("sample.one"), None);
    store.apply_usernames(ME, &[name("11", None)]).unwrap();
    assert_eq!(dir.find("sample.one"), Some("8".into()));
}

#[test]
fn a_newer_row_replaces_or_forgets_a_username() {
    let dir = Dir::new();
    let mut store = InboxStore::open(&dir.db(), ME).unwrap();
    store.upsert_threads(ME, &[thread("8", 1, false, 5)]).unwrap();
    store.apply_usernames(ME, &[name("8", Some("sample.old"))]).unwrap();
    assert_eq!(store.apply_usernames(ME, &[name("8", Some("sample.old"))]).unwrap(), 0);
    store.apply_usernames(ME, &[name("8", Some("sample.new"))]).unwrap();
    assert_eq!((dir.find("sample.old"), dir.find("sample.new")), (None, Some("8".into())));
    let long = "a".repeat(MAX_USERNAME_BYTES + 1);
    for unusable in [None, Some(""), Some("12345"), Some(".sample"), Some("sam ple"), Some("sampl\u{435}"), Some(long.as_str())] {
        store.apply_usernames(ME, &[name("8", Some("sample.new"))]).unwrap();
        store.apply_usernames(ME, &[name("8", unusable)]).unwrap();
        assert_eq!(dir.find("sample.new"), None, "{unusable:?}");
    }
    assert!(store.apply_usernames("8", &[name("8", Some("sample.new"))]).is_err());
}

#[test]
fn an_encrypted_chat_is_found_by_its_two_people_and_the_newer_chat_wins() {
    let dir = Dir::new();
    let mut store = InboxStore::open(&dir.db(), ME).unwrap();
    store
        .upsert_threads(ME, &[thread("900", 15, true, 50), thread("901", 15, true, 90), thread("902", 16, true, 99)])
        .unwrap();
    members(&mut store, "900", &[ME, "8"]);
    // Three people in one kind of thread, and a group with the person: neither is their chat.
    members(&mut store, "901", &[ME, "8", "9"]);
    members(&mut store, "902", &[ME, "8"]);
    store.apply_usernames(ME, &[name("8", Some("sample.one")), name("9", Some("sample.two"))]).unwrap();
    assert_eq!(dir.find("sample.one"), Some("900".into()));
    assert_eq!(dir.find("sample.two"), None);
    store.upsert_threads(ME, &[thread("8", 1, false, 10)]).unwrap();
    assert_eq!(dir.find("sample.one"), Some("900".into()));
    // A newer message counts as activity, as it does in the list.
    let batch = InboxBatch {
        account: ME.into(),
        expected_checkpoint: store.checkpoint().unwrap(),
        next_checkpoint: "1".into(),
        messages: vec![InboxMessage {
            id: "m".into(),
            thread_id: "8".into(),
            sender_id: "8".into(),
            body: "sample".into(),
            timestamp_ms: 60,
        }],
    };
    store.apply_batch(&batch).unwrap();
    assert_eq!(dir.find("sample.one"), Some("8".into()));
}

#[test]
fn a_store_from_before_gets_the_table_and_a_foreign_one_fails_the_open() {
    let dir = Dir::new();
    let mut store = InboxStore::open(&dir.db(), ME).unwrap();
    store.upsert_threads(ME, &[thread("8", 1, false, 5)]).unwrap();
    drop(store);
    let raw = Connection::open(dir.db()).unwrap();
    raw.execute_batch("DROP TABLE inbox_usernames").unwrap();
    assert_eq!(dir.find("sample.one"), None);
    let mut store = InboxStore::open(&dir.db(), ME).unwrap();
    store.apply_usernames(ME, &[name("8", Some("sample.one"))]).unwrap();
    assert_eq!(dir.find("sample.one"), Some("8".into()));
    drop(store);
    raw.execute_batch("DROP TABLE inbox_usernames; CREATE TABLE inbox_usernames(contact_id TEXT,username TEXT)")
        .unwrap();
    assert!(InboxStore::open(&dir.db(), ME).is_err());
    assert!(InboxReader::default().chat_for_username(&dir.db(), ME, "sample.one").is_err());
}
