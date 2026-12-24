use super::*;
use messenger_protocol::lightspeed::UnsentMessage;

// Synthetic values only.
#[derive(Default)]
struct Mock {
    refuse: bool,
    sent: Vec<(Option<i64>, String, Option<String>)>,
}

impl SearchGateway for Mock {
    fn search(
        &mut self,
        thread: Option<i64>,
        query: &str,
        cursor: Option<&str>,
    ) -> Option<i64> {
        self.sent
            .push((thread, query.to_owned(), cursor.map(str::to_owned)));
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
        let root = std::env::temp_dir().join(format!("search-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let mut db = InboxStore::open(&root.join("db"), "7").unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 1,
            unread_count: None,
            has_messages: false,
        };
        db.upsert_threads(
            "7",
            &[meta("42", 1, false), meta("43", 15, true), meta("44", 2, false)],
        )
        .unwrap();
        db.apply_batch(&InboxBatch {
            account: "7".into(),
            expected_checkpoint: None,
            next_checkpoint: "1".into(),
            messages: vec![InboxMessage {
                id: "mid.saved".into(),
                thread_id: "42".into(),
                sender_id: "8".into(),
                body: "synthetic".into(),
                timestamp_ms: 100,
            }],
        })
        .unwrap();
        let shared = Shared::new(false);
        shared.set_phase(Phase::Live);
        Self {
            root,
            db,
            shared,
            gateway: Mock::default(),
            now: Instant::now(),
        }
    }

    fn ask(&mut self, thread: &str, query: &str) -> u64 {
        let id = self.shared.queue_message_search(thread, query).unwrap();
        self.drain();
        id
    }

    fn drain(&mut self) {
        self.shared
            .dispatch_message_search(&mut self.gateway, &self.db, self.now);
    }

    fn answer(&mut self, task: i64, page: Option<MessageSearchPage>) {
        self.shared.messages_found(task, page, &mut self.db, "7");
    }

    fn result(&self, id: u64) -> Option<Vec<String>> {
        self.shared.message_search_result(id)
    }

    /// State, more, then the message IDs.
    fn summary(&self, id: u64) -> (String, String, Vec<String>) {
        let values = self.result(id).unwrap();
        assert_eq!((values.len() - 2) % 5, 0);
        (
            values[0].clone(),
            values[1].clone(),
            values[2..].chunks(5).map(|hit| hit[0].clone()).collect(),
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn hit(id: &str, at: i64) -> MessageHit {
    MessageHit {
        message_id: id.into(),
        timestamp_ms: at,
        sender: Some("Synthetic Sender".into()),
        snippet: "synthetic snippet".into(),
    }
}

fn page(ids: &[&str], next: Option<&str>) -> Option<MessageSearchPage> {
    Some(MessageSearchPage {
        hits: ids.iter().map(|id| hit(id, 100)).collect(),
        next_cursor: next.map(str::to_owned),
        status_seen: true,
        ..Default::default()
    })
}

fn words(values: &[&str]) -> Vec<String> {
    values.iter().map(|v| (*v).to_owned()).collect()
}

#[test]
fn one_read_only_request_with_sending_off() {
    let mut f = Fixture::new();
    assert!(!f.shared.sending_allowed());
    let id = f.ask("42", "  synthetic ");
    assert_eq!(
        f.gateway.sent,
        [(Some(42), "synthetic".to_owned(), None)]
    );
    assert_eq!(f.result(id), None, "pending");
    // Nothing else is queued, and more drains send nothing more.
    f.drain();
    f.drain();
    assert_eq!(f.gateway.sent.len(), 1);
    assert!(lock(&f.shared.outgoing).is_empty());
    f.ask("44", "synthetic");
    assert_eq!(f.gateway.sent[1].0, Some(44));
}

#[test]
fn unusable_requests_are_refused_and_encrypted_chats_never_sent() {
    let mut f = Fixture::new();
    for (thread, query) in [
        ("42", "a"),
        ("42", "  "),
        ("42", "a\nb"),
        ("x", "synthetic"),
        ("-4", "synthetic"),
    ] {
        assert_eq!(f.shared.queue_message_search(thread, query), None);
    }
    for thread in ["43", "99"] {
        let id = f.ask(thread, "synthetic");
        assert_eq!(f.summary(id).0, "unsupported", "{thread}");
    }
    assert!(f.gateway.sent.is_empty());
    f.shared.set_phase(Phase::Disconnected);
    assert_eq!(f.shared.queue_message_search("42", "synthetic"), None);
}

#[test]
fn matches_say_whether_they_are_saved_and_gone_ones_are_left_out() {
    let mut f = Fixture::new();
    f.db.withdraw_plain("7", &[("42".into(), "mid.unsent".into())])
        .unwrap();
    let id = f.ask("42", "synthetic");
    f.answer(1, page(&["mid.saved", "mid.other", "mid.unsent"], None));
    assert_eq!(
        f.result(id).unwrap(),
        words(&[
            "done", "0",
            "mid.saved", "100", "Synthetic Sender", "synthetic snippet", "1",
            "mid.other", "100", "Synthetic Sender", "synthetic snippet", "0",
        ])
    );
    let status = f.shared.status_json();
    assert!(!status.contains("synthetic") && !status.contains("Synthetic"));
}

#[test]
fn a_newer_query_supersedes_and_a_late_answer_is_dropped() {
    let mut f = Fixture::new();
    let first = f.ask("42", "first");
    let second = f.ask("42", "second");
    assert_eq!(f.summary(first).0, "failed", "the old number is gone");
    f.answer(1, page(&["mid.late"], None));
    assert_eq!(f.result(second), None);
    f.answer(2, page(&["mid.new"], None));
    assert_eq!(f.summary(second).2, words(&["mid.new"]));
}

#[test]
fn silence_refusal_and_an_empty_answer_fail_without_a_retry() {
    let mut f = Fixture::new();
    let id = f.ask("42", "synthetic");
    f.now += MAX_WAIT - Duration::from_millis(1);
    f.drain();
    assert_eq!(f.result(id), None);
    f.now += Duration::from_millis(1);
    f.drain();
    assert_eq!(f.summary(id).0, "failed");
    f.answer(1, page(&["mid.late"], None));
    assert!(f.summary(id).2.is_empty());
    assert!(!f.shared.queue_message_search_more(id), "nothing to continue");
    f.drain();
    assert_eq!(f.gateway.sent.len(), 1);

    // Refused or unreadable, then an answer that says nothing about it.
    for reply in [None, Some(MessageSearchPage::default())] {
        let id = f.ask("42", "synthetic");
        f.answer(f.gateway.sent.len() as i64, reply);
        assert_eq!(f.summary(id).0, "failed");
    }
    // The request could not leave.
    f.gateway.refuse = true;
    let id = f.ask("42", "synthetic");
    assert_eq!(f.summary(id).0, "failed");
    // A read answer with no matches is not a failure.
    f.gateway.refuse = false;
    let id = f.ask("42", "synthetic");
    f.answer(f.gateway.sent.len() as i64, page(&[], None));
    assert_eq!(f.summary(id), ("done".into(), "0".into(), vec![]));
}

#[test]
fn later_pages_are_asked_for_one_at_a_time_and_add_up() {
    let mut f = Fixture::new();
    let id = f.ask("42", "synthetic");
    assert!(!f.shared.queue_message_search_more(id), "first page open");
    f.answer(1, page(&["mid.1", "mid.2"], Some("two")));
    assert_eq!(f.summary(id).1, "1");
    assert!(f.shared.queue_message_search_more(id));
    assert!(!f.shared.queue_message_search_more(id), "already queued");
    f.drain();
    assert_eq!(f.gateway.sent[1].2.as_deref(), Some("two"));
    // A failed page keeps what is there, and asking again repeats that page.
    f.answer(2, None);
    assert_eq!(f.summary(id), ("failed".into(), "1".into(), words(&["mid.1", "mid.2"])));
    f.drain();
    assert_eq!(f.gateway.sent.len(), 2, "no retry by itself");
    assert!(f.shared.queue_message_search_more(id));
    f.drain();
    assert_eq!(f.gateway.sent[2].2.as_deref(), Some("two"));
    f.answer(3, page(&["mid.2", "mid.3"], Some("three")));
    assert_eq!(
        f.summary(id),
        ("done".into(), "1".into(), words(&["mid.1", "mid.2", "mid.3"]))
    );
}

#[test]
fn paging_stops_when_the_server_stops_moving() {
    let mut f = Fixture::new();
    for (second, more) in [
        // The same cursor again.
        (page(&["mid.2"], Some("two")), "0"),
        // Nothing new.
        (page(&["mid.1"], Some("three")), "0"),
        (page(&["mid.2"], Some("three")), "1"),
    ] {
        let id = f.ask("42", "synthetic");
        let task = f.gateway.sent.len() as i64;
        f.answer(task, page(&["mid.1"], Some("two")));
        assert!(f.shared.queue_message_search_more(id));
        f.drain();
        f.answer(task + 1, second);
        assert_eq!(f.summary(id).1, more);
        assert_eq!(f.shared.queue_message_search_more(id), more == "1");
    }
    // Twenty pages at most.
    let id = f.ask("42", "synthetic");
    let mut pages = 0;
    loop {
        let task = f.gateway.sent.len() as i64;
        let name = format!("mid.page.{pages}");
        let next = format!("cursor.{pages}");
        f.answer(task, page(&[&name], Some(&next)));
        pages += 1;
        if !f.shared.queue_message_search_more(id) {
            break;
        }
        f.drain();
    }
    assert_eq!(pages, MAX_PAGES);
}

#[test]
fn a_snippet_does_not_outlive_its_message() {
    let mut f = Fixture::new();
    let id = f.ask("42", "synthetic");
    f.answer(1, page(&["mid.saved", "mid.other"], None));
    f.db.withdraw_plain("7", &[("42".into(), "mid.saved".into())])
        .unwrap();
    f.shared.observe_message_search(&mut f.db, "7", &[]);
    assert_eq!(f.summary(id).2.len(), 2, "unrelated batches look nothing up");
    f.shared.observe_message_search(
        &mut f.db,
        "7",
        &[Record::MessageUnsent(UnsentMessage {
            thread_key: 42,
            message_id: "mid.saved".into(),
            unsent_at_ms: None,
        })],
    );
    assert_eq!(f.summary(id).2, words(&["mid.other"]));
}

#[test]
fn closing_and_ending_the_session_forget_the_matches() {
    let mut f = Fixture::new();
    let id = f.ask("42", "synthetic");
    f.answer(1, page(&["mid.1"], Some("two")));
    f.shared.close_message_search(id + 1);
    assert_eq!(f.summary(id).2.len(), 1, "another number closes nothing");
    f.shared.close_message_search(id);
    assert_eq!(f.summary(id), ("failed".into(), "0".into(), vec![]));
    assert!(lock(&f.shared.message_search).search.is_none());

    let id = f.ask("42", "synthetic");
    f.answer(2, page(&["mid.1"], None));
    f.shared.finish_message_search();
    assert!(lock(&f.shared.message_search).search.is_none());
    assert!(f.summary(id).2.is_empty());
}

#[test]
fn a_search_of_all_chats_brings_chats_that_are_saved_here() {
    let mut f = Fixture::new();
    let id = f.ask("", "synthetic");
    assert_eq!(f.gateway.sent, [(None, "synthetic".to_owned(), None)]);
    let chat = |thread_key, count, only: Option<&str>| ChatHits {
        thread_key, timestamp_ms: 100, name: Some("Synthetic Chat".into()), count,
        only: only.map(|id| (id.to_owned(), "synthetic text".to_owned())),
    };
    f.answer(1, Some(MessageSearchPage {
        // Many matches, a saved one, one from elsewhere, an encrypted chat and an unknown one.
        chats: vec![chat(42, 62, None), chat(44, 1, Some("mid.other")), chat(43, 2, None), chat(99, 2, None)],
        status_seen: true, ..Default::default()
    }));
    assert_eq!(f.result(id).unwrap(), words(&[
        "done", "0",
        "42", "100", "Synthetic Chat", "", "62",
        "44", "100", "Synthetic Chat", "synthetic text", "1",
    ]));
    let id = f.ask("", "synthetic");
    f.answer(2, Some(MessageSearchPage { chats: vec![chat(42, 1, Some("mid.saved"))], status_seen: true, ..Default::default() }));
    assert_eq!(f.summary(id), ("done".into(), "0".into(), vec![]), "the phone finds that one itself");
}
