//! Older messages of encrypted chats, from the account's secure storage.
//!
//! **Unverified on a live account.** Two steps change the account and each needs the person's
//! own action: entering the PIN spends one of the vault's ten tries, and joining adds this
//! phone as a device of the storage. Neither is repeated by itself. The keys of a new device
//! are kept, sealed like the chat keys, before the request that adds it is sent, so a lost
//! answer is settled by sending the same request again.
//!
//! After that, a chat asks for a page when the reader gets to the end of what is saved. A
//! restored message is saved as any other, without a notification or a read mark.

use super::history::{Older, Progress};
use super::*;
use crate::e2ee_connector::{Incoming, absorb, load_state, persist_restored};
use crate::e2ee_store::EncryptedFileStore;
use messenger_core::sqlite::inbox::MessageKind;
use messenger_e2ee::{events::IncomingMessage, jid::Jid};
use messenger_history::restore::{self, Ask, Part, Restored, Trouble};
use messenger_history::{Enrolment, File, FileKeys, Member, Thread, fresh_path};
use messenger_protocol::e2ee_message::Content;
use messenger_protocol::web_session::catalog::{Query, answer_data};
use rand::{RngCore, rngs::OsRng};
use std::collections::{HashMap, HashSet};

/// Messages asked for at a time.
const PAGE: u32 = 50;
/// Most pages asked for in a row when none of them has anything to show.
const MAX_PAGES: usize = 6;
/// Raise this when more messages can be read than before (4: the one between two pages, which was skipped): the pages already read of
/// each chat are then read once more, for what was left out of them.
const COMPARED: u32 = 4;
/// Most pages read again of one chat.
const MAX_COMPARED: usize = 60;
/// How soon a failed page can be asked for again.
const COOL_DOWN: Duration = Duration::from_secs(5);
/// A PIN in Messenger is six digits.
const PIN_DIGITS: usize = 6;

/// Where restoring stands. The numbers are part of the JNI contract.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum Stage {
    /// Not looked at yet.
    #[default]
    Unknown = 0,
    Working = 1,
    /// The PIN can be entered.
    Ready = 2,
    Joined = 3,
    NoBackup = 4,
    /// Secure storage without a PIN.
    NoPin = 5,
    /// Too few tries are left to spend one here.
    FewTries = 6,
    WrongPin = 7,
    /// The request to join was sent and no answer came.
    Unsettled = 8,
    Failed = 9,
}

/// What the person asked for.
pub(crate) enum Job {
    /// Look the storage up. Changes nothing.
    Look,
    Pin(Zeroizing<Vec<u8>>),
    /// Send the kept request to join again.
    Settle,
}

struct Chat {
    older: Older,
    at: Instant,
    /// Where the next page starts, once one was read.
    before_ms: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Restore {
    stage: Stage,
    tries: Option<u64>,
    /// Why the last step failed, as a kind and never the server's words.
    why: String,
    /// The PIN the vault refused. It is not tried twice.
    refused: Option<Zeroizing<Vec<u8>>>,
    member: Option<Member>,
    /// What a file's address is asked for with, for as long as there is a member.
    files: Option<Arc<FileKeys>>,
    /// Files the storage said it does not have.
    lost: HashSet<String>,
    chats: HashMap<String, Chat>,
    /// The chats to read, and whether each was only opened.
    queue: VecDeque<(String, bool)>,
    reading: bool,
}

/// The page's own values that a request names.
pub(super) struct Ids {
    pub(super) session: Zeroizing<String>,
    pub(super) app: String,
}

fn kind(trouble: Trouble) -> String {
    match trouble {
        Trouble::NoAnswer => "no answer".into(),
        Trouble::Refused => "refused".into(),
        Trouble::Shape(name) => format!("answer not understood: {name}"),
        Trouble::Crypto(name, error) => format!("{error}: {name}"),
        other => format!("{other:?}"),
    }
}

/// A random version 4 UUID.
fn trace_id() -> String {
    let mut bytes = [0u8; 16];
    OsRng.fill_bytes(&mut bytes);
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex = |range: std::ops::Range<usize>| bytes[range].iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    format!("{}-{}-{}-{}-{}", hex(0..4), hex(4..6), hex(6..8), hex(8..10), hex(10..16))
}

fn wall_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Shared {
    fn set_stage(&self, stage: Stage, why: impl Into<String>) {
        let why = why.into();
        if stage == Stage::Failed {
            lock(&self.status).e2ee.note_detail(&format!("restore: {why}"));
        }
        {
            let mut restore = lock(&self.restore);
            (restore.stage, restore.why) = (stage, why);
        }
        lock(&self.status).history += 1;
    }

    /// Read what an earlier session kept, once the chat keys can be opened.
    pub(crate) fn load_restore(&self) {
        let Some(file) = self.restore_file() else { return };
        let mut restore = lock(&self.restore);
        match file.read() {
            Ok(Some(bytes)) => match Enrolment::from_bytes(&bytes) {
                Ok(Some(_)) => restore.stage = Stage::Unsettled,
                Ok(None) => if let Ok(member) = Member::from_bytes(&bytes) {
                    restore.files = Some(Arc::new(member.file_keys()));
                    (restore.member, restore.stage) = (Some(member), Stage::Joined);
                },
                Err(_) => {}
            },
            Ok(None) => {}
            Err(failure) => (restore.stage, restore.why) = (Stage::Failed, failure.code().into()),
        }
    }

    fn restore_file(&self) -> Option<EncryptedFileStore> {
        self.e2ee.chat_store().map(|store| store.history_device())
    }

    /// The stage, the tries left or nothing, and the kind of the last failure.
    pub(crate) fn restore_state(&self) -> [String; 3] {
        let restore = lock(&self.restore);
        [(restore.stage as i32).to_string(), restore.tries.map_or_else(String::new, |tries| tries.to_string()), restore.why.clone()]
    }

    /// Start one step on a thread of its own. False when it cannot be started now.
    pub(crate) fn start_restore(self: &Arc<Self>, job: Job) -> bool {
        if self.stop.load(Ordering::Acquire) || self.reads.get().is_none() || self.restore_file().is_none() {
            return false;
        }
        let before = {
            let mut restore = lock(&self.restore);
            let stage = restore.stage;
            let fits = match &job {
                Job::Look => !matches!(stage, Stage::Working | Stage::Joined | Stage::Unsettled),
                Job::Pin(pin) => matches!(stage, Stage::Ready | Stage::WrongPin)
                    && pin.len() == PIN_DIGITS && pin.iter().all(u8::is_ascii_digit)
                    && restore.refused.as_ref() != Some(pin),
                Job::Settle => stage == Stage::Unsettled,
            };
            if !fits {
                return false;
            }
            restore.stage = Stage::Working;
            restore.why.clear();
            stage
        };
        let shared = Arc::clone(self);
        let started = std::thread::Builder::new().name("history-restore".into()).spawn(move || shared.run_restore(job)).is_ok();
        if !started {
            lock(&self.restore).stage = before;
        }
        started
    }

    fn run_restore(&self, job: Job) {
        let mut post = |ask: &Ask| self.post_restore(ask);
        match job {
            Job::Look => match restore::find_backup(&mut post).and_then(|backup| restore::open_vault(&mut post, &backup)) {
                Ok(vault) => {
                    lock(&self.restore).tries = vault.tries;
                    let few = vault.tries.is_none_or(|tries| tries <= restore::TRIES_KEPT);
                    self.set_stage(if few { Stage::FewTries } else { Stage::Ready }, "");
                }
                Err(trouble) => self.stop_at(trouble),
            },
            Job::Pin(pin) => match self.enrol(&mut post, pin) {
                Ok(enrolment) => self.join_storage(&mut post, enrolment),
                Err(Some(trouble)) => self.stop_at(trouble),
                Err(None) => self.set_stage(Stage::Failed, "chat keys unavailable"),
            },
            Job::Settle => {
                let kept = self.restore_file().and_then(|file| file.read().ok()?)
                    .and_then(|bytes| Enrolment::from_bytes(&bytes).ok()?);
                match kept {
                    Some(enrolment) => self.join_storage(&mut post, enrolment),
                    None => self.set_stage(Stage::Failed, "kept request unavailable"),
                }
            }
        }
    }

    fn stop_at(&self, trouble: Trouble) {
        match trouble {
            Trouble::NoBackup => self.set_stage(Stage::NoBackup, ""),
            Trouble::NoPin => self.set_stage(Stage::NoPin, ""),
            Trouble::FewTries(tries) => {
                lock(&self.restore).tries = tries;
                self.set_stage(Stage::FewTries, "");
            }
            Trouble::WrongPin(tries) => {
                lock(&self.restore).tries = tries;
                let few = tries.is_none_or(|tries| tries <= restore::TRIES_KEPT);
                self.set_stage(if few { Stage::FewTries } else { Stage::WrongPin }, "");
            }
            other => self.set_stage(Stage::Failed, kind(other)),
        }
    }

    /// From the PIN to a device ready to join, kept on this phone. Everything here but the PIN
    /// itself only reads. `Err(None)` when this phone's own keys are not at hand, which is seen
    /// before a try is spent.
    fn enrol(&self, post: &mut restore::Post<'_>, pin: Zeroizing<Vec<u8>>) -> Result<Enrolment, Option<Trouble>> {
        let (ids, (_, account)) = (self.restore_ids.get().ok_or(None)?, self.inbox.get().ok_or(None)?);
        let store = self.e2ee.chat_store().ok_or(None)?;
        let state = load_state(&store, account.parse().map_err(|_| None)?).ok().flatten()
            .filter(|state| state.own_jid().is_some()).ok_or(None)?;
        let backup = restore::find_backup(post)?;
        let vault = restore::open_vault(post, &backup)?;
        lock(&self.restore).tries = vault.tries;
        let code = match restore::code_from_pin(post, vault, &pin, &mut OsRng) {
            Err(trouble @ Trouble::WrongPin(_)) => {
                lock(&self.restore).refused = Some(pin);
                return Err(Some(trouble));
            }
            other => other?,
        };
        drop(pin);
        let (key, device, epochs) = restore::open_backup(post, &backup, account, &code)?;
        let enrolment = Enrolment::prepare(&key, &device, epochs, &backup.id, &ids.session, &trace_id(), state.identity(), &mut OsRng)
            .map_err(|error| Trouble::Crypto("device", error))?;
        store.history_device().write(&enrolment.to_bytes()).map_err(|_| None)?;
        Ok(enrolment)
    }

    fn join_storage(&self, post: &mut restore::Post<'_>, enrolment: Enrolment) {
        let Some(file) = self.restore_file() else { return self.set_stage(Stage::Failed, "chat keys unavailable") };
        match restore::join(post, enrolment) {
            Ok(member) => {
                // The kept request stays when this fails, and gives the same device again.
                let kept = file.write(&member.to_bytes()).is_ok();
                let mut restore = lock(&self.restore);
                restore.files = Some(Arc::new(member.file_keys()));
                (restore.member, restore.refused) = (Some(member), None);
                restore.chats.clear();
                drop(restore);
                self.set_stage(Stage::Joined, if kept { "" } else { "not kept" });
            }
            Err(Trouble::Refused) => {
                let _ = file.erase();
                self.set_stage(Stage::Failed, "joining refused");
            }
            Err(trouble) => self.set_stage(Stage::Unsettled, kind(trouble)),
        }
    }

    /// The descriptor of a saved file with a fresh address from the storage, and the store its
    /// message is in. `status` is what the old address answered. Changes nothing on the server.
    pub(crate) fn renew_file(&self, id: &str, payload: &[u8], still: bool, status: u16) -> Option<(InboxStore, Zeroizing<Vec<u8>>)> {
        let note = |what: &str| lock(&self.status).e2ee.note_detail(&format!("old file: {status}, {what}"));
        let Some(object_id) = messenger_e2ee::media::object_id(payload, still) else {
            note("it has no name");
            return None;
        };
        let keys = {
            let restore = lock(&self.restore);
            if restore.lost.contains(&object_id) { return None; }
            restore.files.clone()?
        };
        let (inbox, account) = self.inbox.get()?;
        let store = { let _writer = inbox_write_lock(); InboxStore::open(inbox, account).ok()? };
        let row = store.message(id).ok()??;
        let name = store.sealed_name(account, &row.thread_id).ok()??;
        let media_type = if still { "preview" } else { media_type(store.message_detail(id).ok()?.kind)? };
        let file = File {
            thread_id: &name.id, message_id: id, object_id: &object_id, media_type, sent_ms: u64::try_from(row.timestamp_ms).ok()?,
        };
        match fresh_path(&mut |ask| self.post_restore(ask), &keys, &file) {
            Ok(path) => {
                let fresh = messenger_e2ee::media::with_path(payload, still, &path).map(Zeroizing::new);
                note(if fresh.is_some() { "new address" } else { "new address not usable" });
                Some((store, fresh?))
            }
            Err(trouble) => {
                note(&format!("no new address for a {media_type}: {}", kind(trouble)));
                if trouble == Trouble::Refused { lock(&self.restore).lost.insert(object_id); }
                None
            }
        }
    }

    fn post_restore(&self, ask: &Ask) -> Option<serde_json::Value> {
        let mut query = Query { doc_id: ask.doc_id, friendly_name: ask.name, variables: ask.variables.to_string() };
        let answer = self.ask(&query);
        zeroize::Zeroize::zeroize(&mut query.variables);
        answer_data(&answer?)
    }

    /// Ask for messages of an encrypted chat before the oldest saved one. `i64::MAX`, as a chat opens, only
    /// says whether there can be any; the saved ones are then compared once, see [`COMPARED`].
    pub(crate) fn ask_sealed(self: &Arc<Self>, thread: &str, shown_ms: i64, now: Instant) -> Progress {
        let mut restore = lock(&self.restore);
        if restore.member.is_none() || self.stop.load(Ordering::Acquire) {
            return Progress(Older::Unavailable, 0);
        }
        if let Some(chat) = restore.chats.get(thread) {
            match chat.older {
                Older::Loading | Older::Complete | Older::Unavailable => return Progress(chat.older, 0),
                Older::Failed if now < chat.at + COOL_DOWN => return Progress(Older::Failed, 0),
                _ => {}
            }
        }
        let opened = shown_ms == i64::MAX;
        if opened && (restore.chats.contains_key(thread) || self.compared(thread).is_none_or(|(_, from)| from.is_none())) {
            return Progress(Older::Stored, 0);
        }
        let before_ms = restore.chats.get(thread).and_then(|chat| chat.before_ms);
        restore.chats.insert(thread.to_owned(), Chat { older: Older::Loading, at: now, before_ms });
        restore.queue.push_back((thread.to_owned(), opened));
        if !restore.reading {
            let shared = Arc::clone(self);
            restore.reading = std::thread::Builder::new().name("history-pages".into()).spawn(move || shared.read_chats()).is_ok();
            if !restore.reading {
                restore.queue.clear();
                restore.chats.remove(thread);
                return Progress(Older::Failed, 0);
            }
        }
        Progress(if opened { Older::Stored } else { Older::Loading }, 0)
    }

    /// Where comparing the saved part of a chat starts, or `None` once it was done. The file keeps the word.
    fn compared(&self, thread: &str) -> Option<(EncryptedFileStore, Option<u64>)> {
        let file = self.e2ee.chat_store()?.history_compared(COMPARED, thread);
        let from = match file.read() {
            Ok(None) => Some(wall_ms()),
            Ok(Some(kept)) if kept.as_slice() != b"1" => std::str::from_utf8(&kept).ok().and_then(|at| at.parse().ok()),
            _ => None,
        };
        Some((file, from))
    }

    pub(crate) fn sealed_state(&self, thread: &str) -> Progress {
        let restore = lock(&self.restore);
        let unasked = if restore.member.is_some() { Older::Stored } else { Older::Unavailable };
        Progress(restore.chats.get(thread).map_or(unasked, |chat| chat.older), 0)
    }

    fn read_chats(&self) {
        loop {
            let (thread, opened, before_ms, member) = {
                let mut restore = lock(&self.restore);
                let Some((thread, opened)) = restore.queue.pop_front() else {
                    restore.reading = false;
                    return;
                };
                (thread.clone(), opened, restore.chats.get(&thread).and_then(|chat| chat.before_ms), restore.member.take())
            };
            // Taken out while in use, so that no lock is held across a request.
            let Some(mut member) = member else {
                lock(&self.restore).chats.remove(&thread);
                continue;
            };
            let outcome = self.read_chat(&mut member, &thread, before_ms, opened);
            let gone = matches!(outcome, Err(Some(Trouble::Gone)));
            let (older, next) = match &outcome {
                Ok(Some(next)) => (Older::Loaded, Some(*next)),
                Ok(None) | Err(Some(Trouble::ThreadUnknown)) => (Older::Complete, None),
                Err(None) => (Older::Unavailable, None),
                Err(Some(_)) => (Older::Failed, before_ms),
            };
            {
                let mut restore = lock(&self.restore);
                restore.chats.insert(thread, Chat { older, at: Instant::now(), before_ms: next });
                if gone {
                    restore.chats.clear();
                    restore.queue.clear();
                    restore.files = None;
                } else {
                    restore.member = Some(member);
                }
            }
            if gone {
                if let Some(file) = self.restore_file() { let _ = file.erase(); }
                self.set_stage(Stage::Failed, "secure storage was turned off or replaced");
            } else {
                if let Err(Some(trouble)) = outcome {
                    lock(&self.status).e2ee.note_detail(&format!("restore: {}", kind(trouble)));
                }
                self.history_changed();
            }
        }
    }

    /// Pages of one chat until something new was saved. Where to go on, or `None` at the
    /// beginning of the chat. `Err(None)` for a chat that cannot be asked for. One only `opened` is compared, and
    /// nothing older is read.
    fn read_chat(&self, member: &mut Member, thread: &str, before_ms: Option<u64>, opened: bool) -> Result<Option<u64>, Option<Trouble>> {
        let (ids, (inbox, account)) = (self.restore_ids.get().ok_or(None)?, self.inbox.get().ok_or(None)?);
        let mut store = { let _writer = inbox_write_lock(); InboxStore::open(inbox, account).map_err(|_| None)? };
        let name = store.sealed_name(account, thread).ok().flatten().ok_or(None)?;
        let oldest = store.oldest_message_ms(account, thread).map_err(|_| None)?;
        let (compared, from) = self.compared(thread).unzip();
        // From the newest message down to the oldest saved one, the first time.
        let from = from.flatten().filter(|_| oldest.is_some());
        // Messages that came live have their time in whole seconds.
        let mut before = before_ms.or(from).or(oldest.map(|oldest| oldest + 1_000)).unwrap_or_else(wall_ms);
        let mut comparing = from.is_some() && oldest.is_some_and(|oldest| before > oldest + 1_000);
        if opened && !comparing {
            return Ok(Some(before));
        }
        let chat = Thread { owner_id: account, id: &name.id, is_group: name.group };
        let (mut read_again, mut empty) = (0, 0);
        while empty < MAX_PAGES && read_again < MAX_COMPARED {
            if self.stop.load(Ordering::Acquire) {
                return Err(Some(Trouble::NoAnswer));
            }
            let page = restore::page(&mut |ask| self.post_restore(ask), member, &ids.app, &chat, before, PAGE)?;
            if page.learned && let Some(file) = self.restore_file() {
                let _ = file.write(&member.to_bytes());
            }
            if page.unread != restore::Unread::default() {
                let unread = page.unread;
                lock(&self.status).e2ee.note_detail(&format!(
                    "restore: {} read, {} old form, {} unknown epoch, {} unsupported, {} failed, {} changes failed, {} empty{}",
                    page.messages.len(), unread.echo, unread.epoch, unread.unsupported, unread.failed, unread.changes, unread.empty,
                    unread.why.map_or_else(String::new, |(form, error)| format!("; first: {form}, {error}"))));
            }
            let saved = self.save_restored(&mut store, account, thread, name.group, page.messages).map_err(|(step, code)| {
                lock(&self.status).e2ee.note_detail(&format!("restore: storage: {step} {code}"));
                Some(Trouble::NoAnswer)
            })?;
            let below = page.before_ms.is_none_or(|next| oldest.is_none_or(|oldest| next <= oldest + 1_000));
            match page.before_ms {
                Some(next) if comparing && !below => (before, read_again) = (next, read_again + 1),
                next => {
                    if comparing && let Some(file) = &compared {
                        let _ = file.write(b"1");
                    }
                    comparing = false;
                    match next {
                        next if opened => return Ok(next),
                        Some(next) if saved == 0 => (before, empty) = (next, empty + 1),
                        next => return Ok(next),
                    }
                }
            }
        }
        // A long chat goes on from here in the next session.
        if comparing && let Some(file) = &compared {
            let _ = file.write(before.to_string().as_bytes());
        }
        Ok(Some(before))
    }

    /// Save what is not here yet. A message already saved keeps what it has.
    fn save_restored(&self, store: &mut InboxStore, account: &str, thread: &str, group: bool, page: Vec<Restored>)
        -> Result<usize, (&'static str, &'static str)> {
        let now = wall_ms();
        let mut unread = crate::e2ee_connector::E2eeStatus::new();
        let mut incoming = Incoming::default();
        let mut files = HashMap::new();
        for restored in page {
            let id = restored.message.message_id.clone();
            if gone_by(&restored.message, now) || !matches!(store.message_even_if_due(&id), Ok(None)) {
                continue;
            }
            let Restored { message, changes, attachments } = restored;
            for (part, changed) in std::iter::once((message, false)).chain(changes.into_iter().map(|change| (change, true))) {
                if changed && !names(&part.content, &id) {
                    continue;
                }
                let mut message = incoming_of(part, account, thread, group);
                if let Content::Media(media) | Content::ViewOnce { media, .. } = &mut message.content {
                    refresh(&mut media.transport_payload, &attachments);
                }
                if !changed {
                    files.extend(crate::e2ee_connector::files_of(&message));
                    // Only the kind, so that what is left out can be known.
                    if let Content::Unsupported(kind) = &message.content {
                        lock(&self.status).e2ee.note_detail(&format!("restore: not shown: {kind}"));
                    }
                }
                absorb(&mut unread, messenger_e2ee::events::ClientEvent::Message(Box::new(message)), now, &mut incoming);
            }
        }
        persist_restored(self, store, account, incoming, &files)
    }
}

/// The server's word for what an attachment is.
fn media_type(kind: MessageKind) -> Option<&'static str> {
    Some(match kind {
        MessageKind::Image => "image",
        MessageKind::Video => "video",
        MessageKind::Gif => "gif",
        MessageKind::Voice | MessageKind::Audio => "audio",
        MessageKind::Document => "file",
        MessageKind::Sticker => "sticker",
        // The picture of a card.
        MessageKind::Text => "xma",
        _ => return None,
    })
}

/// Whether the message was to disappear before now.
fn gone_by(message: &Part, now_ms: u64) -> bool {
    message.application.ephemeral.as_ref().is_some_and(|setting| {
        let setting = messenger_core::sqlite::inbox::Ephemeral {
            lifetime_secs: setting.expiration_secs, set_at: setting.setting_timestamp, kind: setting.kind,
        };
        setting.own_window_ms().is_some_and(|window| message.timestamp_ms.saturating_add(window) <= now_ms)
    })
}

/// Whether a reaction, edit or unsend is about this message. Other parts name it their own way.
fn names(content: &Content, id: &str) -> bool {
    match content {
        Content::Reaction(reaction) => reaction.target_id() == Some(id),
        Content::Edit(edit) => edit.target_id() == Some(id),
        Content::Revoke(revoke) => revoke.target_id() == Some(id),
        Content::PollVote(_) | Content::ViewOncePlayed(_) => true,
        _ => false,
    }
}

/// A restored part in the form the encrypted socket gives its messages. The chat is named by
/// its thread, so nothing has to be moved into it afterwards.
fn incoming_of(part: Part, account: &str, thread: &str, group: bool) -> IncomingMessage {
    IncomingMessage {
        chat: Jid::messenger(thread, 0),
        thread_key: Some(thread.to_owned()),
        from_me: part.sender_id == account,
        sender: Jid::messenger(part.sender_id, 0),
        message_id: part.message_id,
        timestamp: Some(part.timestamp_ms / 1_000),
        is_group: group,
        forwarded: part.application.is_forwarded == Some(true),
        set: part.application.photo_set(),
        reply_to: part.application.quoted.and_then(|quoted| quoted.stanza_id),
        ephemeral: part.application.ephemeral,
        content: part.content,
    }
}

/// Put the storage's fresh address of a file in place of the one that has run out.
fn refresh(payload: &mut Vec<u8>, attachments: &[(String, String)]) {
    let holds = |id: &str| !id.is_empty() && payload.windows(id.len()).any(|part| part == id.as_bytes());
    let found = attachments.iter().find(|(id, _)| holds(id));
    let address = found.or(match attachments { [only] => Some(only), _ => None });
    if let Some(fresh) = address.and_then(|(_, url)| messenger_e2ee::media::with_address(payload, url)) {
        *payload = fresh;
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::*;
    use jni::{JNIEnv, objects::{JByteArray, JClass, JObject, JString}, sys::{JNI_FALSE, JNI_TRUE, jboolean, jint, jlong, jobjectArray}};
    use std::panic::{AssertUnwindSafe, catch_unwind};

    fn packed(read: impl FnOnce() -> Option<Progress>) -> jlong {
        catch_unwind(AssertUnwindSafe(read)).ok().flatten().map_or(0, |Progress(older, _)| older as jlong)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeRestore_askNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, shown_ms: jlong,
    ) -> jlong {
        packed(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            Some(shared.ask_sealed(&thread, shown_ms, Instant::now()))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeRestore_olderNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>,
    ) -> jlong {
        packed(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            Some(shared.sealed_state(&thread))
        })
    }

    /// See [`Shared::restore_state`]. Null without a session.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeRestore_stateNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let values = super::super::session(handle as u64)?.restore_state();
            let array = env.new_object_array(3, "java/lang/String", JObject::null()).ok()?;
            for (index, value) in values.iter().enumerate() {
                let text = env.auto_local(env.new_string(value).ok()?);
                env.set_object_array_element(&array, index as i32, &text).ok()?;
            }
            Some(array.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// 0 looks the storage up, 1 enters the PIN and 2 sends the kept request again.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeRestore_startNative(
        env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, step: jint, pin: JByteArray<'_>,
    ) -> jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let job = match step {
                0 => Job::Look,
                1 => Job::Pin(Zeroizing::new(env.convert_byte_array(&pin).ok()?)),
                2 => Job::Settle,
                _ => return None,
            };
            Some(shared.start_restore(job))
        })).ok().flatten().map_or(JNI_FALSE, |started| if started { JNI_TRUE } else { JNI_FALSE })
    }
}

#[cfg(test)]
mod tests;
