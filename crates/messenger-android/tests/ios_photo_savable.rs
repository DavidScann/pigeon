#![cfg(feature = "app-bridge")]
//! The iOS photo eligibility JSON boundary. Only a temporary, synthetic offline inbox is used.
use messenger_core::sqlite::inbox::{
    ChatTimer, FactUpdate, InboxChange, InboxMessage, InboxStore, MessageKind, MessageTimer, ThreadFolder, ThreadMeta,
};
use serde_json::{Value, json};
use std::path::PathBuf;

const OWNER: &str = "100";
const PEER: &str = "200";

struct Inbox { path: PathBuf, store: InboxStore }
impl Inbox {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ios-photo-savable-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, OWNER).unwrap();
        store.upsert_threads(OWNER, &[ThreadMeta { thread_id: "chat".into(), name: None, kind: 1, encrypted: false,
            last_activity_ms: 1, unread_count: None, has_messages: false }]).unwrap();
        Self { path, store }
    }

    fn put(&mut self, id: &str, sender: &str, at: u64, kind: MessageKind) {
        self.store.apply_changes(OWNER, &[InboxChange::Attachment { message: message(id, sender, at), kind }]).unwrap();
    }

    fn question(&self, owner: &str, thread: &str, fields: Value) -> Value {
        serde_json::from_str(&messenger_android::app_bridge::answer(json!({ "op": "chat", "account": owner,
            "inbox": self.path, "thread": thread, "ask": { "photo_savable": fields } }).to_string().as_bytes())).unwrap()
    }

    fn savable(&self, id: &str, since: u64) -> bool {
        let answer = self.question(OWNER, "chat", json!({ "message": id, "since_ms": since }));
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(answer.as_object().unwrap().len(), 2, "only eligibility, never message content");
        answer["savable"].as_bool().unwrap()
    }
}
impl Drop for Inbox {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(self.path.parent().unwrap()); }
}

fn message(id: &str, sender: &str, at: u64) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: "chat".into(), sender_id: sender.into(),
        body: "Synthetic private photo caption".into(), timestamp_ms: at }
}

#[test]
fn only_received_live_images_after_enable_cross_the_boundary() {
    let mut inbox = Inbox::new("kind");
    inbox.put("photo", PEER, 1_000, MessageKind::Image);
    inbox.put("mine", OWNER, 1_000, MessageKind::Image);
    assert!(inbox.savable("photo", 1_000));
    assert!(!inbox.savable("photo", 1_001), "no backfill after enabling");
    assert!(!inbox.savable("photo", u64::MAX));
    assert!(!inbox.savable("mine", 0));
    assert!(!inbox.savable("absent", 0));
    for (id, kind) in [("once", MessageKind::ViewOnce), ("once-photo", MessageKind::OncePhoto),
        ("replay-photo", MessageKind::ReplayPhoto), ("viewed-photo", MessageKind::ViewedPhoto),
        ("once-video", MessageKind::OnceVideo), ("replay-video", MessageKind::ReplayVideo),
        ("viewed-video", MessageKind::ViewedVideo), ("camera", MessageKind::Camera), ("gif", MessageKind::Gif),
        ("video", MessageKind::Video), ("file", MessageKind::Document), ("sticker", MessageKind::Sticker)] {
        inbox.put(id, PEER, 1_000, kind);
        assert!(!inbox.savable(id, 0), "{id}");
    }
    inbox.store.apply_unsend(OWNER, "photo", PEER).unwrap();
    assert!(!inbox.savable("photo", 0), "eligibility is read again after an unsend");
}

#[test]
fn unread_expiring_photos_and_both_kinds_of_disappearing_chat_are_refused() {
    let mut inbox = Inbox::new("expiry");
    for (id, deadline_ms, read_window_ms) in [("deadline", Some(u64::MAX >> 2), None), ("after-read", None, Some(5_000))] {
        inbox.store.apply_changes_expiring(OWNER, &[InboxChange::Attachment { message: message(id, PEER, 1_000), kind: MessageKind::Image }],
            &[MessageTimer { message_id: id.into(), sender_id: PEER.into(), deadline_ms, read_window_ms }], 500).unwrap();
        assert!(inbox.store.message(id).unwrap().is_some());
        assert!(!inbox.savable(id, 0), "a future deadline or an unread after-read timer is still disappearing");
    }
    inbox.put("photo", PEER, 1_000, MessageKind::Image);
    assert!(inbox.savable("photo", 0));
    inbox.store.set_chat_timer(OWNER, "chat", ChatTimer { lifetime_secs: 60, after_read: true, set_ms: 2_000 }, None).unwrap();
    assert!(!inbox.savable("photo", 0));
    inbox.store.set_chat_timer(OWNER, "chat", ChatTimer { lifetime_secs: 0, after_read: false, set_ms: 3_000 }, None).unwrap();
    assert!(inbox.savable("photo", 0));
    inbox.store.apply_chat_facts(OWNER, &[FactUpdate::Disappearing { thread_id: "chat".into(), on: true }]).unwrap();
    assert!(!inbox.savable("photo", 0), "plain-chat disappearing facts matter even without a local timer");
}

#[test]
fn held_chats_fail_closed_and_archived_chats_match_android() {
    let mut inbox = Inbox::new("folders");
    inbox.put("photo", PEER, 1_000, MessageKind::Image);
    for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
        inbox.store.set_thread_folders(OWNER, &[("chat".into(), folder)]).unwrap();
        assert!(!inbox.savable("photo", 0), "{folder:?}");
    }
    inbox.store.set_thread_folders(OWNER, &[("chat".into(), ThreadFolder::Archived)]).unwrap();
    assert!(inbox.savable("photo", 0));
}

#[test]
fn wrong_owner_wrong_chat_and_invalid_questions_cannot_authorize_an_export() {
    let mut inbox = Inbox::new("invalid");
    inbox.put("photo", PEER, 1_000, MessageKind::Image);
    let wrong_chat = inbox.question(OWNER, "other", json!({ "message": "photo", "since_ms": 0 }));
    assert_eq!(wrong_chat["savable"], false);
    for (owner, thread, fields) in [
        ("999", "chat", json!({ "message": "photo", "since_ms": 0 })),
        (OWNER, "", json!({ "message": "photo", "since_ms": 0 })),
        (OWNER, "chat", json!({ "message": "", "since_ms": 0 })),
        (OWNER, "chat", json!({ "message": "photo", "since_ms": -1 })),
        (OWNER, "chat", json!({ "message": "photo", "since_ms": 0.5 })),
        (OWNER, "chat", json!({ "message": "photo", "since_ms": true })),
        (OWNER, "chat", json!({ "message": "photo" })),
        (OWNER, "chat", json!({ "message": "photo", "since_ms": 0, "unknown": true })),
    ] {
        let answer = inbox.question(owner, thread, fields);
        assert_eq!(answer["ok"], false, "{answer}");
        assert!(answer["savable"].is_null() && !answer.to_string().contains("Synthetic"));
    }
}
