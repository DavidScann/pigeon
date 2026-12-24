use super::*;
use crate::sqlite::inbox::{
    ContactName, InboxChange, InboxMessage, InboxStore, MessageTimer, ParticipantChange, Readable, StoredPoll, ThreadMeta,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
const ME: &str = "7";
const ADA: &str = "8";
const BEN: &str = "9";
const GROUP: &str = "600";

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("inbox-votes-{}-{}", std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.0.join("db"), ME).unwrap();
        store.upsert_threads(ME, &[ThreadMeta { thread_id: GROUP.into(), name: None, kind: 16, encrypted: true,
            last_activity_ms: 10, unread_count: None, has_messages: false }]).unwrap();
        store.upsert_contacts(ME, &[ContactName { contact_id: ADA.into(), name: Some("Ada".into()) }]).unwrap();
        store.apply_participants(ME, &[ME, ADA, BEN].map(|id| ParticipantChange::Add {
            thread_id: GROUP.into(), contact_id: id.into() })).unwrap();
        store
    }

    fn rows(&self) -> [i64; 3] {
        let raw = Connection::open(self.0.join("db")).unwrap();
        ["inbox_sealed_polls", "inbox_sealed_votes", "inbox_held_votes"]
            .map(|table| raw.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap())
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn message(id: &str) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: GROUP.into(), sender_id: ADA.into(), body: String::new(), timestamp_ms: 5 }
}

/// A poll of Ada's with three options, saved as one that arrived.
fn poll(store: &mut InboxStore, id: &str) {
    store.insert_attachment(ME, &message(id), MessageKind::Poll).unwrap();
    let words = StoredPoll { question: "Which day?".into(), options: ["Friday", "Saturday", "Sunday"].map(Into::into).into() };
    assert!(store.store_readable(ME, GROUP, id, ADA, Readable::Poll(&words)).unwrap());
}

fn held(poll: &str, vote: &str, voter: &str) -> HeldVote {
    HeldVote { thread_id: GROUP.into(), poll_id: poll.into(), vote_id: vote.into(), voter_id: voter.into(),
        payload: vec![1, 2, 3], iv: [4; 12] }
}

/// Each option's count, whether the account chose it, and the names.
fn shown(store: &InboxStore, id: &str) -> Vec<(usize, bool, Vec<String>)> {
    store.message_detail(id).unwrap().poll_votes.unwrap().options.into_iter()
        .map(|option| (option.votes, option.mine, option.voters)).collect()
}

#[test]
fn only_a_poll_whose_key_was_kept_counts_votes() {
    let dir = Dir::new();
    let mut store = dir.store();
    assert!(store.sealed_poll(ME, GROUP, "poll").unwrap() == SealedPoll::Absent);
    poll(&mut store, "poll");
    // As a poll saved before this: words, no key, nothing counted.
    assert!(store.sealed_poll(ME, GROUP, "poll").unwrap() == SealedPoll::Refused);
    assert!(!store.store_sealed_vote(ME, GROUP, "poll", BEN, 10, &[0]).unwrap());
    assert!(store.message_detail("poll").unwrap().poll_votes.is_none());
    assert!(!store.keep_sealed_poll(ME, "601", "poll").unwrap());
    assert!(store.keep_sealed_poll(ME, GROUP, "poll").unwrap());
    assert!(!store.keep_sealed_poll(ME, GROUP, "poll").unwrap());
    assert!(store.sealed_poll(ME, GROUP, "poll").unwrap() == SealedPoll::Open { author: ADA.into() });
    assert!(store.sealed_poll(ME, "601", "poll").unwrap() == SealedPoll::Refused);
    let counted = store.message_detail("poll").unwrap().poll_votes.unwrap();
    assert_eq!((counted.id, counted.question.as_str(), counted.options.len()), (1, "Which day?", 3));
    assert_eq!((counted.options[2].id, counted.options[2].text.as_str(), counted.options[2].votes), (3, "Sunday", 0));
    // A message that is not a poll has no key to keep.
    store.insert_attachment(ME, &message("photo"), MessageKind::Image).unwrap();
    assert!(!store.keep_sealed_poll(ME, GROUP, "photo").unwrap());
    assert!(store.sealed_poll(ME, GROUP, "photo").unwrap() == SealedPoll::Refused);
}

#[test]
fn a_voters_newer_choice_replaces_the_older_and_an_empty_one_takes_it_back() {
    let dir = Dir::new();
    let mut store = dir.store();
    poll(&mut store, "poll");
    store.keep_sealed_poll(ME, GROUP, "poll").unwrap();
    assert!(store.store_sealed_vote(ME, GROUP, "poll", ADA, 100, &[2, 0, 0]).unwrap());
    assert!(store.store_sealed_vote(ME, GROUP, "poll", ME, 100, &[0]).unwrap());
    assert!(store.store_sealed_vote(ME, GROUP, "poll", BEN, 100, &[0]).unwrap());
    assert_eq!(shown(&store, "poll"), [
        (3, true, vec!["You".into(), "Ada".into(), "Someone".into()]), (0, false, vec![]),
        (1, false, vec!["Ada".into()])]);
    // Older and equally old are ignored, whatever they say.
    assert!(!store.store_sealed_vote(ME, GROUP, "poll", ADA, 99, &[1]).unwrap());
    assert!(!store.store_sealed_vote(ME, GROUP, "poll", ADA, 100, &[1]).unwrap());
    assert!(store.store_sealed_vote(ME, GROUP, "poll", ADA, 101, &[1]).unwrap());
    assert!(!store.store_sealed_vote(ME, GROUP, "poll", ADA, 102, &[1]).unwrap());
    assert_eq!(shown(&store, "poll")[1], (1, false, vec!["Ada".into()]));
    // Taken back, and no older one brings it back.
    assert!(store.store_sealed_vote(ME, GROUP, "poll", ADA, 200, &[]).unwrap());
    assert!(!store.store_sealed_vote(ME, GROUP, "poll", ADA, 150, &[1]).unwrap());
    assert_eq!(shown(&store, "poll")[1].0, 0);
    // Out of range or without a time: nothing.
    assert!(!store.store_sealed_vote(ME, GROUP, "poll", BEN, 300, &[32]).unwrap());
    assert!(!store.store_sealed_vote(ME, GROUP, "poll", BEN, 0, &[1]).unwrap());
    assert_eq!(shown(&store, "poll")[0].0, 2);
    // It all survives a restart.
    drop(store);
    assert_eq!(shown(&dir.store(), "poll")[0].0, 2);
}

#[test]
fn a_vote_waits_for_its_poll_within_bounds() {
    let dir = Dir::new();
    let mut store = dir.store();
    store.hold_vote(ME, &held("poll", "v1", BEN)).unwrap();
    store.hold_vote(ME, &held("poll", "v1", BEN)).unwrap();
    store.hold_vote(ME, &held("poll", "v2", ADA)).unwrap();
    store.hold_vote(ME, &held("other", "v3", ADA)).unwrap();
    assert!(store.take_held_votes(ME, "601", "poll").unwrap().is_empty());
    let taken = store.take_held_votes(ME, GROUP, "poll").unwrap();
    assert_eq!(taken.iter().map(|vote| vote.vote_id.as_str()).collect::<Vec<_>>(), ["v1", "v2"]);
    assert!(taken[0] == held("poll", "v1", BEN));
    assert!(store.take_held_votes(ME, GROUP, "poll").unwrap().is_empty());
    for n in 0..MAX_HELD_PER_VOTER + 3 {
        store.hold_vote(ME, &held("poll", &format!("w{n}"), BEN)).unwrap();
    }
    let kept = store.take_held_votes(ME, GROUP, "poll").unwrap();
    assert_eq!((kept.len() as i64, kept[0].vote_id.as_str()), (MAX_HELD_PER_VOTER, "w3"));
    for n in 0..MAX_HELD_VOTES + 5 {
        store.hold_vote(ME, &held(&format!("p{n}"), &format!("x{n}"), BEN)).unwrap();
    }
    assert_eq!(dir.rows()[2], MAX_HELD_VOTES);
    assert!(store.take_held_votes(ME, GROUP, "p0").unwrap().is_empty());
}

#[test]
fn whatever_removes_the_poll_removes_its_votes() {
    type Remove = fn(&mut InboxStore);
    let ways: [(&str, Remove); 4] = [
        ("for me", |store| assert!(store.remove_local(ME, GROUP, "poll").unwrap())),
        ("unsent", |store| {
            store.apply_changes(ME, &[InboxChange::Unsend { message_id: "poll".into(), sender_id: ADA.into() }]).unwrap();
        }),
        ("disappeared", |store| {
            let timer = MessageTimer { message_id: "poll".into(), sender_id: ADA.into(), deadline_ms: Some(1_000),
                read_window_ms: None };
            let change = InboxChange::Attachment { message: message("poll"), kind: MessageKind::Poll };
            store.apply_changes_expiring(ME, &[change], &[timer], 500).unwrap();
            store.sweep_expired(ME, 2_000).unwrap();
        }),
        ("chat deleted", |store| assert!(store.delete_sealed_thread(ME, GROUP).unwrap().is_some())),
    ];
    for (name, remove) in ways {
        let dir = Dir::new();
        let mut store = dir.store();
        poll(&mut store, "poll");
        store.keep_sealed_poll(ME, GROUP, "poll").unwrap();
        store.store_sealed_vote(ME, GROUP, "poll", BEN, 10, &[0]).unwrap();
        // A second copy that was still waiting.
        store.hold_vote(ME, &held("poll", "late", ADA)).unwrap();
        assert_eq!(dir.rows(), [1, 1, 1], "{name}");
        remove(&mut store);
        assert_eq!(dir.rows(), [0, 0, 0], "{name}");
        // A vote for it that comes afterwards does not wait.
        let after = store.sealed_poll(ME, GROUP, "poll").unwrap();
        assert!(after == SealedPoll::Refused, "{name}");
    }
    // Votes waiting for a poll that never came go with their chat.
    let dir = Dir::new();
    let mut store = dir.store();
    store.hold_vote(ME, &held("never", "v", BEN)).unwrap();
    store.insert_attachment(ME, &message("photo"), MessageKind::Image).unwrap();
    store.delete_sealed_thread(ME, GROUP).unwrap();
    assert_eq!(dir.rows(), [0, 0, 0]);
}
