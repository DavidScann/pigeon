#![cfg(feature = "sqlite")]
//! Compare the original three reads with one checked conversation snapshot.
//! The fixture and every result are synthetic. No app or network access.

use messenger_core::sqlite::inbox::{ConversationPage, InboxReader, InboxStore, PageRequest};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

const OWNER: &str = "owner";
const THREAD: &str = "room";

struct Fixture(PathBuf);
impl Fixture {
    fn new(n: i64) -> Self {
        let dir = std::env::temp_dir().join(format!("inbox-projection-{}-{n}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("data.sqlite");
        drop(InboxStore::open(&path, OWNER).unwrap());
        let db = Connection::open(&path).unwrap();
        db.execute_batch(&format!(
            "BEGIN;
            INSERT INTO inbox_threads VALUES('room','Room',1,0,{n},0,NULL);
            INSERT INTO inbox_contacts VALUES('peer','Peer'),('owner','Self');
            INSERT INTO inbox_participants VALUES('room','peer'),('room','owner');
            WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<{n})
            INSERT INTO inbox_messages SELECT 'm'||i,'room',CASE WHEN i%2=0 THEN 'owner' ELSE 'peer' END,
                printf('%0256d',i),i FROM seq;
            INSERT INTO inbox_replies SELECT id,'m'||(timestamp_ms-1) FROM inbox_messages WHERE timestamp_ms%5=0;
            INSERT INTO inbox_message_state SELECT id,0,123,0 FROM inbox_messages WHERE timestamp_ms%7=0;
            INSERT INTO inbox_reactions SELECT id,'peer','👍',timestamp_ms FROM inbox_messages WHERE timestamp_ms%4=0;
            INSERT INTO inbox_read_state VALUES('room',0,'m{n}','peer');
            COMMIT;"
        )).unwrap();
        Self(path)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

fn separate(
    reader: &mut InboxReader,
    path: &Path,
    request: PageRequest<'_>,
    cursor: Option<&str>,
    limit: usize,
) -> ConversationPage {
    let page = reader
        .page_with_activity(path, OWNER, request, cursor, limit)
        .unwrap();
    let mut senders = Vec::new();
    for m in &page.received.messages {
        if !senders.contains(&m.sender_id) {
            senders.push(m.sender_id.clone());
        }
    }
    let contacts = reader.contact_names(path, OWNER, &senders).unwrap();
    // The joined page names senders by message, since a name can differ by chat.
    let names = page
        .received
        .messages
        .iter()
        .filter_map(|m| Some((m.id.clone(), contacts.get(&m.sender_id)?.clone())))
        .collect();
    let ids: Vec<_> = page
        .received
        .messages
        .iter()
        .map(|m| m.id.clone())
        .collect();
    let details = reader.message_details(path, OWNER, &ids).unwrap();
    ConversationPage {
        page,
        names,
        details,
        polls: Default::default(),
    }
}

fn compare(a: ConversationPage, b: ConversationPage) {
    assert_eq!(a.page.received, b.page.received);
    assert_eq!(a.page.activity.unwrap(), b.page.activity.unwrap());
    assert_eq!(
        a.page.previews.transpose().unwrap(),
        b.page.previews.transpose().unwrap()
    );
    assert_eq!(a.names, b.names);
    assert_eq!(a.details, b.details);
}

#[test]
fn projection_matches_history_search_anchors_and_directional_pages() {
    use PageRequest::*;
    let fixture = Fixture::new(200);
    let path = fixture.0.as_path();
    let mut reader = InboxReader::default();
    for request in [
        Threads,
        History(THREAD),
        FromMessage {
            thread: THREAD,
            id: "m75",
        },
        Search("0"),
        ThreadSearch {
            thread: THREAD,
            query: "0",
        },
    ] {
        let joined = reader
            .conversation_page(path, OWNER, request, None, 50)
            .unwrap();
        let next = joined.page.received.next_cursor.clone();
        let newer = joined.page.received.newer_cursor.clone();
        compare(separate(&mut reader, path, request, None, 50), joined);
        if let Some(cursor) = next.as_deref() {
            let continuation = if matches!(request, FromMessage { .. }) {
                History(THREAD)
            } else {
                request
            };
            compare(
                separate(&mut reader, path, continuation, Some(cursor), 50),
                reader
                    .conversation_page(path, OWNER, continuation, Some(cursor), 50)
                    .unwrap(),
            );
        }
        if let Some(cursor) = newer.as_deref() {
            compare(
                separate(&mut reader, path, Newer(THREAD), Some(cursor), 50),
                reader
                    .conversation_page(path, OWNER, Newer(THREAD), Some(cursor), 50)
                    .unwrap(),
            );
        }
    }
    assert!(
        reader
            .conversation_page(path, "wrong", History(THREAD), None, 50)
            .is_err()
    );
    assert!(
        reader
            .conversation_page(path, OWNER, Newer(THREAD), None, 50)
            .is_err()
    );
    assert!(
        reader
            .conversation_page(path, OWNER, History(THREAD), None, 101)
            .is_err()
    );
    let history = reader
        .conversation_page(path, OWNER, History(THREAD), None, 100)
        .unwrap();
    assert!(history.details["m200"].seen);
    assert!(history.details["m200"].reply.is_some());
    assert_eq!(history.details["m200"].reaction_summary(), "👍 1");
}

#[test]
#[ignore = "manual release-mode synthetic timing, both paths in alternating order"]
fn measure_conversation_projection() {
    let db = Fixture::new(50_000);
    let mut readers = [InboxReader::default(), InboxReader::default()];
    let path = db.0.as_path();
    let mut samples = [Vec::new(), Vec::new()];
    for i in 0..210 {
        let mut results = Vec::new();
        for mode in [i % 2, 1 - i % 2] {
            let reader = &mut readers[mode];
            let start = Instant::now();
            let page = if mode == 0 {
                separate(reader, path, PageRequest::History(THREAD), None, 50)
            } else {
                reader
                    .conversation_page(path, OWNER, PageRequest::History(THREAD), None, 50)
                    .unwrap()
            };
            let elapsed = start.elapsed().as_nanos();
            if i >= 10 {
                samples[mode].push(elapsed);
            }
            assert_eq!(page.page.received.messages.len(), 50);
            assert!(page.details["m50000"].seen);
            results.push(page);
        }
        compare(results.pop().unwrap(), results.pop().unwrap());
    }
    for (name, mut times) in ["separate", "combined"].into_iter().zip(samples) {
        println!("{name}_ns={times:?}");
        times.sort_unstable();
        println!(
            "{name} median_ns={} p95_ns={}",
            (times[99] + times[100]) / 2,
            times[189]
        );
    }
}
