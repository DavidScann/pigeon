use super::*;
use crate::web_connector::attachments::Link;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use messenger_core::sqlite::inbox::{InboxBatch, PlainMedia};
use messenger_protocol::lightspeed::AttachmentRange;

const T0: i64 = 1_700_000_000_000;

struct Fixture {
    root: PathBuf,
    db: InboxStore,
    shared: Shared,
    now: Instant,
    sent: Vec<(i64, MediaGroup, i64)>,
}

/// An ID as the server makes them, of a message sent `n` seconds after `T0`.
fn id(n: i64) -> String {
    let mut bytes = vec![0x80; 13];
    bytes.extend(((T0 + n * 1_000) as u64) .wrapping_shl(16).to_be_bytes());
    format!("mid.${}x", URL_SAFE_NO_PAD.encode(bytes))
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("lost-links-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("db");
        let mut db = InboxStore::open(&path, "7").unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 500,
            unread_count: None,
            has_messages: false,
        };
        db.upsert_threads("7", &[meta("42", 1, false), meta("43", 15, true)]).unwrap();
        let message = |n: i64| InboxMessage {
            id: id(n),
            thread_id: "42".into(),
            sender_id: "8".into(),
            body: String::new(),
            timestamp_ms: (T0 + n * 1_000) as u64,
        };
        let text = InboxMessage { id: id(9), body: "synthetic".into(), ..message(9) };
        db.apply_batch(&InboxBatch {
            account: "7".into(),
            expected_checkpoint: None,
            next_checkpoint: "1".into(),
            messages: vec![text],
        })
        .unwrap();
        for (n, kind) in [(1, MessageKind::Image), (2, MessageKind::Video), (3, MessageKind::Document)] {
            let original = message(n);
            db.apply_plain_media("7", &[PlainMedia { thread: "42", id: &original.id, original: Some(&original), kind }])
                .unwrap();
        }
        let shared = Shared::new(false);
        shared.set_phase(Phase::Live);
        shared.inbox.set((path, "7".into())).unwrap();
        Self { root, db, shared, now: Instant::now(), sent: Vec::new() }
    }

    fn show(&mut self, n: i64) {
        self.shared.lost_link("42", &id(n), self.now);
    }

    fn drain(&mut self) {
        let sent = &mut self.sent;
        self.shared.dispatch_lost_links(&self.db, self.now, |thread, group, before| {
            sent.push((thread, group, before));
            Some(sent.len() as i64)
        });
    }

    fn range(&self, thread_key: i64, group: MediaGroup) {
        self.shared.observe_lost_links(&[Record::AttachmentRange(AttachmentRange {
            thread_key,
            group: group as i64,
            min_timestamp_ms: Some(T0),
            has_more_before: true,
        })]);
    }

    fn link(&self, n: i64) {
        let link = Link { url: "https://example.fbcdn.net/synthetic".into(), kind: Some(1), ..Link::default() };
        lock(&self.shared.pictures).attachments.remember(("42".into(), id(n)), link);
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_page_that_ends_with_the_message_is_asked_for_once() {
    let mut f = Fixture::new();
    f.show(1);
    f.show(3);
    f.show(2);
    f.show(2);
    f.drain();
    // The one shown last goes first, and the others wait for its page.
    assert_eq!(f.sent, [(42, MediaGroup::Media, T0 + 2_001)]);
    f.shared.lost_links_answered(1, true);
    f.range(44, MediaGroup::Media);
    f.range(42, MediaGroup::Files);
    f.drain();
    assert_eq!(f.sent.len(), 1, "none of these is its page");

    // The page held the photo before it too, so only the document is left.
    f.link(1);
    f.link(2);
    f.range(42, MediaGroup::Media);
    f.drain();
    assert_eq!(f.sent[1..], [(42, MediaGroup::Files, T0 + 3_001)]);
    assert!(!f.shared.file_coming(&id(3)));
    f.range(42, MediaGroup::Files);
    assert!(f.shared.file_coming(&id(3)), "the list left it out, so the history is looked at");
    assert!(!f.shared.file_coming(&id(2)));

    // Not again until some time has passed.
    f.show(3);
    f.drain();
    assert_eq!(f.sent.len(), 2);
    f.now += REST;
    f.show(3);
    f.drain();
    assert_eq!(f.sent.len(), 3);
    f.shared.lost_links_answered(3, false);
    assert!(!f.shared.lost_links_open(42, f.now));
}

#[test]
fn what_has_no_page_is_not_asked_about() {
    let mut f = Fixture::new();
    f.show(9);
    f.show(77);
    f.shared.lost_link("43", &id(1), f.now);
    f.shared.lost_link("42", "sealed-id", f.now);
    f.link(1);
    f.show(1);
    f.drain();
    assert!(f.sent.is_empty() && lock(&f.shared.lost_links).queue.is_empty());
    // Opening one that cannot come does not wait for it.
    let start = Instant::now();
    f.shared.await_link("42", "sealed-id");
    assert!(start.elapsed() < Duration::from_secs(1));
    f.shared.set_phase(Phase::Starting);
    f.show(2);
    assert!(lock(&f.shared.lost_links).queue.is_empty(), "not without a session");
}

#[test]
fn a_page_that_never_comes_makes_way() {
    let mut f = Fixture::new();
    f.show(3);
    f.show(2);
    f.drain();
    assert!(f.shared.lost_links_open(42, f.now) && !f.shared.lost_links_open(44, f.now));
    f.now += MAX_WAIT;
    f.drain();
    assert_eq!(f.sent.len(), 2);
}

#[test]
fn the_shared_media_screen_goes_first() {
    let mut f = Fixture::new();
    let visit = f.shared.open_shared_media("42").unwrap();
    assert!(f.shared.queue_shared_media(visit, 0));
    f.show(2);
    f.drain();
    assert!(f.sent.is_empty());
    f.shared.close_shared_media(visit);
    f.drain();
    assert_eq!(f.sent.len(), 1);
}
