use super::*;
use crate::sqlite::inbox::{
    InboxBatch, InboxChange, InboxMessage, InboxReader, MessageKind, MessageTimer, PlainEdit, PlainRemoval,
    ThreadMeta,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
const ME: &str = "7";
const PEER: &str = "8";
/// One encrypted and one plain chat.
const SEALED: &str = "6";
const PLAIN: &str = "4";
const TABLES: [&str; 4] = ["inbox_places", "inbox_poll_texts", "inbox_earlier_texts", "inbox_shared_contacts"];

struct Dir(PathBuf);

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "inbox-readable-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn db(&self) -> PathBuf {
        self.0.join("db")
    }

    fn store(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.db(), ME).unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 10,
            unread_count: None,
            has_messages: false,
        };
        store.upsert_threads(ME, &[meta(SEALED, 15, true), meta(PLAIN, 1, false)]).unwrap();
        store
    }

    fn raw(&self) -> Connection {
        Connection::open(self.db()).unwrap()
    }

    fn rows(&self, table: &str) -> i64 {
        self.raw().query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    }

    fn all_rows(&self) -> [i64; 4] {
        TABLES.map(|table| self.rows(table))
    }

    fn earlier(&self, thread: &str, id: &str) -> Vec<String> {
        InboxReader::default()
            .earlier_texts(&self.db(), ME, thread, id)
            .unwrap()
            .into_iter()
            .map(|text| text.body)
            .collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn message(id: &str, thread: &str, body: &str) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: PEER.into(), body: body.into(), timestamp_ms: 5 }
}

fn save(store: &mut InboxStore, message: InboxMessage) {
    let batch = InboxBatch {
        account: ME.into(),
        expected_checkpoint: store.checkpoint().unwrap(),
        next_checkpoint: format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        messages: vec![message],
    };
    store.apply_batch(&batch).unwrap();
}

fn attach(store: &mut InboxStore, id: &str, thread: &str, kind: MessageKind) {
    store.insert_attachment(ME, &message(id, thread, ""), kind).unwrap();
}

fn place() -> StoredPlace {
    StoredPlace {
        latitude_e7: 515_000_000,
        longitude_e7: -1_250_000,
        name: "Sample park".into(),
        address: "1 Sample Road".into(),
        live: false,
    }
}

fn poll() -> StoredPoll {
    StoredPoll { question: "Which day?".into(), options: vec!["Friday".into(), "Sunday".into()] }
}

fn card() -> StoredContact {
    StoredContact { name: "Sample Person".into(), details: vec![(false, "+1 555 010 0199".into()), (true, "a@example.org".into())] }
}

/// A contact card, a location, a poll and a twice edited message in `thread`, each with its saved content.
fn filled(store: &mut InboxStore, thread: &str) -> [&'static str; 4] {
    attach(store, "who", thread, MessageKind::Contact);
    assert!(store.store_readable(ME, thread, "who", PEER, Readable::Contact(&card())).unwrap());
    attach(store, "where", thread, MessageKind::Location);
    attach(store, "vote", thread, MessageKind::Poll);
    save(store, message("said", thread, "first"));
    assert!(store.store_readable(ME, thread, "where", PEER, Readable::Place(&place())).unwrap());
    assert!(store.store_readable(ME, thread, "vote", PEER, Readable::Poll(&poll())).unwrap());
    edit(store, "said", "second", 100);
    edit(store, "said", "third", 200);
    ["where", "vote", "said", "who"]
}

fn edit(store: &mut InboxStore, id: &str, text: &str, at: u64) {
    store.apply_edit(ME, id, PEER, text, at).unwrap();
}

fn lines(dir: &Dir, id: &str, kind: MessageKind) -> Option<&'static str> {
    line(&dir.raw(), id, kind).unwrap()
}

#[test]
fn saved_content_is_read_back_with_the_message() {
    let dir = Dir::new();
    let mut store = dir.store();
    filled(&mut store, SEALED);
    let detail = |id| store.message_detail(id).unwrap();
    assert_eq!(detail("where").place, Some(place()));
    assert_eq!(detail("vote").poll_text, Some(poll()));
    assert_eq!((detail("said").earlier, detail("said").edited), (2, true));
    assert_eq!(dir.earlier(SEALED, "said"), ["first", "second"]);
    assert_eq!(
        InboxReader::default().earlier_texts(&dir.db(), ME, SEALED, "said").unwrap()[1].replaced_ms,
        200
    );
    // Only through the chat the message is in.
    assert!(dir.earlier(PLAIN, "said").is_empty());
    // The line for each no longer sends anyone elsewhere.
    assert_eq!(lines(&dir, "where", MessageKind::Location), Some("Shared a location."));
    assert_eq!(lines(&dir, "vote", MessageKind::Poll), Some("Created a poll."));
    assert_eq!(lines(&dir, "said", MessageKind::Poll), None);
    let ids = ["where".to_owned(), "vote".to_owned(), "said".to_owned()];
    let page = InboxReader::default().message_details(&dir.db(), ME, &ids).unwrap();
    assert_eq!(page["where"].place, Some(place()));
    assert_eq!(page["vote"].poll_text, Some(poll()));
    assert_eq!(page["said"].earlier, 2);
}

#[test]
fn a_contact_card_is_read_back_and_bounded() {
    let dir = Dir::new();
    let mut store = dir.store();
    attach(&mut store, "who", SEALED, MessageKind::Contact);
    assert_eq!(lines(&dir, "who", MessageKind::Contact), None);
    let put = |store: &mut InboxStore, card: &StoredContact| {
        store.store_readable(ME, SEALED, "who", PEER, Readable::Contact(card)).unwrap()
    };
    let detail = (false, "5550100".to_owned());
    for bad in [
        StoredContact { details: vec![], ..card() },
        StoredContact { details: vec![detail.clone(); MAX_CONTACT_DETAILS + 1], ..card() },
        StoredContact { details: vec![(true, String::new())], ..card() },
        StoredContact { details: vec![(true, "a".repeat(2_000))], ..card() },
        StoredContact { name: "a".repeat(2_000), ..card() },
    ] {
        assert!(!put(&mut store, &bad), "{}", bad.details.len());
    }
    assert!(put(&mut store, &card()));
    assert_eq!(store.message_detail("who").unwrap().contact, Some(card()));
    assert_eq!(lines(&dir, "who", MessageKind::Contact), Some("Shared contact details."));
    let page = InboxReader::default().message_details(&dir.db(), ME, &["who".to_owned()]).unwrap();
    assert_eq!(page["who"].contact, Some(card()));
    // A damaged row shows the line it always did, and never more than the bound.
    dir.raw().execute("UPDATE inbox_shared_contacts SET details='[]'", []).unwrap();
    assert_eq!(store.message_detail("who").unwrap().contact, None);
}

#[test]
fn an_inbox_from_before_contact_cards_gains_them() {
    let dir = Dir::new();
    let mut store = dir.store();
    attach(&mut store, "where", SEALED, MessageKind::Location);
    assert!(store.store_readable(ME, SEALED, "where", PEER, Readable::Place(&place())).unwrap());
    drop(store);
    dir.raw().execute_batch("DROP TRIGGER inbox_contact_deleted; DROP TRIGGER inbox_contact_unsent_added;
        DROP TRIGGER inbox_contact_unsent_set; DROP TABLE inbox_shared_contacts").unwrap();
    let store = InboxStore::open(&dir.db(), ME).unwrap();
    assert_eq!(dir.all_rows(), [1, 0, 0, 0]);
    assert_eq!(store.message_detail("where").unwrap().place, Some(place()));
}

#[test]
fn the_chat_list_line_says_whether_the_content_is_shown() {
    let dir = Dir::new();
    let mut store = dir.store();
    attach(&mut store, "vote", SEALED, MessageKind::Poll);
    let shown = || {
        let page = InboxReader::default().thread_summaries_page(&dir.db(), ME, None, 10).unwrap();
        let chat = page.rows.iter().find(|row| row.thread.thread_id == SEALED).unwrap();
        chat.latest.as_ref().unwrap().shown
    };
    assert!(!shown());
    assert!(store.store_readable(ME, SEALED, "vote", PEER, Readable::Poll(&poll())).unwrap());
    assert!(shown());
}

#[test]
fn only_a_live_message_of_that_chat_takes_content_and_the_first_save_wins() {
    let dir = Dir::new();
    let mut store = dir.store();
    attach(&mut store, "where", SEALED, MessageKind::Location);
    let put = |store: &mut InboxStore, thread, id| {
        store.store_readable(ME, thread, id, PEER, Readable::Place(&place())).unwrap()
    };
    assert!(!put(&mut store, PLAIN, "where"));
    assert!(!put(&mut store, SEALED, "not-saved"));
    // Not another sender's message, nor a message of another kind: a live location, a poll or text.
    assert!(!store.store_readable(ME, SEALED, "where", ME, Readable::Place(&place())).unwrap());
    let live = StoredPlace { live: true, ..place() };
    assert!(!store.store_readable(ME, SEALED, "where", PEER, Readable::Place(&live)).unwrap());
    assert!(!store.store_readable(ME, SEALED, "where", PEER, Readable::Poll(&poll())).unwrap());
    save(&mut store, message("words", SEALED, "sample"));
    assert!(!put(&mut store, SEALED, "words"));
    for bad in [
        StoredPlace { latitude_e7: 900_000_001, ..place() },
        StoredPlace { longitude_e7: i32::MIN, ..place() },
        StoredPlace { name: "a".repeat(MAX_LINE_BYTES + 1), ..place() },
    ] {
        assert!(!store.store_readable(ME, SEALED, "where", PEER, Readable::Place(&bad)).unwrap());
    }
    for bad in [
        StoredPoll { question: String::new(), ..poll() },
        StoredPoll { options: Vec::new(), ..poll() },
        StoredPoll { options: vec!["x".into(); MAX_OPTIONS + 1], ..poll() },
        StoredPoll { options: vec![String::new()], ..poll() },
    ] {
        assert!(!store.store_readable(ME, SEALED, "where", PEER, Readable::Poll(&bad)).unwrap());
    }
    assert!(store.store_readable("8", SEALED, "where", PEER, Readable::Place(&place())).is_err());
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
    assert!(put(&mut store, SEALED, "where"));
    let moved = StoredPlace { latitude_e7: 1, ..place() };
    assert!(!store.store_readable(ME, SEALED, "where", PEER, Readable::Place(&moved)).unwrap());
    assert_eq!(store.message_detail("where").unwrap().place, Some(place()));
}

#[test]
fn each_message_keeps_its_ten_newest_earlier_texts() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, message("said", SEALED, "0"));
    save(&mut store, message("other", SEALED, "kept"));
    edit(&mut store, "other", "new", 1);
    for n in 1..=14 {
        edit(&mut store, "said", &n.to_string(), n);
    }
    // The same edit again, or one that is older, keeps nothing.
    edit(&mut store, "said", "14", 14);
    edit(&mut store, "said", "stale", 3);
    let expected: Vec<String> = (4..14).map(|n| n.to_string()).collect();
    assert_eq!(dir.earlier(SEALED, "said"), expected);
    assert_eq!(dir.earlier(SEALED, "other"), ["kept"]);
    assert_eq!(store.message_detail("said").unwrap().earlier, 10);
}

#[test]
fn a_plain_edit_keeps_the_text_with_no_time_and_a_replay_keeps_nothing() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, message("said", PLAIN, "first"));
    let update = |version, text| PlainEdit { message_id: "said", original: None, version, text };
    store.apply_plain_edits(ME, &[update(1, "second")]).unwrap();
    store.apply_plain_edits(ME, &[update(1, "second")]).unwrap();
    // A later revision with the same words adds no version.
    store.apply_plain_edits(ME, &[update(2, "second")]).unwrap();
    let kept = InboxReader::default().earlier_texts(&dir.db(), ME, PLAIN, "said").unwrap();
    assert_eq!(kept, [EarlierText { body: "first".into(), replaced_ms: 0 }]);
}

#[test]
fn a_message_edited_before_it_was_saved_has_no_invented_version() {
    let dir = Dir::new();
    let mut store = dir.store();
    // The edit waits for its original, which arrives with the old text.
    edit(&mut store, "said", "as edited", 100);
    save(&mut store, message("said", SEALED, "as first sent"));
    assert!(dir.earlier(SEALED, "said").len() <= 1);
    for text in dir.earlier(SEALED, "said") {
        assert_eq!(text, "as first sent");
    }
}

#[test]
fn unsending_removes_all_of_it() {
    let dir = Dir::new();
    let mut store = dir.store();
    for id in filled(&mut store, SEALED) {
        store.apply_unsend(ME, id, PEER).unwrap();
    }
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
    assert!(dir.earlier(SEALED, "said").is_empty());
    assert_eq!(store.message_detail("where").unwrap().place, None);
    // Nothing comes back, neither by a late save nor by a late edit.
    assert!(!store.store_readable(ME, SEALED, "where", PEER, Readable::Place(&place())).unwrap());
    edit(&mut store, "said", "fourth", 300);
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
}

#[test]
fn a_plain_withdrawal_removes_all_of_it() {
    let dir = Dir::new();
    let mut store = dir.store();
    let ids = filled(&mut store, PLAIN);
    let keys: Vec<(String, String)> = ids.iter().map(|id| (PLAIN.into(), (*id).into())).collect();
    assert_ne!(dir.all_rows(), [0, 0, 0, 0]);
    store.withdraw_plain(ME, &keys).unwrap();
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
}

#[test]
fn removing_a_message_or_a_plain_chat_removes_all_of_it() {
    for whole_chat in [false, true] {
        let dir = Dir::new();
        let mut store = dir.store();
        let ids = filled(&mut store, PLAIN);
        let items: Vec<_> = if whole_chat {
            vec![PlainRemoval::Thread { thread: PLAIN }]
        } else {
            ids.iter().map(|id| PlainRemoval::Message { thread: PLAIN, id }).collect()
        };
        store.remove_plain(ME, &items).unwrap();
        assert_eq!(dir.rows("inbox_messages"), 0, "whole chat: {whole_chat}");
        assert_eq!(dir.all_rows(), [0, 0, 0, 0], "whole chat: {whole_chat}");
    }
}

#[test]
fn removing_for_me_removes_all_of_it() {
    let dir = Dir::new();
    let mut store = dir.store();
    for id in filled(&mut store, SEALED) {
        assert!(store.remove_local(ME, SEALED, id).unwrap());
    }
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
}

#[test]
fn a_disappearing_message_takes_all_of_it_and_is_never_read_late() {
    let dir = Dir::new();
    let mut store = dir.store();
    let ids = filled(&mut store, SEALED);
    let timer = |id: &str| MessageTimer {
        message_id: id.into(),
        sender_id: PEER.into(),
        deadline_ms: Some(1_000),
        read_window_ms: None,
    };
    for id in ids {
        let change = InboxChange::Attachment { message: message(id, SEALED, ""), kind: MessageKind::Poll };
        store.apply_changes_expiring(ME, &[change], &[timer(id)], 500).unwrap();
    }
    assert_ne!(dir.all_rows(), [0, 0, 0, 0]);
    // The clock is long past: the read removes the message before it answers.
    assert!(dir.earlier(SEALED, "said").is_empty());
    store.sweep_expired(ME, 2_000).unwrap();
    assert_eq!(dir.rows("inbox_messages"), 0);
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
}

#[test]
fn logging_out_drops_the_earlier_texts_and_keeps_what_the_messages_say() {
    let dir = Dir::new();
    let mut store = dir.store();
    filled(&mut store, SEALED);
    assert!(store.forget_earlier("8").is_err());
    assert_eq!(dir.all_rows(), [1, 1, 2, 1]);
    assert_eq!(store.forget_earlier(ME).unwrap(), 2);
    assert_eq!(dir.all_rows(), [1, 1, 0, 1]);
    assert!(dir.earlier(SEALED, "said").is_empty());
}

/// The database as the version before these tables left it.
fn as_before(dir: &Dir) {
    let raw = dir.raw();
    for (name, _) in triggers() {
        raw.execute_batch(&format!("DROP TRIGGER {name}")).unwrap();
    }
    for table in TABLES {
        raw.execute_batch(&format!("DROP TABLE {table}")).unwrap();
    }
}

#[test]
fn a_store_from_before_is_upgraded_and_keeps_its_messages() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, message("said", SEALED, "first"));
    edit(&mut store, "said", "second", 100);
    drop(store);
    as_before(&dir);
    // Read by the new build before anything has upgraded it: nothing extra, no error.
    assert!(dir.earlier(SEALED, "said").is_empty());
    let mut store = InboxStore::open(&dir.db(), ME).unwrap();
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
    // No version is invented for the edit made before.
    let detail = store.message_detail("said").unwrap();
    assert_eq!((detail.edited, detail.earlier), (true, 0));
    edit(&mut store, "said", "third", 200);
    assert_eq!(dir.earlier(SEALED, "said"), ["second"]);
    drop(store);
    // Opening again changes nothing.
    InboxStore::open(&dir.db(), ME).unwrap();
    assert_eq!(dir.earlier(SEALED, "said"), ["second"]);
}

#[test]
fn an_older_build_that_removes_or_unsends_leaves_nothing() {
    let dir = Dir::new();
    let mut store = dir.store();
    filled(&mut store, SEALED);
    drop(store);
    // What an older build does knows none of these tables.
    let raw = dir.raw();
    raw.execute("DELETE FROM inbox_messages WHERE id IN ('where','who')", []).unwrap();
    raw.execute("UPDATE inbox_message_state SET unsent=1 WHERE message_id='said'", []).unwrap();
    raw.execute(
        "INSERT OR REPLACE INTO inbox_message_state(message_id,kind,edited_at_ms,unsent) VALUES('vote',0,NULL,1)",
        [],
    )
    .unwrap();
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
}

#[test]
fn rows_left_without_their_message_are_dropped_on_open() {
    let dir = Dir::new();
    let mut store = dir.store();
    filled(&mut store, SEALED);
    drop(store);
    let raw = dir.raw();
    for (name, _) in triggers() {
        raw.execute_batch(&format!("DROP TRIGGER {name}")).unwrap();
    }
    raw.execute("DELETE FROM inbox_messages WHERE id IN ('where','vote','who')", []).unwrap();
    raw.execute("UPDATE inbox_message_state SET unsent=1 WHERE message_id='said'", []).unwrap();
    assert_eq!(dir.all_rows(), [1, 1, 2, 1]);
    // An unsent message's rows are not read even before they are dropped.
    assert!(dir.earlier(SEALED, "said").is_empty());
    InboxStore::open(&dir.db(), ME).unwrap();
    assert_eq!(dir.all_rows(), [0, 0, 0, 0]);
}

#[test]
fn a_foreign_definition_fails_the_open_and_changes_nothing() {
    for (ddl, kept) in [
        ("CREATE TABLE inbox_places(message_id TEXT,other TEXT)", "inbox_places"),
        ("CREATE TRIGGER inbox_readable_deleted AFTER DELETE ON inbox_messages BEGIN SELECT 1; END", "inbox_readable_deleted"),
    ] {
        let dir = Dir::new();
        let mut store = dir.store();
        save(&mut store, message("said", SEALED, "first"));
        drop(store);
        as_before(&dir);
        dir.raw().execute_batch(ddl).unwrap();
        assert!(InboxStore::open(&dir.db(), ME).is_err(), "{kept}");
        let found: i64 = dir
            .raw()
            .query_row("SELECT count(*) FROM sqlite_schema WHERE name LIKE 'inbox_%text%'", [], |r| r.get(0))
            .unwrap();
        assert_eq!(found, 0, "{kept}: nothing was added");
        assert_eq!(dir.rows("inbox_messages"), 1);
    }
}

#[test]
fn nothing_of_the_content_is_in_debug_output() {
    let text = format!(
        "{:?} {:?} {:?} {:?}",
        card(),
        place(),
        poll(),
        EarlierText { body: "Sample words".into(), replaced_ms: 1 }
    );
    for hidden in ["Sample", "515000000", "Friday", "Which", "555", "example"] {
        assert!(!text.contains(hidden), "{text}");
    }
}
