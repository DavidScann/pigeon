//! Chats pinned to the top of the list, on the running session.
//!
//! **Unverified on a live account.** A pin or unpin is saved on this device at once, then asked
//! for on the account with one task (label 158):
//!
//! - The request leaves at most once, and only with "Allow sending" on. Without it, or without a
//!   session, the chat is pinned on this device alone.
//! - No answer leaves the choice as it is. Only a refusal takes it back, and only while the chat
//!   is still as that request left it. Java is then told once, to say so.
//! - A pin made on another device is not known: see `lightspeed/chat_pins.rs`.

use super::*;
use messenger_protocol::connector::ChatOutcome;
use std::path::Path;

/// A tap the socket has not taken this long after is left as a pin on this device alone.
const MAX_QUEUED: Duration = Duration::from_secs(45);
/// Taps in a row are few; more than this are saved here and not sent.
const MAX_QUEUE: usize = 32;
/// Java's codes for a refusal to be said.
pub(crate) const PIN_REFUSED: i32 = 1;
pub(crate) const UNPIN_REFUSED: i32 = 2;

struct Ask {
    thread: String,
    encrypted: bool,
    /// What this change left the chat as, and what it was before it.
    left: Option<i64>,
    before: Option<i64>,
    at: Instant,
}

#[derive(Default)]
pub(crate) struct Requests {
    queue: VecDeque<Ask>,
    sent: HashMap<i64, Ask>,
    /// The latest refusal not yet said.
    refused: i32,
}

/// The time a pin is saved and sent with, in Unix milliseconds.
pub(super) fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0))
}

pub(crate) trait PinGateway {
    fn pin_chat(&mut self, key: i64, pinned_ms: Option<i64>, encrypted: bool) -> Option<i64>;
}

impl PinGateway for Connector {
    fn pin_chat(&mut self, key: i64, pinned_ms: Option<i64>, encrypted: bool) -> Option<i64> {
        self.set_chat_pinned(key, pinned_ms, encrypted).ok()
    }
}

/// Saves a pin or unpin of one chat and, where that may leave the device, queues the request.
/// False when nothing could be saved.
pub(crate) fn choose(session: Option<&Shared>, path: &Path, account: &str, thread: &str, pin: bool, now_ms: i64) -> bool {
    let saved = {
        let _writer = inbox_write_lock();
        InboxStore::open_existing(path, account).and_then(|mut store| {
            let left = pin.then_some(now_ms.max(1));
            // Already as asked: nothing to save or send.
            if store.chat_pin(account, thread)?.is_some() == pin {
                return Ok(None);
            }
            let before = store.set_chat_pin(account, thread, left)?;
            let encrypted = store.thread_meta(thread)?.is_some_and(|meta| meta.encrypted);
            Ok(Some(Ask { thread: thread.to_owned(), encrypted, left, before, at: Instant::now() }))
        })
    };
    let Ok(change) = saved else { return false };
    // Only the session of this very inbox may send it.
    let session = session.filter(|shared| shared.sending_allowed()
        && shared.inbox.get().is_some_and(|(inbox, owner)| inbox == path && owner == account));
    if let (Some(shared), Some(ask)) = (session, change) {
        let mut pins = lock(&shared.chat_pins);
        if pins.queue.len() < MAX_QUEUE {
            pins.queue.push_back(ask);
        }
    }
    true
}

impl Shared {
    /// Sends what was chosen. Only the socket thread calls this.
    pub(crate) fn drain_chat_pins(&self, gateway: &mut impl PinGateway, now: Instant) {
        loop {
            let Some(ask) = lock(&self.chat_pins).queue.pop_front() else { return };
            // Checked again as it leaves: the switch may have been turned off since.
            if !self.sending_allowed() || now.saturating_duration_since(ask.at) > MAX_QUEUED {
                continue;
            }
            let Ok(key) = ask.thread.parse::<i64>() else { continue };
            // A request that cannot leave is not tried again; the chat stays as chosen here.
            if let Some(task) = gateway.pin_chat(key, ask.left, ask.encrypted) {
                lock(&self.chat_pins).sent.insert(task, ask);
            }
        }
    }

    /// A refusal takes the change back. Any other answer, or none, leaves it.
    pub(crate) fn chat_pin_answered(&self, store: &mut InboxStore, account: &str, task: i64, outcome: ChatOutcome) {
        let Some(ask) = lock(&self.chat_pins).sent.remove(&task) else { return };
        if outcome != ChatOutcome::Rejected {
            return;
        }
        let reverted = {
            let _writer = inbox_write_lock();
            store.revert_chat_pin(account, &ask.thread, ask.left, ask.before)
        };
        if reverted.unwrap_or(false) {
            lock(&self.chat_pins).refused = if ask.left.is_some() { PIN_REFUSED } else { UNPIN_REFUSED };
            lock(&self.status).redraw();
        }
    }

    /// The refusal to say, told once; 0 when there is none.
    pub(crate) fn take_chat_pin_refusal(&self) -> i32 {
        std::mem::take(&mut lock(&self.chat_pins).refused)
    }
}

/// Follows what thread rows say about pins. They say nothing today.
pub(crate) fn apply(store: &mut InboxStore, account: &str, records: &[Record], now_ms: i64) -> usize {
    let mut changed = 0;
    for record in records {
        let Record::Thread(thread) = record else { continue };
        let Some(pinned) = thread.server_pinned else { continue };
        let id = thread.thread_key.to_string();
        let _writer = inbox_write_lock();
        if store.chat_pin(account, &id).is_ok_and(|at| at.is_some() != pinned)
            && store.set_chat_pin(account, &id, pinned.then_some(now_ms.max(1))).is_ok()
        {
            changed += 1;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCOUNT: &str = "100000000000001";
    const CHAT: &str = "100000000000002";
    const SEALED: &str = "800000000000003";

    #[derive(Default)]
    struct Fake {
        sent: Vec<(i64, Option<i64>, bool)>,
        refuses: bool,
    }

    impl PinGateway for Fake {
        fn pin_chat(&mut self, key: i64, pinned_ms: Option<i64>, encrypted: bool) -> Option<i64> {
            if self.refuses {
                return None;
            }
            self.sent.push((key, pinned_ms, encrypted));
            Some(self.sent.len() as i64)
        }
    }

    struct Dir(std::path::PathBuf);

    impl Dir {
        fn db(&self) -> std::path::PathBuf {
            self.0.join("inbox.sqlite")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn setup(allow_send: bool) -> (Dir, InboxStore, Shared) {
        let dir = Dir(std::env::temp_dir().join(format!("chat-pins-{}-{}", std::process::id(), rand::random::<u64>())));
        std::fs::create_dir(&dir.0).unwrap();
        let mut store = InboxStore::open(&dir.db(), ACCOUNT).unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta { thread_id: id.into(), name: None, kind, encrypted,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(ACCOUNT, &[meta(CHAT, 1, false), meta(SEALED, 15, true)]).unwrap();
        let shared = Shared::new(allow_send);
        shared.inbox.set((dir.db(), ACCOUNT.into())).unwrap();
        (dir, store, shared)
    }

    fn pick(shared: &Shared, dir: &Dir, thread: &str, pin: bool, now: i64) -> bool {
        choose(Some(shared), &dir.db(), ACCOUNT, thread, pin, now)
    }

    fn pinned(store: &InboxStore, thread: &str) -> Option<i64> {
        store.chat_pin(ACCOUNT, thread).unwrap()
    }

    #[test]
    fn a_tap_saves_at_once_and_sends_once() {
        let (dir, mut store, shared) = setup(true);
        let mut gateway = Fake::default();
        assert!(pick(&shared, &dir, CHAT, true, 50));
        assert!(pick(&shared, &dir, SEALED, true, 60));
        assert_eq!((pinned(&store, CHAT), pinned(&store, SEALED)), (Some(50), Some(60)));
        // A second tap on what is already so changes and sends nothing.
        assert!(pick(&shared, &dir, CHAT, true, 70));
        assert_eq!(pinned(&store, CHAT), Some(50));
        shared.drain_chat_pins(&mut gateway, Instant::now());
        shared.drain_chat_pins(&mut gateway, Instant::now());
        assert_eq!(gateway.sent, [(100_000_000_000_002, Some(50), false), (800_000_000_000_003, Some(60), true)]);
        // Silence, and an answer that says nothing, keep the pin.
        shared.chat_pin_answered(&mut store, ACCOUNT, 1, ChatOutcome::Unanswered);
        shared.chat_pin_answered(&mut store, ACCOUNT, 2, ChatOutcome::Answered);
        assert_eq!((pinned(&store, CHAT), pinned(&store, SEALED)), (Some(50), Some(60)));
        assert_eq!(shared.take_chat_pin_refusal(), 0);
        assert!(pick(&shared, &dir, CHAT, false, 80));
        assert_eq!(pinned(&store, CHAT), None);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        assert_eq!(gateway.sent[2], (100_000_000_000_002, None, false));
    }

    #[test]
    fn a_refusal_takes_the_change_back_and_is_said_once() {
        let (dir, mut store, shared) = setup(true);
        let mut gateway = Fake::default();
        pick(&shared, &dir, CHAT, true, 50);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        let changes = lock(&shared.status).changes;
        shared.chat_pin_answered(&mut store, ACCOUNT, 1, ChatOutcome::Rejected);
        assert_eq!(pinned(&store, CHAT), None);
        assert_eq!(lock(&shared.status).changes, changes + 1, "the list is drawn again");
        assert_eq!((shared.take_chat_pin_refusal(), shared.take_chat_pin_refusal()), (PIN_REFUSED, 0));
        // A refused unpin comes back with its old time.
        store.set_chat_pin(ACCOUNT, CHAT, Some(50)).unwrap();
        pick(&shared, &dir, CHAT, false, 90);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        shared.chat_pin_answered(&mut store, ACCOUNT, 2, ChatOutcome::Rejected);
        assert_eq!(pinned(&store, CHAT), Some(50));
        assert_eq!(shared.take_chat_pin_refusal(), UNPIN_REFUSED);
        // A refusal of an older choice says and changes nothing once another was made.
        pick(&shared, &dir, CHAT, false, 91);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        pick(&shared, &dir, CHAT, true, 92);
        shared.chat_pin_answered(&mut store, ACCOUNT, 3, ChatOutcome::Rejected);
        assert_eq!(pinned(&store, CHAT), Some(92));
        assert_eq!(shared.take_chat_pin_refusal(), 0);
        // An answer to someone else's task is not a pin's.
        shared.chat_pin_answered(&mut store, ACCOUNT, 99, ChatOutcome::Rejected);
        assert_eq!(pinned(&store, CHAT), Some(92));
    }

    #[test]
    fn nothing_leaves_without_allow_sending_and_the_pin_is_still_kept() {
        let (dir, store, shared) = setup(false);
        let mut gateway = Fake::default();
        assert!(pick(&shared, &dir, CHAT, true, 50));
        assert_eq!(pinned(&store, CHAT), Some(50));
        shared.set_sending_allowed(true);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        assert!(gateway.sent.is_empty(), "a choice made while it was off is not sent later");
        // Turned off between the tap and the socket.
        pick(&shared, &dir, CHAT, false, 60);
        shared.set_sending_allowed(false);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        shared.set_sending_allowed(true);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        assert!(gateway.sent.is_empty());
        // No session, and another inbox's session.
        assert!(choose(None, &dir.db(), ACCOUNT, CHAT, true, 70));
        let other = Shared::new(true);
        assert!(choose(Some(&other), &dir.db(), ACCOUNT, SEALED, true, 71));
        other.drain_chat_pins(&mut gateway, Instant::now());
        assert!(gateway.sent.is_empty());
        assert_eq!((pinned(&store, CHAT), pinned(&store, SEALED)), (Some(70), Some(71)));
    }

    #[test]
    fn a_stale_or_unsendable_request_is_dropped_and_a_missing_chat_saves_nothing() {
        let (dir, store, shared) = setup(true);
        let mut gateway = Fake { refuses: true, ..Fake::default() };
        pick(&shared, &dir, CHAT, true, 50);
        shared.drain_chat_pins(&mut gateway, Instant::now());
        gateway.refuses = false;
        shared.drain_chat_pins(&mut gateway, Instant::now());
        assert!(gateway.sent.is_empty(), "never tried twice");
        pick(&shared, &dir, CHAT, false, 51);
        shared.drain_chat_pins(&mut gateway, Instant::now() + MAX_QUEUED + Duration::from_secs(1));
        assert!(gateway.sent.is_empty());
        assert_eq!(pinned(&store, CHAT), None);
        assert!(!pick(&shared, &dir, "999999999999999", true, 60));
        assert!(!choose(Some(&shared), &dir.0.join("absent.sqlite"), ACCOUNT, CHAT, true, 60));
    }

    #[test]
    fn thread_rows_say_nothing_about_pins_until_the_column_is_known() {
        use messenger_protocol::lightspeed::{Thread, ThreadSource};
        let (_dir, mut store, _) = setup(true);
        let row = |server_pinned| Record::Thread(Thread {
            source: ThreadSource::DeleteThenInsert, thread_key: 100_000_000_000_002, thread_type: None, name: None,
            picture_url: None, snippet: None, last_activity_ms: None, last_read_watermark_ms: None, folder: None,
            unread_count: None, server_pinned, outgoing_bubble_color: None, theme_id: None, custom_emoji: None,
            mute_expire_time_ms: None, needs_approval: None, disappearing: None,
        });
        assert_eq!(apply(&mut store, ACCOUNT, &[row(None)], 5), 0);
        // Once it does, the row's word is followed, and a time already saved is kept.
        assert_eq!(apply(&mut store, ACCOUNT, &[row(Some(true))], 5), 1);
        assert_eq!(apply(&mut store, ACCOUNT, &[row(Some(true))], 9), 0);
        assert_eq!(pinned(&store, CHAT), Some(5));
        assert_eq!(apply(&mut store, ACCOUNT, &[row(Some(false))], 9), 1);
        assert_eq!(pinned(&store, CHAT), None);
    }
}
