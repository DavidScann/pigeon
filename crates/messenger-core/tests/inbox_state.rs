#![cfg(feature = "sqlite")]
//! Edits, unsends, attachments and reactions in the inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    ChangeOutcome, InboxBatch, InboxChange, InboxMessage, InboxReader, InboxStore, MessageDetail, MessageKind, ReactionCount,
    MAX_CHANGES, MAX_EMOJI_BYTES,
};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const ME: &str = "account-a";
const THREAD: &str = "thread-1";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("messenger-state-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    fn open(&self) -> InboxStore {
        InboxStore::open(&self.path(), ME).unwrap()
    }
    /// A store as the app shipped before this change: the thread and contact tables exist, the
    /// message state tables do not, and there are real rows, including one with a checkpoint.
    fn before_state_tables(&self) {
        Connection::open(self.path())
            .unwrap()
            .execute_batch(
                "CREATE TABLE inbox_meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),account TEXT NOT NULL,checkpoint TEXT,revision INTEGER NOT NULL CHECK(revision>=0),last_expected TEXT,last_ids TEXT NOT NULL) STRICT;
                 CREATE TABLE inbox_messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,sender_id TEXT NOT NULL,body TEXT NOT NULL,timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0)) STRICT;
                 CREATE TABLE inbox_checkpoints(cursor TEXT PRIMARY KEY) STRICT;
                 CREATE INDEX inbox_thread_messages ON inbox_messages(thread_id,timestamp_ms,id);
                 CREATE TABLE inbox_threads(thread_id TEXT PRIMARY KEY,name TEXT,kind INTEGER NOT NULL,encrypted INTEGER NOT NULL CHECK(encrypted IN (0,1)),last_activity_ms INTEGER NOT NULL CHECK(last_activity_ms>=0),unread_count INTEGER CHECK(unread_count IS NULL OR unread_count>=0),updated_at_revision INTEGER) STRICT;
                 CREATE INDEX inbox_thread_activity ON inbox_threads(last_activity_ms,thread_id);
                 CREATE TABLE inbox_contacts(contact_id TEXT PRIMARY KEY,name TEXT CHECK(name IS NULL OR length(name)>0)) STRICT;
                 CREATE TABLE inbox_participants(thread_id TEXT NOT NULL,contact_id TEXT NOT NULL,PRIMARY KEY(thread_id,contact_id)) STRICT;
                 INSERT INTO inbox_meta VALUES(1,'account-a','cp-1',1,NULL,'[\"old-1\",\"old-2\"]');
                 INSERT INTO inbox_checkpoints VALUES('cp-1');
                 INSERT INTO inbox_messages VALUES('old-1','thread-1','alice','synthetic first',1000);
                 INSERT INTO inbox_messages VALUES('old-2','thread-1','bob','synthetic second',2000);
                 PRAGMA application_id=1296517454;
                 PRAGMA user_version=1;",
            )
            .unwrap();
    }
    fn state_tables(&self) -> i64 {
        Connection::open(self.path())
            .unwrap()
            .query_row("SELECT count(*) FROM sqlite_schema WHERE name IN ('inbox_message_state','inbox_reactions')", [], |r| r.get(0))
            .unwrap()
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn message(id: &str, sender: &str, body: &str, at: u64) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: THREAD.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: at }
}

fn add(store: &mut InboxStore, items: &[InboxMessage]) {
    let expected = store.checkpoint().unwrap();
    let next = format!("cp-{}", expected.as_deref().map_or(0, str::len) + items.len() + 100);
    let batch = InboxBatch { account: ME.into(), expected_checkpoint: expected, next_checkpoint: next, messages: items.to_vec() };
    store.apply_batch(&batch).unwrap();
}

fn detail(path: &Path, ids: &[&str]) -> std::collections::HashMap<String, MessageDetail> {
    let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    InboxReader::default().message_details(path, ME, &ids).unwrap()
}

fn react(store: &mut InboxStore, id: &str, who: &str, emoji: &str, at: u64) -> ChangeOutcome {
    store.apply_reaction(ME, id, who, emoji, at).unwrap()
}

fn bodies(store: &InboxStore) -> Vec<String> {
    store.history_page(ME, THREAD, None, 50).unwrap().messages.into_iter().map(|m| m.body).collect()
}

#[test]
fn an_edit_replaces_the_text_marks_it_edited_and_only_the_sender_may() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("m1", "alice", "synthetic original", 1000)]);
    // Another person, and a message that is not stored.
    assert_eq!(store.apply_edit(ME, "m1", "bob", "synthetic forged", 5000).unwrap(), ChangeOutcome::Refused);
    assert_eq!(store.apply_edit(ME, "nope", "alice", "synthetic text", 5000).unwrap(), ChangeOutcome::MissingTarget);
    assert_eq!(store.message("m1").unwrap().unwrap().body, "synthetic original");
    assert!(detail(&db.path(), &["m1"]).is_empty());
    assert_eq!(store.apply_edit(ME, "m1", "alice", "synthetic edited", 5000).unwrap(), ChangeOutcome::Applied);
    let stored = store.message("m1").unwrap().unwrap();
    assert_eq!((stored.body.as_str(), stored.timestamp_ms, stored.sender_id.as_str()), ("synthetic edited", 1000, "alice"));
    assert!(detail(&db.path(), &["m1"])["m1"].edited);
    // The same edit again changes nothing.
    assert_eq!(store.apply_edit(ME, "m1", "alice", "synthetic edited", 5000).unwrap(), ChangeOutcome::Unchanged);
}

#[test]
fn the_newest_edit_wins_whatever_order_they_arrive_in() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("m1", "alice", "synthetic v0", 1000)]);
    assert_eq!(store.apply_edit(ME, "m1", "alice", "synthetic v2", 9000).unwrap(), ChangeOutcome::Applied);
    assert_eq!(store.apply_edit(ME, "m1", "alice", "synthetic v1", 8000).unwrap(), ChangeOutcome::Unchanged);
    assert_eq!(store.apply_edit(ME, "m1", "alice", "synthetic v3", 9500).unwrap(), ChangeOutcome::Applied);
    assert_eq!(store.message("m1").unwrap().unwrap().body, "synthetic v3");
}

#[test]
fn an_unsend_keeps_the_row_clears_the_text_and_only_the_sender_may() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("m1", "alice", "synthetic secret", 1000), message("m2", "bob", "synthetic reply", 2000)]);
    assert_eq!(store.apply_unsend(ME, "m1", "bob").unwrap(), ChangeOutcome::Refused);
    assert_eq!(store.apply_unsend(ME, "nope", "alice").unwrap(), ChangeOutcome::MissingTarget);
    assert_eq!(bodies(&store), ["synthetic reply", "synthetic secret"]);
    react(&mut store, "m1", "bob", "👍", 3000);
    assert_eq!(store.apply_unsend(ME, "m1", "alice").unwrap(), ChangeOutcome::Applied);
    // Same place in the conversation, no text.
    let page = store.history_page(ME, THREAD, None, 50).unwrap();
    assert_eq!(page.messages.iter().map(|m| (m.id.as_str(), m.body.as_str())).collect::<Vec<_>>(), [("m2", "synthetic reply"), ("m1", "")]);
    let shown = detail(&db.path(), &["m1", "m2"]);
    assert!(shown["m1"].unsent && shown["m1"].reactions.is_empty(), "an unsent message shows no reactions");
    assert!(!shown.contains_key("m2"));
    assert_eq!(store.apply_unsend(ME, "m1", "alice").unwrap(), ChangeOutcome::Unchanged);
    // An unsent message cannot be brought back by a late edit.
    assert_eq!(store.apply_edit(ME, "m1", "alice", "synthetic back", 9000).unwrap(), ChangeOutcome::Refused);
    assert_eq!(store.message("m1").unwrap().unwrap().body, "");
}

#[test]
fn search_finds_an_edit_by_its_new_text_and_never_an_unsent_message() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("m1", "alice", "synthetic apples", 1000), message("m2", "alice", "synthetic pears", 2000)]);
    store.apply_edit(ME, "m1", "alice", "synthetic oranges", 3000).unwrap();
    store.apply_unsend(ME, "m2", "alice").unwrap();
    let found = |query: &str| -> Vec<String> {
        let all = store.search_page(ME, query, None, 10).unwrap();
        let within = store.search_thread_page(ME, THREAD, query, None, 10).unwrap();
        assert_eq!(all.messages, within.messages);
        all.messages.into_iter().map(|m| m.id).collect()
    };
    assert!(found("apples").is_empty());
    assert_eq!(found("oranges"), ["m1"]);
    assert!(found("pears").is_empty());
    assert_eq!(found("synthetic"), ["m1"]);
}

#[test]
fn a_reaction_is_one_per_person_and_an_empty_emoji_removes_it() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("m1", "alice", "synthetic text", 1000)]);
    assert_eq!(react(&mut store, "m1", "alice", "❤️", 2000), ChangeOutcome::Applied);
    assert_eq!(react(&mut store, "m1", "bob", "❤️", 2100), ChangeOutcome::Applied);
    assert_eq!(react(&mut store, "m1", "carol", "😂", 2200), ChangeOutcome::Applied);
    let shown = detail(&db.path(), &["m1"]);
    assert_eq!(shown["m1"].reactions, [ReactionCount { emoji: "❤️".into(), count: 2 }, ReactionCount { emoji: "😂".into(), count: 1 }]);
    assert_eq!(shown["m1"].reaction_summary(), "❤️ 2  😂 1");
    // Changing a reaction replaces the person's earlier one; an older one is ignored.
    assert_eq!(react(&mut store, "m1", "alice", "😂", 3000), ChangeOutcome::Applied);
    assert_eq!(react(&mut store, "m1", "alice", "❤️", 2500), ChangeOutcome::Unchanged);
    assert_eq!(detail(&db.path(), &["m1"])["m1"].reaction_summary(), "😂 2  ❤️ 1");
    // Removal, and a removal that raced ahead of the reaction it removes.
    assert_eq!(react(&mut store, "m1", "alice", "", 4000), ChangeOutcome::Applied);
    assert_eq!(react(&mut store, "m1", "alice", "😮", 3500), ChangeOutcome::Unchanged);
    assert_eq!(detail(&db.path(), &["m1"])["m1"].reaction_summary(), "❤️ 1  😂 1");
    assert_eq!(react(&mut store, "m1", "bob", "", 5000), ChangeOutcome::Applied);
    assert_eq!(react(&mut store, "m1", "carol", "", 5000), ChangeOutcome::Applied);
    assert!(detail(&db.path(), &["m1"]).is_empty());
}

#[test]
fn a_reaction_to_a_message_not_stored_yet_appears_when_it_arrives() {
    let db = Database::new();
    let mut store = db.open();
    assert_eq!(react(&mut store, "later", "bob", "👍", 2000), ChangeOutcome::Applied);
    assert!(store.message("later").unwrap().is_none());
    add(&mut store, &[message("later", "alice", "synthetic late", 1000)]);
    assert_eq!(detail(&db.path(), &["later"])["later"].reaction_summary(), "👍 1");
}

#[test]
fn attachments_are_message_rows_with_a_kind_and_an_optional_caption() {
    let db = Database::new();
    let mut store = db.open();
    let photo = message("p1", "alice", "synthetic caption", 1000);
    assert_eq!(store.insert_attachment(ME, &photo, MessageKind::Image).unwrap(), ChangeOutcome::Applied);
    assert_eq!(store.insert_attachment(ME, &photo, MessageKind::Image).unwrap(), ChangeOutcome::Unchanged);
    let voice = message("v1", "bob", "", 2000);
    assert_eq!(store.insert_attachment(ME, &voice, MessageKind::Voice).unwrap(), ChangeOutcome::Applied);
    assert_eq!(store.message("v1").unwrap().unwrap(), voice);
    let shown = detail(&db.path(), &["p1", "v1"]);
    assert_eq!((shown["p1"].kind, shown["v1"].kind), (MessageKind::Image, MessageKind::Voice));
    assert!(!shown["p1"].edited && !shown["p1"].unsent);
    // The caption is searchable text; an attachment without one has none.
    assert_eq!(store.search_page(ME, "caption", None, 10).unwrap().messages.len(), 1);
    // A photo can be unsent, and a text message is not an attachment.
    assert_eq!(store.apply_unsend(ME, "p1", "alice").unwrap(), ChangeOutcome::Applied);
    let after = detail(&db.path(), &["p1"]);
    assert!(after["p1"].unsent && after["p1"].kind == MessageKind::Image);
    assert!(store.insert_attachment(ME, &message("t1", "a", "x", 1), MessageKind::Text).is_err());
}

#[test]
fn redelivering_the_original_after_an_edit_or_unsend_is_a_duplicate_not_a_conflict() {
    let db = Database::new();
    let mut store = db.open();
    let original = message("m1", "alice", "synthetic original", 1000);
    let other = message("m2", "alice", "synthetic other", 2000);
    add(&mut store, &[original.clone(), other.clone()]);
    store.apply_edit(ME, "m1", "alice", "synthetic edited", 3000).unwrap();
    store.apply_unsend(ME, "m2", "alice").unwrap();
    let expected = store.checkpoint().unwrap();
    let again = InboxBatch { account: ME.into(), expected_checkpoint: expected, next_checkpoint: "cp-again".into(), messages: vec![original.clone(), other] };
    assert_eq!(store.apply_batch(&again).unwrap().inserted, 0);
    assert_eq!(store.message("m1").unwrap().unwrap().body, "synthetic edited");
    // A different sender or time for an edited id is still a conflict.
    let forged = InboxMessage { sender_id: "mallory".into(), ..original };
    let expected = store.checkpoint().unwrap();
    let clash = InboxBatch { account: ME.into(), expected_checkpoint: expected, next_checkpoint: "cp-clash".into(), messages: vec![forged] };
    assert_eq!(store.apply_batch(&clash).unwrap_err().code(), "message_conflict");
}

#[test]
fn changes_apply_in_order_in_one_transaction_and_bad_input_rejects_all() {
    let db = Database::new();
    let mut store = db.open();
    let changes = [
        InboxChange::Attachment { message: message("p1", "alice", "", 1000), kind: MessageKind::Video },
        InboxChange::Edit { message_id: "p1".into(), sender_id: "alice".into(), text: "synthetic caption".into(), edited_at_ms: 2000 },
        InboxChange::Reaction { message_id: "p1".into(), sender_id: "bob".into(), emoji: "🔥".into(), timestamp_ms: 3000 },
        InboxChange::Unsend { message_id: "missing".into(), sender_id: "alice".into() },
    ];
    assert_eq!(
        store.apply_changes(ME, &changes).unwrap(),
        [ChangeOutcome::Applied, ChangeOutcome::Applied, ChangeOutcome::Applied, ChangeOutcome::MissingTarget]
    );
    let shown = detail(&db.path(), &["p1"]);
    assert_eq!(shown["p1"], MessageDetail {
        kind: MessageKind::Video,
        edited: true,
        unsent: false,
        reactions: vec![ReactionCount { emoji: "🔥".into(), count: 1 }],
        my_reaction: None,
        reply: None, reply_line: None, forwarded: false, set: None,
        delivered: false, seen: false, seen_by: None, readers: vec![], more_readers: 0, event: false, mentions: vec![], mentioned: vec![], card: None, pinned: false, place: None, poll_text: None, poll_votes: None, contact: None, earlier: 0, hot_emoji_size: None,
    });
    // One invalid change rejects the call before anything is written.
    let bad = [
        InboxChange::Unsend { message_id: "p1".into(), sender_id: "alice".into() },
        InboxChange::Reaction { message_id: "p1".into(), sender_id: "bob".into(), emoji: "x".repeat(MAX_EMOJI_BYTES + 1), timestamp_ms: 1 },
    ];
    assert_eq!(store.apply_changes(ME, &bad).unwrap_err().code(), "input_invalid");
    assert!(!detail(&db.path(), &["p1"])["p1"].unsent);
    for invalid in [
        InboxChange::Edit { message_id: "p1".into(), sender_id: "alice".into(), text: String::new(), edited_at_ms: 1 },
        InboxChange::Edit { message_id: "p1".into(), sender_id: "alice".into(), text: "x".repeat(64 * 1024 + 1), edited_at_ms: 1 },
        InboxChange::Edit { message_id: String::new(), sender_id: "alice".into(), text: "x".into(), edited_at_ms: 1 },
        InboxChange::Reaction { message_id: "p1".into(), sender_id: "bob".into(), emoji: "a\nb".into(), timestamp_ms: 1 },
        InboxChange::Reaction { message_id: "p1".into(), sender_id: "bob".into(), emoji: "x".into(), timestamp_ms: u64::MAX },
    ] {
        assert_eq!(store.apply_changes(ME, &[invalid]).unwrap_err().code(), "input_invalid");
    }
    assert_eq!(store.apply_changes("other", &[]).unwrap_err().code(), "owner_mismatch");
    let many = vec![InboxChange::Unsend { message_id: "x".into(), sender_id: "y".into() }; MAX_CHANGES + 1];
    assert_eq!(store.apply_changes(ME, &many).unwrap_err().code(), "input_invalid");
}

#[test]
fn a_store_from_before_the_state_tables_upgrades_in_place_and_keeps_every_row() {
    let db = Database::new();
    db.before_state_tables();
    assert_eq!(db.state_tables(), 0);
    // A reader of the old store sees plain messages, not an error.
    assert!(detail(&db.path(), &["old-1"]).is_empty());
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!(db.state_tables(), 2);
    let kept = store.history_page(ME, THREAD, None, 10).unwrap();
    assert_eq!(kept.messages.iter().map(|m| (m.id.as_str(), m.body.as_str())).collect::<Vec<_>>(), [("old-2", "synthetic second"), ("old-1", "synthetic first")]);
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("cp-1"));
    // The old rows take the new changes.
    assert_eq!(store.apply_edit(ME, "old-1", "alice", "synthetic fixed", 7000).unwrap(), ChangeOutcome::Applied);
    assert_eq!(react(&mut store, "old-2", "alice", "👍", 7100), ChangeOutcome::Applied);
    let shown = detail(&db.path(), &["old-1", "old-2"]);
    assert!(shown["old-1"].edited);
    assert_eq!(shown["old-2"].reaction_summary(), "👍 1");
    // Opening again changes nothing and loses nothing.
    drop(store);
    let again = InboxStore::open(&db.path(), ME).unwrap();
    assert_eq!(again.message("old-1").unwrap().unwrap().body, "synthetic fixed");
    assert_eq!(detail(&db.path(), &["old-2"])["old-2"].reaction_summary(), "👍 1");
}

#[test]
fn a_foreign_table_definition_is_refused_rather_than_trusted() {
    let db = Database::new();
    db.before_state_tables();
    Connection::open(db.path()).unwrap().execute_batch("CREATE TABLE inbox_reactions(message_id TEXT) STRICT").unwrap();
    assert_eq!(InboxStore::open_existing(&db.path(), ME).err().unwrap().code(), "schema_unsupported");
}

#[test]
fn details_are_bounded_and_scoped_to_the_account() {
    let db = Database::new();
    let _store = db.open();
    let ids: Vec<String> = (0..101).map(|n| format!("m{n}")).collect();
    assert_eq!(InboxReader::default().message_details(&db.path(), ME, &ids).unwrap_err().code(), "input_invalid");
    assert_eq!(InboxReader::default().message_details(&db.path(), "other", &[]).unwrap_err().code(), "owner_mismatch");
    assert!(InboxReader::default().message_details(&db.path(), ME, &[String::new()]).is_err());
    assert_eq!(_store.message_detail("nothing").unwrap(), MessageDetail::default());
}

#[test]
fn messages_moved_to_another_thread_keep_their_state() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("m1", "alice", "synthetic text", 1000)]);
    store.apply_edit(ME, "m1", "alice", "synthetic edited", 2000).unwrap();
    react(&mut store, "m1", "bob", "👍", 3000);
    Connection::open(db.path()).unwrap().execute("UPDATE inbox_messages SET thread_id='moved' WHERE id='m1'", []).unwrap();
    let shown = detail(&db.path(), &["m1"]);
    assert!(shown["m1"].edited);
    assert_eq!(shown["m1"].reaction_summary(), "👍 1");
}

#[test]
fn replies_resolve_only_within_the_conversation_and_follow_edits_and_unsends() {
    use messenger_core::sqlite::inbox::ReplyLink;
    let db = Database::new();
    let mut store = db.open();
    let link = |id:&str,target:&str| ReplyLink {thread_id:THREAD.into(),message_id:id.into(),target_id:target.into()};
    add(&mut store, &[message("reply","bob","reply",2000), message("other","bob","another",3000), message("foreign","bob","here",3001),
        InboxMessage { thread_id:"different".into(), ..message("hidden","alice","private",1000) }]);
    assert_eq!(store.link_replies(ME,&[link("reply","source"),link("foreign","hidden"),link("other","other"),link("missing","source")]).unwrap(),2);
    assert_eq!(store.link_replies("wrong",&[link("other","source")]).unwrap_err().code(),"owner_mismatch");
    assert!(store.message_detail("reply").unwrap().reply.is_none());
    add(&mut store, &[message("source","alice",&"😉".repeat(165),1000)]);
    assert_eq!(store.link_replies(ME,&[link("reply","other")]).unwrap(),0);
    drop(store);
    let mut store = db.open();
    let shown = detail(&db.path(),&["reply","other","foreign"]);
    assert!(!shown.contains_key("foreign"));
    let quote = shown["reply"].reply.as_ref().unwrap();
    assert_eq!(quote.message_id,"source");
    assert_eq!(quote.sender_id,"alice");
    assert_eq!(quote.excerpt,format!("{}…","😉".repeat(160)));
    assert!(!shown.contains_key("other"));
    store.apply_edit(ME,"source","alice","corrected",4000).unwrap();
    assert_eq!(store.message_detail("reply").unwrap().reply.unwrap().excerpt,"corrected");
    store.link_replies(ME,&[link("other","reply")]).unwrap();
    store.apply_unsend(ME,"source","alice").unwrap();
    assert!(store.message_detail("reply").unwrap().reply.is_none());
    store.apply_unsend(ME,"other","bob").unwrap();
    assert!(store.message_detail("other").unwrap().reply.is_none());
}

#[test]
fn a_push_without_thread_metadata_lights_the_badge_until_that_head_is_seen() {
    use messenger_core::sqlite::inbox::{ThreadFolder, ThreadList, ThreadMeta};
    for encrypted in [false, true] {
        let db = Database::new();
        let mut store = db.open();
        let meta = |at, count| ThreadMeta {
            thread_id: THREAD.into(), name: Some("Team".into()), kind: if encrypted { 16 } else { 2 },
            encrypted, last_activity_ms: at, unread_count: count, has_messages: false,
        };
        let list = |which| {
            InboxReader::default().thread_summaries_in_list(&db.path(), ME, which, None, 1).unwrap()
                .rows.into_iter().map(|row| row.thread.unread_count).collect::<Vec<_>>()
        };
        store.upsert_threads(ME, &[meta(1000, Some(0))]).unwrap();
        add(&mut store, &[message("old", "alice", "old", 999), message("new", "alice", "new", 1001),
            message("mine", ME, "own", 1002)]);
        assert_eq!(list(ThreadList::Unread), [Some(1)]);
        assert_eq!(list(ThreadList::Chats), [Some(1)]);
        store.set_chat_pin(ME, THREAD, Some(10)).unwrap();
        store.insert_attachment(ME, &message("image", "bob", "", 1003), MessageKind::Image).unwrap();
        assert_eq!(list(ThreadList::Chats), [Some(2)], "pinned badge counts a received attachment");
        let hit = InboxReader::default().search_chats(&db.path(), ME, "Team", None, 1).unwrap();
        assert_eq!(hit.rows[0].thread.unread_count, Some(2));
        assert_eq!(hit.rows[0].first_unread.as_deref(), Some("new"), "skip our intervening message");
        store.apply_unsend(ME, "new", "alice").unwrap();
        assert_eq!(list(ThreadList::Unread), [Some(1)]);
        let first = || InboxReader::default().thread_summaries_page(&db.path(), ME, None, 1).unwrap()
            .rows.remove(0).first_unread;
        assert_eq!(first().as_deref(), Some("image"), "skip withdrawals");
        assert!(store.view_head(ME, THREAD, "mine").unwrap().is_none());
        assert_eq!(list(ThreadList::Unread), [Some(1)]);
        store.view_head(ME, THREAD, "image").unwrap().unwrap();
        assert!(list(ThreadList::Unread).is_empty());
        store.upsert_threads(ME, &[meta(1010, None)]).unwrap();
        add(&mut store, &[message("more", "alice", "more", 1010), message("backfill", "bob", "old", 1000)]);
        assert_eq!(list(ThreadList::Unread), [Some(1)], "known watermark, missing counter");
        store.upsert_threads(ME, &[meta(1010, Some(3))]).unwrap();
        assert_eq!(list(ThreadList::Chats), [Some(3)], "do not double count a server update");
        assert_eq!(first(), None, "never point to a read row to fill an incomplete history");
        store.sync_read(ME, THREAD, 1010).unwrap();
        assert!(list(ThreadList::Unread).is_empty());
        store.set_unread_mark(ME, THREAD, true).unwrap();
        assert_eq!(list(ThreadList::Unread), [Some(0)], "manual mark is separate");
        assert_eq!(first(), None, "a manual mark does not name an incoming message");
        store.set_unread_mark(ME, THREAD, false).unwrap();
        store.set_thread_folders(ME, &[(THREAD.into(), ThreadFolder::Spam)]).unwrap();
        store.insert_attachment(ME, &message("spam", "alice", "", 1011), MessageKind::Voice).unwrap();
        assert!(list(ThreadList::Unread).is_empty());
        assert_eq!(list(ThreadList::Spam), [Some(1)]);
    }
}

#[test]
fn visible_heads_and_receipts_are_monotonic_account_bound_and_scoped_to_the_peer() {
    use messenger_core::sqlite::inbox::{ThreadMeta,ParticipantChange,Receipt};
    for encrypted in [false,true] {
        let db = Database::new();
        let mut store = db.open();
        let thread = |at| ThreadMeta { thread_id:THREAD.into(),kind:if encrypted {15} else {1},
            encrypted, name:None,last_activity_ms:at,unread_count:Some(3),has_messages:false };
        store.upsert_threads(ME,&[thread(1200)]).unwrap();
        let add_member = |id:&str|ParticipantChange::Add {thread_id:THREAD.into(),contact_id:id.into()};
        store.apply_participants(ME,&[add_member(ME),add_member("peer")]).unwrap();
        add(&mut store,&[message("a",ME,"one",1000),message("b","peer","two",1200)]);
        assert!(store.view_head("wrong",THREAD,"b").is_err());
        assert!(store.view_head(ME,THREAD,"a").unwrap().is_none());
        assert_eq!(store.thread_meta(THREAD).unwrap().unwrap().unread_count,Some(3));
        let view=store.view_head(ME,THREAD,"b").unwrap().unwrap();
        assert!(view.incoming && view.changed);
        assert!(!store.view_head(ME,THREAD,"b").unwrap().unwrap().changed);
        store.upsert_threads(ME,&[thread(1200)]).unwrap();
        assert_eq!(store.thread_meta(THREAD).unwrap().unwrap().unread_count,Some(0));
        store.upsert_threads(ME,&[thread(1500)]).unwrap();
        assert!(!store.sync_read(ME,THREAD,1200).unwrap());
        assert_eq!(store.thread_meta(THREAD).unwrap().unwrap().unread_count,Some(3));
        assert!(store.sync_read(ME,THREAD,1500).unwrap());
        let ids=vec!["a".into()];
        let read=|contact|if encrypted {Receipt::Encrypted {contact,ids:&ids}} else {Receipt::Plain {thread:THREAD,contact,through_ms:1000}};
        assert!(!store.note_seen(ME,read("stranger")).unwrap());
        assert!(!store.note_seen(ME,read(ME)).unwrap());
        assert!(!store.note_seen(ME,Receipt::Plain {thread:THREAD,contact:"peer",through_ms:999}).unwrap());
        assert!(store.note_seen(ME,read("peer")).unwrap());
        assert!(!store.note_seen(ME,read("peer")).unwrap());
        drop(store);
        let mut store=db.open();
        assert!(store.message_detail("a").unwrap().seen);
        assert!(!store.message_detail("b").unwrap().seen);
        // The marker stays on what they read, and says nothing about what came after.
        add(&mut store,&[message("c",ME,"three",1600)]);
        assert!(store.message_detail("a").unwrap().seen);
        assert!(!store.message_detail("c").unwrap().seen);
        assert!(!store.note_seen(ME,read("peer")).unwrap());
        store.apply_participants(ME,&[add_member("third")]).unwrap();
        assert!(!store.note_seen(ME,Receipt::Plain {thread:THREAD,contact:"peer",through_ms:1900}).unwrap());
    }
}

#[test]
fn seeing_a_chat_also_reads_the_reaction_or_event_after_its_newest_message() {
    use messenger_core::sqlite::inbox::ThreadMeta;
    for case in ["reaction", "event", "own reaction", "nothing", "long ago", "encrypted"] {
        let db = Database::new();
        let mut store = db.open();
        let encrypted = case == "encrypted";
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
        let news = if case == "long ago" { now - 60_000 } else { now };
        let row = ThreadMeta { thread_id: THREAD.into(), kind: if encrypted { 16 } else { 2 }, encrypted, name: None,
            last_activity_ms: news, unread_count: Some(1), has_messages: false };
        store.upsert_threads(ME, std::slice::from_ref(&row)).unwrap();
        add(&mut store, &[message("theirs", "alice", "one", 1000), message("mine", ME, "two", 1200)]);
        match case {
            // Its time is that of the message.
            "reaction" | "encrypted" => { store.apply_reaction(ME, "mine", "alice", "\u{1f49b}", 1200).unwrap(); }
            "own reaction" => { store.apply_reaction(ME, "theirs", ME, "\u{1f49b}", 1000).unwrap(); }
            "event" => { store.store_events(ME, &[message("event", "alice", "Alice named the group", news)]).unwrap(); }
            _ => {}
        }
        let read = matches!(case, "reaction" | "event" | "long ago");
        let seen = store.view_head(ME, THREAD, "mine").unwrap().unwrap();
        assert_eq!(seen.timestamp_ms, if read { news as i64 } else { 1200 }, "{case}: what the server is told");
        let unread = |store: &InboxStore| store.thread_meta(THREAD).unwrap().unwrap().unread_count;
        assert_eq!(unread(&store), Some(u32::from(!read)), "{case}");
        store.upsert_threads(ME, &[row]).unwrap();
        assert_eq!(unread(&store), Some(u32::from(!read)), "{case}: the same row again brings nothing back");
        add(&mut store, &[message("next", "alice", "three", now + 100)]);
        assert!(store.view_head(ME, THREAD, "mine").unwrap().is_none(), "{case}: a newer message was not seen");
    }
}

#[test]
fn legacy_inbox_migrates_before_receipts_and_preserves_original_rows() {
    use messenger_core::sqlite::inbox::ThreadMeta;
    let db=Database::new();
    db.before_state_tables();
    let mut store=InboxStore::open_existing(&db.path(),ME).unwrap();
    store.upsert_threads(ME,&[ThreadMeta {
        thread_id:THREAD.into(),name:None,kind:1,encrypted:false,last_activity_ms:2000,unread_count:Some(2),has_messages:false
    }]).unwrap();
    assert!(store.view_head(ME,THREAD,"old-2").unwrap().unwrap().changed);
    assert_eq!(store.message("old-1").unwrap().unwrap().body,"synthetic first");
    assert_eq!(store.checkpoint().unwrap().as_deref(),Some("cp-1"));
}

#[test]
fn plain_edits_use_server_counts_and_reject_wrong_author_thread_and_encryption() {
    use messenger_core::sqlite::inbox::{PlainEdit,ThreadMeta};
    let db=Database::new();
    let mut store=db.open();
    let thread=|encrypted|ThreadMeta {thread_id:THREAD.into(),kind:if encrypted {15} else {1},encrypted,name:None,
        last_activity_ms:100,unread_count:None,has_messages:false};
    store.upsert_threads(ME,&[thread(false)]).unwrap();
    add(&mut store,&[message("a","peer","first",100)]);
    let apply=|store:&mut InboxStore,ver,text,original|store.apply_plain_edits(ME,&[PlainEdit {message_id:"a",text,version:ver,original}]).unwrap();
    assert_eq!(apply(&mut store,1,"ignored",Some((THREAD,"other"))),0);
    assert_eq!(apply(&mut store,1,"ignored",Some(("other","peer"))),0);
    assert_eq!(apply(&mut store,1,"second",Some((THREAD,"peer"))),1);
    drop(store);
    let mut store=db.open();
    assert_eq!(apply(&mut store,3,"last",None),1);
    assert_eq!(apply(&mut store,2,"stale",None),0);
    assert_eq!(store.message("a").unwrap().unwrap().body,"last");
    assert!(store.message_detail("a").unwrap().edited);
    store.upsert_threads(ME,&[thread(true)]).unwrap();
    assert_eq!(apply(&mut store,4,"ignored",None),0);
    assert_eq!(store.message("a").unwrap().unwrap().body,"last");
}

#[test]
fn reaction_people_page_by_sender_and_keep_the_viewers_less_common_choice() {
    use messenger_core::sqlite::inbox::REACTION_PAGE;
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("a", "alice", "fixture", 1)]);
    let choices = ["🐤", "🐦", "🦋", "🐌", "🐰", "🦑", "🐕", "🐈", "🐠"];
    let changes: Vec<_> = (0..105).map(|i|InboxChange::Reaction {
        message_id:"a".into(),sender_id: format!("r{i:03}"),emoji: choices[i%choices.len()].into(),
        timestamp_ms: i as u64,
    }).collect();
    store.apply_changes(ME,&changes).unwrap();
    react(&mut store,"a",ME,"🍊",120);
    let detail = store.message_detail("a").unwrap();
    assert_eq!(detail.my_reaction.as_deref(),Some("🍊"));
    assert_eq!(detail.reactions.len(),8);
    assert!(!detail.reaction_summary().contains("🍊"));
    let mut reader=InboxReader::default();
    let first = reader.reaction_people(&db.path(),ME,THREAD,"a",None,None).unwrap();
    assert_eq!(first.len(),REACTION_PAGE+1);
    // The viewer leads the first page, whatever their ID sorts after, and is not met again.
    assert_eq!((first[0].id.as_str(),first[0].emoji.as_str()),(ME,"🍊"));
    assert!(first[1..].iter().all(|p| p.id != ME));
    assert_eq!(first[1].id,"r000");
    let boundary=&first[REACTION_PAGE-1].id;
    react(&mut store,"a",boundary,"",130);
    let next=reader.reaction_people(&db.path(),ME,THREAD,"a",Some(boundary),None).unwrap();
    assert_eq!(next[0].id,first[REACTION_PAGE].id);
    assert!(next.iter().all(|p| p.id != ME));
    let last=reader.reaction_people(&db.path(),ME,THREAD,"a",Some(&next[REACTION_PAGE-1].id),None).unwrap();
    assert_eq!(last.len(),6);
    assert!(last.iter().all(|p| p.id != ME));
    let mine=reader.reaction_people(&db.path(),ME,THREAD,"a",None,Some("🍊")).unwrap();
    assert_eq!(mine.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(),[ME]);
    let others=reader.reaction_people(&db.path(),ME,THREAD,"a",None,Some("🐤")).unwrap();
    assert!(others.iter().all(|p| p.id != ME));
    assert!(reader.reaction_people(&db.path(),ME,"wrong","a",None,None).unwrap().is_empty());
    assert!(reader.reaction_people(&db.path(),"wrong",THREAD,"a",None,None).is_err());
    react(&mut store,"a",ME,"",140);
    assert!(store.message_detail("a").unwrap().my_reaction.is_none());
    store.apply_unsend(ME,"a","alice").unwrap();
    assert!(reader.reaction_people(&db.path(),ME,THREAD,"a",None,None).unwrap().is_empty());
}

#[test]
fn quoted_media_uses_the_same_current_label_in_history_and_drafts() {
    use messenger_core::sqlite::inbox::ReplyLink;
    let db=Database::new();
    let mut store=db.open();
    let mut reader=InboxReader::default();
    for (n, (kind, label)) in [
        (MessageKind::Image,"📷 Photo"),(MessageKind::Video,"🎥 Video"),
        (MessageKind::Voice,"🎤 Voice message"),(MessageKind::Audio,"🎵 Audio"),
        (MessageKind::Document,"📄 File"),(MessageKind::Sticker,"Sticker"),
        (MessageKind::Other,"📎 Attachment"),
    ].into_iter().enumerate() {
        let id=format!("item-{n}");
        let reply=format!("reply-{n}");
        let caption=if n%2==0 {"caption"} else {""};
        let expected=if caption.is_empty(){label.to_owned()}else{format!("{label}\n{caption}")};
        store.insert_attachment(ME,&message(&id,"sender",caption,1),kind).unwrap();
        store.insert_attachment(ME,&message(&reply,"writer","",2),MessageKind::Voice).unwrap();
        store.link_replies(ME,&[ReplyLink{thread_id:THREAD.into(),message_id:reply.clone(),target_id:id.clone()}]).unwrap();
        assert_eq!(store.message_detail(&reply).unwrap().reply.unwrap().excerpt,expected);
        assert_eq!(reader.reply_excerpt(&db.path(),ME,THREAD,&id).unwrap().unwrap(),expected);
        store.apply_unsend(ME,&id,"sender").unwrap();
        assert!(reader.reply_excerpt(&db.path(),ME,THREAD,&id).unwrap().is_none());
        assert!(store.message_detail(&reply).unwrap().reply.is_none());
    }
}

#[test]
fn sticker_tray_uses_only_saved_live_sources_and_filters_before_limiting() {
    use messenger_core::sqlite::inbox::{ThreadMeta,PlainRemoval};
    let db=Database::new();
    let mut store=db.open();
    let meta=|id:&str,kind,encrypted|ThreadMeta{thread_id:id.into(),name:None,kind,encrypted,last_activity_ms:0,
        unread_count:None,has_messages:false};
    store.upsert_threads(ME,&[meta(THREAD,15,true),meta("1",1,false),meta("2",0,false)]).unwrap();
    let item=|id:&str,thread:&str,at|InboxMessage{thread_id:thread.into(),..message(id,"alice","",at)};
    let mut updates=Vec::new();
    for i in 0..125 {
        updates.push(InboxChange::Attachment{message:item(&format!("item-{i:03}"),THREAD,100+i/2),kind:MessageKind::Sticker});
    }
    for (id,thread,kind) in [("one","1",MessageKind::Sticker),("blocked","2",MessageKind::Sticker),("other","3",MessageKind::Sticker),
        ("picture","1",MessageKind::Image),("gone","1",MessageKind::Sticker)] {
        updates.push(InboxChange::Attachment{message:item(id,thread,5),kind});
    }
    store.apply_changes(ME,&updates).unwrap();
    store.apply_unsend(ME,"gone","alice").unwrap();
    let mut reader=InboxReader::default();
    let pins=vec![(THREAD.to_owned(),"item-002".into()),("1".into(),"gone".into()),("2".into(),"one".into())];
    for indexed in [false,true] {
        if indexed {
            assert!(store.prepare_stickers("other").is_err());
            store.prepare_notifications(ME).unwrap();
            store.prepare_stickers(ME).unwrap();
            store.prepare_stickers(ME).unwrap();
        }
        let rows=reader.sticker_refs(&db.path(),ME,false,&pins).unwrap();
        assert_eq!(rows.len(),97);
        assert_eq!(rows[0].id,"item-002");
        assert!(rows[0].encrypted);
        assert_eq!(rows[1].id,"item-124");
        assert_eq!(rows[2].id,"item-123");
        let catalog=reader.sticker_refs(&db.path(),ME,true,&pins).unwrap();
        assert_eq!(catalog.len(),1);
        assert_eq!(catalog[0].id,"one");
        assert!(!catalog[0].encrypted);
    }
    store.remove_plain(ME,&[PlainRemoval::Message{thread:"1",id:"one"}]).unwrap();
    assert!(reader.sticker_refs(&db.path(),ME,true,&pins).unwrap().is_empty());
    assert!(reader.sticker_refs(&db.path(),"wrong",false,&[]).is_err());
    assert!(reader.sticker_refs(&db.path(),ME,false,&vec![("a".into(),"b".into());25]).is_err());
}

#[test]
fn a_group_message_names_the_members_who_read_it() {
    use messenger_core::sqlite::inbox::{ContactName, GroupRead, ParticipantChange, ThreadMeta};
    for (kind, encrypted) in [(16, true), (2, false)] {
        let db = Database::new();
        let mut store = db.open();
        store.upsert_threads(ME, &[ThreadMeta { thread_id: THREAD.into(), kind, encrypted, name: None, last_activity_ms: 1000,
            unread_count: None, has_messages: false }]).unwrap();
        let join = |id: &str| ParticipantChange::Add { thread_id: THREAD.into(), contact_id: id.into() };
        store.apply_participants(ME, &[join(ME), join("a"), join("b"), join("c"), join("d"), join("e")]).unwrap();
        let named = |id: &str, name: &str| ContactName { contact_id: id.into(), name: Some(name.into()) };
        store.upsert_contacts(ME, &[named("a", "Ada"), named("b", "Bo"), named("c", "Cy"), named("d", "Di")]).unwrap();
        add(&mut store, &[message("old", ME, "one", 1000), message("new", ME, "two", 2000), message("theirs", "a", "three", 900)]);
        let line = |store: &InboxStore, id: &str| store.message_detail(id).unwrap().seen_by;
        let read = |contact: &str, through_ms| GroupRead { thread: THREAD.into(), contact: contact.into(), through_ms };

        // Read up to the older message only: our newest is still unread.
        assert_eq!(store.note_group_reads(ME, &[read("a", 1500)]).unwrap(), 1);
        assert_eq!((line(&store, "old").as_deref(), line(&store, "new")), (Some("Seen by Ada"), None));
        assert_eq!(store.note_group_reads(ME, &[read("a", 2000)]).unwrap(), 1);
        assert_eq!(line(&store, "new").as_deref(), Some("Seen by Ada"));
        // Positions never move back; strangers, ourselves and other chats are ignored.
        assert_eq!(store.note_group_reads(ME, &[read("a", 1000), read("stranger", 3000), read(ME, 3000)]).unwrap(), 0);
        let elsewhere = GroupRead { thread: "elsewhere".into(), ..read("a", 3000) };
        assert_eq!(store.note_group_reads(ME, &[elsewhere]).unwrap(), 0);
        // A receipt that names messages counts only our own in this chat.
        assert!(!store.note_group_read_ids(ME, THREAD, "b", &["theirs".into(), "missing".into()]).unwrap());
        assert!(store.note_group_read_ids(ME, THREAD, "b", &["old".into(), "new".into()]).unwrap());
        assert_eq!(line(&store, "new").as_deref(), Some("Seen by Ada and Bo"));
        // Someone without a saved name is counted, not named by an id.
        store.note_group_reads(ME, &[read("e", 2100)]).unwrap();
        assert_eq!(line(&store, "new").as_deref(), Some("Seen by Ada, Bo and 1 other"));
        store.note_group_reads(ME, &[read("c", 2200)]).unwrap();
        assert_eq!(line(&store, "new").as_deref(), Some("Seen by Ada, Bo, Cy and 1 other"));
        store.note_group_reads(ME, &[read("d", 2200)]).unwrap();
        drop(store);
        let mut store = db.open();
        assert_eq!(line(&store, "new").as_deref(), Some("Seen by everyone"));
        // An older message of ours was read too; someone else's carries no line.
        assert_eq!(line(&store, "old").as_deref(), Some("Seen by everyone"));
        assert_eq!(line(&store, "theirs"), None);
        // Someone who left no longer counts, and a newer or withdrawn message starts over.
        store.apply_participants(ME, &[ParticipantChange::Remove { thread_id: THREAD.into(), contact_id: "a".into() }, join("f")]).unwrap();
        assert_eq!(line(&store, "new").as_deref(), Some("Seen by Bo, Cy, Di and 1 other"));
        // One named reader and someone without a saved name.
        let leave = |id: &str| ParticipantChange::Remove { thread_id: THREAD.into(), contact_id: id.into() };
        store.apply_participants(ME, &[leave("c"), leave("d")]).unwrap();
        assert_eq!(line(&store, "new").as_deref(), Some("Seen by Bo, 1 more"));
        store.apply_unsend(ME, "new", ME).unwrap();
        assert_eq!(line(&store, "new"), None);
        assert!(store.note_group_reads("wrong", &[read("b", 9000)]).is_err());
    }
}

#[test]
fn a_one_to_one_chat_has_no_group_readers() {
    use messenger_core::sqlite::inbox::{GroupRead, ParticipantChange, ThreadMeta};
    let db = Database::new();
    let mut store = db.open();
    store.upsert_threads(ME, &[ThreadMeta { thread_id: THREAD.into(), kind: 1, encrypted: false, name: None, last_activity_ms: 1000,
        unread_count: None, has_messages: false }]).unwrap();
    let join = |id: &str| ParticipantChange::Add { thread_id: THREAD.into(), contact_id: id.into() };
    store.apply_participants(ME, &[join(ME), join("a")]).unwrap();
    add(&mut store, &[message("m", ME, "one", 1000)]);
    let read = GroupRead { thread: THREAD.into(), contact: "a".into(), through_ms: 1000 };
    assert_eq!(store.note_group_reads(ME, &[read]).unwrap(), 0);
    assert_eq!(store.message_detail("m").unwrap().seen_by, None);
}

#[test]
fn a_quoted_original_names_its_sender_by_nickname_then_saved_name() {
    use messenger_core::sqlite::inbox::{ContactName, ParticipantChange, ReplyLink};
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("one","ada","first",1000), message("two","bo","second",1001), message("three","cy","third",1002),
        message("r1","me","a",2000), message("r2","me","b",2001), message("r3","me","c",2002), message("r4","me","d",2003)]);
    let link = |id:&str,target:&str| ReplyLink {thread_id:THREAD.into(),message_id:id.into(),target_id:target.into()};
    store.link_replies(ME,&[link("r1","one"),link("r2","two"),link("r3","three"),link("r4","one")]).unwrap();
    let ids = ["r1","r2","r3","r4"];
    // Nobody is known yet: the ID stays, and no name is made up.
    assert!(detail(&db.path(),&ids).values().all(|d| d.reply.as_ref().unwrap().sender_name.is_none()));
    let named = |id:&str,name:&str| ContactName {contact_id:id.into(),name:Some(name.into())};
    store.upsert_contacts(ME,&[named("ada","Ada"),named("bo","Bo")]).unwrap();
    let join = |id:&str| ParticipantChange::Add {thread_id:THREAD.into(),contact_id:id.into()};
    store.apply_participants(ME,&[join("ada"),join("bo"),
        ParticipantChange::Nickname {thread_id:THREAD.into(),contact_id:"bo".into(),name:Some("Captain".into())}]).unwrap();
    let shown = detail(&db.path(),&ids);
    let name = |id:&str| shown[id].reply.as_ref().unwrap().sender_name.clone();
    assert_eq!(name("r1").as_deref(),Some("Ada"));
    assert_eq!(name("r2").as_deref(),Some("Captain"));
    assert_eq!(name("r3"),None);
    assert_eq!(name("r4").as_deref(),Some("Ada"));
}

#[test]
fn reaction_counts_and_people_with_one_emoji() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, &[message("a", "alice", "fixture", 1)]);
    for n in 0..5 {
        react(&mut store, "a", &format!("p{n}"), if n < 2 { "x" } else { "y" }, n);
    }
    let mut reader = InboxReader::default();
    let counts = reader.reaction_counts(&db.path(), ME, THREAD, "a").unwrap();
    assert_eq!(counts.total, 5);
    assert_eq!(counts.emoji, [("y".to_string(), 3), ("x".to_string(), 2)]);
    let only = reader.reaction_people(&db.path(), ME, THREAD, "a", None, Some("x")).unwrap();
    assert_eq!(only.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p0", "p1"]);
    let next = reader.reaction_people(&db.path(), ME, THREAD, "a", Some("p0"), Some("x")).unwrap();
    assert_eq!(next.len(), 1);
    assert!(reader.reaction_people(&db.path(), ME, THREAD, "a", None, Some("z")).unwrap().is_empty());
    let other = reader.reaction_counts(&db.path(), ME, "wrong", "a").unwrap();
    assert!(other.total == 0 && other.emoji.is_empty());
}

fn chat(store: &mut InboxStore, kind: i64, members: &[&str]) {
    use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
    store.upsert_threads(ME, &[ThreadMeta { thread_id: THREAD.into(), kind, encrypted: kind >= 15, name: None,
        last_activity_ms: 1000, unread_count: None, has_messages: false }]).unwrap();
    let joins: Vec<_> = std::iter::once(ME).chain(members.iter().copied())
        .map(|id| ParticipantChange::Add { thread_id: THREAD.into(), contact_id: id.into() }).collect();
    store.apply_participants(ME, &joins).unwrap();
}

/// How far each message of `ids` got: nothing, delivered or seen.
fn states(store: &InboxStore, ids: &[&str]) -> Vec<&'static str> {
    ids.iter().map(|id| {
        let detail = store.message_detail(id).unwrap();
        assert!(!detail.seen || detail.delivered, "seen implies delivered");
        if detail.seen { "seen" } else if detail.delivered { "delivered" } else { "-" }
    }).collect()
}

fn mark(contact: &str, through_ms: i64) -> messenger_core::sqlite::inbox::GroupRead {
    messenger_core::sqlite::inbox::GroupRead { thread: THREAD.into(), contact: contact.into(), through_ms }
}

fn who(store: &InboxStore, id: &str) -> (Vec<String>, u32) {
    let detail = store.message_detail(id).unwrap();
    (detail.readers.into_iter().map(|r| r.contact_id).collect(), detail.more_readers)
}

#[test]
fn a_plain_delivery_position_covers_what_is_at_or_before_it_and_never_moves_back() {
    use messenger_core::sqlite::inbox::{GroupRead, ParticipantChange};
    for kind in [1, 2] {
        let db = Database::new();
        let mut store = db.open();
        chat(&mut store, kind, &["a", "b"]);
        // Before any message is saved, so a position that comes first is not lost.
        assert_eq!(store.note_delivery(ME, &[mark("a", 2000)]).unwrap(), 1);
        add(&mut store, &[message("one", ME, "x", 1000), message("two", ME, "x", 2000), message("three", ME, "x", 2001),
            message("theirs", "a", "x", 500)]);
        assert_eq!(states(&store, &["one", "two", "three", "theirs"]), ["delivered", "delivered", "-", "-"]);
        let elsewhere = GroupRead { thread: "elsewhere".into(), ..mark("a", 9000) };
        // Backwards, a stranger, ourselves, another chat and no time change nothing.
        assert_eq!(store.note_delivery(ME, &[mark("a", 1000), mark("stranger", 9000), mark(ME, 9000), elsewhere,
            mark("b", 0)]).unwrap(), 0);
        assert_eq!(states(&store, &["two", "three"]), ["delivered", "-"]);
        assert_eq!(store.note_delivery(ME, &[mark("b", 2001)]).unwrap(), 1);
        // Leaving the chat does not undo a delivery.
        store.apply_participants(ME, &[ParticipantChange::Remove { thread_id: THREAD.into(), contact_id: "b".into() }]).unwrap();
        drop(store);
        let mut store = db.open();
        assert_eq!(states(&store, &["one", "three"]), ["delivered", "delivered"]);
        store.apply_unsend(ME, "one", ME).unwrap();
        assert_eq!(states(&store, &["one"]), ["-"]);
        assert!(store.note_delivery("wrong", &[mark("a", 3000)]).is_err());
        assert!(store.note_delivery(ME, &vec![0; 2001].iter().map(|_| mark("a", 1)).collect::<Vec<_>>()).is_err());
    }
    // An encrypted chat takes no position.
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, 15, &["a"]);
    add(&mut store, &[message("one", ME, "x", 1000)]);
    assert_eq!(store.note_delivery(ME, &[mark("a", 5000)]).unwrap(), 0);
    assert_eq!(states(&store, &["one"]), ["-"]);
}

#[test]
fn an_encrypted_delivery_receipt_marks_only_the_messages_it_names() {
    for (kind, group) in [(15, None), (16, Some(THREAD))] {
        let db = Database::new();
        let mut store = db.open();
        let members: &[&str] = if kind == 15 { &["a"] } else { &["a", "b"] };
        chat(&mut store, kind, members);
        add(&mut store, &[message("one", ME, "x", 1000), message("two", ME, "x", 2000), message("theirs", "a", "x", 500)]);
        let ids = |list: &[&str]| list.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        // A stranger, ourselves, someone else's message and an unknown one.
        assert!(!store.note_delivered(ME, group, "stranger", &ids(&["two"])).unwrap());
        assert!(!store.note_delivered(ME, group, ME, &ids(&["two"])).unwrap());
        assert!(!store.note_delivered(ME, group, "a", &ids(&["theirs", "missing"])).unwrap());
        // A receipt from the other kind of chat, or from another group, is about something else.
        assert!(!store.note_delivered(ME, if group.is_some() { None } else { Some(THREAD) }, "a", &ids(&["two"])).unwrap());
        assert!(!store.note_delivered(ME, Some("elsewhere"), "a", &ids(&["two"])).unwrap());
        let many: Vec<_> = (0..51).map(|_| "two".to_string()).collect();
        assert!(!store.note_delivered(ME, group, "a", &many).unwrap());
        assert!(!store.note_delivered(ME, group, "a", &[]).unwrap());
        assert_eq!(states(&store, &["one", "two"]), ["-", "-"]);
        assert!(store.note_delivered(ME, group, "a", &ids(&["missing", "two"])).unwrap());
        assert!(!store.note_delivered(ME, group, "a", &ids(&["two"])).unwrap());
        // The newer one arriving says nothing about the older one.
        assert_eq!(states(&store, &["one", "two", "theirs"]), ["-", "delivered", "-"]);
        drop(store);
        let mut store = db.open();
        assert_eq!(states(&store, &["two"]), ["delivered"]);
        assert!(store.remove_local(ME, THREAD, "two").unwrap());
        let count: i64 = Connection::open(db.path()).unwrap().query_row("SELECT count(*) FROM inbox_delivered", [], |r| r.get(0)).unwrap();
        assert_eq!(count, 0, "a removed message leaves nothing behind");
    }
}

#[test]
fn one_to_one_seen_stays_on_the_newest_message_they_read() {
    use messenger_core::sqlite::inbox::Receipt;
    for kind in [1, 15] {
        let db = Database::new();
        let mut store = db.open();
        chat(&mut store, kind, &["peer"]);
        add(&mut store, &[message("one", ME, "x", 1000), message("two", ME, "x", 2000), message("three", ME, "x", 3000)]);
        let read = |store: &mut InboxStore, id: &str, at| {
            let ids = vec![id.to_string()];
            let receipt = if kind == 15 { Receipt::Encrypted { contact: "peer", ids: &ids } }
                else { Receipt::Plain { thread: THREAD, contact: "peer", through_ms: at } };
            store.note_seen(ME, receipt).unwrap()
        };
        // Read after a newer one was already sent.
        assert!(read(&mut store, "two", 2000));
        assert_eq!(states(&store, &["one", "two", "three"]), ["seen", "seen", "-"]);
        assert_eq!(who(&store, "two"), (vec!["peer".to_string()], 0));
        assert_eq!(who(&store, "one"), (vec![], 0));
        assert_eq!(store.message_detail("two").unwrap().seen_by, None);
        // An older receipt does not take the marker back.
        assert!(!read(&mut store, "one", 1000));
        assert_eq!(who(&store, "two").0, ["peer"]);
        assert!(read(&mut store, "three", 3000));
        assert_eq!((who(&store, "two").0.len(), who(&store, "three").0.len()), (0, 1));
    }
}

#[test]
fn whoever_answers_has_read_what_came_before_without_a_receipt() {
    for kind in [1, 2, 15, 16] {
        let db = Database::new();
        let mut store = db.open();
        chat(&mut store, kind, if kind == 1 || kind == 15 { &["peer"] } else { &["peer", "other"] });
        add(&mut store, &[message("one", ME, "x", 1000), message("two", ME, "x", 2000), message("answer", "peer", "x", 3000),
            message("same", ME, "x", 3000), message("three", ME, "x", 4000)]);
        assert_eq!(states(&store, &["one", "two", "same", "three"]), ["seen", "seen", "-", "-"], "kind {kind}");
        // Their picture goes down to what they wrote, and not to ours of the same second.
        assert_eq!(who(&store, "answer"), (vec!["peer".to_string()], 0));
        assert_eq!((who(&store, "two").0.len(), who(&store, "same").0.len()), (0, 0));
        assert_eq!(store.message_detail("two").unwrap().seen_by.is_some(), kind == 2 || kind == 16);
        // Someone who is not in the chat, as after leaving a group, says nothing.
        add(&mut store, &[message("gone", "stranger", "x", 5000)]);
        assert_eq!(states(&store, &["three"]), ["-"]);
    }
}

#[test]
fn a_group_reader_is_shown_under_the_last_message_they_read_whoever_sent_it() {
    use messenger_core::sqlite::inbox::{ContactName, GroupRead};
    for kind in [2, 16] {
        let db = Database::new();
        let mut store = db.open();
        chat(&mut store, kind, &["a", "b", "c", "d", "e", "f"]);
        store.upsert_contacts(ME, &[ContactName { contact_id: "a".into(), name: Some("Ada".into()) }]).unwrap();
        add(&mut store, &[message("one", ME, "x", 1000), message("two", ME, "x", 2000), message("theirs", "a", "x", 2500),
            message("three", ME, "x", 3000)]);
        let read = |who: &str, at| -> GroupRead { mark(who, at) };
        store.note_group_reads(ME, &[read("a", 2700), read("b", 1000), read("c", 500)]).unwrap();
        assert_eq!(states(&store, &["one", "two", "three"]), ["seen", "seen", "-"]);
        // Ada read past their own message, which carries the picture. It says nothing else about it.
        assert_eq!(who(&store, "theirs"), (vec!["a".to_string()], 0));
        assert_eq!(states(&store, &["theirs"]), ["-"]);
        assert_eq!(store.message_detail("theirs").unwrap().seen_by, None);
        assert_eq!(who(&store, "two"), (vec![], 0));
        assert_eq!(who(&store, "one"), (vec!["b".to_string()], 0));
        assert_eq!(store.message_detail("theirs").unwrap().readers[0].name.as_deref(), Some("Ada"));
        assert_eq!(store.message_detail("one").unwrap().seen_by.as_deref(), Some("Seen by Ada, 1 more"));
        // A reader's newer message is not loaded on an older page, and they are not drawn there.
        let shown = detail(&db.path(), &["one"]);
        assert_eq!(shown["one"].readers.iter().map(|r| r.contact_id.as_str()).collect::<Vec<_>>(), ["b"]);
        // More than a few: the first readers, then a count.
        store.note_group_reads(ME, &[read("b", 3000), read("c", 3100), read("d", 3200), read("e", 3300), read("a", 3400)]).unwrap();
        assert_eq!(who(&store, "three"), (vec!["b".to_string(), "c".into(), "d".into()], 2));
        assert_eq!((who(&store, "two").0.len(), who(&store, "one").0.len()), (0, 0));
        // The chat's row says the same of our newest message, and nothing once another's is newest.
        let row = || InboxReader::default().thread_summaries_page(&db.path(), ME, None, 10).unwrap().rows.remove(0)
            .latest.unwrap().reached.map(|d| (d.seen, d.readers.len(), d.more_readers));
        assert_eq!(row(), Some((true, 3, 2)));
        // A withdrawn message carries nobody; they go back to the one before it.
        store.apply_unsend(ME, "three", ME).unwrap();
        assert_eq!(who(&store, "theirs").0.len(), 3);
        assert_eq!(who(&store, "three"), (vec![], 0));
        assert_eq!(row(), None);
        add(&mut store, &[message("four", "a", "x", 4000)]);
        assert_eq!(row(), None);
        // Another member's newest message carries everyone who read it, and whoever wrote it.
        store.note_group_reads(ME, &[read("b", 4000), read("c", 4100)]).unwrap();
        assert_eq!(who(&store, "four"), (vec!["a".to_string(), "b".into(), "c".into()], 0));
        assert_eq!(row(), None, "a chat's row marks only our own newest message");
    }
}

#[test]
fn a_chat_row_tells_a_reaction_to_ours_when_nothing_is_newer() {
    use messenger_core::sqlite::inbox::ContactName;
    let db = Database::new();
    let mut store = db.open();
    chat(&mut store, 2, &["a", "b"]);
    store.upsert_contacts(ME, &[ContactName { contact_id: "a".into(), name: Some("Ada".into()) }]).unwrap();
    add(&mut store, &[message("old", ME, "x", 1000), message("theirs", "a", "x", 2000), message("new", ME, "x", 3000)]);
    let row = || InboxReader::default().thread_summaries_page(&db.path(), ME, None, 10).unwrap().rows.remove(0)
        .latest.unwrap().reaction.map(|r| (r.emoji, r.sender_name));
    // An older one, one to somebody else's message and our own.
    react(&mut store, "old", "a", "A", 2500);
    react(&mut store, "theirs", "b", "B", 9000);
    react(&mut store, "new", ME, "C", 9000);
    assert_eq!(row(), None);
    // A synced one to the newest message carries that message's time.
    react(&mut store, "new", "b", "D", 3000);
    assert_eq!(row(), Some(("D".into(), None)));
    // A later one to an older message.
    react(&mut store, "old", "a", "E", 3500);
    assert_eq!(row(), Some(("E".into(), Some("Ada".into()))));
    add(&mut store, &[message("last", "a", "x", 4000)]);
    assert_eq!(row(), None);
}

#[test]
fn a_store_without_the_delivery_tables_is_read_and_then_migrated() {
    let db = Database::new();
    {
        let mut store = db.open();
        chat(&mut store, 16, &["a"]);
        add(&mut store, &[message("one", ME, "synthetic", 1000)]);
        store.note_group_reads(ME, &[mark("a", 1000)]).unwrap();
    }
    Connection::open(db.path()).unwrap().execute_batch("DROP TABLE inbox_delivery; DROP TABLE inbox_delivered").unwrap();
    // The read-only reader opens first and migrates nothing.
    assert!(detail(&db.path(), &["one"])["one"].seen);
    let tables = || Connection::open(db.path()).unwrap().query_row::<i64, _, _>(
        "SELECT count(*) FROM sqlite_schema WHERE name IN ('inbox_delivery','inbox_delivered')", [], |r| r.get(0)).unwrap();
    assert_eq!(tables(), 0);
    let store = db.open();
    assert_eq!(tables(), 2);
    assert_eq!(store.message("one").unwrap().unwrap().body, "synthetic");
    assert!(store.message_detail("one").unwrap().seen);
}
