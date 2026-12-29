use super::*;
use messenger_protocol::lightspeed::{MessageRange, MessageRangeLimit, ThreadsRange};

#[derive(Default)]
pub(super) struct Mock {
    refuse: bool,
    pub(super) messages: Vec<(i64, i64, String)>,
    pub(super) after: Vec<(i64, i64, String)>,
    threads: Vec<(i64, i64, i64, i64)>,
}

impl Mock {
    fn task(&self) -> Option<i64> {
        (!self.refuse).then_some((self.messages.len() + self.after.len() + self.threads.len()) as i64)
    }
}

impl HistoryGateway for Mock {
    fn messages(&mut self, thread: i64, before_ms: i64, before_id: &str) -> Option<i64> {
        self.messages
            .push((thread, before_ms, before_id.to_owned()));
        self.task()
    }
    fn messages_after(&mut self, thread: i64, after_ms: i64, after_id: &str) -> Option<i64> {
        self.after.push((thread, after_ms, after_id.to_owned()));
        self.task()
    }
    fn threads(&mut self, group: i64, parent: i64, thread: i64, before_ms: i64) -> Option<i64> {
        self.threads.push((group, parent, thread, before_ms));
        self.task()
    }
}

pub(super) struct Fixture {
    root: PathBuf,
    pub(super) db: InboxStore,
    pub(super) shared: Shared,
    pub(super) gateway: Mock,
    pub(super) now: Instant,
}

impl Fixture {
    pub(super) fn new() -> Self {
        let root = std::env::temp_dir().join(format!("history-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let mut db = InboxStore::open(&root.join("db"), "7").unwrap();
        let meta = |id: &str, kind| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted: kind == 15,
            last_activity_ms: 1,
            unread_count: None,
            has_messages: false,
        };
        db.upsert_threads("7", &[meta("42", 1), meta("43", 15)])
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
    pub(super) fn drain(&mut self) {
        self.shared
            .dispatch_history(&mut self.gateway, &mut self.db, "7", self.now);
    }
    pub(super) fn ask(&mut self, shown: i64) -> Older {
        self.shared.ask_older("42", shown, self.now).0
    }
    pub(super) fn receive(&mut self, records: &[Record]) {
        self.shared.observe_history(&mut self.db, "7", records);
    }
    pub(super) fn state(&self) -> Older {
        self.shared.older_state("42").0
    }
    fn changes(&self) -> u64 {
        lock(&self.shared.status).history
    }
    fn floor(&self) -> i64 {
        self.shared.older_state("42").1
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

pub(super) fn page(min: i64, max: i64, more: bool) -> Record {
    Record::MessageRange(MessageRange {
        thread_key: 42,
        min_message_id: Some(format!("mid.{min}")),
        max_message_id: Some(format!("mid.{max}")),
        min_timestamp_ms: Some(min),
        max_timestamp_ms: Some(max),
        has_more_before: more,
        has_more_after: false,
    })
}

fn folder(group: i64, parent: i64, min: i64, more: bool) -> Record {
    Record::ThreadsRange(ThreadsRange {
        source: RangeSource::SyncGroup,
        sync_group: group,
        parent_thread_key: Some(parent),
        min_last_activity_ms: Some(min),
        min_thread_key: Some(min * 10),
        has_more_before: more,
        is_loading_before: false,
    })
}

#[test]
fn scrolling_loads_page_after_page_down_to_the_first_message() {
    let mut f = Fixture::new();
    f.receive(&[page(500, 600, true)]);
    assert_eq!((f.state(), f.changes()), (Older::Unavailable, 0));
    // Rows above the bottom of the newest range are already stored.
    assert_eq!(f.ask(550), Older::Loading);
    f.drain();
    assert_eq!(
        (f.state(), f.floor(), f.gateway.messages.len()),
        (Older::Stored, 500, 0)
    );
    // Only looking asks for nothing either.
    f.ask(i64::MAX);
    f.drain();
    assert_eq!(
        (f.state(), f.floor(), f.gateway.messages.len()),
        (Older::Stored, 500, 0)
    );

    f.ask(500);
    f.drain();
    assert_eq!(f.gateway.messages, [(42, 500, "mid.500".to_owned())]);
    // Neither a second call nor another turn repeats the open request.
    assert_eq!(f.ask(500), Older::Loading);
    f.drain();
    assert_eq!(f.gateway.messages.len(), 1);
    // The page ends just before the reference, which must not look like a hole.
    f.receive(&[page(300, 480, true)]);
    f.shared.history_answered(1, true);
    assert_eq!((f.state(), f.floor()), (Older::Loaded, 300));

    f.ask(0);
    f.drain();
    assert_eq!(f.gateway.messages[1], (42, 300, "mid.300".to_owned()));
    f.receive(&[page(100, 290, false)]);
    assert_eq!(f.state(), Older::Loaded);
    f.ask(0);
    f.drain();
    assert_eq!(
        (f.state(), f.floor(), f.gateway.messages.len()),
        (Older::Complete, 0, 2)
    );
}

#[test]
fn every_form_of_an_empty_answer_completes_the_chat() {
    let limit = Record::MessageRangeLimit(MessageRangeLimit {
        thread_key: 42,
        timestamp_ms: 500,
        flags: (true, false),
    });
    let mut empty = page(1, 1, false);
    if let Record::MessageRange(range) = &mut empty {
        (
            range.min_message_id,
            range.min_timestamp_ms,
            range.max_timestamp_ms,
        ) = (None, None, None);
    }
    for answer in [limit, empty, page(500, 500, false)] {
        let mut f = Fixture::new();
        f.receive(&[page(500, 600, true)]);
        f.receive(std::slice::from_ref(&answer)); // Nobody asked: only a later answer counts.
        if !matches!(&answer, Record::MessageRange(r) if r.min_message_id.is_some()) {
            f.ask(0);
            f.drain();
            assert_eq!(f.gateway.messages.len(), 1);
            f.receive(&[answer]);
        } else {
            f.ask(0);
            f.drain();
        }
        assert_eq!(f.state(), Older::Complete);
        assert_eq!(
            f.db.older_history("7", "42", 0).unwrap(),
            OlderHistory::Complete
        );
    }
}

#[test]
fn an_unrelated_newer_page_does_not_answer_the_request() {
    let mut f = Fixture::new();
    f.receive(&[page(500, 600, true)]);
    f.ask(0);
    f.drain();
    f.receive(&[page(700, 800, true)]);
    assert_eq!(f.state(), Older::Loading);
    f.receive(&[page(300, 499, true)]);
    assert_eq!(f.state(), Older::Loaded);
    // The hole between 600 and 700 comes first.
    f.ask(0);
    f.drain();
    assert_eq!(f.gateway.messages[1].1, 700);
}

#[test]
fn a_failed_request_ends_and_waits_before_the_next() {
    let mut f = Fixture::new();
    f.receive(&[page(500, 600, true)]);
    f.ask(0);
    f.drain();
    f.shared.history_answered(9, false);
    assert_eq!(f.state(), Older::Loading);
    f.shared.history_answered(1, false);
    assert_eq!((f.state(), f.floor()), (Older::Failed, 500));
    assert_eq!(f.ask(0), Older::Failed);
    f.now = Instant::now() + COOL_DOWN;
    assert_eq!(f.ask(0), Older::Loading);
    f.drain();
    // A page that does not move back must not be asked for in a loop.
    f.receive(&[page(500, 500, true)]);
    assert_eq!(f.state(), Older::Failed);
    f.now += COOL_DOWN;
    f.ask(0);
    f.drain();
    f.now += MAX_WAIT;
    f.drain();
    assert_eq!(f.state(), Older::Failed);
    f.now += COOL_DOWN;
    f.gateway.refuse = true;
    f.ask(0);
    f.drain();
    assert_eq!(f.state(), Older::Failed);
}

#[test]
fn only_plain_chats_in_a_live_session_ask() {
    let mut f = Fixture::new();
    assert_eq!(
        f.shared.ask_older("group@g.us", 0, f.now).0,
        Older::Unavailable
    );
    f.shared.ask_older("43", 0, f.now);
    f.drain();
    assert_eq!(f.shared.older_state("43").0, Older::Unavailable);
    f.receive(&[page(500, 600, true)]);
    f.ask(0);
    f.shared.set_phase(Phase::Disconnected);
    f.drain();
    assert_eq!((f.state(), f.gateway.messages.len()), (Older::Failed, 0));
    assert_eq!(f.shared.ask_older("44", 0, f.now).0, Older::Unavailable);
    assert_eq!(f.shared.ask_older_chats(0, f.now), Older::Unavailable);
}

#[test]
fn the_end_of_the_session_retires_open_requests() {
    let mut f = Fixture::new();
    f.receive(&[page(500, 600, true), folder(1, 0, 50, true)]);
    f.ask(0);
    f.shared.ask_older_chats(0, f.now);
    f.drain();
    let before = f.changes();
    f.shared.finish_history();
    assert_eq!(
        (f.state(), f.shared.older_chats_state()),
        (Older::Failed, Older::Failed)
    );
    assert!(f.changes() > before);
}

#[test]
fn finished_chats_make_room_and_open_ones_do_not() {
    let f = Fixture::new();
    for n in 1..=MAX_CHATS {
        assert_eq!(
            f.shared.ask_older(&n.to_string(), 0, f.now).0,
            Older::Loading
        );
    }
    assert_eq!(f.shared.ask_older("99", 0, f.now).0, Older::Failed);
    lock(&f.shared.history).chats[3].stage = Stage::Done(Older::Loaded, f.now, 0);
    assert_eq!(f.shared.ask_older("99", 0, f.now).0, Older::Loading);
    assert_eq!(f.shared.older_state("4").0, Older::Unavailable);
}

#[test]
fn the_chat_list_continues_in_every_folder_until_each_ends() {
    let mut f = Fixture::new();
    f.shared.ask_older_chats(0, f.now);
    f.drain();
    assert_eq!(f.shared.older_chats_state(), Older::Unavailable);

    f.receive(&[
        folder(1, 0, 50, true),
        folder(95, -1, 70, true),
        folder(95, 0, 5, false),
    ]);
    // The first folder already reaches below the last chat shown.
    f.shared.ask_older_chats(60, f.now);
    f.drain();
    assert_eq!(f.gateway.threads, [(95, -1, 700, 70)]);
    f.receive(&[folder(1, 0, 90, true)]); // The newest page again.
    assert_eq!(f.shared.older_chats_state(), Older::Loading);
    f.receive(&[folder(95, -1, 40, true)]);
    assert_eq!(f.shared.older_chats_state(), Older::Loaded);

    f.shared.ask_older_chats(0, f.now);
    f.drain();
    assert_eq!(f.gateway.threads[1..], [(1, 0, 500, 50), (95, -1, 400, 40)]);
    f.receive(&[folder(1, 0, 50, true)]); // More is claimed, but nothing moved.
    f.shared.history_answered(3, true);
    assert_eq!(f.shared.older_chats_state(), Older::Loading);
    f.now += MAX_WAIT; // Accepted without a range.
    f.drain();
    assert_eq!(f.shared.older_chats_state(), Older::Complete);
    f.shared.ask_older_chats(0, f.now);
    f.drain();
    assert_eq!(
        (f.shared.older_chats_state(), f.gateway.threads.len()),
        (Older::Complete, 3)
    );
}

#[test]
fn a_refused_folder_can_be_asked_again() {
    let mut f = Fixture::new();
    f.receive(&[folder(1, 0, 50, true)]);
    f.shared.ask_older_chats(0, f.now);
    f.drain();
    f.shared.history_answered(1, false);
    assert_eq!(f.shared.ask_older_chats(0, f.now), Older::Failed);
    f.now = Instant::now() + COOL_DOWN;
    f.shared.ask_older_chats(0, f.now);
    f.drain();
    assert_eq!(f.gateway.threads.len(), 2);
}

#[test]
fn mailbox_snapshot_closes_a_gap_only_for_an_advanced_plain_chat() {
    let mut f = Fixture::new();
    let mut sequence = 0;
    for thread in ["42", "43"] {
        let message = InboxMessage {
            thread_id: thread.into(), id: format!("mid.{thread}"), sender_id: "8".into(),
            body: "test".into(), timestamp_ms: 500,
        };
        persist(&mut f.db, "7", &[], &[message], &mut sequence).unwrap();
    }
    let start = Record::SyncStart(messenger_protocol::lightspeed::SyncTransactionStart {
        database_id: 1, epoch_id: None, current_cursor: None, next_cursor: None,
        current_sequence_id: None, sync_status: None, send_sync_params: false,
        min_time_to_sync_ms: None, can_ignore_timestamp: false, sync_channel: Some(1),
    });
    let Record::MessageRange(mut encrypted) = page(600, 600, true) else { unreachable!() };
    encrypted.thread_key = 43;
    let records = [start, page(600, 600, true), Record::MessageRange(encrypted)];
    let gaps = new_heads(&f.db, "7", &records, false);
    assert_eq!(gaps, [(42, 500)]);
    assert!(new_heads(&f.db, "7", &records[1..], false).is_empty());
    assert_eq!(new_heads(&f.db, "7", &records[1..], true), gaps, "prefetched rows omit SyncStart");
    assert!(new_heads(&f.db, "7", &[records[0].clone(), page(500, 500, true)], false).is_empty());
    assert!(new_heads(&f.db, "wrong", &records, true).is_empty());
    f.receive(&records);
    f.shared.catch_up(&gaps, f.now);
    f.drain();
    assert_eq!(f.gateway.messages, [(42, 600, "mid.600".to_owned())]);
    f.receive(&records);
    assert_eq!(f.state(), Older::Loading, "the same mailbox head is not a failed page");
    f.receive(&[page(500, 590, true)]);
    f.drain();
    assert_eq!(f.gateway.messages.len(), 1);
    assert_eq!(f.state(), Older::Loaded);
}

#[test]
fn the_chat_with_the_newest_message_is_caught_up_first() {
    let mut f = Fixture::new();
    let count = MAX_CHATS as i64 + 3;
    let (mut records, mut sequence) = (Vec::new(), 0);
    for thread in 100..100 + count {
        let message = InboxMessage {
            thread_id: thread.to_string(), id: format!("mid.{thread}"), sender_id: "8".into(),
            body: "test".into(), timestamp_ms: 500,
        };
        let meta = ThreadMeta { thread_id: thread.to_string(), name: None, kind: 1, encrypted: false,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        persist(&mut f.db, "7", &[meta], &[message], &mut sequence).unwrap();
        let Record::MessageRange(mut range) = page(500 + thread, 500 + thread, true) else { unreachable!() };
        range.thread_key = thread;
        records.push(Record::MessageRange(range));
    }
    let gaps = new_heads(&f.db, "7", &records, true);
    let newest = (100..100 + count).rev().take(MAX_CHATS);
    assert_eq!(gaps, newest.map(|thread| (thread, 500)).collect::<Vec<_>>());
}

#[test]
fn startup_gaps_wait_for_sync_then_follow_pages_to_the_stored_head() {
    let mut f = Fixture::new();
    f.shared.set_phase(Phase::Syncing);
    f.receive(&[page(100, 200, true), page(800, 900, true)]);
    f.shared.catch_up(&[(42, 200)], f.now);
    f.drain();
    assert_eq!(f.state(), Older::Loading);
    assert!(f.gateway.messages.is_empty());
    assert_eq!(f.ask(0), Older::Unavailable, "ordinary reads still need a live connection");
    f.shared.set_phase(Phase::Live);
    f.drain();
    assert_eq!(f.gateway.messages[0].1, 800);
    for (min, max) in [(600, 795), (400, 590), (200, 399)] {
        f.receive(&[page(min, max, true)]);
        f.drain();
    }
    assert_eq!(f.state(), Older::Loaded);
    assert_eq!(f.floor(), 100, "the last answer joined the earlier saved span");
    assert_eq!(f.gateway.messages.iter().map(|q| q.1).collect::<Vec<_>>(), [800, 600, 400]);
    f.ask(0);
    f.drain();
    assert_eq!(f.gateway.messages[3].1, 100, "scrolling can still continue");
}

#[test]
fn a_new_head_while_reading_an_older_range_is_served_next() {
    let mut f = Fixture::new();
    f.receive(&[page(100, 300, true)]);
    f.ask(0);
    f.drain();
    f.receive(&[page(500, 600, true)]);
    f.shared.catch_up(&[(42, 300)], f.now);
    f.receive(&[page(800, 900, true)]);
    f.shared.catch_up(&[(42, 600)], f.now);
    f.drain();
    assert_eq!(f.gateway.messages.len(), 1, "only one read at a time");
    f.receive(&[page(50, 99, false)]);
    f.drain();
    assert_eq!(f.gateway.messages[1].1, 800);
    f.receive(&[page(580, 790, true)]);
    f.drain();
    assert_eq!(f.gateway.messages[2].1, 500);
    f.receive(&[page(290, 480, true)]);
    f.drain();
    assert_eq!((f.state(), f.gateway.messages.len()), (Older::Complete, 3));
}

#[test]
fn a_background_read_is_bounded_and_never_retries_a_refusal_or_stalled_page() {
    for failure in ["bound", "refusal", "stall", "timeout", "ended"] {
        let mut f = Fixture::new();
        f.receive(&[page(900, 950, true)]);
        f.shared.catch_up(&[(42, 10)], f.now);
        f.drain();
        match failure {
            "bound" => {
                for n in 0..MAX_CATCH_UP_PAGES {
                    let min = 900 - i64::from(n) - 1;
                    f.shared.catch_up(&[(42, 12)], f.now);
                    f.receive(&[page(min, min, true)]);
                    f.drain();
                }
                assert_eq!(f.gateway.messages.len(), MAX_CATCH_UP_PAGES as usize);
                assert_eq!(f.state(), Older::Loaded);
                continue;
            }
            "refusal" => f.shared.history_answered(1, false),
            "stall" => f.receive(&[page(900, 900, true)]),
            "timeout" => f.now += MAX_WAIT,
            _ => f.shared.finish_history(),
        }
        f.drain();
        f.now += MAX_WAIT;
        f.drain();
        assert_eq!((f.state(), f.gateway.messages.len()), (Older::Failed, 1), "{failure}");
    }
}
