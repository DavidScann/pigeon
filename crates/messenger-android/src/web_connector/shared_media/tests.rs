use super::*;
use messenger_core::sqlite::inbox::HistorySpan;
use messenger_protocol::lightspeed::{AttachmentKind, AttachmentRef, UnsentMessage, XmaCard};

// Synthetic values only.
#[derive(Default)]
struct Mock {
    refuse: bool,
    sent: Vec<(i64, MediaGroup, Option<i64>)>,
}

impl MediaGateway for Mock {
    fn attachments(
        &mut self,
        thread: i64,
        group: MediaGroup,
        before_ms: Option<i64>,
    ) -> Option<i64> {
        self.sent.push((thread, group, before_ms));
        (!self.refuse).then_some(self.sent.len() as i64)
    }
}

struct Fixture {
    root: PathBuf,
    db: InboxStore,
    shared: Shared,
    gateway: Mock,
    now: Instant,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("media-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("db");
        let mut db = InboxStore::open(&path, "7").unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 500,
            unread_count: Some(3),
            has_messages: false,
        };
        db.upsert_threads(
            "7",
            &[meta("42", 1, false), meta("43", 15, true), meta("44", 2, false)],
        )
        .unwrap();
        let message = |id: &str, body: &str, at| InboxMessage {
            id: id.into(),
            thread_id: "42".into(),
            sender_id: "8".into(),
            body: body.into(),
            timestamp_ms: at,
        };
        db.apply_batch(&InboxBatch {
            account: "7".into(),
            expected_checkpoint: None,
            next_checkpoint: "1".into(),
            messages: vec![
                message("mid.saved", "synthetic", 100),
                message("mid.linked", "see https://example.org/page", 90),
            ],
        })
        .unwrap();
        let shared = Shared::new(false);
        shared.set_phase(Phase::Live);
        shared.inbox.set((path, "7".into())).unwrap();
        Self {
            root,
            db,
            shared,
            gateway: Mock::default(),
            now: Instant::now(),
        }
    }

    fn open(&self, thread: &str) -> u64 {
        self.shared.open_shared_media(thread).unwrap()
    }

    fn ask(&mut self, visit: u64, list: usize) -> bool {
        let queued = self.shared.queue_shared_media(visit, list);
        self.drain();
        queued
    }

    fn drain(&mut self) {
        self.shared
            .dispatch_shared_media(&mut self.gateway, &mut self.db, "7", self.now);
    }

    /// A page of the list asked for last, as far back as its oldest row.
    fn answer(&mut self, rows: Vec<AttachmentRef>, more: bool) {
        let group = self.gateway.sent.last().unwrap().1 as i64;
        let oldest = rows.iter().filter_map(|row| row.timestamp_ms).min();
        self.page(42, group, rows, oldest, more);
    }

    fn page(&mut self, thread: i64, group: i64, rows: Vec<AttachmentRef>, oldest: Option<i64>, more: bool) {
        let mut records: Vec<Record> = rows.into_iter().map(Record::Attachment).collect();
        records.push(Record::AttachmentRange(AttachmentRange {
            thread_key: thread,
            group,
            min_timestamp_ms: oldest,
            has_more_before: more,
        }));
        self.shared.observe_shared_media(&mut self.db, "7", &records);
    }

    /// State, more, then the message IDs of one list.
    fn list(&self, visit: u64, list: usize) -> (String, String, Vec<String>) {
        let values = self.shared.shared_media_result(visit, list);
        assert_eq!((values.len() - HEADER) % FIELDS, 0);
        (
            values[0].clone(),
            values[1].clone(),
            values[HEADER..].chunks(FIELDS).map(|item| item[0].clone()).collect(),
        )
    }

    fn entry(&self, visit: u64, list: usize, id: &str) -> Vec<String> {
        self.shared.shared_media_result(visit, list)[HEADER..]
            .chunks(FIELDS)
            .find(|item| item[0] == id)
            .unwrap()
            .to_vec()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn file(id: &str, at: i64, mime: &str) -> AttachmentRef {
    AttachmentRef {
        kind: AttachmentKind::Blob,
        attachment_id: Some(format!("a.{id}")),
        preview_url: Some(format!("https://example.fbcdn.net/{id}.preview")),
        index: Some(0),
        filename: Some(format!("{id}.bin")),
        url: Some(format!("https://example.fbcdn.net/{id}")),
        mime: Some(mime.into()),
        thread_key: Some(42),
        message_id: id.into(),
        timestamp_ms: Some(at),
        playable_ms: None,
        fallback: None,
        card: None,
    }
}

fn photo(id: &str, at: i64) -> AttachmentRef {
    file(id, at, "image/jpeg")
}

fn link(id: &str, at: i64) -> AttachmentRef {
    AttachmentRef {
        kind: AttachmentKind::Xma,
        url: None,
        preview_url: None,
        filename: None,
        mime: None,
        card: Some(Box::new(XmaCard {
            title: Some("Synthetic title".into()),
            action_url: Some("https://example.org/page".into()),
            ..Default::default()
        })),
        ..file(id, at, "")
    }
}

fn words(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_owned()).collect()
}

#[test]
fn what_arrives_fills_the_lists_and_is_never_stored() {
    let mut f = Fixture::new();
    let before = f.db.thread_meta("42").unwrap();
    let changes = lock(&f.shared.status).changes;
    let visit = f.open("42");
    assert!(f.gateway.sent.is_empty(), "opening asks for nothing");
    assert!(!f.shared.sending_allowed(), "reading needs no permission to send");
    assert!(f.ask(visit, 0));
    f.answer(
        vec![
            photo("mid.new", 80),
            file("mid.doc", 70, "application/pdf"),
            file("mid.clip", 60, "video/mp4"),
            link("mid.link", 50),
            link("mid.linked", 90),
            photo("mid.saved", 100),
        ],
        true,
    );

    assert_eq!(f.list(visit, 0).2, words(&["mid.new", "mid.clip", "mid.saved"]));
    assert_eq!(f.list(visit, 1).2, words(&["mid.doc"]));
    // Also what is saved: the sync stores a page before it is read here.
    assert_eq!(f.list(visit, 2).2, words(&["mid.link", "mid.linked"]));
    assert_eq!(f.entry(visit, 2, "mid.linked")[3], "1");
    assert_eq!(
        f.entry(visit, 0, "mid.new"),
        words(&["mid.new", "80", "1", "0", "mid.new.bin", ""])
    );
    assert_eq!(f.entry(visit, 0, "mid.saved")[3], "1", "saved, so it can be shown in the chat");
    assert_eq!(f.entry(visit, 0, "mid.clip")[2], "2");
    assert_eq!(f.entry(visit, 1, "mid.doc")[2..5], words(&["5", "0", "mid.doc.bin"]));
    assert_eq!(f.entry(visit, 2, "mid.link")[5..], words(&["https://example.org/page"]));
    let report = f.shared.shared_media_result(visit, 0)[3].clone();
    assert!(report.contains("group=0 rows=6 "), "{report}");
    for content in ["example", "mid.", "Synthetic", "42"] {
        assert!(!report.contains(content), "{report}");
    }

    // Nothing of it reached the inbox.
    assert_eq!(f.db.thread_meta("42").unwrap(), before);
    assert_eq!(lock(&f.shared.status).changes, changes);
    let known = f
        .db
        .search_hits("7", "42", &[("mid.new", 80), ("mid.doc", 70), ("mid.link", 50)])
        .unwrap();
    assert_eq!(known, vec![SearchHit::Unsaved; 3]);
    assert!(lock(&f.shared.pictures).attachments.parts("42", "mid.new").is_empty());
    assert_eq!(lock(&f.shared.pictures).attachments.len(), 0, "never in the saved index");

    // A tile and the viewer can use an entry whose message is not saved here.
    let parts = f.shared.parts("42", "mid.new").unwrap();
    assert_eq!(parts.len(), 1);
    let preview = f.shared.plain_preview("42", "mid.new", parts[0].token, |url| {
        url.ends_with("mid.new.preview").then(|| vec![1])
    });
    assert_eq!(preview.unwrap().as_slice(), [1]);
    let full = f.shared.plain_bytes("42", "mid.new", MessageKind::Image, None, |url| {
        url.ends_with("mid.new").then(|| vec![2])
    });
    assert_eq!(full.unwrap().as_slice(), [2]);
    assert!(f.shared.parts("44", "mid.new").is_none(), "another chat");
}

#[test]
fn the_next_page_starts_where_the_range_ended_until_there_is_no_more() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    assert!(f.ask(visit, 0));
    // The newest saved message: below it nothing is known to be whole.
    assert_eq!(f.gateway.sent, vec![(42, MediaGroup::Media, Some(100))]);
    assert_eq!(f.list(visit, 0).0, "pending");
    assert!(!f.ask(visit, 0), "one request at a time");
    assert_eq!(f.gateway.sent.len(), 1);

    // The answer itself brings nothing, and a range of another chat or list is not this one's.
    f.shared.shared_media_answered(1, true);
    f.page(44, 0, vec![photo("mid.x", 50)], Some(50), true);
    f.page(42, 1, vec![photo("mid.x", 50)], Some(50), true);
    assert_eq!(f.list(visit, 0), ("pending".into(), "1".into(), vec![]));

    f.answer(vec![photo("mid.b", 60), photo("mid.a", 40), photo("mid.c", 70)], true);
    assert_eq!(f.list(visit, 0), ("done".into(), "1".into(), words(&["mid.b", "mid.a", "mid.c"])));
    f.drain();
    assert_eq!(f.gateway.sent.len(), 1, "never by itself");

    assert!(f.ask(visit, 0));
    assert_eq!(f.gateway.sent[1].2, Some(40));
    f.answer(vec![photo("mid.a", 40), photo("mid.d", 30)], false);
    assert_eq!(f.list(visit, 0).1, "0");
    assert_eq!(f.list(visit, 0).2.len(), 4);
    assert!(!f.ask(visit, 0));

    // Each list pages on its own, and an empty one ends at once.
    assert!(f.ask(visit, 2));
    assert_eq!(f.gateway.sent[2], (42, MediaGroup::Links, Some(100)));
    f.answer(Vec::new(), false);
    assert_eq!(f.list(visit, 2), ("done".into(), "0".into(), vec![]));
    assert!(!f.ask(visit, 2));
}

#[test]
fn a_list_goes_on_from_where_the_saved_history_is_whole() {
    let mut f = Fixture::new();
    let span = |min_ms, more| HistorySpan {
        thread: "42".into(),
        min_ms,
        min_id: "mid.saved".into(),
        max_ms: 100,
        more,
    };
    f.db.save_history("7", &[span(95, true)]).unwrap();
    let visit = f.open("42");
    f.ask(visit, 0);
    assert_eq!(f.gateway.sent[0].2, Some(95));
    // Everything is saved: there is nothing to ask for.
    f.db.save_history("7", &[span(80, false)]).unwrap();
    let visit = f.open("42");
    assert!(f.ask(visit, 0));
    assert_eq!(f.list(visit, 0), ("done".into(), "0".into(), vec![]));
    assert_eq!(f.gateway.sent.len(), 1);
    // Nothing is saved: the newest page.
    let visit = f.open("44");
    f.ask(visit, 0);
    assert_eq!(f.gateway.sent[1], (44, MediaGroup::Media, None));
}

#[test]
fn the_list_opened_last_goes_first() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    f.ask(visit, 0);
    assert!(f.ask(visit, 1));
    assert_eq!(f.gateway.sent[1].1, MediaGroup::Files);
    assert_eq!(f.list(visit, 0), ("idle".into(), "1".into(), vec![]));
    f.page(42, 0, vec![photo("mid.late", 50)], Some(50), true);
    assert!(f.list(visit, 0).2.is_empty(), "the page is asked for again");
    f.answer(vec![file("mid.doc", 70, "application/pdf")], false);
    assert_eq!(f.list(visit, 1).2, words(&["mid.doc"]));
    assert!(f.ask(visit, 0));
    assert_eq!(f.gateway.sent[2], (42, MediaGroup::Media, Some(100)));
}

#[test]
fn a_range_that_does_not_reach_further_back_is_the_end() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    f.ask(visit, 0);
    f.answer(vec![photo("mid.a", 40)], true);
    f.ask(visit, 0);
    f.page(42, 0, vec![photo("mid.a", 40)], Some(35), true);
    f.ask(visit, 0);
    assert_eq!(f.gateway.sent[2].2, Some(35));
    f.page(42, 0, vec![photo("mid.a", 40)], Some(35), true);
    assert_eq!(f.list(visit, 0), ("done".into(), "0".into(), words(&["mid.a"])));
}

#[test]
fn a_failed_page_waits_for_a_tap() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    f.gateway.refuse = true;
    assert!(f.ask(visit, 0));
    assert_eq!(f.list(visit, 0), ("failed".into(), "1".into(), vec![]));
    f.drain();
    assert_eq!(f.gateway.sent.len(), 1);

    f.gateway.refuse = false;
    assert!(f.ask(visit, 0));
    f.shared.shared_media_answered(1, false);
    assert_eq!(f.list(visit, 0).0, "pending", "another request");
    f.shared.shared_media_answered(2, false);
    assert_eq!(f.list(visit, 0).0, "failed");

    // No answer: it is asked again twice before it counts as failed.
    assert!(f.ask(visit, 0));
    for sent in 3..=5 {
        assert_eq!((f.gateway.sent.len(), f.list(visit, 0).0.as_str()), (sent, "pending"));
        f.now += MAX_WAIT - Duration::from_millis(1);
        f.drain();
        assert_eq!(f.gateway.sent.len(), sent);
        f.now += Duration::from_millis(1);
        f.drain();
    }
    assert_eq!(f.list(visit, 0).0, "failed");
    f.answer(vec![photo("mid.late", 40)], false);
    assert!(f.list(visit, 0).2.is_empty(), "too late");
    assert_eq!(f.gateway.sent.len(), 5);
}

#[test]
fn a_visit_has_a_limit_of_requests() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    let mut asked = 0i64;
    // Bounded, so that a missing cap fails the test and does not hang it.
    while asked < 400 && f.ask(visit, 0) {
        asked += 1;
        f.answer(vec![photo(&format!("mid.{asked}"), 1_000 - asked)], true);
    }
    assert_eq!((asked, f.gateway.sent.len()), (MAX_REQUESTS as i64, MAX_REQUESTS));
    assert_eq!(f.list(visit, 0).1, "0");
    assert_eq!(f.list(visit, 2).1, "0");
    // A new visit starts over.
    let visit = f.open("42");
    assert!(f.ask(visit, 0));
}

#[test]
fn only_a_plain_chat_of_a_live_session_is_asked_about() {
    let mut f = Fixture::new();
    for chat in ["43", "99"] {
        let visit = f.open(chat);
        f.ask(visit, 0);
        assert_eq!(f.list(visit, 0), ("unsupported".into(), "0".into(), vec![]));
    }
    assert!(f.gateway.sent.is_empty());

    let visit = f.open("44");
    f.shared.set_phase(Phase::Starting);
    assert!(!f.ask(visit, 0));
    assert!(f.shared.open_shared_media("44").is_none());
    f.shared.set_phase(Phase::Live);
    assert!(!f.shared.queue_shared_media(visit, 3), "no such list");
    assert!(f.ask(visit, 0));
    assert_eq!(f.gateway.sent.len(), 1);
}

#[test]
fn what_is_unsent_or_cleared_is_not_listed_and_loses_its_link() {
    let mut f = Fixture::new();
    f.db.withdraw_plain("7", &[("42".into(), "mid.before".into())])
        .unwrap();
    let visit = f.open("42");
    f.ask(visit, 0);
    f.answer(vec![photo("mid.before", 60), photo("mid.a", 50), photo("mid.b", 40)], true);
    assert_eq!(f.list(visit, 0).2, words(&["mid.a", "mid.b"]));
    assert!(f.shared.parts("42", "mid.before").is_none());

    f.db.withdraw_plain("7", &[("42".into(), "mid.a".into())])
        .unwrap();
    f.shared.observe_shared_media(&mut f.db, "7", &[]);
    assert_eq!(f.list(visit, 0).2.len(), 2, "unrelated batches look nothing up");
    f.shared.observe_shared_media(
        &mut f.db,
        "7",
        &[Record::MessageUnsent(UnsentMessage {
            thread_key: 42,
            message_id: "mid.a".into(),
            unsent_at_ms: None,
        })],
    );
    assert_eq!(f.list(visit, 0).2, words(&["mid.b"]));
    assert!(f.shared.parts("42", "mid.a").is_none());
    assert!(f.shared.parts("42", "mid.b").is_some());

    // The sync forgetting a message's links forgets the listed one too.
    lock(&f.shared.pictures).attachments.forget("42", Some("mid.b"));
    assert!(f.shared.parts("42", "mid.b").is_none());
}

#[test]
fn closing_the_screen_and_ending_the_session_forget_everything() {
    let mut f = Fixture::new();
    for end in 0..3 {
        let visit = f.open("42");
        assert!(f.ask(visit, 0));
        f.answer(vec![photo("mid.a", 50)], true);
        assert!(f.shared.parts("42", "mid.a").is_some());
        f.shared.close_shared_media(visit + 100);
        assert!(f.shared.parts("42", "mid.a").is_some(), "another number closes nothing");
        match end {
            0 => f.shared.close_shared_media(visit),
            1 => f.shared.finish_shared_media(),
            _ => {
                f.open("44");
            }
        }
        assert!(f.shared.parts("42", "mid.a").is_none());
        assert_eq!(f.list(visit, 0), ("failed".into(), "0".into(), vec![]));
    }
    // An answer that arrives after the screen closed is dropped.
    let visit = f.open("42");
    f.ask(visit, 0);
    f.shared.close_shared_media(visit);
    f.answer(vec![photo("mid.a", 50)], true);
    assert!(f.shared.parts("42", "mid.a").is_none());
}
