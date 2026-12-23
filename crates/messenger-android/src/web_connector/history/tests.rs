use super::*;
use messenger_protocol::lightspeed::{MessageRange, MessageRangeLimit, ThreadsRange};

#[derive(Default)]
struct Mock {
    refuse: bool,
    messages: Vec<(i64, i64, String)>,
    threads: Vec<(i64, i64, i64, i64)>,
}

impl Mock {
    fn task(&self) -> Option<i64> {
        (!self.refuse).then_some((self.messages.len() + self.threads.len()) as i64)
    }
}

impl HistoryGateway for Mock {
    fn messages(&mut self, thread: i64, before_ms: i64, before_id: &str) -> Option<i64> {
        self.messages
            .push((thread, before_ms, before_id.to_owned()));
        self.task()
    }
    fn threads(&mut self, group: i64, parent: i64, thread: i64, before_ms: i64) -> Option<i64> {
        self.threads.push((group, parent, thread, before_ms));
        self.task()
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
    fn drain(&mut self) {
        self.shared
            .dispatch_history(&mut self.gateway, &mut self.db, "7", self.now);
    }
    fn ask(&mut self, shown: i64) -> Older {
        self.shared.ask_older("42", shown, self.now).0
    }
    fn receive(&mut self, records: &[Record]) {
        self.shared.observe_history(&mut self.db, "7", records);
    }
    fn state(&self) -> Older {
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

fn page(min: i64, max: i64, more: bool) -> Record {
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
    assert_eq!(new_heads(&f.db, "7", &records), ["42"]);
    assert!(new_heads(&f.db, "7", &records[1..]).is_empty());
    assert!(new_heads(&f.db, "7", &[records[0].clone(), page(500, 500, true)]).is_empty());
    f.receive(&records);
    f.ask(0);
    f.drain();
    assert_eq!(f.gateway.messages, [(42, 600, "mid.600".to_owned())]);
}
