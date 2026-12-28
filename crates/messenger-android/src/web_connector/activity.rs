//! The UI reports a fully visible head, never a wall-clock read watermark.
//! Local read state is independent of sharing. Typing is session-local and
//! expires even when a pause signal is lost.

use super::*;
use messenger_core::sqlite::inbox::{GroupRead, Receipt, ThreadPeer};
use std::path::{Path, PathBuf};
use messenger_e2ee::activity::ChatActivity;

const LIFETIME: Duration = Duration::from_secs(6);
const MAX_TYPERS: usize = 128;

#[derive(Default)]
pub(super) struct Activity {
    visible: VecDeque<View>,
    typing: VecDeque<Typing>,
    inbound: HashMap<(String, String), Typer>,
}

/// Someone typing now, in memory only.
struct Typer {
    until: Instant,
    /// Set for a group: the name that chat uses for them, empty when none is saved.
    name: Option<String>,
}

struct View {
    thread: String,
    id: String,
    send: bool,
    share: bool,
}
struct Typing {
    thread: String,
    encrypted: bool,
    active: bool,
    expires: Instant,
}

/// What goes over the web connection: read marks of all chats, and typing in plain ones.
pub(super) trait ActivityGateway {
    fn mark_read(&mut self, key: i64, through_ms: i64);
    /// Tells the account only. The other person gets an encrypted receipt.
    fn mark_encrypted_read(&mut self, key: i64, through_ms: i64);
    fn typing(&mut self, key: i64, group: bool, active: bool);
}
impl ActivityGateway for Connector {
    fn mark_read(&mut self, key: i64, through_ms: i64) {
        let _ = self.mark_read_through(key, through_ms);
    }
    fn mark_encrypted_read(&mut self, key: i64, through_ms: i64) {
        let _ = Connector::mark_encrypted_read(self, key, through_ms);
    }
    fn typing(&mut self, key: i64, group: bool, active: bool) {
        let _ = self.send_typing(key, group, active);
    }
}

impl Activity {
    pub(super) fn retire(&mut self, threads: &HashSet<String>) {
        self.visible.retain(|item| !threads.contains(&item.thread));
        self.typing.retain(|item| !threads.contains(&item.thread));
        self.inbound.retain(|(thread, _), _| !threads.contains(thread));
    }

    /// `name` is for a group only; see [`Typer::name`].
    fn update(&mut self, thread: &str, peer: &str, active: bool, name: Option<String>, now: Instant) {
        self.expire(now);
        let key = (thread.to_owned(), peer.to_owned());
        if !active {
            self.inbound.remove(&key);
        } else if self.inbound.len() < MAX_TYPERS || self.inbound.contains_key(&key) {
            self.inbound.insert(key, Typer { until: now + LIFETIME, name });
        }
    }

    fn expire(&mut self, now: Instant) {
        self.inbound.retain(|_, typer| typer.until > now);
    }

    /// None when nobody types in this chat. Otherwise the names of those typing in a group, in a
    /// steady order, and nothing for a one-to-one.
    fn typing_now(&mut self, thread: &str, now: Instant) -> Option<Vec<String>> {
        self.expire(now);
        let mut found: Vec<_> = self.inbound.iter().filter(|((id, _), _)| id == thread).collect();
        if found.is_empty() {
            return None;
        }
        found.sort_by(|a, b| a.0.1.cmp(&b.0.1));
        Some(found.into_iter().filter_map(|(_, typer)| typer.name.clone()).collect())
    }

    /// Every chat someone types in now.
    fn typing_threads(&mut self, now: Instant) -> Vec<String> {
        self.expire(now);
        let mut threads: Vec<String> = self.inbound.keys().map(|(id, _)| id.clone()).collect();
        threads.sort();
        threads.dedup();
        threads
    }

    pub(super) fn cancel_share(&mut self, sending_off: bool) {
        self.typing.clear();
        for request in &mut self.visible {
            request.share = false;
            if sending_off {
                request.send = false;
            }
        }
    }
}

fn delivery(thread: i64, contact: i64, through_ms: Option<i64>) -> Option<GroupRead> {
    let through_ms = through_ms.filter(|at| thread > 0 && contact > 0 && *at > 0)?;
    Some(GroupRead { thread: thread.to_string(), contact: contact.to_string(), through_ms })
}

fn usable(id: &str) -> bool {
    !id.is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
}

/// Whether the person left this chat's read receipts on. An unreadable choice sends none.
pub(crate) fn receipts_on(store: &InboxStore, account: &str, thread: &str) -> bool {
    matches!(store.receipts_off(account, thread), Ok(false))
}

pub(crate) fn encrypted_peer(store: &InboxStore, account: &str, thread: &str) -> Option<String> {
    let ThreadPeer::Peer(peer) = store.encrypted_peer(account, thread).ok()? else {
        return None;
    };
    Some(peer)
}

/// Sets or removes this device's unread mark on one saved chat, and queues nothing to be sent.
/// Returns the chat's newest saved message, empty when it has none: marking read then reports that
/// one as seen, exactly as opening the chat does. None when the inbox could not be written.
pub(crate) fn mark_unread(inbox: &Path, account: &str, thread: &str, unread: bool) -> Option<String> {
    let _writer = inbox_write_lock();
    let mut store = InboxStore::open_existing(inbox, account).ok()?;
    store.set_unread_mark(account, thread, unread).ok()?;
    if let Some(known) = lock(&MARKS).as_mut().filter(|known| known.is_of(inbox, account)) {
        if unread { known.threads.insert(thread.to_owned()); } else { known.threads.remove(thread); }
    }
    Some(store.newest_message_id(account, thread).ok()?.unwrap_or_default())
}

/// Turns one chat's read receipts off on this device, or back on. It needs no session, and
/// sends nothing. False when the inbox could not be written.
pub(crate) fn set_receipts_off(inbox: &Path, account: &str, thread: &str, off: bool) -> bool {
    let _writer = inbox_write_lock();
    InboxStore::open_existing(inbox, account).and_then(|mut store| store.set_receipts_off(account, thread, off)).is_ok()
}

/// What the chat's switch shows. None when it cannot be read.
pub(crate) fn receipts_off(inbox: &Path, account: &str, thread: &str) -> Option<bool> {
    InboxStore::open_read_only(inbox, account).and_then(|store| store.receipts_off(account, thread)).ok()
}

/// Opening a chat removes its mark. True when it had one; a chat without one touches no file.
pub(crate) fn clear_mark_on_open(inbox: &Path, account: &str, thread: &str) -> bool {
    let marked = |known: &Marks| known.is_of(inbox, account).then(|| known.threads.contains(thread));
    let cached = lock(&MARKS).as_ref().and_then(marked);
    let marked = match cached {
        Some(marked) => marked,
        None => {
            // The same order as in `mark_unread`, so a mark set meanwhile is not lost from the cache.
            let _writer = inbox_write_lock();
            let Ok(threads) = InboxStore::open_read_only(inbox, account).and_then(|store| store.unread_marks(account))
            else {
                return false;
            };
            let marked = threads.contains(thread);
            *lock(&MARKS) = Some(Marks { inbox: inbox.to_owned(), account: account.to_owned(), threads });
            marked
        }
    };
    marked && mark_unread(inbox, account, thread, false).is_some()
}

/// One inbox's marks, read once. It may still name a chat that was since deleted, which costs one
/// needless write; it never misses a mark, since every new one passes through `mark_unread`.
struct Marks {
    inbox: PathBuf,
    account: String,
    threads: HashSet<String>,
}

impl Marks {
    fn is_of(&self, inbox: &Path, account: &str) -> bool {
        self.inbox == inbox && self.account == account
    }
}

static MARKS: Mutex<Option<Marks>> = Mutex::new(None);

impl Shared {
    /// Whether a read mark or typing signal may leave for this thread, asked as it leaves by both
    /// routes: the store's one check, with the restrictions not settled yet. One queued before the
    /// chat moved to requests or spam, or before its person was blocked or restricted, is dropped.
    /// Anything unreadable shares nothing.
    pub(crate) fn may_share(&self, store: &InboxStore, account: &str, thread: &str) -> bool {
        store
            .may_share_activity(account, thread, &self.restriction_pending())
            .is_ok_and(|may| may)
    }

    pub(crate) fn activity_allowed(&self) -> bool {
        self.sending_allowed()
            && self.share_activity.load(Ordering::Acquire)
            && !self.stop.load(Ordering::Acquire)
    }

    pub(crate) fn set_share_activity(&self, on: bool) {
        self.share_activity.store(on, Ordering::Release);
        if !on {
            lock(&self.activity).cancel_share(false);
            self.clear_encrypted_activity();
        }
    }

    pub(crate) fn viewed(&self, thread: String, id: String) -> bool {
        if self.stop.load(Ordering::Acquire) || !usable(&thread) || !usable(&id) {
            return false;
        }
        let mut state = lock(&self.activity);
        if state
            .visible
            .iter()
            .any(|v| v.thread == thread && v.id == id)
        {
            return false;
        }
        state.visible.retain(|v| v.thread != thread);
        if state.visible.len() >= MAX_PENDING_READS {
            return false;
        }
        state.visible.push_back(View {
            thread,
            id,
            send: self.sending_allowed(),
            share: self.activity_allowed(),
        });
        true
    }

    pub(super) fn composing(&self, thread: String, route: i32, active: bool, now: Instant) {
        let mut state = lock(&self.activity);
        if !self.activity_allowed()
            || !usable(&thread)
            || !matches!(route, SEND_PLAIN | SEND_ENCRYPTED)
        {
            return;
        }
        state
            .typing
            .retain(|t| t.expires > now && t.thread != thread);
        if state.typing.len() < MAX_PENDING_READS {
            state.typing.push_back(Typing {
                thread,
                encrypted: route == SEND_ENCRYPTED,
                active,
                expires: now + LIFETIME,
            });
        }
    }

    pub(crate) fn typing_now(&self, thread: &str) -> Option<Vec<String>> {
        lock(&self.activity).typing_now(thread, Instant::now())
    }

    pub(crate) fn typing_threads(&self) -> Vec<String> {
        lock(&self.activity).typing_threads(Instant::now())
    }

    /// A signal from a group. The name is looked up as it arrives, off the UI thread.
    fn group_typing(&self, store: &InboxStore, account: &str, thread: &str, member: &str, active: bool, now: Instant) {
        let name = active.then(|| {
            store.name_of_typer(account, thread, member).ok().flatten().unwrap_or_default()
        });
        lock(&self.activity).update(thread, member, active, name, now);
    }

    pub(crate) fn sealed_activity(
        &self,
        store: &mut InboxStore,
        account: &str,
        activity: ChatActivity,
    ) {
        match activity {
            ChatActivity::Read { chat, member: Some(member), ids } => {
                let Some(thread) = chat.strip_suffix("@g.us") else { return };
                let _writer = inbox_write_lock();
                if store.note_group_read_ids(account, thread, &member, &ids).unwrap_or(false) {
                    lock(&self.status).changes += 1;
                }
            }
            ChatActivity::Delivered { chat, member, ids } => {
                let group = match &member {
                    Some(_) => match chat.strip_suffix("@g.us") {
                        Some(thread) => Some(thread),
                        None => return,
                    },
                    None => None,
                };
                let _writer = inbox_write_lock();
                if store.note_delivered(account, group, member.as_deref().unwrap_or(&chat), &ids).unwrap_or(false) {
                    lock(&self.status).changes += 1;
                }
            }
            ChatActivity::Read { chat: peer, member: None, ids } => {
                let _writer = inbox_write_lock();
                if store
                    .note_seen(
                        account,
                        Receipt::Encrypted {
                            contact: &peer,
                            ids: &ids,
                        },
                    )
                    .unwrap_or(false)
                {
                    lock(&self.status).changes += 1;
                }
            }
            ChatActivity::Typing { chat, member: Some(member), active } => {
                let Some(thread) = chat.strip_suffix("@g.us") else { return };
                // Only someone else we know to be in a group we are in.
                if !active
                    || (member != account
                        && matches!(store.encrypted_peer(account, thread), Ok(ThreadPeer::Group))
                        && store.is_participant(account, thread, &member).unwrap_or(false))
                {
                    self.group_typing(store, account, thread, &member, active, Instant::now());
                }
            }
            ChatActivity::Typing {
                chat: peer,
                member: None,
                active: false,
            } => {
                lock(&self.activity)
                    .inbound
                    .retain(|(_, sender), _| sender != &peer);
            }
            ChatActivity::Typing { chat: peer, member: None, active } => {
                if let Ok(Some(thread)) = store.thread_with_peer(account, &peer)
                    && encrypted_peer(store, account, &thread).as_deref() == Some(peer.as_str())
                {
                    lock(&self.activity).update(&thread, &peer, active, None, Instant::now());
                }
            }
        }
    }

    pub(super) fn plain_activity(&self, store: &mut InboxStore, account: &str, records: &[Record]) {
        let now = Instant::now();
        let mut changed = 0;
        let mut read_marks = HashMap::<i64, i64>::new();
        let mut group_reads = Vec::new();
        let mut delivered = Vec::new();
        for row in records {
            let own_read = match row {
                Record::Thread(t) => Some((t.thread_key, t.last_read_watermark_ms)),
                Record::ThreadRead(t) => Some((t.thread_key,t.last_read_watermark_ms)),
                _ => None,
            };
            if let Some((key, Some(stamp))) = own_read && key > 0 && stamp > 0 {
                let latest = read_marks.entry(key).or_default();
                *latest = (*latest).max(stamp);
            }
            match row {
                Record::Typing(t)
                    if t.thread_key > 0
                        && t.sender_id > 0
                        && t.sender_id.to_string() != account =>
                {
                    let thread = t.thread_key.to_string();
                    if plain::plain_thread(store, account, &thread) {
                        let sender = t.sender_id.to_string();
                        if store.thread_meta(&thread).ok().flatten().is_some_and(|meta| meta.kind == 2) {
                            self.group_typing(store, account, &thread, &sender, t.typing, now);
                        } else {
                            lock(&self.activity).update(&thread, &sender, t.typing, None, now);
                        }
                    }
                }
                Record::Message(m) if m.sender_id.is_some() => {
                    let mut state = lock(&self.activity);
                    if !state.inbound.is_empty()
                        && let Some(peer) = m.sender_id
                    {
                        state.update(&m.thread_key.to_string(), &peer.to_string(), false, None, now);
                    }
                }
                Record::ReadReceipt(r) if r.contact_id > 0 && r.thread_key > 0 => {
                    if let Some(through_ms) = r.read_watermark_ms.filter(|s| *s > 0) {
                        // Kept only when the thread is a group; the line below only when it is not.
                        group_reads.push(GroupRead { thread: r.thread_key.to_string(), contact: r.contact_id.to_string(), through_ms });
                        let _writer = inbox_write_lock();
                        changed += u64::from(
                            store
                                .note_seen(
                                    account,
                                    Receipt::Plain {
                                        contact: &r.contact_id.to_string(),
                                        thread: &r.thread_key.to_string(),
                                        through_ms,
                                    },
                                )
                                .unwrap_or(false),
                        );
                    }
                }
                Record::DeliveryReceipt(r) => delivered.extend(delivery(r.thread_key, r.contact_id, r.delivered_watermark_ms)),
                // The member rows of a chat say how far each has read and received: what came while we were away.
                Record::ParticipantAdded(p) => {
                    group_reads.extend(delivery(p.thread_key, p.contact_id, p.read_watermark_ms));
                    delivered.extend(delivery(p.thread_key, p.contact_id, p.delivered_watermark_ms));
                }
                _ => {}
            }
        }
        for chunk in delivered.chunks(MAX_DIRECTORY_UPDATES) {
            let _writer = inbox_write_lock();
            changed += store.note_delivery(account, chunk).unwrap_or(0) as u64;
        }
        for chunk in group_reads.chunks(MAX_DIRECTORY_UPDATES) {
            let _writer = inbox_write_lock();
            changed += store.note_group_reads(account, chunk).unwrap_or(0) as u64;
        }
        let marks: Vec<_> = read_marks.into_iter().map(|(id, at)| (id.to_string(),at)).collect();
        for chunk in marks.chunks(MAX_DIRECTORY_UPDATES) {
            let _writer = inbox_write_lock();
            changed += store.sync_read_marks(account, chunk).unwrap_or(0) as u64;
        }
        if changed > 0 {
            lock(&self.status).changes += changed;
        }
    }

    pub(super) fn drain_activity(
        &self,
        store: &mut InboxStore,
        account: &str,
        connector: &mut impl ActivityGateway,
    ) {
        let (views, typing) = {
            let mut state = lock(&self.activity);
            (
                std::mem::take(&mut state.visible),
                std::mem::take(&mut state.typing),
            )
        };
        for view in views {
            let View {
                thread,
                id,
                send,
                share,
            } = view;
            let head = {
                let _writer = inbox_write_lock();
                store.view_head(account, &thread, &id)
            };
            let Ok(Some(head)) = head else {
                continue;
            };
            if head.changed {
                lock(&self.status).changes += 1;
            }
            if !send || !self.sending_allowed() || self.stop.load(Ordering::Acquire)
                || !self.may_share(store, account, &thread) || !receipts_on(store, account, &thread)
            {
                continue;
            }
            if let Some(key) = plain::key(&thread)
                && plain::plain_thread(store, account, &thread)
            {
                connector.mark_read(key, head.timestamp_ms);
            } else if share && self.activity_allowed() {
                // Our own message may be the newest: the account still counts the chat as unread.
                let caught_up = lock(&self.status).e2ee.phase == crate::e2ee_connector::E2eePhase::Online;
                if let Some(key) = plain::key(&thread)
                    && store.thread_meta(&thread).ok().flatten().is_some_and(|meta| meta.encrypted)
                    && let Ok(through) = store.encrypted_read_through(&thread, head.timestamp_ms, caught_up)
                {
                    connector.mark_encrypted_read(key, through);
                }
                if head.incoming {
                    self.queue_encrypted_activity(thread, Some(id), false);
                }
            }
        }
        for t in typing {
            if t.expires <= Instant::now() || !self.activity_allowed() || !self.may_share(store, account, &t.thread) {
                continue;
            }
            if t.encrypted {
                self.queue_encrypted_activity(t.thread, None, t.active);
            } else if let Some(key) = plain::key(&t.thread)
                && plain::plain_thread(store, account, &t.thread)
                && let Ok(Some(meta)) = store.thread_meta(&t.thread)
            {
                connector.typing(key, meta.kind == 2, t.active);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_latest_visible_head_is_retained_and_sharing_never_applies_retroactively() {
        let shared = Shared::new(false);
        assert!(!shared.viewed("".into(), "m".into()));
        assert!(shared.viewed("42".into(), "m1".into()));
        assert!(!shared.viewed("42".into(), "m1".into()));
        shared.set_sending_allowed(true);
        shared.set_share_activity(true);
        assert!(!lock(&shared.activity).visible[0].send);
        assert!(shared.viewed("42".into(), "m2".into()));
        assert_eq!(lock(&shared.activity).visible.len(), 1);
        assert!(lock(&shared.activity).visible[0].share);
        shared.set_sending_allowed(false);
        shared.set_sending_allowed(true);
        assert!(!lock(&shared.activity).visible[0].send);
        for key in 1..MAX_PENDING_READS {
            assert!(shared.viewed(key.to_string(), "m".into()));
        }
        assert!(!shared.viewed("99".into(), "m".into()));
        assert_eq!(lock(&shared.activity).visible.len(), MAX_PENDING_READS);
    }

    #[derive(Default)]
    struct Recorder {
        reads: Vec<i64>,
        sealed_reads: Vec<(i64, i64)>,
        typing: Vec<(i64, bool, bool)>,
    }
    impl ActivityGateway for Recorder {
        fn mark_read(&mut self, key: i64, _: i64) {
            self.reads.push(key);
        }
        fn mark_encrypted_read(&mut self, key: i64, through_ms: i64) {
            self.sealed_reads.push((key, through_ms));
        }
        fn typing(&mut self, key: i64, group: bool, active: bool) {
            self.typing.push((key, group, active));
        }
    }

    #[test]
    fn held_chats_share_no_read_mark_or_typing_even_when_queued_before_the_move() {
        use messenger_core::sqlite::inbox::{ParticipantChange, ThreadFolder, ThreadMeta};
        let dir = std::env::temp_dir().join(format!("messengpui-held-activity-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), "7").unwrap();
        let meta = |id: &str, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind: if encrypted { 15 } else { 1 },
            encrypted,
            last_activity_ms: 100,
            unread_count: Some(1),
            has_messages: false,
        };
        store.upsert_threads("7", &[meta("11", false), meta("13", true)]).unwrap();
        let message = |id: &str, thread: &str| InboxMessage {
            id: id.into(),
            thread_id: thread.into(),
            sender_id: "8".into(),
            body: "synthetic".into(),
            timestamp_ms: 100,
        };
        persist(&mut store, "7", &[], &[message("plain", "11"), message("sealed", "13")], &mut 0).unwrap();
        let shared = Shared::new(true);
        shared.set_share_activity(true);
        lock(&shared.status).e2ee.phase = crate::e2ee_connector::E2eePhase::Online;
        let file = |store: &mut InboxStore, folder| {
            let moves: Vec<_> = ["11", "13"].map(|id| (id.to_owned(), folder)).into();
            store.set_thread_folders("7", &moves).unwrap();
        };
        let queue = |id: usize| {
            assert!(shared.viewed("11".into(), "plain".into()));
            assert!(shared.viewed("13".into(), "sealed".into()));
            shared.composing("11".into(), SEND_PLAIN, id.is_multiple_of(2), Instant::now());
            shared.composing("13".into(), SEND_ENCRYPTED, id.is_multiple_of(2), Instant::now());
        };
        let sealed = || shared.take_commands();
        for (round, folder) in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden]
            .into_iter()
            .enumerate()
        {
            // Queued while the chats were still in the inbox, sent after they moved.
            file(&mut store, ThreadFolder::Inbox);
            queue(round);
            file(&mut store, folder);
            let mut gateway = Recorder::default();
            shared.drain_activity(&mut store, "7", &mut gateway);
            assert!(gateway.reads.is_empty() && gateway.typing.is_empty(), "{folder:?}");
            assert!(gateway.sealed_reads.is_empty(), "{folder:?}");
            assert_eq!(sealed(), 0, "{folder:?}");
        }
        // Opening it still cleared the unread count on this device.
        assert_eq!(store.thread_meta("11").unwrap().unwrap().unread_count, Some(0));
        for (round, folder) in [ThreadFolder::Archived, ThreadFolder::Inbox].into_iter().enumerate() {
            file(&mut store, folder);
            queue(round);
            let mut gateway = Recorder::default();
            shared.drain_activity(&mut store, "7", &mut gateway);
            assert_eq!(gateway.typing, [(11, false, round.is_multiple_of(2))], "{folder:?}");
            assert_eq!(gateway.reads, [11], "{folder:?}");
            assert_eq!(gateway.sealed_reads, [(13, 999)], "{folder:?}");
            // The encrypted read mark and typing signal.
            assert_eq!(sealed(), 2, "{folder:?}");
        }
        file(&mut store, ThreadFolder::Inbox);
        queue(0);
        // Person 8 is the other side of both chats.
        let both: Vec<_> = ["11", "13"]
            .into_iter()
            .flat_map(|id| {
                ["7", "8"].map(|contact| ParticipantChange::Add {
                    thread_id: id.into(),
                    contact_id: contact.into(),
                })
            })
            .collect();
        store.apply_participants("7", &both).unwrap();
        store.set_blocked("7", &[("8".into(), true)]).unwrap();
        let mut gateway = Recorder::default();
        shared.drain_activity(&mut store, "7", &mut gateway);
        assert!(gateway.reads.is_empty() && gateway.typing.is_empty());
        assert_eq!(sealed(), 0);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_chat_with_read_receipts_off_sends_no_read_mark_on_either_route() {
        use messenger_core::sqlite::inbox::ThreadMeta;
        let dir = std::env::temp_dir().join(format!("messengpui-receipts-off-activity-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), "7").unwrap();
        let meta = |id: &str, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind: if encrypted { 15 } else { 1 },
            encrypted,
            last_activity_ms: 100,
            unread_count: Some(1),
            has_messages: false,
        };
        // 11 and 13 are turned off below; 12 is a plain chat that is left alone.
        store.upsert_threads("7", &[meta("11", false), meta("12", false), meta("13", true)]).unwrap();
        let message = |id: &str, thread: &str| InboxMessage {
            id: id.into(),
            thread_id: thread.into(),
            sender_id: "8".into(),
            body: "synthetic".into(),
            timestamp_ms: 100,
        };
        persist(&mut store, "7", &[], &[message("a", "11"), message("b", "12"), message("c", "13")], &mut 0).unwrap();
        let shared = Shared::new(true);
        shared.set_share_activity(true);
        lock(&shared.status).e2ee.phase = crate::e2ee_connector::E2eePhase::Online;
        let open_all = || {
            for (thread, id) in [("11", "a"), ("12", "b"), ("13", "c")] {
                assert!(shared.viewed(thread.into(), id.into()));
            }
        };
        store.set_receipts_off("7", "11", true).unwrap();
        store.set_receipts_off("7", "13", true).unwrap();
        open_all();
        shared.composing("11".into(), SEND_PLAIN, true, Instant::now());
        let mut gateway = Recorder::default();
        shared.drain_activity(&mut store, "7", &mut gateway);
        assert_eq!(gateway.reads, [12], "only the chat left on");
        assert_eq!(shared.take_commands(), 0, "no encrypted read mark is even queued");
        assert!(gateway.sealed_reads.is_empty());
        assert_eq!(gateway.typing, [(11, false, true)], "the switch is about read receipts only");
        assert_eq!(store.thread_meta("11").unwrap().unwrap().unread_count, Some(0), "still read here");
        // Turned back on, both routes send again.
        store.set_receipts_off("7", "11", false).unwrap();
        store.set_receipts_off("7", "13", false).unwrap();
        open_all();
        let mut gateway = Recorder::default();
        shared.drain_activity(&mut store, "7", &mut gateway);
        assert_eq!(gateway.reads, [11, 12]);
        assert_eq!(shared.take_commands(), 1);
        // The account's switch wins: the chat's being on sends nothing.
        shared.set_sending_allowed(false);
        open_all();
        let mut gateway = Recorder::default();
        shared.drain_activity(&mut store, "7", &mut gateway);
        assert!(gateway.reads.is_empty());
        assert_eq!(shared.take_commands(), 0);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Person 8 is the other side of the plain one-to-one 11 and the encrypted one-to-one 13, and
    /// in group 12 with the account.
    struct Restricted {
        dir: PathBuf,
        store: InboxStore,
        shared: Shared,
    }

    impl Restricted {
        fn new() -> Self {
            use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
            let dir = std::env::temp_dir().join(format!("messengpui-restricted-activity-{}", rand::random::<u64>()));
            std::fs::create_dir(&dir).unwrap();
            let mut store = InboxStore::open(&dir.join("inbox.sqlite"), "7").unwrap();
            let meta = |id: &str, kind| ThreadMeta {
                thread_id: id.into(),
                name: None,
                kind,
                encrypted: kind == 15,
                last_activity_ms: 100,
                unread_count: Some(1),
                has_messages: false,
            };
            store.upsert_threads("7", &[meta("11", 1), meta("12", 2), meta("13", 15)]).unwrap();
            let message = |id: &str, thread: &str| InboxMessage {
                id: id.into(),
                thread_id: thread.into(),
                sender_id: "8".into(),
                body: "synthetic".into(),
                timestamp_ms: 100,
            };
            persist(&mut store, "7", &[], &[message("a", "11"), message("b", "12"), message("c", "13")], &mut 0).unwrap();
            let members: Vec<_> = ["11", "12", "13"]
                .into_iter()
                .flat_map(|id| {
                    ["7", "8"].map(|contact| ParticipantChange::Add { thread_id: id.into(), contact_id: contact.into() })
                })
                .collect();
            store.apply_participants("7", &members).unwrap();
            let shared = Shared::new(true);
            shared.set_share_activity(true);
            lock(&shared.status).e2ee.phase = crate::e2ee_connector::E2eePhase::Online;
            Self { dir, store, shared }
        }

        fn restrict(&mut self, on: bool) {
            assert!(self.store.set_restricted("7", "8", on).unwrap());
        }

        /// What the plain route was given, and how many encrypted signals were queued.
        fn drain(&mut self) -> (Recorder, usize) {
            let mut gateway = Recorder::default();
            self.shared.drain_activity(&mut self.store, "7", &mut gateway);
            (gateway, self.shared.take_commands())
        }

        /// The same signal toward the restricted one-to-one and the group.
        fn view(&self, thread: &str, id: &str) {
            assert!(self.shared.viewed(thread.into(), id.into()));
            self.shared.viewed("12".into(), "b".into());
        }

        fn compose(&self, thread: &str, route: i32, active: bool) {
            self.shared.composing(thread.into(), route, active, Instant::now());
            self.shared.composing("12".into(), SEND_PLAIN, active, Instant::now());
        }
    }

    impl Drop for Restricted {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn a_restricted_person_gets_no_plain_read_task() {
        let mut f = Restricted::new();
        f.restrict(true);
        f.view("11", "a");
        let (sent, encrypted) = f.drain();
        assert_eq!((sent.reads, encrypted), (vec![12], 0), "the group is unchanged");
        // Read on this device all the same, so the notification's action does what it can.
        assert_eq!(f.store.thread_meta("11").unwrap().unwrap().unread_count, Some(0));
        f.restrict(false);
        f.view("11", "a");
        assert_eq!(f.drain().0.reads, [11, 12]);
    }

    #[test]
    fn a_restricted_person_gets_no_encrypted_read_receipt() {
        let mut f = Restricted::new();
        f.restrict(true);
        f.view("13", "c");
        let (sent, receipts) = f.drain();
        assert_eq!((sent.sealed_reads, receipts), (vec![], 0));
        f.restrict(false);
        f.view("13", "c");
        let (sent, receipts) = f.drain();
        assert_eq!((sent.sealed_reads, receipts), (vec![(13, 999)], 1));
    }

    #[test]
    fn an_encrypted_chat_is_read_on_the_account_as_far_as_its_activity() {
        use messenger_core::sqlite::inbox::ThreadMeta;
        let mut f = Restricted::new();
        let now = i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap();
        let active = |f: &mut Restricted, at: i64| {
            f.store.upsert_threads("7", &[ThreadMeta { thread_id: "13".into(), name: None, kind: 15, encrypted: true,
                last_activity_ms: at as u64, unread_count: None, has_messages: false }]).unwrap();
        };
        let reads = |f: &mut Restricted, id: &str| {
            f.view("13", id);
            let (sent, receipts) = f.drain();
            (sent.sealed_reads, receipts)
        };
        // Our own message is the newest: the account is told, the other person has nothing to be told.
        let own = InboxMessage { id: "mine".into(), thread_id: "13".into(), sender_id: "7".into(), body: "synthetic".into(), timestamp_ms: 5000 };
        persist(&mut f.store, "7", &[], &[own], &mut 9).unwrap();
        active(&mut f, 5488);
        assert_eq!(reads(&mut f, "mine"), (vec![(13, 5999)], 0));
        // A reaction moved the activity past the newest message.
        active(&mut f, 90_000);
        assert_eq!(reads(&mut f, "mine"), (vec![(13, 90_000)], 0));
        // Without the encrypted connection that may be a message still to come, and so may one from just now.
        lock(&f.shared.status).e2ee.phase = crate::e2ee_connector::E2eePhase::Connecting;
        assert_eq!(reads(&mut f, "mine").0, [(13, 5999)]);
        lock(&f.shared.status).e2ee.phase = crate::e2ee_connector::E2eePhase::Online;
        active(&mut f, now);
        assert_eq!(reads(&mut f, "mine").0, [(13, 5999)]);
        // The switch for typing and read receipts holds back both.
        f.shared.set_share_activity(false);
        assert_eq!(reads(&mut f, "mine"), (vec![], 0));
    }

    #[test]
    fn a_restricted_person_gets_no_plain_typing_signal() {
        let mut f = Restricted::new();
        f.restrict(true);
        for active in [true, false] {
            f.compose("11", SEND_PLAIN, active);
            assert_eq!(f.drain().0.typing, [(12, true, active)]);
        }
        f.restrict(false);
        f.compose("11", SEND_PLAIN, true);
        assert_eq!(f.drain().0.typing, [(11, false, true), (12, true, true)]);
    }

    #[test]
    fn a_restricted_person_gets_no_encrypted_typing_signal() {
        let mut f = Restricted::new();
        f.restrict(true);
        for active in [true, false] {
            f.compose("13", SEND_ENCRYPTED, active);
            assert_eq!(f.drain().1, 0);
        }
        f.restrict(false);
        f.compose("13", SEND_ENCRYPTED, true);
        assert_eq!(f.drain().1, 1);
    }

    /// Mark as read on a notification names the newest message it showed. A newer
    /// one that arrived meanwhile must not be marked with it.
    #[test]
    fn a_read_mark_for_a_message_that_is_no_longer_the_newest_marks_nothing() {
        let dir = std::env::temp_dir().join(format!("messengpui-stale-read-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), "7").unwrap();
        store
            .upsert_threads("7", &[messenger_core::sqlite::inbox::ThreadMeta {
                thread_id: "11".into(),
                name: None,
                kind: 1,
                encrypted: false,
                last_activity_ms: 200,
                unread_count: Some(2),
                has_messages: false,
            }])
            .unwrap();
        let message = |id: &str, at: u64| InboxMessage {
            id: id.into(),
            thread_id: "11".into(),
            sender_id: "8".into(),
            body: "synthetic".into(),
            timestamp_ms: at,
        };
        persist(&mut store, "7", &[], &[message("shown", 100), message("newer", 200)], &mut 0).unwrap();
        let shared = Shared::new(true);
        let mut gateway = Recorder::default();
        assert!(shared.viewed("11".into(), "shown".into()));
        shared.drain_activity(&mut store, "7", &mut gateway);
        assert!(gateway.reads.is_empty());
        assert_eq!(store.thread_meta("11").unwrap().unwrap().unread_count, Some(2));
        assert!(shared.viewed("11".into(), "newer".into()));
        shared.drain_activity(&mut store, "7", &mut gateway);
        assert_eq!(gateway.reads, [11]);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_unread_mark_sends_nothing_and_survives_a_restart_and_a_sync() {
        use messenger_core::sqlite::inbox::{InboxReader, ThreadList, ThreadMeta};
        let dir = std::env::temp_dir().join(format!("messengpui-mark-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let chat = |id: &str, at: u64, unread| ThreadMeta { thread_id: id.into(), name: None, kind: 1,
            encrypted: false, last_activity_ms: at, unread_count: Some(unread), has_messages: false };
        let mut store = InboxStore::open(&path, "7").unwrap();
        store.upsert_threads("7", &[chat("11", 100, 0), chat("12", 200, 0), chat("13", 50, 3)]).unwrap();
        // One counter for both, as in a session: two saves in one millisecond need different checkpoints.
        let mut sequence = 0;
        for (id, thread) in [("a", "11"), ("b", "11")] {
            let message = InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: "8".into(),
                body: "synthetic".into(), timestamp_ms: 100 };
            persist(&mut store, "7", &[], &[message], &mut sequence).unwrap();
        }
        drop(store);
        let listed = |list| {
            InboxReader::default().thread_summaries_in_list(&path, "7", list, None, 10).unwrap().rows.into_iter()
                .map(|row| (row.thread.thread_id, row.marked, row.thread.unread_count))
                .collect::<Vec<_>>()
        };
        let row = |id: &str, marked, unread| (id.to_owned(), marked, Some(unread));
        assert_eq!(listed(ThreadList::Unread), [row("13", false, 3)]);
        // The newest message is what a read mark would name.
        assert_eq!(mark_unread(&path, "7", "11", true).as_deref(), Some("b"));
        assert_eq!(mark_unread(&path, "7", "12", true).as_deref(), Some(""));
        // A chat that is not saved gets no mark.
        assert_eq!(mark_unread(&path, "7", "99", true).as_deref(), Some(""));
        assert_eq!(listed(ThreadList::Unread), [row("12", true, 0), row("11", true, 0), row("13", false, 3)]);
        // A sync that says the chats are read elsewhere changes counts, never marks.
        let mut store = InboxStore::open(&path, "7").unwrap();
        store.upsert_threads("7", &[chat("11", 300, 0), chat("13", 300, 0)]).unwrap();
        store.sync_read_marks("7", &[("11".into(), 300)]).unwrap();
        drop(store);
        assert_eq!(listed(ThreadList::Unread), [row("11", true, 0), row("12", true, 0)]);
        assert_eq!(listed(ThreadList::Chats), [row("13", false, 0), row("11", true, 0), row("12", true, 0)]);
        let mut shared = Recorder::default();
        let mut store = InboxStore::open(&path, "7").unwrap();
        Shared::new(true).drain_activity(&mut store, "7", &mut shared);
        assert!(shared.reads.is_empty() && shared.typing.is_empty());
        drop(store);
        // Opening a chat removes its mark and no other; an unmarked one is left alone.
        assert!(!clear_mark_on_open(&path, "7", "13"));
        assert!(clear_mark_on_open(&path, "7", "12"));
        assert!(!clear_mark_on_open(&path, "7", "12"));
        assert_eq!(listed(ThreadList::Unread), [row("11", true, 0)]);
        assert_eq!(mark_unread(&path, "7", "12", true).as_deref(), Some(""));
        assert!(clear_mark_on_open(&path, "7", "12"), "a mark set after the first look is seen");
        assert_eq!(mark_unread(&path, "7", "11", false).as_deref(), Some("b"));
        assert!(listed(ThreadList::Unread).is_empty());
        assert_eq!(mark_unread(&path, "7", "12", true).as_deref(), Some(""));
        assert_eq!(mark_unread(&dir.join("missing.sqlite"), "7", "11", true), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_plain_group_names_its_typer_and_a_plain_one_to_one_does_not() {
        use messenger_core::sqlite::inbox::{ContactName, ThreadMeta};
        use messenger_protocol::lightspeed::TypingIndicator;
        let dir = std::env::temp_dir().join(format!("messengpui-typers-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), "7").unwrap();
        let chat = |id: &str, kind| ThreadMeta { thread_id: id.into(), name: None, kind, encrypted: false,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads("7", &[chat("11", 1), chat("12", 2)]).unwrap();
        store.upsert_contacts("7", &[ContactName { contact_id: "8".into(), name: Some("synthetic name".into()) }]).unwrap();
        let shared = Shared::new(true);
        let typing = |thread_key, sender_id| Record::Typing(TypingIndicator { thread_key, sender_id, typing: true });
        shared.plain_activity(&mut store, "7", &[typing(11, 8), typing(12, 8), typing(12, 7)]);
        assert_eq!(shared.typing_now("11"), Some(Vec::new()));
        assert_eq!(shared.typing_now("12"), Some(vec!["synthetic name".to_owned()]));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn typing_is_bounded_per_peer_expires_and_stays_out_of_status() {
        let mut state = Activity::default();
        let now = Instant::now();
        state.update("a", "1", true, None, now);
        state.update("a", "2", true, None, now);
        state.update("a", "1", false, None, now);
        // A one-to-one says that someone types, never who.
        assert_eq!(state.typing_now("a", now), Some(Vec::new()));
        assert_eq!(state.typing_now("b", now), None);
        state.update("a", "2", true, None, now + Duration::from_secs(4));
        assert!(state.typing_now("a", now + LIFETIME).is_some());
        assert!(state.typing_now("a", now + Duration::from_secs(10)).is_none());
        assert!(state.typing_threads(now + Duration::from_secs(10)).is_empty());
        state.update("g", "22", true, Some(String::new()), now);
        state.update("g", "11", true, Some("synthetic name".into()), now);
        state.update("h", "33", true, None, now);
        assert_eq!(state.typing_now("g", now), Some(vec!["synthetic name".into(), String::new()]));
        assert_eq!(state.typing_threads(now), ["g", "h"]);
        for i in 0..300 {
            state.update("g", &i.to_string(), true, None, now);
        }
        assert_eq!(state.inbound.len(), MAX_TYPERS);
        let shared = Shared::new(true);
        shared.composing("synthetic".into(), SEND_PLAIN, true, now);
        assert!(lock(&shared.activity).typing.is_empty());
        shared.set_share_activity(true);
        shared.composing("synthetic".into(), SEND_PLAIN, true, now);
        shared.composing("synthetic".into(), SEND_PLAIN, false, now);
        assert_eq!(lock(&shared.activity).typing.len(), 1);
        assert!(!lock(&shared.activity).typing[0].active);
        assert!(!shared.status_json().contains("synthetic"));
        shared.set_share_activity(false);
        assert!(lock(&shared.activity).typing.is_empty());
    }
}
