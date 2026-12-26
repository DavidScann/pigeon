use super::*;
use crate::sqlite::inbox::{InboxBatch, InboxChange, InboxMessage, MessageDetail, PlainEdit, ThreadMeta};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
const ME: &str = "7";
const PEER: &str = "8";
const CHAT: &str = "4";
const SEALED: &str = "6";

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Dir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("inbox-extras-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn store(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.0.join("db"), ME).unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(), name: None, kind, encrypted, last_activity_ms: 10, unread_count: None, has_messages: false,
        };
        store.upsert_threads(ME, &[meta(CHAT, 2, false), meta(SEALED, 15, true)]).unwrap();
        store
    }

    fn quotes(&self) -> i64 {
        Connection::open(self.0.join("db")).unwrap().query_row("SELECT count(*) FROM inbox_quotes", [], |r| r.get(0)).unwrap()
    }
}

fn save(store: &mut InboxStore, thread: &str, id: &str, body: &str, at: u64) {
    let message = InboxMessage {
        id: id.into(), thread_id: thread.into(), sender_id: PEER.into(), body: body.into(), timestamp_ms: at,
    };
    let batch = InboxBatch {
        account: ME.into(),
        expected_checkpoint: store.checkpoint().unwrap(),
        next_checkpoint: format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed)),
        messages: vec![message],
    };
    store.apply_batch(&batch).unwrap();
}

fn quote(id: &str, target: &str, excerpt: &str) -> ReplyExtra {
    ReplyExtra {
        thread_id: CHAT.into(), message_id: id.into(), target_id: target.into(), sender_id: PEER.into(),
        excerpt: excerpt.into(), line: String::new(),
    }
}

fn detail(store: &InboxStore, id: &str) -> MessageDetail {
    store.message_detail(id).unwrap()
}

#[test]
fn a_reply_quotes_the_servers_copy_only_while_the_original_is_not_saved() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, CHAT, "answer", "yes", 20);
    let long = "é".repeat(400);
    assert_eq!(store.store_quotes(ME, &[quote("answer", "asked", &long)]).unwrap(), 1);
    assert_eq!(store.store_quotes(ME, &[quote("answer", "asked", &long)]).unwrap(), 0, "a repeat changes nothing");
    let shown = detail(&store, "answer").reply.unwrap();
    assert_eq!((shown.message_id.as_str(), shown.sender_id.as_str()), ("", PEER));
    assert_eq!(shown.excerpt.chars().count(), 161);
    // The original arrives: it speaks for itself, and nothing repeats it once it is taken back.
    save(&mut store, CHAT, "asked", "coming?", 10);
    assert_eq!(detail(&store, "answer").reply, None, "only the reply link can name a saved one");
    assert_eq!(store.store_quotes(ME, &[quote("answer", "asked", "stale")]).unwrap(), 0);
    let unsend = InboxChange::Unsend { message_id: "asked".into(), sender_id: PEER.into() };
    store.apply_changes(ME, &[unsend]).unwrap();
    assert_eq!((detail(&store, "answer").reply, dir.quotes()), (None, 0));
}

#[test]
fn an_original_taken_back_before_it_was_saved_takes_its_quote_along_for_good() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, CHAT, "answer", "yes", 20);
    store.store_quotes(ME, &[quote("answer", "asked", "secret")]).unwrap();
    store.withdraw_plain(ME, &[(CHAT.into(), "asked".into())]).unwrap();
    assert_eq!((detail(&store, "answer").reply, dir.quotes()), (None, 0));
    assert_eq!(store.store_quotes(ME, &[quote("answer", "asked", "secret")]).unwrap(), 0);
}

#[test]
fn a_story_keeps_the_servers_heading_and_the_row_goes_with_the_reply() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, CHAT, "answer", "wow", 20);
    let story = ReplyExtra { line: "You replied to\n a story".into(), sender_id: String::new(), ..quote("answer", "99", "") };
    store.store_quotes(ME, &[story]).unwrap();
    let shown = detail(&store, "answer");
    assert_eq!(shown.reply_line.as_deref(), Some("You replied to a story"));
    assert_eq!(shown.reply.unwrap().sender_id, "");
    store.apply_changes(ME, &[InboxChange::Unsend { message_id: "answer".into(), sender_id: PEER.into() }]).unwrap();
    assert_eq!(dir.quotes(), 0);
    assert!(store.store_quotes(ME, &[quote("missing", "x", "y")]).unwrap() == 0 && !format!("{:?}", quote("a", "b", "secret")).contains("secret"));
}

#[test]
fn a_forwarded_mark_needs_a_live_message_of_that_chat() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, SEALED, "one", "news", 20);
    let pair = |thread: &str, id: &str| (thread.to_owned(), id.to_owned());
    assert_eq!(store.mark_forwarded(ME, &[pair(CHAT, "one"), pair(SEALED, "none")]).unwrap(), 0);
    assert_eq!(store.mark_forwarded(ME, &[pair(SEALED, "one"), pair(SEALED, "one")]).unwrap(), 1);
    assert!(detail(&store, "one").forwarded);
    assert_eq!(store.mark_forwarded("9", &[]).unwrap_err().code(), "owner_mismatch");
    store.apply_changes(ME, &[InboxChange::Unsend { message_id: "one".into(), sender_id: PEER.into() }]).unwrap();
    assert!(!detail(&store, "one").forwarded);
}

#[test]
fn pictures_sent_together_are_known_until_they_go() {
    let dir = Dir::new();
    let mut store = dir.store();
    let place = |thread: &str, id: &str, index| SetPlace {
        thread_id: thread.into(), message_id: id.into(), set_id: "SET".into(), index };
    for id in ["one", "two"] { save(&mut store, SEALED, id, "", 20); }
    assert_eq!(store.mark_sets(ME, &[place(CHAT, "one", 0), place(SEALED, "none", 0)]).unwrap(), 0);
    assert_eq!(store.mark_sets(ME, &[place(SEALED, "one", 0), place(SEALED, "two", 1), place(SEALED, "two", 1)]).unwrap(), 2);
    assert_eq!(detail(&store, "two").set, Some(("SET".into(), 1)));
    store.apply_changes(ME, &[InboxChange::Unsend { message_id: "one".into(), sender_id: PEER.into() }]).unwrap();
    assert_eq!(detail(&store, "one").set, None);
    drop(store);
    // An inbox from before sets were kept gets their table, and its other marks stay.
    Connection::open(dir.0.join("db")).unwrap().execute_batch("DROP TRIGGER inbox_sets_deleted; DROP TRIGGER inbox_sets_unsent_added;
        DROP TRIGGER inbox_sets_unsent_set; DROP TABLE inbox_sets").unwrap();
    let mut store = dir.store();
    assert_eq!(store.mark_sets(ME, &[place(SEALED, "two", 1)]).unwrap(), 1);
    assert!(detail(&store, "two").set.is_some());
}

#[test]
fn earlier_texts_from_the_server_join_an_edited_plain_message_once() {
    let dir = Dir::new();
    let mut store = dir.store();
    save(&mut store, CHAT, "m", "third", 20);
    let item = |text| EarlierUpdate { thread_id: CHAT, message_id: "m", text };
    assert_eq!(store.add_earlier_texts(ME, &[item("first")]).unwrap(), 0, "not an edited message");
    let edit = |version, text| PlainEdit { message_id: "m", original: None, version, text };
    store.apply_plain_edits(ME, &[edit(2, "third")]).unwrap();
    assert_eq!(store.add_earlier_texts(ME, &[item("first"), item("second"), item("third"), item("first"), item("")]).unwrap(), 2);
    let texts = |store: &InboxStore| {
        store.earlier_texts(ME, CHAT, "m").unwrap().into_iter().map(|t| t.body).collect::<Vec<_>>()
    };
    assert_eq!(texts(&store), ["first", "second"]);
    // An edit seen here keeps its own copy; the server's of the same text adds nothing.
    store.apply_plain_edits(ME, &[edit(3, "fourth")]).unwrap();
    assert_eq!(store.add_earlier_texts(ME, &[item("third")]).unwrap(), 0);
    assert_eq!(texts(&store), ["first", "second", "third"]);
    let other = EarlierUpdate { thread_id: SEALED, message_id: "m", text: "x" };
    assert_eq!(store.add_earlier_texts(ME, &[other]).unwrap(), 0);
}
