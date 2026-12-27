//! Plain sends stay on the socket thread except for a single bounded HTTP
//! upload. Only that thread can turn a completed upload into a message.

use std::sync::mpsc::{self, Receiver, TryRecvError};

use super::*;
use messenger_core::sqlite::{
    StorageError,
    inbox::{EarlierUpdate, HotEmoji, MAX_EMOJI_BYTES, MAX_EXTRAS, MessageKind, PlainEdit, ReplyExtra, ThreadPeer, ThreadRoute},
};
use messenger_protocol::{
    connector::{ChatOutcome, ReactionOutcome},
    e2ee_message::PhotoSet,
    lightspeed::{DeletedMessage, ReactionAction, ThreadType},
    mention,
    web_session::upload::{PlainUploads, valid_file, valid_large_file},
};
use messenger_e2ee::media::{Counted, Progress};

const MAX_WAIT: Duration = Duration::from_secs(45);
/// How long the deletion row may trail an answer that does not say either way.
const ANSWERED_WAIT: Duration = Duration::from_secs(10);

/// Uploads that may wait for the one under way. What they hold is in memory meanwhile.
const MAX_UPLOADS: usize = 3;
/// Sets whose uploads are remembered, so that one tried again uploads only what is missing.
const MAX_SETS: usize = 8;

pub(super) struct File {
    pub name: String,
    pub mime: String,
    pub caption: String,
    pub voice_note: bool,
    pub bytes: Zeroizing<Vec<u8>>,
    /// Set for one sent from disk; `bytes` is then empty.
    pub large: Option<Large>,
}

/// A file read as it is sent.
pub(super) struct Large {
    pub source: Box<dyn std::io::Read + Send>,
    pub length: u64,
    pub progress: Arc<Progress>,
}

enum Action {
    Message {
        text: String,
        reply: Option<String>,
        mentions: Vec<Mention>,
    },
    Reaction {
        target: String,
        emoji: String,
    },
    /// The quick emoji held to send it `size` times larger.
    Large {
        emoji: String,
        size: u8,
    },
    /// A saved message of a plain chat, passed on by its ID.
    Forward {
        source: String,
    },
    Modify {
        target: String,
        replacement: Option<String>,
    },
    /// Remove the message for this account only.
    Remove {
        target: String,
    },
    Upload(File),
    /// The uploads of a set go as one message, or none of them does.
    Settle { set: String, send: bool },
    Sticker {
        source: String,
        id: String,
        sticker: i64,
    },
    /// One a search or a pack listed, named by its ID alone.
    ListedSticker {
        sticker: i64,
    },
}

pub(super) struct Outgoing {
    request: u64,
    thread_key: i64,
    action: Action,
    /// The message a file or sticker replies to. Texts have theirs in the action.
    reply: Option<String>,
    /// The ID it goes out with, when it is one that may be tried again.
    id: Option<i64>,
    /// The pictures an upload goes together with, as one message.
    set: Option<PhotoSet>,
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
}

/// Java's parallel arrays for a send with mentions: one ID per mention, empty for everyone, and
/// an offset and length per mention. "Everyone" is addressed by the chat's own key.
pub(super) fn java_mentions(thread_key: i64, ids: &[String], spans: &[i32]) -> Option<Vec<Mention>> {
    if ids.is_empty() || ids.len() > MAX_MENTIONS || spans.len() != ids.len() * 2 {
        return None;
    }
    ids.iter()
        .zip(spans.chunks_exact(2))
        .map(|(id, span)| {
            Some(Mention {
                offset: u32::try_from(span[0]).ok()?,
                length: u32::try_from(span[1]).ok().filter(|length| *length > 0)?,
                everyone: id.is_empty(),
                id: if id.is_empty() { thread_key } else { key(id)? },
            })
        })
        .collect()
}

/// The last check before a mention leaves: the spans fit exactly the text being sent, the chat is
/// a plain group, and everyone named is still in it.
fn mention_allowed(
    store: &InboxStore,
    account: &str,
    thread_key: i64,
    text: &str,
    mentions: &[Mention],
) -> bool {
    let thread = thread_key.to_string();
    if !mention::fits(text, mentions)
        || mentions.iter().any(|m| m.everyone && m.id != thread_key)
        || !store
            .thread_route(account, &thread)
            .is_ok_and(|route| ThreadType(route.kind) == ThreadType::GROUP)
    {
        return false;
    }
    let targets: Vec<String> = mentions
        .iter()
        .map(|m| if m.everyone { String::new() } else { m.id.to_string() })
        .collect();
    let targets: Vec<&str> = targets.iter().map(String::as_str).collect();
    store.may_mention(account, &thread, &targets).unwrap_or(false)
}

pub(super) fn key(id: &str) -> Option<i64> {
    id.parse::<i64>()
        .ok()
        .filter(|k| *k > 0 && k.to_string() == id)
}

fn usable_emoji(emoji: &str) -> bool {
    emoji.len() <= MAX_EMOJI_BYTES && !emoji.chars().any(char::is_control)
}

pub(super) fn plain_route(route: ThreadRoute) -> bool {
    route.peer == ThreadPeer::NotEncrypted
        && matches!(ThreadType(route.kind), ThreadType::ONE_TO_ONE | ThreadType::GROUP)
}

pub(super) fn plain_thread(store: &InboxStore, account: &str, thread: &str) -> bool {
    store.thread_route(account, thread).is_ok_and(plain_route)
}

/// A plain thread that may be written into: not one in requests, spam or a hidden folder, and
/// not a one-to-one with a blocked person.
/// Incoming data uses [`plain_thread`], which cares about neither.
pub(super) fn open_plain_thread(store: &InboxStore, account: &str, thread: &str) -> bool {
    store
        .thread_route(account, thread)
        .is_ok_and(|route| route.held.is_none() && !route.blocked && plain_route(route))
}

fn valid_target(store: &InboxStore, thread: &str, id: &str) -> bool {
    valid_id(id)
        && matches!(store.message(id),Ok(Some(m)) if m.thread_id == thread)
        && store.message_detail(id).is_ok_and(|d| !d.unsent)
}

impl Shared {
    pub(crate) fn queue_text(&self, thread_key: i64, text: &str) -> Option<u64> {
        self.queue_message(thread_key, text, None)
    }

    /// One held quick emoji. Refused outside the three sizes and for anything but a short emoji.
    pub(crate) fn queue_large(&self, thread_key: i64, emoji: &str, size: u8) -> Option<u64> {
        if !(1..=3).contains(&size) || emoji.trim().is_empty() || !usable_emoji(emoji) {
            return None;
        }
        self.queue_plain(thread_key, Action::Large { emoji: emoji.into(), size })
    }

    /// Passes on a saved message of any plain chat. The worker checks it against the store.
    pub(super) fn queue_forward(&self, thread: &str, source: &str) -> Option<u64> {
        if !valid_id(source) {
            return None;
        }
        self.queue_plain(key(thread)?, Action::Forward { source: source.into() })
    }

    pub(super) fn queue_message(
        &self,
        thread_key: i64,
        text: &str,
        reply: Option<&str>,
    ) -> Option<u64> {
        self.queue_mention(thread_key, text, reply, Vec::new())
    }

    /// [`Self::queue_message`] with mentions. Without any it is exactly that send.
    pub(super) fn queue_mention(
        &self,
        thread_key: i64,
        text: &str,
        reply: Option<&str>,
        mentions: Vec<Mention>,
    ) -> Option<u64> {
        if !mentions.is_empty() && !mention::fits(text, &mentions) {
            return None;
        }
        if text.trim().is_empty()
            || text.len() > MAX_TEXT_BYTES
            || reply.is_some_and(|id| !valid_id(id))
        {
            return None;
        }
        self.queue_plain(
            thread_key,
            Action::Message {
                text: text.into(),
                reply: reply.map(str::to_owned),
                mentions,
            },
        )
    }

    pub(super) fn queue_modify(
        &self,
        thread: &str,
        target: &str,
        replacement: Option<&str>,
    ) -> Option<u64> {
        if !valid_id(target)
            || replacement.is_some_and(|s| s.trim().is_empty() || s.len() > MAX_TEXT_BYTES)
        {
            return None;
        }
        self.queue_plain(
            key(thread)?,
            Action::Modify {
                target: target.into(),
                replacement: replacement.map(str::to_owned),
            },
        )
    }

    /// A sticker this session listed, for a plain chat.
    pub(super) fn queue_listed_sticker(&self, thread: &str, sticker: i64, reply: Option<String>) -> Option<u64> {
        if !self.listed_sticker(sticker) {
            return None;
        }
        self.queue_reply(key(thread)?, Action::ListedSticker { sticker }, reply)
    }

    pub(super) fn queue_remove(&self, thread: &str, target: &str) -> Option<u64> {
        if !valid_id(target) {
            return None;
        }
        self.queue_plain(
            key(thread)?,
            Action::Remove {
                target: target.into(),
            },
        )
    }

    pub(super) fn queue_sticker(
        &self,
        thread: &str,
        source: &str,
        id: &str,
        expected: i64,
        reply: Option<String>,
    ) -> Option<u64> {
        if !self.sending_allowed() || !valid_id(id) {
            return None;
        }
        let thread_key = key(thread)?;
        key(source)?;
        // In-memory lookup only on the JNI thread. Revalidated against the store by the worker.
        let sticker = lock(&self.pictures).attachments.get(source, id)?.sticker?;
        if expected != sticker {
            return None;
        }
        self.queue_reply(
            thread_key,
            Action::Sticker {
                source: source.into(),
                id: id.into(),
                sticker,
            },
            reply,
        )
    }

    pub(super) fn queue_plain_file(&self, thread: &str, file: File, reply: Option<String>) -> Option<u64> {
        self.queue_plain_part(thread, file, reply, None)
    }

    /// [`Self::queue_plain_file`] for one of several pictures. It is uploaded and then held until
    /// [`Self::settle_set`].
    pub(super) fn queue_plain_part(
        &self,
        thread: &str,
        file: File,
        reply: Option<String>,
        set: Option<PhotoSet>,
    ) -> Option<u64> {
        let usable = match &file.large {
            Some(large) => valid_large_file(&file.name, &file.mime, file.voice_note, large.length),
            None => valid_file(&file.name, &file.mime, file.voice_note, file.bytes.len()),
        };
        if !usable
            || (!file.caption.is_empty() && (file.caption.len() > MAX_TEXT_BYTES
                || file.caption.trim().is_empty() || file.voice_note))
        {
            return None;
        }
        self.queue_part(key(thread)?, Action::Upload(file), reply, set)
    }

    /// No picture of this set is on its way any more. What is held goes as one message, or nothing of it
    /// does. Harmless when nothing is held.
    pub(super) fn settle_set(&self, set: String, send: bool) {
        lock(&self.outgoing).push_back(Outgoing {
            request: 0,
            thread_key: 0,
            action: Action::Settle { set, send },
            reply: None,
            id: None,
            set: None,
        });
        self.waker.wake();
    }

    pub(super) fn queue_plain_reaction(
        &self,
        thread: &str,
        target: &str,
        emoji: &str,
    ) -> Option<u64> {
        if !valid_id(target) || !usable_emoji(emoji) {
            return None;
        }
        self.queue_plain(
            key(thread)?,
            Action::Reaction {
                target: target.into(),
                emoji: emoji.into(),
            },
        )
    }

    fn queue_plain(&self, thread_key: i64, action: Action) -> Option<u64> {
        self.queue_reply(thread_key, action, None)
    }

    fn queue_reply(&self, thread_key: i64, action: Action, reply: Option<String>) -> Option<u64> {
        self.queue_part(thread_key, action, reply, None)
    }

    fn queue_part(
        &self,
        thread_key: i64,
        action: Action,
        reply: Option<String>,
        set: Option<PhotoSet>,
    ) -> Option<u64> {
        if reply.as_deref().is_some_and(|id| !valid_id(id)) {
            return None;
        }
        if !self.sending_allowed() || thread_key <= 0 || self.stop.load(Ordering::Acquire) {
            return None;
        }
        let mut queue = lock(&self.outgoing);
        let mut status = lock(&self.status);
        if matches!(
            status.phase,
            Phase::Failed | Phase::Disconnected | Phase::Stopped
        ) || status.sends.values().filter(|s| s.pending()).count() >= MAX_PENDING_SENDS
        {
            return None;
        }
        let state = if matches!(action, Action::Upload(_)) {
            // The one under way counts too, even after the queue drains.
            if status.sends.values().filter(|s| **s == SendState::Uploading).count() >= MAX_UPLOADS {
                return None;
            }
            SendState::Uploading
        } else {
            SendState::Queued
        };
        let request = self.next_request.fetch_add(1, Ordering::Relaxed);
        status.track_send(request, state);
        if let Action::Upload(File { large: Some(large), .. }) = &action {
            large.progress.begin(large.length);
            let active = transfers::Active { progress: large.progress.clone(), encrypted: false };
            lock(&self.uploads).insert(request, active);
        }
        queue.push_back(Outgoing {
            request,
            thread_key,
            action,
            reply,
            id: super::take_send_id(),
            set,
        });
        self.waker.wake();
        Some(request)
    }

    fn plain_state(&self, request: u64, state: SendState) {
        let mut status = lock(&self.status);
        // An upload refused before it started is settled too, or no large file could follow it.
        if !state.pending() {
            lock(&self.uploads).remove(&request);
        }
        status.track_send(request, state);
    }

    pub(super) fn finish_plain(&self) {
        lock(&self.outgoing).clear();
        let mut status = lock(&self.status);
        self.stop_uploads(&mut status, Some(false), ("session_ended", 0));
        for state in status.sends.values_mut() {
            if state.pending() {
                // One still waiting was never written, so its text can go back.
                *state = SendState::Failed(if matches!(state, SendState::Queued | SendState::Held) { "never_left" } else { "session_ended" });
            }
        }
    }
}

trait Gateway {
    /// Stated before every request, so that none takes the ID of one that stopped short.
    fn name_next(&mut self, id: Option<i64>);
    fn allowed(&self, key: i64) -> bool;
    fn modify(&mut self, key: i64, target: &str, replacement: Option<&str>) -> Option<i64>;
    fn remove(&mut self, key: i64, target: &str) -> Option<i64>;
    fn message(&mut self, key: i64, text: &str, reply: Option<&str>, mentions: &[Mention]) -> Option<i64>;
    fn attachments(&mut self, key: i64, ids: &[i64], caption: &str, reply: Option<&str>) -> Option<i64>;
    fn sticker(&mut self, key: i64, id: i64, reply: Option<&str>) -> Option<i64>;
    fn large(&mut self, key: i64, emoji: &str, size: u8) -> Option<i64>;
    fn forward(&mut self, key: i64, source: &str) -> Option<i64>;
    fn reaction(&mut self, key: i64, id: &str, emoji: &str) -> Option<(i64, i64)>;
}

impl Gateway for Connector {
    fn name_next(&mut self, id: Option<i64>) {
        Connector::name_next(self, id);
    }
    fn modify(&mut self, key: i64, target: &str, replacement: Option<&str>) -> Option<i64> {
        self.modify_message(key, target, replacement).ok()
    }
    fn remove(&mut self, key: i64, target: &str) -> Option<i64> {
        self.remove_message(key, target).ok()
    }
    fn allowed(&self, key: i64) -> bool {
        self.allows_plain(key)
    }
    fn message(&mut self, key: i64, text: &str, reply: Option<&str>, mentions: &[Mention]) -> Option<i64> {
        if !mentions.is_empty() {
            return self.send_mention(key, text, reply, mentions).ok();
        }
        match reply {
            Some(target) => self.send_reply(key, target, text),
            None => self.send_text(key, text),
        }
        .ok()
    }
    fn sticker(&mut self, key: i64, id: i64, reply: Option<&str>) -> Option<i64> {
        self.send_sticker(key, id, reply).ok()
    }
    fn large(&mut self, key: i64, emoji: &str, size: u8) -> Option<i64> {
        self.send_large_emoji(key, emoji, size).ok()
    }
    fn forward(&mut self, key: i64, source: &str) -> Option<i64> {
        self.forward_message(key, source).ok()
    }
    fn attachments(&mut self, key: i64, ids: &[i64], caption: &str, reply: Option<&str>) -> Option<i64> {
        self.send_attachments(key, ids, caption, reply).ok()
    }
    fn reaction(&mut self, key: i64, id: &str, emoji: &str) -> Option<(i64, i64)> {
        self.send_reaction(key, id, emoji).ok()
    }
}

struct Reaction {
    request: u64,
    thread: String,
    target: String,
    emoji: String,
    stamp: i64,
    expires: Instant,
}

struct Modification {
    request: u64,
    thread: String,
    target: String,
    replacement: Option<String>,
    expires: Instant,
}

struct Removal {
    request: u64,
    thread_key: i64,
    target: String,
    expires: Instant,
}

struct Transfer {
    /// See [`Outgoing::id`].
    id: Option<i64>,
    request: u64,
    thread_key: i64,
    caption: String,
    reply: Option<String>,
    set: Option<PhotoSet>,
    result: Receiver<Option<i64>>,
    /// Set for a file sent from disk, which can be cancelled.
    progress: Option<Arc<Progress>>,
}

pub(super) type Upload = dyn Fn(i64, File) -> Option<i64> + Send + Sync;

/// One uploaded picture of a set.
struct Part {
    fbid: i64,
    caption: String,
    reply: Option<String>,
    id: Option<i64>,
    /// The send that waits for the rest. None once that ended: the upload can still be used.
    request: Option<u64>,
}

/// The uploads of pictures that go as one message, by their place among them.
struct Together {
    thread_key: i64,
    parts: BTreeMap<u32, Part>,
}

#[derive(Default)]
pub(super) struct Outbox {
    upload: Option<Arc<Upload>>,
    transfer: Option<Transfer>,
    /// Uploads whose turn has not come.
    waiting: VecDeque<Outgoing>,
    sets: HashMap<String, Together>,
    messages: HashMap<i64, (Vec<u64>, Instant)>,
    reactions: HashMap<i64, Reaction>,
    modifications: HashMap<i64, Modification>,
    removals: HashMap<i64, Removal>,
}

impl Outbox {
    pub(super) fn new(uploads: Option<PlainUploads>, http: ReqwestHttp) -> Self {
        let upload = uploads.map(|uploads| {
            Arc::new(move |key, file: File| {
                match file.large {
                    Some(large) => uploads.upload_from(
                        &http,
                        key,
                        &file.name,
                        &file.mime,
                        file.voice_note,
                        Counted::new(large.source, large.progress),
                        large.length,
                    ),
                    None => uploads.upload(
                        &http,
                        key,
                        &file.name,
                        &file.mime,
                        file.voice_note,
                        file.bytes,
                    ),
                }
                .ok()
            }) as Arc<Upload>
        });
        Self {
            upload,
            ..Self::default()
        }
    }

    /// The session's plain upload, shared with a group photo change.
    pub(super) fn uploader(&self) -> Option<Arc<Upload>> {
        self.upload.clone()
    }

    pub(super) fn drain(
        &mut self,
        connector: &mut Connector,
        store: &InboxStore,
        account: &str,
        shared: &Arc<Shared>,
    ) {
        self.dispatch(connector, store, account, shared, Instant::now());
    }

    fn dispatch(
        &mut self,
        gateway: &mut impl Gateway,
        store: &InboxStore,
        account: &str,
        shared: &Arc<Shared>,
        now: Instant,
    ) {
        let expire = |id, until| {
            if now < until {
                return true;
            }
            shared.plain_state(id, SendState::Failed("unconfirmed"));
            false
        };
        self.messages.retain(|_, (ids, until)| {
            // Each is told; all of one message share the time.
            ids.iter().fold(true, |_, id| expire(*id, *until))
        });
        self.reactions.retain(|_, r| expire(r.request, r.expires));
        self.modifications
            .retain(|_, m| expire(m.request, m.expires));
        self.removals
            .retain(|_, r| expire(r.request, r.expires));
        let allowed = |gateway: &_, key: i64| {
            shared.sending_allowed()
                && !shared.stop.load(Ordering::Acquire)
                && Gateway::allowed(gateway, key)
                && open_plain_thread(store, account, &key.to_string())
        };
        // A cancelled one is settled already. Its worker ends by itself.
        if self.transfer.as_ref().is_some_and(|t| t.progress.as_ref().is_some_and(|p| p.cancelled())) {
            self.transfer = None;
        }
        if let Some(transfer) = self.transfer.take() {
            let Transfer {
                request,
                id: id_for,
                thread_key,
                set: ref together,
                ..
            } = transfer;
            match transfer.result.try_recv() {
                Err(TryRecvError::Empty) => self.transfer = Some(transfer),
                // Whoever takes the entry settles it: a cancel that came first wins.
                _ if transfer.progress.is_some() && lock(&shared.uploads).remove(&request).is_none() => {}
                // It may have been unsent while the file was on its way.
                Ok(Some(_)) if transfer.reply.as_deref()
                    .is_some_and(|target| !valid_target(store, &thread_key.to_string(), target)) =>
                    shared.plain_state(request, SendState::Failed("unknown_message")),
                Ok(Some(fbid)) if fbid > 0 && allowed(gateway, thread_key) => match together {
                    Some(set) => {
                        let part = Part { fbid, caption: transfer.caption, reply: transfer.reply, id: id_for,
                            request: Some(request) };
                        self.hold(shared, thread_key, set, part);
                    }
                    None => {
                        gateway.name_next(id_for);
                        let sent = gateway.attachments(thread_key, &[fbid], &transfer.caption, transfer.reply.as_deref());
                        self.track_message(shared, &[request], sent, now);
                    }
                },
                Ok(Some(_)) => shared.plain_state(request, SendState::Failed("thread_changed")),
                _ => shared.plain_state(request, SendState::Failed("upload_failed")),
            }
        }
        let outgoing = std::mem::take(&mut *lock(&shared.outgoing));
        for Outgoing {
            request,
            thread_key,
            action,
            reply: quoted,
            id,
            set: together,
        } in outgoing
        {
            if let Action::Settle { set, send } = &action {
                self.settle(gateway, store, shared, set, *send, &allowed, now);
                continue;
            }
            gateway.name_next(id);
            if !allowed(gateway, thread_key) {
                shared.plain_state(request, SendState::Failed("thread_changed"));
                continue;
            }
            let thread = thread_key.to_string();
            if quoted.as_deref().is_some_and(|target| !valid_target(store, &thread, target)) {
                shared.plain_state(request, SendState::Failed("unknown_message"));
                continue;
            }
            match action {
                Action::Message { text, reply, mentions } => {
                    if reply
                        .as_deref()
                        .is_some_and(|target| !valid_target(store, &thread, target))
                    {
                        shared.plain_state(request, SendState::Failed("unknown_message"));
                        continue;
                    }
                    if !mentions.is_empty()
                        && !mention_allowed(store, account, thread_key, &text, &mentions)
                    {
                        shared.plain_state(request, SendState::Failed("mention_changed"));
                        continue;
                    }
                    self.track_message(
                        shared,
                        &[request],
                        gateway.message(thread_key, &text, reply.as_deref(), &mentions),
                        now,
                    );
                }
                Action::Modify {
                    target,
                    replacement,
                } => {
                    let original = store.message(&target).ok().flatten();
                    let Some(original) =
                        original.filter(|m| m.thread_id == thread && m.sender_id == account)
                    else {
                        shared.plain_state(request, SendState::Failed("not_your_message"));
                        continue;
                    };
                    let allowed = store.message_detail(&target).is_ok_and(|d| {
                        !d.unsent && (replacement.is_none() || d.kind == MessageKind::Text)
                    });
                    if !allowed
                        || replacement.as_deref() == Some(&original.body)
                        || self.modifications.values().any(|m| m.target == target)
                    {
                        shared.plain_state(request, SendState::Failed("unknown_message"));
                        continue;
                    }
                    if let Some(task) = gateway.modify(thread_key, &target, replacement.as_deref())
                    {
                        self.modifications.insert(
                            task,
                            Modification {
                                request,
                                thread,
                                target,
                                replacement,
                                expires: now + MAX_WAIT,
                            },
                        );
                        shared.plain_state(request, SendState::Sent);
                    } else {
                        shared.plain_state(request, SendState::Failed("not_sent"));
                    }
                }
                Action::Remove { target } => {
                    if !valid_target(store, &thread, &target)
                        || self.removals.values().any(|r| r.target == target)
                    {
                        shared.plain_state(request, SendState::Failed("unknown_message"));
                        continue;
                    }
                    if let Some(task) = gateway.remove(thread_key, &target) {
                        self.removals.insert(
                            task,
                            Removal {
                                request,
                                thread_key,
                                target,
                                expires: now + MAX_WAIT,
                            },
                        );
                        shared.plain_state(request, SendState::Sent);
                    } else {
                        shared.plain_state(request, SendState::Failed("not_sent"));
                    }
                }
                Action::Reaction { target, emoji } => {
                    if !valid_target(store, &thread, &target) {
                        shared.plain_state(request, SendState::Failed("unknown_message"));
                        continue;
                    }
                    if let Some((task, stamp)) = gateway.reaction(thread_key, &target, &emoji) {
                        self.reactions.insert(
                            task,
                            Reaction {
                                request,
                                thread,
                                target,
                                emoji,
                                stamp,
                                expires: now + MAX_WAIT,
                            },
                        );
                        shared.plain_state(request, SendState::Sent);
                    } else {
                        shared.plain_state(request, SendState::Failed("not_sent"));
                    }
                }
                Action::Large { emoji, size } => {
                    self.track_message(shared, &[request], gateway.large(thread_key, &emoji, size), now);
                }
                Action::Forward { source } => {
                    let from = store.message(&source).ok().flatten().map(|m| m.thread_id);
                    if !from.is_some_and(|from| {
                        plain_thread(store, account, &from) && valid_target(store, &from, &source)
                    }) {
                        shared.plain_state(request, SendState::Failed("unknown_message"));
                        continue;
                    }
                    self.track_message(shared, &[request], gateway.forward(thread_key, &source), now);
                }
                Action::Sticker {
                    source,
                    id,
                    sticker,
                } => {
                    if !plain_thread(store, account, &source)
                        || shared.sticker(&source, &id) != Some(sticker)
                    {
                        shared.plain_state(request, SendState::Failed("unknown_message"));
                        continue;
                    }
                    self.track_message(shared, &[request], gateway.sticker(thread_key, sticker, quoted.as_deref()), now);
                }
                Action::ListedSticker { sticker } => {
                    if !shared.listed_sticker(sticker) {
                        shared.plain_state(request, SendState::Failed("unknown_message"));
                        continue;
                    }
                    self.track_message(shared, &[request], gateway.sticker(thread_key, sticker, quoted.as_deref()), now);
                }
                Action::Upload(file) => self.waiting.push_back(Outgoing {
                    request, thread_key, action: Action::Upload(file), reply: quoted, id, set: together,
                }),
                Action::Settle { .. } => {}
            }
        }
        while self.transfer.is_none() {
            let Some(next) = self.waiting.pop_front() else { break };
            if allowed(gateway, next.thread_key) {
                self.upload(shared, next);
            } else {
                shared.plain_state(next.request, SendState::Failed("thread_changed"));
            }
        }
    }

    /// Starts one upload, unless it was given up while it waited or is known already.
    fn upload(&mut self, shared: &Arc<Shared>, next: Outgoing) {
        let Outgoing { request, thread_key, action: Action::Upload(mut file), reply, id, set } = next else { return };
        let progress = file.large.as_ref().map(|large| large.progress.clone());
        if progress.as_ref().is_some_and(|p| p.cancelled()) {
            return;
        }
        // Only the send task needs the caption. Keep it out of the upload request.
        let caption = std::mem::take(&mut file.caption);
        let known = set.as_ref().and_then(|set| {
            let known = self.sets.get(&set.id).filter(|known| known.thread_key == thread_key)?;
            known.parts.get(&set.index).filter(|part| part.request.is_none()).map(|part| part.fbid)
        });
        if let (Some(set), Some(fbid)) = (&set, known) {
            // Whoever takes the entry settles it, as after an upload.
            if progress.is_none() || lock(&shared.uploads).remove(&request).is_some() {
                self.hold(shared, thread_key, set, Part { fbid, caption, reply, id, request: Some(request) });
            }
            return;
        }
        let Some(upload) = self.upload.clone() else {
            shared.plain_state(request, SendState::Failed("upload_failed"));
            return;
        };
        let (tx, result) = mpsc::sync_channel(1);
        let session = Arc::clone(shared);
        let worker = std::thread::Builder::new()
            .name("plain-upload".into())
            .spawn(move || {
                if !session.stop.load(Ordering::Acquire) && session.sending_allowed() {
                    let _ = tx.send(upload(thread_key, file));
                    session.waker.wake();
                }
            });
        if worker.is_err() {
            shared.plain_state(request, SendState::Failed("upload_failed"));
        } else {
            self.transfer = Some(Transfer { request, id, thread_key, caption, reply, set, result, progress });
        }
    }

    /// Keeps an uploaded picture until the rest of its set is there.
    fn hold(&mut self, shared: &Shared, thread_key: i64, set: &PhotoSet, part: Part) {
        if self.sets.len() >= MAX_SETS && !self.sets.contains_key(&set.id) {
            self.sets.retain(|_, kept| kept.parts.values().any(|part| part.request.is_some()));
        }
        let kept = self.sets.entry(set.id.clone())
            .or_insert_with(|| Together { thread_key, parts: BTreeMap::new() });
        let request = part.request;
        if kept.thread_key != thread_key {
            if let Some(request) = request {
                shared.plain_state(request, SendState::Failed("thread_changed"));
            }
            return;
        }
        kept.parts.insert(set.index, part);
        if let Some(request) = request {
            shared.plain_state(request, SendState::Held);
        }
    }

    /// Sends what is held of a set as one message, or gives it back for another try.
    #[allow(clippy::too_many_arguments)]
    fn settle<G: Gateway>(
        &mut self,
        gateway: &mut G,
        store: &InboxStore,
        shared: &Shared,
        set: &str,
        send: bool,
        allowed: &impl Fn(&G, i64) -> bool,
        now: Instant,
    ) {
        let Some(kept) = self.sets.get_mut(set) else { return };
        if !send {
            for part in kept.parts.values_mut() {
                if let Some(request) = part.request.take() {
                    shared.plain_state(request, SendState::Failed("set_incomplete"));
                }
            }
            return;
        }
        let Some(Together { thread_key, parts }) = self.sets.remove(set) else { return };
        let parts: Vec<Part> = parts.into_values().filter(|part| part.request.is_some()).collect();
        let Some(first) = parts.first() else { return };
        let requests: Vec<u64> = parts.iter().filter_map(|part| part.request).collect();
        let caption = parts.iter().map(|part| part.caption.as_str()).find(|words| !words.is_empty()).unwrap_or("");
        let reply = parts.iter().find_map(|part| part.reply.as_deref());
        let refused = if !allowed(gateway, thread_key) {
            Some("thread_changed")
        } else if reply.is_some_and(|target| !valid_target(store, &thread_key.to_string(), target)) {
            Some("unknown_message")
        } else {
            None
        };
        if let Some(why) = refused {
            for request in requests {
                shared.plain_state(request, SendState::Failed(why));
            }
            return;
        }
        let ids: Vec<i64> = parts.iter().map(|part| part.fbid).collect();
        gateway.name_next(first.id);
        let sent = gateway.attachments(thread_key, &ids, caption, reply);
        self.track_message(shared, &requests, sent, now);
    }

    fn track_message(&mut self, shared: &Shared, requests: &[u64], otid: Option<i64>, now: Instant) {
        if let Some(id) = otid {
            self.messages.insert(id, (requests.to_vec(), now + MAX_WAIT));
        }
        for request in requests {
            shared.plain_state(*request, if otid.is_some() { SendState::Sent } else { SendState::Failed("not_sent") });
        }
    }

    /// Names the saved message of each send this page tells of, by the offline ID the send was made
    /// with. Run before the page is saved.
    pub(super) fn name_sends(&self, shared: &Shared, records: &[Record]) {
        for record in records {
            let (otid, message_id) = match record {
                Record::Message(m) => (m.offline_threading_id.as_deref(), &m.message_id),
                Record::SendConfirmed(c) => (Some(c.offline_threading_id.as_str()), &c.message_id),
                _ => continue,
            };
            let sent = otid.and_then(|otid| otid.parse::<i64>().ok()).and_then(|otid| self.messages.get(&otid));
            for request in sent.iter().flat_map(|(requests, _)| requests) {
                lock(&shared.status).name_send(*request, message_id);
            }
        }
    }

    pub(super) fn message_result(&mut self, shared: &Shared, otid: i64, state: SendState) {
        for request in self.messages.remove(&otid).into_iter().flat_map(|(requests, _)| requests) {
            shared.plain_state(request, state.clone());
        }
    }

    pub(super) fn modification_failed(&mut self, shared: &Shared, task: i64, rejected: bool) {
        if let Some(m) = self.modifications.remove(&task) {
            shared.plain_state(
                m.request,
                SendState::Failed(if rejected { "rejected" } else { "unconfirmed" }),
            );
        }
    }

    /// A generic success is insufficient. The exact replacement may arrive
    /// later on the sync stream. Never retry, and only accept the stored result.
    pub(super) fn observe_modifications(
        &mut self,
        shared: &Shared,
        store: &InboxStore,
        account: &str,
        records: &[Record],
    ) {
        self.modifications.retain(|_, pending| {
            let relevant = records.iter().any(|row| match row {
                Record::MessageEdited(e) => {
                    e.message_id == pending.target
                        && e.edit_count > 0
                        && pending.replacement.as_deref() == Some(e.text.as_str())
                }
                Record::MessageUnsent(m) => {
                    pending.replacement.is_none()
                        && m.message_id == pending.target
                        && m.thread_key.to_string() == pending.thread
                }
                Record::Message(m) => {
                    m.message_id == pending.target
                        && m.thread_key.to_string() == pending.thread
                        && if m.is_unsent {
                            pending.replacement.is_none()
                        } else {
                            m.edit_count.is_some() && m.text == pending.replacement
                        }
                }
                _ => false,
            });
            if !relevant || !plain_thread(store, account, &pending.thread) {
                return true;
            }
            let Ok(Some(row)) = store.message(&pending.target) else {
                return true;
            };
            let Ok(detail) = store.message_detail(&pending.target) else {
                return true;
            };
            if row.thread_id != pending.thread || row.sender_id != account {
                return true;
            }
            let confirmed = match &pending.replacement {
                Some(text) => !detail.unsent && detail.edited && row.body == *text,
                None => detail.unsent,
            };
            if confirmed {
                shared.plain_state(pending.request, SendState::Confirmed);
            }
            !confirmed
        });
    }

    /// Done once the deletion row is here and the saved message is gone.
    pub(super) fn observe_removals(
        &mut self,
        shared: &Shared,
        store: &InboxStore,
        records: &[Record],
    ) {
        self.removals.retain(|_, pending| {
            let deleted = records.iter().any(|row| {
                matches!(row, Record::MessageDeleted(m)
                    if m.thread_key == pending.thread_key && m.message_id == pending.target)
            });
            let done = deleted && matches!(store.message(&pending.target), Ok(None));
            if done {
                shared.plain_state(pending.request, SendState::Confirmed);
            }
            !done
        });
    }

    /// The answer to a removal task. A confirmed one stands in for a deletion row
    /// that has not arrived, and takes the same path into the inbox.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn removal_result(
        &mut self,
        shared: &Shared,
        store: &mut InboxStore,
        account: &str,
        pages: &mut attachments::Incoming,
        sequence: &mut u64,
        task: i64,
        outcome: ChatOutcome,
        now: Instant,
    ) -> Result<(), (&'static str, &'static str)> {
        let Some(pending) = self.removals.get_mut(&task) else {
            return Ok(());
        };
        let failed = match outcome {
            ChatOutcome::Rejected => "rejected",
            ChatOutcome::Unanswered => "unconfirmed",
            ChatOutcome::Answered | ChatOutcome::Dequeued => {
                pending.expires = pending.expires.min(now + ANSWERED_WAIT);
                return Ok(());
            }
            ChatOutcome::Confirmed => {
                let records = [Record::MessageDeleted(DeletedMessage {
                    thread_key: pending.thread_key,
                    message_id: pending.target.clone(),
                })];
                let (_, changes) = pages.apply_page(
                    shared,
                    store,
                    account,
                    &records,
                    &[],
                    Vec::new(),
                    sequence,
                )?;
                lock(&shared.status).changes += changes as u64;
                self.observe_removals(shared, store, &records);
                return Ok(());
            }
        };
        shared.plain_state(pending.request, SendState::Failed(failed));
        self.removals.remove(&task);
        Ok(())
    }

    pub(super) fn reaction_result(
        &mut self,
        shared: &Shared,
        store: &mut InboxStore,
        account: &str,
        task: i64,
        outcome: ReactionOutcome,
    ) {
        let Some(r) = self.reactions.remove(&task) else {
            return;
        };
        let state = match outcome {
            ReactionOutcome::Rejected => SendState::Failed("rejected"),
            ReactionOutcome::Unconfirmed => SendState::Failed("unconfirmed"),
            ReactionOutcome::Confirmed => {
                if plain_thread(store, account, &r.thread)
                    && valid_target(store, &r.thread, &r.target)
                {
                    let _writer = inbox_write_lock();
                    match store.apply_reaction(
                        account,
                        &r.target,
                        account,
                        &r.emoji,
                        r.stamp as u64,
                    ) {
                        Ok(messenger_core::sqlite::inbox::ChangeOutcome::Applied) => {
                            lock(&shared.status).changes += 1
                        }
                        Ok(_) => (),
                        Err(_) => {
                            lock(&shared.status).note_error("storage: sent reaction unavailable")
                        }
                    }
                }
                SendState::Confirmed
            }
        };
        shared.plain_state(r.request, state);
    }
}

/// Full rows can first arrive already edited or replace an older body.
/// Advance existing versions before insertion to avoid a false ID conflict.
/// Repeat after insertion to cover new rows and standalone updates.
pub(super) fn edits(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
    after: bool,
) -> Result<usize, (&'static str, &'static str)> {
    let mut rows = Vec::new();
    for record in records {
        match record {
            Record::Message(m) if !m.is_unsent && !m.is_admin_message && m.thread_key > 0 => {
                if let (Some(n), Some(text), Some(sender)) =
                    (m.edit_count, m.text.as_deref(), m.sender_id)
                {
                    rows.push((
                        m.message_id.as_str(),
                        Some((m.thread_key.to_string(), sender.to_string())),
                        n,
                        text,
                    ));
                }
            }
            Record::MessageEdited(e) if after => {
                rows.push((e.message_id.as_str(), None, e.edit_count, e.text.as_str()))
            }
            _ => {}
        }
    }
    if rows.is_empty() {
        return Ok(0);
    }
    let _writer = inbox_write_lock();
    let mut changed = 0;
    for chunk in rows.chunks(messenger_core::sqlite::inbox::MAX_CHANGES) {
        let updates: Vec<_> = chunk
            .iter()
            .map(|(message_id, source, version, text)| PlainEdit {
                message_id,
                original: source.as_ref().map(|(t, s)| (t.as_str(), s.as_str())),
                version: *version,
                text,
            })
            .collect();
        changed += store
            .apply_plain_edits(account, &updates)
            .map_err(|e| ("edits", e.code()))?;
    }
    Ok(changed)
}

/// What a reply repeats of the message, story or note it answers.
fn quote_of(m: &messenger_protocol::lightspeed::Message) -> Option<ReplyExtra> {
    let quote = m.quote.as_ref()?;
    let target = m.reply_to_message_id.as_ref().filter(|id| valid_id(id))?;
    let kind = match quote.mime.split('/').next() {
        Some("image") if quote.mime == "image/gif" => "GIF",
        Some("image") => "📷 Photo",
        Some("video") => "🎥 Video",
        Some("audio") => "🎤 Voice message",
        // One that has run out comes with neither words nor a picture.
        _ if !quote.of_message && quote.line.to_lowercase().contains("story") => "Story",
        _ => "",
    };
    Some(ReplyExtra {
        thread_id: m.thread_key.to_string(),
        message_id: m.message_id.clone(),
        target_id: target.clone(),
        sender_id: quote.sender_id.map(|id| id.to_string()).unwrap_or_default(),
        excerpt: if quote.text.trim().is_empty() { kind.to_owned() } else { quote.text.clone() },
        // What a message says of another is told in this app's own words.
        line: if quote.of_message { String::new() } else { quote.line.clone() },
    })
}

/// Apply only after the batch's messages and metadata have been stored.
pub(super) fn incoming(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let mut links = Vec::new();
    let mut held = Vec::new();
    let mut forwarded = Vec::new();
    let mut quotes = Vec::new();
    let mut earlier = Vec::new();
    let mut changes = Vec::new();
    let mut checked = HashMap::new();
    for record in records {
        if let Record::Message(m) = record
            && let Some(target) = m.reply_to_message_id.as_ref().filter(|id| valid_id(id))
            && !m.is_admin_message
            && !m.is_unsent
            && valid_id(&m.message_id)
            && m.thread_key > 0
            && *checked
                .entry(m.thread_key)
                .or_insert_with(|| plain_thread(store, account, &m.thread_key.to_string()))
        {
            links.push(ReplyLink {
                thread_id: m.thread_key.to_string(),
                message_id: m.message_id.clone(),
                target_id: target.clone(),
            });
        }
        // Where a message came from, and what it answers, as its own row says.
        if let Record::Message(m) = record
            && (m.forwarded || m.quote.is_some())
            && !m.is_admin_message
            && !m.is_unsent
            && valid_id(&m.message_id)
            && m.thread_key > 0
            && *checked
                .entry(m.thread_key)
                .or_insert_with(|| plain_thread(store, account, &m.thread_key.to_string()))
        {
            if m.forwarded {
                forwarded.push((m.thread_key.to_string(), m.message_id.clone()));
            }
            quotes.extend(quote_of(m));
        }
        if let Record::EarlierVersion(e) = record
            && valid_id(&e.message_id)
        {
            earlier.push(e);
        }
        // A quick reaction held to send it larger. An edited row says nothing of its size.
        if let Record::Message(m) = record
            && let Some(size) = m.hot_emoji_size
            && m.edit_count.is_none()
            && !m.is_admin_message
            && !m.is_unsent
            && valid_id(&m.message_id)
            && m.thread_key > 0
            && *checked
                .entry(m.thread_key)
                .or_insert_with(|| plain_thread(store, account, &m.thread_key.to_string()))
        {
            held.push(HotEmoji {
                thread_id: m.thread_key.to_string(),
                message_id: m.message_id.clone(),
                size,
            });
        }
        let Record::Reaction(r) = record else {
            continue;
        };
        let (emoji, stamp) = match &r.action {
            ReactionAction::Set {
                emoji,
                timestamp_ms,
            } if *timestamp_ms > 0 && usable_emoji(emoji) => {
                (emoji.as_str(), Some(*timestamp_ms as u64))
            }
            ReactionAction::Delete => ("", None),
            _ => continue,
        };
        if r.actor_id <= 0 || r.thread_key <= 0 || !valid_id(&r.message_id) {
            continue;
        }
        let thread = r.thread_key.to_string();
        if !*checked
            .entry(r.thread_key)
            .or_insert_with(|| plain_thread(store, account, &thread))
        {
            continue;
        }
        changes.push(messenger_core::sqlite::inbox::ThreadReaction {
            thread_id: thread,
            message_id: r.message_id.clone(),
            sender_id: r.actor_id.to_string(),
            emoji: emoji.to_owned(),
            timestamp_ms: stamp,
        });
    }
    let mut count = save_links(store, account, &links)?;
    if !forwarded.is_empty() || !quotes.is_empty() || !earlier.is_empty() {
        // The server's order is not known; the texts are listed as they were written.
        earlier.sort_by_key(|e| e.timestamp_ms);
        let _writer = inbox_write_lock();
        let failed = |e: StorageError| ("extras", e.code());
        for chunk in forwarded.chunks(MAX_EXTRAS) {
            count += store.mark_forwarded(account, chunk).map_err(failed)?;
        }
        for chunk in quotes.chunks(MAX_EXTRAS) {
            count += store.store_quotes(account, chunk).map_err(failed)?;
        }
        for chunk in earlier.chunks(MAX_EXTRAS) {
            let threads: Vec<_> = chunk.iter().map(|e| e.thread_key.to_string()).collect();
            let items: Vec<_> = chunk
                .iter()
                .zip(&threads)
                .map(|(e, thread_id)| EarlierUpdate { thread_id, message_id: &e.message_id, text: &e.text })
                .collect();
            count += store.add_earlier_texts(account, &items).map_err(failed)?;
        }
    }
    if !held.is_empty() {
        let _writer = inbox_write_lock();
        for chunk in held.chunks(messenger_core::sqlite::inbox::MAX_HOT_EMOJI_UPDATES) {
            count += store
                .store_hot_emoji(account, chunk)
                .map_err(|e| ("held_emoji", e.code()))?;
        }
    }
    if !changes.is_empty() {
        let _writer = inbox_write_lock();
        for chunk in changes.chunks(messenger_core::sqlite::inbox::MAX_CHANGES) {
            count += store
                .apply_thread_reactions(account, chunk)
                .map_err(|e| ("reactions", e.code()))?;
        }
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_protocol::lightspeed::ReactionUpdate;

    const OWNER: &str = "101";
    fn sample() -> File {
        File {
            name: "private.webp".into(),
            mime: "image/webp".into(),
            caption: String::new(),
            voice_note: false,
            bytes: Zeroizing::new(vec![1, 2]),
            large: None,
        }
    }

    fn fixture(test: impl FnOnce(&mut InboxStore, &Arc<Shared>)) {
        let dir = std::env::temp_dir().join(format!(
            "plain-send-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), OWNER).unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 100,
            unread_count: None,
            has_messages: false,
        };
        let message = |id: &str, thread: &str| InboxMessage {
            id: id.into(),
            thread_id: thread.into(),
            sender_id: "202".into(),
            body: "example".into(),
            timestamp_ms: 100,
        };
        persist(
            &mut store,
            OWNER,
            &[
                meta("11", 1, false),
                meta("12", 2, false),
                meta("13", 15, true),
                meta("14", 16, true),
                meta("15", 0, false),
                meta("16", 15, false),
            ],
            &[
                message("synthetic-target-id", "11"),
                message("removed", "11"),
                message("other", "12"),
                message("private", "13"),
            ],
            &mut 0,
        )
        .unwrap();
        store.apply_unsend(OWNER, "removed", "202").unwrap();
        let shared = Arc::new(Shared::new(true));
        shared
            .inbox
            .set((dir.join("inbox.sqlite"), OWNER.into()))
            .unwrap();
        test(&mut store, &shared);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[derive(Default)]
    struct Mock {
        named: Vec<Option<i64>>,
        cutover: bool,
        messages: Vec<(i64, Option<String>)>,
        mentioned: Vec<Vec<Mention>>,
        attachments: Vec<(i64, i64, String)>,
        albums: Vec<Vec<i64>>,
        stickers: Vec<(i64, i64)>,
        quoted: Vec<Option<String>>,
        large: Vec<(i64, String, u8)>,
        forwards: Vec<(i64, String)>,
        modifications: Vec<(i64, String, Option<String>)>,
        removals: Vec<(i64, String)>,
        reactions: Vec<(i64, String, String)>,
    }

    impl Gateway for Mock {
        fn name_next(&mut self, id: Option<i64>) { self.named.push(id); }
        fn modify(&mut self, key: i64, target: &str, replacement: Option<&str>) -> Option<i64> {
            self.modifications
                .push((key, target.into(), replacement.map(str::to_owned)));
            Some(self.modifications.len() as i64)
        }
        fn allowed(&self, _: i64) -> bool {
            !self.cutover
        }
        fn remove(&mut self, key: i64, target: &str) -> Option<i64> {
            self.removals.push((key, target.into()));
            Some(self.removals.len() as i64)
        }
        fn message(&mut self, key: i64, _: &str, reply: Option<&str>, mentions: &[Mention]) -> Option<i64> {
            self.mentioned.push(mentions.to_vec());
            self.messages.push((key, reply.map(str::to_owned)));
            Some(self.messages.len() as i64)
        }
        fn sticker(&mut self, key: i64, id: i64, reply: Option<&str>) -> Option<i64> {
            self.quoted.push(reply.map(str::to_owned));
            self.stickers.push((key, id));
            Some(44)
        }
        fn large(&mut self, key: i64, emoji: &str, size: u8) -> Option<i64> {
            self.large.push((key, emoji.into(), size));
            Some(91)
        }
        fn forward(&mut self, key: i64, source: &str) -> Option<i64> {
            self.forwards.push((key, source.into()));
            Some(92)
        }
        fn attachments(&mut self, key: i64, ids: &[i64], caption: &str, reply: Option<&str>) -> Option<i64> {
            self.quoted.push(reply.map(str::to_owned));
            self.albums.push(ids.to_vec());
            self.attachments.push((key, ids[0], caption.into()));
            Some(73)
        }
        fn reaction(&mut self, key: i64, id: &str, emoji: &str) -> Option<(i64, i64)> {
            self.reactions.push((key, id.into(), emoji.into()));
            let task = self.reactions.len() as i64;
            Some((task, 1000 + task))
        }
    }
    fn state(shared: &Shared, request: u64) -> SendState {
        lock(&shared.status).sends[&request].clone()
    }

    #[test]
    fn a_sends_saved_message_is_named_by_its_offline_id_and_by_nothing_else() {
        use super::super::tests::message;
        use messenger_protocol::lightspeed::SendConfirmation;
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            // The mock answers with offline IDs 1, 2 and so on.
            let first = shared.queue_text(11, "synthetic").unwrap();
            let second = shared.queue_text(11, "synthetic").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now());
            let row = |id: &str, otid: Option<&str>| {
                let mut row = message(id, 11, Some("synthetic"));
                row.offline_threading_id = otid.map(str::to_owned);
                Record::Message(row)
            };
            // The same words with another offline ID, or with none, are not ours.
            outbox.name_sends(shared, &[row("mid.other", Some("9")), row("mid.none", None)]);
            assert_eq!((shared.saved_as(first), shared.saved_as(second)), (None, None));
            outbox.name_sends(shared, &[row("mid.first", Some("1"))]);
            assert_eq!(shared.saved_as(first).as_deref(), Some("mid.first"));
            assert_eq!(shared.saved_as(second), None);
            // A row can name itself before the server confirms the send, and a confirmation can
            // name a row that is still to come.
            assert_eq!(state(shared, first), SendState::Sent);
            outbox.name_sends(shared, &[Record::SendConfirmed(SendConfirmation {
                offline_threading_id: "2".into(), message_id: "mid.second".into() })]);
            assert_eq!(shared.saved_as(second).as_deref(), Some("mid.second"));
            assert!(!shared.status_json().contains("mid."));
        });
    }

    #[test]
    fn a_held_quick_emoji_leaves_once_and_only_into_an_open_plain_chat() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            for (key, emoji, size) in [(11, "A", 0), (11, "A", 4), (11, " ", 1), (0, "A", 1)] {
                assert_eq!(shared.queue_large(key, emoji, size), None);
            }
            let request = shared.queue_large(11, "A", 3).unwrap();
            let sealed = shared.queue_large(13, "A", 1).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now());
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now());
            assert_eq!(gateway.large, [(11, "A".to_owned(), 3)]);
            assert!(gateway.messages.is_empty());
            assert_eq!(state(shared, request), SendState::Sent);
            assert!(matches!(state(shared, sealed), SendState::Failed(_)));
            // The answer never came: not sent again, and not called done.
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now() + MAX_WAIT * 2);
            assert_eq!(state(shared, request), SendState::Failed("unconfirmed"));
            assert_eq!(gateway.large.len(), 1);
        });
    }

    #[test]
    fn a_file_and_a_sticker_reply_only_to_a_standing_message_of_their_chat() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let uploads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let counted = uploads.clone();
            let mut outbox = Outbox {
                upload: Some(Arc::new(move |_, _| { counted.fetch_add(1, Ordering::Relaxed); Some(5) })),
                ..Outbox::default()
            };
            let mut settle = |gateway: &mut Mock, store: &InboxStore| {
                outbox.dispatch(gateway, store, OWNER, shared, Instant::now());
                while outbox.transfer.is_some() {
                    std::thread::sleep(Duration::from_millis(1));
                    outbox.dispatch(gateway, store, OWNER, shared, Instant::now());
                }
            };
            assert_eq!(shared.queue_plain_file("11", sample(), Some(" ".into())), None);
            for target in ["removed", "other", "missing"] {
                let request = shared.queue_plain_file("11", sample(), Some(target.into())).unwrap();
                settle(&mut gateway, store);
                assert_eq!(state(shared, request), SendState::Failed("unknown_message"), "{target}");
            }
            assert_eq!(uploads.load(Ordering::Relaxed), 0, "nothing is uploaded for it");
            let target = Some("synthetic-target-id".to_owned());
            shared.queue_plain_file("11", sample(), target.clone()).unwrap();
            settle(&mut gateway, store);
            shared.queue_plain_file("11", sample(), None).unwrap();
            settle(&mut gateway, store);
            assert_eq!(gateway.quoted, [target, None]);
            assert_eq!(gateway.attachments.len(), 2);
        });
    }

    #[test]
    fn only_a_standing_message_of_a_plain_chat_is_passed_on_by_its_id() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            assert_eq!(shared.queue_forward("11", " "), None);
            assert_eq!(shared.queue_forward("x", "other"), None);
            let request = shared.queue_forward("11", "other").unwrap();
            // Unsent, encrypted and unknown originals, and an encrypted destination.
            let refused = [("12", "removed"), ("12", "private"), ("12", "missing"), ("13", "other")]
                .map(|(thread, source)| shared.queue_forward(thread, source).unwrap());
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now());
            assert_eq!(gateway.forwards, [(11, "other".to_owned())]);
            assert_eq!(state(shared, request), SendState::Sent);
            for request in refused {
                assert!(matches!(state(shared, request), SendState::Failed(_)));
            }
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now() + MAX_WAIT * 2);
            assert_eq!(state(shared, request), SendState::Failed("unconfirmed"));
            assert_eq!(gateway.forwards.len(), 1);
        });
    }

    #[test]
    fn java_mention_arrays_are_checked_and_everyone_is_addressed_by_the_chat() {
        let one = |id: &str, spans: &[i32]| java_mentions(12, &[id.into()], spans);
        assert_eq!(one("", &[3, 9]).unwrap(), [Mention { offset: 3, length: 9, everyone: true, id: 12 }]);
        assert_eq!(one("202", &[0, 4]).unwrap(), [Mention { offset: 0, length: 4, everyone: false, id: 202 }]);
        for (id, spans) in [("202", &[-1, 4][..]), ("202", &[0, 0]), ("202", &[0, -4]), ("202", &[0]), ("202", &[]),
            ("-3", &[0, 4]), ("0", &[0, 4]), ("007", &[0, 4]), ("x", &[0, 4])] {
            assert!(one(id, spans).is_none(), "{id} {spans:?}");
        }
        assert!(java_mentions(12, &[], &[]).is_none());
        assert!(java_mentions(12, &vec![String::new(); 51], &vec![1; 102]).is_none());
    }

    #[test]
    fn a_mention_leaves_only_for_current_members_of_a_plain_group_and_at_most_once() {
        use messenger_core::sqlite::inbox::ParticipantChange;
        fixture(|store, shared| {
            let member = |thread: &str, who: &str| ParticipantChange::Add { thread_id: thread.into(), contact_id: who.into() };
            store.apply_participants(OWNER, &[member("12", OWNER), member("12", "202"), member("11", "202")]).unwrap();
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let now = Instant::now();
            let text = "👋 @Ana";
            let ana = |id| vec![Mention { offset: 3, length: 4, everyone: false, id }];
            // A span that does not fit the exact text is refused before it is queued.
            for (offset, length) in [(1, 3), (3, 9), (4, 3)] {
                let bad = vec![Mention { offset, length, everyone: false, id: 202 }];
                assert!(shared.queue_mention(12, text, None, bad).is_none());
            }
            // Someone who is not a member, a one-to-one chat, and everyone under another key.
            let refused = [
                shared.queue_mention(12, text, None, ana(303)).unwrap(),
                shared.queue_mention(11, text, None, ana(202)).unwrap(),
                shared.queue_mention(12, text, None, vec![Mention { offset: 3, length: 4, everyone: true, id: 11 }]).unwrap(),
            ];
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            for request in refused {
                assert_eq!(state(shared, request), SendState::Failed("mention_changed"));
            }
            assert!(gateway.messages.is_empty());
            let sent = shared.queue_mention(12, text, None, ana(202)).unwrap();
            let everyone = vec![Mention { offset: 3, length: 4, everyone: true, id: 12 }];
            shared.queue_mention(12, text, None, everyone.clone()).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(gateway.messages, [(12, None), (12, None)]);
            assert_eq!(gateway.mentioned, [ana(202), everyone]);
            // Removed between the tap and the send: nothing leaves.
            let late = shared.queue_mention(12, text, None, ana(202)).unwrap();
            store.apply_participants(OWNER, &[ParticipantChange::Remove { thread_id: "12".into(), contact_id: "202".into() }]).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, late), SendState::Failed("mention_changed"));
            // Allow sending still governs.
            let off = shared.queue_mention(12, text, None, ana(202)).unwrap();
            shared.set_sending_allowed(false);
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, off), SendState::Failed("thread_changed"));
            assert!(shared.queue_mention(12, text, None, ana(202)).is_none());
            assert_eq!(gateway.messages.len(), 2);
            outbox.dispatch(&mut gateway, store, OWNER, shared, now + MAX_WAIT);
            assert_eq!(state(shared, sent), SendState::Failed("unconfirmed"));
        });
    }

    #[test]
    fn modifications_require_ownership_and_a_matching_persisted_update() {
        use messenger_protocol::lightspeed::{MessageEdit, UnsentMessage};
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let now = Instant::now();
            let message = InboxMessage {
                id: "own".into(),
                thread_id: "12".into(),
                sender_id: OWNER.into(),
                body: "before".into(),
                timestamp_ms: 300,
            };
            persist(store, OWNER, &[], &[message], &mut 10).unwrap();
            assert!(shared.queue_modify("12", "own", Some("   ")).is_none());
            for (thread, id) in [
                ("11", "own"),
                ("12", "other"),
                ("12", "missing"),
                ("13", "private"),
            ] {
                shared.queue_modify(thread, id, None).unwrap();
                shared.queue_modify(thread, id, Some("changed")).unwrap();
            }
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert!(gateway.modifications.is_empty());
            let request = shared.queue_modify("12", "own", Some("corrected")).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(gateway.modifications.len(), 1);
            let edit = |n, text: &str| {
                Record::MessageEdited(MessageEdit {
                    message_id: "own".into(),
                    text: text.into(),
                    edit_count: n,
                })
            };
            for (n, body, changed, expected) in [
                (1, "first", 1, SendState::Sent),
                (1, "corrected", 0, SendState::Sent),
                (2, "corrected", 1, SendState::Confirmed),
            ] {
                let records = [edit(n, body)];
                assert_eq!(edits(store, OWNER, &records, true), Ok(changed));
                outbox.observe_modifications(shared, store, OWNER, &records);
                assert_eq!(state(shared, request), expected);
            }
            let refused = shared.queue_modify("12", "own", None).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            outbox.modification_failed(shared, 2, true);
            assert_eq!(state(shared, refused), SendState::Failed("rejected"));
            assert!(!store.message_detail("own").unwrap().unsent);
            let remove = shared.queue_modify("12", "own", None).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            let records = [Record::MessageUnsent(UnsentMessage {
                thread_key: 12,
                message_id: "own".into(),
                unsent_at_ms: Some(500),
            })];
            attachments::withdrawals(shared, store, OWNER, &records).unwrap();
            outbox.observe_modifications(shared, store, OWNER, &records);
            assert_eq!(state(shared, remove), SendState::Confirmed);
            assert_eq!(edits(store, OWNER, &[edit(3, "late")], true), Ok(0));
            assert!(store.message("own").unwrap().unwrap().body.is_empty());
            assert!(!shared.status_json().contains("corrected"));
        });
    }

    fn answer_removal(
        outbox: &mut Outbox,
        shared: &Shared,
        store: &mut InboxStore,
        task: i64,
        outcome: ChatOutcome,
        now: Instant,
    ) {
        let mut pages = attachments::Incoming::default();
        outbox
            .removal_result(shared, store, OWNER, &mut pages, &mut 50, task, outcome, now)
            .unwrap();
    }

    fn deleted(thread_key: i64, id: &str) -> Record {
        Record::MessageDeleted(DeletedMessage {
            thread_key,
            message_id: id.into(),
        })
    }

    #[test]
    fn a_removal_leaves_once_and_only_a_deletion_row_or_confirmed_answer_applies_it() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let now = Instant::now();
            let here = |store: &InboxStore| store.message("synthetic-target-id").unwrap().is_some();
            // A received message, and the same one again while the first is pending.
            let first = shared.queue_remove("11", "synthetic-target-id").unwrap();
            let twice = shared.queue_remove("11", "synthetic-target-id").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(gateway.removals, [(11, "synthetic-target-id".into())]);
            assert_eq!(state(shared, first), SendState::Sent);
            assert_eq!(state(shared, twice), SendState::Failed("unknown_message"));
            assert!(here(store), "nothing is removed before the server says so");
            // Another chat's row, another message's, and the right row not yet applied.
            outbox.observe_removals(
                shared,
                store,
                &[deleted(12, "synthetic-target-id"), deleted(11, "removed")],
            );
            outbox.observe_removals(shared, store, &[deleted(11, "synthetic-target-id")]);
            assert_eq!(state(shared, first), SendState::Sent);
            // Refused, and lost: the message stays and nothing is sent again.
            answer_removal(&mut outbox, shared, store, 1, ChatOutcome::Rejected, now);
            assert_eq!(state(shared, first), SendState::Failed("rejected"));
            let lost = shared.queue_remove("11", "synthetic-target-id").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            answer_removal(&mut outbox, shared, store, 2, ChatOutcome::Unanswered, now);
            assert_eq!(state(shared, lost), SendState::Failed("unconfirmed"));
            assert!(here(store));
            // An answer that says neither waits a short while for the row.
            let vague = shared.queue_remove("11", "synthetic-target-id").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            answer_removal(&mut outbox, shared, store, 3, ChatOutcome::Answered, now);
            outbox.dispatch(&mut gateway, store, OWNER, shared, now + ANSWERED_WAIT);
            assert_eq!(state(shared, vague), SendState::Failed("unconfirmed"));
            assert!(here(store));
            assert_eq!(gateway.removals.len(), 3);
            // The confirmed answer alone retires the row.
            let done = shared.queue_remove("11", "synthetic-target-id").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            let before = lock(&shared.status).changes;
            answer_removal(&mut outbox, shared, store, 4, ChatOutcome::Confirmed, now);
            assert_eq!(state(shared, done), SendState::Confirmed);
            assert!(!here(store));
            assert!(lock(&shared.status).changes > before);
            // The deletion row alone does too, after the inbox applied it.
            let row = shared.queue_remove("12", "other").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            let records = [deleted(12, "other")];
            removals::apply(shared, store, OWNER, &records).unwrap();
            outbox.observe_removals(shared, store, &records);
            assert_eq!(state(shared, row), SendState::Confirmed);
            // Never sent twice after the session ends.
            persist(store, OWNER, &[], &[InboxMessage {
                id: "mine".into(),
                thread_id: "12".into(),
                sender_id: OWNER.into(),
                body: "example".into(),
                timestamp_ms: 101,
            }], &mut 10).unwrap();
            let ended = shared.queue_remove("12", "mine").unwrap();
            shared.finish_plain();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, ended), SendState::Failed("never_left"));
            assert_eq!(gateway.removals.len(), 5);
        });
    }

    #[test]
    fn a_removal_is_refused_when_queued_or_sent_without_permission_or_a_plain_chat() {
        use messenger_core::sqlite::inbox::ThreadFolder;
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let now = Instant::now();
            let queue = || shared.queue_remove("11", "synthetic-target-id").unwrap();
            let file = |store: &mut InboxStore, folder| {
                store.set_thread_folders(OWNER, &[("11".to_owned(), folder)]).unwrap();
            };
            let off = queue();
            shared.set_sending_allowed(false);
            assert!(shared.queue_remove("11", "synthetic-target-id").is_none());
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, off), SendState::Failed("thread_changed"));
            shared.set_sending_allowed(true);
            for folder in [ThreadFolder::Requests, ThreadFolder::Spam] {
                let held = queue();
                file(store, folder);
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                assert_eq!(state(shared, held), SendState::Failed("thread_changed"));
                file(store, ThreadFolder::Inbox);
            }
            let blocked = queue();
            store.set_blocked(OWNER, &[("11".to_owned(), true)]).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, blocked), SendState::Failed("thread_changed"));
            store.set_blocked(OWNER, &[("11".to_owned(), false)]).unwrap();
            let cut = queue();
            gateway.cutover = true;
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, cut), SendState::Failed("thread_changed"));
            gateway.cutover = false;
            for (thread, target) in [("11", "removed"), ("11", "other"), ("11", "missing")] {
                let wrong = shared.queue_remove(thread, target).unwrap();
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                assert_eq!(state(shared, wrong), SendState::Failed("unknown_message"));
            }
            let sealed = shared.queue_remove("13", "private").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, sealed), SendState::Failed("thread_changed"));
            assert!(gateway.removals.is_empty());
            file(store, ThreadFolder::Archived);
            let archived = queue();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, archived), SendState::Sent);
            assert_eq!(gateway.removals.len(), 1);
            // The chat turns encrypted after the task left: the answer removes nothing.
            store
                .upsert_threads(OWNER, &[ThreadMeta {
                    thread_id: "11".into(),
                    name: None,
                    kind: 15,
                    encrypted: true,
                    last_activity_ms: 200,
                    unread_count: None,
                    has_messages: false,
                }])
                .unwrap();
            answer_removal(&mut outbox, shared, store, 1, ChatOutcome::Confirmed, now);
            assert!(store.message("synthetic-target-id").unwrap().is_some());
            assert_eq!(state(shared, archived), SendState::Sent);
            let late = queue();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now + MAX_WAIT);
            assert_eq!(state(shared, archived), SendState::Failed("unconfirmed"));
            assert_eq!(state(shared, late), SendState::Failed("thread_changed"));
        });
    }

    #[test]
    fn a_listed_sticker_is_sent_once_and_only_into_a_plain_chat() {
        fixture(|store, shared| {
            let found = [messenger_protocol::web_session::catalog::Sticker {
                id: 31,
                label: String::new(),
                picture: "https://scontent.xx.fbcdn.net/31.png".into(),
                moving: String::new(),
            }];
            lock(&shared.catalog).learn(&found);
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let sent = shared.queue_listed_sticker("11", 31, None).unwrap();
            let encrypted = shared.queue_listed_sticker("13", 31, None).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now());
            outbox.dispatch(&mut gateway, store, OWNER, shared, Instant::now());
            assert_eq!(gateway.stickers, [(11, 31)]);
            assert_eq!(state(shared, sent), SendState::Sent);
            assert_eq!(state(shared, encrypted), SendState::Failed("thread_changed"));
        });
    }

    #[test]
    fn catalog_stickers_use_only_a_current_plain_source_and_never_upload() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let now = Instant::now();
            let message = InboxMessage {
                id: "sticker".into(),
                thread_id: "11".into(),
                sender_id: "202".into(),
                body: String::new(),
                timestamp_ms: 300,
            };
            store
                .insert_attachment(
                    OWNER,
                    &message,
                    messenger_core::sqlite::inbox::MessageKind::Sticker,
                )
                .unwrap();
            let add = |sticker| {
                lock(&shared.pictures).attachments.remember(
                    ("11".into(), "sticker".into()),
                    attachments::Link {
                        url: "https://example.fbcdn.net/test".into(),
                        sticker: Some(sticker),
                        ..attachments::Link::default()
                    },
                )
            };
            add(567);
            assert!(shared.queue_sticker("12", "13", "sticker", 567, None).is_none());
            assert!(shared.queue_sticker("12", "11", "sticker", 568, None).is_none());
            let first = shared.queue_sticker("12", "11", "sticker", 567, None).unwrap();
            add(568);
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, first), SendState::Failed("unknown_message"));
            let request = shared.queue_sticker("12", "11", "sticker", 568, None).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(gateway.stickers, [(12, 568)]);
            assert!(outbox.transfer.is_none() && gateway.attachments.is_empty());
            assert_eq!(state(shared, request), SendState::Sent);
            outbox.message_result(shared, 44, SendState::Confirmed);
            assert_eq!(state(shared, request), SendState::Confirmed);
            assert!(shared.queue_sticker("12", "11", "sticker", 568, None).is_some());
            store.apply_unsend(OWNER, "sticker", "202").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(gateway.stickers.len(), 1);
        });
    }

    #[test]
    fn plain_dispatch_rechecks_switch_thread_owner_and_target() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let now = Instant::now();
            for thread in ["", "-1", "+1", "011", "0", "garbage"] {
                assert!(
                    shared
                        .queue_plain_reaction(thread, "synthetic-target-id", "")
                        .is_none()
                );
                assert!(shared.queue_plain_file(thread, sample(), None).is_none());
            }
            assert!(
                shared
                    .queue_plain_reaction("11", "synthetic-target-id", "\n")
                    .is_none()
            );
            assert!(
                shared
                    .queue_plain_reaction("11", "synthetic-target-id", &"x".repeat(65))
                    .is_none()
            );
            assert!(shared.queue_plain_reaction("11", "", "").is_none());
            let queued = shared.queue_plain_file("11", sample(), None).unwrap();
            shared.set_sending_allowed(false);
            assert!(
                shared
                    .queue_plain_reaction("11", "synthetic-target-id", "")
                    .is_none()
            );
            assert!(shared.queue_plain_file("11", sample(), None).is_none());
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(state(shared, queued), SendState::Failed("thread_changed"));
            shared.set_sending_allowed(true);
            shared.queue_text(11, "private").unwrap();
            outbox.dispatch(&mut gateway, store, "999", shared, now);
            for key in [13, 14, 15, 16, 99] {
                shared.queue_text(key, "private").unwrap();
                shared
                    .queue_plain_reaction(&key.to_string(), "private", "")
                    .unwrap();
            }
            shared.queue_plain_file("13", sample(), None).unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            for target in ["removed", "other", "missing", "private"] {
                shared.queue_plain_reaction("11", target, "👍").unwrap();
                shared.queue_message(11, "test", Some(target)).unwrap();
            }
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert!(
                gateway.messages.is_empty()
                    && gateway.reactions.is_empty()
                    && gateway.attachments.is_empty()
            );
            assert!(outbox.transfer.is_none());
            assert!(!shared.status_json().contains("private"));
            shared
                .queue_message(11, "test", Some("synthetic-target-id"))
                .unwrap();
            let text = shared.queue_text(12, "test").unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(
                gateway.messages,
                [(11, Some("synthetic-target-id".into())), (12, None)]
            );
            outbox.dispatch(&mut gateway, store, OWNER, shared, now + MAX_WAIT);
            assert_eq!(state(shared, text), SendState::Failed("unconfirmed"));
            assert!(outbox.messages.is_empty());
            assert_eq!(gateway.messages.len(), 2);
        });
    }

    #[test]
    fn every_plain_send_kind_is_refused_at_dispatch_while_its_thread_is_held() {
        use messenger_core::sqlite::inbox::ThreadFolder;
        fixture(|store, shared| {
            persist(store, OWNER, &[], &[InboxMessage {
                id: "mine".into(),
                thread_id: "11".into(),
                sender_id: OWNER.into(),
                body: "example".into(),
                timestamp_ms: 101,
            }], &mut 10).unwrap();
            let file = |store: &mut InboxStore, folder| {
                store.set_thread_folders(OWNER, &[("11".to_owned(), folder)]).unwrap();
            };
            let sticker = InboxMessage {
                id: "sticker".into(),
                thread_id: "12".into(),
                sender_id: "202".into(),
                body: String::new(),
                timestamp_ms: 300,
            };
            store.insert_attachment(OWNER, &sticker, messenger_core::sqlite::inbox::MessageKind::Sticker).unwrap();
            lock(&shared.pictures).attachments.remember(
                ("12".into(), "sticker".into()),
                attachments::Link {
                    url: "https://example.fbcdn.net/test".into(),
                    sticker: Some(567),
                    ..attachments::Link::default()
                },
            );
            // Each is accepted into the queue before the thread moves.
            let queue = || {
                [
                    shared.queue_message(11, "test", None).unwrap(),
                    shared.queue_message(11, "test", Some("synthetic-target-id")).unwrap(),
                    shared.queue_plain_reaction("11", "synthetic-target-id", "👍").unwrap(),
                    shared.queue_plain_file("11", sample(), None).unwrap(),
                ]
            };
            let now = Instant::now();
            for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
                let mut gateway = Mock::default();
                let mut outbox = Outbox::default();
                file(store, ThreadFolder::Inbox);
                let mut queued = queue().to_vec();
                queued.push(shared.queue_sticker("11", "12", "sticker", 567, None).unwrap());
                queued.push(shared.queue_modify("11", "mine", Some("changed")).unwrap());
                queued.push(shared.queue_modify("11", "mine", None).unwrap());
                file(store, folder);
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                assert!(
                    gateway.messages.is_empty() && gateway.reactions.is_empty() && gateway.attachments.is_empty()
                        && gateway.stickers.is_empty() && gateway.modifications.is_empty(),
                    "{folder:?}"
                );
                assert!(outbox.transfer.is_none(), "nothing is uploaded either");
                for request in queued {
                    assert_eq!(state(shared, request), SendState::Failed("thread_changed"), "{folder:?}");
                }
                shared.finish_plain();
            }
            // A blocked one-to-one is refused the same way.
            file(store, ThreadFolder::Inbox);
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let mut queued = queue().to_vec();
            queued.push(shared.queue_sticker("11", "12", "sticker", 567, None).unwrap());
            queued.push(shared.queue_modify("11", "mine", Some("changed")).unwrap());
            queued.push(shared.queue_modify("11", "mine", None).unwrap());
            store
                .set_blocked(OWNER, &[("11".to_owned(), true)])
                .unwrap();
            outbox.dispatch(&mut gateway, store, OWNER, shared, now);
            assert!(
                gateway.messages.is_empty() && gateway.reactions.is_empty() && gateway.attachments.is_empty()
                    && gateway.stickers.is_empty() && gateway.modifications.is_empty()
            );
            assert!(outbox.transfer.is_none(), "nothing is uploaded either");
            for request in queued {
                assert_eq!(state(shared, request), SendState::Failed("thread_changed"));
            }
            shared.finish_plain();
            store
                .set_blocked(OWNER, &[("11".to_owned(), false)])
                .unwrap();
            file(store, ThreadFolder::Archived);
            let mut gateway = Mock::default();
            let text = shared.queue_message(11, "test", None).unwrap();
            Outbox::default().dispatch(&mut gateway, store, OWNER, shared, now);
            assert_eq!(gateway.messages, [(11, None)]);
            assert_eq!(state(shared, text), SendState::Sent);
        });
    }

    fn large_sample(length: u64) -> File {
        let large = Large { source: Box::new(std::io::empty()), length, progress: Arc::default() };
        File { mime: "video/mp4".into(), name: "private.mp4".into(), bytes: Zeroizing::new(Vec::new()),
            large: Some(large), ..sample() }
    }

    #[test]
    fn files_wait_for_the_upload_under_way_and_pictures_of_a_set_go_as_one_message() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let uploads = Arc::new(AtomicU64::new(0));
            let broken = Arc::new(AtomicU64::new(2));
            let mut outbox = Outbox {
                upload: Some(Arc::new({
                    let (uploads, broken) = (uploads.clone(), broken.clone());
                    move |_, _| {
                        let turn = uploads.fetch_add(1, Ordering::Relaxed) + 1;
                        (turn != broken.load(Ordering::Relaxed)).then_some(100 + turn as i64)
                    }
                })),
                ..Outbox::default()
            };
            let now = Instant::now();
            let settle = |outbox: &mut Outbox, gateway: &mut Mock| {
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    outbox.dispatch(gateway, store, OWNER, shared, now);
                    if outbox.transfer.is_none() || Instant::now() > deadline { break; }
                    std::thread::sleep(Duration::from_millis(2));
                }
                assert!(outbox.transfer.is_none() && outbox.waiting.is_empty());
            };
            let part = |index, words: &str| {
                let file = File { caption: words.into(), ..sample() };
                shared.queue_plain_part("11", file, None, PhotoSet::new("SET", 3, index)).unwrap()
            };
            let first = [part(0, "synthetic words"), part(1, ""), part(2, "")];
            assert!(shared.queue_plain_file("11", sample(), None).is_none(), "only so many are held in memory");
            settle(&mut outbox, &mut gateway);
            assert_eq!(first.map(|request| state(shared, request)),
                [SendState::Held, SendState::Failed("upload_failed"), SendState::Held]);
            assert!(gateway.attachments.is_empty(), "none goes without the rest");
            // It is given back whole, and only what is missing is uploaded again.
            shared.settle_set("SET".into(), false);
            settle(&mut outbox, &mut gateway);
            assert_eq!(state(shared, first[0]), SendState::Failed("set_incomplete"));
            assert_eq!(state(shared, first[2]), SendState::Failed("set_incomplete"));
            let again = [part(1, ""), part(2, ""), part(0, "synthetic words")];
            settle(&mut outbox, &mut gateway);
            assert!(again.iter().all(|request| state(shared, *request) == SendState::Held));
            assert_eq!(uploads.load(Ordering::Relaxed), 4);
            for _ in 0..2 { shared.settle_set("SET".into(), true); }
            settle(&mut outbox, &mut gateway);
            assert_eq!(gateway.albums, [[101, 104, 103]], "once, in the order they were picked");
            assert_eq!(gateway.attachments, [(11, 101, "synthetic words".into())]);
            assert!(again.iter().all(|request| state(shared, *request) == SendState::Sent));
            outbox.message_result(shared, 73, SendState::Confirmed);
            assert!(again.iter().all(|request| state(shared, *request) == SendState::Confirmed));
            // Without a set each is a message of its own, one uploaded after the other.
            for _ in 0..3 { shared.queue_plain_file("11", sample(), None).unwrap(); }
            settle(&mut outbox, &mut gateway);
            assert_eq!(gateway.albums[1..], [[105], [106], [107]]);
            // The chat is looked at again before the message goes, and an ended session gives it back.
            let moved = part(0, "");
            settle(&mut outbox, &mut gateway);
            gateway.cutover = true;
            shared.settle_set("SET".into(), true);
            settle(&mut outbox, &mut gateway);
            assert_eq!(state(shared, moved), SendState::Failed("thread_changed"));
            gateway.cutover = false;
            let ended = part(0, "");
            settle(&mut outbox, &mut gateway);
            shared.finish_plain();
            assert_eq!(state(shared, ended), SendState::Failed("never_left"));
            assert_eq!(gateway.albums.len(), 4);
        });
    }

    #[test]
    fn a_large_plain_file_is_sent_once_or_not_at_all() {
        use messenger_protocol::web_session::upload::MAX_UPLOAD_FILE;
        fixture(|store, shared| {
            assert!(shared.queue_plain_file("11", large_sample(MAX_UPLOAD_FILE + 1), None).is_none());
            for mode in ["complete", "moved", "cancel before", "cancel during", "cancel taken", "off", "ended", "failed"] {
                let mut gateway = Mock::default();
                let (started, rx) = mpsc::channel();
                let (resume, wait) = mpsc::sync_channel(1);
                let wait = Mutex::new(wait);
                let mut outbox = Outbox {
                    upload: Some(Arc::new(move |_, file| {
                        started.send(file.large.map(|large| large.length)).unwrap();
                        lock(&wait).recv_timeout(Duration::from_secs(3)).ok()?;
                        if mode == "failed" { None } else { Some(912) }
                    })),
                    ..Outbox::default()
                };
                let now = Instant::now();
                shared.set_sending_allowed(true);
                let request = shared.queue_plain_file("11", large_sample(MAX_UPLOAD_FILE), None).expect(mode);
                assert_eq!(shared.upload_progress(request), Some((0, MAX_UPLOAD_FILE)));
                if mode == "moved" {
                    gateway.cutover = true;
                    outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                    assert_eq!(state(shared, request), SendState::Failed("thread_changed"));
                    assert!(lock(&shared.uploads).is_empty(), "the next large file is not held up");
                    continue;
                }
                if mode == "cancel before" {
                    assert!(shared.cancel_upload(request));
                    outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                    assert!(rx.try_recv().is_err() && outbox.transfer.is_none(), "never read");
                    assert_eq!(state(shared, request), SendState::Failed("cancelled"));
                    continue;
                }
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), Some(MAX_UPLOAD_FILE));
                match mode {
                    "cancel during" => assert!(shared.cancel_upload(request)),
                    // A cancel has taken the entry and has not yet raised its flag.
                    "cancel taken" => assert!(lock(&shared.uploads).remove(&request).is_some()),
                    "off" => shared.set_sending_allowed(false),
                    "ended" => shared.finish_plain(),
                    _ => {}
                }
                resume.send(()).unwrap();
                let deadline = Instant::now() + Duration::from_secs(3);
                loop {
                    std::thread::sleep(Duration::from_millis(5));
                    outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                    if outbox.transfer.is_none() || Instant::now() > deadline { break; }
                }
                assert!(outbox.transfer.is_none(), "{mode}");
                assert_eq!(gateway.attachments.len(), usize::from(mode == "complete"), "{mode}");
                assert_eq!(shared.upload_progress(request), None, "{mode}");
                let failed = match mode {
                    "cancel during" => Some("cancelled"),
                    "off" => Some("not_connected"),
                    "ended" => Some("session_ended"),
                    "failed" => Some("upload_failed"),
                    _ => None,
                };
                if let Some(why) = failed {
                    assert_eq!(state(shared, request), SendState::Failed(why), "{mode}");
                }
                // Whatever is left of this one must not count against the next.
                outbox = Outbox::default();
                drop(outbox);
                shared.finish_plain();
            }
        });
    }

    #[test]
    fn an_upload_can_only_dispatch_once_after_a_second_route_check() {
        fixture(|store, shared| {
            for (mode, success) in [
                ("complete", true),
                ("cutover", false),
                ("off", false),
                ("failed", false),
                ("stop", false),
            ] {
                let mut gateway = Mock::default();
                let (started, rx) = mpsc::channel();
                let (resume, wait) = mpsc::sync_channel(1);
                let wait = Mutex::new(wait);
                let mut outbox = Outbox {
                    upload: Some(Arc::new(move |key, file| {
                        assert!(file.caption.is_empty());
                        started.send((key, file.bytes.len())).unwrap();
                        lock(&wait).recv_timeout(Duration::from_secs(3)).ok()?;
                        if mode == "failed" { None } else { Some(912) }
                    })),
                    ..Outbox::default()
                };
                let now = Instant::now();
                let mut file = sample();
                file.caption = "synthetic caption".into();
                let request = shared.queue_plain_file("11", file, None).unwrap();
                assert!(!shared.status_json().contains("synthetic caption"));
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), (11, 2));
                let text = shared.queue_text(12, "sample").unwrap();
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                assert_eq!(state(shared, text), SendState::Sent);
                assert!(gateway.attachments.is_empty());
                gateway.cutover = mode == "cutover";
                shared.set_sending_allowed(mode != "off");
                shared.stop.store(mode == "stop", Ordering::Release);
                resume.send(()).unwrap();
                while outbox.transfer.is_some() && now.elapsed() < Duration::from_secs(5) {
                    std::thread::yield_now();
                    outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                }
                assert!(outbox.transfer.is_none());
                assert_eq!(gateway.attachments.len(), usize::from(success));
                if success {
                    assert_eq!(gateway.attachments, [(11, 912, "synthetic caption".into())]);
                    assert_eq!(state(shared, request), SendState::Sent);
                    outbox.message_result(shared, 73, SendState::Confirmed);
                    assert_eq!(state(shared, request), SendState::Confirmed);
                } else {
                    assert!(matches!(state(shared, request), SendState::Failed(_)));
                }
                shared.stop.store(false, Ordering::Release);
                shared.set_sending_allowed(true);
                gateway.cutover = false;
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                assert_eq!(gateway.attachments.len(), usize::from(success));
                assert!(rx.try_recv().is_err());
                shared.finish_plain();
            }
        });
    }

    #[test]
    fn only_matching_confirmed_reactions_change_the_inbox() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let mut outbox = Outbox::default();
            let now = Instant::now();
            for (idx, (emoji, outcome, expected)) in [
                ("👍", ReactionOutcome::Unconfirmed, ""),
                ("👍", ReactionOutcome::Rejected, ""),
                ("👍", ReactionOutcome::Confirmed, "👍 1"),
                ("", ReactionOutcome::Confirmed, ""),
            ]
            .into_iter()
            .enumerate()
            {
                let request = shared
                    .queue_plain_reaction("11", "synthetic-target-id", emoji)
                    .unwrap();
                outbox.dispatch(&mut gateway, store, OWNER, shared, now);
                outbox.reaction_result(shared, store, OWNER, 999, ReactionOutcome::Confirmed);
                assert_eq!(state(shared, request), SendState::Sent);
                outbox.reaction_result(shared, store, OWNER, idx as i64 + 1, outcome);
                outbox.reaction_result(
                    shared,
                    store,
                    OWNER,
                    idx as i64 + 1,
                    ReactionOutcome::Confirmed,
                );
                assert_eq!(
                    state(shared, request) == SendState::Confirmed,
                    outcome == ReactionOutcome::Confirmed
                );
                assert_eq!(
                    store
                        .message_detail("synthetic-target-id")
                        .unwrap()
                        .reaction_summary(),
                    expected
                );
            }
            assert_eq!(gateway.reactions.len(), 4);
            assert!(!shared.status_json().contains("synthetic-target-id"));
            assert!(!shared.status_json().contains("👍"));
            assert_eq!(lock(&shared.status).changes, 2);
        });
    }

    #[test]
    fn a_received_held_emoji_keeps_its_size_only_in_a_plain_chat_and_goes_with_the_message() {
        use super::super::tests::message;
        fixture(|store, _| {
            let row = |id: &str, thread, size: Option<u8>, edits: Option<i64>| {
                let mut row = message(id, thread, Some("\u{1F44D}"));
                row.hot_emoji_size = size;
                row.edit_count = edits;
                Record::Message(row)
            };
            let size = |store: &InboxStore, id: &str| store.message_detail(id).unwrap().hot_emoji_size;
            let rows = [
                row("synthetic-target-id", 11, Some(3), None),
                // Another chat that is plain, an encrypted one, an unknown message and an edited row.
                row("other", 12, Some(1), None),
                row("private", 13, Some(2), None),
                row("unknown", 11, Some(2), None),
                row("removed", 11, Some(2), None),
            ];
            assert_eq!(incoming(store, OWNER, &rows).unwrap(), 2);
            assert_eq!(size(store, "synthetic-target-id"), Some(3));
            assert_eq!(size(store, "other"), Some(1));
            for none in ["private", "unknown", "removed"] {
                assert_eq!(size(store, none), None, "{none}");
            }
            // A repeat changes nothing; no size on a later row leaves the saved one alone.
            assert_eq!(incoming(store, OWNER, &rows[..1]).unwrap(), 0);
            assert_eq!(incoming(store, OWNER, &[row("synthetic-target-id", 11, None, None)]).unwrap(), 0);
            assert_eq!(size(store, "synthetic-target-id"), Some(3));
            // An edited row, and a row of another chat than the stored message, add nothing.
            assert_eq!(incoming(store, OWNER, &[row("other", 12, Some(2), Some(1))]).unwrap(), 0);
            assert_eq!(incoming(store, OWNER, &[row("other", 11, Some(2), None)]).unwrap(), 0);
            assert_eq!(size(store, "other"), Some(1));
            store.apply_unsend(OWNER, "other", "202").unwrap();
            assert_eq!(size(store, "other"), None);
        });
    }

    #[test]
    fn received_reactions_require_plain_same_thread_and_obey_watermarks() {
        fixture(|store, _| {
            let row = |thread_key, id: &str, action| {
                Record::Reaction(ReactionUpdate {
                    thread_key,
                    message_id: id.into(),
                    actor_id: 202,
                    action,
                })
            };
            let set = |stamp| ReactionAction::Set {
                timestamp_ms: stamp,
                emoji: "👍".into(),
            };
            let apply =
                |store: &mut InboxStore, rows: &[Record]| incoming(store, OWNER, rows).unwrap();
            assert_eq!(
                apply(
                    store,
                    &[
                        row(11, "other", set(1)),
                        row(11, "removed", set(1)),
                        row(13, "private", set(1)),
                        row(11, "synthetic-target-id", ReactionAction::Replaced)
                    ]
                ),
                0
            );
            assert_eq!(
                apply(
                    store,
                    &[
                        row(11, "synthetic-target-id", set(2)),
                        row(11, "synthetic-target-id", set(1))
                    ]
                ),
                1
            );
            assert_eq!(
                store
                    .message_detail("synthetic-target-id")
                    .unwrap()
                    .reaction_summary(),
                "👍 1"
            );
            assert_eq!(
                apply(
                    store,
                    &[
                        row(11, "synthetic-target-id", ReactionAction::Delete),
                        row(11, "synthetic-target-id", set(2))
                    ]
                ),
                1
            );
            assert!(
                store
                    .message_detail("synthetic-target-id")
                    .unwrap()
                    .reactions
                    .is_empty()
            );
            assert_eq!(apply(store, &[row(11, "synthetic-target-id", set(3))]), 1);
        });
    }

    #[test]
    fn a_page_saves_what_a_reply_answers_where_a_message_came_from_and_its_earlier_texts() {
        use super::super::tests::message;
        use messenger_protocol::lightspeed::{EarlierVersion, ReplyQuote};
        fixture(|store, _| {
            let of = |id: &str, thread: i64, quote: ReplyQuote| {
                let mut row = message(id, thread, Some("example"));
                row.reply_to_message_id = Some("not-saved".into());
                row.quote = Some(quote);
                row.forwarded = true;
                Record::Message(row)
            };
            let quote = |of_message, text: &str, mime: &str| ReplyQuote {
                of_message, sender_id: Some(202), text: text.into(), line: "You replied to a story".into(), mime: mime.into(),
            };
            let mut apply = |rows: &[Record]| incoming(store, OWNER, rows).unwrap();
            assert_eq!(apply(&[
                of("synthetic-target-id", 11, quote(true, "", "video/mp4")),
                of("other", 12, quote(false, "seen", "")),
                of("private", 13, quote(true, "secret", "")),
                of("missing", 11, quote(true, "x", "")),
            ]), 6, "two links, two marks, two quotes");
            assert_eq!(apply(&[of("other", 12, quote(false, "seen", ""))]), 0);
            for (of_message, words) in [(false, "Story"), (true, "")] {
                let mut row = message("m", 12, None);
                (row.reply_to_message_id, row.quote) = (Some("s".into()), Some(quote(of_message, "", "")));
                assert_eq!(quote_of(&row).unwrap().excerpt, words);
            }
            let first = store.message_detail("synthetic-target-id").unwrap();
            assert!(first.forwarded && first.reply_line.is_none());
            assert_eq!(first.reply.unwrap().excerpt, "🎥 Video");
            let story = store.message_detail("other").unwrap();
            assert_eq!((story.reply.unwrap().excerpt.as_str(), story.reply_line.as_deref()),
                ("seen", Some("You replied to a story")));
            let sealed = store.message_detail("private").unwrap();
            assert!(!sealed.forwarded && sealed.reply.is_none());

            let earlier = |text: &str, at| Record::EarlierVersion(EarlierVersion {
                message_id: "other".into(), thread_key: 12, timestamp_ms: at, text: text.into() });
            store.apply_plain_edits(OWNER, &[PlainEdit { message_id: "other", original: None, version: 2, text: "now" }]).unwrap();
            assert_eq!(incoming(store, OWNER, &[earlier("example", 9), earlier("zero", 3), earlier("one", 5)]).unwrap(), 2);
            let texts = store.earlier_texts(OWNER, "12", "other").unwrap();
            assert_eq!(texts.iter().map(|t| t.body.as_str()).collect::<Vec<_>>(), ["example", "zero", "one"]);
        });
    }
}
