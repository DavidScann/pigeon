#![cfg(feature = "sqlite")]
//! Which received photos may be saved without a tap. All data is synthetic.

use messenger_core::sqlite::inbox::FactUpdate;
use messenger_core::sqlite::inbox::{
    ChatTimer, InboxChange, InboxMessage, InboxReader, InboxStore, MessageKind, MessageTimer, ThreadFolder, ThreadMeta,
};
use std::{fs, path::PathBuf};

const ME: &str = "100";
const THEM: &str = "200";

struct Database(PathBuf);
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn store(name: &str) -> (Database, PathBuf, InboxStore) {
    let dir = std::env::temp_dir().join(format!("messenger-autosave-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir(&dir).unwrap();
    let path = dir.join("inbox.sqlite");
    let mut store = InboxStore::open(&path, ME).unwrap();
    let chats: Vec<_> = ["a", "b"]
        .iter()
        .map(|id| ThreadMeta { thread_id: (*id).into(), name: None, kind: 1, encrypted: false, last_activity_ms: 1,
            unread_count: None, has_messages: false })
        .collect();
    store.upsert_threads(ME, &chats).unwrap();
    (Database(dir), path, store)
}

fn message(id: &str, thread: &str, sender: &str, at: u64) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: sender.into(), body: String::new(), timestamp_ms: at }
}

fn put(store: &mut InboxStore, id: &str, thread: &str, sender: &str, at: u64, kind: MessageKind) {
    let change = InboxChange::Attachment { message: message(id, thread, sender, at), kind };
    store.apply_changes(ME, &[change]).unwrap();
}

fn ask(path: &std::path::Path, thread: &str, id: &str, since: u64) -> bool {
    InboxReader::default().photo_savable(path, ME, thread, id, since).unwrap()
}

#[test]
fn only_a_received_photo_from_after_the_switch_is_savable() {
    let (_dir, path, mut store) = store("kinds");
    put(&mut store, "photo", "a", THEM, 1_000, MessageKind::Image);
    put(&mut store, "mine", "a", ME, 1_000, MessageKind::Image);
    for (id, kind) in [("video", MessageKind::Video), ("sticker", MessageKind::Sticker),
        ("once", MessageKind::ViewOnce), ("camera", MessageKind::Camera), ("file", MessageKind::Document)]
    {
        put(&mut store, id, "a", THEM, 1_000, kind);
        assert!(!ask(&path, "a", id, 0), "{id}");
    }
    assert!(ask(&path, "a", "photo", 1_000));
    assert!(!ask(&path, "a", "photo", 1_001), "from before the switch");
    assert!(!ask(&path, "a", "mine", 0));
    assert!(!ask(&path, "b", "photo", 0), "another chat");
    assert!(!ask(&path, "a", "absent", 0));
    assert!(InboxReader::default().photo_savable(&path, "999", "a", "photo", 0).is_err());
    store.apply_unsend(ME, "photo", THEM).unwrap();
    assert!(!ask(&path, "a", "photo", 0), "unsent");
}

#[test]
fn a_disappearing_photo_or_chat_is_never_savable() {
    let (_dir, path, mut store) = store("timers");
    for (id, deadline_ms, read_window_ms) in [("timed", Some(u64::MAX >> 2), None), ("after_read", None, Some(5_000))] {
        let change = InboxChange::Attachment { message: message(id, "a", THEM, 1_000), kind: MessageKind::Image };
        let timer = MessageTimer { message_id: id.into(), sender_id: THEM.into(), deadline_ms, read_window_ms };
        store.apply_changes_expiring(ME, &[change], &[timer], 500).unwrap();
        assert!(store.message(id).unwrap().is_some(), "{id} is here");
        assert!(!ask(&path, "a", id, 0), "{id}");
    }
    put(&mut store, "plain", "b", THEM, 1_000, MessageKind::Image);
    assert!(ask(&path, "b", "plain", 0));
    store.set_chat_timer(ME, "b", ChatTimer { lifetime_secs: 60, after_read: false, set_ms: 2_000 }, None).unwrap();
    assert!(!ask(&path, "b", "plain", 0), "the chat has disappearing messages on");
    // A plain chat says so only in its row, with a time whose unit is unknown.
    put(&mut store, "kept", "c", THEM, 1_000, MessageKind::Image);
    assert!(ask(&path, "c", "kept", 0));
    store.apply_chat_facts(ME, &[FactUpdate::Disappearing { thread_id: "c".into(), on: true }]).unwrap();
    assert!(!ask(&path, "c", "kept", 0), "disappearing messages are on for the plain chat");
    assert!(store.message("kept").unwrap().is_some(), "nothing is removed because of it");
}

#[test]
fn a_photo_in_a_held_chat_is_not_savable() {
    let (_dir, path, mut store) = store("held");
    put(&mut store, "photo", "a", THEM, 1_000, MessageKind::Image);
    for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
        store.set_thread_folders(ME, &[("a".into(), folder)]).unwrap();
        assert!(!ask(&path, "a", "photo", 0), "{folder:?}");
    }
    store.set_thread_folders(ME, &[("a".into(), ThreadFolder::Archived)]).unwrap();
    assert!(ask(&path, "a", "photo", 0));
}
