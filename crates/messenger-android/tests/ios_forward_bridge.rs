#![cfg(feature = "app-bridge")]
//! Synthetic inbox and JSON boundary checks only. No account, connection or network is started.
use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, InboxStore, MessageKind, ThreadMeta};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::atomic::{AtomicU64, Ordering}};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Fixture { directory: PathBuf, path: PathBuf, store: InboxStore }
impl Fixture {
    fn new() -> Self {
        let directory = std::env::temp_dir().join(format!("ios-forward-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "100").unwrap();
        store.upsert_threads("100", &[
            ThreadMeta { thread_id: "11".into(), name: Some("Generated ordinary chat".into()), kind: 2, encrypted: false, last_activity_ms: 200, unread_count: None, has_messages: true },
            ThreadMeta { thread_id: "12".into(), name: Some("Generated encrypted chat".into()), kind: 1, encrypted: true, last_activity_ms: 200, unread_count: None, has_messages: true },
        ]).unwrap();
        store.apply_batch(&InboxBatch { account: "100".into(), expected_checkpoint: None, next_checkpoint: "a".into(),
            messages: vec![message("plain", "11", 100), message("sealed", "12", 100), message("unmarked", "11", 110)] }).unwrap();
        Self { directory, path, store }
    }
    fn ask(&self, account: &str, thread: &str, ask: Value) -> Value {
        serde_json::from_str(&messenger_android::app_bridge::answer(json!({
            "op": "chat", "inbox": self.path, "account": account, "thread": thread, "ask": ask
        }).to_string().as_bytes())).unwrap()
    }
    fn source(&self, thread: &str, id: &str) -> Value { self.ask("100", "11", json!({ "forward_source": { "source": thread, "message": id } })) }
}
impl Drop for Fixture { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.directory); } }
fn message(id: &str, thread: &str, at: u64) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: "200".into(), body: "Generated message".into(), timestamp_ms: at }
}

#[test]
fn attribution_survives_the_ios_message_page_and_search_boundary() {
    let mut f = Fixture::new();
    f.store.mark_forwarded("100", &[("11".into(), "plain".into()), ("12".into(), "sealed".into())]).unwrap();
    for (thread, id) in [("11", "plain"), ("12", "sealed")] {
        let answer = f.ask("100", thread, json!({ "from": { "message": id, "limit": 1 } }));
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(answer["rows"][0]["forwarded"], true, "{answer}");
    }
    let plain = f.ask("100", "11", json!({ "from": { "message": "unmarked", "limit": 1 } }));
    assert!(plain["rows"][0]["forwarded"].is_null());
    let search = f.ask("100", "", json!({ "search": { "query": "Generated", "limit": 20 } }));
    assert_eq!(search["rows"].as_array().unwrap().iter().filter(|row| row["forwarded"] == true).count(), 2);
}

#[test]
fn source_checks_reject_wrong_chat_owner_missing_unsent_and_all_once_only_media() {
    let mut f = Fixture::new();
    assert_eq!(f.source("11", "plain")["encrypted"], false);
    assert_eq!(f.source("12", "sealed")["encrypted"], true);
    for (thread, id) in [("12", "plain"), ("11", "missing")] { assert_eq!(f.source(thread, id)["ok"], false); }
    let other = f.ask("999", "11", json!({ "forward_source": { "source": "11", "message": "plain" } }));
    assert_eq!(other["ok"], false);
    assert!(other["body"].is_null());
    f.store.apply_unsend("100", "plain", "200").unwrap();
    assert_eq!(f.source("11", "plain")["error"], "forward");
    for (i, kind) in [MessageKind::ViewOnce, MessageKind::OncePhoto, MessageKind::OnceVideo, MessageKind::ReplayPhoto,
        MessageKind::ReplayVideo, MessageKind::ViewedPhoto, MessageKind::ViewedVideo].into_iter().enumerate() {
        let id = format!("once-{i}");
        f.store.insert_attachment("100", &message(&id, "12", 200 + i as u64), kind).unwrap();
        assert_eq!(f.source("12", &id)["ok"], false, "{kind:?}");
    }
}

#[test]
fn forward_operations_are_session_gated_and_do_not_accept_reply_or_once_shortcuts() {
    let f = Fixture::new();
    for ask in [
        json!({ "forward": { "source": "11", "message": "plain" } }),
        json!({ "forward_text": { "source": "11", "message": "plain", "text": "Generated", "encrypted": false } }),
        json!({ "forward_file": { "source": "11", "message": "plain", "encrypted": false, "file": { "path": "/not-read", "name": "voice.ogg", "mime": "audio/ogg; codecs=opus", "voice": true } } }),
        json!({ "forward_fetch": { "message": "plain", "token": 0, "transfer": 1, "directory": "/not-read", "room": 100, "to": "/not-written" } }),
    ] { assert_eq!(f.ask("100", "11", ask.clone()), json!({ "ok": false, "error": "no_session" }), "{ask}"); }
    let invalid = f.ask("100", "11", json!({ "forward": { "source": "11", "message": "plain", "reply": "elsewhere" } }));
    assert_eq!(invalid["error"], "question");
}
