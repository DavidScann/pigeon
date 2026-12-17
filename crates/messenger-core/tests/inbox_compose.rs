#![cfg(feature = "sqlite")]

use messenger_core::{
    MAX_MESSAGE_CHARS,
    sqlite::{
        StorageError,
        inbox::{
            ComposeAction::{self, *},
            ComposePreview, ComposeSnapshot, InboxBatch, InboxMessage, InboxReader, InboxRecord,
            InboxStore,
        },
    },
};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::{
        Barrier,
        atomic::{AtomicU64, Ordering},
    },
};

const OWNER: &str = " 001🚀";
const THREAD: &str = "01:💬 '";
const OTHER: &str = "1:💬 '";

struct Files(PathBuf);
impl Files {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "compose-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }
    fn inbox(&self) -> PathBuf {
        self.0.join("received.data.sqlite")
    }
    fn sibling(&self) -> PathBuf {
        self.0.join("received.data.sqlite.compose")
    }
    fn seed(&self, sequence: bool) {
        let mut store = InboxStore::open(&self.inbox(), OWNER).unwrap();
        let messages: Vec<_> = [THREAD, OTHER]
            .into_iter()
            .enumerate()
            .map(|(index, thread)| InboxMessage {
                id: index.to_string(),
                thread_id: thread.into(),
                sender_id: "sender".into(),
                body: "received".into(),
                timestamp_ms: 1,
            })
            .collect();
        if sequence {
            store.initialize_sequence(OWNER, 10).unwrap();
            for (n, message) in messages.iter().enumerate() {
                store
                    .apply_record(OWNER, 11 + n as i64, InboxRecord::Text(message))
                    .unwrap();
            }
        } else {
            store
                .apply_batch(&InboxBatch {
                    account: OWNER.into(),
                    expected_checkpoint: None,
                    next_checkpoint: "batch".into(),
                    messages,
                })
                .unwrap();
        }
    }
    fn call(&self, action: ComposeAction<'_>) -> Result<ComposeSnapshot, StorageError> {
        InboxReader::default().compose(&self.inbox(), OWNER, THREAD, action)
    }
    fn reply(&self, action: ComposeAction<'_>, id: &str) -> Result<ComposeSnapshot, StorageError> {
        InboxReader::default().compose_with_reply(&self.inbox(), OWNER, THREAD, action, Some(id))
    }
    fn version(&self) -> i64 {
        Connection::open(self.sibling())
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap()
    }
    fn bytes(&self) -> Vec<u8> {
        fs::read(self.sibling()).unwrap()
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn save(expected: u64, draft: &str) -> ComposeAction<'_> {
    Save { expected, draft }
}
fn queue<'a>(
    expected: u64,
    client_id: &'a str,
    body: &'a str,
    timestamp_ms: u64,
) -> ComposeAction<'a> {
    Queue {
        expected,
        client_id,
        body,
        timestamp_ms,
    }
}
fn remove(expected: u64, client_id: &str) -> ComposeAction<'_> {
    Remove {
        expected,
        client_id,
    }
}

#[test]
fn quoted_drafts_upgrade_only_on_change_and_move_to_the_exact_pending_item() {
    for sequence in [false, true] {
        let files = Files::new();
        files.seed(sequence);
        let path = files.inbox();
        let original = fs::read(&path).unwrap();
        for id in ["", "00", " 0", "0 ", "missing", "1", "0\0"] {
            assert_eq!(
                files.reply(save(0, "test"), id).unwrap_err().code(),
                "input_invalid"
            );
            assert_eq!(
                files
                    .reply(queue(0, "a", "test", 1), id)
                    .unwrap_err()
                    .code(),
                "input_invalid"
            );
        }
        assert!(files.reply(Load, "0").is_err());
        assert!(files.reply(remove(0, "a"), "0").is_err());
        assert!(!files.sibling().exists());
        let mut reader = InboxReader::default();
        let other = reader
            .compose(&path, OWNER, OTHER, save(0, "keep me"))
            .unwrap();
        let plain = files.call(queue(0, "first", "before", 99)).unwrap();
        files.call(save(1, "mixed")).unwrap();
        assert_eq!(files.version(), 1);
        let before = files.bytes();
        assert_eq!(
            files.reply(save(1, "stale"), "0").unwrap_err().code(),
            "compose_conflict"
        );
        assert!(
            reader
                .compose_with_reply(&path, "another", THREAD, save(2, "wrong"), Some("0"))
                .is_err()
        );
        assert_eq!(files.bytes(), before);
        let draft = files.reply(save(2, "mixed"), "0").unwrap();
        assert_eq!(files.version(), 2);
        assert_eq!(draft.revision, 3);
        assert_eq!(draft.pending, plain.pending);
        let target = draft.reply.as_ref().unwrap();
        assert_eq!(
            (&*target.message_id, &*target.sender_id, &*target.excerpt),
            ("0", "sender", "received")
        );
        let before = files.bytes();
        assert_eq!(files.call(Load).unwrap(), draft);
        assert_eq!(files.reply(save(3, "mixed"), "0").unwrap(), draft);
        assert_eq!(files.bytes(), before);
        let queued = files.reply(queue(3, "second", "mixed", 1), "0").unwrap();
        assert_eq!(queued.revision, 4);
        assert!(queued.reply.is_none() && queued.draft.is_empty());
        assert_eq!(queued.pending[0], plain.pending[0]);
        assert_eq!(queued.pending[1].reply, draft.reply);
        assert_eq!(files.call(Load).unwrap(), queued);
        let empty = files.reply(save(4, ""), "0").unwrap();
        assert_eq!(empty.reply, draft.reply);
        let page = reader.threads_with_previews(&path, OWNER, None, 2).unwrap();
        let preview = &page.previews.unwrap()[1];
        assert!(preview.is_draft && preview.excerpt.is_empty());
        assert_eq!(preview.pending_count, 2);
        let before = files.bytes();
        assert_eq!(
            files.reply(queue(3, "second", "mixed", 1), "0").unwrap(),
            empty
        );
        assert_eq!(
            files
                .call(queue(3, "second", "mixed", 1))
                .unwrap_err()
                .code(),
            "compose_conflict"
        );
        assert_eq!(
            files
                .reply(queue(0, "first", "before", 99), "0")
                .unwrap_err()
                .code(),
            "compose_conflict"
        );
        assert_eq!(files.bytes(), before);
        let removed = files.call(remove(5, "second")).unwrap();
        assert_eq!(removed.reply, draft.reply);
        assert_eq!(removed.pending, plain.pending);
        assert_eq!(files.call(Load).unwrap(), removed);
        let cleared = files.call(save(6, "")).unwrap();
        assert_eq!(cleared.revision, 7);
        assert!(cleared.reply.is_none());
        assert_eq!(files.call(Load).unwrap(), cleared);
        assert_eq!(reader.compose(&path, OWNER, OTHER, Load).unwrap(), other);
        assert_eq!(fs::read(path).unwrap(), original);
    }
}

#[test]
fn resolve_by_id_on_ties_and_clip_only_the_display_text() {
    let files = Files::new();
    files.seed(false);
    let path = files.inbox();
    let body = "🐬".repeat(160) + "tail";
    let ids = ["🗨 '001", "🗨 '01"];
    InboxStore::open(&path, OWNER)
        .unwrap()
        .apply_batch(&InboxBatch {
            account: OWNER.into(),
            expected_checkpoint: Some("batch".into()),
            next_checkpoint: "again".into(),
            messages: ids
                .iter()
                .map(|id| InboxMessage {
                    id: (*id).into(),
                    thread_id: THREAD.into(),
                    sender_id: "同じ".into(),
                    body: body.clone(),
                    timestamp_ms: 1,
                })
                .collect(),
        })
        .unwrap();
    let original = fs::read(&path).unwrap();
    let first = files.reply(save(0, ""), ids[0]).unwrap();
    let second = files.reply(save(1, ""), ids[1]).unwrap();
    assert_ne!(first.reply, second.reply);
    assert_eq!(second.revision, 2);
    let reply = second.reply.unwrap();
    assert_eq!(reply.message_id, ids[1]);
    assert_eq!(reply.excerpt, "🐬".repeat(160) + "…");
    assert_eq!(reply.sender_id, "同じ");
    let queued = files
        .reply(queue(2, "reply", "answer", 77), ids[0])
        .unwrap();
    assert_eq!(queued.pending[0].reply, first.reply);
    assert_eq!(
        files
            .reply(queue(2, "reply", "answer", 77), ids[1])
            .unwrap_err()
            .code(),
        "compose_conflict"
    );
    assert_eq!(files.call(Load).unwrap(), queued);
    assert_eq!(fs::read(path).unwrap(), original);
    assert!(!files.bytes().windows(4).any(|part| part == "🐬".as_bytes()));
}

#[test]
fn invalid_references_and_unknown_schemas_block_mutations() {
    for mutation in [
        "UPDATE compose_replies SET message_id='1'",
        "UPDATE compose_replies SET message_id='missing'",
        "UPDATE compose_replies SET client_id='orphan'",
        "DELETE FROM compose_threads",
        "PRAGMA user_version=1",
        "PRAGMA user_version=3",
        "DROP TABLE compose_replies",
        "CREATE TRIGGER extra AFTER DELETE ON compose_replies BEGIN DELETE FROM compose_threads; END",
    ] {
        let files = Files::new();
        files.seed(true);
        files.reply(save(0, "keep"), "0").unwrap();
        Connection::open(files.sibling())
            .unwrap()
            .execute_batch(mutation)
            .unwrap();
        let before = files.bytes();
        assert!(files.call(Load).is_err(), "{mutation}");
        assert!(files.call(save(1, "lost")).is_err(), "{mutation}");
        assert!(
            files.reply(queue(1, "x", "lost", 52), "0").is_err(),
            "{mutation}"
        );
        assert_eq!(files.bytes(), before);
    }
}

#[test]
fn thread_previews_follow_received_pages_and_prefer_the_active_draft() {
    for sequence in [false, true] {
        let files = Files::new();
        files.seed(sequence);
        let path = files.inbox();
        let before = fs::read(&path).unwrap();
        let mut reader = InboxReader::default();
        let original = reader.threads_page(&path, OWNER, None, 2).unwrap();
        let empty = reader.threads_with_previews(&path, OWNER, None, 2).unwrap();
        assert_eq!(empty.received, original);
        assert_eq!(empty.previews.unwrap(), vec![ComposePreview::default(); 2]);
        assert!(!files.sibling().exists());
        assert!(
            reader
                .threads_with_previews(&path, "different", None, 2)
                .is_err()
        );
        assert!(
            reader
                .threads_with_previews(&path, OWNER, Some("stale"), 2)
                .is_err()
        );
        files.call(queue(0, "first", "old", 300)).unwrap();
        files.call(queue(1, "second", "newest", 100)).unwrap();
        let long = "💬".repeat(161);
        reader.compose(&path, OWNER, OTHER, save(0, &long)).unwrap();
        let companion = files.bytes();
        let first = reader.threads_with_previews(&path, OWNER, None, 1).unwrap();
        assert_eq!(first.received.messages[0].thread_id, OTHER);
        assert_eq!(
            first.previews.unwrap(),
            vec![ComposePreview {
                revision: 1,
                is_draft: true,
                pending_count: 0,
                excerpt: "💬".repeat(160) + "…",
            }]
        );
        let next = first.received.next_cursor.as_deref().unwrap();
        let second = reader
            .threads_with_previews(&path, OWNER, Some(next), 1)
            .unwrap();
        assert_eq!(second.received.messages[0].thread_id, THREAD);
        assert_eq!(
            second.previews.unwrap(),
            vec![ComposePreview {
                revision: 2,
                is_draft: false,
                pending_count: 2,
                excerpt: "newest".into(),
            }]
        );
        assert_eq!(files.bytes(), companion);
        let text = "\n \0e\u{301}🐠";
        files.call(save(2, text)).unwrap();
        let both = reader.threads_with_previews(&path, OWNER, None, 2).unwrap();
        assert_eq!(both.received, original);
        assert_eq!(
            both.previews.unwrap()[1],
            ComposePreview {
                revision: 3,
                is_draft: true,
                pending_count: 2,
                excerpt: text.into(),
            }
        );
        files.call(save(3, "")).unwrap();
        files.call(remove(4, "second")).unwrap();
        let last = reader.threads_with_previews(&path, OWNER, None, 2).unwrap();
        assert_eq!(last.previews.unwrap()[1].excerpt, "old");
        files.call(remove(5, "first")).unwrap();
        let cleared = reader.threads_with_previews(&path, OWNER, None, 2).unwrap();
        assert_eq!(
            cleared.previews.unwrap()[1],
            ComposePreview {
                revision: 6,
                ..ComposePreview::default()
            }
        );
        assert_eq!(before, fs::read(path).unwrap());
    }
}

#[test]
fn unreadable_previews_never_hide_history_or_publish_partial_results() {
    for sql in [
        "UPDATE compose_meta SET account='other'",
        "UPDATE compose_pending SET body=' '",
        "UPDATE compose_threads SET pending_count=2 WHERE pending_count=1",
        "DELETE FROM compose_threads WHERE pending_count=1",
        "UPDATE compose_threads SET draft=CAST(X'FF' AS TEXT)",
        "PRAGMA application_id=0",
    ] {
        let files = Files::new();
        files.seed(false);
        files.call(queue(0, "id", "body", 0)).unwrap();
        let mut reader = InboxReader::default();
        reader
            .compose(&files.inbox(), OWNER, OTHER, save(0, "private"))
            .unwrap();
        let received = reader.threads_page(&files.inbox(), OWNER, None, 2).unwrap();
        Connection::open(files.sibling())
            .unwrap()
            .execute_batch(sql)
            .unwrap();
        let before = files.bytes();
        let page = reader
            .threads_with_previews(&files.inbox(), OWNER, None, 2)
            .unwrap();
        assert_eq!(page.received, received);
        assert!(page.previews.is_err(), "{sql}");
        assert_eq!(files.bytes(), before);
    }
}

#[test]
fn preview_reads_preserve_sidecars_and_ignore_unselected_conversations() {
    let files = Files::new();
    files.seed(true);
    let mut reader = InboxReader::default();
    files.call(queue(0, "id", "body", 0)).unwrap();
    Connection::open(files.sibling())
        .unwrap()
        .execute_batch("UPDATE compose_pending SET body=' '")
        .unwrap();
    let before = files.bytes();
    let page = reader
        .threads_with_previews(&files.inbox(), OWNER, None, 1)
        .unwrap();
    assert_eq!(page.received.messages[0].thread_id, OTHER);
    assert_eq!(page.previews.unwrap(), vec![ComposePreview::default()]);
    let journal = files.0.join("received.data.sqlite.compose-journal");
    fs::write(&journal, b"untouched").unwrap();
    let page = reader
        .threads_with_previews(&files.inbox(), OWNER, None, 1)
        .unwrap();
    assert_eq!(
        page.previews.unwrap_err().code(),
        "storage_recovery_required"
    );
    assert_eq!(fs::read(journal).unwrap(), b"untouched");
    assert_eq!(files.bytes(), before);
}

#[test]
fn both_inbox_modes_keep_original_bytes_and_exact_conversation_boundaries() {
    for sequence in [false, true] {
        let files = Files::new();
        files.seed(sequence);
        let path = files.inbox();
        let original = fs::read(&path).unwrap();
        let mut reader = InboxReader::default();
        let mut call = |thread, action| reader.compose(&path, OWNER, thread, action).unwrap();
        assert_eq!(call(THREAD, Load), ComposeSnapshot::default());
        assert_eq!(call(THREAD, save(0, "")), ComposeSnapshot::default());
        assert!(!files.sibling().exists());
        let draft = " \t\r\n\0🚀d́ ";
        let first = call(THREAD, save(0, draft));
        assert_eq!(first.revision, 1);
        assert_eq!(first.draft, draft);
        assert_eq!(call(THREAD, save(1, draft)), first);
        assert_eq!(call(OTHER, Load), ComposeSnapshot::default());
        let other = call(OTHER, queue(0, "same", "different", 0));
        let queued = call(THREAD, queue(1, "same", draft, i64::MAX as u64));
        assert!(queued.draft.is_empty());
        let next = call(THREAD, queue(2, "b", "body", 0));
        assert_eq!(next.revision, 3);
        assert_eq!(next.pending.len(), 2);
        assert_eq!(next.pending[0].body, draft);
        assert_eq!(next.pending[0].timestamp_ms, i64::MAX as u64);
        assert_eq!(next.pending[1].client_id, "b");
        assert_eq!(files.call(Load).unwrap(), next);
        let newer = call(THREAD, save(3, " \t "));
        assert_eq!(newer.draft, " \t ");
        let before = files.bytes();
        assert_eq!(
            call(THREAD, queue(1, "same", draft, i64::MAX as u64)),
            newer
        );
        for action in [
            queue(4, "same", draft, 0),
            queue(1, "same", "new", i64::MAX as u64),
            save(2, "stale"),
            remove(3, "b"),
            remove(4, "none"),
        ] {
            assert_eq!(files.call(action).unwrap_err().code(), "compose_conflict");
        }
        assert_eq!(files.bytes(), before);
        let after = call(THREAD, remove(4, "same"));
        assert_eq!(after.revision, 5);
        assert_eq!(after.draft, newer.draft);
        assert_eq!(after.pending, next.pending[1..]);
        assert_eq!(
            files
                .call(queue(1, "same", draft, i64::MAX as u64))
                .unwrap_err()
                .code(),
            "compose_conflict"
        );
        let cleared = call(THREAD, save(5, ""));
        assert_eq!(cleared.revision, 6);
        assert!(cleared.draft.is_empty());
        assert_eq!(files.call(Load).unwrap(), cleared);
        assert_eq!(call(OTHER, Load), other);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(fs::read_dir(&files.0).unwrap().count(), 2);
    }
}

#[test]
fn stale_or_invalid_requests_never_create_or_replace_a_file() {
    let files = Files::new();
    files.seed(false);
    for action in [save(1, "stale"), queue(1, "a", "stale", 0), remove(0, "a")] {
        assert_eq!(files.call(action).unwrap_err().code(), "compose_conflict");
    }
    let over_chars = "x".repeat(MAX_MESSAGE_CHARS + 1);
    let over_bytes = "🚀".repeat(16385);
    let long = "é".repeat(65);
    for populated in [false, true] {
        let before = populated.then(|| files.bytes());
        for action in [
            save(u64::MAX, "draft"),
            save(0, &over_chars),
            save(0, &over_bytes),
            queue(0, "id", &over_chars, 0),
            queue(0, "id", &over_bytes, 0),
            queue(0, "id", "\u{a0}\n\t ", 0),
            queue(0, "id", "text", 1 << 63),
            queue(u64::MAX, "id", "text", 0),
            remove(u64::MAX, "id"),
        ] {
            assert_eq!(files.call(action).unwrap_err().code(), "input_invalid");
        }
        for id in ["", "a\0", "b\u{80}", &long] {
            for action in [queue(0, id, "body", 0), remove(0, id)] {
                assert_eq!(files.call(action).unwrap_err().code(), "input_invalid");
            }
        }
        assert_eq!(fs::read(files.sibling()).ok(), before);
        if !populated {
            assert!(!files.sibling().exists());
            let chars = "a".repeat(MAX_MESSAGE_CHARS);
            let bytes = "🚀".repeat(16384);
            assert_eq!(files.call(save(0, &chars)).unwrap().draft, chars);
            files.call(queue(1, &"é".repeat(64), &bytes, 0)).unwrap();
            assert_eq!(files.call(Load).unwrap().pending[0].body, bytes);
        }
    }
}

#[test]
fn every_operation_rechecks_owner_and_history() {
    let files = Files::new();
    let path = files.inbox();
    let mut reader = InboxReader::default();
    let mut code = |account, thread, action| {
        reader
            .compose(&path, account, thread, action)
            .unwrap_err()
            .code()
    };
    assert_eq!(code(OWNER, THREAD, save(0, "d")), "storage_error");
    assert!(!path.exists());
    drop(InboxStore::open(&path, OWNER).unwrap());
    assert_eq!(code(OWNER, THREAD, save(0, "d")), "input_invalid");
    files.seed(false);
    for (owner, thread, expected) in [
        ("", THREAD, "input_invalid"),
        ("001🚀", THREAD, "owner_mismatch"),
        (OWNER, "missing", "input_invalid"),
        (OWNER, "\n", "input_invalid"),
    ] {
        assert_eq!(code(owner, thread, save(0, "d")), expected);
    }
    assert!(!files.sibling().exists());
    files.call(save(0, "private")).unwrap();
    let before = files.bytes();
    Connection::open(&path)
        .unwrap()
        .execute("DELETE FROM inbox_messages WHERE thread_id=?1", [THREAD])
        .unwrap();
    for action in [
        Load,
        save(1, "lost"),
        queue(1, "id", "body", 0),
        remove(1, "id"),
    ] {
        assert_eq!(code(OWNER, THREAD, action), "input_invalid");
    }
    let other = Files::new();
    other.seed(true);
    fs::copy(files.sibling(), other.sibling()).unwrap();
    Connection::open(other.inbox())
        .unwrap()
        .execute("UPDATE inbox_meta SET account='different'", [])
        .unwrap();
    for action in [Load, save(1, "lost")] {
        assert_eq!(
            InboxReader::default()
                .compose(&other.inbox(), "different", THREAD, action)
                .unwrap_err()
                .code(),
            "owner_mismatch"
        );
    }
    assert_eq!(other.bytes(), before);
    fs::remove_file(&path).unwrap();
    assert_eq!(code(OWNER, THREAD, Load), "storage_error");
    assert_eq!(files.bytes(), before);
}

#[test]
fn full_queue_allows_retries_and_removal_without_losing_a_draft() {
    let files = Files::new();
    files.seed(true);
    for revision in 0..50 {
        let result = files
            .call(queue(revision, &revision.to_string(), "body", 7))
            .unwrap();
        assert_eq!(result.pending.len() as u64, revision + 1);
    }
    let full = files.call(save(50, "next")).unwrap();
    let before = files.bytes();
    assert_eq!(
        files
            .call(queue(51, "extra", "body", 7))
            .unwrap_err()
            .code(),
        "compose_full"
    );
    assert_eq!(files.call(queue(0, "0", "body", 7)).unwrap(), full);
    assert_eq!(
        files.call(queue(0, "0", "body", 8)).unwrap_err().code(),
        "compose_conflict"
    );
    assert_eq!(files.bytes(), before);
    let other = InboxReader::default()
        .compose(&files.inbox(), OWNER, OTHER, queue(0, "extra", "body", 7))
        .unwrap();
    assert_eq!(other.revision, 1);
    let shorter = files.call(remove(51, "24")).unwrap();
    assert_eq!(shorter.draft, "next");
    assert_eq!(shorter.pending[24].client_id, "25");
    let again = files.call(queue(52, "extra", "body", 0)).unwrap();
    assert_eq!(again.pending[49].client_id, "extra");
    assert_eq!(files.call(Load).unwrap(), again);
}

#[test]
fn simultaneous_first_writes_and_stale_retries_serialize() {
    let files = Files::new();
    files.seed(false);
    let race = |left: ComposeAction<'_>, right: ComposeAction<'_>| {
        let start = Barrier::new(2);
        std::thread::scope(|s| {
            let a = s.spawn(|| {
                start.wait();
                files.call(left)
            });
            start.wait();
            let b = files.call(right);
            [a.join().unwrap(), b]
        })
    };
    let results = race(save(0, "one"), save(0, "two"));
    let success = results.iter().find_map(|r| r.as_ref().ok()).unwrap();
    assert_eq!(success.revision, 1);
    assert_eq!(
        results
            .iter()
            .find_map(|r| r.as_ref().err())
            .unwrap()
            .code(),
        "compose_conflict"
    );
    assert_eq!(&files.call(Load).unwrap(), success);
    let send = queue(1, "same", "same", 42);
    for result in race(send, send) {
        let state = result.unwrap();
        assert_eq!(state.revision, 2);
        assert_eq!(state.pending.len(), 1);
    }
}

#[test]
fn preserve_sidecars_and_refused_databases_including_wal_without_sidecars() {
    let files = Files::new();
    files.seed(false);
    for populated in [false, true] {
        if populated {
            files.call(save(0, "text")).unwrap();
        }
        for path in [files.sibling(), files.inbox()] {
            for suffix in ["-shm", "-wal", "-journal"] {
                let mut sidecar = path.clone().into_os_string();
                sidecar.push(suffix);
                fs::write(&sidecar, b"preserve").unwrap();
                let before = fs::read(files.sibling()).ok();
                for action in [Load, save(populated as u64, "new")] {
                    assert_eq!(
                        files.call(action).unwrap_err().code(),
                        "storage_recovery_required"
                    );
                }
                assert_eq!(fs::read(&sidecar).unwrap(), b"preserve");
                assert_eq!(fs::read(files.sibling()).ok(), before);
                fs::remove_file(sidecar).unwrap();
            }
        }
    }
    let sibling = files.sibling();
    Connection::open(&sibling)
        .unwrap()
        .execute_batch("PRAGMA journal_mode=WAL")
        .unwrap();
    for data in [
        files.bytes(),
        fs::read(files.inbox()).unwrap(),
        b"not sqlite".to_vec(),
        Vec::new(),
    ] {
        fs::write(&sibling, &data).unwrap();
        for action in [Load, save(1, "edit")] {
            assert!(files.call(action).is_err());
        }
        assert_eq!(files.bytes(), data);
        assert_eq!(fs::read_dir(&files.0).unwrap().count(), 2);
    }
}

#[cfg(unix)]
#[test]
fn directory_open_failure_cannot_report_a_committed_first_write_as_failed() {
    use std::os::unix::fs::PermissionsExt;
    for sequence in [false, true] {
        let files = Files::new();
        files.seed(sequence);
        let original = fs::metadata(&files.0).unwrap().permissions();
        // Search and file creation succeed, but opening the directory for
        // syncing fails for an ordinary user. Privileged users can still open it.
        fs::set_permissions(&files.0, fs::Permissions::from_mode(0o300)).unwrap();
        let can_open = fs::File::open(&files.0).is_ok();
        let result = files.call(queue(0, "id", "text", 0));
        fs::set_permissions(&files.0, original).unwrap();
        if can_open {
            assert_eq!(result.unwrap(), files.call(Load).unwrap());
        } else {
            assert_eq!(result.unwrap_err().code(), "storage_error");
            assert_eq!(files.call(Load).unwrap(), ComposeSnapshot::default());
            assert!(!files.sibling().exists());
        }
    }
}

#[cfg(unix)]
#[test]
fn accept_parent_alias_but_refuse_database_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let files = Files::new();
    files.seed(false);
    let alias = files.0.join("alias");
    symlink(&files.0, &alias).unwrap();
    let saved = InboxReader::default()
        .compose(
            &alias.join("received.data.sqlite"),
            OWNER,
            THREAD,
            save(0, "text"),
        )
        .unwrap();
    assert_eq!(files.call(Load).unwrap(), saved);
    assert_eq!(
        fs::metadata(files.sibling()).unwrap().permissions().mode() & 0o077,
        0
    );
    let alias_file = files.0.join("other");
    symlink(files.inbox(), &alias_file).unwrap();
    assert!(
        InboxReader::default()
            .compose(&alias_file, OWNER, THREAD, save(0, "new"))
            .is_err()
    );
    assert!(!files.0.join("other.compose").exists());
    let backup = files.0.join("backup");
    let before = files.bytes();
    fs::rename(files.sibling(), &backup).unwrap();
    for hardlink in [false, true] {
        if hardlink {
            fs::hard_link(&backup, files.sibling()).unwrap();
        } else {
            symlink(&backup, files.sibling()).unwrap();
        }
        for action in [Load, save(1, "edit")] {
            assert!(files.call(action).is_err());
        }
        assert_eq!(fs::read(&backup).unwrap(), before);
        fs::remove_file(files.sibling()).unwrap();
    }
}

#[test]
fn draft_only_projection_agrees_with_full_saves_and_preserves_every_item() {
    for sequence in [false, true] {
        let full = Files::new();
        let slim = Files::new();
        full.seed(sequence);
        slim.seed(sequence);
        let path = slim.inbox();
        let mut reader = InboxReader::default();
        let empty = reader
            .save_draft(&path, OWNER, THREAD, 0, "", None)
            .unwrap();
        assert_eq!(empty.revision, 0);
        assert!(!slim.sibling().exists());
        for files in [&full, &slim] {
            files.call(queue(0, "plain", "hello", 90)).unwrap();
            files
                .reply(queue(1, "quoted", &"🧵".repeat(16384), 20), "0")
                .unwrap();
        }
        let original = slim.call(Load).unwrap().pending;
        let mut revision = 2;
        for (text, id) in [
            ("one", None),
            ("", Some("0")),
            ("", Some("0")),
            ("雪", Some("0")),
            ("雪", None),
        ] {
            let expected = reader
                .compose_with_reply(&full.inbox(), OWNER, THREAD, save(revision, text), id)
                .unwrap();
            let actual = reader
                .save_draft(&path, OWNER, THREAD, revision, text, id)
                .unwrap();
            assert_eq!(actual.revision, expected.revision);
            assert_eq!(actual.draft, expected.draft);
            assert_eq!(actual.reply, expected.reply);
            assert_eq!(expected.pending, original);
            assert_eq!(slim.call(Load).unwrap(), expected);
            assert_eq!(slim.bytes(), full.bytes());
            revision = expected.revision;
        }
        let before = slim.bytes();
        assert_eq!(
            reader
                .save_draft(&path, OWNER, THREAD, revision - 1, "bad", None)
                .unwrap_err()
                .code(),
            "compose_conflict"
        );
        assert!(
            reader
                .save_draft(&path, OWNER, THREAD, revision, "bad", Some("1"))
                .is_err()
        );
        assert_eq!(slim.bytes(), before);
        let db = Connection::open(slim.sibling()).unwrap();
        for sql in [
            "UPDATE compose_replies SET message_id='1'",
            "DELETE FROM compose_replies; UPDATE compose_pending SET body=' '",
        ] {
            db.execute_batch(sql).unwrap();
            let corrupt = slim.bytes();
            assert_eq!(
                reader
                    .save_draft(&path, OWNER, THREAD, revision, "bad", None)
                    .unwrap_err()
                    .code(),
                "storage_corrupt"
            );
            assert_eq!(slim.bytes(), corrupt);
        }
    }
}

#[test]
fn stored_text_checks_the_entire_blob_before_returning_or_saving() {
    let files = Files::new();
    files.seed(false);
    let original = "🧵".repeat(16384);
    files.call(queue(0, "x", &original, 0)).unwrap();
    let draft = "a".repeat(MAX_MESSAGE_CHARS);
    files.call(save(1, &draft)).unwrap();
    let value = files.call(Load).unwrap();
    assert_eq!(value.draft, draft);
    assert_eq!(value.pending[0].body, original);
    for (table, column) in [("compose_pending", "body"), ("compose_threads", "draft")] {
        let sql = format!("UPDATE {table} SET {column}=CAST(? AS TEXT)");
        let mut invalid = vec![
            vec![b'x'; MAX_MESSAGE_CHARS + 1],
            "🧵".repeat(16385).into_bytes(),
        ];
        for length in [63, 64, 65, 127, 128, 129, 16383, 16384] {
            for suffix in [
                &[0xff][..],
                &[0xc0, 0x80],
                &[0xed, 0xa0, 0x80],
                &[0xf0, 0x90, 0x80],
            ] {
                let mut bytes = vec![b'x'; length];
                bytes[1] = 0;
                bytes.extend_from_slice(suffix);
                invalid.push(bytes);
            }
        }
        for bytes in invalid {
            Connection::open(files.sibling())
                .unwrap()
                .execute(&sql, [bytes])
                .unwrap();
            let before = files.bytes();
            for action in [Load, save(2, "lost")] {
                assert_eq!(files.call(action).unwrap_err().code(), "storage_corrupt");
            }
            assert_eq!(files.bytes(), before);
        }
        Connection::open(files.sibling())
            .unwrap()
            .execute(&sql, ["valid\0text"])
            .unwrap();
        assert!(files.call(Load).is_ok());
    }
}

#[test]
fn malformed_selected_data_or_schema_is_never_reseeded_or_overwritten() {
    for sql in [
        "UPDATE compose_threads SET revision=0",
        "UPDATE compose_threads SET pending_count=2",
        "UPDATE compose_threads SET draft=CAST(X'FF' AS TEXT)",
        "UPDATE compose_pending SET body=' '",
        "UPDATE compose_pending SET client_id='bad'||char(127)",
        "UPDATE compose_pending SET sequence=99",
        "UPDATE compose_pending SET timestamp_ms=-1",
        "DELETE FROM compose_threads",
        "DELETE FROM compose_meta",
        "INSERT INTO compose_meta VALUES(2,'different')",
        "CREATE TRIGGER changed BEFORE UPDATE ON compose_threads BEGIN SELECT RAISE(IGNORE); END",
        "PRAGMA application_id=0",
        "PRAGMA user_version=2",
    ] {
        let files = Files::new();
        files.seed(true);
        files.call(queue(0, "id", "body", 0)).unwrap();
        let db = Connection::open(files.sibling()).unwrap();
        db.execute_batch("PRAGMA ignore_check_constraints=ON")
            .unwrap();
        db.execute_batch(sql).unwrap();
        drop(db);
        let before = files.bytes();
        for action in [Load, save(1, "lost"), remove(1, "id")] {
            assert!(files.call(action).is_err(), "{sql}");
        }
        assert_eq!(files.bytes(), before, "{sql}");
    }
}

#[test]
fn exhaustion_and_failed_commit_preserve_the_previous_state() {
    let files = Files::new();
    files.seed(false);
    let saved = files.call(save(0, "keep")).unwrap();
    let db = Connection::open(files.sibling()).unwrap();
    db.execute_batch("BEGIN; SELECT * FROM compose_threads")
        .unwrap();
    let send = queue(1, "id", "body", 0);
    assert_eq!(files.call(send).unwrap_err().code(), "storage_error");
    db.execute_batch("COMMIT").unwrap();
    assert_eq!(files.call(Load).unwrap(), saved);
    db.execute("UPDATE compose_threads SET revision=?1", [i64::MAX])
        .unwrap();
    let max = i64::MAX as u64;
    assert_eq!(
        files.call(queue(max, "id", "body", 0)).unwrap_err().code(),
        "storage_exhausted"
    );
    assert_eq!(files.call(Load).unwrap().draft, "keep");
}
