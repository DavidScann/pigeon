//! Tests register a synthetic queue without starting any connector or upload worker.
use super::*;
use messenger_core::sqlite::inbox::{InboxBatch, ParticipantChange};

struct Fixture { path: PathBuf, directory: PathBuf, store: InboxStore, handle: u64, shared: Arc<Shared> }
impl Fixture {
    fn new() -> Self {
        let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
        let directory = std::env::temp_dir().join(format!("ios-forward-queue-{}-{handle}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "100").unwrap();
        store.upsert_threads("100", &["11", "12", "13"].map(|id| ThreadMeta {
            thread_id: id.into(), name: None, kind: if id == "13" { 15 } else { 1 }, encrypted: id == "13",
            last_activity_ms: 1, unread_count: None, has_messages: true,
        })).unwrap();
        store.apply_participants("100", &["11", "12", "13"].into_iter().flat_map(|thread| ["100", "200"].map(|id|
            ParticipantChange::Add { thread_id: thread.into(), contact_id: id.into() })).collect::<Vec<_>>()).unwrap();
        store.apply_batch(&InboxBatch { account: "100".into(), expected_checkpoint: None, next_checkpoint: "a".into(),
            messages: ["12", "13"].map(|thread| InboxMessage { id: format!("m{thread}"), thread_id: thread.into(),
                sender_id: "200".into(), body: "Generated text".into(), timestamp_ms: 1 }).to_vec() }).unwrap();
        let shared = Arc::new(Shared::new(true));
        shared.inbox.set((path.clone(), "100".into())).unwrap();
        sessions().insert(handle, shared.clone());
        Self { path, directory, store, handle, shared }
    }
    fn ask(&self, thread: &str, ask: Value) -> Answer {
        let ask: Ask = serde_json::from_value(ask).unwrap();
        run(&Place { session: self.handle, inbox: &self.path, account: "100", thread }, ask)
    }
    fn named(&self, thread: &str, source: &str, message: &str) -> Answer {
        self.ask(thread, json!({ "forward": { "source": source, "message": message } }))
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        sessions().remove(&self.handle);
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}

#[test]
fn ios_forward_queues_one_existing_plain_forward_and_refuses_encrypted_or_unsent_originals() {
    let mut f = Fixture::new();
    assert_eq!(send_kind(&f.path, "100", "11"), SEND_PLAIN);
    assert_eq!(send_kind(&f.path, "100", "13"), SEND_ENCRYPTED);
    assert!(f.named("11", "12", "m12").unwrap()["request"].as_u64().unwrap() > 0);
    assert_eq!(lock(&f.shared.outgoing).len(), 1);
    assert_eq!(f.named("13", "12", "m12"), Err("read_only"));
    assert_eq!(f.named("11", "13", "m13"), Err("forward"));
    f.store.apply_unsend("100", "m12", "200").unwrap();
    assert_eq!(f.named("11", "12", "m12"), Err("forward"));
    assert_eq!(lock(&f.shared.outgoing).len(), 1, "no rejected request was queued");
}

#[test]
fn ios_forward_rechecks_held_destinations_and_the_send_switch() {
    let mut f = Fixture::new();
    for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
        f.store.set_thread_folders("100", &[("11".into(), folder)]).unwrap();
        assert_eq!(f.named("11", "12", "m12"), Err("read_only"));
        assert_eq!(f.ask("11", json!({ "forward_text": { "source": "12", "message": "m12", "text": "Generated", "encrypted": false } })), Err("read_only"));
    }
    f.store.set_thread_folders("100", &[("11".into(), ThreadFolder::Inbox)]).unwrap();
    f.shared.set_sending_allowed(false);
    assert_eq!(f.named("11", "12", "m12"), Err("refused"));
    assert!(lock(&f.shared.outgoing).is_empty());
}

#[test]
fn ios_forward_file_never_carries_reply_once_or_photo_batch_privileges() {
    let f = Fixture::new();
    let path = f.directory.join("voice.ogg");
    std::fs::write(&path, b"Generated attachment bytes").unwrap();
    let file = json!({ "path": path, "name": "Voice.ogg", "mime": "audio/ogg; codecs=opus", "voice": true, "shape": [2, 10, 30] });
    for (field, value) in [("once", json!(true)), ("reply", json!("m12")), ("set", json!({ "id": "A", "size": 2, "index": 0 }))] {
        let mut denied = file.clone(); denied[field] = value;
        assert_eq!(f.ask("11", json!({ "forward_file": { "source": "12", "message": "m12", "file": denied, "encrypted": false } })), Err("file"));
    }
    assert!(lock(&f.shared.outgoing).is_empty());
    assert!(f.ask("11", json!({ "forward_file": { "source": "12", "message": "m12", "file": file, "encrypted": false } })).is_ok());
    assert_eq!(lock(&f.shared.outgoing).len(), 1, "one supported voice file uses the ordinary attachment queue");
}

#[test]
fn ios_forward_preserves_the_selected_encryption_route_at_the_bridge() {
    let f = Fixture::new();
    for (thread, encrypted) in [("11", true), ("13", false)] {
        assert_eq!(f.ask(thread, json!({ "forward_text": { "source": "12", "message": "m12", "text": "Generated", "encrypted": encrypted } })), Err("read_only"));
        let file = json!({ "path": "/must-not-be-opened", "name": "file.bin", "mime": "application/octet-stream" });
        assert_eq!(f.ask(thread, json!({ "forward_file": { "source": "12", "message": "m12", "file": file, "encrypted": encrypted } })), Err("read_only"));
    }
    assert!(lock(&f.shared.outgoing).is_empty(), "a route change cannot queue a plaintext copy");
    assert_eq!(f.ask("11", json!({ "forward_text": { "source": "12", "text": "Generated", "encrypted": false } })), Err("forward"));
    // Sharing from another app uses the same route guard without inventing an original.
    assert!(f.ask("11", json!({ "forward_text": { "text": "Generated share", "encrypted": false } })).is_ok());
    assert_eq!(lock(&f.shared.outgoing).len(), 1);
}
