#![cfg(feature = "app-bridge")]
//! The iOS notification JSON boundary, using only a temporary synthetic inbox.
use messenger_core::sqlite::inbox::{InboxBatch, InboxChange, InboxMessage, InboxStore, ThreadFolder, ThreadMeta};
use serde_json::{Value, json};
use std::path::PathBuf;

struct Inbox { path: PathBuf, store: InboxStore }

impl Inbox {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("ios-notices-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "100").unwrap();
        store.upsert_threads("100", &[ThreadMeta { thread_id: "t".into(), name: Some("Synthetic room".into()),
            kind: 2, encrypted: false, last_activity_ms: 100, unread_count: Some(2), has_messages: true }]).unwrap();
        store.apply_batch(&InboxBatch { account: "100".into(), expected_checkpoint: None, next_checkpoint: "first".into(),
            messages: vec![message("history", "200", 10), message("fresh", "200", 100), message("mine", "100", 150)] }).unwrap();
        Self { path, store }
    }

    fn ask(&self, account: &str, ask: Value) -> Value {
        serde_json::from_str(&messenger_android::app_bridge::answer(json!({ "op": "chat",
            "inbox": self.path, "account": account, "ask": ask }).to_string().as_bytes())).unwrap()
    }

    fn incoming(&self, row: u64, active: &[&str], previews: bool, limit: usize) -> Value {
        let found = self.ask("100", json!({ "incoming": { "after_row": row, "after_ms": 100,
            "active": active, "previews": previews, "limit": limit } }));
        assert_eq!(found["ok"], true, "{found}");
        found
    }

    fn react(&mut self, message: &str, sender: &str, emoji: &str, at: u64) {
        self.store.apply_changes("100", &[InboxChange::Reaction { message_id: message.into(),
            sender_id: sender.into(), emoji: emoji.into(), timestamp_ms: at }]).unwrap();
    }

    fn reactions(&self, after: Option<u64>, posted: &[u64], previews: bool) -> Value {
        let found = self.ask("100", json!({ "incoming_reactions": { "after": after,
            "since_ms": 100, "posted": posted, "previews": previews } }));
        assert_eq!(found["ok"], true, "{found}");
        found
    }
}

impl Drop for Inbox {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(self.path.parent().unwrap()); }
}

fn message(id: &str, sender: &str, timestamp_ms: u64) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: "t".into(), sender_id: sender.into(), body: "Synthetic private text".into(), timestamp_ms }
}

#[test]
fn row_cursor_finds_late_arrivals_and_rechecks_removed_notices_without_content_when_hidden() {
    let mut inbox = Inbox::new("row");
    let first = inbox.incoming(0, &[], true, 50);
    assert_eq!(first["rows"].as_array().unwrap().len(), 1);
    assert_eq!(first["rows"][0]["id"], "fresh");
    let head = first["head"].as_u64().unwrap();
    inbox.store.apply_batch(&InboxBatch { account: "100".into(), expected_checkpoint: Some("first".into()),
        next_checkpoint: "second".into(), messages: vec![message("late", "300", 100), message("old-import", "300", 50)] }).unwrap();
    let next = inbox.incoming(head, &["fresh"], false, 50);
    assert_eq!(next["rows"].as_array().unwrap().len(), 1);
    assert_eq!(next["rows"][0]["id"], "late");
    assert_eq!(next["active"][0]["id"], "fresh");
    assert!(!next.to_string().contains("private text") && !next.to_string().contains("Synthetic room"));
    assert!(next["head"].as_u64().unwrap() > head);
    inbox.store.apply_unsend("100", "fresh", "200").unwrap();
    let gone = inbox.incoming(next["head"].as_u64().unwrap(), &["fresh"], true, 50);
    assert!(gone["active"].as_array().unwrap().is_empty());
    assert!(gone["rows"].as_array().unwrap().is_empty());
}

#[test]
fn reactions_baseline_changed_emoji_removal_mutes_and_hidden_previews_cross_the_bridge() {
    let mut inbox = Inbox::new("reactions");
    inbox.react("mine", "200", "👍", 99);
    let baseline = inbox.reactions(None, &[], true);
    assert!(baseline["rows"].as_array().unwrap().is_empty());
    let before = baseline["head"].as_u64().unwrap();
    inbox.react("mine", "200", "❤️", 200);
    inbox.react("mine", "100", "👍", 200);
    inbox.react("fresh", "300", "👍", 200);
    inbox.store.apply_mutes("100", &[("t".into(), -1)]).unwrap();
    let fresh = inbox.reactions(Some(before), &[], true);
    assert_eq!(fresh["rows"].as_array().unwrap().len(), 1);
    let row = &fresh["rows"][0];
    assert_eq!(row["body"], "Reacted ❤️ to your message");
    assert_eq!(row["muted"], true);
    let seq = row["seq"].as_u64().unwrap();
    assert_eq!(inbox.incoming(0, &[], true, 50)["rows"][0]["muted"], true);
    let hidden = inbox.reactions(Some(before), &[seq], false);
    assert!(hidden["rows"].as_array().unwrap().is_empty());
    assert!(!hidden.to_string().contains("❤️") && !hidden.to_string().contains("Synthetic room"));
    inbox.react("mine", "200", "❤️", 300);
    let same = inbox.reactions(Some(fresh["head"].as_u64().unwrap()), &[seq], true);
    assert!(same["rows"].as_array().unwrap().is_empty());
    assert_eq!(same["standing"], json!([seq]));
    inbox.react("mine", "200", "", 400);
    assert_eq!(inbox.reactions(Some(0), &[seq], true)["standing"], json!([]));
}

#[test]
fn quiet_folders_owner_mismatch_and_invalid_cursors_do_not_become_alerts() {
    let mut inbox = Inbox::new("quiet");
    inbox.react("mine", "200", "👍", 200);
    inbox.store.set_thread_folders("100", &[("t".into(), ThreadFolder::Requests)]).unwrap();
    assert_eq!(inbox.incoming(0, &[], true, 50)["rows"], json!([]));
    assert_eq!(inbox.reactions(Some(0), &[], true)["rows"], json!([]));
    for (account, ask) in [
        ("other", json!({ "incoming_reactions": { "after": 0, "since_ms": 0 } })),
        ("100", json!({ "incoming_reactions": { "after": 0, "since_ms": 0, "posted": vec![1; 265] } })),
        ("100", json!({ "incoming_reactions": { "after": u64::MAX, "since_ms": 0 } })),
        ("100", json!({ "incoming": { "after_row": 0, "after_ms": 0, "limit": 0 } })),
    ] {
        let failed = inbox.ask(account, ask);
        assert_eq!(failed["ok"], false);
        assert!(failed["rows"].is_null() && !failed.to_string().contains("Synthetic"));
    }
}

#[test]
fn earlier_timestamp_callers_still_receive_the_same_rows() {
    let inbox = Inbox::new("legacy");
    let old = inbox.ask("100", json!({ "incoming": { "after_ms": 50, "after_id": "", "limit": 50 } }));
    assert_eq!(old["ok"], true);
    assert_eq!(old["rows"][0]["id"], "fresh");
    let hidden = inbox.ask("100", json!({ "incoming": { "after_ms": 50, "after_id": "", "limit": 50, "previews": false } }));
    assert_eq!(hidden["ok"], true);
    assert!(!hidden.to_string().contains("Synthetic"));
}
