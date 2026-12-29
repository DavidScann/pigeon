#![cfg(feature = "sqlite")]
//! Mention spans in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    AfterMessage, AfterRow, ContactName, ConversationPage, InboxBatch, InboxMessage, InboxReader, InboxStore,
    MentionSpan, MessageMentions, PageRequest, ParticipantChange, PlainEdit, PlainRemoval, ReplyLink, ThreadMeta,
};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const ME: &str = "900";
const SAM: &str = "8";
const CHAT: &str = "42";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-mentions-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    fn open(&self) -> InboxStore {
        InboxStore::open(&self.path(), ME).unwrap()
    }
    fn sql(&self, sql: &str) {
        Connection::open(self.path()).unwrap().execute_batch(sql).unwrap();
    }
    fn count(&self, table: &str) -> i64 {
        Connection::open(self.path())
            .unwrap()
            .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
            .unwrap()
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A group (kind 2 or 16) of the account and one contact, holding one message from them.
fn seeded(db: &Database, kind: i64, body: &str) -> InboxStore {
    let mut store = db.open();
    store
        .upsert_threads(
            ME,
            &[ThreadMeta {
                thread_id: CHAT.into(),
                name: Some("Group".into()),
                kind,
                encrypted: kind == 16,
                last_activity_ms: 1,
                unread_count: None,
                has_messages: false,
            }],
        )
        .unwrap();
    let members: Vec<_> = [ME, SAM]
        .map(|id| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() })
        .into();
    store.apply_participants(ME, &members).unwrap();
    store
        .upsert_contacts(ME, &[ContactName { contact_id: SAM.into(), name: Some("Sam Sample".into()) }])
        .unwrap();
    store
        .apply_batch(&InboxBatch {
            account: ME.into(),
            expected_checkpoint: None,
            next_checkpoint: "one".into(),
            messages: vec![InboxMessage {
                id: "mid.1".into(),
                thread_id: CHAT.into(),
                sender_id: SAM.into(),
                body: body.into(),
                timestamp_ms: 10,
            }],
        })
        .unwrap();
    store
}

fn span(offset: u32, length: u32, target: &str) -> MentionSpan {
    MentionSpan { offset, length, target: target.into() }
}

fn save(store: &mut InboxStore, spans: Vec<MentionSpan>) -> usize {
    store
        .store_mentions(ME, &[MessageMentions { thread_id: CHAT.into(), message_id: "mid.1".into(), spans }])
        .unwrap()
}

fn page(db: &Database) -> ConversationPage {
    InboxReader::default()
        .conversation_page(&db.path(), ME, PageRequest::History(CHAT), None, 10)
        .unwrap()
}

fn shown(db: &Database) -> (String, Vec<(u32, u32)>) {
    let page = page(db);
    let body = page.page.received.messages[0].body.clone();
    (body, page.details.get("mid.1").map(|d| d.mentions.clone()).unwrap_or_default())
}

fn notice(db: &Database) -> String {
    InboxReader::default()
        .incoming_after(&db.path(), ME, AfterMessage { timestamp_ms: 0, id: "" }, ME, 5)
        .unwrap()
        .remove(0)
        .body
}

#[test]
fn only_spans_that_fit_are_kept_and_shown() {
    let db = Database::new();
    let body = "👋 @Ana and @Bo";
    let mut store = seeded(&db, 2, body);
    let spans = vec![
        span(3, 4, "7"),
        span(5, 4, "7"),   // overlaps the first
        span(1, 3, "7"),   // splits the emoji
        span(12, 9, "7"),  // past the end
        span(12, 3, ""),
    ];
    assert_eq!(save(&mut store, spans.clone()), 1);
    assert_eq!(save(&mut store, spans), 0, "a repeat changes nothing");
    assert_eq!(shown(&db), (body.into(), vec![(3, 4), (12, 3)]));
    assert_eq!(page(&db).details["mid.1"].mentioned, ["7", ""], "whom each names, nobody in particular for everyone");
    // A damaged row is ignored; the text always shows.
    db.sql("UPDATE inbox_mentions SET length_units=500 WHERE offset_units=3");
    assert_eq!(shown(&db), (body.into(), vec![(12, 3)]));
    assert_eq!(page(&db).details["mid.1"].mentioned, [""]);
    // Nothing is stored for a message that is not in that chat.
    let elsewhere = MessageMentions { thread_id: "43".into(), message_id: "mid.1".into(), spans: vec![span(0, 2, "")] };
    assert_eq!(store.store_mentions(ME, &[elsewhere]).unwrap(), 0);
    assert!(store.store_mentions("other", &[]).is_err());
}

#[test]
fn an_edited_unsent_or_removed_message_loses_its_mentions() {
    let db = Database::new();
    let mut store = seeded(&db, 2, "@Ana hi");
    assert_eq!(save(&mut store, vec![span(0, 4, "7")]), 1);
    let edit = PlainEdit { message_id: "mid.1", version: 1, text: "@Ana hi again", original: None };
    assert_eq!(store.apply_plain_edits(ME, &[edit]).unwrap(), 1);
    assert_eq!(shown(&db), ("@Ana hi again".into(), vec![]));
    assert_eq!(save(&mut store, vec![span(0, 4, "7")]), 0, "old spans are not saved over an edit");
    store.remove_plain(ME, &[PlainRemoval::Message { thread: CHAT, id: "mid.1" }]).unwrap();
    assert_eq!(db.count("inbox_mentions"), 0);

    let db = Database::new();
    let mut store = seeded(&db, 2, "@Ana hi");
    save(&mut store, vec![span(0, 4, "7")]);
    store.remove_plain(ME, &[PlainRemoval::Thread { thread: CHAT }]).unwrap();
    assert_eq!(db.count("inbox_mentions"), 0);
}

#[test]
fn stored_identifiers_in_an_encrypted_message_show_as_names() {
    let db = Database::new();
    // "@8@msgr" is seven units, "@8" two.
    let mut store = seeded(&db, 16, "👋 @8@msgr and @8!");
    save(&mut store, vec![span(3, 7, SAM), span(15, 2, SAM)]);
    assert_eq!(shown(&db), ("👋 @Sam Sample and @Sam Sample!".into(), vec![(3, 11), (19, 11)]));
    assert_eq!(notice(&db), "👋 @Sam Sample and @Sam Sample!");
    // The saved text is untouched.
    assert_eq!(store.message("mid.1").unwrap().unwrap().body, "👋 @8@msgr and @8!");
}

#[test]
fn list_previews_and_quotes_show_names_too() {
    let db = Database::new();
    let mut store = seeded(&db, 16, "hi @8@msgr!");
    save(&mut store, vec![span(3, 7, SAM)]);
    let mut reader = InboxReader::default();
    let head = |reader: &mut InboxReader| {
        reader.thread_summaries_page(&db.path(), ME, None, 5).unwrap().rows.remove(0).latest.unwrap().excerpt
    };
    assert_eq!(head(&mut reader), "hi @Sam Sample!");
    assert_eq!(reader.reply_excerpt(&db.path(), ME, CHAT, "mid.1").unwrap().as_deref(), Some("hi @Sam Sample!"));
    store
        .apply_batch(&InboxBatch {
            account: ME.into(),
            expected_checkpoint: Some("one".into()),
            next_checkpoint: "two".into(),
            messages: vec![InboxMessage {
                id: "mid.2".into(),
                thread_id: CHAT.into(),
                sender_id: ME.into(),
                body: "mail a@8.example".into(),
                timestamp_ms: 11,
            }],
        })
        .unwrap();
    store
        .link_replies(ME, &[ReplyLink { message_id: "mid.2".into(), thread_id: CHAT.into(), target_id: "mid.1".into() }])
        .unwrap();
    let page = page(&db);
    assert_eq!(page.details["mid.2"].reply.as_ref().unwrap().excerpt, "hi @Sam Sample!");
    assert_eq!(head(&mut reader), "mail a@8.example", "text without a mention is left alone");
}

#[test]
fn a_notification_says_when_the_account_is_named_and_hidden_previews_say_nothing() {
    let db = Database::new();
    let mut store = seeded(&db, 2, "@Me look");
    save(&mut store, vec![span(0, 3, "")]);
    assert_eq!(notice(&db), "@Me look", "everyone is not a personal mention");
    save(&mut store, vec![span(0, 3, ME)]);
    assert_eq!(notice(&db), "Mentioned you: @Me look");
    let hidden = InboxReader::default()
        .notice_snapshot(&db.path(), ME, &[], AfterRow::default(), 5, false)
        .unwrap();
    assert_eq!(hidden.incoming[0].body, "");
}

#[test]
fn a_mention_is_only_allowed_for_members_of_a_group() {
    let db = Database::new();
    let store = seeded(&db, 2, "x");
    assert!(store.may_mention(ME, CHAT, &[SAM, ""]).unwrap());
    assert!(!store.may_mention(ME, CHAT, &[SAM, "7"]).unwrap());
    assert!(!store.may_mention(ME, CHAT, &[]).unwrap());
    assert!(!store.may_mention(ME, "43", &[SAM]).unwrap());
    db.sql("UPDATE inbox_threads SET kind=16");
    assert!(store.may_mention(ME, CHAT, &[SAM]).unwrap());
    assert!(!store.may_mention(ME, CHAT, &[""]).unwrap(), "everyone is for plain groups only");
    for one_to_one in [1, 15] {
        db.sql(&format!("UPDATE inbox_threads SET kind={one_to_one}"));
        assert!(!store.may_mention(ME, CHAT, &[SAM]).unwrap());
    }
}

#[test]
fn an_existing_inbox_gains_the_table_and_keeps_every_row() {
    let db = Database::new();
    drop(seeded(&db, 2, "@Ana hi"));
    db.sql("DROP TABLE inbox_mentions;");
    // A read before the upgrade shows the message unchanged.
    assert_eq!(shown(&db), ("@Ana hi".into(), vec![]));
    assert_eq!(notice(&db), "@Ana hi");
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!(db.count("inbox_mentions"), 0);
    assert_eq!((db.count("inbox_messages"), db.count("inbox_participants"), db.count("inbox_contacts")), (1, 2, 1));
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("one"));
    assert_eq!(save(&mut store, vec![span(0, 4, "7")]), 1);
    assert_eq!(shown(&db).1, vec![(0, 4)]);
    drop(store);
    let check: String = Connection::open(db.path())
        .unwrap()
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .unwrap();
    assert_eq!(check, "ok");
}
