#![cfg(feature = "sqlite")]
//! Polls of plain group chats in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    InboxMessage, InboxReader, InboxStore, PageRequest, ParticipantChange, PlainRemoval, Poll,
    PollChange, PollUpdate, ThreadMeta,
};
use rusqlite::Connection;
use std::{
    collections::HashSet,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const ME: &str = "900";
const SAM: &str = "8";
const KIM: &str = "9";
const CHAT: &str = "42";
const POLL: i64 = 7_000;
const CREATED: &str = "mid.created";
const VOTED: &str = "mid.voted";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-polls-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    /// A group with the account and Sam, who has a nickname there, and both event lines.
    fn group(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.path(), ME).unwrap();
        store.upsert_threads(ME, &[thread(2, false)]).unwrap();
        let add = |who: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: who.into() };
        store
            .apply_participants(
                ME,
                &[add(ME), add(SAM), ParticipantChange::Nickname {
                    thread_id: CHAT.into(),
                    contact_id: SAM.into(),
                    name: Some("Sammy".into()),
                }],
            )
            .unwrap();
        store.store_events(ME, &[line(CREATED, 10), line(VOTED, 20)]).unwrap();
        store
    }
    fn count(&self, table: &str) -> i64 {
        Connection::open(self.path())
            .unwrap()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
    fn rows(&self) -> [i64; 3] {
        ["inbox_polls", "inbox_poll_options", "inbox_poll_votes"].map(|table| self.count(table))
    }
    /// What the history page shows, by line ID.
    fn shown(&self) -> Vec<(String, Poll)> {
        let page = InboxReader::default()
            .conversation_page(&self.path(), ME, PageRequest::History(CHAT), None, 20)
            .unwrap();
        let mut polls: Vec<_> = page.polls.into_iter().collect();
        polls.sort_by(|a, b| a.0.cmp(&b.0));
        polls
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn thread(kind: i64, encrypted: bool) -> ThreadMeta {
    ThreadMeta {
        thread_id: CHAT.into(),
        name: Some("Synthetic".into()),
        kind,
        encrypted,
        last_activity_ms: 1,
        unread_count: None,
        has_messages: false,
    }
}

fn line(id: &str, at: u64) -> InboxMessage {
    InboxMessage {
        id: id.into(),
        thread_id: CHAT.into(),
        sender_id: SAM.into(),
        body: format!("synthetic line {id}"),
        timestamp_ms: at,
    }
}

fn row(change: PollChange) -> PollUpdate {
    PollUpdate { poll_id: POLL, thread_id: None, message_id: None, creation: None, at_ms: 0, change }
}

fn on(mut update: PollUpdate, message: &str, creation: bool, at: u64) -> PollUpdate {
    update.thread_id = Some(CHAT.into());
    update.message_id = Some(message.into());
    update.creation = Some(creation);
    update.at_ms = at;
    update
}

fn created() -> PollUpdate {
    on(row(PollChange::Seen), CREATED, true, 10)
}

fn option(id: i64, text: &str, sort: i64) -> PollUpdate {
    row(PollChange::Option { option_id: id, text: text.into(), sort_key: Some(sort) })
}

fn vote(option: i64, voter: &str, at: u64) -> PollUpdate {
    let mut update = row(PollChange::Vote { option_id: option, voter_id: voter.into(), removed: false });
    update.at_ms = at;
    update
}

fn unvote(option: i64, voter: &str, at: u64) -> PollUpdate {
    let mut update = row(PollChange::Vote { option_id: option, voter_id: voter.into(), removed: true });
    update.at_ms = at;
    update
}

fn card(message: &str, declared: bool) -> PollUpdate {
    let mut update = row(PollChange::Card {
        question: "Where to eat?".into(),
        options: vec![(1, "Ramen".into()), (2, "Tacos".into())],
        declared,
    });
    update.thread_id = Some(CHAT.into());
    update.message_id = Some(message.into());
    update
}

fn keep(store: &mut InboxStore, rows: &[PollUpdate]) -> usize {
    store.store_polls(ME, rows).unwrap()
}

fn full_poll() -> Vec<PollUpdate> {
    vec![
        created(),
        // Creation order is the sort key, not the ID or the arrival.
        option(1, "Ramen", 200),
        option(2, "Tacos", 100),
        vote(1, ME, 30),
        vote(1, SAM, 31),
        vote(2, KIM, 32),
        card(CREATED, true),
    ]
}

fn summary(polls: &[(String, Poll)]) -> Vec<(String, String, Vec<(i64, String, usize, bool, Vec<String>)>)> {
    polls
        .iter()
        .map(|(line, poll)| {
            (
                line.clone(),
                poll.question.clone(),
                poll.options
                    .iter()
                    .map(|o| (o.id, o.text.clone(), o.votes, o.mine, o.voters.clone()))
                    .collect(),
            )
        })
        .collect()
}

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|n| (*n).to_owned()).collect()
}

#[test]
fn any_arrival_order_and_any_repeat_shows_the_same_poll() {
    let expected = vec![(
        CREATED.to_owned(),
        "Where to eat?".to_owned(),
        vec![
            (2, "Tacos".to_owned(), 1, false, names(&["Someone"])),
            (1, "Ramen".to_owned(), 2, true, names(&["You", "Sammy"])),
        ],
    )];
    let rows = full_poll();
    // One batch in each rotation and reversed, and one call per row in each rotation.
    for start in 0..rows.len() {
        for reversed in [false, true] {
            let mut order = rows.clone();
            order.rotate_left(start);
            if reversed {
                order.reverse();
            }
            let db = Database::new();
            let mut store = db.group();
            assert!(keep(&mut store, &order) > 0);
            assert_eq!(summary(&db.shown()), expected, "batch {start} {reversed}");
            assert_eq!(keep(&mut store, &order), 0, "a repeat changes nothing");

            let db = Database::new();
            let mut store = db.group();
            // Twice over: an undeclared card or a row naming no chat may have to wait.
            for update in order.iter().chain(&order) {
                keep(&mut store, std::slice::from_ref(update));
            }
            assert_eq!(summary(&db.shown()), expected, "single {start} {reversed}");
        }
    }
}

#[test]
fn a_vote_taken_back_stays_back_until_it_is_cast_again() {
    let db = Database::new();
    let mut store = db.group();
    keep(&mut store, &full_poll());
    let mine = |store: &InboxStore| store.poll_selection(ME, CHAT, POLL).unwrap().unwrap().mine;
    assert_eq!(mine(&store), [1]);
    // A removal may carry the time of the vote it takes back.
    assert_eq!(keep(&mut store, &[unvote(1, ME, 30)]), 1);
    assert!(mine(&store).is_empty());
    assert_eq!(keep(&mut store, &[vote(1, ME, 30)]), 0);
    assert_eq!(keep(&mut store, &[vote(1, ME, 29)]), 0);
    assert!(mine(&store).is_empty());
    assert_eq!(keep(&mut store, &[vote(1, ME, 40)]), 1);
    assert_eq!(mine(&store), [1]);
    assert_eq!(keep(&mut store, &[unvote(1, ME, 35)]), 0, "an old removal");
    // A row without a time applies as it arrives.
    assert_eq!(keep(&mut store, &[unvote(1, ME, 0)]), 1);
    assert!(mine(&store).is_empty());
    // A removal that arrives before its vote holds.
    assert_eq!(keep(&mut store, &[unvote(2, ME, 50), vote(2, ME, 50)]), 0);
    assert!(mine(&store).is_empty());
    assert_eq!(db.shown()[0].1.options.iter().map(|o| o.votes).collect::<Vec<_>>(), [1, 1]);
}

#[test]
fn a_poll_moves_to_the_newest_line_about_it() {
    let seen = |message: &str, at: u64| on(row(PollChange::Seen), message, false, at);
    let db = Database::new();
    let mut store = db.group();
    // An undeclared card alone could be any list, so it makes no poll.
    assert_eq!(keep(&mut store, &[card(CREATED, false)]), 0);
    assert_eq!(db.rows(), [0, 0, 0]);
    keep(&mut store, &full_poll());
    assert_eq!(db.shown()[0].0, CREATED);
    let mut voted = vote(2, SAM, 20);
    (voted.message_id, voted.creation) = (Some(VOTED.into()), Some(false));
    keep(&mut store, &[voted]);
    let shown = db.shown();
    assert_eq!(shown.len(), 1, "it is on one line only");
    assert_eq!((shown[0].0.as_str(), shown[0].1.options[0].votes), (VOTED, 2));
    // An older row that arrives late does not take it back.
    keep(&mut store, &[card(CREATED, true), created()]);
    assert_eq!(db.shown()[0].0, VOTED);
    // A line that is not in the chat yet waits for its text.
    keep(&mut store, &[seen("mid.later", 40)]);
    assert_eq!(db.shown()[0].0, VOTED);
    store.store_events(ME, &[line("mid.later", 40)]).unwrap();
    assert_eq!(db.shown()[0].0, "mid.later");
    // When the newest line is removed, the poll is on the one before.
    store.remove_plain(ME, &[PlainRemoval::Message { thread: CHAT, id: "mid.later" }]).unwrap();
    assert_eq!(db.shown()[0].0, VOTED);

    // The line that created it may be too far back to be loaded.
    let db = Database::new();
    let mut store = db.group();
    keep(&mut store, &[seen(VOTED, 20), option(1, "Ramen", 1)]);
    assert_eq!(db.shown()[0].0, VOTED);
}

#[test]
fn a_poll_without_a_question_or_without_options() {
    let db = Database::new();
    let mut store = db.group();
    keep(&mut store, &[created()]);
    assert!(db.shown().is_empty(), "nothing to show yet, so the line stays");
    keep(&mut store, &[option(1, "Ramen", 1), option(2, "Tacos", 2)]);
    let shown = db.shown();
    assert_eq!((shown[0].1.question.as_str(), shown[0].1.options.len()), ("", 2));
}

#[test]
fn unusable_rows_are_dropped_and_the_rest_kept() {
    let db = Database::new();
    let mut store = db.group();
    let long = "x".repeat(3_000);
    let mut nameless = option(3, "No poll", 3);
    nameless.poll_id = 0;
    let mut elsewhere = vote(1, SAM, 5);
    elsewhere.thread_id = Some("77".into());
    keep(
        &mut store,
        &[created(), nameless, option(0, "No option", 0), option(4, &long, 4), option(5, "a\u{1}b", 5),
            option(6, "  ", 6), option(1, "Ramen", 1), vote(0, SAM, 1), vote(1, "bad\n", 1), elsewhere],
    );
    assert_eq!(db.rows(), [1, 1, 0]);
    assert!(store.store_polls("other", &[]).is_err());
    assert!(store.store_polls(ME, &vec![created(); 5_001]).is_err());
}

#[test]
fn removal_takes_the_poll_and_a_replay_does_not_bring_it_back() {
    // Removing the announcing line, or its sender taking it back.
    for unsent in [false, true] {
        let db = Database::new();
        let mut store = db.group();
        keep(&mut store, &full_poll());
        if unsent {
            store.withdraw_plain(ME, &[(CHAT.into(), CREATED.into())]).unwrap();
        } else {
            store.remove_plain(ME, &[PlainRemoval::Message { thread: CHAT, id: CREATED }]).unwrap();
        }
        assert_eq!(db.rows(), [0, 0, 0], "unsent {unsent}");
        keep(&mut store, &full_poll());
        assert!(db.shown().is_empty());
        assert_eq!(db.count("inbox_polls"), 0);
    }
    // Removing another line leaves it.
    let db = Database::new();
    let mut store = db.group();
    keep(&mut store, &full_poll());
    store.remove_plain(ME, &[PlainRemoval::Message { thread: CHAT, id: VOTED }]).unwrap();
    assert_eq!(db.rows(), [1, 2, 3]);
    // Deleting the chat, with a row no poll has claimed.
    let mut stray = option(1, "Stray", 1);
    stray.poll_id = 9_999;
    keep(&mut store, &[stray]);
    store.remove_plain(ME, &[PlainRemoval::Thread { thread: CHAT }]).unwrap();
    assert_eq!(db.rows(), [0, 0, 0]);
    assert_eq!(keep(&mut store, &full_poll()), 0);
    assert_eq!(db.rows(), [0, 0, 0], "a cleared chat stays cleared");
}

#[test]
fn an_encrypted_chat_keeps_no_poll() {
    let db = Database::new();
    let mut store = InboxStore::open(&db.path(), ME).unwrap();
    store.upsert_threads(ME, &[thread(16, true)]).unwrap();
    assert_eq!(keep(&mut store, &full_poll()), 0);
    assert_eq!(db.rows(), [0, 0, 0]);
}

#[test]
fn an_existing_inbox_gains_the_tables_and_keeps_its_rows() {
    let db = Database::new();
    drop(db.group());
    Connection::open(db.path())
        .unwrap()
        .execute_batch("DROP TABLE inbox_polls; DROP TABLE inbox_poll_options; DROP TABLE inbox_poll_votes; DROP TABLE inbox_poll_lines;")
        .unwrap();
    // A reader of the older inbox shows the plain lines.
    let page = InboxReader::default()
        .conversation_page(&db.path(), ME, PageRequest::History(CHAT), None, 20)
        .unwrap();
    assert_eq!((page.page.received.messages.len(), page.polls.len()), (2, 0));
    let mut store = InboxStore::open(&db.path(), ME).unwrap();
    assert_eq!(db.count("inbox_events"), 2);
    assert_eq!(db.rows(), [0, 0, 0]);
    keep(&mut store, &full_poll());
    assert_eq!(db.shown().len(), 1);
    drop(store);
    drop(InboxStore::open(&db.path(), ME).unwrap());
    assert_eq!(db.rows(), [1, 2, 3]);
}

#[test]
fn a_new_poll_is_told_apart_from_an_old_or_different_one() {
    let db = Database::new();
    let mut store = db.group();
    let options = names(&["Tacos", "Ramen"]);
    let none = HashSet::new();
    let found = |store: &InboxStore, before: &HashSet<i64>, question: &str, options: &[String]| {
        store.poll_created(CHAT, before, question, options).unwrap()
    };
    // Rows of a poll that was not announced as new, such as a vote on an old one.
    keep(&mut store, &[on(row(PollChange::Seen), VOTED, false, 20), option(1, "Ramen", 1), option(2, "Tacos", 2)]);
    assert!(!found(&store, &none, "Where to eat?", &options));
    keep(&mut store, &[created()]);
    // No question was carried, so the options decide.
    assert!(found(&store, &none, "Where to eat?", &options));
    assert!(!found(&store, &none, "Where to eat?", &names(&["Ramen", "Sushi"])));
    assert!(!found(&store, &none, "Where to eat?", &names(&["Ramen", "Tacos", "Sushi"])));
    keep(&mut store, &[card(CREATED, true)]);
    assert!(found(&store, &none, "Where to eat?", &names(&["Other", "Options"])));
    assert!(!found(&store, &none, "Where to drink?", &options));
    let before = store.poll_ids(CHAT).unwrap();
    assert_eq!(before, HashSet::from([POLL]));
    assert!(!found(&store, &before, "Where to eat?", &options), "it was there before the request");
    assert!(store.poll_selection(ME, "77", POLL).unwrap().is_none(), "another chat's poll");
    assert!(store.poll_selection("other", CHAT, POLL).is_err());
}
