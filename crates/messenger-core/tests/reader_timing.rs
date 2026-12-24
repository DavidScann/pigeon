//! What a person waits on: the first page of the chat list and the first page of one chat's
//! history, on a synthetic inbox of 5,000 chats with about 20 messages each. Run by hand, in
//! release, on the tree before and after a change:
//! `cargo test --locked --offline -p messenger-core --features sqlite --release --test reader_timing -- --ignored --nocapture`
//! Set `READER_TIMING_KEEP=/some/dir` to leave `inbox.sqlite` there for `EXPLAIN QUERY PLAN`.
#![cfg(feature = "sqlite")]

use std::path::Path;
use std::time::{Duration, Instant};

use messenger_core::sqlite::inbox::{
    ContactName, InboxBatch, InboxMessage, InboxReader, InboxStore, ParticipantChange,
    ThreadFolder, ThreadList, ThreadMeta,
};

const ACCOUNT: &str = "7";
const CHATS: u64 = 5_000;
const WARM_UP: usize = 20;
const RUNS: usize = 200;
const PAGE: usize = 50;
/// The chat whose history is read: an ordinary one with 20 messages.
const SHORT_CHAT: &str = "c2500";
/// A chat with a long history, read the same way.
const LONG_CHAT: &str = "c4999";
const LONG_MESSAGES: u64 = 1_000;

fn build(path: &Path) {
    let _ = std::fs::remove_file(path);
    let mut store = InboxStore::open(path, ACCOUNT).unwrap();
    // Every chat: some unread, every 10th. Names are invented.
    for start in (0..CHATS).step_by(1_000) {
        let threads: Vec<ThreadMeta> = (start..start + 1_000)
            .map(|n| ThreadMeta {
                thread_id: format!("c{n}"),
                name: (n % 7 != 0).then(|| format!("Synthetic chat {n}")),
                kind: if n % 5 == 0 { 2 } else { 1 },
                encrypted: n % 3 == 0,
                last_activity_ms: 1_000_000 + n * 10,
                unread_count: (n % 10 == 0).then_some(1 + (n % 4) as u32),
                has_messages: false,
            })
            .collect();
        store.upsert_threads(ACCOUNT, &threads).unwrap();
    }
    let contacts: Vec<ContactName> = (0..CHATS)
        .map(|n| ContactName {
            contact_id: format!("p{n}"),
            name: Some(format!("Person {n}")),
        })
        .collect();
    for chunk in contacts.chunks(1_000) {
        store.upsert_contacts(ACCOUNT, chunk).unwrap();
    }
    let participants: Vec<ParticipantChange> = (0..CHATS)
        .map(|n| ParticipantChange::Add {
            thread_id: format!("c{n}"),
            contact_id: format!("p{n}"),
        })
        .collect();
    for chunk in participants.chunks(1_000) {
        store.apply_participants(ACCOUNT, chunk).unwrap();
    }
    // About 20 messages per chat, plus one long chat; 1,000 messages per batch.
    let mut all: Vec<InboxMessage> = Vec::new();
    for n in 0..CHATS {
        let count = if format!("c{n}") == LONG_CHAT {
            LONG_MESSAGES
        } else {
            20
        };
        for k in 0..count {
            all.push(InboxMessage {
                id: format!("m{n}-{k}"),
                thread_id: format!("c{n}"),
                sender_id: if k % 2 == 0 {
                    format!("p{n}")
                } else {
                    ACCOUNT.to_owned()
                },
                body: format!("Synthetic message {k} of chat {n}"),
                timestamp_ms: 1_000_000 + n * 10 + k * 3,
            });
        }
    }
    for (i, chunk) in all.chunks(1_000).enumerate() {
        let expected_checkpoint = store.checkpoint().unwrap();
        store
            .apply_batch(&InboxBatch {
                account: ACCOUNT.into(),
                expected_checkpoint,
                next_checkpoint: format!("k{i}"),
                messages: chunk.to_vec(),
            })
            .unwrap();
    }
    // Archived (every 50th, not the ones read below), then pinned, restricted and marked chats.
    let archived: Vec<(String, ThreadFolder)> = (0..CHATS)
        .step_by(50)
        .map(|n| (format!("c{n}"), ThreadFolder::Archived))
        .collect();
    store.set_thread_folders(ACCOUNT, &archived).unwrap();
    for n in (1..CHATS).step_by(500) {
        store
            .set_chat_pin(ACCOUNT, &format!("c{n}"), Some(5_000 + n as i64))
            .unwrap();
    }
    // A plain one-to-one's chat ID is its person's ID, so these restrict the chats c3, c253, ...
    for n in (3..CHATS).step_by(250) {
        store
            .set_restricted(ACCOUNT, &format!("c{n}"), true)
            .unwrap();
    }
    for n in (4..CHATS).step_by(400) {
        store
            .set_unread_mark(ACCOUNT, &format!("c{n}"), true)
            .unwrap();
    }
}

fn time<T>(label: &str, mut read: impl FnMut() -> T) -> T {
    let mut last = None;
    for _ in 0..WARM_UP {
        last = Some(read());
    }
    let mut runs: Vec<Duration> = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        let start = Instant::now();
        last = Some(read());
        runs.push(start.elapsed());
    }
    runs.sort();
    println!(
        "{label:<34} median {:>10.3?}  p90 {:>10.3?}",
        runs[RUNS / 2],
        runs[RUNS * 9 / 10]
    );
    last.unwrap()
}

#[test]
#[ignore = "a timing to read, not a pass or fail"]
fn time_the_chat_list_and_the_history() {
    let kept = std::env::var_os("READER_TIMING_KEEP").map(std::path::PathBuf::from);
    let dir = kept.clone().unwrap_or_else(|| {
        std::env::temp_dir().join(format!("messengpui-reader-timing-{}", std::process::id()))
    });
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("inbox.sqlite");
    build(&path);
    let mut reader = InboxReader::default();

    let list = time("chat list, first 50 (summaries)", || {
        reader
            .thread_summaries_page(&path, ACCOUNT, None, PAGE)
            .unwrap()
    });
    let unread = time("unread list, first 50", || {
        reader
            .thread_summaries_in_list(&path, ACCOUNT, ThreadList::Unread, None, PAGE)
            .unwrap()
    });
    let archived = time("archived list, first 50", || {
        reader
            .thread_summaries_in_list(&path, ACCOUNT, ThreadList::Archived, None, PAGE)
            .unwrap()
    });
    let metas = time("chat list, first 50 (metas)", || {
        reader
            .thread_metas_page(&path, ACCOUNT, None, PAGE)
            .unwrap()
    });
    let heads = time("chat list, first 50 (threads_page)", || {
        reader.threads_page(&path, ACCOUNT, None, PAGE).unwrap()
    });
    let short = time("history, first 50 of 20 messages", || {
        reader
            .history_page(&path, ACCOUNT, SHORT_CHAT, None, PAGE)
            .unwrap()
    });
    let long = time("history, first 50 of 1,000", || {
        reader
            .history_page(&path, ACCOUNT, LONG_CHAT, None, PAGE)
            .unwrap()
    });
    let ids: Vec<String> = short.messages.iter().map(|m| m.id.clone()).collect();
    time("history details, 20 messages", || {
        reader.message_details(&path, ACCOUNT, &ids).unwrap()
    });

    assert_eq!(list.rows.len(), PAGE);
    assert!(
        list.rows.iter().take(3).all(|r| r.pinned),
        "pinned chats come first"
    );
    assert!(list.next_cursor.is_some());
    assert!(unread.rows.len() > 1);
    assert!(!archived.rows.is_empty());
    assert_eq!(metas.next_cursor.is_some(), true);
    assert!(!heads.messages.is_empty());
    assert_eq!(short.messages.len(), 20);
    assert_eq!(long.messages.len(), PAGE);
    println!(
        "pinned in page: {:?}",
        list.rows
            .iter()
            .filter(|r| r.pinned)
            .map(|r| (&r.thread.thread_id, r.pinned))
            .collect::<Vec<_>>()
    );
    if let Some(kept) = kept {
        println!("database left in {}", kept.display());
    } else {
        let _ = std::fs::remove_dir_all(dir);
    }
}
