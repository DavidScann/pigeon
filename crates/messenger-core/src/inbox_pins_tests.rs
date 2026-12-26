use super::*;
use crate::sqlite::inbox::{
    InboxBatch, InboxChange, InboxMessage, MessageTimer, PageRequest, PlainRemoval, ThreadMeta,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "inbox-pins-{}-{}",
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

    /// Chats 4 and 5 are plain, 6 is encrypted; `a`, `b` and `c` are saved in 4, `other` in 5.
    fn store(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.db(), "7").unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 10,
            unread_count: None,
            has_messages: false,
        };
        store
            .upsert_threads("7", &[meta("4", 2, false), meta("5", 1, false), meta("6", 15, true)])
            .unwrap();
        insert(&mut store, &[("a", "4", 1), ("b", "4", 2), ("c", "4", 3), ("other", "5", 4)], "0");
        store
    }

    fn pins(&self, thread: &str) -> Vec<Pin> {
        InboxReader::default().pins(&self.db(), "7", thread).unwrap()
    }

    fn ids(&self, thread: &str) -> Vec<String> {
        self.pins(thread).into_iter().map(|pin| pin.message_id).collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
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

fn insert(store: &mut InboxStore, rows: &[(&str, &str, u64)], cursor: &str) {
    store
        .apply_batch(&InboxBatch {
            account: "7".into(),
            expected_checkpoint: store.checkpoint().unwrap(),
            next_checkpoint: cursor.into(),
            messages: rows.iter().map(|(id, thread, at)| message(id, thread, *at)).collect(),
        })
        .unwrap();
}

fn set(thread: &str, id: &str, at: i64) -> PinUpdate {
    PinUpdate::Set { thread_id: thread.into(), message_id: id.into(), pinned_at: at }
}

fn clear(thread: &str) -> PinUpdate {
    PinUpdate::Clear { thread_id: thread.into() }
}

fn put(store: &mut InboxStore, updates: &[PinUpdate]) -> usize {
    store.store_pins("7", updates).unwrap()
}

#[test]
fn a_clear_and_the_pins_after_it_apply_in_order_and_at_once() {
    let dir = Dir::new();
    let mut store = dir.store();
    assert_eq!(put(&mut store, &[set("4", "a", 10), set("4", "b", 20)]), 1);
    assert_eq!(dir.ids("4"), ["b", "a"]);
    // The usual resync: forget, then set what stays.
    assert_eq!(put(&mut store, &[clear("4"), set("4", "a", 10), set("4", "b", 20)]), 0);
    assert_eq!(put(&mut store, &[clear("4"), set("4", "c", 30)]), 1);
    assert_eq!(dir.ids("4"), ["c"]);
    // A clear after the rows empties the list.
    assert_eq!(put(&mut store, &[set("4", "a", 40), clear("4")]), 1);
    assert!(dir.ids("4").is_empty());
    assert_eq!(put(&mut store, &[clear("4")]), 0);
    // A later time moves the pin, and removing one leaves the rest.
    put(&mut store, &[set("4", "a", 1), set("4", "b", 2), set("5", "other", 3)]);
    assert_eq!(put(&mut store, &[set("4", "a", 9)]), 1);
    assert_eq!(dir.ids("4"), ["a", "b"]);
    assert_eq!(put(&mut store, &[PinUpdate::Remove { thread_id: "4".into(), message_id: "a".into() }]), 1);
    assert_eq!(dir.ids("4"), ["b"]);
    assert_eq!(dir.ids("5"), ["other"]);
    assert!(store.store_pins("8", &[set("4", "a", 1)]).is_err());
}

#[test]
fn a_pin_of_a_message_not_saved_here_is_listed_without_one() {
    let dir = Dir::new();
    let mut store = dir.store();
    put(&mut store, &[set("4", "a", 1), set("4", "elsewhere", 2)]);
    let pins = dir.pins("4");
    assert_eq!(pins[0].message_id, "elsewhere");
    assert!(pins[0].message.is_none());
    let saved = pins[1].message.as_ref().unwrap();
    assert_eq!((saved.sender_id.as_str(), saved.body.as_str(), saved.timestamp_ms), ("8", "sample a", 1));
    assert_eq!(saved.kind, MessageKind::Text);
    // It is filled in when the message arrives.
    insert(&mut store, &[("elsewhere", "4", 9)], "1");
    assert_eq!(dir.pins("4")[0].message.as_ref().unwrap().body, "sample elsewhere");
}

#[test]
fn a_long_message_is_listed_as_an_excerpt() {
    let dir = Dir::new();
    let mut store = dir.store();
    let mut long = message("long", "4", 9);
    long.body = "x".repeat(5_000);
    store
        .apply_batch(&InboxBatch {
            account: "7".into(),
            expected_checkpoint: store.checkpoint().unwrap(),
            next_checkpoint: "1".into(),
            messages: vec![long],
        })
        .unwrap();
    put(&mut store, &[set("4", "long", 1)]);
    let body = dir.pins("4")[0].message.as_ref().unwrap().body.clone();
    assert!(body.len() < 200, "{}", body.len());
}

#[test]
fn encrypted_chats_other_chats_messages_and_bad_rows_are_not_kept() {
    let dir = Dir::new();
    let mut store = dir.store();
    let long = "m".repeat(5_000);
    assert_eq!(
        put(&mut store, &[
            // Encrypted chat 6 takes no plain ID.
            set("6", "sealed", 1),
            set("4", "other", 1),
            set("4", "", 1),
            set("4", &long, 1),
            set("4", "a", -1),
            set("", "a", 1),
        ]),
        0
    );
    for thread in ["4", "5", "6"] {
        assert!(dir.ids(thread).is_empty());
    }
    assert!(store.store_pins("7", &vec![clear("4"); MAX_PIN_UPDATES + 1]).is_err());
}

#[test]
fn an_encrypted_chat_keeps_only_pins_of_its_encrypted_messages() {
    let dir = Dir::new();
    let mut store = dir.store();
    insert(
        &mut store,
        &[("7001", "6", 5), ("7002", "6", 6), ("mid.old", "6", 7), ("9001", "4", 8)],
        "1",
    );
    // A plain ID, another chat's message and an ID of no shape are refused; an encrypted message
    // that has not arrived yet is kept.
    assert_eq!(
        put(&mut store, &[
            set("6", "mid.old", 1),
            set("6", "mid.gone", 1),
            set("6", "9001", 1),
            set("6", "7a", 1),
            set("6", &"1".repeat(33), 1),
        ]),
        0
    );
    assert!(dir.ids("6").is_empty());
    assert_eq!(put(&mut store, &[set("6", "7001", 1), set("6", "7009", 2)]), 1);
    let pins = dir.pins("6");
    assert_eq!(dir.ids("6"), ["7009", "7001"]);
    assert!(pins[0].message.is_none());
    assert_eq!(pins[1].message.as_ref().unwrap().body, "sample 7001");
    // The rows that clear a plain chat's list say nothing about these.
    assert_eq!(put(&mut store, &[clear("6")]), 0);
    assert_eq!(dir.ids("6").len(), 2);
    // Each is taken back by its own row.
    assert_eq!(put(&mut store, &[PinUpdate::Remove { thread_id: "6".into(), message_id: "7009".into() }]), 1);
    assert_eq!(dir.ids("6"), ["7001"]);
    // Unsent and removed messages take their pins, as anywhere.
    store
        .apply_changes("7", &[InboxChange::Unsend { message_id: "7001".into(), sender_id: "8".into() }])
        .unwrap();
    assert!(dir.ids("6").is_empty());
    assert_eq!(put(&mut store, &[set("6", "7001", 3)]), 0);
    put(&mut store, &[set("6", "7002", 3)]);
    assert!(store.remove_local("7", "6", "7002").unwrap());
    assert!(dir.ids("6").is_empty());
    assert_eq!(put(&mut store, &[set("6", "7002", 4)]), 0);
}

#[test]
fn a_chat_that_became_encrypted_does_not_list_its_plain_pins() {
    let dir = Dir::new();
    let mut store = dir.store();
    assert_eq!(put(&mut store, &[set("4", "a", 1), set("4", "7001", 2)]), 1);
    let meta = ThreadMeta {
        thread_id: "4".into(),
        name: None,
        kind: 15,
        encrypted: true,
        last_activity_ms: 11,
        unread_count: None,
        has_messages: false,
    };
    store.upsert_threads("7", &[meta]).unwrap();
    assert_eq!(dir.ids("4"), ["7001"]);
    // A late clear of the plain list takes the plain pin alone.
    assert_eq!(put(&mut store, &[clear("4")]), 1);
    assert_eq!(store.pin_state("7", "4", "a").unwrap(), (false, false));
    assert_eq!(store.pin_state("7", "4", "7001").unwrap(), (false, true));
}

#[test]
fn a_message_set_to_disappear_cannot_be_pinned() {
    let dir = Dir::new();
    let mut store = dir.store();
    store
        .apply_batch_expiring(
            &InboxBatch {
                account: "7".into(),
                expected_checkpoint: store.checkpoint().unwrap(),
                next_checkpoint: "1".into(),
                messages: vec![message("7001", "6", 9), message("7002", "6", 9), message("7003", "6", 9)],
            },
            &[
                MessageTimer {
                    message_id: "7001".into(),
                    sender_id: "8".into(),
                    deadline_ms: Some(5_000_000_000_000),
                    read_window_ms: None,
                },
                // Waiting to be read.
                MessageTimer {
                    message_id: "7002".into(),
                    sender_id: "8".into(),
                    deadline_ms: None,
                    read_window_ms: Some(1_000),
                },
            ],
            1,
        )
        .unwrap();
    for (id, pinnable) in [("7001", false), ("7002", false), ("7003", true)] {
        assert_eq!(store.pin_state("7", "6", id).unwrap(), (pinnable, false), "{id}");
    }
    // A pin that is already there can still be taken back.
    put(&mut store, &[set("6", "7001", 1)]);
    assert_eq!(store.pin_state("7", "6", "7001").unwrap(), (false, true));
}

#[test]
fn a_chat_keeps_a_bounded_number_of_pins() {
    let dir = Dir::new();
    let mut store = dir.store();
    let many: Vec<_> = (0..MAX_PINS_PER_CHAT + 20).map(|n| set("4", &format!("m{n}"), n as i64)).collect();
    assert_eq!(put(&mut store, &many), 1);
    assert_eq!(dir.ids("4").len(), MAX_PINS_PER_CHAT);
    // Another chat is not held back, and a kept pin can still move.
    assert_eq!(put(&mut store, &[set("5", "other", 1), set("4", "m0", 9_999)]), 2);
    assert_eq!(dir.ids("4")[0], "m0");
}

#[test]
fn a_pin_goes_with_its_message_and_its_chat_and_does_not_come_back() {
    let dir = Dir::new();
    let mut store = dir.store();
    let all = [set("4", "a", 1), set("4", "b", 2), set("4", "c", 3), set("4", "unsaved", 4)];
    put(&mut store, &all);
    // Removed for the account, saved or not.
    store
        .remove_plain("7", &[
            PlainRemoval::Message { thread: "4", id: "a" },
            PlainRemoval::Message { thread: "4", id: "unsaved" },
        ])
        .unwrap();
    assert_eq!(dir.ids("4"), ["c", "b"]);
    // Unsent on a history page.
    store.withdraw_plain("7", &[("4".into(), "b".into())]).unwrap();
    assert_eq!(dir.ids("4"), ["c"]);
    assert_eq!(store.pin_state("7", "4", "b").unwrap(), (false, false));
    // Unsent by a live row.
    store
        .apply_changes("7", &[InboxChange::Unsend { message_id: "c".into(), sender_id: "8".into() }])
        .unwrap();
    assert!(dir.ids("4").is_empty());
    // The list hides an unsent message anyway: its row is gone too.
    assert_eq!(store.pin_state("7", "4", "c").unwrap(), (false, false));
    // The same rows again bring nothing back.
    assert_eq!(put(&mut store, &all), 0);
    assert!(dir.ids("4").is_empty());

    put(&mut store, &[set("5", "other", 1)]);
    store.remove_plain("7", &[PlainRemoval::Thread { thread: "5" }]).unwrap();
    assert!(dir.ids("5").is_empty());
    assert_eq!(put(&mut store, &[set("5", "other", 1), set("5", "new", 2)]), 0);
    assert!(dir.ids("5").is_empty());
}

#[test]
fn an_expired_message_takes_its_pin() {
    let dir = Dir::new();
    let mut store = dir.store();
    store
        .apply_batch_expiring(
            &InboxBatch {
                account: "7".into(),
                expected_checkpoint: store.checkpoint().unwrap(),
                next_checkpoint: "1".into(),
                messages: vec![message("brief", "4", 9)],
            },
            &[MessageTimer {
                message_id: "brief".into(),
                sender_id: "8".into(),
                deadline_ms: Some(5_000_000_000_000),
                read_window_ms: None,
            }],
            1,
        )
        .unwrap();
    put(&mut store, &[set("4", "brief", 1)]);
    assert_eq!(dir.ids("4"), ["brief"]);
    assert_eq!(store.sweep_expired("7", 5_000_000_000_001).unwrap(), 1);
    assert!(dir.ids("4").is_empty());
    assert_eq!(store.pin_state("7", "4", "brief").unwrap(), (false, false));
}

#[test]
fn a_request_is_checked_against_the_saved_message_and_pin() {
    let dir = Dir::new();
    let mut store = dir.store();
    let both = |store: &InboxStore, thread: &str, id: &str| {
        let read = InboxReader::default().pin_state(&dir.db(), "7", thread, id).unwrap();
        assert_eq!(store.pin_state("7", thread, id).unwrap(), read);
        read
    };
    assert_eq!(both(&store, "4", "a"), (true, false));
    assert_eq!(both(&store, "4", "other"), (false, false));
    assert_eq!(both(&store, "4", "missing"), (false, false));
    put(&mut store, &[set("4", "a", 1), set("4", "missing", 2)]);
    assert_eq!(both(&store, "4", "a"), (true, true));
    assert_eq!(both(&store, "4", "missing"), (false, true));
    store.withdraw_plain("7", &[("4".into(), "b".into())]).unwrap();
    assert_eq!(both(&store, "4", "b"), (false, false));
    assert!(store.pin_state("8", "4", "a").is_err());
}

#[test]
fn history_rows_say_which_are_pinned() {
    let dir = Dir::new();
    let mut store = dir.store();
    put(&mut store, &[set("4", "b", 1)]);
    let mut reader = InboxReader::default();
    let page = reader.conversation_page(&dir.db(), "7", PageRequest::History("4"), None, 10).unwrap();
    assert!(page.details["b"].pinned);
    assert!(page.details.get("a").is_none_or(|detail| !detail.pinned));
    // Each chat marks its own.
    put(&mut store, &[set("5", "other", 1)]);
    let page = reader.conversation_page(&dir.db(), "7", PageRequest::History("5"), None, 10).unwrap();
    assert!(page.details["other"].pinned);
}

#[test]
fn an_older_store_opens_unchanged_and_gains_the_table_when_written() {
    let dir = Dir::new();
    let mut store = dir.store();
    put(&mut store, &[set("4", "a", 1)]);
    drop(store);
    // What the previous version left: everything but this table.
    let raw = Connection::open(dir.db()).unwrap();
    raw.execute_batch("DROP TABLE inbox_pins").unwrap();
    let tables = |db: &Connection| -> Vec<String> {
        db.prepare("SELECT sql FROM sqlite_master WHERE sql IS NOT NULL ORDER BY name")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let before = tables(&raw);
    drop(raw);

    let mut reader = InboxReader::default();
    assert!(reader.pins(&dir.db(), "7", "4").unwrap().is_empty());
    assert_eq!(reader.pin_state(&dir.db(), "7", "4", "a").unwrap(), (false, false));
    let page = reader.conversation_page(&dir.db(), "7", PageRequest::History("4"), None, 10).unwrap();
    assert_eq!(page.page.received.messages.len(), 3);
    let read_only = InboxStore::open_read_only(&dir.db(), "7").unwrap();
    assert_eq!(read_only.pin_state("7", "4", "a").unwrap(), (false, false));
    drop(read_only);

    let mut store = InboxStore::open_existing(&dir.db(), "7").unwrap();
    assert_eq!(put(&mut store, &[set("4", "a", 1)]), 1);
    assert_eq!(dir.ids("4"), ["a"]);
    assert_eq!(store.history_page("7", "4", None, 10).unwrap().messages.len(), 3);
    drop(store);
    let after = tables(&Connection::open(dir.db()).unwrap());
    let added: Vec<_> = after.iter().filter(|sql| !before.contains(sql)).collect();
    assert_eq!(added, [DDL]);
    assert!(before.iter().all(|sql| after.contains(sql)));
}

#[test]
fn only_pins_without_a_saved_message_are_asked_for_and_only_in_plain_chats() {
    let dir = Dir::new();
    let mut store = dir.store();
    put(&mut store, &[set("4", "old", 1), set("4", "a", 2), set("4", "older", 3), set("5", "x", 4)]);
    put(&mut store, &[set("6", "7009", 2)]);
    assert_eq!(store.unsaved_pins("7", "4").unwrap(), ["older", "old"]);
    assert!(store.unsaved_pins("7", "6").unwrap().is_empty());
    assert!(store.unsaved_pins("7", "99").unwrap().is_empty());
    assert!(store.unsaved_pins("8", "4").is_err());
}
