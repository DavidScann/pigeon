use super::*;
use messenger_core::sqlite::inbox::{FactUpdate, ParticipantChange};
use messenger_protocol::lightspeed::ThreadParticipant;

// Synthetic values only.
const OWN: &str = "7";
const HASH: &str = "AbCd1234";

#[derive(Default)]
struct Mock {
    refuse: bool,
    sent: Vec<String>,
}

impl JoinGateway for Mock {
    fn join(&mut self, hash: &str) -> Option<i64> {
        self.sent.push(hash.to_owned());
        (!self.refuse).then_some(self.sent.len() as i64)
    }
}

struct Fixture {
    root: std::path::PathBuf,
    db: InboxStore,
    shared: Shared,
    gateway: Mock,
    now: Instant,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("messengpui-join-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("db");
        let db = InboxStore::open(&path, OWN).unwrap();
        let shared = Shared::new(true);
        shared.set_phase(Phase::Live);
        shared.inbox.set((path, OWN.into())).unwrap();
        Self { root, db, shared, gateway: Mock::default(), now: Instant::now() }
    }

    /// Save a chat, as its row would.
    fn chat(&mut self, id: i64, kind: i64) {
        self.db
            .upsert_threads(
                OWN,
                &[ThreadMeta {
                    thread_id: id.to_string(),
                    name: None,
                    kind,
                    encrypted: kind == 16,
                    last_activity_ms: 1,
                    unread_count: None,
                    has_messages: false,
                }],
            )
            .unwrap();
    }

    fn members(&mut self, id: i64, people: &[i64]) {
        let changes: Vec<ParticipantChange> = people
            .iter()
            .map(|person| ParticipantChange::Add {
                thread_id: id.to_string(),
                contact_id: person.to_string(),
            })
            .collect();
        self.db.apply_participants(OWN, &changes).unwrap();
    }

    fn link(&mut self, id: i64, hash: &str) {
        self.db
            .apply_chat_facts(
                OWN,
                &[FactUpdate::Invite {
                    thread_id: id.to_string(),
                    link: Some(format!("https://m.me/j/{hash}/")),
                }],
            )
            .unwrap();
    }

    fn dispatch(&mut self, seconds: u64) {
        self.shared.dispatch_join(
            &mut self.gateway,
            &self.db,
            OWN,
            self.now + Duration::from_secs(seconds),
        );
    }

    fn sent(&mut self) -> u64 {
        let request = self.shared.queue_join(HASH).unwrap();
        self.dispatch(0);
        assert_eq!(self.state(request), "sent");
        request
    }

    fn answer(&mut self, outcome: ChatOutcome, named: Option<i64>) {
        let task = self.gateway.sent.len() as i64;
        self.shared.join_answered(task, outcome, named, &self.db, OWN, self.now);
    }

    fn observe(&mut self, records: &[Record]) {
        self.shared.observe_join(&self.db, OWN, records);
    }

    fn state(&self, request: u64) -> String {
        self.shared.join_state(request)
    }
}

fn added(thread_key: i64, contact_id: i64) -> Record {
    Record::ParticipantAdded(ThreadParticipant {
        thread_key,
        contact_id,
        nickname: None,
        is_admin: false,
        read_watermark_ms: None, delivered_watermark_ms: None,
    })
}

#[test]
fn joining_needs_sending_a_live_session_and_a_safe_hash() {
    let mut f = Fixture::new();
    for hash in ["", "abc", "ab/cd", "abcd efg"] {
        assert_eq!(f.shared.queue_join(hash), None, "{hash:?}");
    }
    f.shared.set_sending_allowed(false);
    assert_eq!(f.shared.queue_join(HASH), None);
    f.shared.set_sending_allowed(true);
    f.shared.set_phase(Phase::Syncing);
    assert_eq!(f.shared.queue_join(HASH), None);
    f.shared.set_phase(Phase::Live);

    // Both are checked again before it leaves.
    let off = f.shared.queue_join(HASH).unwrap();
    assert_eq!(f.shared.queue_join(HASH), None, "one at a time");
    f.shared.set_sending_allowed(false);
    f.dispatch(0);
    assert_eq!(f.state(off), "failed");
    f.shared.set_sending_allowed(true);
    f.dispatch(1);
    assert_eq!(f.state(off), "failed");
    let dropped = f.shared.queue_join(HASH).unwrap();
    f.shared.set_phase(Phase::Syncing);
    f.dispatch(0);
    assert_eq!(f.state(dropped), "failed");
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn it_leaves_once_and_is_done_only_when_the_chat_is_saved() {
    let mut f = Fixture::new();
    let request = f.sent();
    f.dispatch(1);
    f.dispatch(2);
    assert_eq!(f.gateway.sent, [HASH]);
    f.answer(ChatOutcome::Confirmed, Some(42));
    assert_eq!(f.state(request), "sent", "no chat yet");
    f.chat(42, 2);
    f.observe(&[]);
    assert_eq!(f.state(request), "done:42");

    // The rows were saved before the answer.
    f.chat(43, 2);
    let request = f.sent();
    f.answer(ChatOutcome::Answered, Some(43));
    assert_eq!(f.state(request), "done:43");

    // A one-to-one chat is not what a group link leads to.
    f.chat(44, 1);
    let request = f.sent();
    f.answer(ChatOutcome::Confirmed, Some(44));
    f.dispatch(10);
    assert_eq!(f.state(request), "unknown");
    assert_eq!(f.gateway.sent.len(), 3);
}

#[test]
fn a_saved_chat_with_this_link_or_a_new_membership_counts_only_after_an_answer() {
    let mut f = Fixture::new();
    // Left long ago: the link is still saved, the account is not listed.
    f.chat(50, 2);
    f.link(50, HASH);
    f.members(50, &[8]);
    let request = f.sent();
    f.observe(&[]);
    f.answer(ChatOutcome::Answered, None);
    assert_eq!(f.state(request), "sent", "a stale link says nothing");
    f.members(50, &[7]);
    f.observe(&[]);
    assert_eq!(f.state(request), "done:50");

    let mut f = Fixture::new();
    f.chat(60, 2);
    f.members(60, &[7, 8]);
    f.chat(61, 2);
    let request = f.sent();
    // An old chat's member rows, a stranger added, and our own addition before any answer.
    f.observe(&[added(60, 7), added(62, 8)]);
    f.members(61, &[7]);
    f.observe(&[added(61, 7)]);
    assert_eq!(f.state(request), "sent", "no answer yet");
    f.answer(ChatOutcome::Confirmed, None);
    assert_eq!(f.state(request), "done:61");

    let mut f = Fixture::new();
    f.chat(70, 2);
    f.chat(71, 2);
    let request = f.sent();
    f.answer(ChatOutcome::Confirmed, None);
    f.observe(&[added(70, 7), added(71, 7)]);
    assert_eq!(f.state(request), "sent", "two at once cannot be told apart");
    f.dispatch(10);
    assert_eq!(f.state(request), "unknown");
}

#[test]
fn a_refusal_silence_or_the_end_of_the_session_is_said_as_it_is() {
    let mut f = Fixture::new();
    let rejected = f.sent();
    f.answer(ChatOutcome::Rejected, Some(42));
    assert_eq!(f.state(rejected), "failed");

    let silent = f.sent();
    f.answer(ChatOutcome::Unanswered, None);
    assert_eq!(f.state(silent), "unknown");
    f.chat(42, 2);
    f.observe(&[added(42, 7)]);
    assert_eq!(f.state(silent), "unknown", "the ending stands");

    let quiet = f.sent();
    f.dispatch(29);
    assert_eq!(f.state(quiet), "sent");
    f.dispatch(30);
    assert_eq!(f.state(quiet), "unknown");

    let waiting = f.shared.queue_join(HASH).unwrap();
    f.shared.finish_join();
    assert_eq!(f.state(waiting), "failed");
    let flying = f.sent();
    f.shared.finish_join();
    assert_eq!(f.state(flying), "unknown");
    f.dispatch(1);
    assert_eq!(f.gateway.sent.len(), 4, "nothing was sent again");
    assert_eq!(f.state(flying + 1), "absent");

    f.gateway.refuse = true;
    let refused = f.shared.queue_join(HASH).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(refused), "failed");
}

#[test]
fn a_saved_group_of_this_link_is_found_without_a_session() {
    let mut f = Fixture::new();
    let path = f.root.join("db");
    assert_eq!(saved_join(&path, OWN, HASH), None);
    f.chat(42, 2);
    f.link(42, HASH);
    assert_eq!(saved_join(&path, OWN, HASH).as_deref(), Some("42"), "members never listed");
    f.members(42, &[8]);
    assert_eq!(saved_join(&path, OWN, HASH), None, "not in it");
    f.members(42, &[7]);
    assert_eq!(saved_join(&path, OWN, HASH).as_deref(), Some("42"));
    assert_eq!(saved_join(&path, OWN, "Other123"), None);
    assert_eq!(saved_join(&path, OWN, "../x"), None);
}
