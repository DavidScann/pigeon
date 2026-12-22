use super::*;
use crate::sqlite::inbox::{InboxMessage, InboxStore, PlainRemoval, ThreadMeta};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "inbox-gallery-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("db")
    }
    /// A plain chat "chat" and an encrypted chat "sealed".
    fn store(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.path(), "7").unwrap();
        let meta = |id: &str, kind: i64| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted: kind == 15,
            last_activity_ms: 1,
            unread_count: None,
            has_messages: false,
        };
        store
            .upsert_threads("7", &[meta("chat", 1), meta("sealed", 15), meta("elsewhere", 1)])
            .unwrap();
        store
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn add(store: &mut InboxStore, thread: &str, id: &str, at: u64, kind: MessageKind, body: &str) {
    let message = InboxMessage {
        id: id.into(),
        thread_id: thread.into(),
        sender_id: "8".into(),
        body: body.into(),
        timestamp_ms: at,
    };
    if kind == MessageKind::Text {
        store
            .connection
            .execute(
                "INSERT INTO inbox_messages VALUES(?1,?2,'8',?3,?4)",
                rusqlite::params![id, thread, body, at as i64],
            )
            .unwrap();
    } else {
        store.insert_attachment("7", &message, kind).unwrap();
    }
}

/// Every page of a tab, checking page sizes on the way.
fn all(path: &Path, thread: &str, tab: GalleryTab, limit: usize) -> Vec<String> {
    let mut reader = InboxReader::default();
    let mut cursor = None;
    let mut found = Vec::new();
    for _ in 0..10_000 {
        let page = reader.gallery(path, "7", thread, tab, cursor.as_deref(), limit).unwrap();
        assert!(page.items.len() <= limit);
        found.extend(page.items.into_iter().map(|i| i.id));
        cursor = page.next_cursor;
        if cursor.is_none() {
            return found;
        }
    }
    panic!("the cursor never ended");
}

#[test]
fn tabs_list_newest_first_and_pages_have_no_gap_or_repeat() {
    let dir = Directory::new();
    let mut store = dir.store();
    let kinds = [
        MessageKind::Image,
        MessageKind::Video,
        MessageKind::Document,
        MessageKind::Audio,
        MessageKind::Voice,
        MessageKind::Sticker,
        MessageKind::Other,
        MessageKind::Text,
    ];
    // Many messages share a time, so the ID has to break ties.
    for i in 0..240u64 {
        let kind = kinds[i as usize % kinds.len()];
        add(&mut store, "chat", &format!("m{i:03}"), 1_000 + i / 7, kind, "plain words");
    }
    add(&mut store, "elsewhere", "other-chat", 9_000, MessageKind::Image, "");
    drop(store);
    let expected = |wanted: &[usize]| {
        let mut ids: Vec<(u64, String)> = (0..240u64)
            .filter(|i| wanted.contains(&(*i as usize % 8)))
            .map(|i| (1_000 + i / 7, format!("m{i:03}")))
            .collect();
        ids.sort_by(|a, b| b.cmp(a));
        ids.into_iter().map(|p| p.1).collect::<Vec<_>>()
    };
    for limit in [1, 7, 60, 100] {
        assert_eq!(all(&dir.path(), "chat", GalleryTab::Media, limit), expected(&[0, 1]), "media by {limit}");
        assert_eq!(all(&dir.path(), "chat", GalleryTab::Files, limit), expected(&[2, 3, 4]), "files by {limit}");
    }
    assert!(all(&dir.path(), "chat", GalleryTab::Links, 60).is_empty());
    assert!(all(&dir.path(), "absent", GalleryTab::Media, 60).is_empty());
}

#[test]
fn unsent_removed_and_withdrawn_messages_never_appear_and_leave_an_open_list() {
    let dir = Directory::new();
    let mut store = dir.store();
    for (i, id) in ["a", "b", "c", "d"].iter().enumerate() {
        add(&mut store, "chat", id, 10 + i as u64, MessageKind::Image, "see example.org");
        add(&mut store, "sealed", &format!("s{id}"), 10 + i as u64, MessageKind::Image, "see example.org");
    }
    let ids = |list: &[&str]| list.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let shown = all(&dir.path(), "chat", GalleryTab::Media, 2);
    assert_eq!(shown, ids(&["d", "c", "b", "a"]));
    let mut reader = InboxReader::default();
    let first = reader.gallery(&dir.path(), "7", "chat", GalleryTab::Media, None, 2).unwrap();

    store.apply_unsend("7", "d", "8").unwrap();
    store.withdraw_plain("7", &[("chat".into(), "c".into())]).unwrap();
    store.remove_plain("7", &[PlainRemoval::Message { thread: "chat", id: "b" }]).unwrap();
    assert!(store.remove_local("7", "sealed", "sd").unwrap());
    for tab in [GalleryTab::Media, GalleryTab::Links] {
        assert_eq!(all(&dir.path(), "chat", tab, 2), ids(&["a"]));
        assert_eq!(all(&dir.path(), "sealed", tab, 2), ids(&["sc", "sb", "sa"]));
        let kept = reader.gallery_current(&dir.path(), "7", "chat", tab, &shown).unwrap().items;
        assert_eq!(kept.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["a"]);
    }
    // The cursor taken at "c" still continues although that message is gone.
    let rest = reader
        .gallery(&dir.path(), "7", "chat", GalleryTab::Media, first.next_cursor.as_deref(), 2)
        .unwrap();
    assert_eq!(rest.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["a"]);
    // A message of another chat is not confirmed through this one.
    assert!(reader
        .gallery_current(&dir.path(), "7", "chat", GalleryTab::Media, &ids(&["sa"]))
        .unwrap()
        .items
        .is_empty());
}

#[test]
fn links_are_the_messages_that_hold_a_web_address() {
    for yes in [
        "https://example.org/a?b=1",
        "read HTTP://EXAMPLE.ORG",
        "(see www.example.org).",
        "example.org",
        "docs.example.co.uk/path#part",
        "héllo.рф",
        "shop.example.org:8443/x",
        "(https://example.org)",
    ] {
        assert!(has_web_address(yes), "{yes}");
    }
    for no in [
        "", "hello there", "ok. Then", "e.g. this", "3.14", "a..b", "someone@example.org",
        "mailto:someone@example.org", "intent://open.example", ".org", "version v1.2.3",
    ] {
        assert!(!has_web_address(no), "{no}");
    }
    let dir = Directory::new();
    let mut store = dir.store();
    add(&mut store, "chat", "text", 1, MessageKind::Text, "go to example.org today");
    add(&mut store, "chat", "caption", 2, MessageKind::Image, "from https://example.org/p");
    add(&mut store, "chat", "plain", 3, MessageKind::Text, "no address here");
    add(&mut store, "chat", "named", 4, MessageKind::Document, "notes.zip");
    add(&mut store, "chat", "edited", 5, MessageKind::Text, "example.org");
    assert_eq!(all(&dir.path(), "chat", GalleryTab::Links, 1), ["edited", "caption", "text"]);
    store.apply_edit("7", "edited", "8", "never mind", 9).unwrap();
    let mut reader = InboxReader::default();
    let kept = reader
        .gallery_current(&dir.path(), "7", "chat", GalleryTab::Links, &["edited".into(), "caption".into()])
        .unwrap()
        .items;
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].body, "from https://example.org/p");
    assert_eq!(all(&dir.path(), "chat", GalleryTab::Links, 60), ["caption", "text"]);
    // The name of a plain document is not among its saved words, but an encrypted one's is.
    assert!(!reader.gallery(&dir.path(), "7", "chat", GalleryTab::Files, None, 1).unwrap().encrypted);
    assert!(reader.gallery(&dir.path(), "7", "sealed", GalleryTab::Files, None, 1).unwrap().encrypted);
}

#[test]
fn cursors_and_sizes_are_checked() {
    let dir = Directory::new();
    let mut store = dir.store();
    for i in 0..3 {
        add(&mut store, "chat", &format!("m{i}"), i, MessageKind::Image, "");
    }
    drop(store);
    let mut reader = InboxReader::default();
    let token = reader.gallery(&dir.path(), "7", "chat", GalleryTab::Media, None, 1).unwrap().next_cursor.unwrap();
    for (thread, tab, cursor, limit) in [
        ("elsewhere", GalleryTab::Media, Some(token.as_str()), 1),
        ("chat", GalleryTab::Files, Some(token.as_str()), 1),
        ("chat", GalleryTab::Media, Some("junk"), 1),
        ("chat", GalleryTab::Media, None, 0),
        ("chat", GalleryTab::Media, None, GALLERY_PAGE_MAX + 1),
    ] {
        assert!(reader.gallery(&dir.path(), "7", thread, tab, cursor, limit).is_err());
    }
    assert!(reader.gallery(&dir.path(), "8", "chat", GalleryTab::Media, None, 1).is_err());
    assert!(reader
        .gallery_current(&dir.path(), "7", "chat", GalleryTab::Media, &vec!["m0".into(); GALLERY_CHECK_MAX + 1])
        .is_err());
}

#[test]
fn a_large_history_is_walked_in_bounded_steps_on_the_thread_index() {
    let dir = Directory::new();
    let store = dir.store();
    // One photo among every five thousand messages, more than one call may look at.
    store
        .connection
        .execute_batch(
            "BEGIN;
            WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<30000)
            INSERT INTO inbox_messages SELECT printf('h%06d',i),'chat','8','words',i FROM seq;
            INSERT INTO inbox_message_state(message_id,kind,unsent)
            SELECT id,1,0 FROM inbox_messages WHERE timestamp_ms%5000=1;
            COMMIT;",
        )
        .unwrap();
    for sql in [PAGE, ONE] {
        let mut explain = store.connection.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let count = explain.parameter_count();
        let args = vec![1i64; count];
        let plan: Vec<String> = explain
            .query_map(rusqlite::params_from_iter(args), |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(plan.len() >= 2, "{plan:?}");
        for step in &plan {
            assert!(step.starts_with("SEARCH ") && !step.contains("TEMP B-TREE"), "{plan:?}");
        }
        if sql == PAGE {
            assert!(plan.iter().any(|s| s.contains("USING INDEX inbox_thread_messages (thread_id=?")), "{plan:?}");
        }
    }
    drop(store);
    let mut reader = InboxReader::default();
    let first = reader.gallery(&dir.path(), "7", "chat", GalleryTab::Media, None, 60).unwrap();
    // The newest 4,000 messages hold no photo: an empty page that continues.
    assert!(first.items.is_empty());
    assert!(first.next_cursor.is_some());
    assert_eq!(
        all(&dir.path(), "chat", GalleryTab::Media, 60),
        ["h025001", "h020001", "h015001", "h010001", "h005001", "h000001"]
    );
}
