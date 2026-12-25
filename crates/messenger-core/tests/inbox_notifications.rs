#![cfg(feature = "sqlite")]
//! Compare checked notification reads on an identical database with and without the optional index.
//! This measures host SQLite work only. No device, notification manager, sync or network is involved.
use messenger_core::sqlite::inbox::{AfterMessage, AfterRow, InboxReader, InboxStore};
use rusqlite::Connection;
use std::{fs, path::PathBuf, time::Instant};

struct Pair {
    raw: PathBuf,
    indexed: PathBuf,
    build_ns: u128,
}

impl Pair {
    fn new(count: i64) -> Self {
        let dir = std::env::temp_dir().join(format!("notify-pair-{}-{count}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let raw = dir.join("before.sqlite");
        let indexed = dir.join("after.sqlite");
        drop(InboxStore::open(&raw, "owner").unwrap());
        let db = Connection::open(&raw).unwrap();
        db.execute_batch(&format!(
            "BEGIN;
             INSERT INTO inbox_contacts VALUES ('peer','Other'),('owner','You');
             WITH RECURSIVE t(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM t WHERE i<1000)
             INSERT INTO inbox_threads SELECT 't'||i,'Chat '||i,1,0,i,0,NULL FROM t;
             WITH RECURSIVE m(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM m WHERE i<{count})
             INSERT INTO inbox_messages SELECT printf('mid.%018d',i), 't'||(1+i%1000),
                 CASE WHEN i%3=0 THEN 'owner' ELSE 'peer' END,printf('%0256d',i),i/2 FROM m;
             INSERT INTO inbox_message_state SELECT id,1,NULL,0 FROM inbox_messages WHERE rowid%7=0;
             INSERT OR REPLACE INTO inbox_message_state SELECT id,0,NULL,1 FROM inbox_messages WHERE rowid%13=0;
             UPDATE inbox_messages SET body='' WHERE rowid%13=0;
             COMMIT;"
        )).unwrap();
        drop(db);
        fs::copy(&raw, &indexed).unwrap();
        let mut writer = InboxStore::open_existing(&indexed, "owner").unwrap();
        let start = Instant::now();
        writer.prepare_notifications("owner").unwrap();
        let build_ns = start.elapsed().as_nanos();
        Self {
            raw,
            indexed,
            build_ns,
        }
    }

    fn compare(
        &self,
        iteration: usize,
        after: AfterMessage<'_>,
        readers: &mut [InboxReader; 2],
    ) -> [u128; 2] {
        let mut elapsed = [0, 0];
        let mut previous = None;
        for i in [iteration % 2, 1 - iteration % 2] {
            let path = if i == 0 { &self.raw } else { &self.indexed };
            let start = Instant::now();
            let rows = readers[i]
                .incoming_after(path, "owner", after, "owner", 20)
                .unwrap();
            elapsed[i] = start.elapsed().as_nanos();
            if let Some(first) = previous.as_ref() {
                assert_eq!(first, &rows);
            } else {
                previous = Some(rows);
            }
        }
        elapsed
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.raw.parent().unwrap());
    }
}

#[test]
fn notification_index_preserves_every_message_and_cursor_tie() {
    let pair = Pair::new(200);
    let mut readers = [InboxReader::default(), InboxReader::default()];
    for i in 0..=105 {
        pair.compare(
            i,
            AfterMessage {
                timestamp_ms: i as u64,
                id: &format!("mid.{:018}", i * 2),
            },
            &mut readers,
        );
    }
}

#[test]
#[ignore = "manual paired host measurements on 50,000 synthetic rows"]
fn measure_notification_reads() {
    let pair = Pair::new(50_000);
    let mut readers = [InboxReader::default(), InboxReader::default()];
    let bytes = |path: &PathBuf| fs::metadata(path).unwrap().len();
    println!(
        "index,{},{},{}",
        bytes(&pair.raw),
        bytes(&pair.indexed),
        pair.build_ns
    );
    for (case, timestamp_ms) in [("idle", 25_001), ("recent", 24_980), ("backlog", 0)] {
        for i in 0..60 {
            let [before, after] = pair.compare(
                i,
                AfterMessage {
                    timestamp_ms,
                    id: "",
                },
                &mut readers,
            );
            if i >= 10 {
                println!("pair,{case},{},{before},{after}", i - 10);
            }
        }
    }
}

impl Pair {
    // Pick up to six recent incoming messages in each of 44 chats,
    // honoring the fixture's sender and unsend rules.
    fn posted(&self) -> Vec<String> {
        let db = Connection::open(&self.indexed).unwrap();
        let mut q=db.prepare(
            "SELECT id FROM (SELECT m.id,m.thread_id,
             row_number() OVER (PARTITION BY m.thread_id ORDER BY m.timestamp_ms DESC,m.id DESC) AS n
             FROM inbox_messages m LEFT JOIN inbox_message_state s ON m.id=s.message_id
             WHERE m.sender_id<>'owner' AND coalesce(s.unsent,0)=0 AND m.timestamp_ms<=24980)
             WHERE n<=6 ORDER BY thread_id,n DESC LIMIT 264"
        ).unwrap();
        q.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    fn compare_snapshot(
        &self,
        i: usize,
        readers: &mut [InboxReader; 2],
        ids: &[String],
        previews: bool,
        after_ms: u64,
    ) -> [u128; 2] {
        use messenger_core::sqlite::inbox::{MessageKind, NoticeSnapshot};
        let mut elapsed = [0, 0];
        let mut results = Vec::new();
        for n in [i % 2, 1 - i % 2] {
            let reader = &mut readers[n];
            let after = AfterMessage {
                timestamp_ms: after_ms,
                id: "",
            };
            let start = Instant::now();
            let mut snapshot = if n == 0 {
                let mut active = Vec::new();
                for chunk in ids.chunks(50) {
                    active.extend(
                        reader
                            .active_incoming(&self.indexed, "owner", chunk)
                            .unwrap(),
                    );
                }
                let incoming = reader
                    .incoming_after(&self.indexed, "owner", after, "owner", 20)
                    .unwrap();
                NoticeSnapshot { active, incoming, head: 0 }
            } else {
                reader
                    .notice_snapshot(&self.indexed, "owner", ids, AfterRow { row: 0, since_ms: after_ms }, 20, previews)
                    .unwrap()
            };
            elapsed[n] = start.elapsed().as_nanos();
            // The old Android code discarded these fields after the query.
            if !previews && n == 0 {
                for row in snapshot.incoming.iter_mut().chain(&mut snapshot.active) {
                    row.title = None;
                    row.sender_name = None;
                    row.body.clear();
                    row.kind = MessageKind::Text;
                    row.encrypted = false;
                }
            }
            results.push((snapshot.active, snapshot.incoming));
        }
        assert_eq!(results[0], results[1]);
        elapsed
    }
}

#[test]
fn combined_notices_match_posted_pages_and_new_rows_with_both_privacy_settings() {
    let pair = Pair::new(4_000);
    let active = pair.posted();
    assert_eq!(active.len(), 264);
    let mut readers = [InboxReader::default(), InboxReader::default()];
    for n in [0, 1, 6, 50, 51, 200, 264] {
        for previews in [true, false] {
            pair.compare_snapshot(n, &mut readers, &active[..n], previews, 1990);
        }
    }
}

#[test]
#[ignore = "paired warm notification queries on a synthetic host inbox"]
fn measure_notice_snapshot() {
    let pair = Pair::new(50_000);
    let active = pair.posted();
    assert_eq!(active.len(), 264);
    let mut readers = [InboxReader::default(), InboxReader::default()];
    for (case, count, previews, after_ms) in [
        ("idle", 0, true, 25_001),
        ("single", 6, true, 25_001),
        ("arrivals", 48, true, 24_981),
        ("full", 264, true, 24_981),
        ("hidden", 264, false, 24_981),
    ] {
        for i in 0..60 {
            let [separate, combined] =
                pair.compare_snapshot(i, &mut readers, &active[..count], previews, after_ms);
            if i >= 10 {
                println!("snapshot,{case},{},{separate},{combined}", i - 10);
            }
        }
    }
}
