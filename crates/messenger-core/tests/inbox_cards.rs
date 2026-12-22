#![cfg(feature = "sqlite")]
//! Link cards and shared posts in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    AfterMessage, ConversationPage, GalleryTab, InboxBatch, InboxMessage, InboxReader, InboxStore,
    MediaOutcome, MessageCard, MessageKind, PageRequest, PlainCard, PlainEdit, PlainRemoval, ThreadMeta,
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
const SEALED: &str = "43";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "messenger-cards-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    /// A plain chat and an encrypted one.
    fn open(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.path(), ME).unwrap();
        let meta = |id: &str, kind: i64| ThreadMeta {
            thread_id: id.into(),
            name: Some("Chat".into()),
            kind,
            encrypted: kind == 15,
            last_activity_ms: 1,
            unread_count: None,
            has_messages: false,
        };
        store.upsert_threads(ME, &[meta(CHAT, 1), meta(SEALED, 15)]).unwrap();
        store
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

fn message(thread: &str, id: &str, at: u64, body: &str) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: SAM.into(), body: body.into(), timestamp_ms: at }
}

fn card(title: &str, url: &str) -> MessageCard {
    MessageCard {
        title: title.into(),
        url: url.into(),
        host: if url.is_empty() { String::new() } else { "example.org".into() },
        count: 1,
        ..MessageCard::default()
    }
}

/// A card arriving with its message, when `original` is given.
fn plain(store: &mut InboxStore, original: Option<&InboxMessage>, id: &str, card: &MessageCard) -> MediaOutcome {
    let item = PlainCard { thread: CHAT, id, original, card, card_only: true };
    store.apply_plain_cards(ME, &[item]).unwrap().remove(0)
}

fn add(store: &mut InboxStore, id: &str, at: u64, body: &str, card: &MessageCard) {
    let original = message(CHAT, id, at, body);
    assert_eq!(plain(store, Some(&original), id, card), MediaOutcome::Inserted);
}

fn page(db: &Database, request: PageRequest<'_>) -> ConversationPage {
    InboxReader::default().conversation_page(&db.path(), ME, request, None, 20).unwrap()
}

fn saved(db: &Database, id: &str) -> Option<MessageCard> {
    page(db, PageRequest::History(CHAT)).details.get(id).and_then(|d| d.card.clone())
}

fn ids(page: &ConversationPage) -> Vec<String> {
    page.page.received.messages.iter().map(|m| m.id.clone()).collect()
}

fn preview(db: &Database) -> String {
    let rows = InboxReader::default().thread_summaries_page(&db.path(), ME, None, 10).unwrap().rows;
    rows.into_iter().find(|r| r.thread.thread_id == CHAT).unwrap().latest.unwrap().excerpt
}

fn notice(db: &Database, previews: bool) -> String {
    InboxReader::default()
        .notice_snapshot(&db.path(), ME, &[], AfterMessage { timestamp_ms: 0, id: "" }, 5, previews)
        .unwrap()
        .incoming
        .pop()
        .unwrap()
        .body
}

fn links(db: &Database) -> Vec<String> {
    let page = InboxReader::default().gallery(&db.path(), ME, CHAT, GalleryTab::Links, None, 20).unwrap();
    page.items.into_iter().map(|i| i.body).collect()
}

#[test]
fn late_and_repeated_cards_update_one_row_and_never_move_the_message() {
    let db = Database::new();
    let mut store = db.open();
    let first = card("Title", "");
    // Before its message: it waits.
    assert_eq!(plain(&mut store, None, "a", &first), MediaOutcome::Pending);
    add(&mut store, "a", 10, "", &first);
    add(&mut store, "b", 20, "later", &card("Other", "https://example.org/b"));
    let order = ids(&page(&db, PageRequest::History(CHAT)));
    let unread = |db: &Database| {
        let rows = InboxReader::default().thread_summaries_page(&db.path(), ME, None, 10).unwrap().rows;
        rows.into_iter().map(|r| (r.thread.thread_id, r.thread.unread_count, r.thread.last_activity_ms)).collect::<Vec<_>>()
    };
    let before = unread(&db);
    assert_eq!(plain(&mut store, Some(&message(CHAT, "a", 10, "")), "a", &first), MediaOutcome::Unchanged);
    assert_eq!(plain(&mut store, None, "a", &first), MediaOutcome::Unchanged);
    // A later record adds what was missing and keeps what it does not repeat.
    let mut fuller = card("", "https://example.org/a");
    fuller.subtitle = "About".into();
    fuller.picture = "https://scontent.fbcdn.net/synthetic".into();
    fuller.count = 3;
    assert_eq!(plain(&mut store, None, "a", &fuller), MediaOutcome::Updated);
    let now = saved(&db, "a").unwrap();
    assert_eq!((now.title.as_str(), now.subtitle.as_str(), now.count), ("Title", "About", 3));
    assert_eq!((now.url.as_str(), now.picture.is_empty()), ("https://example.org/a", false));
    assert_eq!(db.count("inbox_cards"), 2);
    assert_eq!(ids(&page(&db, PageRequest::History(CHAT))), order);
    assert_eq!(unread(&db), before);
}

#[test]
fn a_card_is_only_kept_for_the_plain_message_it_came_with() {
    let db = Database::new();
    let mut store = db.open();
    let one = card("Title", "https://example.org/");
    add(&mut store, "a", 10, "", &one);
    // Another author or time is not the same message.
    let mut forged = message(CHAT, "a", 10, "");
    forged.sender_id = "7".into();
    assert_eq!(plain(&mut store, Some(&forged), "a", &card("Forged", "")), MediaOutcome::Refused);
    // An encrypted chat takes no plain card.
    let secret = message(SEALED, "s", 10, "x");
    let item = PlainCard { thread: SEALED, id: "s", original: Some(&secret), card: &one, card_only: true };
    assert_eq!(store.apply_plain_cards(ME, &[item]).unwrap(), [MediaOutcome::Refused]);
    // A withdrawn message gets none, even one not yet seen.
    store.withdraw_plain(ME, &[(CHAT.into(), "gone".into())]).unwrap();
    assert_eq!(plain(&mut store, Some(&message(CHAT, "gone", 11, "")), "gone", &one), MediaOutcome::Refused);
    // Rows that do not fit are refused rather than cut.
    for bad in [
        MessageCard::default(),
        card("t", "ftp://example.org/"),
        MessageCard { host: "example.org".into(), ..card("t", "") },
        MessageCard { picture: "http://scontent.fbcdn.net/x".into(), ..card("t", "") },
        MessageCard { count: 0, ..card("t", "") },
        card(&"t".repeat(2_000), ""),
    ] {
        assert_eq!(plain(&mut store, Some(&message(CHAT, "z", 12, "")), "z", &bad), MediaOutcome::Refused);
    }
    assert_eq!(db.count("inbox_cards"), 1);
    assert!(!format!("{one:?}").contains("Title"));
    assert!(store.apply_plain_cards("1", &[]).is_err());
}

#[test]
fn a_message_saved_as_an_unknown_attachment_becomes_its_card() {
    let db = Database::new();
    let mut store = db.open();
    store.insert_attachment(ME, &message(CHAT, "a", 10, ""), MessageKind::Other).unwrap();
    assert_eq!(plain(&mut store, Some(&message(CHAT, "a", 10, "")), "a", &card("Title", "")), MediaOutcome::Updated);
    let shown = page(&db, PageRequest::History(CHAT));
    assert_eq!(shown.details["a"].kind, MessageKind::Text);
    // Beside a photo the kind stays.
    store.insert_attachment(ME, &message(CHAT, "p", 11, ""), MessageKind::Image).unwrap();
    let one = card("Title", "");
    let item = PlainCard { thread: CHAT, id: "p", original: None, card: &one, card_only: false };
    assert_eq!(store.apply_plain_cards(ME, &[item]).unwrap(), [MediaOutcome::Updated]);
    assert_eq!(page(&db, PageRequest::History(CHAT)).details["p"].kind, MessageKind::Image);
}

#[test]
fn unsending_withdrawing_and_removing_forget_the_card() {
    let gone: [fn(&mut InboxStore); 4] = [
        |s| { s.apply_unsend(ME, "a", SAM).unwrap(); },
        |s| { s.withdraw_plain(ME, &[(CHAT.into(), "a".into())]).unwrap(); },
        |s| { s.remove_plain(ME, &[PlainRemoval::Message { thread: CHAT, id: "a" }]).unwrap(); },
        |s| { s.remove_plain(ME, &[PlainRemoval::Thread { thread: CHAT }]).unwrap(); },
    ];
    for (at, remove) in gone.into_iter().enumerate() {
        let db = Database::new();
        let mut store = db.open();
        let one = card("Private title", "https://example.org/");
        add(&mut store, "a", 10, "", &one);
        remove(&mut store);
        assert_eq!(db.count("inbox_cards"), 0, "removal {at}");
        assert_eq!(store.message_card(ME, CHAT, "a").unwrap(), None);
        // A replay cannot bring it back.
        let replay = message(CHAT, "a", 10, "");
        let item = PlainCard { thread: CHAT, id: "a", original: Some(&replay), card: &one, card_only: true };
        let _ = store.apply_plain_cards(ME, &[item]);
        assert_eq!(db.count("inbox_cards"), 0);
    }
}

#[test]
fn removing_an_encrypted_message_here_forgets_its_card() {
    let db = Database::new();
    let mut store = db.open();
    store.apply_batch(&batch(message(SEALED, "s", 10, ""))).unwrap();
    assert!(store.store_card(ME, SEALED, "s", &card("Private title", "https://example.org/")).unwrap());
    assert!(store.remove_local(ME, SEALED, "s").unwrap());
    assert_eq!(db.count("inbox_cards"), 0);
    assert!(!store.store_card(ME, SEALED, "s", &card("Private title", "")).unwrap());
}

#[test]
fn an_edit_takes_a_link_preview_with_its_link_and_leaves_a_shared_post() {
    let db = Database::new();
    let mut store = db.open();
    let link = card("Preview", "https://example.org/a");
    add(&mut store, "a", 10, "see example.org/a", &link);
    add(&mut store, "p", 11, "look at this", &MessageCard { shared: true, ..card("Post", "https://example.org/post") });
    let edit = |store: &mut InboxStore, id: &str, version: i64, text: &str| {
        store.apply_plain_edits(ME, &[PlainEdit { message_id: id, version, text, original: None }]).unwrap()
    };
    assert_eq!(edit(&mut store, "a", 1, "see https://example.org/a again"), 1);
    assert!(saved(&db, "a").is_some());
    assert_eq!(edit(&mut store, "p", 1, "look at that"), 1);
    assert!(saved(&db, "p").is_some());
    assert_eq!(edit(&mut store, "a", 2, "never mind"), 1);
    assert_eq!(saved(&db, "a"), None);
    // The original card record replayed after the edit is not saved again.
    assert_eq!(plain(&mut store, None, "a", &link), MediaOutcome::Unchanged);
    assert_eq!(saved(&db, "a"), None);

    // An encrypted edit follows the same rule.
    let db = Database::new();
    let mut store = db.open();
    store.apply_batch(&batch(message(SEALED, "s", 10, "https://example.org/a"))).unwrap();
    assert!(store.store_card(ME, SEALED, "s", &link).unwrap());
    store.apply_edit(ME, "s", SAM, "gone", 20).unwrap();
    assert_eq!(store.message_card(ME, SEALED, "s").unwrap(), None);
    assert!(!store.store_card(ME, SEALED, "s", &link).unwrap());
    assert!(!store.store_card(ME, SEALED, "absent", &link).unwrap());
}

fn batch(message: InboxMessage) -> InboxBatch {
    InboxBatch { account: ME.into(), expected_checkpoint: None, next_checkpoint: "one".into(), messages: vec![message] }
}

#[test]
fn previews_search_replies_and_the_links_list_read_the_card() {
    let db = Database::new();
    let mut store = db.open();
    add(&mut store, "a", 10, "", &card("Purple Garden", "https://example.org/garden"));
    assert_eq!(preview(&db), "Purple Garden");
    assert_eq!(notice(&db, true), "Purple Garden");
    assert_eq!(notice(&db, false), "");
    let reply = InboxReader::default().reply_excerpt(&db.path(), ME, CHAT, "a").unwrap();
    assert_eq!(reply.as_deref(), Some("Purple Garden"));
    for request in [PageRequest::Search("purple gar"), PageRequest::ThreadSearch { thread: CHAT, query: "purple gar" }] {
        assert_eq!(ids(&page(&db, request)), ["a"]);
    }
    assert!(ids(&page(&db, PageRequest::Search("orchard"))).is_empty());
    assert_eq!(links(&db), ["https://example.org/garden"]);

    // With text of its own the message shows that, and the link is listed once.
    add(&mut store, "b", 20, "see example.org/b", &card("Second", "https://example.org/b"));
    assert_eq!(preview(&db), "see example.org/b");
    assert_eq!(links(&db), ["see example.org/b", "https://example.org/garden"]);
    add(&mut store, "c", 30, "words", &card("Third", "https://example.org/c"));
    assert_eq!(links(&db)[0], "words\nhttps://example.org/c");

    // A card without a title is named for what it is.
    add(&mut store, "d", 40, "", &card("", "https://example.org/d"));
    assert_eq!(preview(&db), "Link");
    add(&mut store, "e", 50, "", &MessageCard { shared: true, subtitle: "s".into(), ..card("", "") });
    assert_eq!(preview(&db), "Shared post");
}

#[test]
fn an_existing_inbox_gains_the_table_and_keeps_every_row() {
    let db = Database::new();
    let mut store = db.open();
    store.apply_batch(&batch(message(CHAT, "a", 10, "https://example.org/a"))).unwrap();
    drop(store);
    db.sql("DROP TABLE inbox_cards;");
    // Reads before the upgrade work as they did.
    assert_eq!(saved(&db, "a"), None);
    assert_eq!(preview(&db), "https://example.org/a");
    assert_eq!(links(&db), ["https://example.org/a"]);
    assert_eq!(ids(&page(&db, PageRequest::Search("example"))), ["a"]);
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!((db.count("inbox_cards"), db.count("inbox_messages")), (0, 1));
    assert_eq!(store.checkpoint().unwrap().as_deref(), Some("one"));
    assert_eq!(plain(&mut store, None, "a", &card("Title", "https://example.org/a")), MediaOutcome::Updated);
    drop(store);
    let check: String = Connection::open(db.path()).unwrap().query_row("PRAGMA integrity_check", [], |r| r.get(0)).unwrap();
    assert_eq!(check, "ok");
}
