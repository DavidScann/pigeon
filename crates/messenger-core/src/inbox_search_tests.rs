use super::*;
use crate::sqlite::inbox::{InboxStore, PageRequest};
use rusqlite::StatementStatus;

fn fixture(threads: usize, count: usize) -> Connection {
    let db = Connection::open_in_memory().unwrap();
    db.execute_batch(INBOX_SCHEMA).unwrap();
    db.execute_batch(
        "PRAGMA user_version=1;
        INSERT INTO inbox_meta VALUES(1,'owner',NULL,0,NULL,'[]');",
    )
    .unwrap();
    db.execute(
        "WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<?1)
            INSERT INTO inbox_messages SELECT printf('%05d🪐',i),printf('🌱 ''%d',i%?2),'sender',
            CASE WHEN i%823=0 THEN 'rare' WHEN i%83=0 THEN 'A'||char(0)||'İΔ' ELSE 'other' END,
            ((i*491)%4093)/73 FROM seq",
        params![count as i64, threads as i64],
    )
    .unwrap();
    db
}

#[test]
fn search_complete_pages_match_the_original_order_and_snapshot() {
    for n in [1, 2, 7, MAX_THREADS, MAX_THREADS + 1, 1000] {
        let mut db = fixture(n, 4096);
        let tx = db.transaction().unwrap();
        assert!(standard_order(&tx).unwrap());
        assert_eq!(
            indexed_threads(&tx).unwrap().len(),
            if n <= MAX_THREADS { n } else { 0 }
        );
        let mut all = tx
            .prepare(
                "SELECT id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages
                                  ORDER BY timestamp_ms DESC,id DESC",
            )
            .unwrap();
        let mut rows = all.query([]).unwrap();
        let mut expected = Vec::new();
        while let Some(row) = rows.next().unwrap() {
            expected.push(MessageRef::checked_row(row).unwrap().into_owned());
        }
        drop(rows);
        for (query, limit) in [
            ("  a\0i\u{307}δ  ", 7),
            ("rare", 1),
            ("other", 100),
            ("absent", 91),
        ] {
            let needle = query.trim().to_lowercase();
            let matches: Vec<_> = expected
                .iter()
                .filter(|m| m.body.to_lowercase().contains(&needle))
                .collect();
            let mut cursor = None;
            let mut offset = 0;
            loop {
                let page = InboxStore::page_in_transaction(
                    &tx,
                    "owner",
                    PageRequest::Search(query),
                    cursor.as_deref(),
                    limit,
                )
                .unwrap();
                let end = (offset + limit).min(matches.len());
                assert!(
                    page.messages
                        .iter()
                        .eq(matches[offset..end].iter().copied()),
                    "wrong page at {n} threads, {query:?} offset {offset}"
                );
                assert_eq!(page.next_cursor.is_some(), end < matches.len());
                assert!(page.newer_cursor.is_none());
                if end == matches.len() {
                    break;
                }
                let token = page.next_cursor.unwrap();
                let parsed: serde_json::Value = serde_json::from_str(&token).unwrap();
                assert_eq!(parsed[2], 4096);
                assert_eq!(parsed[3], matches[end - 1].id);
                if offset == 0 {
                    // Extra threads can change the query plan between pages. They
                    // must never change the contents of an existing result set.
                    tx.execute(
                        "INSERT INTO inbox_messages VALUES ('late','new','sender',?1,10)",
                        [query],
                    )
                    .unwrap();
                }
                cursor = Some(token);
                offset = end;
            }
            tx.execute("DELETE FROM inbox_messages WHERE id='late'", [])
                .unwrap();
        }
    }
}

#[test]
fn boundary_and_out_of_order_damage_preserve_lookahead_validation() {
    for n in [2, MAX_THREADS + 1] {
        let db = fixture(n, 1200);
        db.execute_batch(
            "UPDATE inbox_messages SET timestamp_ms=0, body='skip';
                UPDATE inbox_messages SET body='match' WHERE rowid IN (689,688,687,300,299);",
        )
        .unwrap();
        let read = |limit| {
            let mut out = Vec::new();
            let more = collect(&db, 1200, None, &Needle::new("match"), &Default::default(), limit, &mut out)?;
            Ok::<_, StorageError>((out.into_iter().map(|m| m.id).collect::<Vec<_>>(), more))
        };
        assert_eq!(read(1).unwrap(), (vec!["00689🪐".into()], true));
        assert_eq!(
            read(3).unwrap(),
            (
                vec!["00689🪐".into(), "00688🪐".into(), "00687🪐".into()],
                true
            )
        );
        assert!(!read(5).unwrap().1);
        db.execute("UPDATE inbox_messages SET sender_id='' WHERE rowid=299", [])
            .unwrap();
        // The invalid row is scanned early by rowid. It only matters after
        // the fourth valid match when the user actually needs that lookahead.
        assert_eq!(read(3).unwrap().0.len(), 3);
        assert_eq!(read(4).unwrap_err().code(), "input_invalid");
        db.execute("UPDATE inbox_messages SET sender_id='' WHERE rowid=688", [])
            .unwrap();
        assert_eq!(read(1).unwrap_err().code(), "input_invalid");
        db.execute("DROP INDEX inbox_thread_messages", []).unwrap();
        assert!(!standard_order(&db).unwrap());
        assert_eq!(read(1).unwrap_err().code(), "input_invalid");
    }
}

#[test]
fn dense_first_and_deep_pages_seek_on_the_thread_index() {
    let db = fixture(2, 8192);
    db.execute("UPDATE inbox_messages SET timestamp_ms=1", [])
        .unwrap();
    let threads = indexed_threads(&db).unwrap();
    assert_eq!(threads.len(), 2);
    let mut probe = db.prepare(THREAD_IDS).unwrap();
    assert_eq!(
        probe
            .query([65])
            .unwrap()
            .mapped(|r| r.get::<_, Option<String>>(0))
            .count(),
        3
    );
    assert!(probe.get_status(StatementStatus::VmStep) < 500);
    for anchor in [None, Some("00060🪐")] {
        let mut stmt = db.prepare(&keys(2, anchor.is_some())).unwrap();
        let mut rows = stmt
            .query(params![8192, 1, anchor, threads[0], threads[1]])
            .unwrap();
        for _ in 0..51 {
            assert!(rows.next().unwrap().is_some());
        }
        drop(rows);
        assert_eq!(stmt.get_status(StatementStatus::Sort), 0);
        assert!(stmt.get_status(StatementStatus::VmStep) < 5000);
    }
}
