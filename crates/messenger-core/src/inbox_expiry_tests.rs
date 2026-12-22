use super::*;
use crate::sqlite::inbox::{
    AfterMessage, GalleryTab, InboxBatch, InboxChange, InboxReader, MessageKind, ParticipantChange,
    ReplyLink, ThreadMeta,
};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);
const ME: &str = "100000000000001";
const PEER: &str = "100000000000002";
const CHAT: &str = "sealed";
const HOUR: u64 = 60 * 60 * 1000;

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "inbox-expiry-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf {
        self.0.join("inbox.sqlite")
    }
    /// An inbox with one encrypted chat with one person.
    fn chat(&self) -> InboxStore {
        let mut store = InboxStore::open(&self.path(), ME).unwrap();
        store
            .upsert_threads(
                ME,
                &[ThreadMeta {
                    thread_id: CHAT.into(),
                    name: Some("chat".into()),
                    kind: 15,
                    encrypted: true,
                    last_activity_ms: 1,
                    unread_count: None,
                    has_messages: false,
                }],
            )
            .unwrap();
        let add = |who: &str| ParticipantChange::Add {
            thread_id: CHAT.into(),
            contact_id: who.into(),
        };
        store.apply_participants(ME, &[add(ME), add(PEER)]).unwrap();
        store
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn text(id: &str, sender: &str, body: &str, at: u64) -> InboxMessage {
    InboxMessage {
        id: id.into(),
        thread_id: CHAT.into(),
        sender_id: sender.into(),
        body: body.into(),
        timestamp_ms: at,
    }
}

fn batch(store: &InboxStore, messages: Vec<InboxMessage>) -> InboxBatch {
    let ids: Vec<&str> = messages.iter().map(|m| m.id.as_str()).collect();
    InboxBatch {
        account: ME.into(),
        expected_checkpoint: store.checkpoint().unwrap(),
        next_checkpoint: format!("c{}-{}", NEXT.fetch_add(1, Ordering::Relaxed), ids.join(".")),
        messages,
    }
}

fn save(store: &mut InboxStore, message: InboxMessage, timer: Option<MessageTimer>, now: u64) {
    let batch = batch(store, vec![message]);
    let timers: Vec<_> = timer.into_iter().collect();
    store.apply_batch_expiring(&batch, &timers, now).unwrap();
}

fn attach(
    store: &mut InboxStore,
    message: InboxMessage,
    kind: MessageKind,
    timer: Option<MessageTimer>,
    now: u64,
) {
    let timers: Vec<_> = timer.into_iter().collect();
    store
        .apply_changes_expiring(
            ME,
            &[InboxChange::Attachment { message, kind }],
            &timers,
            now,
        )
        .unwrap();
}

fn lasting(lifetime_secs: u32) -> Ephemeral {
    Ephemeral {
        lifetime_secs,
        set_at: None,
        kind: 3,
    }
}

fn timer(message: &InboxMessage, deadline_ms: u64) -> MessageTimer {
    MessageTimer {
        message_id: message.id.clone(),
        sender_id: message.sender_id.clone(),
        deadline_ms: Some(deadline_ms),
        read_window_ms: None,
    }
}

fn count(dir: &Directory, sql: &str) -> i64 {
    rusqlite::Connection::open(dir.path())
        .unwrap()
        .query_row(sql, [], |r| r.get(0))
        .unwrap()
}

#[test]
fn each_timer_type_gives_the_earlier_reading() {
    let now = 1_800_000_000_000;
    let message = text("m", PEER, "x", now - HOUR);
    let of = |lifetime_secs, kind, from_me| {
        Ephemeral {
            lifetime_secs,
            set_at: None,
            kind,
        }
        .message_timer(&message, from_me, now)
        .map(|t| (t.deadline_ms, t.read_window_ms))
    };
    let sent = message.timestamp_ms;
    // Unknown, timed from being seen, timed from sending and a kind from the future.
    for kind in [0, 2, 3, 99] {
        assert_eq!(of(86_400, kind, false), Some((Some(sent + 24 * HOUR), None)));
        assert_eq!(of(86_400, kind, true), Some((Some(sent + 24 * HOUR), None)));
        assert_eq!(of(0, kind, false), None);
    }
    // Seen once: from reading here, never more than five minutes.
    assert_eq!(of(0, 1, false), Some((None, Some(300_000))));
    assert_eq!(of(30, 1, false), Some((None, Some(30_000))));
    assert_eq!(of(86_400, 1, false), Some((None, Some(300_000))));
    assert_eq!(of(0, 1, true), Some((Some(sent + 300_000), None)));
    let longest = u64::from(MAX_LIFETIME_SECS) * 1000;
    assert_eq!(of(u32::MAX, 3, false), Some((Some(sent + longest), None)));
    // A time in the future does not lengthen a timer.
    let ahead = text("f", PEER, "x", now + 100 * HOUR);
    assert_eq!(
        lasting(60).message_timer(&ahead, false, now).unwrap().deadline_ms,
        Some(now + 60_000)
    );
    let untimed = text("z", PEER, "x", 0);
    assert_eq!(
        lasting(60).message_timer(&untimed, false, now).unwrap().deadline_ms,
        Some(now + 60_000)
    );
}

#[test]
fn the_newest_setting_wins_and_a_tie_changes_nothing() {
    let now = 1_800_000_000_000;
    let stated = |set_at| {
        Ephemeral {
            lifetime_secs: 60,
            set_at,
            kind: 0,
        }
        .chat_timer(now - HOUR, now)
        .set_ms
    };
    assert_eq!(stated(Some(1_700_000_000)), 1_700_000_000_000);
    assert_eq!(stated(Some(1_700_000_000_123)), 1_700_000_000_123);
    // Absent, nonsense and far-future times fall back to the message's own.
    for bad in [None, Some(0), Some(-5), Some(i64::MAX), Some((now + 48 * HOUR) as i64)] {
        assert_eq!(stated(bad), now - HOUR, "{bad:?}");
    }

    let dir = Directory::new();
    let mut store = dir.chat();
    let set = |store: &mut InboxStore, secs, set_ms| {
        store
            .set_chat_timer(
                ME,
                CHAT,
                ChatTimer {
                    lifetime_secs: secs,
                    after_read: false,
                    set_ms,
                }, None,
            )
            .unwrap()
    };
    assert!(set(&mut store, 86_400, 100));
    assert!(!set(&mut store, 60, 99));
    assert!(!set(&mut store, 60, 100));
    assert_eq!(store.chat_timer(CHAT).unwrap().unwrap().lifetime_secs, 86_400);
    // Off keeps its time, so an older setting cannot turn it on again.
    assert!(set(&mut store, 0, 200));
    assert!(!set(&mut store, 60, 150));
    assert_eq!(store.chat_timer(CHAT).unwrap().unwrap().lifetime_secs, 0);
    assert_eq!(store.chat_timer("other").unwrap(), None);
}

#[test]
fn a_message_past_its_deadline_on_arrival_is_never_stored_or_announced() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let late = text("late", PEER, "vanished already", now - 2 * HOUR);
    let fuse = lasting(3600).message_timer(&late, false, now);
    save(&mut store, late.clone(), fuse.clone(), now);
    let photo = text("late-photo", PEER, "gone caption", now - 2 * HOUR);
    let photo_fuse = lasting(3600).message_timer(&photo, false, now);
    attach(&mut store, photo, MessageKind::Image, photo_fuse, now);

    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 0);
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_message_state"), 0);
    assert!(store.message("late").unwrap().is_none());
    let notices = InboxReader::default()
        .incoming_after(&dir.path(), ME, AfterMessage { timestamp_ms: 0, id: "" }, ME, 20)
        .unwrap();
    assert!(notices.is_empty());
    let mut files = store.expired_files().unwrap();
    files.sort();
    assert_eq!(
        files,
        [(String::new(), "late".to_owned()), (String::new(), "late-photo".to_owned())]
    );
    store.expired_files_erased(ME, &["late", "late-photo"]).unwrap();
    assert!(store.expired_files().unwrap().is_empty());

    // Delivered again, with its timer and without it.
    save(&mut store, late.clone(), fuse, now);
    save(&mut store, late, None, now);
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 0);
    assert!(store.expired_files().unwrap().is_empty());
}

#[test]
fn a_repeat_never_moves_a_deadline_later_or_brings_a_message_back() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let message = text("m", PEER, "soon gone", now - 1000);
    save(&mut store, message.clone(), Some(timer(&message, now + HOUR)), now);
    save(&mut store, message.clone(), Some(timer(&message, now + 2 * HOUR)), now);
    assert_eq!(store.next_expiry().unwrap(), Some(now + HOUR));
    save(&mut store, message.clone(), None, now);
    assert_eq!(store.next_expiry().unwrap(), Some(now + HOUR));

    assert_eq!(store.sweep_expired(ME, now + HOUR).unwrap(), 1);
    assert_eq!(store.next_expiry().unwrap(), None);
    for fuse in [Some(timer(&message, now + 9 * HOUR)), None] {
        save(&mut store, message.clone(), fuse, now);
    }
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 0);
}

#[test]
fn another_senders_timer_cannot_remove_a_message() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let mine = text("m", ME, "kept", now - 2 * HOUR);
    save(&mut store, mine.clone(), None, now);
    let mut theirs = timer(&mine, now - HOUR);
    theirs.sender_id = PEER.into();
    // The batch repeats the stored row; only the timer claims another sender.
    save(&mut store, mine.clone(), Some(theirs), now);
    assert!(store.message("m").unwrap().is_some());
    assert_eq!(store.next_expiry().unwrap(), None);
}

/// Saved while the deadline was ahead, then read after it passed with no sweep.
#[test]
fn after_a_restart_every_kind_of_read_removes_what_came_due() {
    type Read = fn(&Directory) -> bool;
    let reads: [(&str, Read); 3] = [
        ("history page", |dir| {
            InboxReader::default()
                .history_page(&dir.path(), ME, CHAT, None, 20)
                .unwrap()
                .messages
                .is_empty()
        }),
        ("notification check", |dir| {
            InboxReader::default()
                .active_incoming(&dir.path(), ME, &["m".to_owned()])
                .unwrap()
                .is_empty()
        }),
        ("opening to write", |dir| {
            let store = InboxStore::open_existing(&dir.path(), ME).unwrap();
            store.message("m").unwrap().is_none()
        }),
    ];
    for (name, read) in reads {
        let dir = Directory::new();
        let mut store = dir.chat();
        // It arrived long ago by this device's clock, with a minute to live.
        let message = text("m", PEER, "read me later", 500);
        save(&mut store, message.clone(), Some(timer(&message, 60_000)), 500);
        assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 1);
        drop(store);
        assert!(read(&dir), "{name}");
        assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 0, "{name}");
        let store = InboxStore::open(&dir.path(), ME).unwrap();
        assert_eq!(store.expired_files().unwrap(), [(CHAT.to_owned(), "m".to_owned())]);
    }
}

#[test]
fn a_lookup_hides_a_due_message_before_anything_sweeps() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let message = text("m", PEER, "due", 500);
    save(&mut store, message.clone(), Some(timer(&message, 60_000)), 500);
    assert!(store.message("m").unwrap().is_none());
    assert_eq!(store.message_even_if_due("m").unwrap(), Some(message));
}

#[test]
fn a_clock_moved_back_does_not_revive_a_removed_message() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let message = text("m", PEER, "gone for good", now);
    save(&mut store, message.clone(), Some(timer(&message, now + HOUR)), now);
    // The clock ran far ahead, the message went, and the clock came back.
    assert_eq!(store.sweep_expired(ME, now + 100 * HOUR).unwrap(), 1);
    assert_eq!(store.sweep_expired(ME, now - 100 * HOUR).unwrap(), 0);
    let earlier = now - 100 * HOUR;
    save(&mut store, message.clone(), lasting(3600).message_timer(&message, false, earlier), earlier);
    save(&mut store, message, None, earlier);
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 0);
}

#[test]
fn seen_once_starts_when_read_here() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let once = Ephemeral {
        lifetime_secs: 0,
        set_at: None,
        kind: 1,
    };
    let first = text("a", PEER, "first", now - 2000);
    let later = text("b", PEER, "later", now - 1000);
    for message in [&first, &later] {
        save(&mut store, message.clone(), once.message_timer(message, false, now), now);
    }
    assert_eq!(store.next_expiry().unwrap(), None);
    // Unread, it waits however long.
    assert_eq!(store.sweep_expired(ME, now + 1000 * HOUR).unwrap(), 0);
    assert_eq!(store.seen_here(ME, CHAT, "a", now).unwrap(), 1);
    assert_eq!(store.next_expiry().unwrap(), Some(now + 300_000));
    // Seeing it again, or a repeat delivery, does not give it more time.
    assert_eq!(store.seen_here(ME, CHAT, "a", now + 1000).unwrap(), 0);
    save(&mut store, first.clone(), once.message_timer(&first, false, now), now);
    assert_eq!(store.next_expiry().unwrap(), Some(now + 300_000));
    // Marking the newest message read starts the rest.
    assert!(store.view_head(ME, CHAT, "b").unwrap().unwrap().changed);
    assert_eq!(store.sweep_expired(ME, now + 300_000).unwrap(), 1);
    assert_eq!(store.sweep_expired(ME, now + HOUR).unwrap(), 1);
}

#[test]
fn a_peek_says_what_there_is_to_do_without_writing() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let peek = |thread| InboxReader::expiry_peek(&dir.path(), ME, thread).unwrap();
    assert_eq!(peek(Some(CHAT)), ExpiryPeek::default());
    let now = now_ms();
    let once = text("o", PEER, "once", now);
    let fuse = Ephemeral { lifetime_secs: 0, set_at: None, kind: 1 }.message_timer(&once, false, now);
    save(&mut store, once, fuse, now);
    assert_eq!(peek(None), ExpiryPeek { waiting: true, ..ExpiryPeek::default() });
    let timed = text("t", PEER, "timed", 500);
    save(&mut store, timed.clone(), Some(timer(&timed, 60_000)), 500);
    assert_eq!(peek(None), ExpiryPeek { work: true, waiting: true, next_ms: Some(60_000), chat: None });
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 2);
    // Removed, with its files still to erase.
    store.sweep_expired(ME, now).unwrap();
    assert!(peek(None).work);
    store.expired_files_erased(ME, &["t"]).unwrap();
    assert!(!peek(None).work);
    let setting = ChatTimer { lifetime_secs: 60, after_read: false, set_ms: 1 };
    store.set_chat_timer(ME, CHAT, setting, None).unwrap();
    assert_eq!(peek(Some(CHAT)).chat, Some(setting));
}

#[test]
fn a_notification_line_carries_its_deadline() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let timed = text("a", PEER, "timed", now - 1000);
    save(&mut store, timed.clone(), Some(timer(&timed, now + HOUR)), now);
    save(&mut store, text("b", PEER, "kept", now), None, now);
    let rows = InboxReader::default()
        .incoming_after(&dir.path(), ME, AfterMessage { timestamp_ms: 0, id: "" }, ME, 20)
        .unwrap();
    let deadlines: Vec<_> = rows.iter().map(|n| n.expires_ms).collect();
    assert_eq!(deadlines, [Some(now + HOUR), None]);
}

#[test]
fn removal_takes_an_unread_message_out_of_the_badge_and_an_unsent_notice_with_it() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let message = text("m", PEER, "unread", now);
    save(&mut store, message.clone(), Some(timer(&message, now + HOUR)), now);
    let other = text("u", PEER, "taken back", now + 1);
    save(&mut store, other.clone(), Some(timer(&other, now + HOUR)), now);
    store.apply_unsend(ME, "u", PEER).unwrap();
    rusqlite::Connection::open(dir.path())
        .unwrap()
        .execute("UPDATE inbox_threads SET unread_count=1", [])
        .unwrap();
    assert_eq!(store.sweep_expired(ME, now + HOUR).unwrap(), 2);
    assert_eq!(count(&dir, "SELECT unread_count FROM inbox_threads"), 0);
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_messages"), 0);
}

#[test]
fn removing_for_you_drops_the_deadline() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let now = now_ms();
    let message = text("m", PEER, "removed by hand", now);
    save(&mut store, message.clone(), Some(timer(&message, now + HOUR)), now);
    assert!(store.remove_local(ME, CHAT, "m").unwrap());
    assert_eq!(store.next_expiry().unwrap(), None);
    assert!(store.expired_files().unwrap().is_empty());
}

/// The fixture for the table below: a photo with a caption, a sticker and a
/// link that will vanish, beside one message that stays and quotes the photo.
fn everywhere(dir: &Directory, now: u64) -> InboxStore {
    let mut store = dir.chat();
    store.prepare_stickers(ME).unwrap();
    let keep = text("keep", ME, "quoting you", now - 4000);
    save(&mut store, keep, None, now);
    let link = text("link", PEER, "secret https://example.test/page", now - 3000);
    save(&mut store, link.clone(), Some(timer(&link, now + HOUR)), now);
    let sticker = text("sticker", PEER, "", now - 2000);
    attach(&mut store, sticker.clone(), MessageKind::Sticker, Some(timer(&sticker, now + HOUR)), now);
    let photo = text("photo", PEER, "secret caption", now - 1000);
    attach(&mut store, photo.clone(), MessageKind::Image, Some(timer(&photo, now + HOUR)), now);
    store
        .link_replies(
            ME,
            &[ReplyLink {
                thread_id: CHAT.into(),
                message_id: "keep".into(),
                target_id: "photo".into(),
            }],
        )
        .unwrap();
    store.apply_edit(ME, "link", PEER, "secret edited https://example.test/page", now).unwrap();
    store.apply_reaction(ME, "photo", ME, "👍", now).unwrap();
    rusqlite::Connection::open(dir.path())
        .unwrap()
        .execute(
            "INSERT INTO inbox_read_state(thread_id,seen_id,seen_by) VALUES(?1,'photo',?2)",
            [CHAT, PEER],
        )
        .unwrap();
    store
}

#[test]
fn at_the_deadline_a_message_leaves_every_place() {
    type Shows = fn(&Directory, &mut InboxReader) -> bool;
    fn has(messages: &[InboxMessage], needle: &str) -> bool {
        messages.iter().any(|m| m.body.contains(needle))
    }
    fn after() -> AfterMessage<'static> {
        AfterMessage { timestamp_ms: 0, id: "" }
    }
    // Every place a message can be seen or copied from, and whether it shows there.
    let places: [(&str, Shows); 15] = [
        ("history", |d, r| {
            has(&r.history_page(&d.path(), ME, CHAT, None, 20).unwrap().messages, "secret")
        }),
        ("search", |d, r| {
            !r.search_page(&d.path(), ME, "secret", None, 20).unwrap().messages.is_empty()
        }),
        ("search in the chat", |d, r| {
            !r.search_thread_page(&d.path(), ME, CHAT, "secret", None, 20)
                .unwrap()
                .messages
                .is_empty()
        }),
        ("chat list preview", |d, r| {
            r.thread_summaries_page(&d.path(), ME, None, 20).unwrap().rows.iter().any(|row| {
                row.latest.as_ref().is_some_and(|l| l.excerpt.contains("secret"))
            })
        }),
        ("quoted text in a reply", |d, r| {
            r.message_details(&d.path(), ME, &["keep".to_owned()])
                .unwrap()
                .get("keep")
                .and_then(|detail| detail.reply.as_ref())
                .is_some_and(|reply| reply.excerpt.contains("secret"))
        }),
        ("draft's quote", |d, r| r.reply_excerpt(&d.path(), ME, CHAT, "photo").unwrap().is_some()),
        ("attachment row", |d, r| r.attachment_kind(&d.path(), ME, CHAT, "photo").unwrap().is_some()),
        ("reactions", |d, r| !r.reaction_people(&d.path(), ME, CHAT, "photo", None, None).unwrap().is_empty()),
        ("shared media", |d, r| {
            !r.gallery(&d.path(), ME, CHAT, GalleryTab::Media, None, 20).unwrap().items.is_empty()
        }),
        // What the full-screen viewer and an open grid ask after a change, to drop what is gone.
        ("shared media re-read", |d, r| {
            !r.gallery_current(&d.path(), ME, CHAT, GalleryTab::Media, &["photo".to_owned()]).unwrap().items.is_empty()
        }),
        ("shared links", |d, r| {
            !r.gallery(&d.path(), ME, CHAT, GalleryTab::Links, None, 20).unwrap().items.is_empty()
        }),
        ("sticker recents", |d, r| !r.sticker_refs(&d.path(), ME, false, &[]).unwrap().is_empty()),
        ("new notification", |d, r| {
            r.incoming_after(&d.path(), ME, after(), ME, 20).unwrap().iter().any(|n| n.body.contains("secret"))
        }),
        ("posted notification line", |d, r| {
            !r.active_incoming(&d.path(), ME, &["photo".to_owned()]).unwrap().is_empty()
        }),
        ("lookup by ID", |d, _| {
            InboxStore::open_existing(&d.path(), ME).unwrap().message("photo").unwrap().is_some()
        }),
    ];
    let now = now_ms();
    let dir = Directory::new();
    let store = everywhere(&dir, now);
    let mut reader = InboxReader::default();
    for (name, shows) in places {
        assert!(shows(&dir, &mut reader), "{name} must show it before");
    }
    drop(store);

    let mut store = InboxStore::open_existing(&dir.path(), ME).unwrap();
    assert_eq!(store.sweep_expired(ME, now + HOUR).unwrap(), 3);
    for (name, shows) in places {
        assert!(!shows(&dir, &mut reader), "{name} still shows it");
    }
    // Nothing of them is left in any table, only the ID and the files to erase.
    for sql in [
        "SELECT count(*) FROM inbox_messages WHERE id<>'keep'",
        "SELECT count(*) FROM inbox_message_state WHERE message_id<>'keep'",
        "SELECT count(*) FROM inbox_reactions",
        "SELECT count(*) FROM inbox_edit_versions",
        "SELECT count(*) FROM inbox_replies WHERE message_id<>'keep'",
        "SELECT count(*) FROM inbox_read_state WHERE seen_id IS NOT NULL",
    ] {
        assert_eq!(count(&dir, sql), 0, "{sql}");
    }
    assert!(store.message("keep").unwrap().is_some());
    let mut files: Vec<_> = store.expired_files().unwrap().into_iter().map(|(_, id)| id).collect();
    files.sort();
    assert_eq!(files, ["link", "photo", "sticker"]);
}

#[test]
fn a_chats_setting_follows_its_messages_into_the_encrypted_thread() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let set = |store: &mut InboxStore, thread: &str, set_ms| {
        let timer = ChatTimer {
            lifetime_secs: set_ms as u32,
            after_read: false,
            set_ms,
        };
        store.set_chat_timer(ME, thread, timer, None).unwrap();
    };
    set(&mut store, CHAT, 100);
    // Filed under the peer's ID, with no message yet.
    set(&mut store, PEER, 200);
    store.adopt_orphan_messages(ME).unwrap();
    assert_eq!(store.chat_timer(CHAT).unwrap().unwrap().set_ms, 200);
    assert_eq!(store.chat_timer(PEER).unwrap(), None);
    set(&mut store, PEER, 150);
    store.adopt_orphan_messages(ME).unwrap();
    assert_eq!(store.chat_timer(CHAT).unwrap().unwrap().set_ms, 200);
}

#[test]
fn an_existing_inbox_gains_the_tables_and_one_without_timers_is_unchanged() {
    let dir = Directory::new();
    let mut store = dir.chat();
    save(&mut store, text("old", PEER, "from before", 1000), None, 0);
    drop(store);
    let raw = rusqlite::Connection::open(dir.path()).unwrap();
    raw.execute_batch("DROP TABLE inbox_expiry; DROP TABLE inbox_chat_timers;").unwrap();
    drop(raw);
    // A read-only reader works before any writer has migrated.
    let page = InboxReader::default().history_page(&dir.path(), ME, CHAT, None, 20).unwrap();
    assert_eq!(page.messages.len(), 1);

    let store = InboxStore::open_existing(&dir.path(), ME).unwrap();
    assert_eq!(store.message("old").unwrap().unwrap().body, "from before");
    assert_eq!(store.next_expiry().unwrap(), None);
    assert_eq!(store.chat_timer(CHAT).unwrap(), None);
    drop(store);
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_expiry"), 0);
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_local_removals"), 0);
    assert_eq!(count(&dir, "SELECT revision FROM inbox_meta"), 1);
}

#[test]
fn the_due_check_uses_the_deadline_index() {
    let dir = Directory::new();
    drop(dir.chat());
    let raw = rusqlite::Connection::open(dir.path()).unwrap();
    for sql in [
        "SELECT EXISTS(SELECT 1 FROM inbox_expiry WHERE deadline_ms>=0 AND deadline_ms<=5)",
        "SELECT min(deadline_ms) FROM inbox_expiry WHERE deadline_ms>=0",
        "SELECT message_id FROM inbox_expiry WHERE deadline_ms=-1",
    ] {
        let mut plan = raw.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        let lines: Vec<String> = plan
            .query_map([], |r| r.get(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert!(lines.iter().any(|l| l.contains("inbox_expiry_deadline")), "{sql}: {lines:?}");
    }
}

fn heard(store: &mut InboxStore, thread: &str, stated: Ephemeral, sent_ms: u64) -> bool {
    let chat = stated.chat_timer(sent_ms, 1_800_000_000_000);
    store.set_chat_timer(ME, thread, chat, Some(&stated)).unwrap()
}

fn said(lifetime_secs: u32, set_at: i64, kind: u32) -> Ephemeral {
    Ephemeral { lifetime_secs, set_at: Some(set_at), kind }
}

#[test]
fn a_send_states_the_newest_setting_exactly_as_it_arrived() {
    let dir = Directory::new();
    let mut store = dir.chat();
    let send = |store: &InboxStore| store.send_setting(ME, &[CHAT, PEER]).unwrap();
    assert_eq!(send(&store), None);
    // Seconds stay seconds, and a timer longer than we honour is stated as it came.
    let long = said(MAX_LIFETIME_SECS + 1, 1_700_000_000, 3);
    heard(&mut store, CHAT, long, 1);
    assert_eq!(send(&store), Some(long));
    assert_eq!(long.own_window_ms(), Some(u64::from(MAX_LIFETIME_SECS) * 1000));
    // An older statement changes neither table; one filed under the person and newer wins.
    assert!(!heard(&mut store, CHAT, said(60, 1_600_000_000, 2), 1));
    assert_eq!(send(&store), Some(long));
    let newer = said(0, 1_750_000_000_000, 1);
    heard(&mut store, PEER, newer, 1);
    assert_eq!(send(&store), Some(newer));
    assert_eq!(newer.own_window_ms(), Some(u64::from(SEEN_ONCE_SECS) * 1000));
    // It moves to the thread with its chat.
    store.adopt_orphan_messages(ME).unwrap();
    assert_eq!(store.send_setting(ME, &[CHAT]).unwrap(), Some(newer));
    assert_eq!(count(&dir, "SELECT count(*) FROM inbox_chat_timer_stated"), 1);
    // Off.
    heard(&mut store, CHAT, said(0, 1_760_000_000, 3), 1);
    assert_eq!(send(&store), None);
}

#[test]
fn a_setting_saved_before_it_was_kept_whole_is_stated_from_what_there_is() {
    let dir = Directory::new();
    let mut store = dir.chat();
    heard(&mut store, CHAT, said(60, 1_700_000_000, 2), 1);
    drop(store);
    // The file as an earlier build left it.
    rusqlite::Connection::open(dir.path()).unwrap().execute_batch("DROP TABLE inbox_chat_timer_stated").unwrap();
    assert!(InboxReader::expiry_peek(&dir.path(), ME, Some(CHAT)).unwrap().chat.is_some());
    let mut store = InboxStore::open(&dir.path(), ME).unwrap();
    let bare = |lifetime_secs, kind| Some(Ephemeral { lifetime_secs, set_at: None, kind });
    assert_eq!(store.send_setting(ME, &[CHAT]).unwrap(), bare(60, 0));
    heard(&mut store, CHAT, said(0, 1_710_000_000, 1), 1);
    drop(store);
    rusqlite::Connection::open(dir.path()).unwrap().execute_batch("DELETE FROM inbox_chat_timer_stated").unwrap();
    let store = InboxStore::open(&dir.path(), ME).unwrap();
    assert_eq!(store.send_setting(ME, &[CHAT]).unwrap(), bare(SEEN_ONCE_SECS, 1));
}

#[test]
fn a_setting_that_cannot_be_read_is_an_error_and_not_no_timer() {
    let dir = Directory::new();
    let mut store = dir.chat();
    heard(&mut store, CHAT, said(60, 1_700_000_000, 2), 1);
    let other = rusqlite::Connection::open(dir.path()).unwrap();
    for table in ["inbox_chat_timer_stated", "inbox_chat_timers"] {
        other.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN foreign_column TEXT")).unwrap();
        assert!(store.send_setting(ME, &[CHAT]).is_err(), "{table}");
    }
}
