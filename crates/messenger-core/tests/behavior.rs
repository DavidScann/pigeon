use messenger_core::{ChatStore, CoreError, MAX_MESSAGE_CHARS, MessageStatus};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

struct TestStorage(PathBuf);

impl TestStorage {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messengpui-core-{}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn file(&self) -> PathBuf {
        self.0.join("conversations.json")
    }
}

impl Drop for TestStorage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn opening_a_thread_clears_only_its_unread_count() {
    let mut store = ChatStore::demo();
    assert_eq!(store.thread(1).unwrap().unread_count, 2);
    assert_eq!(store.thread(4).unwrap().unread_count, 1);
    store.open_thread(1).unwrap();
    assert_eq!(store.selected_thread, Some(1));
    assert_eq!(store.thread(1).unwrap().unread_count, 0);
    assert_eq!(store.thread(4).unwrap().unread_count, 1);
    let before = store.clone();
    assert!(matches!(
        store.open_thread(999),
        Err(CoreError::UnknownThread(999))
    ));
    assert_eq!(store, before);
}

#[test]
fn search_matches_names_and_message_contents_without_case_or_outer_space() {
    let store = ChatStore::demo();
    assert_eq!(
        store
            .filtered_threads("  MAYA ")
            .iter()
            .map(|thread| thread.id)
            .collect::<Vec<_>>(),
        vec![1]
    );
    assert_eq!(
        store
            .filtered_threads("sunset")
            .iter()
            .map(|thread| thread.id)
            .collect::<Vec<_>>(),
        vec![4]
    );
    assert!(store.filtered_threads("nobody with this name").is_empty());
    assert_eq!(store.filtered_threads("   ").len(), store.threads.len());
}

#[test]
fn send_trims_outer_space_retains_newlines_clears_draft_and_moves_thread_to_top() {
    let mut store = ChatStore::demo();
    store.set_draft(7, "  First line\nSecond line  ").unwrap();
    let id = store
        .send_message(7, "  First line\nSecond line  ", 1_800_000_000_000)
        .unwrap();
    let thread = store.thread(7).unwrap();
    let message = thread.last_message().unwrap();
    assert_eq!(message.id, id);
    assert_eq!(message.body, "First line\nSecond line");
    assert_eq!(message.status, MessageStatus::LocalOnly);
    assert!(message.outgoing);
    assert!(thread.draft.is_empty());
    assert_eq!(store.filtered_threads("")[0].id, 7);
}

#[test]
fn invalid_sends_preserve_state_and_draft() {
    let mut store = ChatStore::demo();
    store.set_draft(1, "keep this draft").unwrap();
    let before = store.clone();
    assert!(matches!(
        store.send_message(1, " \n\t", 1),
        Err(CoreError::EmptyMessage)
    ));
    assert!(matches!(
        store.send_message(1, "x".repeat(MAX_MESSAGE_CHARS + 1), 1),
        Err(CoreError::MessageTooLong { .. })
    ));
    assert!(matches!(
        store.send_message(999, "hello", 1),
        Err(CoreError::UnknownThread(999))
    ));
    assert_eq!(store, before);
}

#[test]
fn character_limit_counts_unicode_characters_and_backwards_clock_keeps_order() {
    let mut store = ChatStore::demo();
    let previous = store
        .thread(1)
        .unwrap()
        .last_message()
        .unwrap()
        .timestamp_ms;
    let first = store
        .send_message(1, "🦀".repeat(MAX_MESSAGE_CHARS), previous - 1)
        .unwrap();
    let second = store.send_message(1, "Second message", 0).unwrap();
    let thread = store.thread(1).unwrap();
    assert!(second > first);
    assert_eq!(thread.last_message().unwrap().timestamp_ms, previous);
    assert_eq!(
        thread.messages[thread.messages.len() - 2].timestamp_ms,
        previous
    );
}

#[test]
fn reactions_toggle_without_losing_other_people_or_other_emoji() {
    let mut store = ChatStore::demo();
    let id = store.thread(1).unwrap().messages[0].id;
    store.toggle_reaction(1, id, "❤").unwrap();
    store.toggle_reaction(1, id, "👍").unwrap();
    store.toggle_reaction(1, id, "❤").unwrap();
    let message = &store.thread(1).unwrap().messages[0];
    assert_eq!(message.reactions.len(), 1);
    assert_eq!(message.reactions[0].emoji, "👍");
    assert_eq!(message.reactions[0].count, 1);
    assert!(message.reactions[0].reacted_by_me);
    store.threads[0].messages[0].reactions[0].count = 3;
    store.toggle_reaction(1, id, "👍").unwrap();
    let reaction = &store.thread(1).unwrap().messages[0].reactions[0];
    assert_eq!(reaction.count, 2);
    assert!(!reaction.reacted_by_me);
    store.toggle_reaction(1, id, "👍").unwrap();
    assert_eq!(store.thread(1).unwrap().messages[0].reactions[0].count, 3);
    let before = store.clone();
    assert!(matches!(
        store.toggle_reaction(1, 999, "👍"),
        Err(CoreError::UnknownMessage(999))
    ));
    assert!(matches!(
        store.toggle_reaction(1, id, " "),
        Err(CoreError::InvalidReaction)
    ));
    assert_eq!(store, before);
}

#[test]
fn persistence_round_trip_preserves_reads_drafts_reactions_and_future_ids() {
    let storage = TestStorage::new();
    let path = storage.0.join("nested/conversations.json");
    let mut store = ChatStore::load_or_seed(&path).unwrap();
    store.open_thread(4).unwrap();
    store.set_draft(1, "unfinished 🦀\nsecond line").unwrap();
    let id = store
        .send_message(4, "A saved message", 1_800_000_000_000)
        .unwrap();
    store.toggle_reaction(4, id, "👍").unwrap();
    store.save(&path).unwrap();
    let mut loaded = ChatStore::load(&path).unwrap();
    assert_eq!(loaded, store);
    let next_id = loaded.send_message(1, "Next", 1_800_000_000_001).unwrap();
    assert!(next_id > id);
    let entries = fs::read_dir(path.parent().unwrap()).unwrap().count();
    assert_eq!(
        entries, 1,
        "temporary files must be removed after replacement"
    );
}

#[test]
fn corrupt_and_future_version_files_are_preserved() {
    let storage = TestStorage::new();
    let path = storage.file();
    fs::write(&path, b"{not valid json").unwrap();
    assert!(matches!(
        ChatStore::load_or_seed(&path),
        Err(CoreError::Json(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"{not valid json");
    ChatStore::demo().save(&path).unwrap();
    let mut snapshot: serde_json::Value =
        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    snapshot["version"] = 999.into();
    let bytes = serde_json::to_vec(&snapshot).unwrap();
    fs::write(&path, &bytes).unwrap();
    assert!(matches!(
        ChatStore::load_or_seed(&path),
        Err(CoreError::UnsupportedVersion(999))
    ));
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

#[test]
fn malformed_snapshots_and_failed_save_do_not_replace_previous_data() {
    let storage = TestStorage::new();
    let path = storage.file();
    let mut store = ChatStore::demo();
    store.save(&path).unwrap();
    let before = fs::read(&path).unwrap();
    store.threads[0].messages[0].id = store.threads[0].messages[1].id;
    assert!(matches!(store.save(&path), Err(CoreError::InvalidData(_))));
    assert_eq!(fs::read(&path).unwrap(), before);
    let mut snapshot: serde_json::Value = serde_json::from_slice(&before).unwrap();
    snapshot["store"]["selected_thread"] = 999.into();
    let malformed = serde_json::to_vec(&snapshot).unwrap();
    fs::write(&path, &malformed).unwrap();
    assert!(matches!(
        ChatStore::load_or_seed(&path),
        Err(CoreError::InvalidData(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), malformed);
}

#[test]
fn portable_snapshot_round_trip_keeps_browser_state_and_rejects_bad_data() {
    let mut store = ChatStore::demo();
    store.open_thread(4).unwrap();
    store.set_draft(1, "Draft from browser 🦀").unwrap();
    let id = store
        .send_message(4, "Stored locally", 1_800_000_000_000)
        .unwrap();
    store.toggle_reaction(4, id, "👍").unwrap();
    let snapshot = store.to_snapshot_json().unwrap();
    assert_eq!(ChatStore::from_snapshot_json(&snapshot).unwrap(), store);
    assert!(matches!(
        ChatStore::from_snapshot_json(b"not json"),
        Err(CoreError::Json(_))
    ));
    let mut future: serde_json::Value = serde_json::from_slice(&snapshot).unwrap();
    future["version"] = 999.into();
    assert!(matches!(
        ChatStore::from_snapshot_json(&serde_json::to_vec(&future).unwrap()),
        Err(CoreError::UnsupportedVersion(999))
    ));
    future["version"] = 1.into();
    future["store"]["selected_thread"] = 999.into();
    assert!(matches!(
        ChatStore::from_snapshot_json(&serde_json::to_vec(&future).unwrap()),
        Err(CoreError::InvalidData(_))
    ));
    // A malformed mutable store cannot be serialized by either backend.
    store.threads[0].messages[0].id = 0;
    assert!(matches!(
        store.to_snapshot_json(),
        Err(CoreError::InvalidData(_))
    ));
}
