#![cfg(feature = "sqlite")]

use messenger_core::sqlite::inbox::{InboxStore, ThreadMeta};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-threads-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    fn open(&self) -> InboxStore {
        InboxStore::open(&self.path(), "account-a").unwrap()
    }
    /// A store as created before thread metadata existed (schema version 1).
    fn old(&self) {
        let raw = Connection::open(self.path()).unwrap();
        raw.execute_batch(
            "CREATE TABLE inbox_meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),account TEXT NOT NULL,checkpoint TEXT,revision INTEGER NOT NULL CHECK(revision>=0),last_expected TEXT,last_ids TEXT NOT NULL) STRICT;
             CREATE TABLE inbox_messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,sender_id TEXT NOT NULL,body TEXT NOT NULL,timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0)) STRICT;
             CREATE TABLE inbox_checkpoints(cursor TEXT PRIMARY KEY) STRICT;
             CREATE INDEX inbox_thread_messages ON inbox_messages(thread_id,timestamp_ms,id);
             INSERT INTO inbox_meta VALUES(1,'account-a',NULL,0,NULL,'[]');
             INSERT INTO inbox_messages VALUES('m1','t1','s','hello',5);
             PRAGMA application_id=1296517454;
             PRAGMA user_version=1;",
        )
        .unwrap();
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn meta(id: &str, name: Option<&str>, activity: u64) -> ThreadMeta {
    ThreadMeta {
        thread_id: id.into(),
        name: name.map(str::to_owned),
        kind: 1,
        encrypted: true,
        last_activity_ms: activity,
        unread_count: Some(2),
        has_messages: false,
    }
}
fn tables(path: &std::path::Path) -> i64 {
    Connection::open(path)
        .unwrap()
        .query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='inbox_threads'",
            [],
            |r| r.get(0),
        )
        .unwrap()
}

#[test]
fn fresh_store_has_the_table_and_round_trips_metadata() {
    let db = Database::new();
    let mut store = db.open();
    assert_eq!(tables(&db.path()), 1);
    assert_eq!(store.thread_meta("t1").unwrap(), None);
    assert!(
        store
            .thread_metas("account-a", None, 10)
            .unwrap()
            .threads
            .is_empty()
    );
    let t = meta("t1", Some("Friends"), 10);
    assert_eq!(store.upsert_threads("account-a", &[t.clone()]).unwrap(), 1);
    assert_eq!(store.upsert_threads("account-a", &[t.clone()]).unwrap(), 0);
    assert_eq!(store.thread_meta("t1").unwrap(), Some(t));
    let raw = Connection::open(db.path()).unwrap();
    let version: i64 = raw
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 1);
}

#[test]
fn old_store_migrates_additively_on_writable_open() {
    for existing in [false, true] {
        let db = Database::new();
        db.old();
        assert_eq!(tables(&db.path()), 0);
        let mut store = if existing {
            InboxStore::open_existing(&db.path(), "account-a").unwrap()
        } else {
            db.open()
        };
        assert_eq!(tables(&db.path()), 1);
        assert_eq!(
            store
                .upsert_threads("account-a", &[meta("t1", None, 7)])
                .unwrap(),
            1
        );
        assert_eq!(store.message("m1").unwrap().unwrap().body, "hello");
        drop(store);
        let again = InboxStore::open_existing(&db.path(), "account-a").unwrap();
        assert_eq!(
            again.thread_meta("t1").unwrap().unwrap().last_activity_ms,
            7
        );
        let raw = Connection::open(db.path()).unwrap();
        let version: i64 = raw
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(version, 1);
    }
}

#[test]
fn failed_open_never_migrates_and_foreign_table_is_refused() {
    let db = Database::new();
    db.old();
    assert_eq!(
        InboxStore::open_existing(&db.path(), "account-b")
            .err()
            .unwrap()
            .code(),
        "owner_mismatch"
    );
    assert_eq!(tables(&db.path()), 0);
    Connection::open(db.path())
        .unwrap()
        .execute_batch("CREATE TABLE inbox_threads(x)")
        .unwrap();
    assert_eq!(
        InboxStore::open_existing(&db.path(), "account-a")
            .err()
            .unwrap()
            .code(),
        "schema_unsupported"
    );
}

#[test]
fn read_only_open_of_an_old_store_reads_empty_without_migrating() {
    let db = Database::new();
    db.old();
    let before = fs::read(db.path()).unwrap();
    let store = InboxStore::open_read_only(&db.path(), "account-a").unwrap();
    assert_eq!(store.thread_meta("t1").unwrap(), None);
    let page = store.thread_metas("account-a", None, 10).unwrap();
    assert!(page.threads.is_empty() && page.next_cursor.is_none());
    assert_eq!(store.message("m1").unwrap().unwrap().body, "hello");
    drop(store);
    assert_eq!(fs::read(db.path()).unwrap(), before);
    assert_eq!(tables(&db.path()), 0);
}

#[test]
fn owner_mismatch_is_refused_everywhere() {
    let db = Database::new();
    let mut store = db.open();
    let code = |e: messenger_core::sqlite::StorageError| e.code();
    assert_eq!(
        code(
            store
                .upsert_threads("account-b", &[meta("t1", None, 1)])
                .unwrap_err()
        ),
        "owner_mismatch"
    );
    assert_eq!(
        code(store.thread_metas("account-b", None, 10).unwrap_err()),
        "owner_mismatch"
    );
    assert_eq!(store.thread_meta("t1").unwrap(), None);
}

#[test]
fn bounds_are_enforced_atomically() {
    let db = Database::new();
    let mut store = db.open();
    let ok = meta("t1", Some(&"n".repeat(512)), 1);
    let many: Vec<_> = (0..1001).map(|i| meta(&format!("t{i}"), None, 1)).collect();
    let mut cases = vec![many, vec![meta("", None, 1)], vec![meta("a\nb", None, 1)]];
    cases.push(vec![meta(&"i".repeat(513), None, 1)]);
    cases.push(vec![meta("t2", Some(&"n".repeat(513)), 1)]);
    cases.push(vec![meta("t3", None, u64::MAX)]);
    // A valid entry before an invalid one must not be stored.
    cases.push(vec![ok.clone(), meta("", None, 1)]);
    for case in cases {
        assert_eq!(
            store.upsert_threads("account-a", &case).unwrap_err().code(),
            "input_invalid"
        );
    }
    assert!(
        store
            .thread_metas("account-a", None, 100)
            .unwrap()
            .threads
            .is_empty()
    );
    let exact: Vec<_> = (0..1000).map(|i| meta(&format!("t{i}"), None, 1)).collect();
    assert_eq!(store.upsert_threads("account-a", &exact).unwrap(), 1000);
    assert_eq!(store.upsert_threads("account-a", &[ok.clone()]).unwrap(), 1);
    for limit in [0, 101] {
        assert_eq!(
            store
                .thread_metas("account-a", None, limit)
                .unwrap_err()
                .code(),
            "input_invalid"
        );
    }
    assert_eq!(store.thread_meta("").unwrap_err().code(), "input_invalid");
}

#[test]
fn activity_is_monotonic_and_older_updates_only_fill_a_missing_name() {
    let db = Database::new();
    let mut store = db.open();
    store
        .upsert_threads("account-a", &[meta("t1", None, 100)])
        .unwrap();
    // Older update fills the missing name but keeps newer fields.
    let mut older = meta("t1", Some("Filled"), 50);
    older.kind = 9;
    older.encrypted = false;
    assert_eq!(store.upsert_threads("account-a", &[older]).unwrap(), 1);
    let got = store.thread_meta("t1").unwrap().unwrap();
    assert_eq!(
        (
            got.name.as_deref(),
            got.last_activity_ms,
            got.kind,
            got.encrypted
        ),
        (Some("Filled"), 100, 1, true)
    );
    // Older update cannot replace an existing name.
    assert_eq!(
        store
            .upsert_threads("account-a", &[meta("t1", Some("Other"), 10)])
            .unwrap(),
        0
    );
    assert_eq!(
        store.thread_meta("t1").unwrap().unwrap().name.as_deref(),
        Some("Filled")
    );
    // A newer update without a name keeps the stored one and advances activity.
    let mut newer = meta("t1", None, 200);
    newer.unread_count = None;
    assert_eq!(store.upsert_threads("account-a", &[newer]).unwrap(), 1);
    let got = store.thread_meta("t1").unwrap().unwrap();
    assert_eq!(
        (got.name.as_deref(), got.last_activity_ms, got.unread_count),
        (Some("Filled"), 200, None)
    );
    // Within one call, later entries merge against earlier ones.
    store
        .upsert_threads("account-a", &[meta("t1", None, 300), meta("t1", None, 250)])
        .unwrap();
    assert_eq!(
        store.thread_meta("t1").unwrap().unwrap().last_activity_ms,
        300
    );
}

#[test]
fn pages_order_newest_first_with_id_ties_and_stable_cursors() {
    let db = Database::new();
    let mut store = db.open();
    let all = [("a", 5), ("b", 5), ("c", 5), ("d", 9), ("e", 1), ("f", 5)];
    let rows: Vec<_> = all.iter().map(|(id, at)| meta(id, None, *at)).collect();
    store.upsert_threads("account-a", &rows).unwrap();
    let expected = ["d", "f", "c", "b", "a", "e"];
    let mut seen = Vec::new();
    let mut cursor: Option<String> = None;
    let mut pages = 0;
    loop {
        let page = store
            .thread_metas("account-a", cursor.as_deref(), 2)
            .unwrap();
        pages += 1;
        seen.extend(page.threads.iter().map(|t| t.thread_id.clone()));
        match page.next_cursor {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert_eq!(
        (seen, pages),
        (
            expected.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
            3
        )
    );
    let exact = store.thread_metas("account-a", None, 6).unwrap();
    assert_eq!(exact.threads.len(), 6);
    assert!(exact.next_cursor.is_none());
}

#[test]
fn foreign_cursors_are_rejected() {
    let db = Database::new();
    let mut store = db.open();
    let rows: Vec<_> = (0..4).map(|i| meta(&format!("t{i}"), None, i)).collect();
    store.upsert_threads("account-a", &rows).unwrap();
    let cursor = store
        .thread_metas("account-a", None, 2)
        .unwrap()
        .next_cursor
        .unwrap();
    fn invalid<T>(r: Result<T, messenger_core::sqlite::StorageError>) -> &'static str {
        r.err().unwrap().code()
    }
    // A metadata cursor is not a message-page cursor, and vice versa.
    assert_eq!(
        invalid(store.threads_page("account-a", Some(&cursor), 2)),
        "input_invalid"
    );
    let other = Database::new();
    let mut b = InboxStore::open(&other.path(), "account-b").unwrap();
    b.upsert_threads("account-b", &rows).unwrap();
    assert_eq!(
        invalid(b.thread_metas("account-b", Some(&cursor), 2)),
        "input_invalid"
    );
    let history = format!(r#"["account-a","t1",1,"t1"]"#);
    for bad in [
        history.as_str(),
        "not json",
        r#"["account-a",null,1,"t1"]"#,
        r#"["account-a",{"thread_meta":false},-1,"t1"]"#,
    ] {
        assert_eq!(
            invalid(store.thread_metas("account-a", Some(bad), 2)),
            "input_invalid",
            "{bad}"
        );
    }
    assert_eq!(
        invalid(store.thread_metas("account-a", Some(&"x".repeat(5000)), 2)),
        "input_invalid"
    );
}

#[test]
fn reader_pages_thread_metadata_for_a_live_writer_file() {
    use messenger_core::sqlite::inbox::InboxReader;
    let db = Database::new();
    let mut store = db.open();
    store
        .upsert_threads(
            "account-a",
            &[
                meta("t1", Some("Alpha"), 10),
                meta("t2", None, 30),
                meta("t3", Some("Gamma"), 20),
            ],
        )
        .unwrap();
    let mut reader = InboxReader::default();
    let first = reader.thread_metas_page(&db.path(), "account-a", None, 2).unwrap();
    let ids: Vec<_> = first.threads.iter().map(|t| t.thread_id.as_str()).collect();
    assert_eq!(ids, ["t2", "t3"]);
    assert!(first.threads[0].encrypted && first.threads[0].name.is_none());
    let cursor = first.next_cursor.expect("another page");
    let second = reader
        .thread_metas_page(&db.path(), "account-a", Some(&cursor), 2)
        .unwrap();
    assert_eq!(second.threads.len(), 1);
    assert_eq!(second.threads[0].name.as_deref(), Some("Alpha"));
    assert!(second.next_cursor.is_none());
    // New data written after a read is visible to the next read.
    store.upsert_threads("account-a", &[meta("t4", Some("Delta"), 99)]).unwrap();
    let fresh = reader.thread_metas_page(&db.path(), "account-a", None, 1).unwrap();
    assert_eq!(fresh.threads[0].thread_id, "t4");
    // Another account never reads this file.
    assert!(reader.thread_metas_page(&db.path(), "account-b", None, 1).is_err());
    // An old store without the table lists only its message threads.
    let old = Database::new();
    old.old();
    let listed = reader.thread_metas_page(&old.path(), "account-a", None, 5).unwrap();
    assert_eq!(listed.threads.len(), 1);
    assert!(listed.next_cursor.is_none());
}

#[test]
fn reader_orders_by_the_newer_of_thread_row_and_latest_message() {
    use messenger_core::sqlite::inbox::InboxReader;
    let db = Database::new();
    let mut store = db.open();
    store
        .upsert_threads(
            "account-a",
            &[
                meta("old", Some("Old"), 100),
                meta("quiet", Some("Quiet"), 200),
                meta("live", Some("Live"), 50),
            ],
        )
        .unwrap();
    let raw = Connection::open(db.path()).unwrap();
    // A live push saves messages but never updates the thread row.
    raw.execute_batch(
        "INSERT INTO inbox_messages VALUES('m1','live','s','x',900);
         INSERT INTO inbox_messages VALUES('m2','live','s','y',300);
         INSERT INTO inbox_messages VALUES('m3','old','s','z',150);
         INSERT INTO inbox_messages VALUES('m4','orphan','s','w',500);",
    )
    .unwrap();
    drop(raw);
    let mut reader = InboxReader::default();
    let page = reader.thread_metas_page(&db.path(), "account-a", None, 10).unwrap();
    let seen: Vec<_> = page
        .threads
        .iter()
        .map(|t| (t.thread_id.as_str(), t.last_activity_ms))
        .collect();
    assert_eq!(
        seen,
        [("live", 900), ("orphan", 500), ("quiet", 200), ("old", 150)]
    );
    // Metadata survives; a thread without a row is unnamed and never encrypted.
    assert_eq!(page.threads[0].name.as_deref(), Some("Live"));
    assert!(page.threads[0].encrypted);
    assert!(page.threads[1].name.is_none() && !page.threads[1].encrypted);
    // Keyset paging uses the merged activity.
    let first = reader.thread_metas_page(&db.path(), "account-a", None, 2).unwrap();
    let cursor = first.next_cursor.unwrap();
    let rest = reader
        .thread_metas_page(&db.path(), "account-a", Some(&cursor), 2)
        .unwrap();
    let ids: Vec<_> = rest.threads.iter().map(|t| t.thread_id.as_str()).collect();
    assert_eq!(ids, ["quiet", "old"]);
    assert!(rest.next_cursor.is_none());
    // The plain store API still orders by saved thread activity only.
    let plain = store.thread_metas("account-a", None, 10).unwrap();
    assert_eq!(plain.threads.len(), 3);
    assert_eq!(plain.threads[0].thread_id, "quiet");
}

#[test]
fn reader_lists_message_threads_of_a_store_without_thread_metadata() {
    use messenger_core::sqlite::inbox::InboxReader;
    let db = Database::new();
    db.old();
    let mut reader = InboxReader::default();
    let page = reader.thread_metas_page(&db.path(), "account-a", None, 5).unwrap();
    assert_eq!(page.threads.len(), 1);
    assert_eq!(page.threads[0].thread_id, "t1");
    assert_eq!(page.threads[0].last_activity_ms, 5);
    assert!(page.threads[0].name.is_none());
}

#[test]
fn reader_reports_which_threads_have_saved_messages() {
    use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, InboxReader};
    let db = Database::new();
    let mut store = db.open();
    // Two encrypted rows; only t1 gets a message. A third thread exists only through its message.
    store.upsert_threads("account-a", &[meta("t1", Some("Sealed with text"), 10), meta("t2", Some("Sealed empty"), 20)]).unwrap();
    let message = |id: &str, thread: &str| InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: "s".into(),
        body: "synthetic".into(), timestamp_ms: 5 };
    store.apply_batch(&InboxBatch { account: "account-a".into(), expected_checkpoint: None, next_checkpoint: "c1".into(),
        messages: vec![message("m1", "t1"), message("m2", "t3")] }).unwrap();
    let mut reader = InboxReader::default();
    let page = reader.thread_metas_page(&db.path(), "account-a", None, 10).unwrap();
    let flags: std::collections::BTreeMap<_, _> =
        page.threads.iter().map(|t| (t.thread_id.as_str(), (t.encrypted, t.has_messages))).collect();
    assert_eq!(flags["t1"], (true, true));
    assert_eq!(flags["t2"], (true, false));
    assert_eq!(flags["t3"], (false, true));
    // The flag is derived on read and never written: upserting it changes nothing stored.
    let mut flagged = meta("t2", Some("Sealed empty"), 20);
    flagged.has_messages = true;
    assert_eq!(store.upsert_threads("account-a", &[flagged]).unwrap(), 0);
}

#[test]
fn summaries_follow_the_latest_saved_message_without_moving_the_page_boundary() {
    use messenger_core::sqlite::inbox::{ContactName, InboxBatch, InboxMessage, InboxReader, MessageKind};
    let db = Database::new();
    let mut store = db.open();
    let account = "account-a";
    store.upsert_threads(account, &[meta("chat", Some("Team"), 200), meta("empty", None, 150)]).unwrap();
    store.upsert_contacts(account, &[ContactName { contact_id: "peer".into(), name: Some("Ada".into()) }]).unwrap();
    let message = |id: &str, thread: &str, body: &str| InboxMessage {
        id: id.into(), thread_id: thread.into(), sender_id: "peer".into(), body: body.into(), timestamp_ms: 100,
    };
    store.apply_batch(&InboxBatch {
        account: account.into(), expected_checkpoint: None, next_checkpoint: "c1".into(),
        messages: vec![message("b", "chat", "newest"), message("a", "chat", "older")],
    }).unwrap();
    store.insert_attachment(account, &message("c", "orphan", "caption"), MessageKind::Image).unwrap();
    let mut reader = InboxReader::default();
    let path = db.path();
    assert!(reader.thread_summaries_page(&path, "account-b", None, 2).is_err());
    let page = reader.thread_summaries_page(&path, account, None, 2).unwrap();
    assert_eq!(page.rows[0].thread.thread_id, "chat");
    assert_eq!(page.rows[0].thread.last_activity_ms, 200);
    let latest = page.rows[0].latest.as_ref().unwrap();
    assert_eq!(latest.excerpt, "newest");
    assert_eq!(latest.sender_name.as_deref(), Some("Ada"));
    assert!(page.rows[1].latest.is_none());
    let rest = reader.thread_summaries_page(&path, account, page.next_cursor.as_deref(), 2).unwrap();
    assert_eq!(rest.rows.len(), 1);
    let photo = rest.rows[0].latest.as_ref().unwrap();
    assert_eq!((photo.kind, photo.excerpt.as_str()), (MessageKind::Image, "caption"));
    store.apply_edit(account, "b", "peer", &"🪁".repeat(161), 300).unwrap();
    let edited = reader.thread_summaries_page(&path, account, None, 1).unwrap();
    let latest = edited.rows[0].latest.as_ref().unwrap();
    assert!(latest.edited);
    assert_eq!(latest.excerpt, "🪁".repeat(160) + "…");
    store.apply_unsend(account, "b", "peer").unwrap();
    let removed = reader.thread_summaries_page(&path, account, None, 1).unwrap();
    let latest = removed.rows[0].latest.as_ref().unwrap();
    assert!(latest.unsent && latest.excerpt.is_empty());

    let old = Database::new();
    old.old();
    let legacy = reader.thread_summaries_page(&old.path(), account, None, 1).unwrap();
    assert_eq!(legacy.rows[0].latest.as_ref().unwrap().excerpt, "hello");
}

/// Run in release mode with --ignored --nocapture. Use one process per mode
/// so peak resident memory includes the same setup and only one reader.
#[test]
#[ignore = "manual synthetic inbox timing"]
fn measure_chat_list() {
    use messenger_core::sqlite::inbox::InboxReader;
    use std::time::Instant;

    let summaries = std::env::var_os("CHAT_PREVIEWS").is_some();
    let db = Database::new();
    drop(db.open());
    let path = db.path();
    Connection::open(&path).unwrap().execute_batch(
        "BEGIN;
         WITH RECURSIVE t(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM t WHERE n<1000)
         INSERT INTO inbox_threads SELECT n,'Chat '||n,15,1,n,0,NULL FROM t;
         INSERT INTO inbox_contacts SELECT thread_id,'Name '||thread_id FROM inbox_threads;
         WITH RECURSIVE seq(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM seq WHERE n<50)
         INSERT INTO inbox_messages SELECT thread_id||'-'||n,thread_id,thread_id,
           printf('%0256d',n),n*1000+last_activity_ms FROM inbox_threads CROSS JOIN seq;
         COMMIT;"
    ).unwrap();
    let mut reader = InboxReader::default();
    let mut samples = Vec::new();
    for i in 0..105 {
        let start = Instant::now();
        if summaries {
            let page = reader.thread_summaries_page(&path, "account-a", None, 50).unwrap();
            assert_eq!(page.rows.len(), 50);
            assert_eq!(page.rows[0].latest.as_ref().unwrap().sender_name.as_deref(), Some("Name 1000"));
        } else {
            let page = reader.thread_metas_page(&path, "account-a", None, 50).unwrap();
            assert_eq!(page.threads.len(), 50);
            assert_eq!(page.threads[0].thread_id, "1000");
        }
        if i >= 5 { samples.push(start.elapsed()); }
    }
    samples.sort_unstable();
    println!("previews={summaries} median={:?} p95={:?}", samples[49], samples[94]);
    if let Ok(status) = fs::read_to_string("/proc/self/status") {
        for line in status.lines().filter(|line| line.starts_with("VmHWM:")) { println!("{line}"); }
    }
}

#[test]
fn search_chats_fills_pages_across_nonmatching_heads_and_checks_its_scope() {
    use messenger_core::sqlite::inbox::{ContactName, InboxBatch, InboxMessage, InboxReader, ParticipantChange};
    let db = Database::new();
    let mut store = db.open();
    let owner = "account-a";
    let mut threads: Vec<_> = (0..160).map(|n| meta(&format!("id-{n:03}"),Some("Daily"),1000+n)).collect();
    threads.extend([meta("a",Some("Zoë"),20),meta("b",Some("Project"),20),
                    meta("c",None,10),meta("d",None,1),meta("hidden",Some("Private"),30)]);
    store.upsert_threads(owner,&threads).unwrap();
    let contact = |id:&str, name:&str| ContactName { contact_id:id.into(),name:Some(name.into()) };
    let member = |id:&str, who:&str| ParticipantChange::Add {thread_id:id.into(),contact_id:who.into()};
    store.upsert_contacts(owner,&[contact("person","Zoë 🚲"),contact(owner,"Never match the owner"),
        contact("c","ZÖE"),contact("d","Zoë percent %_")]).unwrap();
    store.apply_participants(owner,&[member("b",owner), member("b","person")]).unwrap();
    let message = |id:&str, thread:&str, body:&str, time| InboxMessage {id:id.into(), thread_id:thread.into(),
        sender_id:"friend".into(),body:body.into(),timestamp_ms:time};
    store.apply_batch(&InboxBatch {account:owner.into(),expected_checkpoint:None,next_checkpoint:"search".into(),
        messages:vec![message("m0","hidden","old Zoë",1),message("m1","hidden","removed Zoë",2),
            message("m2","orphan","latest Zoë",14),message("m3","c",&("🚲".repeat(160)+"Zoë"),10)]}).unwrap();
    store.apply_unsend(owner,"m1","friend").unwrap();
    // The account wrote last in "hidden": its own name must not find every such chat.
    let own=InboxMessage {sender_id:owner.into(),..message("m4","hidden","mine",40)};
    store.apply_batch(&InboxBatch {account:owner.into(),expected_checkpoint:Some("search".into()),
        next_checkpoint:"search2".into(),messages:vec![own]}).unwrap();
    let mut reader=InboxReader::default();
    let path=db.path();
    let query="  ZOË ";
    let hits=reader.search_chats(&path,owner,query,None,2).unwrap();
    assert_eq!(hits.rows.iter().map(|x| x.thread.thread_id.as_str()).collect::<Vec<_>>(), vec!["b","a"]);
    assert_eq!(hits.rows[0].thread.name.as_deref(),Some("Project"));
    let cursor=hits.next_cursor.as_deref().unwrap();
    let rest=reader.search_chats(&path,owner,query,Some(cursor),2).unwrap();
    assert_eq!(rest.rows.iter().map(|x|x.thread.thread_id.as_str()).collect::<Vec<_>>(), vec!["orphan","d"]);
    assert!(rest.next_cursor.is_none());
    assert!(reader.search_chats(&path,"wrong",query,None,2).is_err());
    for invalid in ["zoë","  ","unknown",&"a".repeat(513)] {
        assert!(reader.search_chats(&path,owner,invalid,Some(cursor),10).is_err());
    }
    assert!(reader.search_chats(&path,owner,query,None,101).is_err());
    assert!(reader.thread_summaries_page(&path,owner,Some(cursor),2).is_err());
    let unfiltered=reader.thread_summaries_page(&path,owner,None,2).unwrap();
    assert!(reader.search_chats(&path,owner,query,unfiltered.next_cursor.as_deref(),2).is_err());
    assert_eq!(reader.search_chats(&path,owner,"%_",None,2).unwrap().rows[0].thread.thread_id,"d");
    assert_eq!(reader.search_chats(&path,owner,"MINE",None,2).unwrap().rows[0].thread.thread_id,"hidden");
    for no_match in ["never match the owner", "old Zoë", "removed Zoë", "Daily' OR 1=1"] {
        let page=reader.search_chats(&path,owner,no_match,None,20).unwrap();
        assert!(page.rows.is_empty() && page.next_cursor.is_none());
    }
    let mut ids=Vec::new();
    let mut cursor=None;
    loop {
        let page=reader.search_chats(&path,owner,"daily",cursor.as_deref(),13).unwrap();
        ids.extend(page.rows.into_iter().map(|r|r.thread.thread_id));
        cursor=page.next_cursor;
        if cursor.is_none() {break;}
    }
    assert_eq!(ids,(0..160).rev().map(|n|format!("id-{n:03}")).collect::<Vec<_>>());
    let old=Database::new();
    old.old();
    assert_eq!(reader.search_chats(&old.path(),owner,"HELLO",None,1).unwrap().rows[0].thread.thread_id,"t1");
}
