#![cfg(feature = "sqlite")]
//! Compare equivalent visible-head search results with repeated ordinary
//! list paging and with a single filtered read. Local synthetic SQLite only.
use messenger_core::sqlite::inbox::{InboxReader, InboxStore, ThreadSummary};
use rusqlite::Connection;
use std::{fs, path::PathBuf, time::Instant};

const OWNER: &str = "owner";

struct Fixture(PathBuf);

impl Fixture {
    fn new(threads: usize, per_thread: usize) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "messengpui-search-{}-{threads}-{per_thread}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        drop(InboxStore::open(&path, OWNER).unwrap());
        Connection::open(&path).unwrap().execute_batch(&format!(
            "BEGIN;
             WITH RECURSIVE t(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM t WHERE i<{threads})
             INSERT INTO inbox_threads SELECT printf('thread-%04d',i),
                CASE WHEN i%4=0 THEN 'Chat '||i ELSE NULL END,15,1,i,0,NULL FROM t;
             INSERT INTO inbox_contacts SELECT 'p'||rowid,'Contact '||rowid FROM inbox_threads;
             INSERT INTO inbox_participants SELECT thread_id,'p'||rowid FROM inbox_threads;
             INSERT INTO inbox_participants SELECT thread_id,'owner' FROM inbox_threads;
             WITH RECURSIVE m(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM m WHERE i<{per_thread})
             INSERT INTO inbox_messages SELECT t.thread_id||':'||i,t.thread_id,'p'||t.rowid,
                 CASE WHEN i={per_thread} AND t.rowid%51=0 THEN 'fixture 🚲' ELSE printf('%0256d',i) END,
                 (t.rowid+1)/3 FROM inbox_threads t CROSS JOIN m;
             COMMIT;"
        )).unwrap();
        Self(path)
    }

    fn page(&self, reader: &mut InboxReader, query: &str, single: bool) -> Vec<ThreadSummary> {
        if single {
            return reader
                .search_chats(&self.0, OWNER, query, None, 50)
                .unwrap()
                .rows;
        }
        let needle = query.to_lowercase();
        let matches = |s: &str| s.to_lowercase().contains(&needle);
        let mut results = vec![];
        let mut next = None;
        loop {
            let page = reader
                .thread_summaries_page(&self.0, OWNER, next.as_deref(), 50)
                .unwrap();
            for row in page.rows {
                if matches(&row.thread.thread_id)
                    || row.thread.name.as_deref().is_some_and(matches)
                    || row.latest.as_ref().is_some_and(|p| {
                        matches(&p.sender_id)
                            || p.sender_name.as_deref().is_some_and(matches)
                            || matches(&p.excerpt)
                    })
                {
                    results.push(row);
                    if results.len() == 50 {
                        return results;
                    }
                }
            }
            next = page.next_cursor;
            if next.is_none() {
                return results;
            }
        }
    }

    fn pair(&self, readers: &mut [InboxReader; 2], query: &str, order: usize) -> [u128; 2] {
        let mut times = [0; 2];
        let mut results = [vec![], vec![]];
        for index in [order % 2, 1 - order % 2] {
            let started = Instant::now();
            results[index] = self.page(&mut readers[index], query, index == 1);
            times[index] = started.elapsed().as_nanos();
        }
        let [left, right] = results;
        assert_eq!(left.len(), right.len());
        for (a, b) in left.into_iter().zip(right) {
            assert_eq!(a.thread, b.thread);
            let summary = |row: ThreadSummary| {
                row.latest.map(|p| {
                    (
                        p.sender_id,
                        p.sender_name,
                        p.excerpt,
                        p.kind,
                        p.edited,
                        p.unsent,
                    )
                })
            };
            assert_eq!(summary(a), summary(b));
        }
        times
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(self.0.parent().unwrap());
    }
}

#[test]
fn search_returns_the_same_rows_as_visiting_all_visible_heads() {
    let fixture = Fixture::new(200, 5);
    let mut readers = [InboxReader::default(), InboxReader::default()];
    for (i, query) in [
        "no matches",
        "Chat 4",
        "Contact",
        "Contact 1",
        "🚲",
        "Thread-0001",
        "p17",
    ]
    .iter()
    .enumerate()
    {
        fixture.pair(&mut readers, query, i);
    }
}

#[test]
#[ignore = "manual paired host measurements on 1,000 chats"]
fn measure_chat_search() {
    let fixture = Fixture::new(1000, 50);
    let mut readers = [InboxReader::default(), InboxReader::default()];
    for (case, query) in [
        ("dense", "contact"),
        ("sparse", "🚲"),
        ("oldest", "Thread-0001"),
        ("none", "nonexistent"),
    ] {
        for i in 0..30 {
            let [paging, single] = fixture.pair(&mut readers, query, i);
            if i >= 5 {
                println!("pair,{case},{},{paging},{single}", i - 5);
            }
        }
    }
}
