use super::*;
use messenger_protocol::lightspeed::{AttachmentKind, AttachmentRef, UnsentMessage, XmaCard};

// Synthetic values only.
#[derive(Default)]
struct Mock {
    refuse: bool,
    sent: Vec<(i64, MediaGroup, Option<(i64, String)>)>,
}

impl MediaGateway for Mock {
    fn attachments(
        &mut self,
        thread: i64,
        group: MediaGroup,
        before: Option<(i64, &str)>,
    ) -> Option<i64> {
        self.sent
            .push((thread, group, before.map(|(at, id)| (at, id.to_owned()))));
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
            .dispatch_shared_media(&mut self.gateway, &self.db, self.now);
    }

    fn answer(&mut self, task: i64, rows: Vec<AttachmentRef>) {
        let page = ThreadMediaPage {
            rows,
            procedures: vec!["insertBlobAttachment".into()],
            ..Default::default()
        };
        self.shared
            .shared_media_found(task, Some(page), &mut self.db, "7");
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
        1,
        vec![
            photo("mid.new", 80),
            file("mid.doc", 70, "application/pdf"),
            file("mid.clip", 60, "video/mp4"),
            link("mid.link", 50),
            link("mid.linked", 90),
            photo("mid.saved", 100),
        ],
    );

    assert_eq!(f.list(visit, 0).2, words(&["mid.new", "mid.clip", "mid.saved"]));
    assert_eq!(f.list(visit, 1).2, words(&["mid.doc"]));
    // The saved links list already shows the message that has the address in its text.
    assert_eq!(f.list(visit, 2).2, words(&["mid.link"]));
    assert_eq!(
        f.entry(visit, 0, "mid.new"),
        words(&["mid.new", "80", "1", "0", "mid.new.bin", ""])
    );
    assert_eq!(f.entry(visit, 0, "mid.saved")[3], "1", "saved, so it can be shown in the chat");
    assert_eq!(f.entry(visit, 0, "mid.clip")[2], "2");
    assert_eq!(f.entry(visit, 1, "mid.doc")[2..5], words(&["5", "0", "mid.doc.bin"]));
    assert_eq!(f.entry(visit, 2, "mid.link")[5..], words(&["https://example.org/page"]));
    let report = f.shared.shared_media_result(visit, 0)[3].clone();
    assert!(report.contains("procedures=insertBlobAttachment rows=6 "), "{report}");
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
fn the_next_page_starts_from_the_oldest_and_stops_when_nothing_is_older_or_new() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    assert!(f.ask(visit, 0));
    assert_eq!(f.gateway.sent, vec![(42, MediaGroup::Media, None)]);
    assert_eq!(f.list(visit, 0).0, "pending");
    assert!(!f.ask(visit, 0), "one request at a time");
    assert!(!f.ask(visit, 1), "across the lists too");
    assert_eq!(f.gateway.sent.len(), 1);

    f.answer(1, vec![photo("mid.b", 60), photo("mid.a", 40), photo("mid.c", 70)]);
    assert_eq!(f.list(visit, 0), ("done".into(), "1".into(), words(&["mid.b", "mid.a", "mid.c"])));
    f.drain();
    assert_eq!(f.gateway.sent.len(), 1, "never by itself");

    assert!(f.ask(visit, 0));
    assert_eq!(f.gateway.sent[1].2, Some((40, "mid.a".into())));
    // Nothing new and nothing older: the end.
    f.answer(2, vec![photo("mid.a", 40)]);
    assert_eq!(f.list(visit, 0).1, "0");
    assert_eq!(f.list(visit, 0).2.len(), 3);
    assert!(!f.ask(visit, 0));

    // Each list pages on its own, and an empty answer ends one.
    assert!(f.ask(visit, 2));
    assert_eq!(f.gateway.sent[2], (42, MediaGroup::Links, None));
    f.answer(3, Vec::new());
    assert_eq!(f.list(visit, 2), ("done".into(), "0".into(), vec![]));
    assert!(!f.ask(visit, 2));
}

#[test]
fn an_answer_in_unknown_words_is_not_the_end_of_a_list_never_read() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    let strange = || ThreadMediaPage { strange: 2, procedures: vec!["other".into()], ..Default::default() };
    f.ask(visit, 0);
    f.shared.shared_media_found(1, Some(strange()), &mut f.db, "7");
    assert_eq!(f.list(visit, 0), ("failed".into(), "1".into(), vec![]));
    assert_eq!(f.shared.shared_media_result(visit, 0)[2], "1", "its report is still given");
    // Once rows were read here, the same answer is the end.
    assert!(f.ask(visit, 0));
    f.answer(2, vec![photo("mid.a", 40)]);
    f.ask(visit, 0);
    f.shared.shared_media_found(3, Some(strange()), &mut f.db, "7");
    assert_eq!(f.list(visit, 0), ("done".into(), "0".into(), words(&["mid.a"])));
}

#[test]
fn a_new_entry_of_the_same_time_moves_the_starting_point() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    f.ask(visit, 0);
    f.answer(1, vec![photo("mid.a", 40)]);
    f.ask(visit, 0);
    f.answer(2, vec![photo("mid.a", 40), photo("mid.b", 40)]);
    assert_eq!(f.list(visit, 0).1, "1");
    f.ask(visit, 0);
    assert_eq!(f.gateway.sent[2].2, Some((40, "mid.b".into())));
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
    f.shared.shared_media_found(2, None, &mut f.db, "7");
    assert_eq!(f.list(visit, 0).0, "failed");

    assert!(f.ask(visit, 0));
    f.now += MAX_WAIT - Duration::from_millis(1);
    f.drain();
    assert_eq!(f.list(visit, 0).0, "pending");
    f.now += Duration::from_millis(1);
    f.drain();
    assert_eq!(f.list(visit, 0).0, "failed");
    f.answer(3, vec![photo("mid.late", 40)]);
    assert!(f.list(visit, 0).2.is_empty(), "too late");
    assert_eq!(f.gateway.sent.len(), 3);
}

#[test]
fn at_most_twenty_requests_a_visit() {
    let mut f = Fixture::new();
    let visit = f.open("42");
    let mut asked = 0i64;
    // Bounded, so that a missing cap fails the test and does not hang it.
    while asked < 40 && f.ask(visit, (asked % 2) as usize) {
        asked += 1;
        f.answer(asked, vec![photo(&format!("mid.{asked}"), 1_000 - asked)]);
    }
    assert_eq!(asked, 20);
    assert_eq!(f.gateway.sent.len(), 20);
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
    f.answer(1, vec![photo("mid.before", 60), photo("mid.a", 50), photo("mid.b", 40)]);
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
        let task = f.gateway.sent.len() as i64;
        f.answer(task, vec![photo("mid.a", 50)]);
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
    let task = f.gateway.sent.len() as i64;
    f.answer(task, vec![photo("mid.a", 50)]);
    assert!(f.shared.parts("42", "mid.a").is_none());
}
