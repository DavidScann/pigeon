#![cfg(feature = "sqlite")]

use messenger_core::sqlite::inbox::{
    BatchDisposition, InboxBatch, InboxMessage, InboxReader, InboxRecord::{NoOp, Text}, InboxStore,
    RecordDisposition::{AlreadyProcessed, Applied, Gap},
};
use rusqlite::Connection;
use std::{fs, path::PathBuf, sync::atomic::{AtomicU64, Ordering}};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("messenger-inbox-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf { self.0.join("inbox.sqlite") }
    fn open(&self) -> InboxStore { InboxStore::open(&self.path(), "account-a").unwrap() }
}
impl Drop for Database { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); } }
fn message(id: &str) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: "thread:opaque".into(), sender_id: "sender:opaque".into(), body: format!("body {id}"), timestamp_ms: 100 }
}
fn batch(expected: Option<&str>, next: &str, ids: &[&str]) -> InboxBatch {
    InboxBatch { account: "account-a".into(), expected_checkpoint: expected.map(str::to_owned), next_checkpoint: next.into(), messages: ids.iter().map(|id| message(id)).collect() }
}

#[test]
fn existing_writer_never_creates_a_database_or_disturbs_orphan_sidecars() {
    let db = Database::new();
    let open = |path: &std::path::Path| InboxStore::open_existing(path, "account-a").err().unwrap().code();
    assert_eq!(open(&db.path()), "storage_error");
    assert_eq!(open(&db.0.join("missing/inbox.sqlite")), "storage_error");
    assert_eq!(open(&db.0), "input_invalid");
    assert_eq!(fs::read_dir(&db.0).unwrap().count(), 0);
    for suffix in ["-journal", "-wal", "-shm"] {
        let db = Database::new();
        let sidecar = db.0.join(format!("inbox.sqlite{suffix}"));
        fs::write(&sidecar, b"recovery bytes").unwrap();
        assert_eq!(open(&db.path()), "storage_recovery_required");
        assert!(!db.path().exists());
        assert_eq!(fs::read(&sidecar).unwrap(), b"recovery bytes");
        assert_eq!(fs::read_dir(&db.0).unwrap().count(), 1);
    }
}

#[cfg(unix)]
#[test]
fn existing_writer_rejects_sqlites_read_only_fallback() {
    use std::os::unix::fs::PermissionsExt;
    let db = Database::new();
    drop(db.open());
    fs::set_permissions(db.path(), fs::Permissions::from_mode(0o400)).unwrap();
    // Privileged users can still write this file, so no fallback occurs.
    if fs::OpenOptions::new().write(true).open(db.path()).is_err() {
        let original = fs::read(db.path()).unwrap();
        InboxStore::open_read_only(&db.path(), "account-a").unwrap();
        assert_eq!(InboxStore::open_existing(&db.path(), "account-a").err().unwrap().code(), "storage_error");
        assert_eq!(fs::read(db.path()).unwrap(), original);
    }
}

#[cfg(unix)]
#[test]
fn existing_writer_refuses_file_symlinks_and_accepts_parent_aliases() {
    use std::os::unix::fs::symlink;
    let db = Database::new();
    let alias = db.0.join("alias.sqlite");
    symlink(db.path(), &alias).unwrap();
    let open_alias = || InboxStore::open_existing(&alias, "account-a").err().unwrap().code();
    assert_eq!(open_alias(), "input_invalid");
    assert!(!db.path().exists());
    drop(db.open());
    let original = fs::read(db.path()).unwrap();
    assert_eq!(open_alias(), "input_invalid");
    assert_eq!(fs::read(db.path()).unwrap(), original);
    let parent = db.0.join("data");
    symlink(&db.0, &parent).unwrap();
    InboxStore::open_existing(&parent.join("inbox.sqlite"), "account-a").unwrap()
        .apply_batch(&batch(None, "first", &["same-file"])).unwrap();
    assert_eq!(db.open().message("same-file").unwrap(), Some(message("same-file")));
}

#[test]
fn existing_writer_preserves_uncheckpointed_wal_and_hot_rollback_snapshots() {
    let snapshot = |db: &Database| {
        ["", "-journal", "-wal", "-shm"].map(|suffix| {
            fs::read(db.0.join(format!("inbox.sqlite{suffix}"))).ok()
        })
    };
    for sidecars in [&["-wal"][..], &["-wal", "-shm"], &["-journal"]] {
        let source = Database::new();
        let copy = Database::new();
        drop(source.open());
        let connection = Connection::open(source.path()).unwrap();
        if sidecars.contains(&"-wal") {
            connection.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;
                UPDATE inbox_meta SET revision=3").unwrap();
        } else {
            // Spill uncommitted data to force a hot journal in the copy.
            connection.execute_batch("PRAGMA cache_size=5; PRAGMA cache_spill=1; PRAGMA synchronous=FULL;
                BEGIN IMMEDIATE; UPDATE inbox_meta SET revision=3;
                INSERT INTO inbox_messages VALUES('a','t','s',CAST(zeroblob(1048576) AS TEXT),88)").unwrap();
        }
        fs::copy(source.path(), copy.path()).unwrap();
        for suffix in sidecars {
            let name = format!("inbox.sqlite{suffix}");
            assert!(fs::copy(source.0.join(&name), copy.0.join(&name)).unwrap() > 0);
        }
        drop(connection);
        let before = snapshot(&copy);
        for owner in ["account-a", "account-b"] {
            let refusal = InboxStore::open_existing(&copy.path(), owner).err().unwrap();
            assert_eq!(refusal.code(), "storage_recovery_required");
            assert!(snapshot(&copy) == before, "changed snapshot with {sidecars:?}");
        }
    }
}

#[test]
fn existing_writer_can_retry_after_an_active_delete_journal_is_gone() {
    let db = Database::new();
    drop(db.open());
    let connection = Connection::open(db.path()).unwrap();
    connection.execute_batch("BEGIN IMMEDIATE; UPDATE inbox_meta SET revision=3").unwrap();
    let open = || InboxStore::open_existing(&db.path(), "account-a");
    assert_eq!(open().err().unwrap().code(), "storage_recovery_required");
    connection.execute_batch("ROLLBACK").unwrap();
    let mut writer = open().unwrap();
    assert_eq!(writer.apply_batch(&batch(None, "first", &["a"])).unwrap().revision, 1);
}

#[cfg(unix)]
#[test]
fn existing_writer_refuses_dangling_recovery_symlinks() {
    use std::os::unix::fs::symlink;
    let db = Database::new();
    drop(db.open());
    let original = fs::read(db.path()).unwrap();
    for suffix in ["-journal", "-wal", "-shm"] {
        let sidecar = db.0.join(format!("inbox.sqlite{suffix}"));
        symlink("missing", &sidecar).unwrap();
        let refusal = InboxStore::open_existing(&db.path(), "account-a").err().unwrap();
        assert_eq!(refusal.code(), "storage_recovery_required");
        assert_eq!(fs::read_link(&sidecar).unwrap(), PathBuf::from("missing"));
        assert_eq!(fs::read(db.path()).unwrap(), original);
        fs::remove_file(sidecar).unwrap();
    }
}

#[test]
fn existing_writer_preserves_wrong_owner_and_invalid_files_and_schemas() {
    let db = Database::new();
    for bytes in [b"".as_slice(), b"not an inbox database"] {
        fs::write(db.path(), bytes).unwrap();
        assert!(InboxStore::open_existing(&db.path(), "account-a").is_err());
        assert_eq!(fs::read(db.path()).unwrap(), bytes);
    }
    for (sequence, damage) in [
        (false, "PRAGMA application_id=0"),
        (false, "PRAGMA user_version=99"),
        (false, "PRAGMA journal_mode=WAL"),
        (false, "DROP TABLE inbox_messages"),
        (false, "DROP TABLE inbox_checkpoints"),
        (false, "ALTER TABLE inbox_meta DROP COLUMN last_ids"),
        (true, "PRAGMA user_version=1"),
        (true, "DELETE FROM inbox_sequence"),
        (true, "DROP TABLE inbox_sequence"),
        (true, "UPDATE inbox_meta SET revision=1"),
    ] {
        let db = Database::new();
        if sequence { db.open().initialize_sequence("account-a", 9).unwrap(); }
        else { db.open().apply_batch(&batch(None, "first", &["a"])).unwrap(); }
        let original = fs::read(db.path()).unwrap();
        for (owner, code) in [("", "input_invalid"), ("account-b", "owner_mismatch")] {
            assert_eq!(InboxStore::open_existing(&db.path(), owner).err().unwrap().code(), code);
            assert_eq!(fs::read(db.path()).unwrap(), original);
        }
        Connection::open(db.path()).unwrap().execute_batch(damage).unwrap();
        let damaged = fs::read(db.path()).unwrap();
        assert!(InboxStore::open_existing(&db.path(), "account-a").is_err(), "{damage}");
        assert_eq!(fs::read(db.path()).unwrap(), damaged, "{damage}");
    }
}

#[test]
fn existing_writer_keeps_modes_and_old_reader_snapshots_across_reopen() {
    let account = "account-a";
    let thread = "thread:opaque";
    for sequence in [false, true] {
        let db = Database::new();
        let mut writer = db.open();
        if sequence { writer.initialize_sequence(account, -1).unwrap(); }
        drop(writer);
        let open = || InboxStore::open_existing(&db.path(), account).unwrap();
        let original = fs::read(db.path()).unwrap();
        let mut writer = open();
        assert_eq!(writer.sequence_progress(account).unwrap(), sequence.then_some(-1));
        assert_eq!(fs::read(db.path()).unwrap(), original);
        let first = batch(None, "start", &["a", "c"]);
        if sequence {
            assert_eq!(writer.apply_batch(&first).unwrap_err().code(), "mode_conflict");
            for (index, row) in first.messages.iter().enumerate() {
                writer.apply_record(account, index as i64, Text(row)).unwrap();
            }
        } else {
            assert_eq!(writer.apply_record(account, 0, Text(&message("a"))).unwrap_err().code(), "mode_conflict");
            writer.apply_batch(&first).unwrap();
        }
        drop(writer);
        let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
        let cursor = reader.history_page(account, thread, None, 1).unwrap().next_cursor.unwrap();
        assert_eq!(cursor, r#"["account-a","thread:opaque",2,"c"]"#);
        if sequence {
            assert_eq!(open().apply_record(account, 2, Text(&message("b"))).unwrap(),
                Applied { last_applied: 2, inserted: true });
            assert_eq!(open().sequence_progress(account).unwrap(), Some(2));
        } else {
            assert_eq!(open().apply_batch(&batch(Some("start"), "end", &["b"])).unwrap().revision, 2);
            assert_eq!(open().checkpoint().unwrap().as_deref(), Some("end"));
        }
        assert_eq!(reader.history_page(account, thread, Some(&cursor), 3).unwrap().messages, [message("a")]);
        assert_eq!(open().history_page(account, thread, None, 3).unwrap().messages, ["c", "b", "a"].map(message));
    }
}

#[test]
fn read_only_open_never_initializes_or_repairs_a_database() {
    let db = Database::new();
    let open = || InboxStore::open_read_only(&db.path(), "account-a");
    assert!(open().is_err());
    assert!(!db.path().exists());
    fs::write(db.path(), b"").unwrap();
    assert!(open().is_err());
    assert_eq!(fs::metadata(db.path()).unwrap().len(), 0);

    for damage in ["PRAGMA application_id=0", "PRAGMA user_version=99", "DELETE FROM inbox_sequence"] {
        let db = Database::new();
        db.open().initialize_sequence("account-a", 9).unwrap();
        Connection::open(db.path()).unwrap().execute_batch(damage).unwrap();
        let original = fs::read(db.path()).unwrap();
        assert!(InboxStore::open_read_only(&db.path(), "account-a").is_err());
        assert_eq!(fs::read(db.path()).unwrap(), original);
    }
}

#[test]
fn worker_reads_pin_cursors_but_refresh_each_snapshot_across_commits() {
    let owner = "account-a";
    let thread = "thread:opaque";
    for sequence in [false, true] {
        let db = Database::new();
        let path = db.path();
        let mut writer = db.open();
        if sequence {
            writer.initialize_sequence(owner, -1).unwrap();
            for (i, id) in ["a", "b", "c"].into_iter().enumerate() {
                writer.apply_record(owner, i as i64, Text(&message(id))).unwrap();
            }
        } else {
            writer.apply_batch(&batch(None, "first", &["a", "b", "c"])).unwrap();
        }
        let mut reader = InboxReader::default();
        let newest = reader.history_page(&path, owner, thread, None, 1).unwrap();
        assert_eq!(newest.messages, [message("c")]);
        let anchor = reader.history_from_message(&path, owner, thread, "a", 1).unwrap();
        assert_eq!(anchor.messages, [message("a")]);
        let search = reader.search_page(&path, owner, "body", None, 1).unwrap();
        assert_eq!(search.messages, [message("c")]);
        assert_eq!(reader.threads_page(&path, owner, None, 1).unwrap().messages, [message("c")]);
        if sequence {
            writer.apply_record(owner, 3, Text(&message("bb"))).unwrap();
            writer.apply_record(owner, 4, Text(&message("d"))).unwrap();
        } else {
            writer.apply_batch(&batch(Some("first"), "next", &["bb", "d"])).unwrap();
        }
        assert_eq!(reader.history_page(&path, owner, thread, newest.next_cursor.as_deref(), 5).unwrap().messages,
            [message("b"), message("a")]);
        assert_eq!(reader.newer_history_page(&path, owner, thread, anchor.newer_cursor.as_deref().unwrap(), 5).unwrap().messages,
            [message("c"), message("b")]);
        assert_eq!(reader.search_page(&path, owner, "body", search.next_cursor.as_deref(), 5).unwrap().messages,
            [message("b"), message("a")]);
        assert_eq!(reader.threads_page(&path, owner, None, 1).unwrap().messages, [message("d")]);
        assert_eq!(reader.history_page(&path, owner, thread, None, 5).unwrap().messages,
            ["d", "c", "bb", "b", "a"].map(message));
        assert_eq!(reader.threads_page(&path, "account-b", None, 1).unwrap_err().code(), "owner_mismatch");
        assert_eq!(reader.threads_page(&path, owner, None, 0).unwrap_err().code(), "input_invalid");
        assert_eq!(reader.threads_page(&path, owner, None, 1).unwrap().messages, [message("d")]);
    }
}

#[test]
fn worker_rejects_invisible_btree_damage_with_unchanged_header_length_and_mtime() {
    let db = Database::new();
    db.open().apply_batch(&batch(None, "start", &["a"])).unwrap();
    let path = db.path();
    let owner = "account-a";
    let connection = Connection::open(&path).unwrap();
    let page_size = connection.pragma_query_value(None, "page_size", |r| r.get::<_, u32>(0)).unwrap();
    let root: u32 = connection.query_row("SELECT rootpage FROM sqlite_schema WHERE name='inbox_checkpoints'", [], |row| row.get(0)).unwrap();
    drop(connection);
    let original = fs::read(&path).unwrap();
    let mut damaged = original.clone();
    damaged[(page_size * (root - 1)) as usize] = 0;
    assert_eq!(&damaged[..100], &original[..100]);
    let mtime = fs::metadata(&path).unwrap().modified().unwrap();
    let mut reader = InboxReader::default();
    for atomic in [false, true] {
        let target = if atomic { db.0.join("replacement") } else { path.clone() };
        let replace = |bytes: &[u8]| {
            fs::write(&target, bytes).unwrap();
            fs::OpenOptions::new().write(true).open(&target).unwrap().set_modified(mtime).unwrap();
            if atomic { fs::rename(&target, &path).unwrap(); }
            assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), mtime);
        };
        assert_eq!(reader.threads_page(&path, owner, None, 1).unwrap().messages, [message("a")]);
        reader.threads_page(&path, owner, None, 1).unwrap();
        replace(&damaged);
        // The requested rows remain readable. Only a fresh integrity scan
        // detects the invalid page type on the unrelated checkpoint table.
        let db = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        assert_eq!(db.query_row("SELECT id FROM inbox_messages", [], |r| r.get::<_, String>(0)).unwrap(), "a");
        assert_ne!(db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0)).ok().as_deref(), Some("ok"));
        drop(db);
        for _ in 0..2 { assert!(reader.threads_page(&path, owner, None, 1).is_err()); }
        assert_eq!(fs::read(&path).unwrap(), damaged);
        replace(&original);
        assert_eq!(reader.threads_page(&path, owner, None, 1).unwrap().messages, [message("a")]);
    }
}

#[cfg(unix)]
#[test]
fn worker_rechecks_file_and_parent_aliases_and_preserves_sidecars() {
    use std::os::unix::fs::symlink;
    let first = Database::new();
    let other = Database::new();
    first.open().apply_batch(&batch(None, "first", &["a"])).unwrap();
    other.open().apply_batch(&batch(None, "first", &["b"])).unwrap();
    let alias = first.0.join("alias");
    let path = alias.join("inbox.sqlite");
    let mut reader = InboxReader::default();
    let mut read = || reader.threads_page(&path, "account-a", None, 1);
    symlink(&first.0, &alias).unwrap();
    assert_eq!(read().unwrap().messages, [message("a")]);
    fs::remove_file(&alias).unwrap();
    symlink(&other.0, &alias).unwrap();
    assert_eq!(read().unwrap().messages, [message("b")]);
    for suffix in ["-journal", "-wal", "-shm"] {
        let sidecar = other.0.join(format!("inbox.sqlite{suffix}"));
        fs::write(&sidecar, b"preserve").unwrap();
        assert_eq!(read().unwrap_err().code(), "storage_recovery_required");
        assert_eq!(fs::read(&sidecar).unwrap(), b"preserve");
        fs::remove_file(&sidecar).unwrap();
        assert_eq!(read().unwrap().messages, [message("b")]);
        symlink("missing", &sidecar).unwrap();
        assert_eq!(read().unwrap_err().code(), "storage_recovery_required");
        fs::remove_file(&sidecar).unwrap();
        assert_eq!(read().unwrap().messages, [message("b")]);
    }
    fs::remove_file(&path).unwrap();
    assert!(read().is_err());
    assert!(!path.exists());
    symlink(first.path(), &path).unwrap();
    assert_eq!(read().unwrap_err().code(), "input_invalid");
    fs::remove_file(&path).unwrap();
    fs::hard_link(first.path(), &path).unwrap();
    assert_eq!(read().unwrap().messages, [message("a")]);
    fs::remove_file(&path).unwrap();
    fs::write(&path, b"broken").unwrap();
    assert!(read().is_err());
    assert_eq!(fs::read(&path).unwrap(), b"broken");
}

#[test]
fn worker_rechecks_metadata_and_mode_and_never_creates_wal_sidecars() {
    for damage in ["PRAGMA application_id=0", "PRAGMA user_version=1", "DROP TABLE inbox_messages",
        "DELETE FROM inbox_sequence", "UPDATE inbox_meta SET account='account-b'", "UPDATE inbox_meta SET revision=1",
        "PRAGMA ignore_check_constraints=ON; UPDATE inbox_meta SET revision=-1", "PRAGMA journal_mode=WAL"] {
        let db = Database::new();
        db.open().initialize_sequence("account-a", 9).unwrap();
        let mut reader = InboxReader::default();
        let mut read = || reader.threads_page(&db.path(), "account-a", None, 1);
        assert!(read().unwrap().messages.is_empty());
        assert!(read().unwrap().messages.is_empty());
        Connection::open(db.path()).unwrap().execute_batch(damage).unwrap();
        let before = fs::read(db.path()).unwrap();
        assert!(read().is_err(), "{damage}");
        assert!(InboxStore::open_read_only(&db.path(), "account-a").is_err());
        assert_eq!(fs::read_dir(&db.0).unwrap().count(), 1, "{damage}");
        assert_eq!(fs::read(db.path()).unwrap(), before);
    }
}

#[test]
fn read_only_pages_preserve_exact_heads_and_history_in_both_modes() {
    let thread = "thread:\"8|🚀";
    let timestamp_ms = i64::MAX as u64;
    let head = InboxMessage {
        timestamp_ms, thread_id: thread.into(), sender_id: "0007".into(), body: "  hello\n🙂  ".into(),
        ..message("mid:β|\"42")
    };
    let tied = InboxMessage { timestamp_ms, thread_id: thread.into(), ..message("mid:9") };
    let older = InboxMessage { thread_id: thread.into(), timestamp_ms: 0, ..message("zz") };
    let other = InboxMessage { timestamp_ms, ..message("mid:10") };
    for sequenced in [false, true] {
        let db = Database::new();
        let mut writer = db.open();
        let rows = vec![head.clone(), other.clone(), older.clone(), tied.clone()];
        if sequenced {
            writer.initialize_sequence("account-a", 0).unwrap();
            for (index, row) in rows.iter().enumerate() {
                writer.apply_record("account-a", index as i64 + 1, Text(row)).unwrap();
            }
            writer.apply_record("account-a", 5, NoOp { count: Some(3) }).unwrap();
        } else {
            writer.apply_batch(&InboxBatch { messages: rows, ..batch(None, "first", &[]) }).unwrap();
        }
        let mut reader = InboxStore::open_read_only(&db.path(), "account-a").unwrap();
        let first = reader.threads_page("account-a", None, 1).unwrap();
        assert_eq!(first.messages, [head.clone()]);
        let second = reader.threads_page("account-a", Some(first.next_cursor.as_ref().unwrap()), 1).unwrap();
        assert_eq!(second.messages, [other.clone()]);
        assert_eq!(second.next_cursor, None);
        let history = reader.history_page("account-a", thread, None, 1).unwrap();
        assert_eq!(history.messages, [head.clone()]);
        let rest = reader.history_page("account-a", thread, Some(history.next_cursor.as_ref().unwrap()), 2).unwrap();
        assert_eq!(rest.messages, [tied.clone(), older.clone()]);
        assert_eq!(rest.next_cursor, None);
        let missing = reader.history_page("account-a", "absent", None, 100).unwrap();
        assert!(missing.messages.is_empty() && missing.next_cursor.is_none());
        if sequenced {
            assert!(reader.apply_record("account-a", 8, Text(&message("bad"))).is_err());
            assert_eq!(writer.sequence_progress("account-a").unwrap(), Some(7));
        } else {
            assert!(reader.apply_batch(&batch(Some("first"), "next", &["bad"])).is_err());
            assert_eq!(writer.checkpoint().unwrap().as_deref(), Some("first"));
        }
        assert_eq!(writer.message("bad").unwrap(), None);
    }
}

#[test]
fn inbox_pages_reject_foreign_owners_mismatched_cursors_and_invalid_bounds() {
    let db = Database::new();
    let thread = "thread:opaque";
    let mut initial = batch(None, "first", &["a", "b", "c"]);
    initial.messages[0].thread_id = "another".into();
    db.open().apply_batch(&initial).unwrap();
    assert_eq!(InboxStore::open_read_only(&db.path(), "account-b").err().unwrap().code(), "owner_mismatch");
    let reader = InboxStore::open_read_only(&db.path(), "account-a").unwrap();
    assert_eq!(reader.threads_page("account-b", None, 1).err().unwrap().code(), "owner_mismatch");
    assert_eq!(reader.history_page("account-b", thread, None, 1).err().unwrap().code(), "owner_mismatch");
    for limit in [0, 101, usize::MAX] {
        assert_eq!(reader.threads_page("account-a", None, limit).err().unwrap().code(), "input_invalid");
        assert_eq!(reader.history_page("account-a", thread, None, limit).err().unwrap().code(), "input_invalid");
    }
    let heads = reader.threads_page("account-a", None, 1).unwrap().next_cursor.unwrap();
    let history = reader.history_page("account-a", thread, None, 1).unwrap().next_cursor.unwrap();
    assert_eq!(reader.threads_page("account-a", Some(&history), 1).err().unwrap().code(), "input_invalid");
    assert_eq!(reader.history_page("account-a", thread, Some(&heads), 1).err().unwrap().code(), "input_invalid");
    assert_eq!(reader.history_page("account-a", "another", Some(&history), 1).err().unwrap().code(), "input_invalid");
    assert_eq!(reader.history_page("account-a", "", None, 1).err().unwrap().code(), "input_invalid");
    for invalid in ["", "not a cursor", &"x".repeat(65_536)] {
        assert_eq!(reader.threads_page("account-a", Some(invalid), 1).err().unwrap().code(), "input_invalid");
        assert_eq!(reader.history_page("account-a", thread, Some(invalid), 1).err().unwrap().code(), "input_invalid");
    }
    let other_db = Database::new();
    let mut other = InboxStore::open(&other_db.path(), "account-b").unwrap();
    initial.account = "account-b".into();
    other.apply_batch(&initial).unwrap();
    assert_eq!(other.threads_page("account-b", Some(&heads), 1).err().unwrap().code(), "input_invalid");
    assert_eq!(other.history_page("account-b", thread, Some(&history), 1).err().unwrap().code(), "input_invalid");
}

#[test]
fn inbox_continuations_keep_their_original_rows_across_intervening_inserts() {
    let db = Database::new();
    let thread = "thread:opaque";
    let mut writer = db.open();
    let mut initial = batch(None, "first", &["c", "a", "b"]);
    initial.messages[2].thread_id = "another".into();
    writer.apply_batch(&initial).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), "account-a").unwrap();
    let heads = reader.threads_page("account-a", None, 1).unwrap().next_cursor.unwrap();
    let history = reader.history_page("account-a", thread, None, 1).unwrap().next_cursor.unwrap();
    drop(reader);
    // Move the unseen thread above the cursor and insert a backfill below it.
    let mut changes = batch(Some("first"), "second", &["d", "ab"]);
    changes.messages[0].thread_id = "another".into();
    writer.apply_batch(&changes).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), "account-a").unwrap();
    let remaining = reader.threads_page("account-a", Some(&heads), 10).unwrap();
    assert_eq!(remaining.messages, [initial.messages[2].clone()]);
    assert_eq!(remaining.next_cursor, None);
    let older = reader.history_page("account-a", thread, Some(&history), 10).unwrap();
    assert_eq!(older.messages, [message("a")]);
    assert_eq!(older.next_cursor, None);
    assert_eq!(reader.threads_page("account-a", None, 10).unwrap().messages, [changes.messages[0].clone(), message("c")]);
    assert_eq!(reader.history_page("account-a", thread, None, 10).unwrap().messages, [message("c"), message("ab"), message("a")]);
}

#[test]
fn thread_pages_reject_a_null_thread_id_in_lookahead() {
    let db = Database::new();
    drop(db.open());
    // A rebuilt table can pass quick_check without the NOT NULL constraint.
    // A NULL key must still reach row validation, even on the extra row.
    Connection::open(db.path())
        .unwrap()
        .execute_batch(
            "ALTER TABLE inbox_messages RENAME TO original;
             CREATE TABLE inbox_messages AS SELECT * FROM original;
             DROP TABLE original;
             CREATE INDEX inbox_thread_messages ON inbox_messages(thread_id,timestamp_ms,id);
             INSERT INTO inbox_messages VALUES ('a','seen','sender','body',3),
                 ('b',NULL,'sender','body',2), ('c','unseen','sender','body',1)",
        )
        .unwrap();
    let reader = InboxStore::open_read_only(&db.path(), "account-a").unwrap();
    assert_eq!(
        reader
            .threads_page("account-a", None, 1)
            .unwrap_err()
            .code(),
        "storage_error"
    );
}

#[test]
fn thread_pages_select_heads_before_applying_the_cursor_in_both_modes() {
    let account = "account-a";
    let row = |thread: &str, id, timestamp_ms| InboxMessage {
        thread_id: thread.into(),
        timestamp_ms,
        ..message(id)
    };
    let initial = [
        row("seen", "γ", 7),
        row("unseen", "β", 7),
        row("seen", "α", 7),
        row("unseen", "z", 7),
        row("other", "🚀", 6),
        row("last", "x", 0),
        row("seen", "zz", 5),
    ];
    // Promote an unseen thread past the cursor and add a wholly new thread
    // below it. Neither change belongs in the original snapshot.
    let late = [row("unseen", "new", 8), row("backfill", "β+", 7)];
    for sequenced in [false, true] {
        let db = Database::new();
        let mut writer = db.open();
        if sequenced {
            writer.initialize_sequence(account, 0).unwrap();
        }
        let mut append = |rows: &[InboxMessage], expected, next, start| {
            if sequenced {
                for (i, row) in rows.iter().enumerate() {
                    writer
                        .apply_record(account, start + i as i64, Text(row))
                        .unwrap();
                }
            } else {
                writer
                    .apply_batch(&InboxBatch {
                        messages: rows.to_vec(),
                        ..batch(expected, next, &[])
                    })
                    .unwrap();
            }
        };
        append(&initial, None, "first", 1);
        let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
        let first = reader.threads_page(account, None, 1).unwrap();
        assert_eq!(first.messages, initial[..1]);
        assert_eq!(
            first.next_cursor.as_deref(),
            Some(r#"["account-a",null,7,"γ"]"#)
        );
        append(&late, Some("first"), "second", 8);
        let rest = reader
            .threads_page(account, first.next_cursor.as_deref(), 3)
            .unwrap();
        assert_eq!(
            rest.messages,
            [initial[1].clone(), initial[4].clone(), initial[5].clone()]
        );
        assert!(rest.next_cursor.is_none() && rest.newer_cursor.is_none());
        let fresh = reader.threads_page(account, None, 100).unwrap();
        assert_eq!(
            fresh.messages,
            [
                late[0].clone(),
                initial[0].clone(),
                late[1].clone(),
                initial[4].clone(),
                initial[5].clone()
            ]
        );
    }
}

#[test]
fn search_finds_old_bodies_and_opens_exact_history_in_both_read_only_modes() {
    let account = "account-a";
    let thread = "thread:opaque";
    let newer = InboxMessage { timestamp_ms: i64::MAX as u64, body: "unrelated".into(), ..message("zz") };
    let tied = InboxMessage { timestamp_ms: newer.timestamp_ms, thread_id: "other".into(), body: "ViỆt".into(), ..message("y") };
    let hit = InboxMessage { timestamp_ms: newer.timestamp_ms, body: "  a VIỆT\n🙂  ".into(), ..message("x") };
    let older = InboxMessage { timestamp_ms: newer.timestamp_ms, ..message("w") };
    let oldest = InboxMessage { timestamp_ms: 0, body: "việt".into(), ..message("zzz") };
    let query = "\u{2003}VIệt\t";
    for sequenced in [false, true] {
        let db = Database::new();
        let mut writer = db.open();
        let rows = vec![hit.clone(), oldest.clone(), newer.clone(), older.clone(), tied.clone()];
        if sequenced {
            writer.initialize_sequence(account, 0).unwrap();
            for (i, row) in rows.iter().enumerate() {
                writer.apply_record(account, i as i64 + 1, Text(row)).unwrap();
            }
        } else {
            writer.apply_batch(&InboxBatch { messages: rows, ..batch(None, "first", &[]) }).unwrap();
        }
        drop(writer);
        let original = fs::read(db.path()).unwrap();
        let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
        let first = reader.search_page(account, query, None, 1).unwrap();
        assert_eq!(first.messages, [tied.clone()]);
        assert_eq!(first.newer_cursor, None);
        let only = reader.history_from_message(account, "other", &tied.id, 1).unwrap();
        assert_eq!(only.messages, [tied.clone()]);
        assert!(only.next_cursor.is_none() && only.newer_cursor.is_none());
        let second = reader.search_page(account, query, first.next_cursor.as_deref(), 2).unwrap();
        assert_eq!(second.messages, [hit.clone(), oldest.clone()]);
        assert_eq!(second.next_cursor, None);
        let history = reader.history_from_message(account, thread, &second.messages[0].id, 2).unwrap();
        assert_eq!(history.messages, [hit.clone(), older.clone()]);
        let rest = reader.history_page(account, thread, history.next_cursor.as_deref(), 100).unwrap();
        assert_eq!(rest.messages, [oldest.clone()]);
        assert!(rest.next_cursor.is_none() && rest.newer_cursor.is_none());
        let latest = reader.newer_history_page(account, thread, history.newer_cursor.as_ref().unwrap(), 1).unwrap();
        assert_eq!(latest.messages, [newer.clone()]);
        assert!(latest.next_cursor.is_none() && latest.newer_cursor.is_none());
        let top = reader.history_from_message(account, thread, &newer.id, 1).unwrap();
        assert!(top.next_cursor.is_some() && top.newer_cursor.is_none());
        let last = reader.history_from_message(account, thread, &oldest.id, 1).unwrap();
        assert_eq!(last.messages, [oldest.clone()]);
        assert_eq!(last.next_cursor, None);
        let all = reader.newer_history_page(account, thread, last.newer_cursor.as_ref().unwrap(), 100).unwrap();
        assert_eq!(all.messages, [newer.clone(), hit.clone(), older.clone()]);
        assert!(all.next_cursor.is_none() && all.newer_cursor.is_none());
        drop(reader);
        assert_eq!(fs::read(db.path()).unwrap(), original);
    }
}

#[test]
fn newer_history_prepends_nearest_neighbors_across_full_pages_and_ties() {
    let db = Database::new();
    let account = "account-a";
    let thread = "thread:opaque";
    let mut initial = batch(None, "first", &[]);
    // IDs decrease as time advances. Both the anchor and first page
    // boundary split groups with equal timestamps.
    for i in 0..202 {
        let row = InboxMessage { timestamp_ms: i / 4, ..message(&format!("{:03}", 201 - i)) };
        initial.messages.push(row);
    }
    let mut ordered = initial.messages.clone();
    ordered.sort_by(|a, b| (b.timestamp_ms, &b.id).cmp(&(a.timestamp_ms, &a.id)));
    initial.messages.reverse();
    initial.messages.push(InboxMessage { thread_id: "other".into(), timestamp_ms: 1, ..message("other") });
    db.open().apply_batch(&initial).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
    let start = reader.history_from_message(account, thread, &ordered[200].id, 1).unwrap();
    assert_eq!(start.messages, ordered[200..201]);
    let first = reader.newer_history_page(account, thread, start.newer_cursor.as_ref().unwrap(), 100).unwrap();
    assert_eq!(first.messages, ordered[100..200]);
    assert_eq!(first.next_cursor, None);
    let older = reader.history_page(account, thread, start.next_cursor.as_deref(), 1).unwrap();
    assert_eq!(older.messages, ordered[201..]);
    assert!(older.next_cursor.is_none() && older.newer_cursor.is_none());
    let second = reader.newer_history_page(account, thread, first.newer_cursor.as_ref().unwrap(), 100).unwrap();
    assert_eq!(second.messages, ordered[..100]);
    assert!(second.next_cursor.is_none() && second.newer_cursor.is_none());
}

#[test]
fn newer_history_keeps_both_boundaries_across_inserts_and_backfills() {
    let db = Database::new();
    let account = "account-a";
    let thread = "thread:opaque";
    let mut writer = db.open();
    writer.apply_batch(&batch(None, "first", &["g", "c", "e", "a", "i"])).unwrap();
    let start = writer.history_from_message(account, thread, "c", 1).unwrap();
    writer.apply_batch(&batch(Some("first"), "second", &["j", "b", "d", "f"])).unwrap();
    let first = writer.newer_history_page(account, thread, start.newer_cursor.as_ref().unwrap(), 1).unwrap();
    assert_eq!(first.messages, [message("e")]);
    assert_eq!(first.next_cursor, None);
    writer.apply_batch(&batch(Some("second"), "third", &["h", "k"])).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
    let older = reader.history_page(account, thread, start.next_cursor.as_deref(), 100).unwrap();
    assert_eq!(older.messages, [message("a")]);
    let rest = reader.newer_history_page(account, thread, first.newer_cursor.as_ref().unwrap(), 100).unwrap();
    assert_eq!(rest.messages, [message("i"), message("g")]);
    assert!(rest.next_cursor.is_none() && rest.newer_cursor.is_none());
    let fresh = reader.history_from_message(account, thread, "c", 100).unwrap();
    assert_eq!(fresh.messages, [message("c"), message("b"), message("a")]);
    let updated = reader.newer_history_page(account, thread, fresh.newer_cursor.as_ref().unwrap(), 100).unwrap();
    assert_eq!(updated.messages, ["k", "j", "i", "h", "g", "f", "e", "d"].map(message));
    assert!(updated.next_cursor.is_none() && updated.newer_cursor.is_none());
}

#[test]
fn tied_history_cursors_keep_the_same_bytes_and_snapshot_in_both_modes() {
    let account = "account-a";
    let thread = "thread:opaque";
    for sequenced in [false, true] {
        let db = Database::new();
        let mut writer = db.open();
        let initial = batch(None, "first", &["γ", "β", "ε", "α", "δ"]);
        if sequenced {
            writer.initialize_sequence(account, 0).unwrap();
            for (i, row) in initial.messages.iter().enumerate() {
                writer
                    .apply_record(account, i as i64 + 1, Text(row))
                    .unwrap();
            }
        } else {
            writer.apply_batch(&initial).unwrap();
        }
        let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
        let start = reader
            .history_from_message(account, thread, "γ", 1)
            .unwrap();
        assert_eq!(start.messages, [message("γ")]);
        let older = start.next_cursor.unwrap();
        let newer = start.newer_cursor.unwrap();
        assert_eq!(older, r#"["account-a","thread:opaque",5,"γ"]"#);
        assert_eq!(
            newer,
            r#"["account-a",{"newer_thread":"thread:opaque"},5,"γ"]"#
        );
        // Both backfills would sort between the anchor and its nearest neighbors.
        if sequenced {
            writer
                .apply_record(account, 6, Text(&message("β+")))
                .unwrap();
            writer
                .apply_record(account, 7, Text(&message("γ+")))
                .unwrap();
        } else {
            writer
                .apply_batch(&batch(Some("first"), "second", &["β+", "γ+"]))
                .unwrap();
        }
        let older = reader
            .history_page(account, thread, Some(&older), 1)
            .unwrap();
        let newer = reader
            .newer_history_page(account, thread, &newer, 1)
            .unwrap();
        assert_eq!(older.messages, [message("β")]);
        assert_eq!(newer.messages, [message("δ")]);
        assert_eq!(
            older.next_cursor.unwrap(),
            r#"["account-a","thread:opaque",5,"β"]"#
        );
        assert_eq!(
            newer.newer_cursor.unwrap(),
            r#"["account-a",{"newer_thread":"thread:opaque"},5,"δ"]"#
        );
    }
}

#[test]
fn pages_reject_damaged_lookahead_even_when_the_page_is_full() {
    let account = "account-a";
    let thread = "thread:opaque";
    let db = Database::new();
    db.open()
        .apply_batch(&batch(None, "first", &["a", "b", "c", "d", "e"]))
        .unwrap();
    let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
    let older = reader
        .history_page(account, thread, None, 1)
        .unwrap()
        .next_cursor
        .unwrap();
    let newer = reader
        .history_from_message(account, thread, "a", 1)
        .unwrap()
        .newer_cursor
        .unwrap();
    let damage = Connection::open(db.path()).unwrap();
    // Each call fills its page just before reaching c. Search must validate
    // c even if its damaged body cannot contain the requested substring.
    for (body, code) in [
        ("CAST(zeroblob(65537) AS TEXT)", "input_invalid"),
        ("CAST(x'80' AS TEXT)", "storage_error"),
    ] {
        damage
            .execute_batch(&format!(
                "UPDATE inbox_messages SET body={body} WHERE id='c'"
            ))
            .unwrap();
        let original = fs::read(db.path()).unwrap();
        for page in [
            reader.history_page(account, thread, None, 2),
            reader.history_page(account, thread, Some(&older), 1),
            reader.history_from_message(account, thread, "d", 1),
            reader.newer_history_page(account, thread, &newer, 1),
            reader.search_page(account, "body", None, 2),
        ] {
            assert_eq!(page.unwrap_err().code(), code);
        }
        assert_eq!(fs::read(db.path()).unwrap(), original);
    }
    damage
        .execute_batch("UPDATE inbox_messages SET thread_id='other' WHERE id='c'")
        .unwrap();
    assert_eq!(
        reader.threads_page(account, None, 1).unwrap_err().code(),
        "storage_error"
    );
}

#[test]
fn newer_history_rejects_mismatched_directions_owners_threads_and_boundaries() {
    let db = Database::new();
    let account = "account-a";
    let thread = "thread:opaque";
    let mut initial = batch(None, "first", &["c", "x", "b", "a"]);
    initial.messages[1].thread_id = "other".into();
    db.open().apply_batch(&initial).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
    let heads = reader.threads_page(account, None, 1).unwrap();
    let history = reader.history_page(account, thread, None, 1).unwrap();
    let search = reader.search_page(account, "body", None, 1).unwrap();
    assert!(heads.newer_cursor.is_none() && history.newer_cursor.is_none() && search.newer_cursor.is_none());
    let start = reader.history_from_message(account, thread, "b", 1).unwrap();
    let cursor = start.newer_cursor.unwrap();
    let invalid = |token: &str| {
        assert_eq!(reader.newer_history_page(account, thread, token, 1).unwrap_err().code(), "input_invalid");
    };
    for page in [heads, history, search] { invalid(page.next_cursor.as_ref().unwrap()); }
    invalid(start.next_cursor.as_ref().unwrap());
    for token in ["", "?", "[]", &format!("{cursor:<4097}"), &format!("{cursor} trailing")] { invalid(token); }
    for (ceiling, id) in [(-1, "b"), (0, "b"), (5, "b"), (2, "b"), (4, "x"), (4, "missing"), (4, ""), (4, "\n")] {
        let mut changed: serde_json::Value = serde_json::from_str(&cursor).unwrap();
        changed[2] = ceiling.into();
        changed[3] = id.into();
        invalid(&changed.to_string());
    }
    let mut changed: serde_json::Value = serde_json::from_str(&cursor).unwrap();
    changed[1]["query_hex"] = "626f6479".into();
    invalid(&changed.to_string());
    changed[1] = serde_json::json!([thread]);
    invalid(&changed.to_string());
    for limit in [0, 101, usize::MAX] {
        assert_eq!(reader.newer_history_page(account, thread, &cursor, limit).unwrap_err().code(), "input_invalid");
    }
    for wrong in ["", "\n", "other", "thread:Opaque", &"x".repeat(513)] {
        assert_eq!(reader.newer_history_page(account, wrong, &cursor, 1).unwrap_err().code(), "input_invalid");
    }
    assert_eq!(reader.history_page(account, thread, Some(&cursor), 1).unwrap_err().code(), "input_invalid");
    assert_eq!(reader.threads_page(account, Some(&cursor), 1).unwrap_err().code(), "input_invalid");
    assert_eq!(reader.search_page(account, "body", Some(&cursor), 1).unwrap_err().code(), "input_invalid");
    assert_eq!(reader.newer_history_page("account-b", thread, &cursor, 1).unwrap_err().code(), "owner_mismatch");
    let other_db = Database::new();
    let mut other = InboxStore::open(&other_db.path(), "account-b").unwrap();
    initial.account = "account-b".into();
    other.apply_batch(&initial).unwrap();
    assert_eq!(other.newer_history_page("account-b", thread, &cursor, 1).unwrap_err().code(), "input_invalid");
}

#[test]
fn newer_history_rechecks_open_store_anchor_result_and_lookahead_without_writes() {
    let account = "account-a";
    let thread = "thread:opaque";
    for (damage, code) in [
        ("UPDATE inbox_meta SET account='other'", "owner_mismatch"),
        ("DROP TABLE inbox_sequence", "schema_unsupported"),
        ("DELETE FROM inbox_messages WHERE id='a'", "input_invalid"),
        ("UPDATE inbox_messages SET sender_id='' WHERE id='a'", "input_invalid"),
        ("UPDATE inbox_messages SET body=CAST(zeroblob(65537) AS TEXT) WHERE id='b'", "input_invalid"),
        ("UPDATE inbox_messages SET sender_id='' WHERE id='c'", "input_invalid"),
    ] {
        let db = Database::new();
        let mut writer = db.open();
        writer.initialize_sequence(account, 0).unwrap();
        for (i, id) in ["a", "b", "c"].iter().enumerate() {
            writer.apply_record(account, i as i64 + 1, Text(&message(id))).unwrap();
        }
        let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
        let cursor = reader.history_from_message(account, thread, "a", 1).unwrap().newer_cursor.unwrap();
        Connection::open(db.path()).unwrap().execute_batch(damage).unwrap();
        let original = fs::read(db.path()).unwrap();
        assert_eq!(reader.newer_history_page(account, thread, &cursor, 1).unwrap_err().code(), code);
        assert_eq!(fs::read(db.path()).unwrap(), original);
    }
}

#[test]
fn newer_history_round_trips_maximum_escaped_ids_and_bodies() {
    let db = Database::new();
    let account = "\"".repeat(512);
    let thread = "\\".repeat(512);
    let mut initial = batch(None, "first", &[&account, &thread, &"🚀".repeat(128)]);
    initial.account = account.clone();
    for row in &mut initial.messages {
        row.thread_id = thread.clone();
        row.body = "\0".repeat(65536);
    }
    InboxStore::open(&db.path(), &account).unwrap().apply_batch(&initial).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), &account).unwrap();
    let mut page = reader.history_from_message(&account, &thread, &account, 1).unwrap();
    for expected in &initial.messages[1..] {
        let token = page.newer_cursor.unwrap();
        assert!(token.len() <= 4096);
        page = reader.newer_history_page(&account, &thread, &token, 1).unwrap();
        assert_eq!(&page.messages, std::slice::from_ref(expected));
        assert_eq!(page.next_cursor, None);
    }
    assert_eq!(page.newer_cursor, None);
}

#[test]
fn message_reads_use_utf8_byte_limits_including_embedded_nuls() {
    let db = Database::new();
    let account = "account-a";
    let row = InboxMessage {
        id: "🚀".repeat(128),
        thread_id: "é".repeat(256),
        sender_id: "中x".repeat(128),
        body: "\0中".repeat(16_384),
        timestamp_ms: i64::MAX as u64,
    };
    let first = InboxBatch { messages: vec![row.clone()], ..batch(None, "first", &[]) };
    let mut writer = db.open();
    writer.apply_batch(&first).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
    assert_eq!(reader.message(&row.id).unwrap().as_ref(), Some(&row));
    assert_eq!(reader.threads_page(account, None, 1).unwrap().messages, first.messages);
    assert_eq!(reader.search_page(account, "\0中", None, 1).unwrap().messages, first.messages);
    assert_eq!(writer.apply_batch(&first).unwrap().disposition, BatchDisposition::AlreadyApplied);

    let damage = Connection::open(db.path()).unwrap();
    for (field, valid) in [("body", &row.body), ("sender_id", &row.sender_id), ("thread_id", &row.thread_id), ("id", &row.id)] {
        let update = format!("UPDATE inbox_messages SET {field}=?1");
        damage.execute(&update, [format!("{valid}x")]).unwrap();
        assert_eq!(reader.threads_page(account, None, 1).unwrap_err().code(), "input_invalid", "{field}");
        assert_eq!(reader.search_page(account, "no match", None, 1).unwrap_err().code(), "input_invalid", "{field}");
        if field != "id" {
            assert_eq!(reader.message(&row.id).unwrap_err().code(), "input_invalid", "{field}");
        }
        assert_eq!(writer.apply_batch(&first).unwrap_err().code(), "message_conflict", "{field}");
        damage.execute(&update, [valid]).unwrap();
    }
}

#[test]
fn corrupt_text_rejects_lookup_anchors_lookahead_and_duplicate_writes_without_advancing() {
    let account = "account-a";
    let thread = "thread:opaque";
    for (value, read_error, write_error) in [
        ("CAST(zeroblob(4194304) AS TEXT)", "input_invalid", "message_conflict"),
        ("CAST(x'80' AS TEXT)", "storage_error", "storage_error"),
    ] {
        let db = Database::new();
        let first = batch(None, "first", &["a", "b", "c"]);
        let mut writer = db.open();
        writer.apply_batch(&first).unwrap();
        let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
        let older = reader.history_page(account, thread, None, 2).unwrap().next_cursor.unwrap();
        let search = reader.search_page(account, "body", None, 2).unwrap().next_cursor.unwrap();
        let newer = reader.history_from_message(account, thread, "b", 1).unwrap().newer_cursor.unwrap();
        Connection::open(db.path()).unwrap().execute_batch(
            &format!("UPDATE inbox_messages SET body={value} WHERE id='b'"),
        ).unwrap();
        let original = fs::read(db.path()).unwrap();
        assert_eq!(reader.message("b").unwrap_err().code(), read_error);
        assert_eq!(reader.history_from_message(account, thread, "b", 1).unwrap_err().code(), read_error);
        assert_eq!(reader.history_page(account, thread, None, 1).unwrap_err().code(), read_error);
        assert_eq!(reader.history_page(account, thread, Some(&older), 1).unwrap_err().code(), read_error);
        assert_eq!(reader.search_page(account, "body", Some(&search), 1).unwrap_err().code(), read_error);
        assert_eq!(reader.newer_history_page(account, thread, &newer, 1).unwrap_err().code(), read_error);
        assert_eq!(writer.apply_batch(&first).unwrap_err().code(), write_error);
        assert_eq!(writer.apply_batch(&batch(Some("first"), "second", &["fresh", "b"])).unwrap_err().code(), write_error);
        assert!(writer.message("fresh").unwrap().is_none());
        assert_eq!(writer.checkpoint().unwrap().as_deref(), Some("first"));
        assert_eq!(fs::read(db.path()).unwrap(), original);
    }
}

#[test]
fn sequence_duplicate_checks_damaged_text_before_updating_progress() {
    let db = Database::new();
    let account = "account-a";
    let mut writer = db.open();
    writer.initialize_sequence(account, 9).unwrap();
    writer.apply_record(account, 10, Text(&message("a"))).unwrap();
    Connection::open(db.path()).unwrap().execute_batch(
        "UPDATE inbox_messages SET sender_id=CAST(zeroblob(1048576) AS TEXT)",
    ).unwrap();
    let mut writer = InboxStore::open_existing(&db.path(), account).unwrap();
    let original = fs::read(db.path()).unwrap();
    assert_eq!(writer.apply_record(account, 10, Text(&message("a"))).unwrap(), AlreadyProcessed);
    assert_eq!(writer.apply_record(account, 11, Text(&message("a"))).unwrap_err().code(), "message_conflict");
    assert_eq!(writer.sequence_progress(account).unwrap(), Some(10));
    assert_eq!(fs::read(db.path()).unwrap(), original);
}

#[test]
fn thread_search_keeps_scope_ceiling_and_exact_query_in_both_storage_modes() {
    let owner = "account-a";
    let thread = " 07 '💬";
    let query = "\u{2003}LEMON\0İ🧵\t";
    let text = "Lemon\0i\u{307}🧵";
    for sequence in [false, true] {
        let files = Database::new();
        let mut writer = files.open();
        let messages: Vec<_> = (0..750).map(|i| InboxMessage {
            id: format!("message-{i:03}"),
            thread_id: if i % 2 == 0 { thread } else { "other" }.into(),
            body: if i % 2 == 1 || [2, 20, 748].contains(&i) { text } else { "different" }.into(),
            ..message("ignored")
        }).collect();
        if sequence {
            writer.initialize_sequence(owner, 0).unwrap();
            for (i, row) in messages.iter().enumerate() {
                writer.apply_record(owner, i as i64 + 1, Text(row)).unwrap();
            }
        } else {
            writer.apply_batch(&InboxBatch { messages: messages.clone(), ..batch(None,"seed",&[]) }).unwrap();
        }
        let mut reader = InboxReader::default();
        let path = files.path();
        let before = fs::read(&path).unwrap();
        let first = reader.search_thread_page(&path, owner, thread, query, None, 1).unwrap();
        assert_eq!(first.messages, [messages[748].clone()]);
        assert!(first.newer_cursor.is_none());
        let token = first.next_cursor.as_deref();
        assert!(token.is_some());
        let all = writer.search_page(owner, query, None, 1).unwrap();
        assert_eq!(all.messages, [messages[749].clone()]);
        let general = all.next_cursor.as_deref();
        let ordinary = writer.history_page(owner, thread, None, 1).unwrap();
        for (account, target, term, cursor) in [
            (owner,"other",query,token), ("foreign",thread,query,token),
            (owner, thread, query.trim(),token), (owner,thread,query,general),
            (owner,thread,query,ordinary.next_cursor.as_deref()), (owner,"",query,None),
            (owner,thread," ",None), (owner,"broken\n",query,None),
        ] {
            assert!(writer.search_thread_page(account, target, term, cursor, 2).is_err());
        }
        assert!(writer.search_page(owner, query, token, 2).is_err());
        assert!(writer.history_page(owner, thread, token, 2).is_err());
        assert!(writer.search_thread_page(owner, "absent", query, None, 2).unwrap().messages.is_empty());
        assert_eq!(before, fs::read(&path).unwrap());
        let backfill = InboxMessage { id: "message-310a".into(), ..messages[748].clone() };
        if sequence {
            writer.apply_record(owner, 751, Text(&backfill)).unwrap();
        } else {
            writer.apply_batch(&InboxBatch { messages: vec![backfill.clone()], ..batch(Some("seed"),"next",&[]) }).unwrap();
        }
        let next = reader.search_thread_page(&path, owner, thread, query, token, 3).unwrap();
        assert_eq!(next.messages, [messages[20].clone(),messages[2].clone()]);
        assert!(next.next_cursor.is_none());
        let fresh = writer.search_thread_page(owner, thread, query, None, 2).unwrap();
        assert_eq!(fresh.messages, [messages[748].clone(),backfill]);
        // Invalid data outside the selected thread must never enter its scan.
        let db=Connection::open(&path).unwrap();
        db.execute("UPDATE inbox_messages SET sender_id='' WHERE id='message-749'",[]).unwrap();
        assert_eq!(writer.search_thread_page(owner, thread, query, None, 2).unwrap(),fresh);
        db.execute("UPDATE inbox_messages SET sender_id='' WHERE id='message-256'",[]).unwrap();
        assert!(writer.search_thread_page(owner, thread, query, None, 1).is_ok());
        assert_eq!(writer.search_thread_page(owner, thread, query, None, 2).unwrap_err().code(),"input_invalid");
    }
}

#[test]
fn thread_search_bounds_maximal_cursor_and_checks_raw_query_bytes() {
    let files=Database::new();
    let owner="\\".repeat(512);
    let thread="\"".repeat(512);
    let query="\0".repeat(512);
    let mut store=InboxStore::open(&files.path(),&owner).unwrap();
    let a=InboxMessage { thread_id:thread.clone(),body:query.clone(),..message(&owner) };
    let b=InboxMessage { id:thread.clone(),..a.clone() };
    store.apply_batch(&InboxBatch {account:owner.clone(),messages:vec![a,b.clone()],..batch(None,"one",&[])}).unwrap();
    let first=store.search_thread_page(&owner,&thread,&query,None,1).unwrap();
    let cursor=first.next_cursor.as_deref().unwrap();
    assert!(cursor.len()<=4096);
    let last=store.search_thread_page(&owner,&thread,&query,Some(cursor),1).unwrap();
    assert_eq!(last.messages,[b]);
    assert!(store.search_thread_page(&owner,&thread,&(query+"a"),None,1).is_err());
}

#[test]
fn search_takes_no_wildcards_and_reads_bodies_only() {
    let db = Database::new();
    let store = db.open();
    let search = |q| store.search_page("account-a", q, None, 100).unwrap();
    assert!(search("empty").messages.is_empty());
    let special = InboxMessage { body: "  a%_\\'\"|\0B\nİ🚀CAFÉ Straße ΟΣ  ".into(), ..message("1") };
    let other = InboxMessage { body: "a1234b".into(), ..message("id-only") };
    db.open().apply_batch(&InboxBatch { messages: vec![special.clone(), other], ..batch(None, "first", &[]) }).unwrap();
    for query in ["%", "_", "a%_\\'\"|\0b", "i\u{307}🚀", "café", "STRAẞE", "ος", "cafe\u{301}", "straße cafe"] {
        let page = search(query);
        assert_eq!(page.messages, [special.clone()]);
        assert_eq!(page.next_cursor, None);
    }
    for query in ["id-only", "thread:opaque", "sender:opaque", "STRASSE", "a.*b"] {
        let page = search(query);
        assert!(page.messages.is_empty() && page.next_cursor.is_none());
    }
}

#[test]
fn search_and_history_reject_invalid_inputs_foreign_owners_and_unrelated_cursors() {
    let db = Database::new();
    let account = "account-a";
    let thread = "thread:opaque";
    let mut initial = batch(None, "first", &["c", "a", "b"]);
    initial.messages[2].thread_id = "another".into();
    db.open().apply_batch(&initial).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
    assert_eq!(reader.search_page("account-b", "body", None, 1).unwrap_err().code(), "owner_mismatch");
    assert_eq!(reader.history_from_message("account-b", thread, "c", 1).unwrap_err().code(), "owner_mismatch");
    for limit in [0, 101, usize::MAX] {
        assert_eq!(reader.search_page(account, "body", None, limit).unwrap_err().code(), "input_invalid");
        assert_eq!(reader.history_from_message(account, thread, "c", limit).unwrap_err().code(), "input_invalid");
    }
    for id in ["", "missing", "\n", &"x".repeat(513)] {
        assert_eq!(reader.history_from_message(account, thread, id, 1).unwrap_err().code(), "input_invalid");
        assert_eq!(reader.history_from_message(account, id, "c", 1).unwrap_err().code(), "input_invalid");
    }
    assert_eq!(reader.history_from_message(account, thread, "b", 1).unwrap_err().code(), "input_invalid");
    for q in ["", "\t\n\u{2003}", &"é".repeat(257), &format!(" {}", "é".repeat(256))] {
        assert_eq!(reader.search_page(account, q, None, 1).unwrap_err().code(), "input_invalid");
    }
    let heads = reader.threads_page(account, None, 1).unwrap().next_cursor.unwrap();
    let history = reader.history_from_message(account, thread, "c", 1).unwrap().next_cursor.unwrap();
    // Preserve B17 cursors exactly, including the ceiling and last message ID.
    assert_eq!(heads, r#"["account-a",null,3,"c"]"#);
    assert_eq!(history, r#"["account-a","thread:opaque",3,"c"]"#);
    let search = reader.search_page(account, "body", None, 1).unwrap().next_cursor.unwrap();
    assert_eq!(reader.threads_page(account, Some(&search), 1).unwrap_err().code(), "input_invalid");
    assert_eq!(reader.history_page(account, thread, Some(&search), 1).unwrap_err().code(), "input_invalid");
    for bad in ["", "?", "[]", &"x".repeat(4097), &heads, &history] {
        assert_eq!(reader.search_page(account, "body", Some(bad), 1).unwrap_err().code(), "input_invalid");
    }
    for changed in [" body", "BODY", "body\n", "bod"] {
        assert_eq!(reader.search_page(account, changed, Some(&search), 1).unwrap_err().code(), "input_invalid");
    }
    let other_db = Database::new();
    let mut other = InboxStore::open(&other_db.path(), "account-b").unwrap();
    initial.account = "account-b".into();
    other.apply_batch(&initial).unwrap();
    assert_eq!(other.search_page("account-b", "body", Some(&search), 1).unwrap_err().code(), "input_invalid");
}

#[test]
fn search_cursors_validate_the_original_ceiling_and_matching_anchor() {
    let db = Database::new();
    let mut store = db.open();
    let mut initial = batch(None, "first", &["a", "b", "c"]);
    initial.messages[1].body = "unrelated".into();
    store.apply_batch(&initial).unwrap();
    let cursor = store.search_page("account-a", "body", None, 1).unwrap().next_cursor.unwrap();
    for (ceiling, id) in [(0, "c"), (4, "c"), (2, "c"), (3, "missing"), (3, "b"), (3, "")] {
        let mut changed: serde_json::Value = serde_json::from_str(&cursor).unwrap();
        changed[2] = ceiling.into();
        changed[3] = id.into();
        assert_eq!(store.search_page("account-a", "body", Some(&changed.to_string()), 1).unwrap_err().code(), "input_invalid");
    }
}

#[test]
fn maximum_queries_and_escaped_identifiers_fit_the_cursor_budget() {
    let db = Database::new();
    let owner = "\"".repeat(512);
    let id = "\\".repeat(512);
    let mut store = InboxStore::open(&db.path(), &owner).unwrap();
    let mut initial = batch(None, "first", &[&id, "a"]);
    initial.account = owner.clone();
    let nul = "\0".repeat(512);
    let utf8 = "🚀".repeat(128);
    for row in &mut initial.messages { row.body = format!("{nul}{utf8}"); }
    initial.messages[0].timestamp_ms = 101;
    store.apply_batch(&initial).unwrap();
    for query in [nul, utf8] {
        let first = store.search_page(&owner, &query, None, 1).unwrap();
        assert_eq!(first.messages, initial.messages[..1]);
        let cursor = first.next_cursor.unwrap();
        assert!(cursor.len() <= 4096);
        let rest = store.search_page(&owner, &query, Some(&cursor), 1).unwrap();
        assert_eq!(rest.messages, initial.messages[1..]);
        assert_eq!(rest.next_cursor, None);
    }
}

#[test]
fn search_and_exact_history_keep_their_own_snapshots_across_backfills() {
    let db = Database::new();
    let account = "account-a";
    let thread = "thread:opaque";
    let mut writer = db.open();
    writer.apply_batch(&batch(None, "first", &["d", "a", "c"])).unwrap();
    let search = writer.search_page(account, "body", None, 2).unwrap();
    assert_eq!(search.messages, [message("d"), message("c")]);
    writer.apply_batch(&batch(Some("first"), "second", &["b", "e"])).unwrap();
    let history = writer.history_from_message(account, thread, "c", 1).unwrap();
    assert_eq!(history.messages, [message("c")]);
    writer.apply_batch(&batch(Some("second"), "third", &["f", "bb"])).unwrap();
    let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
    let remaining = reader.search_page(account, "body", search.next_cursor.as_deref(), 10).unwrap();
    assert_eq!(remaining.messages, [message("a")]);
    assert_eq!(remaining.next_cursor, None);
    let older = reader.history_page(account, thread, history.next_cursor.as_deref(), 10).unwrap();
    assert_eq!(older.messages, [message("b"), message("a")]);
    assert_eq!(older.next_cursor, None);
    assert_eq!(reader.search_page(account, "body", None, 10).unwrap().messages,
        [message("f"), message("e"), message("d"), message("c"), message("bb"), message("b"), message("a")]);
    assert_eq!(reader.history_from_message(account, thread, "c", 10).unwrap().messages,
        [message("c"), message("bb"), message("b"), message("a")]);
}

#[test]
fn search_and_exact_history_revalidate_open_readers_and_stored_rows() {
    let account = "account-a";
    for (damage, code) in [
        ("UPDATE inbox_meta SET account='other'", "owner_mismatch"),
        ("DROP TABLE inbox_sequence", "schema_unsupported"),
        ("UPDATE inbox_messages SET sender_id=''", "input_invalid"),
    ] {
        let db = Database::new();
        let mut writer = db.open();
        writer.initialize_sequence(account, 0).unwrap();
        writer.apply_record(account, 1, Text(&message("a"))).unwrap();
        let reader = InboxStore::open_read_only(&db.path(), account).unwrap();
        Connection::open(db.path()).unwrap().execute_batch(damage).unwrap();
        let original = fs::read(db.path()).unwrap();
        assert_eq!(reader.search_page(account, "no match", None, 1).unwrap_err().code(), code);
        assert_eq!(reader.history_from_message(account, "thread:opaque", "a", 1).unwrap_err().code(), code);
        assert_eq!(fs::read(db.path()).unwrap(), original);
    }
}

#[test]
fn search_scans_past_nonmatches_and_only_continues_for_another_match() {
    let db = Database::new();
    let mut store = db.open();
    let mut initial = batch(None, "first", &[]);
    for i in 0..500 {
        let mut row = message(&format!("{i:03}"));
        if i == 205 || i == 2 { row.body = "needle".into(); }
        initial.messages.push(row);
    }
    store.apply_batch(&initial).unwrap();
    let first = store.search_page("account-a", "needle", None, 1).unwrap();
    assert_eq!(first.messages, [initial.messages[205].clone()]);
    let last = store.search_page("account-a", "needle", first.next_cursor.as_deref(), 1).unwrap();
    assert_eq!(last.messages, [initial.messages[2].clone()]);
    assert_eq!(last.next_cursor, None);
}

#[test]
fn record_mode_requires_explicit_owner_and_excludes_opaque_batches_across_handles() {
    let db = Database::new();
    let mut first = db.open();
    let mut second = db.open();
    assert_eq!(first.sequence_progress("account-a").unwrap(), None);
    assert!(first.apply_record("account-a", 10, Text(&message("early"))).is_err());
    assert_eq!(first.initialize_sequence("account-b", 9).unwrap_err().code(), "owner_mismatch");
    assert_eq!(second.sequence_progress("account-a").unwrap(), None);
    first.initialize_sequence("account-a", 9).unwrap();
    assert_eq!(second.sequence_progress("account-b").unwrap_err().code(), "owner_mismatch");
    assert!(second.initialize_sequence("account-a", 17).is_err());
    assert!(second.apply_batch(&batch(None, "9", &["legacy"])).is_err());
    assert_eq!(second.apply_record("account-b", 10, Text(&message("foreign"))).unwrap_err().code(), "owner_mismatch");
    assert_eq!(second.apply_record("account-b", 9, NoOp { count: None }).unwrap_err().code(), "owner_mismatch");
    drop(first);
    drop(second);
    assert_eq!(InboxStore::open(&db.path(), "account-b").err().unwrap().code(), "owner_mismatch");
    let mut store = db.open();
    assert_eq!(store.sequence_progress("account-a").unwrap(), Some(9));
    assert!(store.initialize_sequence("account-a", 9).is_err());
    for id in ["early", "legacy", "foreign"] { assert!(store.message(id).unwrap().is_none()); }
    let c = Connection::open(db.path()).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM inbox_checkpoints", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn even_an_empty_opaque_batch_prevents_sequence_initialization() {
    let db = Database::new();
    let mut old = db.open();
    let mut stale = db.open();
    let committed = batch(None, "10", &[]);
    old.apply_batch(&committed).unwrap();
    assert!(stale.initialize_sequence("account-a", 10).is_err());
    assert!(stale.apply_record("account-a", 11, Text(&message("lost"))).is_err());
    drop(old);
    drop(stale);
    let mut store = db.open();
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("10"));
    assert!(store.message("lost").unwrap().is_none());
    assert_eq!(store.apply_batch(&committed).unwrap().disposition, BatchDisposition::AlreadyApplied);
    assert_eq!(store.apply_batch(&batch(Some("10"), "a", &[])).unwrap().revision, 2);
}

#[test]
fn record_replay_skips_partial_spans_and_rechecks_progress_across_handles() {
    let db = Database::new();
    let mut a = db.open();
    a.initialize_sequence("account-a", 9).unwrap();
    let mut b = db.open();
    assert_eq!(b.sequence_progress("account-a").unwrap(), Some(9));
    assert_eq!(a.apply_record("account-a", 10, Text(&message("one"))).unwrap(),
        Applied { last_applied: 10, inserted: true });
    assert_eq!(b.apply_record("account-a", 10, NoOp { count: Some(3) }).unwrap(), AlreadyProcessed);
    assert_eq!(b.apply_record("account-a", 13, Text(&message("two"))).unwrap(),
        Gap { expected: 11, received: 13 });
    assert_eq!(a.sequence_progress("account-a").unwrap(), Some(10));
    assert!(a.message("two").unwrap().is_none());
    assert_eq!(a.apply_record("account-a", 11, NoOp { count: Some(2) }).unwrap(),
        Applied { last_applied: 12, inserted: false });
    assert_eq!(b.apply_record("account-a", 13, Text(&message("two"))).unwrap(),
        Applied { last_applied: 13, inserted: true });
    drop(a);
    drop(b);
    let mut store = db.open();
    assert_eq!(store.apply_record("account-a", 10, Text(&message("one"))).unwrap(), AlreadyProcessed);
    assert_eq!(store.apply_record("account-a", 11, NoOp { count: Some(2) }).unwrap(), AlreadyProcessed);
    assert_eq!(store.apply_record("account-a", 13, Text(&message("two"))).unwrap(), AlreadyProcessed);
    assert_eq!(store.sequence_progress("account-a").unwrap(), Some(13));
    let c = Connection::open(db.path()).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM inbox_messages", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
}

#[test]
fn simultaneous_writers_commit_only_one_message_at_the_same_position() {
    let db = Database::new();
    let mut first = db.open();
    first.initialize_sequence("account-a", 9).unwrap();
    let second = db.open();
    let start = std::sync::Barrier::new(2);
    let write = |mut store: InboxStore, id: &str| {
        let record = message(id);
        start.wait();
        store.apply_record("account-a", 10, Text(&record)).unwrap()
    };
    let (left, right) = std::thread::scope(|scope| {
        let other = scope.spawn(|| write(first, "left"));
        let right = write(second, "right");
        (other.join().unwrap(), right)
    });
    let committed = Applied { last_applied: 10, inserted: true };
    let (winner, loser) = if left == committed {
        assert_eq!(right, AlreadyProcessed);
        ("left", "right")
    } else {
        assert_eq!((left, right), (AlreadyProcessed, committed));
        ("right", "left")
    };
    let store = db.open();
    assert_eq!(store.sequence_progress("account-a").unwrap(), Some(10));
    assert_eq!(store.message(winner).unwrap(), Some(message(winner)));
    assert_eq!(store.message(loser).unwrap(), None);
}

#[test]
fn record_failure_rolls_back_only_the_current_message_and_progress() {
    let db = Database::new();
    let mut store = db.open();
    store.initialize_sequence("account-a", 9).unwrap();
    store.apply_record("account-a", 10, Text(&message("first"))).unwrap();
    let mut conflict = message("first");
    conflict.body = "changed".into();
    assert_eq!(store.apply_record("account-a", 11, Text(&conflict)).unwrap_err().code(), "message_conflict");
    assert_eq!(store.sequence_progress("account-a").unwrap(), Some(10));
    assert_eq!(store.apply_record("account-a", 11, Text(&message("first"))).unwrap(),
        Applied { last_applied: 11, inserted: false });
    let c = Connection::open(db.path()).unwrap();
    c.execute_batch("CREATE TRIGGER fail_record BEFORE UPDATE ON inbox_sequence
        WHEN NEW.last_applied = 12 BEGIN SELECT RAISE(ABORT, 'progress failure'); END;").unwrap();
    assert!(store.apply_record("account-a", 12, Text(&message("later"))).is_err());
    drop(store);
    drop(c);
    let mut store = db.open();
    assert_eq!(store.message("first").unwrap(), Some(message("first")));
    assert!(store.message("later").unwrap().is_none());
    assert_eq!(store.sequence_progress("account-a").unwrap(), Some(11));
    Connection::open(db.path()).unwrap().execute_batch("DROP TRIGGER fail_record;").unwrap();
    assert_eq!(store.apply_record("account-a", 12, Text(&message("later"))).unwrap(),
        Applied { last_applied: 12, inserted: true });
}

#[test]
fn record_counts_and_signed_sequence_wrap_survive_reopen() {
    let db = Database::new();
    let mut store = db.open();
    store.initialize_sequence("account-a", i64::MAX - 6).unwrap();
    for (start, count) in (i64::MAX - 5..i64::MAX).zip([None, Some(i32::MIN), Some(-1), Some(0), Some(1)]) {
        assert_eq!(store.apply_record("account-a", start, NoOp { count }).unwrap(),
            Applied { last_applied: start, inserted: false });
    }
    assert_eq!(store.apply_record("account-a", i64::MAX, NoOp { count: Some(2) }).unwrap(),
        Applied { last_applied: i64::MIN, inserted: false });
    drop(store);
    let mut store = db.open();
    assert_eq!(store.sequence_progress("account-a").unwrap(), Some(i64::MIN));
    assert_eq!(store.apply_record("account-a", i64::MIN + 1, NoOp { count: Some(i32::MAX) }).unwrap(),
        Applied { last_applied: i64::MIN + 2_147_483_647, inserted: false });
}

#[test]
fn damaged_record_state_cannot_be_reseeded_or_reopened_as_an_opaque_inbox() {
    for damage in [
        "DROP TABLE inbox_sequence",
        "DELETE FROM inbox_sequence",
        "DROP TABLE inbox_sequence; CREATE TABLE inbox_sequence(singleton INTEGER, last_applied TEXT);
         INSERT INTO inbox_sequence VALUES(1, 'unknown')",
    ] {
        let db = Database::new();
        let mut store = db.open();
        store.initialize_sequence("account-a", 9).unwrap();
        Connection::open(db.path()).unwrap().execute_batch(damage).unwrap();
        assert!(store.sequence_progress("account-a").is_err());
        assert!(store.initialize_sequence("account-a", 9).is_err());
        assert!(store.apply_record("account-a", 10, Text(&message("lost"))).is_err());
        assert!(store.apply_batch(&batch(None, "first", &["legacy"])).is_err());
        drop(store);
        assert!(InboxStore::open(&db.path(), "account-a").is_err());
        let c = Connection::open(db.path()).unwrap();
        assert_eq!(c.query_row("SELECT count(*) FROM inbox_messages", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    }
}

#[test]
fn messages_and_checkpoint_commit_together_and_survive_reopen() {
    let db = Database::new();
    let mut store = db.open();
    assert_eq!(store.checkpoint().unwrap(), None);
    let commit = store.apply_batch(&batch(None, "cursor z", &["m:1", "m:2"])).unwrap();
    assert_eq!(commit.disposition, BatchDisposition::Applied);
    assert_eq!((commit.revision, commit.inserted), (1, 2));
    drop(store);
    let store = db.open();
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("cursor z"));
    assert_eq!(store.message("m:2").unwrap(), Some(message("m:2")));
    // Independent SQL check observes one committed checkpoint and both payloads.
    let c = Connection::open(db.path()).unwrap();
    assert_eq!(c.query_row("SELECT count(*) FROM inbox_messages", [], |r| r.get::<_, i64>(0)).unwrap(), 2);
    assert_eq!(c.query_row("SELECT checkpoint FROM inbox_meta", [], |r| r.get::<_, String>(0)).unwrap(), "cursor z");
}

#[test]
fn exact_latest_replay_is_idempotent_and_changed_payload_is_rejected() {
    let db = Database::new();
    let first = batch(None, "opaque:one", &["id1", "id2"]);
    let mut store = db.open();
    store.apply_batch(&first).unwrap();
    drop(store);
    let mut store = db.open();
    let replay = store.apply_batch(&first).unwrap();
    assert_eq!(replay.disposition, BatchDisposition::AlreadyApplied);
    assert_eq!((replay.revision, replay.inserted), (1, 0));
    let mut conflicting = first.clone();
    conflicting.messages[1].body = "changed".into();
    assert_eq!(store.apply_batch(&conflicting).unwrap_err().code(), "message_conflict");
    let mut incomplete = first;
    incomplete.messages.pop();
    assert_eq!(store.apply_batch(&incomplete).unwrap_err().code(), "checkpoint_conflict");
    assert_eq!(store.message("id2").unwrap(), Some(message("id2")));
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("opaque:one"));
}

#[test]
fn stale_checkpoint_and_cross_account_batch_cannot_write() {
    let db = Database::new();
    let mut store = db.open();
    store.apply_batch(&batch(None, "current", &["old"])).unwrap();
    assert_eq!(store.apply_batch(&batch(None, "future", &["new"])).unwrap_err().code(), "checkpoint_stale");
    let mut foreign = batch(Some("current"), "future", &["foreign"]);
    foreign.account = "account-b".into();
    assert_eq!(store.apply_batch(&foreign).unwrap_err().code(), "owner_mismatch");
    assert!(store.message("new").unwrap().is_none());
    assert!(store.message("foreign").unwrap().is_none());
    drop(store);
    assert_eq!(InboxStore::open(&db.path(), "account-b").err().unwrap().code(), "owner_mismatch");
    assert_eq!(db.open().checkpoint().unwrap().as_deref(), Some("current"));
}

#[test]
fn duplicate_same_messages_across_batches_advance_checkpoint_without_extra_rows() {
    let db = Database::new();
    let mut store = db.open();
    store.apply_batch(&batch(None, "z", &["id"])).unwrap();
    // Cursors are opaque; lexical decrease is a valid transition.
    let commit = store.apply_batch(&batch(Some("z"), "a", &["id", "new"])).unwrap();
    assert_eq!((commit.revision, commit.inserted), (2, 1));
    let mut conflict = batch(Some("a"), "third", &["fresh", "id"]);
    conflict.messages[1].thread_id = "different-thread".into();
    assert_eq!(store.apply_batch(&conflict).unwrap_err().code(), "message_conflict");
    assert!(store.message("fresh").unwrap().is_none());
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("a"));
    // Even a correct CAS cannot recycle a previously committed opaque cursor.
    assert_eq!(store.apply_batch(&batch(Some("a"), "z", &[])).unwrap_err().code(), "checkpoint_conflict");
}

#[test]
fn injected_midbatch_sql_failure_rolls_back_message_receipt_revision_and_checkpoint() {
    let db = Database::new();
    let mut store = db.open();
    store.apply_batch(&batch(None, "one", &["existing"])).unwrap();
    let c = Connection::open(db.path()).unwrap();
    c.execute_batch("CREATE TRIGGER fail_second BEFORE INSERT ON inbox_messages WHEN NEW.id='fail' BEGIN SELECT RAISE(ABORT,'injected failure'); END;").unwrap();
    assert_eq!(store.apply_batch(&batch(Some("one"), "two", &["first", "fail"])).unwrap_err().code(), "storage_error");
    drop(store);
    let mut store = db.open();
    assert!(store.message("first").unwrap().is_none());
    assert!(store.message("fail").unwrap().is_none());
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("one"));
    assert_eq!(c.query_row("SELECT revision FROM inbox_meta", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(c.query_row("SELECT count(*) FROM inbox_checkpoints WHERE cursor='two'", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    c.execute_batch("DROP TRIGGER fail_second;").unwrap();
    let retried = store.apply_batch(&batch(Some("one"), "two", &["first", "fail"])).unwrap();
    assert_eq!((retried.revision, retried.inserted), (2, 2));
}

#[test]
fn checkpoint_publication_failure_rolls_back_all_preceding_message_writes() {
    let db = Database::new();
    let mut store = db.open();
    let c = Connection::open(db.path()).unwrap();
    c.execute_batch("CREATE TRIGGER fail_checkpoint BEFORE UPDATE ON inbox_meta BEGIN SELECT RAISE(ABORT,'checkpoint failure'); END;").unwrap();
    assert_eq!(store.apply_batch(&batch(None, "first", &["one", "two"])).unwrap_err().code(), "storage_error");
    drop(store);
    let mut store = db.open();
    assert_eq!(store.checkpoint().unwrap(), None);
    assert!(store.message("one").unwrap().is_none());
    assert_eq!(c.query_row("SELECT count(*) FROM inbox_checkpoints", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
    c.execute_batch("DROP TRIGGER fail_checkpoint;").unwrap();
    assert_eq!(store.apply_batch(&batch(None, "first", &["one", "two"])).unwrap().revision, 1);
}

#[test]
fn orphan_journal_is_preserved_without_creating_a_new_database() {
    let db = Database::new();
    let journal = db.0.join("inbox.sqlite-journal");
    fs::write(&journal, b"recovery bytes").unwrap();
    assert_eq!(InboxStore::open(&db.path(), "account-a").err().unwrap().code(), "storage_recovery_required");
    assert!(!db.path().exists());
    assert_eq!(fs::read(journal).unwrap(), b"recovery bytes");
}

#[test]
fn concurrent_stores_check_cas_under_write_lock_and_empty_batches_are_durable() {
    let db = Database::new();
    let mut a = db.open();
    let mut b = db.open();
    a.apply_batch(&batch(None, "first", &[])).unwrap();
    assert_eq!(b.apply_batch(&batch(None, "other", &["lost"])).unwrap_err().code(), "checkpoint_stale");
    b.apply_batch(&batch(Some("first"), "second", &[])).unwrap();
    drop(a); drop(b);
    let mut store = db.open();
    let result = store.apply_batch(&batch(Some("first"), "second", &[])).unwrap();
    assert_eq!(result.disposition, BatchDisposition::AlreadyApplied);
    assert_eq!(result.revision, 2);
}

#[test]
fn invalid_batches_and_existing_foreign_files_are_preserved() {
    let db = Database::new();
    let mut store = db.open();
    for invalid in [batch(None, "", &[]), batch(None, "ok", &["same", "same"])] {
        assert_eq!(store.apply_batch(&invalid).unwrap_err().code(), "input_invalid");
    }
    let mut invalid = batch(None, "ok", &["id"]);
    invalid.messages[0].timestamp_ms = u64::MAX;
    assert_eq!(store.apply_batch(&invalid).unwrap_err().code(), "input_invalid");
    invalid.messages[0].timestamp_ms = 0;
    invalid.messages[0].body = "x".repeat(64 * 1024 + 1);
    assert_eq!(store.apply_batch(&invalid).unwrap_err().code(), "input_invalid");
    assert_eq!(store.checkpoint().unwrap(), None);
    let other = db.0.join("foreign.sqlite");
    fs::write(&other, b"not an inbox database").unwrap();
    assert!(InboxStore::open(&other, "account-a").is_err());
    assert_eq!(fs::read(other).unwrap(), b"not an inbox database");
}
