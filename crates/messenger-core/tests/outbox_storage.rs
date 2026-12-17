use messenger_core::{outbox::Outbox, outbox_storage::OutboxFileStore};
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "messenger-outbox-storage-test-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn candidate() -> Outbox {
    let mut outbox = Outbox::new();
    outbox.enqueue("account-a", "op-1", 1, "hello").unwrap();
    let token = outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    outbox.retry("account-a", "op-1", token, 50).unwrap();
    outbox.enqueue("account-a", "op-2", 1, "second").unwrap();
    outbox
}

#[test]
fn explicit_save_load_round_trip_recovers_inflight_order_and_preserves_operation_ids() {
    let dir = TempDir::new();
    let store = OutboxFileStore::new(dir.0.join("nested").join("outbox.json"));
    let expected = candidate();
    store.save(&expected).unwrap();
    let restored = store.load().unwrap();
    assert_eq!(restored, expected);
    assert_eq!(restored.entries()[0].operation_id, "op-1");
    assert_eq!(restored.entries()[1].operation_id, "op-2");
}

#[test]
fn persisted_inflight_entry_recovers_as_retryable_without_reordering() {
    let dir = TempDir::new();
    let store = OutboxFileStore::new(dir.0.join("outbox.json"));
    let mut pending = Outbox::new();
    pending.enqueue("account-a", "op-1", 1, "first").unwrap();
    pending.enqueue("account-a", "op-2", 1, "second").unwrap();
    pending.begin_attempt("account-a", "op-1", 0).unwrap();
    store.save(&pending).unwrap();

    let restored = store.load().unwrap();
    assert_eq!(
        restored
            .eligible("account-a", 0)
            .iter()
            .map(|entry| entry.operation_id.as_str())
            .collect::<Vec<_>>(),
        ["op-1", "op-2"]
    );
}

#[test]
fn missing_file_is_an_error_until_caller_explicitly_saves_empty_state() {
    let dir = TempDir::new();
    let store = OutboxFileStore::new(dir.0.join("outbox.json"));
    assert!(store.load().is_err());
    store.save(&Outbox::new()).unwrap();
    assert_eq!(store.load().unwrap(), Outbox::new());
}

#[test]
fn malformed_and_future_snapshots_are_never_replaced() {
    let dir = TempDir::new();
    let path = dir.0.join("outbox.json");
    let store = OutboxFileStore::new(&path);
    let expected = candidate();
    store.save(&expected).unwrap();
    let original = fs::read(&path).unwrap();

    for bytes in [b"{broken".to_vec(), {
        let mut value: Value = serde_json::from_slice(&original).unwrap();
        value["version"] = Value::from(u64::MAX);
        serde_json::to_vec(&value).unwrap()
    }] {
        fs::write(&path, &bytes).unwrap();
        assert!(store.load().is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }

    fs::write(&path, &original).unwrap();
    assert_eq!(store.load().unwrap(), expected);
}

#[test]
fn repeated_saves_use_clean_sibling_temps_and_replace_atomically() {
    let dir = TempDir::new();
    let path = dir.0.join("outbox.json");
    let store = OutboxFileStore::new(&path);
    let first = Outbox::new();
    let second = candidate();
    store.save(&first).unwrap();
    store.save(&second).unwrap();
    store.save(&first).unwrap();
    assert_eq!(store.load().unwrap(), first);
    let leftovers: Vec<_> = fs::read_dir(&dir.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temporary files remain: {leftovers:?}"
    );
}

#[test]
fn serialized_snapshot_contains_only_outbox_fields_and_no_secret_slot() {
    let outbox = candidate();
    let bytes = outbox.to_snapshot_json().unwrap();
    let text = String::from_utf8(bytes).unwrap();
    assert!(!text.contains("password"));
    assert!(!text.contains("token"));
    assert!(!text.contains("credential"));
    assert!(text.contains("account-a"));
    assert!(text.contains("operation_id"));
}
