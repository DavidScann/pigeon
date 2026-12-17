#![cfg(feature = "sqlite")]

use messenger_core::sqlite::{
    StorageError,
    inbox::{
        ActivityChange::{self, *},
        ActivityResult, ComposeAction, InboxBatch, InboxMessage, InboxReader, InboxRecord,
        InboxStore, LocalActivity, LocalReaction as Emoji,
        PageRequest::{self, *},
        ReadState,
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

const ACCOUNT: &str = " 07🧵";
const THREAD: &str = "07 / '🪐";
const OTHER: &str = "7 / '🪐";
const HEAD: &str = "z:2💬";

struct Files(PathBuf);
impl Files {
    fn new(sequence: bool) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "inbox-activity-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let files = Self(dir);
        let mut db = InboxStore::open(&files.path(), ACCOUNT).unwrap();
        let messages = vec![
            message("x", THREAD, 1),
            message("y", THREAD, 2),
            message(HEAD, THREAD, 2),
            message("other", OTHER, 0),
        ];
        if sequence {
            db.initialize_sequence(ACCOUNT, 10).unwrap();
            for (i, row) in messages.iter().enumerate() {
                db.apply_record(ACCOUNT, 11 + i as i64, InboxRecord::Text(row))
                    .unwrap();
            }
        } else {
            db.apply_batch(&InboxBatch {
                account: ACCOUNT.into(),
                expected_checkpoint: None,
                next_checkpoint: "1".into(),
                messages,
            })
            .unwrap();
        }
        files
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    fn activity(&self) -> PathBuf {
        self.0.join("inbox.sqlite.activity")
    }
    fn change(
        &self,
        id: &str,
        revision: u64,
        action: ActivityChange,
    ) -> Result<ActivityResult, StorageError> {
        InboxReader::default().change_activity(&self.path(), ACCOUNT, THREAD, id, revision, action)
    }
    fn read(&self, request: PageRequest<'_>) -> Vec<LocalActivity> {
        let page = InboxReader::default()
            .page_with_activity(&self.path(), ACCOUNT, request, None, 50)
            .unwrap();
        let rows = page.activity.unwrap();
        assert_eq!(rows.len(), page.received.messages.len());
        rows
    }
}
impl Drop for Files {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn message(id: &str, thread: &str, time: u64) -> InboxMessage {
    InboxMessage {
        id: id.into(),
        thread_id: thread.into(),
        sender_id: "sender".into(),
        body: format!("body {id}"),
        timestamp_ms: time,
    }
}

#[test]
fn local_choices_persist_without_touching_drafts_or_received_records() {
    for sequence in [false, true] {
        let files = Files::new(sequence);
        let mut reader = InboxReader::default();
        let path = files.path();
        let input = fs::read(&path).unwrap();
        let draft = reader
            .compose(
                &path,
                ACCOUNT,
                THREAD,
                ComposeAction::Save {
                    expected: 0,
                    draft: "draft",
                },
            )
            .unwrap();
        let draft_bytes = fs::read(files.0.join("inbox.sqlite.compose")).unwrap();
        assert_eq!(files.read(Threads), vec![LocalActivity::default(); 2]);
        assert_eq!(
            files.read(History(THREAD)),
            vec![LocalActivity::default(); 3]
        );
        assert!(!files.change("x", 0, React(Emoji::None)).unwrap().conflict);
        assert!(files.change(HEAD, 7, MarkRead).unwrap().conflict);
        assert!(!files.activity().exists());
        let liked = files.change("y", 0, React(Emoji::Like)).unwrap();
        assert_eq!(liked.current.reaction_revision, 1);
        assert_eq!(files.change("y", 0, React(Emoji::Like)).unwrap(), liked);
        let heart = files.change(HEAD, 0, React(Emoji::Heart)).unwrap();
        assert_eq!(heart.current.reaction, Emoji::Heart);
        let read = files.change(HEAD, 0, MarkRead).unwrap();
        assert_eq!(read.current.read, ReadState::Read);
        assert_eq!(read.current.reaction, Emoji::Heart);
        assert_eq!(read.current.read_revision, 1);
        assert_eq!(
            files.read(Threads),
            vec![read.current, LocalActivity::default()]
        );
        assert_eq!(
            files.read(History(THREAD)),
            vec![read.current, liked.current, LocalActivity::default()]
        );
        assert_eq!(files.read(Search("body y")), vec![liked.current]);
        assert_eq!(files.read(History(OTHER)), vec![LocalActivity::default()]);
        let centered = reader
            .page_with_activity(
                &path,
                ACCOUNT,
                FromMessage {
                    thread: THREAD,
                    id: "y",
                },
                None,
                1,
            )
            .unwrap();
        assert_eq!(centered.activity.unwrap(), vec![liked.current]);
        let older = reader
            .page_with_activity(
                &path,
                ACCOUNT,
                History(THREAD),
                centered.received.next_cursor.as_deref(),
                1,
            )
            .unwrap();
        assert_eq!(older.received.messages[0].id, "x");
        assert_eq!(older.activity.unwrap()[0], LocalActivity::default());
        let newer = reader
            .page_with_activity(
                &path,
                ACCOUNT,
                Newer(THREAD),
                centered.received.newer_cursor.as_deref(),
                1,
            )
            .unwrap();
        assert_eq!(newer.received.messages[0].id, HEAD);
        assert_eq!(newer.activity.unwrap()[0], heart.current);
        let unread = files.change(HEAD, 1, MarkUnread).unwrap();
        assert_eq!(unread.current.read, ReadState::Unread);
        assert_eq!(unread.current.read_revision, 2);
        let stale = files.change(HEAD, 1, MarkRead).unwrap();
        assert!(stale.conflict);
        assert_eq!(stale.current, unread.current);
        let cleared = files.change("y", 1, React(Emoji::None)).unwrap();
        assert_eq!(cleared.current.reaction_revision, 2);
        let replay = files.change("y", 0, React(Emoji::Like)).unwrap();
        assert!(replay.conflict);
        assert_eq!(replay.current, cleared.current);
        let heads = reader
            .page_with_activity(&path, ACCOUNT, Threads, None, 1)
            .unwrap();
        assert_eq!(heads.previews.unwrap().unwrap()[0].excerpt, "draft");
        assert_eq!(heads.activity.unwrap()[0], unread.current);
        assert_eq!(
            reader
                .compose(&path, ACCOUNT, THREAD, ComposeAction::Load)
                .unwrap(),
            draft
        );
        assert_eq!(fs::read(&path).unwrap(), input);
        assert_eq!(
            fs::read(files.0.join("inbox.sqlite.compose")).unwrap(),
            draft_bytes
        );
    }
}

#[test]
fn a_new_head_becomes_unread_but_backfill_does_not_move_the_marker() {
    let files = Files::new(true);
    files.change(HEAD, 0, MarkRead).unwrap();
    let original = fs::read(files.activity()).unwrap();
    let mut writer = InboxStore::open_existing(&files.path(), ACCOUNT).unwrap();
    writer
        .apply_record(
            ACCOUNT,
            15,
            InboxRecord::Text(&message("backfill", THREAD, 0)),
        )
        .unwrap();
    assert_eq!(files.read(Threads)[0].read, ReadState::Read);
    writer
        .apply_record(ACCOUNT, 16, InboxRecord::Text(&message("zz", THREAD, 2)))
        .unwrap();
    assert_eq!(files.read(Threads)[0].read, ReadState::Unread);
    assert_eq!(
        files.change(HEAD, 1, MarkRead).unwrap_err().code(),
        "activity_stale"
    );
    assert_eq!(fs::read(files.activity()).unwrap(), original);
    assert_eq!(
        files
            .change("zz", 1, MarkRead)
            .unwrap()
            .current
            .read_revision,
        2
    );
    assert_eq!(files.read(Threads)[0].read, ReadState::Read);
    assert_eq!(writer.sequence_progress(ACCOUNT).unwrap(), Some(16));
}

#[test]
fn unknown_targets_and_malformed_values_never_create_an_activity_file() {
    let files = Files::new(false);
    let mut reader = InboxReader::default();
    for (owner, thread, id) in [
        (ACCOUNT, "", HEAD),
        (ACCOUNT, THREAD, ""),
        (ACCOUNT, THREAD, "missing"),
        (ACCOUNT, THREAD, "other"),
        ("07🧵", THREAD, HEAD),
        (ACCOUNT, OTHER, HEAD),
    ] {
        assert!(
            reader
                .change_activity(&files.path(), owner, thread, id, 0, React(Emoji::Wow))
                .is_err()
        );
    }
    assert!(files.change("x", 0, MarkRead).is_err());
    assert!(files.change(HEAD, u64::MAX, MarkUnread).is_err());
    assert!(
        reader
            .page_with_activity(
                &files.path(),
                ACCOUNT,
                FromMessage {
                    thread: THREAD,
                    id: HEAD
                },
                Some("invalid"),
                1
            )
            .is_err()
    );
    assert!(
        reader
            .page_with_activity(&files.path(), ACCOUNT, Newer(THREAD), None, 1)
            .is_err()
    );
    assert!(!files.activity().exists());
    for code in [-1, 7, 250, i64::MAX] {
        assert!(Emoji::try_from(code).is_err());
    }
    for code in 0..=6 {
        assert_eq!(Emoji::try_from(code).unwrap() as i64, code);
    }
}

#[test]
fn concurrent_first_choices_have_one_winner() {
    let files = Files::new(false);
    let barrier = Barrier::new(2);
    let act = |reaction| {
        barrier.wait();
        files.change(HEAD, 0, React(reaction)).unwrap()
    };
    let (a, b) = std::thread::scope(|s| {
        let first = s.spawn(|| act(Emoji::Heart));
        let second = s.spawn(|| act(Emoji::Sad));
        (first.join().unwrap(), second.join().unwrap())
    });
    assert_ne!(a.conflict, b.conflict);
    assert_eq!(a.current, b.current);
    assert_eq!(a.current, files.read(Threads)[0]);
}

#[test]
fn refused_metadata_does_not_break_history_or_modify_the_companion() {
    for sql in [
        "UPDATE activity_meta SET account='other'",
        "UPDATE activity_reactions SET revision=-1",
        "UPDATE activity_reactions SET reaction=8",
        "UPDATE activity_threads SET unread=3",
        "UPDATE activity_threads SET head=''",
        "PRAGMA user_version=7",
        "PRAGMA application_id=0",
        "CREATE TABLE unrelated (i INTEGER)",
    ] {
        let files = Files::new(true);
        files.change(HEAD, 0, React(Emoji::Laugh)).unwrap();
        files.change(HEAD, 0, MarkRead).unwrap();
        let db = Connection::open(files.activity()).unwrap();
        db.execute_batch("PRAGMA ignore_check_constraints=ON")
            .unwrap();
        db.execute_batch(sql).unwrap();
        drop(db);
        let before = fs::read(files.activity()).unwrap();
        let page = InboxReader::default()
            .page_with_activity(&files.path(), ACCOUNT, Threads, None, 10)
            .unwrap();
        assert_eq!(page.received.messages.len(), 2);
        assert!(page.activity.is_err(), "{sql}");
        assert!(files.change(HEAD, 1, MarkUnread).is_err(), "{sql}");
        assert_eq!(before, fs::read(files.activity()).unwrap());
    }
}

#[test]
fn recovery_files_remain_intact_even_before_first_write() {
    for suffix in ["-journal", "-shm", "-wal"] {
        let files = Files::new(true);
        let sidecar = files.0.join(format!("inbox.sqlite.activity{suffix}"));
        fs::write(&sidecar, b"keep").unwrap();
        assert!(files.change(HEAD, 0, React(Emoji::Heart)).is_err());
        assert!(!files.activity().exists());
        assert_eq!(fs::read(&sidecar).unwrap(), b"keep");
    }
}
