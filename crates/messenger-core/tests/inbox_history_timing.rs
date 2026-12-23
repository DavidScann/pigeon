//! What a long chat costs to read for its rows: every page of 1,200 messages and each page's
//! details. Run by hand, in release, on the tree before and after a change:
//! `cargo test --release -p messenger-core --features sqlite --test inbox_history_timing -- --ignored --nocapture`
#![cfg(feature = "sqlite")]

use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, InboxReader, InboxStore, ThreadMeta};

#[test]
#[ignore = "a timing to read, not a pass or fail"]
fn time_the_rows_of_a_1200_message_chat() {
    let dir = std::env::temp_dir().join(format!("messengpui-history-time-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("inbox.sqlite");
    let _ = std::fs::remove_file(&path);
    let mut store = InboxStore::open(&path, "7").unwrap();
    store
        .upsert_threads("7", &[ThreadMeta { thread_id: "8".into(), name: None, kind: 1, encrypted: false,
            last_activity_ms: 1, unread_count: None, has_messages: false }])
        .unwrap();
    for half in 0..2u64 {
        let messages = (half * 600..half * 600 + 600)
            .map(|n| InboxMessage { id: format!("m{n}"), thread_id: "8".into(), sender_id: "8".into(),
                body: "synthetic words".into(), timestamp_ms: 1 + n })
            .collect();
        let expected_checkpoint = store.checkpoint().unwrap();
        store
            .apply_batch(&InboxBatch { account: "7".into(), expected_checkpoint,
                next_checkpoint: format!("c{half}"), messages })
            .unwrap();
    }
    for n in (0..1200u64).step_by(10) {
        store.apply_edit("7", &format!("m{n}"), "8", "synthetic other words", 5_000).unwrap();
    }
    drop(store);
    let mut reader = InboxReader::default();
    let mut runs = Vec::new();
    let mut rows = 0;
    for _ in 0..51 {
        let start = std::time::Instant::now();
        let mut cursor = None::<String>;
        rows = 0;
        loop {
            let page = reader.history_page(&path, "7", "8", cursor.as_deref(), 50).unwrap();
            let ids: Vec<String> = page.messages.iter().map(|m| m.id.clone()).collect();
            rows += ids.len();
            reader.message_details(&path, "7", &ids).unwrap();
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        runs.push(start.elapsed());
    }
    runs.sort();
    println!("{rows} rows in pages of 50 with details: median {:?}, max {:?}", runs[25], runs[50]);
    let _ = std::fs::remove_dir_all(dir);
}
