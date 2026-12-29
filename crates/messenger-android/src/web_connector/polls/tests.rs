//! Synthetic IDs and text only.

use super::*;
use messenger_core::sqlite::inbox::{InboxMessage, ParticipantChange};
use messenger_protocol::lightspeed::PollRow;

const OWN: &str = "7";
const GROUP: i64 = 42;
const DIRECT: i64 = 8;
const SECRET: i64 = 43;
const POLL: i64 = 500;

#[derive(Default)]
struct Fake {
    sent: Vec<String>,
    refuse: bool,
    encrypted: Vec<i64>,
}

impl Fake {
    fn task(&mut self, what: String) -> Option<i64> {
        if self.refuse {
            return None;
        }
        self.sent.push(what);
        Some(self.sent.len() as i64 - 1)
    }
}

impl PollGateway for Fake {
    fn create(&mut self, key: i64, question: &str, options: &[String]) -> Option<i64> {
        self.task(format!("create {key} {question} {options:?}"))
    }
    fn vote(&mut self, key: i64, poll: i64, selected: &[i64]) -> Option<i64> {
        self.task(format!("vote {key} {poll} {selected:?}"))
    }
    fn add(&mut self, key: i64, poll: i64, selected: &[i64], option: &str) -> Option<i64> {
        self.task(format!("add {key} {poll} {selected:?} {option}"))
    }
}

struct Fixture {
    root: std::path::PathBuf,
    store: InboxStore,
    shared: Shared,
    gateway: Fake,
    now: Instant,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn thread(id: i64, kind: i64) -> ThreadMeta {
    ThreadMeta {
        thread_id: id.to_string(),
        name: Some("Synthetic".into()),
        kind,
        encrypted: kind == 16,
        last_activity_ms: 10,
        unread_count: None,
        has_messages: false,
    }
}

fn member(thread: i64, contact: i64) -> ParticipantChange {
    ParticipantChange::Add { thread_id: thread.to_string(), contact_id: contact.to_string() }
}

fn row(poll_id: i64, change: Row) -> Record {
    Record::Poll(PollRow {
        poll_id,
        thread_key: Some(GROUP),
        message_id: None,
        creation: None,
        timestamp_ms: 0,
        change,
    })
}

fn announced(poll_id: i64) -> Record {
    Record::Poll(PollRow {
        poll_id,
        thread_key: Some(GROUP),
        message_id: Some(format!("mid.{poll_id}")),
        creation: Some(true),
        timestamp_ms: 5,
        change: Row::Seen,
    })
}

fn option(poll_id: i64, option_id: i64, text: &str) -> Record {
    row(poll_id, Row::Option { option_id, text: text.into(), sort_key: Some(option_id) })
}

fn vote(poll_id: i64, option_id: i64, voter_id: i64, removed: bool) -> Record {
    row(poll_id, Row::Vote { option_id, voter_id, removed })
}

fn strings(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| (*s).to_owned()).collect()
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("messengpui-polls-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("db");
        let mut store = InboxStore::open(&path, OWN).unwrap();
        store.upsert_threads(OWN, &[thread(GROUP, 2), thread(DIRECT, 1), thread(SECRET, 16)]).unwrap();
        store
            .apply_participants(
                OWN,
                &[member(GROUP, 7), member(GROUP, 8), member(DIRECT, 7), member(DIRECT, 8), member(SECRET, 7)],
            )
            .unwrap();
        store
            .store_events(
                OWN,
                &[InboxMessage {
                    id: format!("mid.{POLL}"),
                    thread_id: GROUP.to_string(),
                    sender_id: "8".into(),
                    body: "synthetic event".into(),
                    timestamp_ms: 5,
                }],
            )
            .unwrap();
        persist(&mut store, OWN, &[announced(POLL), option(POLL, 1, "Ramen"), option(POLL, 2, "Tacos")]).unwrap();
        let shared = Shared::new(true);
        lock(&shared.status).phase = Phase::Live;
        shared.inbox.set((path, OWN.into())).unwrap();
        Self { root, store, shared, gateway: Fake::default(), now: Instant::now() }
    }

    fn vote(&self, selected: &[i64]) -> Option<u64> {
        self.shared.queue_vote(&GROUP.to_string(), POLL, selected.to_vec())
    }

    fn create(&self) -> Option<u64> {
        self.shared.queue_poll(&GROUP.to_string(), " Where next? ", &strings(&["Park ", " Pier"]))
    }

    fn dispatch(&mut self, seconds: u64) {
        let plain = |gateway: &Fake, key| !gateway.encrypted.contains(&key);
        self.shared.dispatch_polls(
            &mut self.gateway,
            plain,
            &self.store,
            OWN,
            self.now + Duration::from_secs(seconds),
        );
    }

    fn state(&self, request: u64) -> &'static str {
        self.shared.poll_state(request)
    }

    /// Rows as a socket batch brings them: saved first, then looked at.
    fn arrive(&mut self, records: &[Record]) {
        persist(&mut self.store, OWN, records).unwrap();
        self.shared.observe_polls(&self.store, OWN, records);
    }

    fn answer(&self, outcome: ChatOutcome) {
        let task = self.gateway.sent.len() as i64 - 1;
        self.shared.poll_answered(task, outcome, self.now);
    }

    fn sent(&mut self, selected: &[i64]) -> u64 {
        let request = self.vote(selected).unwrap();
        self.dispatch(0);
        assert_eq!(self.state(request), "sent");
        request
    }
}

#[test]
fn queueing_needs_sending_a_live_session_a_plain_group_and_a_saved_poll() {
    let f = Fixture::new();
    f.shared.set_sending_allowed(false);
    assert_eq!(f.vote(&[1]), None);
    assert_eq!(f.create(), None);
    f.shared.set_sending_allowed(true);
    lock(&f.shared.status).phase = Phase::Syncing;
    assert_eq!(f.vote(&[1]), None);
    assert_eq!(f.create(), None);
    lock(&f.shared.status).phase = Phase::Live;
    let options = strings(&["a", "b"]);
    for chat in [DIRECT, SECRET, 999] {
        assert_eq!(f.shared.queue_poll(&chat.to_string(), "Q?", &options), None, "{chat}");
        assert_eq!(f.shared.queue_vote(&chat.to_string(), POLL, vec![1]), None, "{chat}");
    }
    assert_eq!(f.shared.queue_vote(&GROUP.to_string(), 501, vec![1]), None, "unknown poll");
    assert_eq!(f.vote(&[3]), None, "unknown option");
    assert_eq!(f.vote(&[1, 1]), None);
    assert_eq!(f.vote(&[]), None, "nothing to change");
    for (question, options) in [
        ("", &["a", "b"][..]),
        ("Q?", &["a"][..]),
        ("Q?", &["a", " a "][..]),
        ("Q?", &["a", "  "][..]),
        ("Q\n?", &["a", "b"][..]),
    ] {
        assert_eq!(f.shared.queue_poll(&GROUP.to_string(), question, &strings(options)), None);
    }
    let first = f.vote(&[1]).unwrap();
    assert_eq!(f.vote(&[2]), None, "one at a time");
    assert_eq!(f.create(), None);
    assert_eq!(f.state(first), "queued");
}

#[test]
fn a_left_group_takes_no_vote() {
    let mut f = Fixture::new();
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove { thread_id: GROUP.to_string(), contact_id: OWN.into() }],
        )
        .unwrap();
    assert_eq!(f.vote(&[1]), None);
    assert_eq!(f.create(), None);
}

#[test]
fn everything_is_checked_again_before_it_leaves() {
    let mut f = Fixture::new();
    let off = f.vote(&[1]).unwrap();
    f.shared.set_sending_allowed(false);
    f.dispatch(0);
    assert_eq!(f.state(off), "failed");
    f.shared.set_sending_allowed(true);
    // Turning it back on does not revive the command.
    f.dispatch(0);
    assert_eq!(f.state(off), "failed");

    let off = f.create().unwrap();
    f.shared.set_sending_allowed(false);
    f.dispatch(0);
    assert_eq!(f.state(off), "failed");
    f.shared.set_sending_allowed(true);

    let cut = f.vote(&[1]).unwrap();
    f.gateway.encrypted.push(GROUP);
    f.dispatch(0);
    assert_eq!(f.state(cut), "failed");
    f.gateway.encrypted.clear();

    let dropped = f.vote(&[1]).unwrap();
    lock(&f.shared.status).phase = Phase::Syncing;
    f.dispatch(0);
    assert_eq!(f.state(dropped), "failed");
    lock(&f.shared.status).phase = Phase::Live;

    let left = f.create().unwrap();
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove { thread_id: GROUP.to_string(), contact_id: OWN.into() }],
        )
        .unwrap();
    f.dispatch(0);
    assert_eq!(f.state(left), "failed");
    assert!(f.gateway.sent.is_empty());

    let mut f = Fixture::new();
    f.gateway.refuse = true;
    let refused = f.vote(&[1]).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(refused), "failed");
}

#[test]
fn a_vote_leaves_once_and_only_vote_rows_end_it_done() {
    let mut f = Fixture::new();
    let request = f.sent(&[2, 1]);
    f.dispatch(1);
    f.dispatch(2);
    assert_eq!(f.gateway.sent, ["vote 42 500 [1, 2]"]);
    f.answer(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "sent", "an answer is not the server's rows");
    assert!(f.store.poll_selection(OWN, "42", POLL).unwrap().unwrap().mine.is_empty());

    f.arrive(&[vote(POLL, 1, 8, false)]);
    assert_eq!(f.state(request), "sent", "someone else's vote");
    f.arrive(&[vote(POLL, 1, 7, false)]);
    assert_eq!(f.state(request), "sent", "half of the selection");
    f.arrive(&[vote(POLL, 2, 7, false)]);
    assert_eq!(f.state(request), "done");
    f.dispatch(100);
    assert_eq!(f.state(request), "done");
    assert_eq!(f.gateway.sent.len(), 1);

    // Taking every choice back is a vote too.
    let cleared = f.sent(&[]);
    f.arrive(&[vote(POLL, 1, 7, true), vote(POLL, 2, 7, true)]);
    assert_eq!(f.state(cleared), "done");
}

#[test]
fn a_selection_the_rows_already_show_is_not_sent() {
    let mut f = Fixture::new();
    let request = f.vote(&[1]).unwrap();
    persist(&mut f.store, OWN, &[vote(POLL, 1, 7, false)]).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "done");
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn an_unanswered_command_is_unknown_and_never_sent_again() {
    let mut f = Fixture::new();
    let rejected = f.sent(&[1]);
    f.answer(ChatOutcome::Rejected);
    assert_eq!(f.state(rejected), "failed");

    let silent = f.sent(&[1]);
    f.answer(ChatOutcome::Unanswered);
    assert_eq!(f.state(silent), "unknown");
    f.dispatch(1);
    f.arrive(&[vote(POLL, 1, 7, false)]);
    assert_eq!(f.state(silent), "unknown", "a late row does not rewrite the ending");
    persist(&mut f.store, OWN, &[vote(POLL, 1, 7, true)]).unwrap();

    let vague = f.sent(&[2]);
    f.answer(ChatOutcome::Answered);
    f.dispatch(9);
    assert_eq!(f.state(vague), "sent");
    f.dispatch(10);
    assert_eq!(f.state(vague), "unknown");

    let quiet = f.sent(&[2]);
    f.dispatch(44);
    assert_eq!(f.state(quiet), "sent");
    f.dispatch(45);
    assert_eq!(f.state(quiet), "unknown");
    f.dispatch(46);
    assert_eq!(f.gateway.sent.len(), 4, "nothing was retried");

    let waiting = f.vote(&[2]).unwrap();
    f.shared.finish_polls();
    assert_eq!(f.state(waiting), "failed");
    let flying = f.sent(&[2]);
    f.shared.finish_polls();
    assert_eq!(f.state(flying), "unknown");
    f.dispatch(1);
    assert_eq!(f.gateway.sent.len(), 5);
    assert_eq!(f.state(flying + 1), "absent");
}

#[test]
fn a_new_poll_is_done_only_when_a_new_matching_poll_arrives() {
    let mut f = Fixture::new();
    let request = f.create().unwrap();
    f.dispatch(0);
    assert_eq!(f.gateway.sent, [r#"create 42 Where next? ["Park", "Pier"]"#]);
    f.answer(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "sent");
    // The older poll gaining an option, and a new poll with other options.
    f.arrive(&[option(POLL, 3, "Park"), announced(600), option(600, 61, "Park"), option(600, 62, "Zoo")]);
    assert_eq!(f.state(request), "sent");
    f.arrive(&[announced(700), option(700, 71, "Pier"), option(700, 72, "Park")]);
    assert_eq!(f.state(request), "done");
    assert_eq!(f.gateway.sent.len(), 1);

    // The same again: the poll just made was there before, so it cannot confirm.
    let again = f.create().unwrap();
    f.dispatch(0);
    f.arrive(&[announced(700), option(700, 71, "Pier")]);
    f.dispatch(45);
    assert_eq!(f.state(again), "unknown");
    assert_eq!(f.gateway.sent.len(), 2);
}

#[test]
fn an_added_option_keeps_the_vote_and_leaves_once() {
    let mut f = Fixture::new();
    persist(&mut f.store, OWN, &[vote(POLL, 2, 7, false), vote(POLL, 1, 8, false)]).unwrap();
    let request = f.shared.queue_poll_option(&GROUP.to_string(), POLL, "  Soup ").unwrap();
    assert!(f.gateway.sent.is_empty(), "queued only");
    assert_eq!(f.vote(&[1]), None, "one at a time");
    // The vote changes before it leaves: the current one is what must be kept.
    persist(&mut f.store, OWN, &[vote(POLL, 1, 7, false)]).unwrap();
    f.dispatch(0);
    f.dispatch(1);
    assert_eq!(f.gateway.sent, ["add 42 500 [1, 2] Soup"]);
    assert_eq!(f.state(request), "sent");
    f.answer(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "sent", "an answer is not the server's rows");
    f.arrive(&[vote(POLL, 1, 8, false)]);
    assert_eq!(f.state(request), "sent", "a vote lists no option");
    f.arrive(&[option(POLL, 4, "Curry")]);
    assert_eq!(f.state(request), "sent", "another option");
    f.arrive(&[option(POLL, 3, "Soup")]);
    assert_eq!(f.state(request), "done");
    assert_eq!(f.store.poll_selection(OWN, "42", POLL).unwrap().unwrap().mine, [1, 2]);
    assert_eq!(f.gateway.sent.len(), 1);
}

#[test]
fn an_option_is_added_only_with_room_and_once() {
    let mut f = Fixture::new();
    let group = GROUP.to_string();
    for text in ["", "  ", "Ramen", " Tacos ", "a\nb"] {
        assert_eq!(f.shared.queue_poll_option(&group, POLL, text), None, "{text:?}");
    }
    assert_eq!(f.shared.queue_poll_option(&group, POLL, &"x".repeat(101)), None);
    assert_eq!(f.shared.queue_poll_option(&group, 501, "Soup"), None, "unknown poll");
    assert_eq!(f.shared.queue_poll_option(&DIRECT.to_string(), POLL, "Soup"), None);
    f.shared.set_sending_allowed(false);
    assert_eq!(f.shared.queue_poll_option(&group, POLL, "Soup"), None);
    f.shared.set_sending_allowed(true);

    // It arrives from someone else before ours leaves: nothing is sent.
    let late = f.shared.queue_poll_option(&group, POLL, "Soup").unwrap();
    persist(&mut f.store, OWN, &[option(POLL, 3, "Soup")]).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(late), "failed");
    assert!(f.gateway.sent.is_empty());

    let more: Vec<Record> = (4..=9).map(|id| option(POLL, id, &format!("Option {id}"))).collect();
    persist(&mut f.store, OWN, &more).unwrap();
    let tenth = f.shared.queue_poll_option(&group, POLL, "Tenth").unwrap();
    f.dispatch(0);
    assert_eq!(f.state(tenth), "sent");
    f.answer(ChatOutcome::Unanswered);
    assert_eq!(f.state(tenth), "unknown");
    f.dispatch(100);
    assert_eq!(f.gateway.sent.len(), 1, "never again by itself");
    let rest: Vec<Record> = (10..=MAX_POLL_CHOICES as i64).map(|id| option(POLL, id, &format!("Option {id}"))).collect();
    persist(&mut f.store, OWN, &rest).unwrap();
    assert_eq!(f.shared.queue_poll_option(&group, POLL, "One more"), None, "the poll is full");
}
