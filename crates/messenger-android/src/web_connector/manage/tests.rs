//! Synthetic IDs and names only.

use super::*;
use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, ParticipantChange};
use messenger_protocol::lightspeed::{PinnedMessage, ThreadMute, ThreadParticipant, Value};
use std::sync::mpsc;

const OWN: &str = "7";
const GROUP: i64 = 42;
const DIRECT: i64 = 8;
const SECRET: i64 = 43;

#[derive(Default)]
struct Fake {
    sent: Vec<String>,
    refuse: bool,
    encrypted: Vec<i64>,
    /// Every upload started, with the sender its result comes through.
    uploads: Vec<(i64, Vec<u8>, mpsc::SyncSender<Option<i64>>)>,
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

impl ManageGateway for Fake {
    fn rename(&mut self, key: i64, name: &str, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("rename {key} {name}{mark}"))
    }
    fn nickname(&mut self, key: i64, contact: i64, name: &str, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("nickname {key} {contact} {name}{mark}"))
    }
    fn quick_emoji(&mut self, key: i64, emoji: &str, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("emoji {key} {emoji}{mark}"))
    }
    fn theme(&mut self, key: i64, theme: i64, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("theme {key} {theme}{mark}"))
    }
    fn photo(&mut self, key: i64, image: i64, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("photo {key} {image}{mark}"))
    }
    fn add(&mut self, key: i64, ids: &[i64]) -> Option<i64> {
        self.task(format!("add {key} {ids:?}"))
    }
    fn remove(&mut self, key: i64, contact: i64) -> Option<i64> {
        self.task(format!("remove {key} {contact}"))
    }
    fn delete(&mut self, key: i64) -> Option<i64> {
        self.task(format!("delete {key}"))
    }
    fn archive(&mut self, key: i64, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("archive {key}{mark}"))
    }
    fn unarchive(&mut self, key: i64, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("unarchive {key}{mark}"))
    }
    fn share_contact(&mut self, key: i64, contact: i64) -> Option<i64> {
        self.task(format!("share {key} {contact}"))
    }
    fn mark_unread(&mut self, key: i64, last_activity_ms: i64, sealed: bool) -> Option<i64> {
        let mark = if sealed { " sealed" } else { "" };
        self.task(format!("unread {key} {last_activity_ms}{mark}"))
    }
    fn restrict(&mut self, contact: i64, restrict: bool) -> Option<i64> {
        self.task(format!("restrict {contact} {restrict}"))
    }
    fn set_admin(&mut self, key: i64, contact: i64, admin: bool) -> Option<i64> {
        self.task(format!("admin {key} {contact} {admin}"))
    }
    fn set_approval(&mut self, key: i64, on: bool) -> Option<i64> {
        self.task(format!("approval {key} {on}"))
    }
    fn reset_invite(&mut self, key: i64) -> Option<i64> {
        self.task(format!("reset-invite {key}"))
    }
    fn mute(&mut self, key: i64, expire: i64) -> Option<i64> {
        self.task(format!("mute {key} {expire}"))
    }
    fn create(&mut self, ids: &[i64]) -> Option<(i64, i64)> {
        self.task(format!("create {ids:?}"))
            .map(|task| (task, 1_000 + task))
    }
    fn accept(&mut self, key: i64, encrypted: bool) -> Option<i64> {
        self.task(format!("accept {key} {encrypted}"))
    }
    fn block(&mut self, contact: i64, block: bool) -> Option<i64> {
        self.task(format!("block {contact} {block}"))
    }
    fn pin(&mut self, key: i64, message: &str, pinned: bool) -> Option<i64> {
        self.task(format!("pin {key} {message} {pinned}"))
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
        encrypted: matches!(kind, 15 | 16),
        last_activity_ms: 10,
        unread_count: None,
        has_messages: false,
    }
}

fn member(thread: i64, contact: i64) -> ParticipantChange {
    ParticipantChange::Add {
        thread_id: thread.to_string(),
        contact_id: contact.to_string(),
    }
}

impl Fixture {
    fn new() -> Self {
        let root =
            std::env::temp_dir().join(format!("messengpui-manage-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("db");
        let mut store = InboxStore::open(&path, OWN).unwrap();
        store
            .upsert_threads(
                OWN,
                &[thread(GROUP, 2), thread(DIRECT, 1), thread(SECRET, 16)],
            )
            .unwrap();
        store
            .apply_participants(
                OWN,
                &[
                    member(GROUP, 7),
                    member(GROUP, 8),
                    member(GROUP, 9),
                    member(DIRECT, 7),
                    member(DIRECT, 8),
                    member(SECRET, 7),
                    member(SECRET, 8),
                ],
            )
            .unwrap();
        let shared = Shared::new(true);
        lock(&shared.status).phase = Phase::Live;
        shared.inbox.set((path, OWN.into())).unwrap();
        Self {
            root,
            store,
            shared,
            gateway: Fake::default(),
            now: Instant::now(),
        }
    }

    fn queue(&self, thread: i64, action: Action) -> Option<u64> {
        self.shared.queue_manage(&thread.to_string(), action)
    }

    fn dispatch(&mut self, seconds: u64) {
        let plain = |gateway: &Fake, key| !gateway.encrypted.contains(&key);
        let mut started = Vec::new();
        let start = |key, bytes: Zeroizing<Vec<u8>>| {
            let (tx, rx) = mpsc::sync_channel(1);
            started.push((key, bytes.to_vec(), tx));
            Some(rx)
        };
        self.shared.dispatch_manage(
            &mut self.gateway,
            plain,
            &self.store,
            OWN,
            start,
            self.now + Duration::from_secs(seconds),
        );
        self.gateway.uploads.extend(started);
    }

    fn state(&self, request: u64) -> &'static str {
        self.shared.manage_state(request)
    }

    /// Queued for the encrypted group.
    fn sent_sealed(&mut self, action: Action) -> u64 {
        let request = self.queue(SECRET, action).unwrap();
        self.dispatch(0);
        assert_eq!(self.state(request), "queued");
        request
    }

    fn sent(&mut self, thread: i64, action: Action) -> u64 {
        let request = self.queue(thread, action).unwrap();
        self.dispatch(0);
        assert_eq!(self.state(request), "sent");
        request
    }

    fn observe(&self, records: &[Record]) {
        self.shared.observe_manage(&self.store, OWN, records);
    }

    fn last_task(&self) -> i64 {
        self.gateway.sent.len() as i64 - 1
    }

    fn answer(&self, outcome: ChatOutcome) {
        self.shared
            .manage_answered(self.last_task(), outcome, None, self.now);
    }
}

fn name(value: &str) -> Action {
    Action::Rename(Zeroizing::new(value.into()))
}

fn every_action() -> Vec<Action> {
    vec![
        name("New"),
        Action::Add(vec![11]),
        Action::Remove(8),
        Action::Leave,
        Action::Delete,
        Action::Mute(-1),
        nick(8, "Sammy"),
        emoji("🌻"),
        Action::Theme(DEFAULT_THEME.0),
        Action::Archive,
        Action::Unarchive,
        Action::MarkUnread,
        Action::Admin { contact: 8, admin: true },
        Action::ResetInvite,
    ]
}

mod chat_state;
mod restrict;
mod sealed_pins;

fn emoji(value: &str) -> Action {
    Action::QuickEmoji(value.into())
}

fn nick(contact: i64, value: &str) -> Action {
    Action::Nickname {
        contact,
        name: Zeroizing::new(value.into()),
    }
}

#[test]
fn nothing_is_queued_for_an_encrypted_one_to_one_or_an_unknown_chat() {
    let mut f = Fixture::new();
    const SEALED_ONE: i64 = 44;
    f.store
        .upsert_threads(OWN, &[thread(SEALED_ONE, 15)])
        .unwrap();
    f.store
        .apply_participants(OWN, &[member(SEALED_ONE, 7), member(SEALED_ONE, 8)])
        .unwrap();
    encrypted_online(&f);
    for action in every_action() {
        // Marking unread goes to the account for an encrypted chat too.
        if offered_code(&action).is_none() && !matches!(action, Action::MarkUnread) {
            assert_eq!(f.queue(SEALED_ONE, action.clone()), None);
        }
        assert_eq!(f.queue(999, action), None);
    }
    assert_eq!(f.shared.queue_photo(&SEALED_ONE.to_string(), jpeg()), None);
    assert!(lock(&f.shared.manage).command.is_none());
    f.dispatch(0);
    assert!(f.gateway.sent.is_empty());
}

fn encrypted_online(f: &Fixture) {
    lock(&f.shared.status).e2ee.phase = E2eePhase::Online;
}

/// What the encrypted client was asked to do.
fn drain(f: &mut Fixture, answer: GroupChanged) -> Vec<String> {
    let mut asked = Vec::new();
    f.shared
        .drain_group_change(&f.store, OWN, |group, change| {
            asked.push(match change {
                GroupChange::Add(ids) => format!("{group} add {ids:?}"),
                GroupChange::Remove(id) => format!("{group} remove {id}"),
                GroupChange::Leave => format!("{group} leave"),
            });
            answer
        });
    asked
}

#[test]
fn an_encrypted_group_offers_only_its_name_photo_and_members() {
    let f = Fixture::new();
    encrypted_online(&f);
    for action in [
        Action::Delete,
        Action::Mute(-1),
        Action::ShareContact { contact: 8 },
        Action::Admin { contact: 8, admin: true },
        Action::Approval { on: true },
        Action::Pin {
            message: "a".into(),
            pinned: true,
        },
        Action::Add(vec![7]),
        Action::Remove(7),
        Action::Remove(99),
    ] {
        assert_eq!(f.queue(SECRET, action), None);
    }
}

#[test]
fn an_encrypted_group_is_renamed_and_photographed_as_one() {
    let mut f = Fixture::new();
    f.gateway.encrypted.push(SECRET);
    let request = f.sent(SECRET, name("New"));
    f.answer(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "done");

    let request = f.shared.queue_photo(&SECRET.to_string(), jpeg()).unwrap();
    f.dispatch(0);
    f.gateway.uploads.last().unwrap().2.send(Some(9)).unwrap();
    f.dispatch(1);
    assert_eq!(f.state(request), "sent");
    assert_eq!(f.gateway.sent, ["rename 43 New sealed", "photo 43 9 sealed"]);
}

#[test]
fn a_chat_saved_as_the_other_kind_by_the_time_it_leaves_gets_nothing() {
    for action in [name("New"), Action::Add(vec![11]), Action::Leave] {
        let mut f = Fixture::new();
        encrypted_online(&f);
        let request = f.queue(GROUP, action).unwrap();
        f.store.upsert_threads(OWN, &[thread(GROUP, 16)]).unwrap();
        assert!(drain(&mut f, GroupChanged::Done).is_empty(), "not the client's");
        f.dispatch(0);
        assert_eq!(f.state(request), "failed");
        assert!(f.gateway.sent.is_empty());
    }
}

#[test]
fn members_of_an_encrypted_group_change_only_through_the_encrypted_client() {
    let mut f = Fixture::new();
    encrypted_online(&f);
    let wanted = [
        (Action::Add(vec![11, 12]), r#"43@g.us add ["11", "12"]"#),
        (Action::Remove(8), "43@g.us remove 8"),
        (Action::Leave, "43@g.us leave"),
    ];
    for (action, asked) in wanted {
        let request = f.sent_sealed(action);
        f.dispatch(100);
        assert_eq!(f.state(request), "queued");
        assert_eq!(drain(&mut f, GroupChanged::Done), [asked]);
        assert_eq!(f.state(request), "done");
        assert!(drain(&mut f, GroupChanged::Done).is_empty(), "only once");
    }
    for (answer, state) in [
        (GroupChanged::Partial, "partial"),
        (GroupChanged::Refused, "failed"),
        (GroupChanged::NotSent, "failed"),
        (GroupChanged::Unconfirmed, "unknown"),
    ] {
        let request = f.sent_sealed(Action::Add(vec![11]));
        assert_eq!(drain(&mut f, answer).len(), 1);
        assert_eq!(f.state(request), state);
        f.dispatch(1_000);
        assert!(drain(&mut f, GroupChanged::Done).is_empty());
        assert_eq!(f.state(request), state);
    }
    assert!(f.gateway.sent.is_empty(), "nothing went unencrypted");
}

#[test]
fn a_waiting_change_is_dropped_with_the_encrypted_connection() {
    let mut f = Fixture::new();
    for action in [Action::Add(vec![11]), Action::Remove(8), Action::Leave] {
        assert_eq!(f.queue(SECRET, action), None, "the client is not online");
    }
    encrypted_online(&f);
    let request = f.sent_sealed(Action::Remove(8));
    f.shared.retire_encrypted_commands();
    assert_eq!(f.state(request), "failed");
    encrypted_online(&f);
    assert!(drain(&mut f, GroupChanged::Done).is_empty(), "not after a reconnect");

    let request = f.sent_sealed(Action::Leave);
    f.shared.finish_manage();
    assert_eq!(f.state(request), "failed");
    assert!(drain(&mut f, GroupChanged::Done).is_empty());
}

#[test]
fn a_change_to_an_encrypted_group_is_checked_again_before_leaving() {
    let mut f = Fixture::new();
    encrypted_online(&f);
    let off = f.sent_sealed(Action::Leave);
    f.shared.set_sending_allowed(false);
    assert!(drain(&mut f, GroupChanged::Done).is_empty());
    assert_eq!(f.state(off), "failed");
    f.shared.set_sending_allowed(true);

    let syncing = f.sent_sealed(Action::Leave);
    lock(&f.shared.status).phase = Phase::Syncing;
    assert!(drain(&mut f, GroupChanged::Done).is_empty());
    assert_eq!(f.state(syncing), "failed");
    lock(&f.shared.status).phase = Phase::Live;

    let gone = f.sent_sealed(Action::Remove(8));
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove {
                thread_id: SECRET.to_string(),
                contact_id: "8".into(),
            }],
        )
        .unwrap();
    assert!(drain(&mut f, GroupChanged::Done).is_empty());
    assert_eq!(f.state(gone), "failed");

    let held = f.sent_sealed(Action::Add(vec![11]));
    f.store
        .set_thread_folders(OWN, &[(SECRET.to_string(), ThreadFolder::Requests)])
        .unwrap();
    assert!(drain(&mut f, GroupChanged::Done).is_empty());
    assert_eq!(f.state(held), "failed");
}

#[test]
fn queueing_needs_sending_a_live_session_and_a_fitting_chat() {
    let f = Fixture::new();
    f.shared.set_sending_allowed(false);
    for action in every_action() {
        assert_eq!(f.queue(GROUP, action), None);
    }
    assert_eq!(f.shared.queue_group(vec![8, 9]), None);
    f.shared.set_sending_allowed(true);
    lock(&f.shared.status).phase = Phase::Syncing;
    assert_eq!(f.queue(GROUP, Action::Delete), None);
    lock(&f.shared.status).phase = Phase::Live;
    for action in [
        name("x"),
        Action::Add(vec![11]),
        Action::Leave,
        Action::Remove(8),
    ] {
        assert_eq!(f.queue(DIRECT, action), None, "a one-to-one is not a group");
    }
    assert_eq!(
        f.queue(GROUP, Action::Remove(7)),
        None,
        "leaving is its own action"
    );
    assert_eq!(f.queue(GROUP, Action::Remove(99)), None);
    assert_eq!(f.queue(GROUP, Action::Add(vec![7])), None);
    assert_eq!(f.queue(GROUP, Action::Add(vec![11, 11])), None);
    assert_eq!(f.queue(GROUP, name("  ")), None);
    assert_eq!(f.queue(GROUP, Action::Mute(-2)), None);
    assert_eq!(f.shared.queue_group(vec![8]), None);
    assert_eq!(f.shared.queue_group(vec![7, 8]), None);
    let first = f.queue(GROUP, name("x")).unwrap();
    assert_eq!(f.queue(GROUP, name("x")), None, "one at a time");
    assert_eq!(f.shared.queue_group(vec![8, 9]), None);
    assert_eq!(f.state(first), "queued");
}

#[test]
fn a_left_group_can_still_be_deleted_but_not_changed() {
    let mut f = Fixture::new();
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove {
                thread_id: GROUP.to_string(),
                contact_id: OWN.into(),
            }],
        )
        .unwrap();
    for action in [
        name("x"),
        Action::Leave,
        Action::Mute(0),
        Action::Add(vec![11]),
    ] {
        assert_eq!(f.queue(GROUP, action), None);
    }
    f.sent(GROUP, Action::Delete);
    assert_eq!(f.gateway.sent, ["delete 42"]);
}

#[test]
fn each_command_leaves_once() {
    let mut f = Fixture::new();
    for (chat, action, wire) in [
        (GROUP, name("New"), "rename 42 New"),
        (GROUP, Action::Add(vec![11, 12]), "add 42 [11, 12]"),
        (GROUP, Action::Remove(8), "remove 42 8"),
        (GROUP, Action::Leave, "remove 42 7"),
        (DIRECT, Action::Delete, "delete 8"),
        (DIRECT, Action::Mute(-1), "mute 8 -1"),
    ] {
        f.gateway.sent.clear();
        let request = f.sent(chat, action);
        f.dispatch(1);
        f.dispatch(2);
        assert_eq!(f.gateway.sent, [wire]);
        f.answer(ChatOutcome::Confirmed);
        assert_eq!(f.state(request), "done");
        f.dispatch(100);
        assert_eq!(f.state(request), "done");
        assert_eq!(f.gateway.sent.len(), 1);
    }
}

#[test]
fn the_switch_and_the_saved_chat_are_checked_again_before_leaving() {
    let mut f = Fixture::new();
    let off = f.queue(GROUP, name("x")).unwrap();
    f.shared.set_sending_allowed(false);
    f.dispatch(0);
    assert_eq!(f.state(off), "failed");
    f.shared.set_sending_allowed(true);

    let left = f.queue(GROUP, name("x")).unwrap();
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove {
                thread_id: GROUP.to_string(),
                contact_id: OWN.into(),
            }],
        )
        .unwrap();
    f.dispatch(0);
    assert_eq!(f.state(left), "failed");

    let cut = f.queue(DIRECT, Action::Mute(0)).unwrap();
    f.gateway.encrypted.push(DIRECT);
    f.dispatch(0);
    assert_eq!(f.state(cut), "failed");

    let moved = f.queue(DIRECT, Action::Delete);
    assert!(moved.is_some());
    f.store.upsert_threads(OWN, &[thread(DIRECT, 16)]).unwrap();
    f.gateway.encrypted.clear();
    f.dispatch(0);
    assert_eq!(f.state(moved.unwrap()), "failed");
    assert!(f.gateway.sent.is_empty());

    f.gateway.refuse = true;
    let refused = f.queue(GROUP, Action::Delete).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(refused), "failed");
}

#[test]
fn outcomes_end_done_failed_or_unknown() {
    let mut f = Fixture::new();
    let rejected = f.sent(GROUP, name("x"));
    f.answer(ChatOutcome::Rejected);
    assert_eq!(f.state(rejected), "failed");

    let silent = f.sent(GROUP, name("x"));
    f.answer(ChatOutcome::Unanswered);
    assert_eq!(f.state(silent), "unknown");

    let vague = f.sent(GROUP, name("x"));
    f.answer(ChatOutcome::Answered);
    f.dispatch(9);
    assert_eq!(f.state(vague), "sent");
    f.dispatch(10);
    assert_eq!(f.state(vague), "unknown");

    let quiet = f.sent(GROUP, name("x"));
    f.dispatch(44);
    assert_eq!(f.state(quiet), "sent");
    f.dispatch(45);
    assert_eq!(f.state(quiet), "unknown");
    assert_eq!(f.gateway.sent.len(), 4, "nothing was retried");

    let waiting = f.queue(GROUP, name("x")).unwrap();
    f.shared.finish_manage();
    assert_eq!(f.state(waiting), "failed");
    let flying = f.sent(GROUP, name("x"));
    f.shared.finish_manage();
    assert_eq!(f.state(flying), "unknown");
    f.dispatch(1);
    assert_eq!(f.gateway.sent.len(), 5);
    assert_eq!(f.state(flying + 1), "absent");
}

#[test]
fn the_servers_rows_confirm_the_matching_command_only() {
    let mut f = Fixture::new();
    let added = |thread_key, contact_id| {
        Record::ParticipantAdded(ThreadParticipant {
            thread_key,
            contact_id,
            nickname: None,
            is_admin: false, read_watermark_ms: None, delivered_watermark_ms: None,
        })
    };
    let removed = |contact_id| Record::ParticipantRemoved {
        thread_key: GROUP,
        contact_id,
    };
    let renamed = |value: &str| {
        Record::ThreadUpdate(ThreadUpdate::Name {
            thread_key: GROUP,
            name: Some(value.into()),
        })
    };
    let muted = |thread_key, expire_time_ms| {
        Record::ThreadMute(ThreadMute {
            thread_key,
            expire_time_ms,
        })
    };

    let request = f.sent(GROUP, name("New"));
    f.observe(&[renamed("Other")]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[renamed("New")]);
    assert_eq!(f.state(request), "done");

    let request = f.sent(GROUP, Action::Add(vec![11, 12]));
    f.observe(&[added(GROUP, 11), added(DIRECT, 12)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[added(GROUP, 12)]);
    assert_eq!(f.state(request), "done");

    let request = f.sent(GROUP, Action::Remove(8));
    f.observe(&[removed(9)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[removed(8)]);
    assert_eq!(f.state(request), "done");

    let request = f.sent(GROUP, Action::Leave);
    f.observe(&[removed(7)]);
    assert_eq!(f.state(request), "done");

    let request = f.sent(DIRECT, Action::Mute(-1));
    f.observe(&[muted(GROUP, -1), muted(DIRECT, 0)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[muted(DIRECT, -1)]);
    assert_eq!(f.state(request), "done");

    let request = f.sent(DIRECT, Action::Delete);
    f.observe(&[Record::ThreadDeleted { thread_key: DIRECT }]);
    assert_eq!(f.state(request), "done");
    // A later answer cannot move a settled command.
    f.answer(ChatOutcome::Rejected);
    assert_eq!(f.state(request), "done");
}

#[test]
fn a_new_group_reports_its_key_and_is_not_requested_twice_while_unknown() {
    let mut f = Fixture::new();
    let first = f.shared.queue_group(vec![9, 8]).unwrap();
    f.dispatch(0);
    assert_eq!(f.gateway.sent, ["create [8, 9]"]);
    assert_eq!(f.shared.created_group(first), None);
    f.observe(&[Record::Unhandled {
        name: "replaceOptimisticThread".into(),
        args: vec![Value::I64(1_000), Value::I64(555)],
    }]);
    assert_eq!(f.state(first), "done");
    assert_eq!(f.shared.created_group(first).as_deref(), Some("555"));

    let second = f.shared.queue_group(vec![8, 9]).unwrap();
    f.dispatch(0);
    f.answer(ChatOutcome::Unanswered);
    assert_eq!(f.state(second), "unknown");
    let again = f.shared.queue_group(vec![9, 8]).unwrap();
    assert_eq!(f.state(again), "unknown");
    f.dispatch(0);
    assert_eq!(f.gateway.sent.len(), 2);
    let other = f.shared.queue_group(vec![8, 10]).unwrap();
    assert_eq!(f.state(other), "queued");
    f.dispatch(0);
    f.shared
        .manage_answered(2, ChatOutcome::Confirmed, Some(777), f.now);
    assert_eq!(f.shared.created_group(other).as_deref(), Some("777"));
}

#[test]
fn the_status_json_carries_no_name_or_id() {
    let mut f = Fixture::new();
    f.sent(GROUP, name("Secret plan"));
    let status = f.shared.status_json();
    assert!(!status.contains("Secret") && !status.contains("\"42\""));
}

#[test]
fn server_mutes_are_saved_from_both_row_kinds_and_dropped_with_the_chat() {
    let mut f = Fixture::new();
    let row = |key, mute| {
        let Record::Thread(mut t) = crate::web_connector::tests::thread(key, 2, "x") else {
            unreachable!()
        };
        t.mute_expire_time_ms = mute;
        Record::Thread(t)
    };
    let setting = Record::ThreadMute(ThreadMute {
        thread_key: DIRECT,
        expire_time_ms: -1,
    });
    let until = |f: &Fixture, key: i64| {
        f.store
            .chat_info(OWN, &key.to_string())
            .unwrap()
            .unwrap()
            .mute_until_ms
    };
    apply_mutes(&mut f.store, OWN, &[row(GROUP, Some(5_000)), setting]).unwrap();
    assert_eq!((until(&f, GROUP), until(&f, DIRECT)), (5_000, -1));
    apply_mutes(&mut f.store, OWN, &[row(GROUP, None)]).unwrap();
    assert_eq!(until(&f, GROUP), 5_000, "an absent column says nothing");
    apply_mutes(&mut f.store, OWN, &[row(GROUP, Some(0))]).unwrap();
    assert_eq!(until(&f, GROUP), 0);
    let deleted = [
        row(GROUP, Some(-1)),
        Record::ThreadDeleted { thread_key: GROUP },
    ];
    assert_eq!(apply_mutes(&mut f.store, OWN, &deleted), Ok(0));
}

/// An encrypted one-to-one with person 9.
const SEALED: i64 = 44;

fn block(on: bool) -> Action {
    Action::Block {
        block: on,
        contact: 0,
    }
}

fn status(contact_id: i64, action: i64, success: bool) -> Record {
    Record::UserBlockStatus(messenger_protocol::lightspeed::UserBlockStatus {
        contact_id,
        action,
        success,
        blocked_by_viewer_status: None,
        unblocked_since_ms: None,
    })
}

fn moved(thread_key: i64) -> Record {
    Record::ThreadMovedToInbox {
        thread_key,
        parent_thread_key: None,
    }
}

impl Fixture {
    fn with_sealed() -> Self {
        let mut f = Self::new();
        // The shared helper marks only encrypted groups.
        let sealed = ThreadMeta {
            encrypted: true,
            ..thread(SEALED, 15)
        };
        f.store.upsert_threads(OWN, &[sealed]).unwrap();
        f.store
            .apply_participants(OWN, &[member(SEALED, 7), member(SEALED, 9)])
            .unwrap();
        f
    }

    fn file(&mut self, thread: i64, folder: ThreadFolder) {
        self.store
            .set_thread_folders(OWN, &[(thread.to_string(), folder)])
            .unwrap();
    }

    fn folder(&self, thread: i64) -> ThreadFolder {
        self.store.thread_folder(OWN, &thread.to_string()).unwrap()
    }

    fn settle(&mut self, outcome: ChatOutcome) {
        let task = self.last_task();
        self.shared
            .settle_manage(&mut self.store, OWN, task, outcome, None, self.now)
            .unwrap();
    }
}

#[test]
fn a_held_chat_allows_only_accept_delete_and_block() {
    for folder in [
        ThreadFolder::Requests,
        ThreadFolder::Spam,
        ThreadFolder::Hidden,
    ] {
        let mut f = Fixture::new();
        for thread in [GROUP, DIRECT] {
            f.file(thread, folder);
        }
        for action in every_action() {
            if matches!(action, Action::Delete) {
                continue;
            }
            assert_eq!(f.queue(GROUP, action.clone()), None, "{folder:?}");
            assert_eq!(f.queue(DIRECT, action), None, "{folder:?}");
        }
        assert_eq!(f.queue(GROUP, block(true)), None, "a group has no sender");
        let request = folder != ThreadFolder::Hidden;
        for (thread, action, wire) in [
            (DIRECT, Action::Delete, "delete 8"),
            (DIRECT, block(true), "block 8 true"),
            (DIRECT, block(false), "block 8 false"),
            (GROUP, Action::Delete, "delete 42"),
        ]
        .into_iter()
        .chain(request.then_some((DIRECT, Action::Accept, "accept 8 false")))
        .chain(request.then_some((GROUP, Action::Accept, "accept 42 false")))
        {
            f.gateway.sent.clear();
            f.sent(thread, action);
            assert_eq!(f.gateway.sent, [wire]);
            f.shared.finish_manage();
        }
        if !request {
            assert_eq!(f.queue(DIRECT, Action::Accept), None);
        }
    }
}

#[test]
fn accept_is_only_for_a_request_and_block_works_in_any_folder() {
    let mut f = Fixture::with_sealed();
    for folder in [ThreadFolder::Inbox, ThreadFolder::Archived] {
        for thread in [GROUP, DIRECT, SEALED] {
            f.file(thread, folder);
            assert_eq!(f.queue(thread, Action::Accept), None, "{folder:?}");
        }
        f.gateway.sent.clear();
        f.sent(SEALED, block(true));
        assert_eq!(f.gateway.sent, ["block 9 true"]);
        f.shared.finish_manage();
    }
    // An encrypted request is accepted as one. Delete stays for unencrypted chats.
    f.file(SEALED, ThreadFolder::Requests);
    assert_eq!(f.queue(SEALED, Action::Delete), None);
    f.gateway.sent.clear();
    // The connection's view of encryption does not stop an accept or a block.
    f.gateway.encrypted.push(SEALED);
    f.sent(SEALED, Action::Accept);
    assert_eq!(f.gateway.sent, ["accept 44 true"]);
    f.shared.finish_manage();
    // A chat that left requests before the accept was sent.
    let late = f.queue(SEALED, Action::Accept).unwrap();
    f.file(SEALED, ThreadFolder::Inbox);
    f.dispatch(0);
    assert_eq!(f.state(late), "failed");
    f.shared.set_sending_allowed(false);
    f.file(SEALED, ThreadFolder::Requests);
    assert_eq!(f.queue(SEALED, Action::Accept), None);
    assert_eq!(f.queue(SEALED, block(true)), None);
    assert_eq!(f.gateway.sent.len(), 1);
}

#[test]
fn an_accept_moves_the_chat_only_when_confirmed() {
    let mut f = Fixture::new();
    let seen = |f: &Fixture| lock(&f.shared.status).changes;
    for outcome in [
        ChatOutcome::Rejected,
        ChatOutcome::Unanswered,
        ChatOutcome::Answered,
    ] {
        f.file(DIRECT, ThreadFolder::Requests);
        let request = f.sent(DIRECT, Action::Accept);
        f.settle(outcome);
        assert_eq!(f.folder(DIRECT), ThreadFolder::Requests, "{outcome:?}");
        f.dispatch(100);
        assert_ne!(f.state(request), "done");
    }
    // A late confirmation of a command already given up on moves nothing.
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.folder(DIRECT), ThreadFolder::Requests);

    let request = f.sent(DIRECT, Action::Accept);
    let before = seen(&f);
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "done");
    assert_eq!(f.folder(DIRECT), ThreadFolder::Inbox);
    assert!(seen(&f) > before, "the screen hears of the move");

    // The server's own row settles it too, and needs no local move.
    f.file(DIRECT, ThreadFolder::Spam);
    let request = f.sent(DIRECT, Action::Accept);
    f.observe(&[moved(GROUP)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[moved(DIRECT)]);
    assert_eq!(f.state(request), "done");

    // A row that names another folder since the request left wins.
    f.file(DIRECT, ThreadFolder::Requests);
    let request = f.sent(DIRECT, Action::Accept);
    let Record::Thread(mut row) = crate::web_connector::tests::thread(DIRECT, 1, "x") else {
        unreachable!()
    };
    row.folder = Some("spam".into());
    f.file(DIRECT, ThreadFolder::Spam);
    f.observe(&[Record::Thread(row)]);
    assert_eq!(f.state(request), "sent");
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "done");
    assert_eq!(f.folder(DIRECT), ThreadFolder::Spam);
    assert_eq!(f.gateway.sent.len(), 6, "nothing was retried");
}

#[test]
fn a_block_is_done_only_on_a_successful_row_and_is_never_resent() {
    let mut f = Fixture::new();
    let request = f.sent(DIRECT, block(true));
    f.observe(&[status(9, 1, true), status(8, 1, false), status(8, 0, true)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[status(8, 1, true)]);
    assert_eq!(f.state(request), "done");

    let vague = f.sent(DIRECT, block(false));
    f.settle(ChatOutcome::Answered);
    f.dispatch(10);
    assert_eq!(f.state(vague), "unknown");

    let lost = f.sent(DIRECT, block(true));
    f.shared.finish_manage();
    assert_eq!(f.state(lost), "unknown");
    f.dispatch(1);
    f.dispatch(100);
    assert_eq!(f.gateway.sent.len(), 3);
}

#[test]
fn a_nickname_is_for_a_person_in_a_plain_chat_and_leaves_once_behind_the_switch() {
    let mut f = Fixture::new();
    // Not someone outside the chat, not a blank or over-long name.
    for action in [nick(11, "x"), nick(0, "x"), nick(8, "  "), nick(8, &"n".repeat(51))] {
        assert_eq!(f.queue(GROUP, action), None);
    }
    f.shared.set_sending_allowed(false);
    assert_eq!(f.queue(GROUP, nick(8, "x")), None);
    f.shared.set_sending_allowed(true);
    for (chat, contact, value, wire) in [
        (GROUP, 8, "Sammy", "nickname 42 8 Sammy"),
        (GROUP, 7, "Me", "nickname 42 7 Me"),
        (DIRECT, 8, "", "nickname 8 8 "),
    ] {
        f.gateway.sent.clear();
        let request = f.sent(chat, nick(contact, value));
        f.dispatch(1);
        assert_eq!(f.gateway.sent, [wire]);
        // Unanswered is unknown, never sent again.
        f.answer(ChatOutcome::Unanswered);
        f.dispatch(100);
        assert_eq!((f.state(request), f.gateway.sent.len()), ("unknown", 1));
    }
    // Switched off between the question and the send.
    f.gateway.sent.clear();
    let held = f.queue(GROUP, nick(8, "x")).unwrap();
    f.shared.set_sending_allowed(false);
    f.dispatch(200);
    assert_eq!((f.state(held), f.gateway.sent.len()), ("failed", 0));
}

#[test]
fn only_a_full_row_with_that_name_confirms_a_nickname() {
    let mut f = Fixture::new();
    let row = |contact_id, nickname: Option<&str>| {
        Record::ParticipantAdded(ThreadParticipant {
            thread_key: GROUP,
            contact_id,
            nickname: nickname.map(Into::into),
            is_admin: false, read_watermark_ms: None, delivered_watermark_ms: None,
        })
    };
    for (value, shown) in [("Sammy", Some("Sammy")), ("", Some(""))] {
        let request = f.sent(GROUP, nick(8, value));
        f.observe(&[row(9, shown), row(8, None), row(8, Some("Other"))]);
        assert_eq!(f.state(request), "sent");
        f.observe(&[row(8, shown)]);
        assert_eq!(f.state(request), "done");
    }
}

/// A thread row carrying only the values these changes are confirmed by.
fn row(key: i64, emoji: Option<Option<&str>>, theme: Option<i64>, picture: Option<&str>) -> Record {
    let Record::Thread(mut thread) = crate::web_connector::tests::thread(key, 2, "Synthetic") else {
        unreachable!()
    };
    thread.custom_emoji = emoji.map(|value| value.map(str::to_owned));
    thread.theme_id = theme;
    thread.picture_url = picture.map(str::to_owned);
    Record::Thread(thread)
}

fn image(key: i64, url: &str) -> Record {
    Record::ThreadUpdate(ThreadUpdate::Image {
        thread_key: key,
        url: Some(url.into()),
        fallback: None,
    })
}

const PICTURE: &str = "https://example.invalid/new.jpg";
const SEEN_THEME: i64 = 900_000_000_000_001;

fn jpeg() -> Zeroizing<Vec<u8>> {
    Zeroizing::new(vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2])
}

fn block_contact(f: &mut Fixture, contact: &str) {
    f.store.set_blocked(OWN, &[(contact.into(), true)]).unwrap();
}

#[test]
fn an_emoji_or_theme_is_for_a_current_member_of_a_plain_chat() {
    let mut f = Fixture::new();
    f.store.apply_theme_choices(OWN, &[(SEEN_THEME, -1)]).unwrap();
    for (chat, action, wire) in [
        (GROUP, emoji("👍🏽"), "emoji 42 👍🏽".to_owned()),
        (DIRECT, emoji("🌻"), "emoji 8 🌻".to_owned()),
        (GROUP, Action::Theme(SEEN_THEME), format!("theme 42 {SEEN_THEME}")),
        (DIRECT, Action::Theme(DEFAULT_THEME.0), format!("theme 8 {}", DEFAULT_THEME.0)),
    ] {
        f.gateway.sent.clear();
        let request = f.sent(chat, action.clone());
        f.dispatch(1);
        assert_eq!(f.gateway.sent, [wire]);
        // Unanswered is unknown, and never sent again.
        f.answer(ChatOutcome::Unanswered);
        f.dispatch(100);
        assert_eq!((f.state(request), f.gateway.sent.len()), ("unknown", 1));
    }
    for bad in [
        emoji(""),
        emoji("a"),
        emoji("👍 👍"),
        Action::Theme(0),
        // Never received, so never offered.
        Action::Theme(SEEN_THEME + 1),
        Action::Photo,
    ] {
        assert_eq!(f.queue(GROUP, bad), None);
    }
    block_contact(&mut f, "8");
    for action in [emoji("🌻"), Action::Theme(DEFAULT_THEME.0)] {
        assert_eq!(f.queue(DIRECT, action), None, "blocked");
    }
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove {
                thread_id: GROUP.to_string(),
                contact_id: OWN.into(),
            }],
        )
        .unwrap();
    for action in [emoji("🌻"), Action::Theme(DEFAULT_THEME.0)] {
        assert_eq!(f.queue(GROUP, action), None, "no longer in the group");
    }
}

#[test]
fn an_emoji_or_theme_is_checked_again_when_it_leaves() {
    let mut f = Fixture::new();
    for action in [emoji("🌻"), Action::Theme(DEFAULT_THEME.0)] {
        let held = f.queue(GROUP, action.clone()).unwrap();
        f.shared.set_sending_allowed(false);
        f.dispatch(0);
        assert_eq!((f.state(held), f.gateway.sent.len()), ("failed", 0));
        f.shared.set_sending_allowed(true);
        let held = f.queue(GROUP, action).unwrap();
        f.gateway.encrypted = vec![GROUP];
        f.dispatch(0);
        assert_eq!((f.state(held), f.gateway.sent.len()), ("failed", 0));
        f.gateway.encrypted.clear();
    }
}

#[test]
fn only_a_thread_row_with_that_value_confirms_an_emoji_or_theme() {
    let mut f = Fixture::new();
    for (action, wrong, right) in [
        (
            emoji("🌻"),
            vec![
                row(DIRECT, Some(Some("🌻")), None, None),
                row(GROUP, Some(Some("🌵")), None, None),
                row(GROUP, Some(None), None, None),
                row(GROUP, None, None, None),
            ],
            row(GROUP, Some(Some("🌻")), None, None),
        ),
        (
            Action::Theme(DEFAULT_THEME.0),
            vec![
                row(DIRECT, None, Some(DEFAULT_THEME.0), None),
                row(GROUP, None, Some(SEEN_THEME), None),
                row(GROUP, None, None, None),
            ],
            row(GROUP, None, Some(DEFAULT_THEME.0), None),
        ),
    ] {
        // A successful answer alone is not the change showing.
        let request = f.sent(GROUP, action.clone());
        f.observe(&wrong);
        f.answer(ChatOutcome::Confirmed);
        assert_eq!(f.state(request), "sent");
        f.dispatch(11);
        assert_eq!(f.state(request), "unknown");

        let request = f.sent(GROUP, action.clone());
        f.answer(ChatOutcome::Confirmed);
        f.observe(std::slice::from_ref(&right));
        assert_eq!(f.state(request), "done");

        let request = f.sent(GROUP, action);
        f.answer(ChatOutcome::Rejected);
        f.observe(&[right]);
        assert_eq!(f.state(request), "failed");
    }
}

/// The server answers these for an encrypted chat without sending the chat's row again.
#[test]
fn leaving_the_queue_confirms_an_emoji_or_theme_of_an_encrypted_chat_and_shows_it() {
    let mut f = Fixture::new();
    let looks = |f: &Fixture| {
        let themes = lock(&f.shared.themes);
        (themes.emoji.get(&SECRET).cloned(), themes.theme_id(SECRET), themes.bubble(SECRET))
    };
    // A theme whose color was seen, one whose was not, and the chat's old color.
    lock(&f.shared.themes).choices.insert(SEEN_THEME, 0xFF11_2233_u32 as i32);
    let old = lock(&f.shared.status).appearance;
    for (outcome, state) in [(ChatOutcome::Rejected, "failed"), (ChatOutcome::Unanswered, "unknown"), (ChatOutcome::Answered, "sent")] {
        f.store.apply_theme_choices(OWN, &[(SEEN_THEME, -1)]).unwrap();
        for action in [emoji("🌻"), Action::Theme(SEEN_THEME)] {
            let request = f.sent(SECRET, action);
            f.settle(outcome);
            assert_eq!(f.state(request), state);
            f.dispatch(100);
            assert_eq!(looks(&f), (None, 0, 0));
        }
    }
    assert_eq!(lock(&f.shared.status).appearance, old);
    for (action, shown) in [
        (emoji("🌻"), (Some("🌻".to_owned()), 0, 0)),
        (Action::Theme(SEEN_THEME), (Some("🌻".to_owned()), SEEN_THEME, 0xFF11_2233_u32 as i32)),
        (Action::Theme(DEFAULT_THEME.0), (Some("🌻".to_owned()), DEFAULT_THEME.0, 0)),
    ] {
        let request = f.sent(SECRET, action);
        f.settle(ChatOutcome::Dequeued);
        assert_eq!((f.state(request), looks(&f)), ("done", shown));
    }
    assert_eq!(lock(&f.shared.status).appearance, old + 3);
    assert_eq!(f.store.stored_themes(OWN).unwrap(), []);
    // Nothing else is done by that alone.
    for (chat, action) in [(GROUP, emoji("🌻")), (GROUP, Action::Theme(SEEN_THEME)), (SECRET, Action::Rename("New".to_owned().into()))] {
        let request = f.sent(chat, action);
        f.settle(ChatOutcome::Dequeued);
        assert_eq!(f.state(request), "sent");
        f.dispatch(100);
        assert_eq!(f.state(request), "unknown");
    }
    // A later row is newer.
    lock(&f.shared.themes).update(&[row(SECRET, Some(Some("🌵")), Some(SEEN_THEME), None)]);
    assert_eq!((looks(&f).0.as_deref(), looks(&f).1), (Some("🌵"), SEEN_THEME));
}

#[test]
fn a_group_photo_is_for_a_group_the_account_is_in() {
    let mut f = Fixture::new();
    let photo = |f: &Fixture, chat: i64, bytes| f.shared.queue_photo(&chat.to_string(), bytes);
    for chat in [DIRECT, 999] {
        assert_eq!(photo(&f, chat, jpeg()), None);
    }
    let big = {
        let mut bytes = vec![0; messenger_protocol::web_session::upload::MAX_UPLOAD_BYTES + 1];
        bytes[..3].copy_from_slice(&[0xFF, 0xD8, 0xFF]);
        Zeroizing::new(bytes)
    };
    for bytes in [Zeroizing::new(Vec::new()), Zeroizing::new(b"not a jpeg".to_vec()), big] {
        assert_eq!(photo(&f, GROUP, bytes), None);
    }
    f.shared.set_sending_allowed(false);
    assert_eq!(photo(&f, GROUP, jpeg()), None);
    f.shared.set_sending_allowed(true);
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove {
                thread_id: GROUP.to_string(),
                contact_id: OWN.into(),
            }],
        )
        .unwrap();
    assert_eq!(photo(&f, GROUP, jpeg()), None);
    f.dispatch(0);
    assert!(f.gateway.uploads.is_empty() && f.gateway.sent.is_empty());
}

/// A queued photo whose upload has started.
fn uploading(f: &mut Fixture) -> u64 {
    f.gateway.uploads.clear();
    f.gateway.sent.clear();
    let request = f.shared.queue_photo(&GROUP.to_string(), jpeg()).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "queued");
    assert_eq!(f.gateway.uploads.len(), 1);
    assert_eq!(f.gateway.uploads[0].0, GROUP);
    assert_eq!(f.gateway.uploads[0].1, *jpeg());
    assert!(f.gateway.sent.is_empty(), "no task before the upload ends");
    request
}

fn uploaded(f: &Fixture, image: Option<i64>) {
    let _ = f.gateway.uploads[0].2.send(image);
}

#[test]
fn a_photo_uploads_once_then_sends_one_task() {
    let mut f = Fixture::new();
    let request = uploading(&mut f);
    f.dispatch(1);
    assert_eq!(f.queue(GROUP, emoji("🌻")), None, "one at a time");
    uploaded(&f, Some(555));
    f.dispatch(2);
    f.dispatch(3);
    assert_eq!(f.gateway.sent, ["photo 42 555"]);
    assert_eq!((f.state(request), f.gateway.uploads.len()), ("sent", 1));
    f.answer(ChatOutcome::Unanswered);
    f.dispatch(100);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("unknown", 1));
}

#[test]
fn a_failed_or_late_upload_changes_nothing() {
    let mut f = Fixture::new();
    for result in [None, Some(0)] {
        let request = uploading(&mut f);
        uploaded(&f, result);
        f.dispatch(1);
        assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 0));
    }
    let request = uploading(&mut f);
    f.gateway.uploads.clear();
    f.dispatch(1);
    assert_eq!(f.state(request), "failed", "the upload thread is gone");
    let request = uploading(&mut f);
    f.dispatch(100);
    uploaded(&f, Some(555));
    f.dispatch(101);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 0));
}

#[test]
fn what_changes_during_an_upload_stops_the_task() {
    // Sending switched off.
    let mut f = Fixture::new();
    let request = uploading(&mut f);
    f.shared.set_sending_allowed(false);
    uploaded(&f, Some(555));
    f.dispatch(1);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 0));
    f.shared.set_sending_allowed(true);
    // The chat stops being plain.
    let request = uploading(&mut f);
    f.gateway.encrypted = vec![GROUP];
    uploaded(&f, Some(555));
    f.dispatch(1);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 0));
    f.gateway.encrypted.clear();
    // Removed from the group.
    let request = uploading(&mut f);
    f.store
        .apply_participants(
            OWN,
            &[ParticipantChange::Remove {
                thread_id: GROUP.to_string(),
                contact_id: OWN.into(),
            }],
        )
        .unwrap();
    uploaded(&f, Some(555));
    f.dispatch(1);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 0));
    // Sign-out or another account ends the session.
    let mut f = Fixture::new();
    let request = uploading(&mut f);
    f.shared.finish_manage();
    uploaded(&f, Some(555));
    f.dispatch(1);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 0));
}

#[test]
fn a_stopped_or_switched_off_session_uploads_nothing() {
    use std::sync::atomic::AtomicUsize;
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let upload: Arc<plain::Upload> = Arc::new(move |_, file: plain::File| {
        assert_eq!((file.name.as_str(), file.mime.as_str()), (PHOTO_NAME, PHOTO_MIME));
        counted.fetch_add(1, Ordering::SeqCst);
        Some(555)
    });
    let session = Arc::new(Shared::new(true));
    let run = || {
        start_upload(Arc::clone(&session), Some(Arc::clone(&upload)))(GROUP, jpeg())
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
    };
    assert_eq!(run().unwrap(), Some(555));
    session.set_sending_allowed(false);
    assert!(run().is_err());
    session.set_sending_allowed(true);
    session.stop.store(true, Ordering::Release);
    assert!(run().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(start_upload(session, None)(GROUP, jpeg()).is_none());
}

#[test]
fn a_photo_needs_both_the_answer_and_a_new_picture_row() {
    let mut f = Fixture::new();
    let sent = |f: &mut Fixture| {
        let request = uploading(f);
        uploaded(f, Some(555));
        f.dispatch(1);
        assert_eq!(f.state(request), "sent");
        request
    };
    // A picture row alone could be anyone's change.
    let request = sent(&mut f);
    f.observe(&[image(GROUP, PICTURE), row(GROUP, None, None, Some(PICTURE))]);
    assert_eq!(f.state(request), "sent");
    f.answer(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "done");
    // An answer alone shows nothing, and other chats or empty links do not count.
    let request = sent(&mut f);
    f.answer(ChatOutcome::Confirmed);
    f.observe(&[image(DIRECT, PICTURE), image(GROUP, ""), row(GROUP, None, None, None)]);
    assert_eq!(f.state(request), "sent");
    f.dispatch(20);
    assert_eq!(f.state(request), "unknown");
    let request = sent(&mut f);
    f.answer(ChatOutcome::Confirmed);
    f.observe(&[row(GROUP, None, None, Some(PICTURE))]);
    assert_eq!(f.state(request), "done");
    // A refused task after a good upload is a failure.
    let request = sent(&mut f);
    f.observe(&[image(GROUP, PICTURE)]);
    f.answer(ChatOutcome::Rejected);
    assert_eq!(f.state(request), "failed");
}

#[test]
fn the_default_theme_is_always_offered_once_and_first() {
    assert_eq!(offered_themes(Vec::new()), [DEFAULT_THEME]);
    assert_eq!(
        offered_themes(vec![(5, -5), (DEFAULT_THEME.0, -9)]),
        [(DEFAULT_THEME.0, -9), (5, -5)]
    );
}

fn save(f: &mut Fixture, thread: i64, id: &str) {
    f.store
        .apply_batch(&InboxBatch {
            account: OWN.into(),
            expected_checkpoint: f.store.checkpoint().unwrap(),
            next_checkpoint: id.into(),
            messages: vec![InboxMessage {
                id: id.into(),
                thread_id: thread.to_string(),
                sender_id: "8".into(),
                body: "sample".into(),
                timestamp_ms: 5,
            }],
        })
        .unwrap();
}

fn pin(id: &str, pinned: bool) -> Action {
    Action::Pin {
        message: id.into(),
        pinned,
    }
}

fn pin_row(thread_key: i64, id: &str) -> Record {
    Record::MessagePinned(PinnedMessage {
        thread_key,
        message_id: id.into(),
        pinned_at: 9,
    })
}

fn listed(f: &Fixture, thread: i64, id: &str) -> bool {
    f.store
        .pin_state(OWN, &thread.to_string(), id)
        .unwrap()
        .1
}

#[test]
fn a_pin_is_for_a_saved_message_of_a_plain_chat_and_leaves_once() {
    let mut f = Fixture::new();
    save(&mut f, GROUP, "a");
    save(&mut f, SECRET, "s");
    assert!(f.queue(GROUP, pin("missing", true)).is_none());
    assert!(f.queue(SECRET, pin("s", true)).is_none());
    assert!(f.queue(DIRECT, pin("a", true)).is_none(), "another chat's message");
    assert!(f.queue(GROUP, pin("a", false)).is_none(), "nothing to unpin");
    for bad in ["", "a\n"] {
        assert!(f.queue(GROUP, pin(bad, true)).is_none());
    }
    assert!(f.queue(GROUP, pin(&"a".repeat(513), true)).is_none());
    f.shared.set_sending_allowed(false);
    assert!(f.queue(GROUP, pin("a", true)).is_none());
    f.shared.set_sending_allowed(true);

    let request = f.sent(GROUP, pin("a", true));
    f.dispatch(1);
    assert_eq!(f.gateway.sent, ["pin 42 a true"]);
    assert!(!listed(&f, GROUP, "a"), "nothing is kept on the request alone");
    f.dispatch(45);
    assert_eq!(f.state(request), "unknown");
    assert!(!listed(&f, GROUP, "a"));
    assert_eq!(f.gateway.sent.len(), 1, "nothing was retried");

    // Checked again as it leaves: the switch, the route and the message.
    let off = f.queue(GROUP, pin("a", true)).unwrap();
    f.shared.set_sending_allowed(false);
    f.dispatch(0);
    assert_eq!(f.state(off), "failed");
    f.shared.set_sending_allowed(true);
    let cut = f.queue(GROUP, pin("a", true)).unwrap();
    f.gateway.encrypted.push(GROUP);
    f.dispatch(0);
    assert_eq!(f.state(cut), "failed");
    f.gateway.encrypted.clear();
    let gone = f.queue(GROUP, pin("a", true)).unwrap();
    f.store.apply_unsend(OWN, "a", "8").unwrap();
    f.dispatch(0);
    assert_eq!(f.state(gone), "failed");
    assert_eq!(f.gateway.sent.len(), 1);
}

#[test]
fn a_confirmed_answer_keeps_the_pin_unless_the_rows_say_otherwise() {
    let mut f = Fixture::new();
    save(&mut f, GROUP, "a");

    let rejected = f.sent(GROUP, pin("a", true));
    f.settle(ChatOutcome::Rejected);
    assert_eq!(f.state(rejected), "failed");
    assert!(!listed(&f, GROUP, "a"));

    let silent = f.sent(GROUP, pin("a", true));
    f.settle(ChatOutcome::Unanswered);
    assert_eq!(f.state(silent), "unknown");
    assert!(!listed(&f, GROUP, "a"));

    let pinned = f.sent(GROUP, pin("a", true));
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.state(pinned), "done");
    assert!(listed(&f, GROUP, "a"));
    assert!(f.queue(GROUP, pin("a", true)).is_none(), "already pinned");

    let unpinned = f.sent(GROUP, pin("a", false));
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.state(unpinned), "done");
    assert!(!listed(&f, GROUP, "a"));

    // A row read after the task left wins over the answer.
    let contradicted = f.sent(GROUP, pin("a", true));
    f.observe(&[Record::PinsCleared { thread_key: GROUP }]);
    assert_eq!(f.state(contradicted), "sent");
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.state(contradicted), "done");
    assert!(!listed(&f, GROUP, "a"));
}

#[test]
fn only_pin_rows_for_that_message_confirm_a_pin_and_apply_in_order() {
    let mut f = Fixture::new();
    save(&mut f, GROUP, "a");
    let request = f.sent(GROUP, pin("a", true));
    f.observe(&[pin_row(GROUP, "b"), pin_row(DIRECT, "a")]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[Record::PinsCleared { thread_key: GROUP }, pin_row(GROUP, "a")]);
    assert_eq!(f.state(request), "done");

    let rows = [pin_row(GROUP, "a"), Record::PinsCleared { thread_key: GROUP }];
    assert_eq!(apply_pins(&mut f.store, OWN, &rows), Ok(0), "set, then cleared");
    assert!(!listed(&f, GROUP, "a"));
    let rows = [Record::PinsCleared { thread_key: GROUP }, pin_row(GROUP, "a")];
    assert_eq!(apply_pins(&mut f.store, OWN, &rows), Ok(1));
    assert!(listed(&f, GROUP, "a"));

    // An unpin is done once a clear leaves the message out.
    let request = f.sent(GROUP, pin("a", false));
    f.observe(&[Record::PinsCleared { thread_key: GROUP }, pin_row(GROUP, "a")]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[Record::PinsCleared { thread_key: GROUP }, pin_row(GROUP, "b")]);
    assert_eq!(f.state(request), "done");
}

/// The encrypted chats: a one-to-one with participant rows, and the group.
const SEALED_ONE: i64 = 44;

fn with_sealed_one() -> Fixture {
    let mut f = Fixture::new();
    f.store.upsert_threads(OWN, &[thread(SEALED_ONE, 15)]).unwrap();
    f.store
        .apply_participants(OWN, &[member(SEALED_ONE, 7), member(SEALED_ONE, 8)])
        .unwrap();
    f.gateway.encrypted = vec![SECRET, SEALED_ONE];
    f.store.apply_theme_choices(OWN, &[(SEEN_THEME, -1)]).unwrap();
    f
}

#[test]
fn an_encrypted_chat_offers_its_settings_and_archive_but_never_a_delete() {
    for chat in [SEALED_ONE, SECRET] {
        for (action, wire) in [
            (nick(8, "Sammy"), format!("nickname {chat} 8 Sammy sealed")),
            (emoji("🌻"), format!("emoji {chat} 🌻 sealed")),
            (Action::Theme(SEEN_THEME), format!("theme {chat} {SEEN_THEME} sealed")),
            (Action::Archive, format!("archive {chat} sealed")),
        ] {
            let mut f = with_sealed_one();
            // A successful answer alone ends none of them but the nickname.
            let request = f.sent(chat, action);
            f.dispatch(1);
            assert_eq!(f.gateway.sent, [wire]);
            f.answer(ChatOutcome::Unanswered);
            f.dispatch(100);
            assert_eq!((f.state(request), f.gateway.sent.len()), ("unknown", 1));
        }
        let mut f = with_sealed_one();
        for action in [Action::Delete, Action::Mute(-1), Action::ShareContact { contact: 8 }] {
            assert_eq!(f.queue(chat, action), None);
        }
        f.store
            .set_thread_folders(OWN, &[(chat.to_string(), ThreadFolder::Archived)])
            .unwrap();
        let request = f.sent(chat, Action::Unarchive);
        assert_eq!(f.gateway.sent, [format!("unarchive {chat} sealed")]);
        f.answer(ChatOutcome::Rejected);
        assert_eq!(f.state(request), "failed");
    }
    // Every setting an encrypted chat can be offered has a number in the one list.
    assert_eq!(SEALED_SETTINGS, [13, 14, 16, 19, 20]);
}

#[test]
fn a_contact_card_goes_once_into_a_plain_chat_behind_the_switch() {
    let mut f = with_sealed_one();
    let card = |contact| Action::ShareContact { contact };
    for (chat, contact) in [(GROUP, 7), (GROUP, 0), (SECRET, 9), (SEALED_ONE, 9)] {
        assert_eq!(f.queue(chat, card(contact)), None);
    }
    f.shared.set_sending_allowed(false);
    assert_eq!(f.queue(GROUP, card(9)), None);
    f.shared.set_sending_allowed(true);
    block_contact(&mut f, "8");
    assert_eq!(f.queue(DIRECT, card(9)), None, "toward a blocked person");
    let request = f.sent(GROUP, card(9));
    assert_eq!(f.gateway.sent, ["share 42 9"]);
    f.dispatch(1);
    f.answer(ChatOutcome::Unanswered);
    f.dispatch(100);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("unknown", 1));
    // The answer is all that settles it, and a connection that knows the chat is encrypted sends nothing.
    let request = f.sent(GROUP, card(9));
    f.answer(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "done");
    let request = f.queue(GROUP, card(9)).unwrap();
    f.gateway.encrypted.push(GROUP);
    f.dispatch(0);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 2));
}

#[test]
fn a_person_on_the_blocked_list_is_unblocked_once_and_only_by_the_servers_status() {
    let mut f = Fixture::new();
    f.store.apply_block_flags(OWN, &[("11".into(), true)]).unwrap();
    for nobody in [8, 7, 0, -1] {
        assert_eq!(f.shared.queue_unblock(nobody), None);
    }
    f.shared.set_sending_allowed(false);
    assert_eq!(f.shared.queue_unblock(11), None);
    f.shared.set_sending_allowed(true);
    // Nobody has a saved chat with them, and none is needed.
    let request = f.shared.queue_unblock(11).unwrap();
    f.dispatch(0);
    f.dispatch(1);
    assert_eq!(f.gateway.sent, ["block 11 false"]);
    for row in [status(11, 0, false), status(11, 1, true), status(12, 0, true)] {
        f.observe(&[row]);
        assert_eq!(f.state(request), "sent");
    }
    f.observe(&[status(11, 0, true)]);
    assert_eq!(f.state(request), "done");
    // Unlisted by the time it leaves, so nothing does.
    let request = f.shared.queue_unblock(11).unwrap();
    f.store.apply_block_flags(OWN, &[("11".into(), false)]).unwrap();
    f.dispatch(0);
    assert_eq!((f.state(request), f.gateway.sent.len()), ("failed", 1));
}

/// A chat known by its messages alone goes by its person's number, which can be another chat's.
#[test]
fn a_chat_without_a_row_takes_only_what_names_its_person() {
    let mut f = Fixture::new();
    let message = messenger_core::sqlite::inbox::InboxMessage {
        id: "7000000000000000001".into(),
        thread_id: "77".into(),
        sender_id: "77".into(),
        body: "synthetic".into(),
        timestamp_ms: 1,
    };
    crate::web_connector::persist(&mut f.store, OWN, &[], &[message], &mut 0).unwrap();
    let info = f.store.chat_info(OWN, "77").unwrap().unwrap();
    assert!(sealed_settings(&info).is_empty());
    for action in [Action::Block { block: true, contact: 77 }, Action::Restrict { restrict: true, contact: 77 }] {
        assert!(permitted(&info, OWN, &action));
    }
    for action in [Action::Archive, Action::MarkUnread, Action::Delete, Action::Mute(-1), Action::QuickEmoji("👍".into()), name("x")] {
        assert!(!permitted(&info, OWN, &action));
    }
}

#[test]
fn a_person_without_a_chat_is_blocked_once_and_only_by_the_servers_status() {
    let mut f = Fixture::new();
    let named = |id: &str| messenger_core::sqlite::inbox::ContactName { contact_id: id.into(), name: Some("Ada".into()) };
    f.store.upsert_contacts(OWN, &[named("11"), named(OWN)]).unwrap();
    for nobody in [7, 12, 0, -1] {
        assert_eq!(f.shared.queue_block(nobody), None, "the account, a stranger and no one");
    }
    let request = f.shared.queue_block(11).unwrap();
    f.dispatch(0);
    f.dispatch(1);
    assert_eq!(f.gateway.sent, ["block 11 true"]);
    for row in [status(11, 1, false), status(11, 0, true), status(12, 1, true)] {
        f.observe(&[row]);
        assert_eq!(f.state(request), "sent");
    }
    f.observe(&[status(11, 1, true)]);
    assert_eq!(f.state(request), "done");
    f.store.set_blocked(OWN, &[("11".into(), true)]).unwrap();
    assert_eq!(f.shared.queue_block(11), None, "already");
}
