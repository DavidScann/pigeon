//! Background Meta web-session connection for the Android client.
//!
//! One session runs at a time on its own thread. It loads the bootstrap page,
//! opens the gateway socket, syncs, and writes plain-text threads and messages
//! into the account-bound inbox database. Java sees only a content-free status
//! (phase, counts, error codes and send states) and never message text.
//! Sending is refused unless the session was started with sending allowed.

pub(crate) mod activity;
mod watched;
mod plain;
mod attachments;
pub(crate) mod transfers;
mod appearance;
mod catalog;
mod routes;
pub(crate) mod removals;
pub(crate) mod expiry;
mod people;
pub(crate) mod cards;
mod link_preview;
mod lost_links;
mod history;
pub(crate) mod restore;
mod join;
mod message_search;
mod renewal;
mod shared_media;
pub(crate) mod stickers;
mod stories;
mod manage;
mod polls;
mod pinned_chats;
mod full_contacts;
mod presence;
#[cfg(any(feature = "app-bridge", test))]
pub(crate) mod app;
#[cfg(feature = "shape-recorder")]
mod shape_file;
use plain::Outgoing;

use crate::e2ee_connector::{self, E2eeControl, E2eePhase, E2eeStart, E2eeStatus};
use messenger_core::sqlite::inbox::{
    ContactName, InboxBatch, InboxMessage, InboxStore, MAX_DIRECTORY_UPDATES, MAX_EVENTS, MAX_MENTION_UPDATES, MAX_NAME_BYTES, MentionSpan, MessageMentions, MAX_PICTURE_UPDATES, MAX_THEME_UPDATES, ParticipantChange,
    PictureOwner, PictureUpdate, ReplyLink, StoredPictures, ThemeUpdate, ThreadFolder, ThreadMeta, MessageTimer,
};
use messenger_protocol::{
    web_session::GraphqlSession,
    connector::{Connector, ConnectorError, ConnectorEvent, Http, ReqwestHttp, TungsteniteTransport, fetch_bootstrap, wake::Waker},
    lightspeed::{ContactSource, Record, ThreadSource, ThreadUpdate},
    mention::{MAX_MENTIONS, Mention},
    web_session::{WebHost, WebSessionCookies},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;
pub(crate) use watched::{Lock, Watched};

const POLL_BUDGET: Duration = Duration::from_millis(500);
const MAX_PENDING_SENDS: usize = 16;
const MAX_TRACKED_SENDS: usize = 64;
/// Read marks waiting to be sent. Marking a thread read is idempotent, so the queue is small and a
/// thread already waiting is never queued twice.
const MAX_PENDING_READS: usize = 16;
pub(crate) const MAX_TEXT_BYTES: usize = 20_000;
const MAX_BATCH_MESSAGES: usize = 500;
const SYNC_DATABASES: u64 = 3;
const MAX_ERROR_DETAILS: usize = 8;
const MAX_ERROR_DETAIL_BYTES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase { Starting, Bootstrapping, Connecting, Syncing, Live, Stopped, Disconnected, Failed }

impl Phase {
    fn name(self) -> &'static str {
        match self {
            Self::Starting => "starting", Self::Bootstrapping => "bootstrapping", Self::Connecting => "connecting",
            Self::Syncing => "syncing", Self::Live => "live", Self::Stopped => "stopped",
            Self::Disconnected => "disconnected", Self::Failed => "failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
/// `Held` is uploaded, and waits for the pictures it goes together with.
pub(crate) enum SendState { Queued, Uploading, Held, Sent, Confirmed, Failed(&'static str) }

impl SendState {
    fn pending(&self) -> bool { matches!(self, Self::Queued | Self::Uploading | Self::Held | Self::Sent) }
}

#[derive(Debug)]
pub(crate) struct Status {
    phase: Phase,
    error: Option<&'static str>,
    permanent: bool,
    threads: u64,
    encrypted_threads: u64,
    messages: u64,
    changes: u64,
    appearance: u64,
    directory: u64,
    /// Moves when a request for older messages or chats ends.
    history: u64,
    databases_synced: u64,
    protocol_errors: u64,
    /// Distinct connector error details. These name protocol fields and numbers, never content.
    error_details: Vec<String>,
    synced_databases: Vec<i64>,
    sends: BTreeMap<u64, SendState>,
    /// The inbox ID of the message each send is saved as, for requests of either kind. Memory only,
    /// and not part of the status JSON.
    saved_as: BTreeMap<u64, String>,
    /// The encrypted chat client's progress; it writes this from its own thread.
    pub(crate) e2ee: E2eeStatus,
}

impl Status {
    /// Something saved changed outside the sync's own counters, so the screen reads it again.
    pub(crate) fn redraw(&mut self) { self.changes += 1; }

    pub(crate) fn new() -> Self {
        Self { phase: Phase::Starting, error: None, permanent: false, threads: 0, encrypted_threads: 0, messages: 0, changes: 0, appearance: 0, directory: 0, history: 0,
            databases_synced: 0, protocol_errors: 0, error_details: Vec::new(), synced_databases: Vec::new(),
            sends: BTreeMap::new(), saved_as: BTreeMap::new(),
            e2ee: E2eeStatus::new() }
    }

    /// Content-free JSON for the Java status screen.
    pub(crate) fn to_json(&self) -> String {
        let sends: Vec<_> = self.sends.iter().map(|(request, state)| {
            let (name, reason) = match state {
                SendState::Queued => ("queued", None), SendState::Held => ("held", None), SendState::Uploading | SendState::Sent => ("sent", None),
                SendState::Confirmed => ("confirmed", None), SendState::Failed(reason) => ("failed", Some(*reason)),
            };
            serde_json::json!({ "request": request, "state": name, "reason": reason })
        }).collect();
        serde_json::json!({
            "phase": self.phase.name(), "error": self.error, "permanent": self.permanent,
            "threads": self.threads, "encrypted_threads": self.encrypted_threads, "messages": self.messages,
            "changes": self.changes, "appearance": self.appearance, "directory": self.directory, "history": self.history, "databases_synced": self.databases_synced, "protocol_errors": self.protocol_errors,
            "error_details": self.error_details, "synced_databases": self.synced_databases, "sends": sends,
            "e2ee": self.e2ee.to_value(),
        }).to_string()
    }

    /// Counts a protocol error and keeps a bounded set of distinct details for diagnosis.
    fn note_error(&mut self, detail: &str) {
        self.protocol_errors += 1;
        let mut end = detail.len().min(MAX_ERROR_DETAIL_BYTES);
        while !detail.is_char_boundary(end) { end -= 1; }
        let detail = &detail[..end];
        if self.error_details.len() < MAX_ERROR_DETAILS && !self.error_details.iter().any(|seen| seen == detail) {
            self.error_details.push(detail.to_owned());
        }
    }

    fn fail(&mut self, code: &'static str, permanent: bool) {
        self.phase = Phase::Failed; self.error = Some(code); self.permanent = permanent;
    }

    /// The connection ended. Facebook also closes it as unauthorized when the person logs out in a browser
    /// elsewhere, with this session still good. So that is never the last word: the next start loads the page
    /// again, and only the page says whether the session ended.
    fn disconnected(&mut self, unauthorized: bool) {
        self.phase = Phase::Disconnected; self.permanent = false;
        self.error = Some(if unauthorized { "unauthorized" } else { "connection_lost" });
    }

    /// Must be called before the message can be read from the inbox, so that whoever sees the row
    /// can also learn which send it belongs to.
    pub(crate) fn name_send(&mut self, request: u64, message_id: &str) {
        if message_id.is_empty() { return; }
        self.saved_as.insert(request, message_id.to_owned());
        while self.saved_as.len() > MAX_TRACKED_SENDS { self.saved_as.pop_first(); }
    }

    fn track_send(&mut self, request: u64, state: SendState) {
        self.sends.insert(request, state);
        while self.sends.len() > MAX_TRACKED_SENDS {
            let Some(oldest) = self.sends.iter().find_map(|(id,state)| (!state.pending()).then_some(*id)) else { break };
            self.sends.remove(&oldest);
        }
    }
}

/// Picture links for threads and contacts. CDN links are short-lived: they are kept in the account's
/// inbox store so a resumed sync, which mostly sends changes, still has them, but they never go into
/// the status JSON. A link the CDN refuses is forgotten, and only a fresh record can bring it back.
#[derive(Default)]
struct Pictures {
    threads: HashMap<i64, String>,
    contacts: HashMap<i64, String>,
    other: HashMap<i64, i64>,
    attachments: attachments::Links,
    /// Links the CDN refused. Never offered again and never stored again.
    dead: HashSet<String>,
    /// Links learned since the last store write, and links to delete from the store.
    learned: BTreeMap<(bool, i64), PictureUpdate>,
    forgotten: Vec<String>,
    cleared: HashSet<i64>,
}

const PICTURE_LIMIT: usize = 2000;
const MAX_DEAD_LINKS: usize = 4096;

impl Pictures {
    fn update(&mut self, records: &[Record]) {
        for record in records {
            let valid = |s: &&str| !s.chars().any(char::is_control)
                && messenger_e2ee::media::avatar_url(s).is_some() && !self.dead.contains(*s);
            let (kind,map,id,raw) = match record {
                Record::ThreadUpdate(ThreadUpdate::Image {thread_key,url,fallback}) if *thread_key>0 => {
                    let raw=url.as_deref().filter(valid).or_else(||fallback.as_deref().filter(valid));
                    if raw.is_none() && url.as_deref()==Some("") && fallback.as_deref().is_none_or(str::is_empty) {
                        self.threads.remove(thread_key);
                        self.learned.remove(&(true,*thread_key));
                        self.cleared.insert(*thread_key);
                        continue;
                    }
                    (PictureOwner::Thread,&mut self.threads,*thread_key,raw)
                }
                Record::Thread(t) => (PictureOwner::Thread,&mut self.threads,t.thread_key,t.picture_url.as_deref()),
                Record::Contact(c) => (PictureOwner::Contact,&mut self.contacts,c.contact_id,c.profile_picture_url.as_deref()),
                _=>continue,
            };
            if let Some(url) = raw.filter(valid) {
                if id>0 && (map.len()<PICTURE_LIMIT || map.contains_key(&id)) && map.get(&id).map(String::as_str)!=Some(url) {
                    if kind==PictureOwner::Thread { self.cleared.remove(&id); }
                    map.insert(id,url.to_owned());
                    self.learned.insert((kind == PictureOwner::Thread, id), PictureUpdate { owner: kind, id: id.to_string(), url: url.to_owned() });
                }
            }
        }
    }

    /// Adds what an earlier launch saved. A link that arrived in this launch is newer and stays.
    fn load(&mut self, stored: StoredPictures) {
        for (list, map) in [(stored.threads,&mut self.threads),(stored.contacts,&mut self.contacts)] {
            for (id,url) in list {
                let Ok(id) = id.parse::<i64>() else { continue };
                if id>0 && map.len()<PICTURE_LIMIT && !self.dead.contains(&url) && messenger_e2ee::media::avatar_url(&url).is_some() {
                    map.entry(id).or_insert(url);
                }
            }
        }
        for (thread,contact) in stored.peers {
            if let (Ok(thread),Ok(contact)) = (thread.parse::<i64>(),contact.parse::<i64>()) {
                if thread>0 && contact>0 && self.other.len()<PICTURE_LIMIT { self.other.entry(thread).or_insert(contact); }
            }
        }
    }

    fn url(&self, id: i64) -> Option<&String> {
        self.threads.get(&id).or_else(|| self.contacts.get(self.other.get(&id)?))
    }

    /// One person's picture, for the messages they sent. A one-to-one chat's picture is that
    /// person's too: an unencrypted chat is named by their ID, an encrypted one by its own.
    fn person(&self, id: i64) -> Option<&String> {
        self.contacts.get(&id).or_else(|| self.threads.get(&id)).or_else(|| {
            self.other.iter().filter(|(_, peer)| **peer == id).find_map(|(thread, _)| self.threads.get(thread))
        })
    }

    /// The link Java means by `key`: a conversation's ID, or "c:" and a contact's ID. No database read:
    /// the links a session knows are in memory.
    #[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
    fn named(&self, key: &str) -> Option<&String> {
        match key.strip_prefix("c:") {
            Some(contact) => self.person(plain::key(contact)?),
            None => self.url(plain::key(key)?),
        }
    }

    /// Refresh the peer mapping from the final database state. Never use the
    /// first participant in a partial group as the group's picture.
    fn replace_peers(&mut self, threads: &[String], peers: &[Option<String>]) -> bool {
        let mut changed = false;
        for (index, id) in threads.iter().enumerate() {
            let Some(id) = plain::key(id) else { continue };
            match peers.get(index).and_then(Option::as_deref).and_then(plain::key) {
                Some(peer) if self.other.len() < PICTURE_LIMIT || self.other.contains_key(&id) => {
                    changed |= self.other.insert(id, peer) != Some(peer);
                }
                _ => changed |= self.other.remove(&id).is_some(),
            }
        }
        changed
    }

    /// Stable cache generation across reconnects. No URL leaves the native
    /// layer. A zero stamp means that this conversation or person has no picture.
    /// Links are signed anew all the time, so only what names the photo counts.
    #[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
    fn version(&self, key: &str) -> i64 {
        use sha2::{Digest, Sha256};
        let Some(url) = self.named(key) else { return 0 };
        let hash = Sha256::digest(photo_of(url).as_bytes());
        (i64::from_be_bytes(hash[..8].try_into().unwrap()) & i64::MAX).max(1)
    }

    /// The CDN refused this link. Drop it from memory and queue its removal from the store.
    fn expire(&mut self, url: &str) {
        if self.dead.len()>=MAX_DEAD_LINKS { self.dead.clear(); }
        self.dead.insert(url.to_owned());
        self.threads.retain(|_,v| v!=url);
        self.contacts.retain(|_,v| v!=url);
        self.learned.retain(|_, u| u.url!=url);
        if self.forgotten.len()<MAX_PICTURE_UPDATES { self.forgotten.push(url.to_owned()); }
    }

    fn take_pending(&mut self) -> (Vec<PictureUpdate>,Vec<String>) {
        (std::mem::take(&mut self.learned).into_values().collect(),std::mem::take(&mut self.forgotten))
    }
}

/// The part of a picture link that stays while the photo does: its file, and the size and crop asked for.
/// A link that names no file counts whole.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
fn photo_of(url: &str) -> std::borrow::Cow<'_, str> {
    let (link, query) = url.split_once('?').unwrap_or((url, ""));
    let path = link.split_once("://").and_then(|(_, rest)| rest.split_once('/')).map_or("", |(_, path)| path);
    if !path.rsplit('/').next().is_some_and(|file| file.contains('.')) { return url.into(); }
    let cut = query.split('&').find(|part| part.starts_with("stp=")).unwrap_or("");
    format!("{path}?{cut}").into()
}

/// Best effort: a failed picture write never ends the sync.
fn save_pictures(shared: &Shared, store: &mut InboxStore, account: &str) {
    let ((learned,forgotten),cleared) = {
        let mut pictures = lock(&shared.pictures);
        (pictures.take_pending(),std::mem::take(&mut pictures.cleared))
    };
    if learned.is_empty() && forgotten.is_empty() && cleared.is_empty() { return; }
    let _writer = inbox_write_lock();
    let ids:Vec<_>=cleared.into_iter().map(|id|id.to_string()).collect();
    for chunk in ids.chunks(MAX_PICTURE_UPDATES) { let _ = store.clear_thread_pictures(account,chunk); }
    for chunk in learned.chunks(MAX_PICTURE_UPDATES) { let _ = store.upsert_pictures(account,chunk); }
    if !forgotten.is_empty() { let _ = store.forget_pictures(account,&forgotten); }
}

/// Best effort: a failed color write never ends the sync. Colors lost that way come back with the next thread row.
fn save_themes(shared: &Shared, store: &mut InboxStore, account: &str) {
    let (learned, emojis, choices) = {
        let mut themes = lock(&shared.themes);
        (themes.take_pending(), std::mem::take(&mut themes.pending_emoji).into_iter()
            .map(|(id,value)| (id.to_string(),value)).collect::<Vec<_>>(),
            std::mem::take(&mut themes.pending_choices).into_iter().collect::<Vec<_>>())
    };
    if learned.is_empty() && emojis.is_empty() && choices.is_empty() { return; }
    let _writer = inbox_write_lock();
    for chunk in learned.chunks(MAX_THEME_UPDATES) { let _ = store.apply_themes(account, chunk); }
    for chunk in emojis.chunks(MAX_THEME_UPDATES) { let _ = store.apply_quick_emoji(account, chunk); }
    for chunk in choices.chunks(MAX_THEME_UPDATES) { let _ = store.apply_theme_choices(account, chunk); }
}

/// The chat colors participants chose, newest wins. Changes queue in `pending` and go to the inbox store
/// (`save_themes`), and the stored colors load at session start, so a resumed sync that does not resend a
/// thread row still has its color. Reading a chat setting never sends a change.
#[derive(Default)]
struct Themes {
    bubbles: HashMap<i64, i32>,
    emoji: HashMap<i64, String>,
    pending_emoji: HashMap<i64, Option<String>>,
    /// Theme IDs seen with their colour, and those still to be saved for the theme chooser.
    choices: HashMap<i64, i32>,
    pending_choices: HashMap<i64, i32>,
    /// Latest change per thread since the last save: `None` clears the stored color.
    pending: HashMap<i64, Option<i32>>,
    /// The theme each chat's row named, -1 for none, in memory only; and whether one changed.
    ids: HashMap<i64, i64>,
    ids_changed: bool,
}

/// A look the server accepted for a chat without sending the chat's row again.
pub(crate) enum Look { Emoji(String), Theme(i64) }

impl Themes {
    const LIMIT: usize = 2000;

    /// Shows an accepted look until a row says otherwise. A theme whose color is not known here loses
    /// the old theme's color.
    fn settle(&mut self, key: i64, look: &Look) {
        let room = |len: usize, held: bool| len < Self::LIMIT || held;
        match look {
            Look::Emoji(emoji) => if room(self.emoji.len(), self.emoji.contains_key(&key)) {
                self.emoji.insert(key, emoji.clone());
                self.pending_emoji.insert(key, Some(emoji.clone()));
            },
            Look::Theme(theme) => {
                if room(self.ids.len(), self.ids.contains_key(&key)) { self.ids.insert(key, *theme); }
                let color = self.choices.get(theme).copied()
                    .filter(|_| room(self.bubbles.len(), self.bubbles.contains_key(&key)));
                match color {
                    Some(color) => { self.bubbles.insert(key, color); }
                    None => { self.bubbles.remove(&key); }
                }
                self.pending.insert(key, color);
            }
        }
    }

    /// Implementation choice: only an opaque ARGB value counts. Anything else (an unset column, a small
    /// number that may be a theme ID, a transparent color) reads as "no color" instead of being guessed at.
    /// The result is the Android `int` with alpha 0xFF, so it is never 0, which Java reads as "none".
    fn bubble_color(raw: i64) -> Option<i32> {
        let high = raw >> 32;
        let opaque = (raw >> 24) & 0xFF == 0xFF;
        (opaque && (high == 0 || high == -1)).then_some(raw as u32 as i32)
    }

    fn wear_emoji(&mut self, id: i64, choice: Option<&String>) {
        match choice {
            Some(symbol) if messenger_core::sqlite::inbox::valid_quick_emoji(symbol)
                && (self.emoji.len()<Self::LIMIT || self.emoji.contains_key(&id))
                && self.emoji.get(&id)!=Some(symbol) => {
                self.emoji.insert(id,symbol.clone());
                self.pending_emoji.insert(id,Some(symbol.clone()));
            }
            None if self.emoji.remove(&id).is_some() => { self.pending_emoji.insert(id,None); }
            _ => {}
        }
    }

    fn update(&mut self, records: &[Record]) {
        for record in records {
            match record {
                // Said on their own, without the chat's row. No emoji is the usual one.
                Record::ThreadUpdate(ThreadUpdate::Emoji { thread_key, emoji }) if *thread_key > 0 => {
                    self.wear_emoji(*thread_key, Some(emoji).filter(|emoji| !emoji.is_empty()));
                }
                Record::ThreadUpdate(ThreadUpdate::Theme { thread_key, theme_id, color }) if *thread_key > 0 => {
                    if let Some(color) = color.and_then(Self::bubble_color)
                        && (self.choices.len() < Self::LIMIT || self.choices.contains_key(theme_id))
                        && self.choices.insert(*theme_id, color) != Some(color) {
                        self.pending_choices.insert(*theme_id, color);
                    }
                    self.ids_changed |= self.theme_id(*thread_key) != *theme_id;
                    self.settle(*thread_key, &Look::Theme(*theme_id));
                }
                _ => {}
            }
            let Record::Thread(thread) = record else { continue };
            let id = thread.thread_key;
            if id <= 0 { continue; }
            // A replaced row that names no theme says the chat has none.
            let named = thread.theme_id.or((thread.source == ThreadSource::DeleteThenInsert).then_some(-1));
            if let Some(named) = named
                && (self.ids.len() < Self::LIMIT || self.ids.contains_key(&id))
                && self.ids.insert(id, named) != Some(named) {
                self.ids_changed = true;
            }
            if let Some(choice) = &thread.custom_emoji { self.wear_emoji(id, choice.as_ref()); }
            if let (Some(theme), Some(color)) = (thread.theme_id, thread.outgoing_bubble_color.and_then(Self::bubble_color))
                && (self.choices.len() < Self::LIMIT || self.choices.contains_key(&theme))
                && self.choices.insert(theme, color) != Some(color) {
                self.pending_choices.insert(theme, color);
            }
            match thread.outgoing_bubble_color.and_then(Self::bubble_color) {
                Some(color) if thread.thread_key > 0 => {
                    if (self.bubbles.len() < Self::LIMIT || self.bubbles.contains_key(&thread.thread_key))
                        && self.bubbles.insert(thread.thread_key, color) != Some(color) {
                        self.pending.insert(thread.thread_key, Some(color));
                    }
                }
                // A delete-then-insert row replaces the whole thread, so an empty color clears it. An
                // update row may be short, so an empty color there says nothing.
                _ if thread.source == ThreadSource::DeleteThenInsert => {
                    if self.bubbles.remove(&thread.thread_key).is_some() {
                        self.pending.insert(thread.thread_key, None);
                    }
                }
                _ => {}
            }
        }
    }

    /// Adds what an earlier launch saved. A color that arrived in this launch is newer and stays.
    fn load(&mut self, stored: Vec<(String, i32)>) {
        for (id, color) in stored {
            let Ok(key) = id.parse::<i64>() else { continue };
            if key > 0 && self.bubbles.len() < Self::LIMIT && Self::bubble_color(i64::from(color)) == Some(color)
                && !self.pending.contains_key(&key) {
                self.bubbles.entry(key).or_insert(color);
            }
        }
    }

    fn take_pending(&mut self) -> Vec<ThemeUpdate> {
        std::mem::take(&mut self.pending).into_iter()
            .map(|(key, color)| ThemeUpdate { thread_id: key.to_string(), color }).collect()
    }

    /// 0 when no row has named the chat's theme, -1 when its row named none.
    fn theme_id(&self, thread_key: i64) -> i64 { self.ids.get(&thread_key).copied().unwrap_or(0) }

    /// 0 when the chat has no usable color.
    fn bubble(&self, thread_key: i64) -> i32 { self.bubbles.get(&thread_key).copied().unwrap_or(0) }
}

pub(crate) struct Shared {
    pub(crate) status: Watched<Status>,
    outgoing: Mutex<VecDeque<Outgoing>>,
    activity: Mutex<activity::Activity>,
    routes: Mutex<routes::Watches>,
    people: Mutex<people::Requests>,
    history: Mutex<history::Requests>,
    restore: Mutex<restore::Restore>,
    unlinked: Mutex<messenger_e2ee::unlinked::Stock>,
    unlinked_cards: Mutex<messenger_e2ee::unlinked::Stock>,
    restore_ids: OnceLock<restore::Ids>,
    message_search: Mutex<message_search::Requests>,
    shared_media: Mutex<shared_media::Requests>,
    lost_links: Mutex<lost_links::Requests>,
    renewals: renewal::Renewals,
    join: Mutex<join::Requests>,
    manage: Mutex<manage::Requests>,
    chat_pins: Mutex<pinned_chats::Requests>,
    presence: Mutex<presence::Presence>,
    full_contacts: Mutex<full_contacts::FullContacts>,
    polls: Mutex<polls::Requests>,
    share_activity: AtomicBool,
    pub(crate) stop: AtomicBool,
    pub(crate) e2ee: E2eeControl,
    pictures: Mutex<Pictures>,
    pub(crate) inbox: OnceLock<(PathBuf,String)>,
    themes: Mutex<Themes>,
    /// Themes made for one chat, which arrive with the sync.
    synced_themes: Mutex<catalog::SyncedThemes>,
    /// What the pickers list is asked through this; set once the page is read.
    reads: OnceLock<catalog::Reads>,
    catalog: Mutex<catalog::Memory>,
    stories: Mutex<stories::Memory>,
    /// Uploads the photo of a story; set with `reads`.
    story_photos: OnceLock<Box<stories::Uploader>>,
    /// Saved send preference. Plain sends check it again just before dispatch.
    allow_send: AtomicBool,
    pub(crate) next_request: AtomicU64,
    pub(crate) uploads: transfers::Uploads,
    /// Ends the web connection's wait, for something just queued.
    waker: Waker,
    /// Hears when an ordinary group calls, where the app asked for that.
    #[cfg(any(target_os = "android", feature = "host-jni", feature = "calls"))]
    bell: Mutex<Option<messenger_call::bell::Bell>>,
}

pub(crate) fn lock<L: Lock>(value: &L) -> L::Guard<'_> { value.hold() }

impl Shared {
    pub(crate) fn new(allow_send: bool) -> Self {
        Self { status: Watched::new(Status::new()), outgoing: Mutex::new(VecDeque::new()), activity: Mutex::default(), share_activity: AtomicBool::new(false),
            stop: AtomicBool::new(false), routes: Mutex::default(), people: Mutex::default(), history: Mutex::default(), restore: Mutex::default(), unlinked: Mutex::default(), unlinked_cards: Mutex::new(messenger_e2ee::unlinked::Stock::for_cards()), restore_ids: OnceLock::new(), message_search: Mutex::default(), shared_media: Mutex::default(), lost_links: Mutex::default(), renewals: Default::default(), join: Mutex::default(), manage: Mutex::default(), polls: Mutex::default(), chat_pins: Mutex::default(), presence: Mutex::default(), full_contacts: Mutex::default(),
            e2ee: E2eeControl::new(), pictures: Mutex::default(), inbox: OnceLock::new(), themes: Mutex::default(), synced_themes: Mutex::default(), reads: OnceLock::new(), catalog: Mutex::default(), stories: Mutex::default(), story_photos: OnceLock::new(), allow_send: AtomicBool::new(allow_send), next_request: AtomicU64::new(1), uploads: Mutex::default(), waker: Waker::new(),
            #[cfg(any(target_os = "android", feature = "host-jni", feature = "calls"))]
            bell: Mutex::default() }
    }

    /// Listens for calls of ordinary groups, for as long as the session lasts.
    #[cfg_attr(not(any(target_os = "android", feature = "calls")), allow(dead_code))]
    #[cfg(any(target_os = "android", feature = "host-jni", feature = "calls"))]
    pub(crate) fn hear_groups(self: &Arc<Self>, cookies: &str, account: &str) {
        use crate::e2ee_connector::now_ms;
        use messenger_call::bell::{Bell, Rung};
        let shared = Arc::downgrade(self);
        let bell = Bell::listen(cookies, account, move |rung| {
            let Some(shared) = shared.upgrade() else { return };
            let e2ee = &mut lock(&shared.status).e2ee;
            match rung {
                Rung::Rings { call, group, video } => e2ee.group_rings(call, group, video, now_ms()),
                Rung::Over { call, answered } => e2ee.end_call(call, answered, now_ms()),
            }
        });
        *lock(&self.bell) = bell;
        // It may have been stopped meanwhile.
        if self.stop.load(Ordering::Acquire) { self.hush(); }
    }

    #[cfg(any(target_os = "android", feature = "host-jni", feature = "calls"))]
    fn hush(&self) { *lock(&self.bell) = None; }
    #[cfg(not(any(target_os = "android", feature = "host-jni", feature = "calls")))]
    fn hush(&self) {}

    /// The person declined this call here. One of an encrypted chat is told by whoever listens to it.
    #[cfg_attr(not(any(target_os = "android", feature = "host-jni", feature = "app-bridge")), allow(dead_code))]
    pub(crate) fn declined_call(&self, token: u64) {
        #[cfg(any(target_os = "android", feature = "host-jni", feature = "calls"))]
        if let Some(bell) = &*lock(&self.bell) { bell.decline(token); }
        lock(&self.status).e2ee.end_call(token, true, crate::e2ee_connector::now_ms());
    }

    /// The person went into this call here.
    #[cfg_attr(not(any(target_os = "android", feature = "host-jni", feature = "app-bridge")), allow(dead_code))]
    pub(crate) fn took_call(&self, token: u64) {
        #[cfg(any(target_os = "android", feature = "host-jni", feature = "calls"))]
        if let Some(bell) = &*lock(&self.bell) { bell.take(token); }
        lock(&self.status).e2ee.join_call(token, crate::e2ee_connector::now_ms());
    }

    pub(crate) fn status_json(&self) -> String { lock(&self.status).to_json() }

    /// Live message sync alone does not establish either of these read capabilities.
    #[cfg(any(feature = "app-bridge", test))]
    pub(crate) fn app_status(&self) -> Result<serde_json::Value, &'static str> {
        let mut status: serde_json::Value = serde_json::from_str(&self.status_json()).map_err(|_| "internal")?;
        status["catalog_ready"] = self.reads.get().is_some().into();
        status["history_ready"] = (self.reads.get().is_some() && self.restore_ids.get().is_some()).into();
        Ok(status)
    }

    /// Waits until the status has been written since `seen`, or `timeout` passes, and returns the count
    /// to ask with next. At once when it was written meanwhile. `None` once the session has stopped.
    pub(crate) fn wait_for_news(&self, seen: u64, timeout: Duration) -> Option<u64> {
        let count = self.status.wait_past(seen, timeout, || self.stop.load(Ordering::Acquire));
        (!self.stop.load(Ordering::Acquire)).then_some(count)
    }

    pub(crate) fn saved_as(&self, request: u64) -> Option<String> { lock(&self.status).saved_as.get(&request).cloned() }

    /// Appearance-only updates do not need a history query or notification scan.
    fn sync_appearance(&self, store: &mut InboxStore, account: &str, records: &[Record],
                       threads: &[ThreadMeta], directory: &Directory, metadata_changed: bool) {
        let mut changed = {
            let mut pictures = lock(&self.pictures);
            pictures.update(records);
            !pictures.learned.is_empty() || !pictures.cleared.is_empty()
        };
        if metadata_changed {
            lock(&self.status).directory += 1;
            let mut touched: HashSet<&str> = threads.iter().map(|t| t.thread_id.as_str()).collect();
            for p in &directory.participants {
                let id = match p {
                    ParticipantChange::Add { thread_id, .. } | ParticipantChange::Remove { thread_id, .. }
                    | ParticipantChange::Clear { thread_id } | ParticipantChange::Nickname { thread_id, .. } => thread_id,
                };
                touched.insert(id);
            }
            let mut ids = touched.into_iter().map(String::from);
            loop {
                let chunk: Vec<_> = ids.by_ref().take(MAX_PICTURE_UPDATES).collect();
                if chunk.is_empty() { break; }
                let peers = store.picture_peers(account, &chunk).unwrap_or_default();
                changed |= lock(&self.pictures).replace_peers(&chunk, &peers);
            }
        }
        {
            changed |= self.learn_themes(records);
            let mut themes = lock(&self.themes);
            themes.update(records);
            changed |= !themes.pending.is_empty() || !themes.pending_emoji.is_empty();
            changed |= std::mem::take(&mut themes.ids_changed);
        }
        if changed { lock(&self.status).appearance += 1; }
        save_pictures(self, store, account);
        save_themes(self, store, account);
    }

    pub(crate) fn sending_allowed(&self) -> bool { self.allow_send.load(Ordering::Acquire) }

    pub(crate) fn set_sending_allowed(&self, allowed: bool) {
        self.allow_send.store(allowed, Ordering::Release);
        if !allowed {
            lock(&self.activity).cancel_share(true);
            self.clear_encrypted_activity();
            self.stop_uploads(&mut lock(&self.status), None, crate::e2ee_connector::NOT_CONNECTED);
        }
    }

    fn set_phase(&self, phase: Phase) { lock(&self.status).phase = phase; }
}

/// Thread metadata and plain-text messages from one batch of records.
/// Encrypted thread rows are kept as metadata; their message rows never reach
/// here because the connector drops them. Admin, unsent and textless rows are skipped.
pub(crate) fn map_records(records: &[Record]) -> (Vec<ThreadMeta>, Vec<InboxMessage>) {
    let mut threads = Vec::new();
    let mut messages = Vec::new();
    for record in records {
        match record {
            Record::Thread(thread) if thread.thread_key > 0 => threads.push(ThreadMeta {
                thread_id: thread.thread_key.to_string(),
                name: thread.name.as_deref().filter(|name| !name.is_empty()).map(|name| fitting(name, MAX_NAME_BYTES).to_owned()),
                kind: thread.thread_type.map_or(0, |kind| kind.0),
                encrypted: thread.thread_type.is_some_and(|kind| kind.is_end_to_end_encrypted()),
                last_activity_ms: thread.last_activity_ms.unwrap_or(0).max(0) as u64,
                unread_count: thread.unread_count.map(|count| count.clamp(0, i64::from(u32::MAX)) as u32),
                has_messages: false,
            }),
            // A cutover may arrive without a new thread row. Persist a
            // read-only boundary until metadata identifies the encrypted kind.
            Record::ThreadMovedToEncrypted {thread_key} if *thread_key>0 => threads.push(ThreadMeta {
                thread_id:thread_key.to_string(), name:None, kind:0, encrypted:true, last_activity_ms:0,
                unread_count:None, has_messages:false,
            }),
            Record::ThreadVerified(t) if t.thread_key>0 && t.thread_type.is_some_and(|kind|kind.is_end_to_end_encrypted()) => threads.push(ThreadMeta {
                thread_id:t.thread_key.to_string(), name:None, kind:t.thread_type.map_or(0,|kind|kind.0),
                encrypted:true, last_activity_ms:0, unread_count:None, has_messages:false,
            }),
            Record::Message(message) => {
                let Some(text) = message.text.as_deref().filter(|text| !text.is_empty()) else { continue };
                let Some(sender) = message.sender_id.filter(|sender| *sender > 0) else { continue };
                if message.is_admin_message || message.is_unsent || message.thread_key <= 0 || message.message_id.is_empty() { continue; }
                messages.push(InboxMessage {
                    id: message.message_id.clone(),
                    thread_id: message.thread_key.to_string(),
                    sender_id: sender.to_string(),
                    body: fitting(text, 64 * 1024).to_owned(),
                    timestamp_ms: message.timestamp_ms.unwrap_or(0).max(0) as u64,
                });
            }
            _ => {}
        }
    }
    // One response can carry a message more than once (insert, then upsert). The store
    // rejects repeated ids in a batch, so keep only the latest copy of each.
    let mut seen = std::collections::HashSet::new();
    let mut latest: Vec<InboxMessage> = messages.into_iter().rev().filter(|m| seen.insert(m.id.clone())).collect();
    latest.reverse();
    (threads, latest)
}

/// Group event lines ("someone added someone") from one batch. They are stored apart from
/// messages (see `inbox_events`), so nothing can notify for, count or answer one. A line without
/// text is dropped, and so is one too long to store.
pub(crate) fn map_events(records: &[Record]) -> Vec<InboxMessage> {
    let mut events: Vec<InboxMessage> = Vec::new();
    for record in records {
        let Record::Message(message) = record else { continue };
        if !message.is_admin_message || message.is_unsent || message.thread_key <= 0
            || message.message_id.is_empty() || message.message_id.len() > 512
            || message.message_id.chars().any(char::is_control) { continue; }
        let Some(text) = message.text.as_deref().filter(|text| !text.is_empty() && text.len() <= MAX_EVENT_BYTES)
            else { continue };
        // The latest copy of a repeated line wins.
        events.retain(|event| event.id != message.message_id);
        events.push(InboxMessage {
            id: message.message_id.clone(),
            thread_id: message.thread_key.to_string(),
            sender_id: message.sender_id.unwrap_or(0).max(0).to_string(),
            body: text.to_owned(),
            timestamp_ms: message.timestamp_ms.unwrap_or(0).max(0) as u64,
        });
    }
    events
}

/// A longer line than the server writes. It would not be shown.
const MAX_EVENT_BYTES: usize = 4_096;

pub(crate) fn persist_events(store: &mut InboxStore, account: &str, records: &[Record])
    -> Result<usize, (&'static str, &'static str)> {
    let events = map_events(records);
    if events.is_empty() { return Ok(0); }
    let _writer = inbox_write_lock();
    let mut changed = 0;
    for chunk in events.chunks(MAX_EVENTS) {
        changed += store.store_events(account, chunk).map_err(|e| ("events", e.code()))?;
    }
    Ok(changed)
}

/// The mentions of the plain messages in one batch. The latest copy of a repeated row wins. The
/// server's ID for "everyone" is the chat itself, so it is not kept.
fn map_mentions(records: &[Record]) -> Vec<MessageMentions> {
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for record in records.iter().rev() {
        let Record::Message(message) = record else { continue };
        if message.thread_key <= 0 || !seen.insert(message.message_id.as_str()) { continue }
        if message.mentions.is_empty() || message.is_admin_message || message.is_unsent { continue }
        found.push(MessageMentions {
            thread_id: message.thread_key.to_string(),
            message_id: message.message_id.clone(),
            spans: message.mentions.iter().map(|mention| MentionSpan {
                offset: mention.offset,
                length: mention.length,
                target: if mention.everyone { String::new() } else { mention.id.to_string() },
            }).collect(),
        });
    }
    found
}

/// Save mentions beside messages this batch already stored.
pub(crate) fn persist_mentions(store: &mut InboxStore, account: &str, records: &[Record])
    -> Result<usize, (&'static str, &'static str)> {
    save_mentions(store, account, &map_mentions(records))
}

/// Both transports save received and sent mentions here.
pub(crate) fn save_mentions(store: &mut InboxStore, account: &str, mentions: &[MessageMentions])
    -> Result<usize, (&'static str, &'static str)> {
    if mentions.is_empty() { return Ok(0); }
    let _writer = inbox_write_lock();
    let mut changed = 0;
    for chunk in mentions.chunks(MAX_MENTION_UPDATES) {
        changed += store.store_mentions(account, chunk).map_err(|e| ("mentions", e.code()))?;
    }
    Ok(changed)
}

/// Both connector threads write the same inbox file and the same checkpoint chain. One writer at a
/// time keeps every read-checkpoint-then-apply step consistent.
static INBOX_WRITE: Mutex<()> = Mutex::new(());

pub(crate) fn inbox_write_lock() -> MutexGuard<'static, ()> { lock(&INBOX_WRITE) }

/// Contact names, thread participants, folder changes and blocks from one batch of records, in
/// arrival order.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Directory { contacts: Vec<ContactName>, participants: Vec<ParticipantChange>,
    folders: Vec<(String, ThreadFolder)>, blocks: Vec<(String, bool)>, usernames: Vec<(String, Option<String>)>,
    first_names: Vec<(String, String)>,
    block_flags: Vec<(String, bool)> }

/// The folder change one record carries. A row without a folder value changes nothing.
fn folder_change(record: &Record) -> Option<(i64, ThreadFolder)> {
    let named = |name: &Option<String>| name.as_deref().filter(|name| !name.is_empty()).map(ThreadFolder::from_server);
    let (key, folder) = match record {
        Record::Thread(thread) => (thread.thread_key, named(&thread.folder)?),
        Record::ThreadVerified(thread) => (thread.thread_key, named(&thread.folder)?),
        Record::ThreadArchived { thread_key } => (*thread_key, ThreadFolder::Archived),
        Record::ThreadMovedToInbox { thread_key, .. } => (*thread_key, ThreadFolder::Inbox),
        _ => return None,
    };
    (key > 0).then_some((key, folder))
}

/// Contact and participant rows. Encrypted threads keep their participants: names are
/// not message content. A name the store would reject (too long, blank) is dropped, never
/// allowed to fail a whole batch.
pub(crate) fn map_directory(records: &[Record]) -> Directory {
    let mut directory = Directory::default();
    for record in records {
        if let Some((key, folder)) = folder_change(record) { directory.folders.push((key.to_string(), folder)); }
        match record {
            Record::Contact(contact) if contact.contact_id > 0 => {
                directory.contacts.push(ContactName {
                    contact_id: contact.contact_id.to_string(),
                    name: contact.name.clone().filter(|name| !name.trim().is_empty() && name.len() <= MAX_NAME_BYTES),
                });
                let filled = |name: &Option<String>| name.clone().filter(|name| !name.trim().is_empty());
                // A whole row without a first name says that there is none: then the name itself is used.
                let first = filled(&contact.first_name).or_else(|| filled(&contact.name)
                    .filter(|_| contact.source == ContactSource::DeleteThenInsert));
                if let Some(first) = first {
                    directory.first_names.push((contact.contact_id.to_string(), first));
                }
                // Only a full row says what the username is now; a row that merely exists says nothing.
                if contact.source == ContactSource::DeleteThenInsert {
                    directory.usernames.push((contact.contact_id.to_string(), contact.username.clone()));
                }
                if let Some(blocked) = contact.blocked {
                    directory.block_flags.push((contact.contact_id.to_string(), blocked));
                }
            }
            Record::ParticipantAdded(added) if added.thread_key > 0 && added.contact_id > 0 => {
                directory.participants.push(ParticipantChange::Add {
                    thread_id: added.thread_key.to_string(), contact_id: added.contact_id.to_string() });
                if let Some(nickname) = &added.nickname {
                    directory.participants.push(ParticipantChange::Nickname {
                        thread_id: added.thread_key.to_string(), contact_id: added.contact_id.to_string(),
                        name: (!nickname.is_empty()).then(|| nickname.clone()) });
                }
            }
            Record::ThreadUpdate(ThreadUpdate::Nickname { thread_key, contact_id, name }) => {
                directory.participants.push(ParticipantChange::Nickname {
                    thread_id: thread_key.to_string(), contact_id: contact_id.to_string(),
                    name: (!name.is_empty()).then(|| name.clone()) });
            }
            Record::ParticipantRemoved { thread_key, contact_id } if *thread_key > 0 && *contact_id > 0 => {
                directory.participants.push(ParticipantChange::Remove {
                    thread_id: thread_key.to_string(), contact_id: contact_id.to_string() });
            }
            Record::ParticipantsCleared { thread_key } if *thread_key > 0 => {
                directory.participants.push(ParticipantChange::Clear { thread_id: thread_key.to_string() });
            }
            // Only the server's own successful status says who is blocked.
            Record::UserBlockStatus(row) if row.success && row.contact_id > 0 && matches!(row.action, 0 | 1) => {
                directory.blocks.push((row.contact_id.to_string(), row.action == 1));
            }
            _ => {}
        }
    }
    directory
}

/// Keep both writers from adopting between participant chunks and the thread
/// metadata that identifies a group. Refresh the UI for changed names and read
/// counts even when this batch did not include a single message.
fn persist_metadata(store: &mut InboxStore, account: &str, directory: &Directory, threads: &[ThreadMeta])
    -> Result<usize, (&'static str, &'static str)> {
    let _writer = inbox_write_lock();
    let mut names = 0;
    for chunk in directory.contacts.chunks(MAX_DIRECTORY_UPDATES) {
        names += store.upsert_contacts(account, chunk).map_err(|e| ("contacts", e.code()))?;
    }
    for chunk in directory.first_names.chunks(MAX_DIRECTORY_UPDATES) {
        names += store.apply_first_names(account, chunk).map_err(|e| ("first names", e.code()))?;
    }
    // Nothing listed shows a username, so these do not count as a change to redraw for.
    for chunk in directory.usernames.chunks(MAX_DIRECTORY_UPDATES) {
        store.apply_usernames(account, chunk).map_err(|e| ("usernames", e.code()))?;
    }
    // Only the list of blocked people reads these.
    for chunk in directory.block_flags.chunks(MAX_DIRECTORY_UPDATES) {
        store.apply_block_flags(account, chunk).map_err(|e| ("block flags", e.code()))?;
    }
    let mut changed = 0;
    // Before the thread rows and this batch's messages, so a request is never
    // listed or notified as an inbox chat in between.
    for chunk in directory.folders.chunks(messenger_core::sqlite::inbox::MAX_CHANGES) {
        changed += store.set_thread_folders(account, chunk).map_err(|e| ("folders", e.code()))?;
    }
    for chunk in directory.blocks.chunks(messenger_core::sqlite::inbox::MAX_BLOCK_UPDATES) {
        changed += store.set_blocked(account, chunk).map_err(|e| ("blocks", e.code()))?;
    }
    for chunk in threads.chunks(1_000) {
        changed += store.upsert_threads(account, chunk).map_err(|e| ("threads", e.code()))?;
    }
    for chunk in directory.participants.chunks(MAX_DIRECTORY_UPDATES) {
        changed += store.apply_participants(account, chunk).map_err(|e| ("participants", e.code()))?;
    }
    if changed > 0 && (!directory.participants.is_empty() || threads.iter().any(|t| t.encrypted)) {
        changed += store.adopt_orphan_messages(account).map_err(|e| ("adopt", e.code()))?;
    }
    Ok(names + changed)
}

/// Writes one decoded batch. Each message chunk gets a fresh, never-reused checkpoint.
/// Errors name the failed step and the store's content-free error code.
pub(crate) fn persist(store: &mut InboxStore, account: &str, threads: &[ThreadMeta], messages: &[InboxMessage],
    sequence: &mut u64) -> Result<usize, (&'static str, &'static str)> {
    persist_labelled(store, account, threads, messages, sequence, "web")
}

/// Like [`persist`], with the checkpoint label of the writer. Each thread has its own label, so
/// two writers never mint the same checkpoint even in the same millisecond.
pub(crate) fn persist_labelled(store: &mut InboxStore, account: &str, threads: &[ThreadMeta], messages: &[InboxMessage],
    sequence: &mut u64, label: &str) -> Result<usize, (&'static str, &'static str)> {
    persist_expiring(store, account, threads, messages, (&[], 0), sequence, label)
}

/// [`persist_labelled`], saving each message's disappearing deadline with it. `expiry` is the
/// timers and the time of arrival.
pub(crate) fn persist_expiring(store: &mut InboxStore, account: &str, threads: &[ThreadMeta], messages: &[InboxMessage],
    expiry: (&[MessageTimer], u64), sequence: &mut u64, label: &str) -> Result<usize, (&'static str, &'static str)> {
    let _writer = inbox_write_lock();
    for chunk in threads.chunks(1_000) { store.upsert_threads(account, chunk).map_err(|e| ("threads", e.code()))?; }
    let mut inserted = 0;
    let mut save = |chunk: &[InboxMessage]| {
        let expected = store.checkpoint().map_err(|e| ("checkpoint", e.code()))?;
        *sequence += 1;
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let batch = InboxBatch { account: account.to_owned(), expected_checkpoint: expected,
            next_checkpoint: format!("{label}:{stamp}:{sequence}"), messages: chunk.to_vec() };
        store.apply_batch_expiring(&batch, expiry.0, expiry.1).map(|saved| saved.inserted).map_err(|e| ("messages", e.code()))
    };
    for chunk in messages.chunks(MAX_BATCH_MESSAGES) {
        match save(chunk) {
            Ok(count) => inserted += count,
            // One that cannot be saved, or too much text at once: each by itself, without the ones at fault.
            Err((_, code)) if unsavable(code) => for message in chunk {
                match save(std::slice::from_ref(message)) {
                    Ok(count) => inserted += count,
                    Err((_, code)) if unsavable(code) => {}
                    Err(error) => return Err(error),
                }
            },
            Err(error) => return Err(error),
        }
    }
    Ok(inserted)
}

/// Whether the fault is in what is to be saved, which trying again does not change.
pub(crate) fn unsavable(code: &str) -> bool { matches!(code, "input_invalid" | "message_conflict") }

/// `text`, cut to what the inbox takes. Something too long is shown in part rather than not at all.
fn fitting(text: &str, most: usize) -> &str {
    if text.len() <= most { return text; }
    let end = (0..=most).rev().find(|at| text.is_char_boundary(*at)).unwrap_or(0);
    &text[..end]
}

pub(crate) fn save_links(store: &mut InboxStore, account: &str, links: &[ReplyLink]) -> Result<usize, (&'static str, &'static str)> {
    if links.is_empty() { return Ok(0); }
    let _writer = inbox_write_lock();
    let mut count = 0;
    for chunk in links.chunks(messenger_core::sqlite::inbox::MAX_CHANGES) {
        count += store.link_replies(account,chunk).map_err(|e|("replies",e.code()))?;
    }
    Ok(count)
}

fn connector_code(error: &ConnectorError) -> (&'static str, bool) {
    match error {
        ConnectorError::LoggedOut => ("logged_out", true),
        ConnectorError::Checkpoint(_) => ("checkpoint", true),
        ConnectorError::AccountMismatch => ("account_mismatch", true),
        ConnectorError::InvalidSession => ("invalid_session", true),
        ConnectorError::Http(_) => ("http", false),
        ConnectorError::TooManyRedirects | ConnectorError::Unexpected(_) => ("unexpected_page", false),
        ConnectorError::Bootstrap(_) | ConnectorError::MissingBootstrapValue(_) => ("bootstrap_parse", false),
        ConnectorError::Connect(_) | ConnectorError::Transport(_) => ("connect", false),
        ConnectorError::Request(_) | ConnectorError::Gateway(_) => ("gateway", false),
        ConnectorError::Clock => ("clock", false),
        ConnectorError::NotConnected => ("not_connected", false),
    }
}

fn run(cookies: WebSessionCookies, inbox: PathBuf, e2ee: Option<(Zeroizing<Vec<u8>>, WebSessionCookies)>, shared: Arc<Shared>) {
    let account = cookies.c_user().to_owned();
    // Declared first, so that its last write comes after the connection has closed.
    #[cfg(feature = "shape-recorder")]
    let _shape = shape_file::start(&inbox);
    let fail = |code, permanent| lock(&shared.status).fail(code, permanent);
    shared.set_phase(Phase::Bootstrapping);
    let Ok(http) = ReqwestHttp::new() else { return fail("http", false) };
    // The app's cache folder, beside the one the inbox is in.
    if let Some(app) = inbox.parent().and_then(|kept| kept.parent()) { messenger_e2ee::media::keep_in(&app.join("cache").join("pictures")); }
    // What is saved here can be read before the connection is up, and without one.
    let _ = shared.inbox.set((inbox.clone(), account.clone()));
    let sealed = e2ee.as_ref().and_then(|(key, _)| crate::e2ee_store::EncryptedFileStore::new(inbox.parent()?, &account, key).ok());
    let media_index = sealed.as_ref().map(|store| store.plain_links());
    attachments::restore(&shared, media_index.as_ref());
    shared.open_files(sealed);
    let bootstrap = match fetch_bootstrap(&http, &cookies, WebHost::Facebook) {
        Ok(bootstrap) => bootstrap,
        Err(error) => { let (code, permanent) = connector_code(&error); return fail(code, permanent); }
    };
    if shared.stop.load(Ordering::Acquire) { return shared.set_phase(Phase::Stopped); }
    shared.set_phase(Phase::Connecting);
    let mut connector = Connector::new(&cookies, &bootstrap);
    let uploads = messenger_protocol::web_session::upload::PlainUploads::new(bootstrap.host, &cookies, &bootstrap.page).ok();
    // All of them ask the same host, so they share its connections, the one that brought the page among them.
    let (lists, stories, files) = (http.clone(), http.clone(), http.clone());
    let mut outbox = plain::Outbox::new(uploads, http);
    if let Ok(asking) = messenger_protocol::web_session::file_address::FileAddress::new(bootstrap.host, &cookies) {
        shared.renewals.open(Box::new(move |page| {
            let answer = messenger_protocol::connector::Http::get(&files, &asking.url(page)?, asking.headers()).ok()?;
            answer.header("location").filter(|_| matches!(answer.status, 301 | 302)).map(str::to_owned)
        }));
    }
    if let Ok(session) = GraphqlSession::new(bootstrap.host, &cookies, &bootstrap.page) {
        let _ = shared.reads.set(catalog::Reads::new(session, Box::new(move |request| {
            lists.post_graphql(request, messenger_protocol::web_session::catalog::MAX_ANSWER_BYTES).ok()
        })));
    }
    if let Ok(uploads) = messenger_protocol::web_session::upload::PlainUploads::new(bootstrap.host, &cookies, &bootstrap.page) {
        let own = account.clone();
        let _ = shared.story_photos.set(Box::new(move |jpeg| uploads.story_photo(&stories, &own, jpeg).ok()));
    }
    if let Some(session) = bootstrap.page.messenger_web_init().and_then(|init| init.session_id()) {
        let _ = shared.restore_ids.set(restore::Ids { session: Zeroizing::new(session.to_owned()),
            app: bootstrap.page.current_user().app_id().to_owned() });
    }
    // The encrypted client reuses the page and the cookies. Its files sit beside the inbox.
    if let (Some((key, e2ee_cookies)), Some(directory), false) = (e2ee, inbox.parent(), shared.e2ee.stop.load(Ordering::Acquire)) {
        e2ee_connector::spawn(E2eeStart { account: account.clone(), cookies: e2ee_cookies, page: bootstrap.page, key,
            directory: directory.to_path_buf(), inbox: inbox.clone() }, Arc::clone(&shared));
    }
    let mut transport = match connector.connect_request().and_then(|request|
        TungsteniteTransport::connect(&request).map_err(ConnectorError::Transport)) {
        Ok(transport) => transport,
        Err(error) => { let (code, permanent) = connector_code(&error); return fail(code, permanent); }
    };
    transport.wake_with(shared.waker.clone());
    connector.connect(transport);
    if let Err(error) = connector.request_initial_sync() {
        let (code, permanent) = connector_code(&error); connector.disconnect(); return fail(code, permanent);
    }
    let opened = { let _writer = inbox_write_lock(); InboxStore::open(&inbox, &account) };
    let Ok(mut store) = opened else { connector.disconnect(); return fail("storage", false) };
    // An optional scan accelerator must never prevent receiving new messages.
    {
        let _writer = inbox_write_lock();
        if store.prepare_stickers(&account).is_err() {
            lock(&shared.status).note_error("storage: sticker index unavailable");
        }
        if store.prepare_notifications(&account).is_err() {
            lock(&shared.status).note_error("storage: notification index unavailable");
        }
    }
    let mut media_pages = attachments::Incoming::default();
    shared.set_phase(Phase::Syncing);
    if let Ok(stored) = store.stored_pictures(&account) { lock(&shared.pictures).load(stored); }
    if let Ok(stored) = store.stored_themes(&account) { lock(&shared.themes).load(stored); }
    if let Ok(stored) = store.stored_quick_emoji(&account) {
        let mut themes = lock(&shared.themes);
        for (id,value) in stored {
            if let Some(key)=plain::key(&id) { themes.emoji.insert(key,value); }
        }
    }
    // A reconnect can start displaying saved messages before these maps load.
    lock(&shared.status).appearance += 1;
    // A thread can appear in several batches; status counts distinct threads.
    let mut seen_threads: HashMap<String, bool> = HashMap::new();
    let mut sequence = 0u64;
    let mut sequence_started = false;
    while !shared.stop.load(Ordering::Acquire) {
        save_pictures(&shared, &mut store, &account);
        save_themes(&shared, &mut store, &account);
        // Apply the prefetched page before trusting thread metadata from a previous session.
        if sequence_started {
            outbox.drain(&mut connector,&store,&account,&shared);
            shared.drain_people(&mut connector);
            shared.drain_history(&mut connector,&mut store,&account);
            shared.drain_message_search(&mut connector,&store);
            shared.drain_shared_media(&mut connector,&mut store,&account);
            shared.drain_lost_links(&mut connector,&store);
            shared.drain_manage(&mut connector,&store,&account,outbox.uploader());
            shared.drain_polls(&mut connector,&store,&account);
            shared.drain_join(&mut connector,&store,&account);
            shared.drain_chat_pins(&mut connector,Instant::now());
            shared.drain_activity(&mut store,&account,&mut connector);
            // Last, so that everything being sent has left first.
            shared.drain_presence(&mut connector,&store,&account,Instant::now());
            shared.drain_full_contacts(&mut connector,&store,&account,Instant::now());
        }
        // The first poll also returns the prefetched inbox without its SyncStart markers.
        let initial = !sequence_started;
        sequence_started = true;
        for event in connector.poll(Instant::now(), POLL_BUDGET) {
            match event {
                ConnectorEvent::Records { mut records, .. } => {
                    removals::retain_final(&mut records);
                    let gaps = history::new_heads(&store, &account, &records, initial);
                    let (threads, messages) = map_records(&records);
                    outbox.name_sends(&shared, &records);
                    let save = media_pages.apply_page(&shared, &mut store, &account, &records,
                        &threads, messages, &mut sequence)
                        // After the thread rows, and before this page's removals.
                        .and_then(|(inserted, changes)|
                            Ok((inserted, changes + persist_events(&mut store, &account, &records)?
                                + polls::persist(&mut store, &account, &records)?)))
                        // A mention only decorates a saved message, so a failure never ends the sync.
                        .map(|(inserted, changes)| {
                            let mentioned = persist_mentions(&mut store, &account, &records).unwrap_or_else(|_| {
                                lock(&shared.status).note_error("storage: mentions unavailable");
                                0
                            });
                            (inserted, changes + mentioned)
                        });
                    match save {
                        Ok((inserted, changes)) => {
                            attachments::save(&shared,media_index.as_ref());
                            // Mutes only quiet notifications, so a failure never ends the sync.
                            if manage::apply_mutes(&mut store,&account,&records).is_err() {
                                lock(&shared.status).note_error("storage: chat mutes unavailable");
                            }
                            // Pins only decorate saved messages, so the same.
                            let pinned = manage::apply_pins(&mut store,&account,&records).unwrap_or_else(|_| {
                                lock(&shared.status).note_error("storage: pinned messages unavailable");
                                0
                            });
                            // Roles only offer choices the server checks itself, so the same.
                            let ranked = manage::apply_admins(&mut store,&account,&records).unwrap_or_else(|_| {
                                lock(&shared.status).note_error("storage: group admins unavailable");
                                0
                            });
                            // The invite link, approval and timer only decorate the details.
                            let described = manage::apply_facts(&mut store,&account,&records).unwrap_or_else(|_| {
                                lock(&shared.status).note_error("storage: chat details unavailable");
                                0
                            });
                            let lifted = pinned_chats::apply(&mut store,&account,&records,pinned_chats::now_ms());
                            shared.observe_presence(&store,&account,&records,pinned_chats::now_ms());
                            shared.observe_manage(&store,&account,&records);
                            shared.note_membership(&records);
                            shared.observe_polls(&store,&account,&records);
                            shared.observe_join(&store,&account,&records);
                            outbox.observe_modifications(&shared,&store,&account,&records);
                            outbox.observe_removals(&shared,&store,&records);
                            shared.plain_activity(&mut store,&account,&records);
                            shared.observe_history(&mut store,&account,&records);
                            shared.catch_up(&gaps, Instant::now());
                            shared.observe_message_search(&mut store,&account,&records);
                            shared.observe_lost_links(&records);
                            shared.observe_shared_media(&mut store,&account,&records);
                            for thread in &threads { seen_threads.insert(thread.thread_id.clone(), thread.encrypted); }
                            for record in &records {
                                if let Record::ThreadDeleted {thread_key} = record {
                                    let key = thread_key.to_string();
                                    if store.thread_meta(&key).is_ok_and(|meta|meta.is_none()) { seen_threads.remove(&key); }
                                }
                            }
                            let mut status = lock(&shared.status);
                            status.threads = seen_threads.len() as u64;
                            status.encrypted_threads = seen_threads.values().filter(|encrypted| **encrypted).count() as u64;
                            status.messages += inserted as u64;
                            status.changes += (changes + pinned + ranked + described + lifted) as u64;
                        }
                        Err((step, code)) => {
                            connector.disconnect();
                            let mut status = lock(&shared.status);
                            status.error_details.push(format!("storage: {step} {code}"));
                            return status.fail("storage", false);
                        }
                    }
                }
                ConnectorEvent::Synced { database, .. } => {
                    let mut status = lock(&shared.status);
                    status.databases_synced += 1;
                    status.synced_databases.push(database);
                    if status.databases_synced >= SYNC_DATABASES && status.phase == Phase::Syncing { status.phase = Phase::Live; }
                }
                ConnectorEvent::SendConfirmed { otid, .. } => outbox.message_result(&shared,otid,SendState::Confirmed),
                ConnectorEvent::SendFailed { otid, rejected, .. } => outbox.message_result(&shared,otid,
                    SendState::Failed(if rejected { "rejected" } else { "unconfirmed" })),
                ConnectorEvent::ModificationFailed {task_id,rejected} => outbox.modification_failed(&shared,task_id,rejected),
                ConnectorEvent::ReactionResult { task_id,outcome } => outbox.reaction_result(&shared,&mut store,&account,task_id,outcome),
                ConnectorEvent::RemovalResult { task_id, outcome } => {
                    if let Err((step, code)) = outbox.removal_result(&shared,&mut store,&account,&mut media_pages,
                        &mut sequence,task_id,outcome,Instant::now()) {
                        connector.disconnect();
                        let mut status = lock(&shared.status);
                        status.error_details.push(format!("storage: {step} {code}"));
                        return status.fail("storage", false);
                    }
                    attachments::save(&shared,media_index.as_ref());
                    shared.recheck_message_search(&mut store,&account);
                    shared.recheck_shared_media(&mut store,&account);
                }
                ConnectorEvent::Error { detail } => lock(&shared.status).note_error(&detail),
                ConnectorEvent::Draining => {}
                ConnectorEvent::PresenceAnswered { task_id, answered } => shared.presence_answered(task_id,answered),
                ConnectorEvent::PeopleFound { task_id, people } => shared.people_found(task_id,people,&store,&account),
                ConnectorEvent::HistoryAnswered { task_id, accepted } => {
                    shared.history_answered(task_id,accepted);
                    shared.shared_media_answered(task_id,accepted);
                    shared.lost_links_answered(task_id,accepted);
                }
                ConnectorEvent::MessagesFound { task_id, page } => shared.messages_found(task_id,page,&mut store,&account),
                ConnectorEvent::ChatRequest { task_id, outcome, followups } => shared.chat_answered(task_id,outcome,&followups),
                ConnectorEvent::ManageResult { task_id, outcome, created } => {
                    shared.poll_answered(task_id,outcome,Instant::now());
                    shared.join_answered(task_id,outcome,created,&store,&account,Instant::now());
                    shared.chat_pin_answered(&mut store,&account,task_id,outcome);
                    if let Err((step, code)) = shared.settle_manage(&mut store,&account,task_id,outcome,created,Instant::now()) {
                        connector.disconnect();
                        let mut status = lock(&shared.status);
                        status.error_details.push(format!("storage: {step} {code}"));
                        return status.fail("storage", false);
                    }
                }
                ConnectorEvent::Disconnected { permanent } => {
                    lock(&shared.status).disconnected(permanent);
                    return;
                }
            }
        }
    }
    connector.disconnect();
    shared.set_phase(Phase::Stopped);
}

static SESSIONS: OnceLock<Mutex<HashMap<u64, Arc<Shared>>>> = OnceLock::new();
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

fn sessions() -> MutexGuard<'static, HashMap<u64, Arc<Shared>>> { lock(SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))) }

/// Exact also where numbers are floating point, as in JSON.
fn first_request(handle: u64) -> u64 { (handle & 0xf_ffff) << 32 | 1 }

/// Starts the single background session. Any earlier session is stopped first.
/// Returns 0 when the stored record is not a valid web session.
/// `e2ee_key` is the 32-byte data key for the encrypted chat state; without it that client stays off.
pub(crate) fn start(record: &[u8], inbox: PathBuf, allow_send: bool, e2ee_key: Option<&[u8]>) -> u64 {
    let Ok(cookies) = WebSessionCookies::from_android_record(record) else { return 0 };
    let shared = Arc::new(Shared::new(allow_send));
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    // No request of one session has the number of another's, so late news never settles the wrong one.
    shared.next_request.store(first_request(handle), Ordering::Relaxed);
    {
        let mut all = sessions();
        for (_, old) in all.drain() {
            old.stop.store(true, Ordering::Release);
            old.hush();
            old.stop_uploads(&mut lock(&old.status), None, crate::e2ee_connector::NOT_CONNECTED);
            old.status.ring();
        }
        all.insert(handle, Arc::clone(&shared));
    }
    // A first login has a list to show, empty until the chats arrive. The session reports a store that fails.
    if !inbox.exists() {
        let _writer = inbox_write_lock();
        let _ = InboxStore::open(&inbox, cookies.c_user());
    }
    let worker = Arc::clone(&shared);
    // The cookie type is deliberately not Clone; the encrypted client parses its own copy.
    let key = e2ee_key.and_then(|key| Some((Zeroizing::new(key.to_vec()), WebSessionCookies::from_android_record(record).ok()?)));
    if std::thread::Builder::new().name("web-session".into()).spawn(move || { run(cookies, inbox, key, Arc::clone(&worker)); worker.finish_plain(); worker.finish_people(); worker.finish_history(); worker.finish_message_search(); worker.finish_shared_media(); worker.finish_lost_links(); worker.finish_manage(); worker.finish_polls(); worker.finish_join(); }).is_err() {
        lock(&shared.status).fail("thread", false);
    }
    handle
}

thread_local! {
    /// The ID for the next send this thread queues; see [`name_next_send`].
    static SEND_ID: std::cell::Cell<Option<i64>> = const { std::cell::Cell::new(None) };
}

/// A fresh ID for a message that may have to be sent more than once.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn new_send_id() -> Option<i64> {
    static IDS: Mutex<Option<messenger_protocol::gateway::ids::TimeIdGenerator>> = Mutex::new(None);
    lock(&IDS).get_or_insert_default().next_now().ok()
}

/// The next message queued from this thread goes out with this ID. None forgets one that was not used.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn name_next_send(id: Option<i64>) { SEND_ID.set(id.filter(|id| *id > 0)); }

pub(crate) fn take_send_id() -> Option<i64> { SEND_ID.take() }

pub(crate) fn session(handle: u64) -> Option<Arc<Shared>> { sessions().get(&handle).cloned() }

pub(crate) fn stop(handle: u64) {
    if let Some(shared) = sessions().remove(&handle) {
        shared.stop.store(true, Ordering::Release);
        shared.hush();
        shared.stop_uploads(&mut lock(&shared.status), None, crate::e2ee_connector::NOT_CONNECTED);
        shared.status.ring();
        shared.waker.wake();
        shared.e2ee.waker.wake();
    }
}

/// The exact newest message of a chat is on screen: saves it as read here. Touches no network.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", feature = "app-bridge", test)), allow(dead_code))]
pub(crate) fn view_locally(inbox: &std::path::Path, account: &str, thread: &str, id: &str) -> bool {
    let _writer = inbox_write_lock();
    InboxStore::open_existing(inbox, account)
        .and_then(|mut store| store.view_head(account, thread, id))
        .is_ok_and(|head| head.is_some_and(|view| view.changed))
}

/// Which send path a thread can use: nothing (read-only), a plain LightSpeed text, or the encrypted client.
/// The last four name what forbids sending, so the composer can say why.
pub(crate) const SEND_READ_ONLY: i32 = 0;
pub(crate) const SEND_PLAIN: i32 = 1;
pub(crate) const SEND_ENCRYPTED: i32 = 2;
pub(crate) const SEND_HELD_REQUEST: i32 = 3;
pub(crate) const SEND_HELD_SPAM: i32 = 4;
pub(crate) const SEND_HELD_HIDDEN: i32 = 5;
pub(crate) const SEND_BLOCKED: i32 = 6;

/// Classifies a saved thread. Plain threads (one-to-one or group) qualify when their id is a
/// LightSpeed thread key; encrypted ones, with one person or a group the account is in, use the
/// encrypted client. Unknown threads and anything unreadable are read-only, and a thread in
/// requests, spam or a hidden folder is held whatever its kind. A one-to-one with a blocked
/// person cannot be written in; requests and spam say so first, since they offer the choices.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn send_kind(inbox: &std::path::Path, account: &str, thread_id: &str) -> i32 {
    use messenger_core::sqlite::inbox::{InboxReader, ThreadPeer};
    thread_local! {
        static READER: std::cell::RefCell<InboxReader> = std::cell::RefCell::new(InboxReader::default());
    }
    let Ok(route) = READER.with(|reader| reader.borrow_mut().thread_route(inbox, account, thread_id))
        else { return SEND_READ_ONLY };
    match route.held {
        Some(ThreadFolder::Requests) => return SEND_HELD_REQUEST,
        Some(ThreadFolder::Spam) => return SEND_HELD_SPAM,
        _ => {}
    }
    if route.blocked { return SEND_BLOCKED; }
    if route.held.is_some() { return SEND_HELD_HIDDEN; }
    if matches!(route.peer, ThreadPeer::Peer(_) | ThreadPeer::Itself | ThreadPeer::Group) { SEND_ENCRYPTED }
    else if plain::key(thread_id).is_some() && plain::plain_route(route) { SEND_PLAIN }
    else { SEND_READ_ONLY }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use jni::{JNIEnv, objects::{JByteArray, JClass, JIntArray, JObject, JObjectArray, JString}, sys::{jboolean, jdouble, jint, jlong, jobjectArray, jstring, JNI_FALSE}};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use zeroize::Zeroizing;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_mediaNative(
        env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jbyteArray {
        media_bytes(env, handle, thread, id, false, None)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_stickerNative(
        env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jbyteArray {
        media_bytes(env, handle, thread, id, true, None)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_mediaPartNative(
        env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>, token: jlong,
    ) -> jni::sys::jbyteArray {
        media_bytes(env, handle, thread, id, false, Some(token))
    }

    fn media_bytes(
        mut env: JNIEnv<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>, sticker: bool, token: Option<i64>,
    ) -> jni::sys::jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env,&thread).ok()?;
            let bytes = if id.is_null() {
                if sticker || token.is_some() { return None; }
                let url = super::lock(&shared.pictures).named(&thread)?.clone();
                match messenger_e2ee::media::avatar_fetch(&url) {
                    messenger_e2ee::media::Fetched::Image(bytes) => {
                        if super::lock(&shared.pictures).named(&thread) != Some(&url) { return None; }
                        Zeroizing::new(bytes)
                    }
                    messenger_e2ee::media::Fetched::Expired => {
                        super::lock(&shared.pictures).expire(&url);
                        super::lock(&shared.status).appearance += 1;
                        return None;
                    }
                    messenger_e2ee::media::Fetched::Failed => return None,
                }
            } else {
                let id = crate::inbox_jni::identifier(&mut env,&id).ok()?;
                let (kind,encrypted) = shared.attachment_kind(&thread,&id)?;
                if sticker && kind != messenger_core::sqlite::inbox::MessageKind::Sticker { return None; }
                let bytes = if encrypted {
                    if token.is_some_and(|selected| selected != 0) { return None; }
                    shared.download(thread.clone(), id.clone())?
                } else {
                    shared.plain_bytes(&thread, &id, kind, token, messenger_e2ee::media::plain_attachment)?
                };
                if shared.attachment_kind(&thread,&id)? != (kind, encrypted) { return None; }
                bytes
            };
            super::session(handle as u64)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_avatarVersionNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let key = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            Some(super::lock(&shared.pictures).version(&key))
        })).ok().flatten().unwrap_or(0)
    }

    /// Only a stored encrypted video can opt into silent looping playback.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_gifNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env,&thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env,&id).ok()?;
            use messenger_core::sqlite::inbox::MessageKind;
            // A GIF saved before its kind was kept is stored as a video.
            if !matches!(shared.attachment_kind(&thread, &id)?, (MessageKind::Video | MessageKind::Gif, true)) {
                return None;
            }
            Some(shared.gif_playback(&id))
        })).ok().flatten().unwrap_or(false) as jboolean
    }

    /// The length and shape of a received encrypted voice note or audio file, or null. No network request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_voiceNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            use messenger_core::sqlite::inbox::MessageKind;
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            if !matches!(shared.attachment_kind(&thread, &id)?, (MessageKind::Voice | MessageKind::Audio, true)) {
                return None;
            }
            let bytes = shared.voice_shape(&id)?;
            super::session(handle as u64)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    /// The embedded preview of a received encrypted attachment. No network request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_thumbnailNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            if thread.is_null() || id.is_null() { return None; }
            let thread=crate::inbox_jni::identifier(&mut env,&thread).ok()?;
            let id=crate::inbox_jni::identifier(&mut env,&id).ok()?;
            if !shared.attachment_kind(&thread,&id)?.1 {return None;}
            let bytes = shared.thumbnail(&id)?;
            super::session(handle as u64)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// The stated size of a received encrypted attachment, or 0 when unknown. No network request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeGallery_sizeNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            if !shared.attachment_kind(&thread, &id)?.1 { return None; }
            shared.media_size(&id)
        })).ok().flatten().unwrap_or(0) as jlong
    }

    /// The still a received encrypted video points at, fetched from Meta's media host, or null.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeGallery_posterNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jni::sys::jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            use messenger_core::sqlite::inbox::MessageKind;
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            if !matches!(shared.attachment_kind(&thread, &id)?, (MessageKind::Video | MessageKind::Gif, true)) {
                return None;
            }
            let bytes = shared.poster(thread, id)?;
            super::session(handle as u64)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// The stated length in seconds of a received video, or 0 when unknown. No network request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeGallery_secondsNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) -> jint {
        catch_unwind(AssertUnwindSafe(|| {
            use messenger_core::sqlite::inbox::MessageKind;
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            let id = crate::inbox_jni::identifier(&mut env, &id).ok()?;
            match shared.attachment_kind(&thread, &id)? {
                (MessageKind::Video, true) => shared.video_seconds(&id),
                (MessageKind::Video, false) => super::lock(&shared.pictures).attachments.video_seconds(&thread, &id),
                _ => None,
            }
        })).ok().flatten().unwrap_or(0) as jint
    }

    /// An in-memory hint for the already checked sticker list. A send still
    /// validates this catalog ID and its exact source against current history.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_knownStickerNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle:jlong, source:JString<'_>, id:JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared=super::session(handle as u64)?;
            let source=crate::inbox_jni::identifier(&mut env,&source).ok()?;
            let id=crate::inbox_jni::identifier(&mut env,&id).ok()?;
            super::lock(&shared.pictures).attachments.get(&source,&id)?.sticker
        })).ok().flatten().unwrap_or(0)
    }

    /// Off-main-thread eligibility check. Return the ID to pin the sticker through confirmation.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_catalogStickerNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle:jlong, source:JString<'_>, id:JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared=super::session(handle as u64)?;
            let source=crate::inbox_jni::identifier(&mut env,&source).ok()?;
            let id=crate::inbox_jni::identifier(&mut env,&id).ok()?;
            shared.sticker(&source,&id)
        })).ok().flatten().unwrap_or(0) as jlong
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendStickerNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle:jlong, thread:JString<'_>, source:JString<'_>, id:JString<'_>, expected:jlong,
        reply: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared=super::session(handle as u64)?;
            let thread=crate::inbox_jni::identifier(&mut env,&thread).ok()?;
            let source=crate::inbox_jni::identifier(&mut env,&source).ok()?;
            let id=crate::inbox_jni::identifier(&mut env,&id).ok()?;
            let reply = if reply.is_null() { None } else { Some(crate::inbox_jni::identifier(&mut env,&reply).ok()?) };
            shared.queue_sticker(&thread,&source,&id,expected,reply)
        })).ok().flatten().unwrap_or(0) as jlong
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendMediaNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, route: jint, thread: JString<'_>, name: JString<'_>,
        mime: JString<'_>, bytes: JByteArray<'_>, sticker: jboolean, gif: jboolean, voice_note: jboolean,
        width: jint, height: jint, thumbnail: JByteArray<'_>, caption: JString<'_>, view_once: jboolean,
        forwarded: jboolean, reply: JString<'_>, set: JString<'_>,
    ) -> jlong {
        use messenger_e2ee::media::{kind_for, mp4_seconds, Upload, MAX_BYTES};
        use messenger_protocol::e2ee_message::MediaKind;
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            if !shared.sending_allowed() || !(1..=MAX_BYTES).contains(&(env.get_array_length(&bytes).ok()? as usize)) {return None;}
            let thread = crate::inbox_jni::identifier(&mut env,&thread).ok()?;
            let name = crate::inbox_jni::identifier(&mut env,&name).ok()?;
            let mime = crate::inbox_jni::read_text(&mut env,&mime,128).ok()?;
            let caption = crate::inbox_jni::read_text(&mut env, &caption, super::MAX_TEXT_BYTES as i32).ok()?;
            if !caption.is_empty() && (caption.len() > super::MAX_TEXT_BYTES || caption.trim().is_empty()
                || sticker != JNI_FALSE || voice_note != JNI_FALSE
                || !matches!(mime.as_str(), "image/jpeg" | "image/webp" | "image/png" | "image/gif" | "video/mp4")) {
                return None;
            }
            let reply = if reply.is_null() { None } else { Some(crate::inbox_jni::identifier(&mut env,&reply).ok()?) };
            if name.len()>512 || mime.len()>128 || name.chars().any(char::is_control) || !mime.is_ascii() {return None;}
            if route == super::SEND_PLAIN {
                // Never sent as an ordinary attachment in its place.
                if view_once!=JNI_FALSE { return None; }
                if gif!=JNI_FALSE || (sticker!=JNI_FALSE && mime!="image/webp") { return None; }
                let file = super::plain::File {name, mime, caption, voice_note:voice_note!=JNI_FALSE,
                    bytes: Zeroizing::new(env.convert_byte_array(&bytes).ok()?), large: None};
                let set = crate::inbox_jni::photo_set(&mut env, &set)?;
                return shared.queue_plain_part(&thread,file,reply,set).map(|v| v as jlong);
            }
            if route != super::SEND_ENCRYPTED { return None; }
            let set = crate::inbox_jni::photo_set(&mut env, &set)?;
            let kind = kind_for(&mime, sticker!=JNI_FALSE, gif!=JNI_FALSE, voice_note!=JNI_FALSE)?;
            if !(0..=32768).contains(&width) || !(0..=32768).contains(&height) || env.get_array_length(&thumbnail).ok()? > 32768 {return None;}
            let bytes = Zeroizing::new(env.convert_byte_array(&bytes).ok()?);
            let seconds = if kind == MediaKind::Video {
                mp4_seconds(bytes.len() as u64, |at, buffer| {
                    bytes.get(at as usize..at as usize + buffer.len()).map(|part| buffer.copy_from_slice(part)).is_some()
                })
            } else { 0 };
            let file = Upload {kind, name, mime, width:width as u32, height:height as u32,
                thumbnail: Zeroizing::new(env.convert_byte_array(&thumbnail).ok()?), bytes, seconds,
                gif: gif!=JNI_FALSE, voice_note: voice_note!=JNI_FALSE, view_once: view_once!=JNI_FALSE, set};
            match reply {
                Some(reply) => shared.enqueue_reply(&thread, &caption, file, reply),
                None => shared.enqueue(&thread, &caption, Some(file), forwarded!=JNI_FALSE),
            }.map(|v| v as jlong)
        })).ok().flatten().unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_startNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, record: JByteArray<'_>, inbox: JString<'_>, allow_send: jboolean,
        e2ee_key: JByteArray<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Ok(bytes) = env.convert_byte_array(&record).map(Zeroizing::new) else { return 0 };
            let Ok(path) = env.get_string(&inbox).map(String::from) else { return 0 };
            // A null key leaves the encrypted client off.
            let key = if e2ee_key.is_null() { None } else { env.convert_byte_array(&e2ee_key).map(Zeroizing::new).ok() };
            let handle = super::start(&bytes, path.into(), allow_send != JNI_FALSE, key.as_deref().map(|key| key.as_slice()));
            // Not in tests of the host, which stay off the network.
            #[cfg(target_os = "android")]
            if let Some(shared) = super::session(handle) { hear_groups(&shared, &bytes); }
            handle as jlong
        })).unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_statusNative(
        env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jstring {
        let json = catch_unwind(|| super::session(handle as u64).map(|shared| shared.status_json()))
            .ok().flatten().unwrap_or_else(|| "{\"phase\":\"absent\"}".to_owned());
        env.new_string(json).map(|value| value.into_raw()).unwrap_or(std::ptr::null_mut())
    }

    /// Blocks until the session's status was written after `seen`; see `Shared::wait_for_news`. -1 once it has stopped.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_awaitNewsNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, seen: jlong, timeout_ms: jlong,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let timeout = std::time::Duration::from_millis(timeout_ms.clamp(0, 60_000) as u64);
            i64::try_from(shared.wait_for_news(seen as u64, timeout)?).ok()
        })).ok().flatten().unwrap_or(-1)
    }

    /// The inbox ID of the message a send is saved as, or null while it has none. Cheap, a lookup in memory.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_savedAsNative(
        env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, request: jlong,
    ) -> jstring {
        catch_unwind(AssertUnwindSafe(|| {
            let id = super::session(handle as u64)?.saved_as(u64::try_from(request).ok()?)?;
            Some(env.new_string(id).ok()?.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_quickEmojiNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>,
    ) -> jstring {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let key = super::plain::key(&crate::inbox_jni::identifier(&mut env,&thread).ok()?)?;
            let value = super::lock(&shared.themes).emoji.get(&key)?.clone();
            Some(env.new_string(value).ok()?.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// The color participants chose for this chat, as an opaque ARGB `int`, or 0 for none. Read only.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_themeNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>,
    ) -> jint {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let key: i64 = env.get_string(&thread).ok().map(String::from)?.parse().ok()?;
            Some(super::lock(&shared.themes).bubble(key))
        })).ok().flatten().unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendTextNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_key: jlong, text: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(text) = crate::inbox_jni::read_text(&mut env,&text,super::MAX_TEXT_BYTES as i32) else { return 0 };
            shared.queue_text(thread_key, &text).map_or(0, |request| request as jlong)
        })).unwrap_or(0)
    }

    /// A fresh ID for a message that may have to be sent more than once, or 0.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_newSendIdNative(
        _env: JNIEnv<'_>, _class: JClass<'_>,
    ) -> jlong {
        catch_unwind(|| super::new_send_id().unwrap_or(0)).unwrap_or(0)
    }

    /// The next send queued from this thread goes out with this ID; 0 forgets one that was not used.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_nameNextSendNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, id: jlong,
    ) {
        let _ = catch_unwind(|| super::name_next_send(Some(id)));
    }

    /// Sends the quick emoji `size` (1 to 3) times larger into a plain chat. A request ID, or 0.
    /// Never retried; its outcome is that of a text send.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendLargeEmojiNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_key: jlong, emoji: JString<'_>, size: jint,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(emoji) = crate::inbox_jni::read_text(&mut env,&emoji,64) else { return 0 };
            let Ok(size) = u8::try_from(size) else { return 0 };
            shared.queue_large(thread_key, &emoji, size).map_or(0, |request| request as jlong)
        })).unwrap_or(0)
    }

    /// Sends one text into an encrypted one-to-one thread (`thread_id` is the inbox thread id, as
    /// text). Returns a request ID, or 0 when refused: sending was not allowed when the session
    /// started, the encrypted client is not online, or the thread id or text is unusable. The
    /// request is executed at most once and never retried; its outcome is in the status JSON
    /// (`e2ee.sends`). Whether the thread is an encrypted one-to-one chat is checked by the client
    /// thread, which reports `not_sent` for any other.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendE2eeTextNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_id: JString<'_>, text: JString<'_>,
        forwarded: jboolean,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let Ok(text) = crate::inbox_jni::read_text(&mut env,&text,super::MAX_TEXT_BYTES as i32) else { return 0 };
            shared.enqueue(&thread_id, &text, None, forwarded != JNI_FALSE).map_or(0, |request| request as jlong)
        })).unwrap_or(0)
    }

    /// Passes a saved message of a plain chat on to another plain chat, by its ID: the server copies
    /// it and says it was forwarded. A request ID, or 0. Never retried here; its outcome is that of
    /// a text send.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_forwardNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_id: JString<'_>, message: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let thread_id = crate::inbox_jni::identifier(&mut env,&thread_id).ok()?;
            let message = crate::inbox_jni::identifier(&mut env,&message).ok()?;
            shared.queue_forward(&thread_id, &message).map(|request| request as jlong)
        })).ok().flatten().unwrap_or(0)
    }

    /// Where the person is, for an encrypted chat, after they confirmed it. 0 when refused:
    /// sending is off, not connected, or no point at all. Nothing here logs the numbers.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendE2eeLocationNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_id: JString<'_>, latitude: jdouble, longitude: jdouble,
        reply: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let reply = if reply.is_null() { None } else {
                let Ok(id) = crate::inbox_jni::identifier(&mut env,&reply) else { return 0 };
                Some(id)
            };
            shared.queue_e2ee_location(&thread_id, latitude, longitude, reply).map_or(0, |request| request as jlong)
        })).unwrap_or(0)
    }

    /// Brings up a saved message of an encrypted chat again. 0 when refused; otherwise as for text.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_bumpE2eeNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_id: JString<'_>, target: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let Ok(target) = crate::inbox_jni::identifier(&mut env,&target) else { return 0 };
            shared.queue_e2ee_bump(&thread_id, &target).map_or(0, |request| request as jlong)
        })).unwrap_or(0)
    }

    /// The disappearing setting of an encrypted one-to-one chat, after the person confirmed it:
    /// `seconds` long, or 0 for off. 0 when refused; otherwise as for text.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendE2eeTimerNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_id: JString<'_>, seconds: jint,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let Ok(seconds) = u32::try_from(seconds) else { return 0 };
            shared.queue_e2ee_timer(&thread_id, seconds).map_or(0, |request| request as jlong)
        })).unwrap_or(0)
    }

    /// One text reply. The worker derives the quoted author from the saved message.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_replyNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, route: jint, thread: JString<'_>, target: JString<'_>, text: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env,&thread).ok()?;
            let target = crate::inbox_jni::identifier(&mut env,&target).ok()?;
            let text = crate::inbox_jni::read_text(&mut env,&text,super::MAX_TEXT_BYTES as i32).ok()?;
            match route {
                super::SEND_PLAIN => shared.queue_message(super::plain::key(&thread)?, &text, Some(&target)),
                super::SEND_ENCRYPTED => shared.queue_e2ee_reply(&thread, &target, &text),
                _ => None,
            }.map(|request|request as jlong)
        })).ok().flatten().unwrap_or(0)
    }

    /// One text with mentions, optionally a reply. `ids` holds one person per mention, empty for
    /// everyone; `spans` its offset and length in UTF-16 units of `text`. The worker checks them
    /// again against the chat before anything is sent.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendMentionNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, route: jint, thread: JString<'_>,
        target: JString<'_>, text: JString<'_>, ids: JObjectArray<'_>, spans: JIntArray<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env,&thread).ok()?;
            let target = if target.is_null() { None } else { Some(crate::inbox_jni::identifier(&mut env,&target).ok()?) };
            let text = crate::inbox_jni::read_text(&mut env,&text,super::MAX_TEXT_BYTES as i32).ok()?;
            let count = usize::try_from(env.get_array_length(&ids).ok()?).ok()?;
            if count == 0 || count > super::MAX_MENTIONS || usize::try_from(env.get_array_length(&spans).ok()?).ok()? != count * 2 {
                return None;
            }
            let mut numbers = vec![0; count * 2];
            env.get_int_array_region(&spans, 0, &mut numbers).ok()?;
            let mut people = Vec::with_capacity(count);
            for index in 0..count {
                let value = JString::from(env.get_object_array_element(&ids, index as i32).ok()?);
                people.push(crate::inbox_jni::read_text(&mut env,&value,64).ok()?);
                env.delete_local_ref(value).ok()?;
            }
            let key = super::plain::key(&thread)?;
            let mentions = super::plain::java_mentions(key, &people, &numbers)?;
            match route {
                super::SEND_PLAIN => shared.queue_mention(key, &text, target.as_deref(), mentions),
                super::SEND_ENCRYPTED => shared.queue_e2ee_mention(&thread, target.as_deref(), &text, mentions),
                _ => None,
            }.map(|request|request as jlong)
        })).ok().flatten().unwrap_or(0)
    }

    /// React in the selected conversation. Each worker checks the stored target and route before dispatch.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_reactNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, route: jint, thread_id: JString<'_>, message_id: JString<'_>, emoji: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let Ok(message_id) = crate::inbox_jni::identifier(&mut env,&message_id) else { return 0 };
            let Ok(emoji) = crate::inbox_jni::read_text(&mut env,&emoji,64) else { return 0 };
            match route {
                super::SEND_PLAIN => shared.queue_plain_reaction(&thread_id,&message_id,&emoji),
                super::SEND_ENCRYPTED => shared.queue_e2ee_reaction(&thread_id,&message_id,&emoji),
                _ => None,
            }.map_or(0, |request| request as jlong)
        })).unwrap_or(0)
    }

    /// The selected worker checks the stored message and its author before dispatch.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_editNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, route:jint, thread_id: JString<'_>, message_id: JString<'_>, new_text: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let Ok(message_id) = crate::inbox_jni::identifier(&mut env,&message_id) else { return 0 };
            let Ok(new_text) = crate::inbox_jni::read_text(&mut env,&new_text,super::MAX_TEXT_BYTES as i32) else { return 0 };
            match route {
                super::SEND_PLAIN => shared.queue_modify(&thread_id,&message_id,Some(&new_text)),
                super::SEND_ENCRYPTED => shared.queue_e2ee_edit(&thread_id, &message_id, &new_text),
                _ => None,
            }.map_or(0, |request|request as jlong)
        })).unwrap_or(0)
    }

    /// The selected worker checks the stored message and its author before dispatch.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_unsendNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, route:jint, thread_id: JString<'_>, message_id: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let Ok(message_id) = crate::inbox_jni::identifier(&mut env,&message_id) else { return 0 };
            match route {
                super::SEND_PLAIN => shared.queue_modify(&thread_id,&message_id,None),
                super::SEND_ENCRYPTED => shared.queue_e2ee_unsend(&thread_id, &message_id),
                _ => None,
            }.map_or(0, |request|request as jlong)
        })).unwrap_or(0)
    }

    /// How "Remove for you" works in a saved chat: 0 not offered, 1 for the whole account
    /// (`removeNative`), 2 an encrypted chat's (`removeSealedNative`). Reads the saved inbox.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_removalKindNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>, thread_id: JString<'_>,
    ) -> jint {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account), identifier(&mut env, &thread_id))
                else { return super::removals::REMOVAL_NONE };
            let _writer = super::inbox_write_lock();
            super::removals::removal_kind(std::path::Path::new(&path), &account, &thread)
        })).unwrap_or(super::removals::REMOVAL_NONE)
    }

    /// Queues one removal of a plain chat's message for this account. 0 when nothing was queued.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_removeNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread_id: JString<'_>, message_id: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let Some(shared) = super::session(handle as u64) else { return 0 };
            let Ok(thread_id) = crate::inbox_jni::identifier(&mut env,&thread_id) else { return 0 };
            let Ok(message_id) = crate::inbox_jni::identifier(&mut env,&message_id) else { return 0 };
            shared.queue_remove(&thread_id,&message_id).map_or(0, |request|request as jlong)
        })).unwrap_or(0)
    }

    /// "Remove for you" in an encrypted chat, telling our other devices when `tell` asks. See
    /// [`super::removals::remove_sealed`] for the answer. `handle` may be 0 with no session.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_removeSealedNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, inbox: JString<'_>, account: JString<'_>,
        thread_id: JString<'_>, message_id: JString<'_>, tell: jboolean,
    ) -> jlong {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread), Ok(id)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id), identifier(&mut env, &message_id))
                else { return super::removals::SEALED_NOTHING };
            let session = super::session(handle as u64);
            super::removals::remove_sealed(session.as_deref(), std::path::Path::new(&path), &account, &thread, &id,
                tell != JNI_FALSE)
        })).unwrap_or(super::removals::SEALED_NOTHING)
    }

    /// "Delete chat" for an encrypted chat. See [`super::removals::delete_sealed`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_deleteSealedNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, inbox: JString<'_>, account: JString<'_>,
        thread_id: JString<'_>, tell: jboolean,
    ) -> jlong {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return super::removals::SEALED_NOTHING };
            let session = super::session(handle as u64);
            super::removals::delete_sealed(session.as_deref(), std::path::Path::new(&path), &account, &thread,
                tell != JNI_FALSE)
        })).unwrap_or(super::removals::SEALED_NOTHING)
    }

    /// Whether the account has another device to tell: 1 yes, 0 no, -1 not known.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_otherDevicesNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jint {
        catch_unwind(AssertUnwindSafe(|| {
            super::session(handle as u64)
                .and_then(|shared| super::lock(&shared.status).e2ee.other_devices)
                .map_or(-1, i32::from)
        })).unwrap_or(-1)
    }

    /// Whether an encrypted chat was deleted and nothing has come since.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_deletedChatNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>, thread_id: JString<'_>,
    ) -> jboolean {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return false };
            messenger_core::sqlite::inbox::InboxReader::sealed_chat_gone(std::path::Path::new(&path), &account, &thread)
                .unwrap_or(false)
        })).unwrap_or(false) as jboolean
    }

    /// The unread mark of one chat, on this device only. See [`super::activity::mark_unread`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_markUnreadNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>,
        thread_id: JString<'_>, unread: jboolean,
    ) -> jstring {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return None };
            let newest = super::activity::mark_unread(std::path::Path::new(&path), &account, &thread, unread != JNI_FALSE)?;
            env.new_string(newest).ok().map(|value| value.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// Pins or unpins one chat: saved here at once, then asked for on the account where that may
    /// leave the device. False when nothing could be saved. See [`super::pinned_chats`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_pinChatNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, inbox: JString<'_>, account: JString<'_>,
        thread_id: JString<'_>, pin: jboolean,
    ) -> jboolean {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return false };
            let session = super::session(handle as u64);
            super::pinned_chats::choose(session.as_deref(), std::path::Path::new(&path), &account, &thread,
                pin != JNI_FALSE, super::pinned_chats::now_ms())
        })).unwrap_or(false) as jboolean
    }

    /// 1 when the chat is pinned, 0 when not, -1 when that cannot be read.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_chatPinnedNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>, thread_id: JString<'_>,
    ) -> jni::sys::jint {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return None };
            let store = messenger_core::sqlite::inbox::InboxStore::open_read_only(std::path::Path::new(&path), &account).ok()?;
            store.chat_pin(&account, &thread).ok().map(|at| i32::from(at.is_some()))
        })).ok().flatten().unwrap_or(-1)
    }

    /// A refused pin (1) or unpin (2) not yet said, told once; 0 when there is none.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_chatPinRefusedNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jni::sys::jint {
        catch_unwind(|| super::session(handle as u64).map_or(0, |shared| shared.take_chat_pin_refusal())).unwrap_or(0)
    }

    /// The switch "See when others are active", whether asking is allowed now, and the chats on
    /// screen. Returns the version of what [`Self`] can read, or -1 without a session.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_presenceNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, enabled: jboolean, may_ask: jboolean,
        threads: jni::objects::JObjectArray<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let may_ask = may_ask != JNI_FALSE;
            let mut ids = Vec::new();
            if may_ask {
                let count = env.get_array_length(&threads).ok()?.clamp(0, 200);
                ids.reserve(count as usize);
                for index in 0..count {
                    let item = env.get_object_array_element(&threads, index).ok()?;
                    let item = JString::from(item);
                    if let Ok(id) = crate::inbox_jni::identifier(&mut env, &item) {
                        ids.push(id);
                    }
                    env.delete_local_ref(item).ok()?;
                }
            }
            Some(shared.tell_presence(enabled != JNI_FALSE, may_ask, ids, std::time::Instant::now()) as jlong)
        })).ok().flatten().unwrap_or(-1)
    }

    /// Triples of id, active until (ms, 0 when not) and last active (ms, 0 when unknown).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_presenceSnapshotNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jni::sys::jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let values = super::session(handle as u64)?.presence_snapshot();
            let empty = env.new_string("").ok()?;
            let array = env.new_object_array(values.len() as i32, "java/lang/String", &empty).ok()?;
            for (index, value) in values.iter().enumerate() {
                let item = env.new_string(value).ok()?;
                env.set_object_array_element(&array, index as i32, &item).ok()?;
                env.delete_local_ref(item).ok()?;
            }
            Some(array.into_raw())
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// One chat's read receipts on this device. See [`super::activity::set_receipts_off`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_setReceiptsOffNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>, thread_id: JString<'_>,
        off: jboolean,
    ) -> jboolean {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return false };
            super::activity::set_receipts_off(std::path::Path::new(&path), &account, &thread, off != JNI_FALSE)
        })).unwrap_or(false) as jboolean
    }

    /// 1 when the chat's read receipts are off on this device, 0 when on, -1 when unreadable.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_receiptsOffNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>, thread_id: JString<'_>,
    ) -> jni::sys::jint {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return None };
            super::activity::receipts_off(std::path::Path::new(&path), &account, &thread).map(i32::from)
        })).ok().flatten().unwrap_or(-1)
    }

    /// A chat was opened: see [`super::activity::clear_mark_on_open`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_openedNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>, thread_id: JString<'_>,
    ) -> jboolean {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account),
                identifier(&mut env, &thread_id)) else { return false };
            super::activity::clear_mark_on_open(std::path::Path::new(&path), &account, &thread)
        })).unwrap_or(false) as jboolean
    }

    /// Turns sending on or off for the running session, as the person flipped it. Anything already
    /// queued still runs; nothing new is accepted while it is off.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_setAllowSendNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, allowed: jboolean,
    ) {
        let _ = catch_unwind(|| if let Some(shared) = super::session(handle as u64) { shared.set_sending_allowed(allowed != JNI_FALSE) });
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_setActivityNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, allowed: jboolean,
    ) {
        let _ = catch_unwind(|| if let Some(shared) = super::session(handle as u64) { shared.set_share_activity(allowed != JNI_FALSE) });
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_viewedNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, id: JString<'_>,
    ) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let shared=super::session(handle as u64)?;
            shared.viewed(crate::inbox_jni::identifier(&mut env,&thread).ok()?,crate::inbox_jni::identifier(&mut env,&id).ok()?);
            Some(())
        }));
    }

    /// No session or network queue. Validate the exact on-screen head under the writer lock.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_viewedLocallyNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>,
        thread: JString<'_>, id: JString<'_>,
    ) -> jboolean {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread), Ok(id)) = (read_path(&mut env, &inbox),
                identifier(&mut env, &account), identifier(&mut env, &thread), identifier(&mut env, &id))
                else { return false };
            super::view_locally(std::path::Path::new(&path), &account, &thread, &id)
        })).unwrap_or(false) as jboolean
    }

    /// Null when nobody types in the chat; see [`super::Shared::typing_now`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_typingNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared=super::session(handle as u64)?;
            let names = shared.typing_now(&crate::inbox_jni::identifier(&mut env,&thread).ok()?)?;
            strings(&mut env, &names)
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    /// The chats someone types in now, or null when there is none.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_typingThreadsNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let threads = super::session(handle as u64)?.typing_threads();
            if threads.is_empty() { None } else { strings(&mut env, &threads) }
        })).ok().flatten().unwrap_or(std::ptr::null_mut())
    }

    fn strings(env: &mut JNIEnv<'_>, values: &[String]) -> Option<jobjectArray> {
        let array = env.new_object_array(values.len() as i32, "java/lang/String", JObject::null()).ok()?;
        for (index, value) in values.iter().enumerate() {
            let text = env.auto_local(env.new_string(value).ok()?);
            env.set_object_array_element(&array, index as i32, &text).ok()?;
        }
        Some(array.into_raw())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_composingNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, route: jint, active:jboolean,
    ) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            let shared=super::session(handle as u64)?;
            shared.composing(crate::inbox_jni::identifier(&mut env,&thread).ok()?,route,active!=JNI_FALSE,super::Instant::now());
            Some(())
        }));
    }

    /// A bounded, memory-only lookup. No thread or participant IDs in status JSON.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_routeRevisionNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::session(handle as u64)?;
            let thread = crate::inbox_jni::identifier(&mut env, &thread).ok()?;
            Some(shared.route_revision(thread) as jlong)
        })).ok().flatten().unwrap_or(-1)
    }

    /// Which send path the thread can use: 0 read-only, 1 plain text (`sendTextNative` with the
    /// thread's numeric key), 2 encrypted (`sendE2eeTextNative`); 3, 4 and 5 are held in message
    /// requests, spam or a hidden folder. Reads the saved inbox; 0 for anything unknown.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_sendKindNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, inbox: JString<'_>, account: JString<'_>, thread_id: JString<'_>,
    ) -> jint {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (read_path(&mut env, &inbox), identifier(&mut env, &account), identifier(&mut env, &thread_id))
                else { return super::SEND_READ_ONLY };
            // A participant list may be cleared and repopulated in separate chunks.
            let _writer = super::inbox_write_lock();
            super::send_kind(std::path::Path::new(&path), &account, &thread)
        })).unwrap_or(super::SEND_READ_ONLY)
    }

    /// Asks the encrypted client to register this device. True only for the first request made while
    /// the phase is `not_registered`; Java calls it from the "Enable encrypted chats" button only.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_registerE2eeNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jboolean {
        catch_unwind(|| super::session(handle as u64).is_some_and(|shared| shared.request_e2ee_registration()))
            .unwrap_or(false) as jboolean
    }

    /// `record` is the stored sign-in.
    #[cfg(target_os = "android")]
    fn hear_groups(shared: &std::sync::Arc<super::Shared>, record: &[u8]) {
        #[derive(serde::Deserialize)]
        struct Record { account: String, cookie: String }
        let Ok(record) = serde_json::from_slice::<Record>(record) else { return };
        shared.hear_groups(&Zeroizing::new(record.cookie), &record.account);
    }

    /// The person declined this call: it rings no more, and was not missed.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_declinedCallNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, token: JString<'_>,
    ) {
        let _ = catch_unwind(std::panic::AssertUnwindSafe(|| {
            let token = env.get_string(&token).ok().and_then(|text| u64::from_str_radix(&String::from(text), 16).ok());
            if let (Some(token), Some(shared)) = (token, super::session(handle as u64)) { shared.declined_call(token); }
        }));
    }

    /// The call with this token was answered here: it rings no more, and was not missed.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_joinedCallNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, token: JString<'_>,
    ) {
        let _ = catch_unwind(std::panic::AssertUnwindSafe(|| {
            let token = env.get_string(&token).ok().and_then(|text| u64::from_str_radix(&String::from(text), 16).ok());
            if let (Some(token), Some(shared)) = (token, super::session(handle as u64)) {
                shared.took_call(token);
            }
        }));
    }

    /// Removes this device from the Messenger account when the encrypted client is registered and
    /// online, then stops it and erases its local state. Blocks, so call it off the main thread.
    /// Result: 0 nothing to remove, 1 removed, 2 not connected, 3 refused, 4 no answer; add 16 when
    /// the local state could not be erased. A failure never blocks the caller's own sign-out.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_signOutE2eeNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, timeout_ms: jlong,
    ) -> jint {
        use std::time::Duration;
        catch_unwind(|| super::session(handle as u64).map_or(0, |shared| shared.sign_out_e2ee(
            Duration::from_millis(timeout_ms.clamp(1_000, 60_000) as u64), crate::e2ee_connector::SIGN_OUT_SLACK)))
            .unwrap_or(2)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeWebSession_stopNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) {
        let _ = catch_unwind(|| super::stop(handle as u64));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_protocol::lightspeed::{
        Contact, ContactSource, Message, MessageSource, Thread, ThreadParticipant, ThreadSource, ThreadType,
    };

    pub(super) fn thread(key: i64, kind: i64, name: &str) -> Record {
        Record::Thread(Thread { source: ThreadSource::DeleteThenInsert, thread_key: key, thread_type: Some(ThreadType(kind)),
            name: Some(name.into()), picture_url: None, snippet: Some("synthetic snippet".into()),
            last_activity_ms: Some(1_700_000_000_000), last_read_watermark_ms: None, folder: Some("inbox".into()),
            unread_count: Some(2), server_pinned: None, outgoing_bubble_color: None, theme_id: None, custom_emoji: None,
            mute_expire_time_ms: None, needs_approval: None, disappearing: None })
    }

    pub(super) fn message(id: &str, thread: i64, text: Option<&str>) -> Message {
        Message { source: MessageSource::Insert, thread_key: thread, message_id: id.into(), offline_threading_id: None,
            sender_id: Some(100000000000002), timestamp_ms: Some(1_700_000_000_500), text: text.map(Into::into),
            sticker_id: None, edit_count: None, is_admin_message: false, is_unsent: false, reply_to_message_id: None, quote: None, forwarded: false, hot_emoji_size: None, has_attachments: false,
            mentions: vec![] }
    }

    #[test]
    fn sessions_never_share_the_number_of_a_request() {
        let (one, next, far) = (first_request(1), first_request(2), first_request(u64::MAX));
        assert!(one > 0 && next - one > 1 << 31);
        assert!(far < 1 << 53, "a JSON number holds it exactly");
    }

    #[test]
    fn a_name_or_text_too_long_to_save_is_cut_and_not_refused() {
        let name = "ộ".repeat(MAX_NAME_BYTES);
        let text = "ộ".repeat(64 * 1024);
        let (threads, messages) = map_records(&[thread(42, 2, &name), Record::Message(message("mid.$long", 42, Some(&text)))]);
        assert!(threads[0].name.as_ref().is_some_and(|cut| cut.len() <= MAX_NAME_BYTES && name.starts_with(cut) && cut.len() > MAX_NAME_BYTES - 4));
        assert!(messages[0].body.len() <= 64 * 1024 && text.starts_with(&messages[0].body));
    }

    #[test]
    fn received_mentions_are_saved_once_beside_their_message() {
        use messenger_protocol::mention::Mention;
        let path = std::env::temp_dir().join(format!("messengpui-mentions-{}",rand::random::<u64>()));
        std::fs::create_dir(&path).unwrap();
        let mut store = InboxStore::open(&path.join("db"),"7").unwrap();
        let mut named = message("mid.1", 42, Some("@everyone and @Ana"));
        named.mentions = vec![Mention { offset: 0, length: 9, everyone: true, id: 42 },
            Mention { offset: 14, length: 4, everyone: false, id: 8 }];
        let mut admin = message("mid.2", 42, Some("@Ana joined"));
        admin.is_admin_message = true;
        admin.mentions = named.mentions.clone();
        let records = [thread(42,2,"Synthetic group"), Record::Message(named.clone()), Record::Message(admin)];
        let (threads, messages) = map_records(&records);
        persist(&mut store,"7",&threads,&messages,&mut 0).unwrap();
        assert_eq!(persist_mentions(&mut store,"7",&records), Ok(1));
        assert_eq!(persist_mentions(&mut store,"7",&records), Ok(0));
        let mapped = map_mentions(&records);
        assert_eq!(mapped.len(), 1);
        assert_eq!(mapped[0].spans[0].target, "", "everyone is not stored under the chat's ID");
        assert_eq!(mapped[0].spans[1].target, "8");
        // The latest copy of a row wins, even when it names nobody.
        named.mentions = vec![];
        assert!(map_mentions(&[records[1].clone(), Record::Message(named)]).is_empty());
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn thread_rows_advance_only_the_viewers_read_watermark_without_sharing() {
        use messenger_core::sqlite::inbox::{AfterMessage, AfterRow, InboxReader};
        let path = std::env::temp_dir().join(format!("messengpui-read-marks-{}",rand::random::<u64>()));
        std::fs::create_dir(&path).unwrap();
        let file = path.join("db");
        let mut store = InboxStore::open(&file,"7").unwrap();
        let shared = Shared::new(false);
        let Record::Thread(mut t) = thread(17,1,"") else {unreachable!()};
        t.last_read_watermark_ms = t.last_activity_ms;
        let mut old = t.clone();
        old.last_read_watermark_ms = Some(1);
        let records = [Record::Thread(t), Record::Thread(old)];
        let (threads,_) = map_records(&records);
        let incoming = InboxMessage { id:"a".into(), thread_id:"17".into(),sender_id:"9".into(),
            body:"fixture".into(),timestamp_ms:100 };
        persist(&mut store,"7",&threads,&[incoming],&mut 0).unwrap();
        let mut reader = InboxReader::default();
        let mut count = || reader.incoming_after(&file,"7",AfterMessage { timestamp_ms:0,id:"" },"7",20).unwrap().len();
        assert_eq!(count(),1);
        shared.plain_activity(&mut store,"7",&records);
        assert_eq!(count(),0);
        assert_eq!(store.thread_meta("17").unwrap().unwrap().unread_count,Some(0));
        shared.plain_activity(&mut store,"7",&records);
        assert_eq!(lock(&shared.status).changes,1);
        assert!(lock(&shared.outgoing).is_empty());
        drop(store);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn delivery_rows_and_participant_positions_mark_delivery_without_sending_anything() {
        use messenger_protocol::lightspeed::DeliveryReceipt;
        let path = std::env::temp_dir().join(format!("messengpui-delivery-{}",rand::random::<u64>()));
        std::fs::create_dir(&path).unwrap();
        let mut store = InboxStore::open(&path.join("db"),"7").unwrap();
        let shared = Shared::new(false);
        let Record::Thread(group) = thread(17,2,"") else {unreachable!()};
        let joined = |id, watermark| Record::ParticipantAdded(ThreadParticipant { thread_key: 17, contact_id: id,
            nickname: None, is_admin: false, read_watermark_ms: None, delivered_watermark_ms: watermark });
        let (threads,_) = map_records(&[Record::Thread(group)]);
        let message = |id: &str, at| InboxMessage { id: id.into(), thread_id: "17".into(), sender_id: "7".into(),
            body: "synthetic".into(), timestamp_ms: at };
        persist(&mut store,"7",&threads,&[message("a",100), message("b",200), message("c",300)],&mut 0).unwrap();
        let rows = [joined(7, Some(900)), joined(9, Some(100)), joined(10, None)];
        persist_metadata(&mut store,"7",&map_directory(&rows),&[]).unwrap();
        // Our own position, at 900, counts for nothing.
        shared.plain_activity(&mut store,"7",&rows);
        let state = |store: &InboxStore, id: &str| store.message_detail(id).unwrap().delivered;
        assert!(state(&store,"a") && !state(&store,"b"));
        let receipt = |contact_id, at| Record::DeliveryReceipt(DeliveryReceipt { thread_key: 17, contact_id,
            delivered_watermark_ms: at });
        shared.plain_activity(&mut store,"7",&[receipt(7,Some(900)), receipt(42,Some(900)), receipt(10,None)]);
        assert!(!state(&store,"b"), "ourselves, a stranger and no position");
        shared.plain_activity(&mut store,"7",&[receipt(10,Some(200))]);
        assert!(state(&store,"b") && !state(&store,"c"));
        assert_eq!(lock(&shared.status).changes,2);
        assert!(lock(&shared.outgoing).is_empty());
        drop(store);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn member_rows_of_a_group_say_who_read_it_while_we_were_away() {
        let path = std::env::temp_dir().join(format!("messengpui-member-reads-{}",rand::random::<u64>()));
        std::fs::create_dir(&path).unwrap();
        let mut store = InboxStore::open(&path.join("db"),"7").unwrap();
        let shared = Shared::new(false);
        let (threads,_) = map_records(&[thread(17,2,"")]);
        let message = |id: &str, at| InboxMessage { id: id.into(), thread_id: "17".into(), sender_id: "7".into(),
            body: "synthetic".into(), timestamp_ms: at };
        persist(&mut store,"7",&threads,&[message("a",100), message("b",200)],&mut 0).unwrap();
        let joined = |id, read, received| Record::ParticipantAdded(ThreadParticipant { thread_key: 17, contact_id: id,
            nickname: None, is_admin: false, read_watermark_ms: read, delivered_watermark_ms: received });
        let rows = [joined(7, Some(900), Some(900)), joined(9, Some(100), Some(200)), joined(10, None, Some(200))];
        persist_metadata(&mut store,"7",&map_directory(&rows),&[]).unwrap();
        shared.plain_activity(&mut store,"7",&rows);
        let state = |id: &str| { let d = store.message_detail(id).unwrap(); (d.delivered, d.seen) };
        assert_eq!((state("a"), state("b")), ((true, true), (true, false)), "our own position counts for nothing");
        assert!(lock(&shared.outgoing).is_empty());
        drop(store);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn maps_plain_threads_and_text_messages_and_skips_the_rest() {
        let mut admin = message("mid.admin", 42, Some("synthetic admin"));
        admin.is_admin_message = true;
        let mut unsent = message("mid.unsent", 42, Some("synthetic unsent"));
        unsent.is_unsent = true;
        let mut no_sender = message("mid.nosender", 42, Some("synthetic"));
        no_sender.sender_id = None;
        let records = vec![
            thread(42, 2, "Synthetic group"), thread(43, 15, "Synthetic encrypted"),
            Record::Message(message("mid.1", 42, Some("synthetic hello"))), Record::Message(message("mid.2", 42, None)),
            Record::Message(admin), Record::Message(unsent), Record::Message(no_sender),
        ];
        let (threads, messages) = map_records(&records);
        assert_eq!(threads.len(), 2);
        assert!(!threads[0].encrypted && threads[0].kind == 2 && threads[0].unread_count == Some(2));
        assert!(threads[1].encrypted);
        assert_eq!(messages, vec![InboxMessage { id: "mid.1".into(), thread_id: "42".into(),
            sender_id: "100000000000002".into(), body: "synthetic hello".into(), timestamp_ms: 1_700_000_000_500 }]);
    }

    fn contact(id: i64, name: Option<&str>) -> Record {
        Record::Contact(Contact { source: ContactSource::VerifyRowExists, contact_id: id, name: name.map(Into::into),
            profile_picture_url: Some("https://example.invalid/p.jpg".into()), username: None, first_name: None, blocked: None })
    }

    #[test]
    fn only_a_full_contact_row_says_what_a_username_is() {
        let full = |username: Option<&str>| Record::Contact(Contact { source: ContactSource::DeleteThenInsert,
            contact_id: 8, name: Some("Sample".into()), profile_picture_url: None, username: username.map(Into::into), first_name: None,
            blocked: None });
        assert_eq!(map_directory(&[full(Some("sample.one")), contact(8, Some("Sample")), full(None)]).usernames,
            [("8".into(), Some("sample.one".into())), ("8".into(), None)]);
        let account = "100000000000001";
        let path = std::env::temp_dir().join(format!("web-usernames-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, account).unwrap();
        let chat = ThreadMeta { thread_id: "8".into(), name: None, kind: 1, encrypted: false,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        persist_metadata(&mut store, account, &map_directory(&[full(Some("sample.one"))]), &[chat]).unwrap();
        // A row that only exists says nothing about it.
        persist_metadata(&mut store, account, &map_directory(&[contact(8, Some("Sample"))]), &[]).unwrap();
        let find = || messenger_core::sqlite::inbox::InboxReader::default()
            .chat_for_username(&path, account, "Sample.One").unwrap();
        assert_eq!(find(), Some("8".into()));
        persist_metadata(&mut store, account, &map_directory(&[full(None)]), &[]).unwrap();
        assert_eq!(find(), None);
        let _ = std::fs::remove_file(&path);
    }

    fn participant(thread: i64, id: i64) -> Record {
        Record::ParticipantAdded(ThreadParticipant { thread_key: thread, contact_id: id,
            nickname: None, is_admin: false , read_watermark_ms: None, delivered_watermark_ms: None})
    }

    #[test]
    fn a_full_participant_row_sets_or_clears_the_nickname_after_adding() {
        let row = |nickname: Option<&str>| Record::ParticipantAdded(ThreadParticipant {
            thread_key: 42, contact_id: 7, nickname: nickname.map(Into::into), is_admin: false , read_watermark_ms: None, delivered_watermark_ms: None});
        let add = ParticipantChange::Add { thread_id: "42".into(), contact_id: "7".into() };
        let named = |name: Option<&str>| ParticipantChange::Nickname {
            thread_id: "42".into(), contact_id: "7".into(), name: name.map(Into::into) };
        assert_eq!(map_directory(&[row(Some("Sammy")), row(Some("")), row(None)]).participants,
            vec![add.clone(), named(Some("Sammy")), add.clone(), named(None), add]);
    }

    #[test]
    fn event_lines_are_stored_once_apart_from_messages_and_notify_nothing() {
        use messenger_core::sqlite::inbox::{AfterMessage, AfterRow, InboxReader, PageRequest};
        let dir = std::env::temp_dir().join(format!("messengpui-web-events-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let account = "100";
        let mut store = InboxStore::open(&path, account).unwrap();
        let mut admin = message("mid.event", 42, Some("synthetic line"));
        admin.is_admin_message = true;
        admin.timestamp_ms = Some(1_800_000_000_009);
        let mut reworded = admin.clone();
        reworded.text = Some("synthetic line, again".into());
        let mut blank = admin.clone();
        blank.message_id = "mid.blank".into();
        blank.text = Some(String::new());
        let records = [thread(42, 2, "Synthetic group"), Record::Message(admin), Record::Message(blank),
            Record::Message(reworded)];
        let (threads, messages) = map_records(&records);
        assert!(messages.is_empty());
        persist(&mut store, account, &threads, &messages, &mut 0).unwrap();
        assert_eq!(persist_events(&mut store, account, &records), Ok(1));
        // A reconnect delivers the same page again.
        assert_eq!(persist_events(&mut store, account, &records), Ok(0));
        let mut reader = InboxReader::default();
        let after = AfterMessage { timestamp_ms: 0, id: "" };
        assert!(reader.incoming_after(&path, account, after, account, 20).unwrap().is_empty());
        assert!(store.history_page(account, "42", None, 10).unwrap().messages.is_empty());
        let page = reader.conversation_page(&path, account, PageRequest::History("42"), None, 10).unwrap();
        assert_eq!(page.page.received.messages.len(), 1);
        assert_eq!(page.page.received.messages[0].body, "synthetic line, again");
        assert!(page.details["mid.event"].event);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn maps_contacts_and_participants_in_order_and_drops_unusable_rows() {
        let records = vec![
            contact(7, Some("Synthetic Seven")), contact(8, None), contact(9, Some("  ")), contact(0, Some("Nobody")),
            contact(10, Some(&"n".repeat(MAX_NAME_BYTES + 1))),
            participant(42, 7), participant(0, 7), participant(42, 0),
            Record::ParticipantRemoved { thread_key: 42, contact_id: 7 },
            Record::ParticipantsCleared { thread_key: 42 }, Record::ParticipantsCleared { thread_key: -1 },
        ];
        let directory = map_directory(&records);
        let contacts: Vec<_> = directory.contacts.iter().map(|c| (c.contact_id.as_str(), c.name.as_deref())).collect();
        assert_eq!(contacts, [("7", Some("Synthetic Seven")), ("8", None), ("9", None), ("10", None)]);
        assert_eq!(directory.participants, vec![
            ParticipantChange::Add { thread_id: "42".into(), contact_id: "7".into() },
            ParticipantChange::Remove { thread_id: "42".into(), contact_id: "7".into() },
            ParticipantChange::Clear { thread_id: "42".into() },
        ]);
        assert!(!format!("{directory:?}").is_empty());
    }

    #[test]
    fn metadata_alone_adopts_a_late_conversation_and_invalidates_the_view_once() {
        let dir = std::env::temp_dir().join(format!("messengpui-late-metadata-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let account = "100";
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), account).unwrap();
        let msg = InboxMessage { id:"m".into(), thread_id:"7".into(), sender_id:"7".into(),
            body:"fixture".into(), timestamp_ms:100 };
        persist_labelled(&mut store,account,&[],&[msg],&mut 0,"e2ee").unwrap();
        let (threads,_) = map_records(&[thread(42,15,"")]);
        let first = map_directory(&[participant(42,100)]);
        assert_eq!(persist_metadata(&mut store,account,&first,&threads),Ok(2));
        assert_eq!(store.message("m").unwrap().unwrap().thread_id, "7");
        let late = map_directory(&[participant(42,7)]);
        assert_eq!(persist_metadata(&mut store,account,&late,&[]),Ok(2));
        assert_eq!(store.message("m").unwrap().unwrap().thread_id, "42");
        assert_eq!(persist_metadata(&mut store,account,&late,&threads),Ok(0));
        let names = map_directory(&[contact(7,Some("Name"))]);
        assert_eq!(persist_metadata(&mut store,account,&names,&[]),Ok(1));
        assert_eq!(persist_metadata(&mut store,account,&names,&[]),Ok(0));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn persists_directory_in_chunks_without_erasing_known_names() {
        let dir = std::env::temp_dir().join(format!("messengpui-web-directory-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let account = "100000000000001";
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), account).unwrap();
        let mut records: Vec<Record> = (1..=(MAX_DIRECTORY_UPDATES as i64 + 5)).map(|id| contact(id, Some("Synthetic"))).collect();
        records.push(participant(42, 100000000000001));
        records.push(participant(42, 7));
        let directory = map_directory(&records);
        assert_eq!(persist_metadata(&mut store, account, &directory, &[]), Ok(MAX_DIRECTORY_UPDATES + 7));
        // A later row without a name keeps the known one.
        assert_eq!(persist_metadata(&mut store, account, &map_directory(&[contact(7, None)]), &[]), Ok(0));
        assert_eq!(store.contact_name("7").unwrap().as_deref(), Some("Synthetic"));
        let (threads, _) = map_records(&[thread(42, 2, "")]);
        assert_eq!(persist(&mut store, account, &threads, &[], &mut 0), Ok(0));
        assert_eq!(persist_metadata(&mut store, "100000000000009", &directory, &[]), Err(("contacts", "owner_mismatch")));
        drop(store);
        let mut reader = messenger_core::sqlite::inbox::InboxReader::default();
        let page = reader.thread_metas_page(&dir.join("inbox.sqlite"), account, None, 10).unwrap();
        assert_eq!(page.threads[0].name.as_deref(), Some("Synthetic"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn folder_changes_apply_in_arrival_order_before_the_batch_messages_are_visible() {
        use messenger_core::sqlite::inbox::{AfterMessage, AfterRow, InboxReader};
        let dir = std::env::temp_dir().join(format!("messengpui-folder-batch-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "7").unwrap();
        let shared = Shared::new(false);
        let mut media = attachments::Incoming::default();
        let mut sequence = 0;
        let filed = |key: i64, folder: Option<&str>| {
            let Record::Thread(mut row) = thread(key, 1, "") else { unreachable!() };
            row.folder = folder.map(str::to_owned);
            Record::Thread(row)
        };
        let accepted = |key| Record::ThreadMovedToInbox { thread_key: key, parent_thread_key: Some(0) };
        let mut apply = |store: &mut InboxStore, records: &[Record]| {
            let (threads, messages) = map_records(records);
            media.apply_page(&shared, store, "7", records, &threads, messages, &mut sequence).unwrap()
        };
        let notified = || -> Vec<String> {
            let found = InboxReader::default()
                .notice_snapshot(&path, "7", &[], AfterRow::default(), 20, false)
                .unwrap();
            found.incoming.into_iter().map(|row| row.thread_id).collect()
        };
        let folder = |store: &InboxStore, id: &str| store.thread_folder("7", id).unwrap();

        // The request and its first message arrive together and never reach a notification.
        apply(&mut store, &[filed(41, Some("pending")), Record::Message(message("first", 41, Some("synthetic")))]);
        assert_eq!(folder(&store, "41"), ThreadFolder::Requests);
        assert!(notified().is_empty());
        // A later row without a folder value changes nothing.
        assert_eq!(apply(&mut store, &[filed(41, None), filed(41, Some(""))]).1, 0);
        assert_eq!(folder(&store, "41"), ThreadFolder::Requests);
        // A folder move alone is a change the open inbox hears about.
        assert_eq!(apply(&mut store, &[accepted(41)]).1, 1);
        assert_eq!(notified(), ["41"]);

        apply(&mut store, &[filed(42, Some("pending")), accepted(42), filed(43, Some("inbox")),
            Record::ThreadArchived { thread_key: 43 }, accepted(44), filed(44, Some("spam"))]);
        assert_eq!(folder(&store, "42"), ThreadFolder::Inbox);
        assert_eq!(folder(&store, "43"), ThreadFolder::Archived);
        assert_eq!(folder(&store, "44"), ThreadFolder::Spam);
        // Verification names a folder too; an unusable key names no thread.
        let verified = |key: i64, name: &str| Record::ThreadVerified(messenger_protocol::lightspeed::ThreadIdentity {
            thread_key: key, thread_type: Some(ThreadType(1)), folder: Some(name.into()),
            parent_thread_key: None, sync_group: None,
        });
        apply(&mut store, &[verified(42, "other"), verified(0, "spam"), Record::ThreadArchived { thread_key: -1 }]);
        assert_eq!(folder(&store, "42"), ThreadFolder::Spam);
        assert!(map_directory(&[verified(0, "spam"), accepted(0)]).folders.is_empty());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_successful_status_rows_change_who_is_blocked() {
        let dir =
            std::env::temp_dir().join(format!("messengpui-blocked-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "7").unwrap();
        let shared = Shared::new(true);
        let row = |contact_id, action, success| {
            Record::UserBlockStatus(messenger_protocol::lightspeed::UserBlockStatus {
                contact_id,
                action,
                success,
                blocked_by_viewer_status: Some(1),
                unblocked_since_ms: None,
            })
        };
        let (threads, _) = map_records(&[thread(42, 1, "synthetic")]);
        shared
            .save_metadata(
                &mut store,
                "7",
                &map_directory(&[participant(42, 7), participant(42, 42)]),
                &threads,
            )
            .unwrap();
        let kind = || send_kind(&path, "7", "42");
        let revision = || shared.route_revision("42".into());
        let mut apply = |records: &[Record]| {
            shared.save_metadata(&mut store, "7", &map_directory(records), &[])
        };
        assert_eq!(kind(), SEND_PLAIN);
        let open = revision();
        // Neither a failure, an unknown action nor an unusable contact says anything.
        assert_eq!(
            apply(&[row(42, 1, false), row(42, 2, true), row(0, 1, true)]),
            Ok(0)
        );
        assert_eq!(kind(), SEND_PLAIN);
        assert_eq!(apply(&[row(42, 1, true)]), Ok(1));
        assert_eq!(kind(), SEND_BLOCKED);
        let blocked = revision();
        assert_ne!(open, blocked, "an open composer checks again");
        assert_eq!(apply(&[row(42, 0, false)]), Ok(0));
        assert_eq!(kind(), SEND_BLOCKED);
        assert_eq!(apply(&[row(42, 0, true)]), Ok(1));
        assert_eq!(kind(), SEND_PLAIN);
        assert_ne!(blocked, revision());
        let other = shared.save_metadata(
            &mut store,
            "100000000000009",
            &map_directory(&[row(42, 1, true)]),
            &[],
        );
        assert_eq!(other, Err(("blocks", "owner_mismatch")));
        assert_eq!(kind(), SEND_PLAIN);
        // Requests and spam keep their own reason, so their choices are offered.
        store.set_blocked("7", &[("42".into(), true)]).unwrap();
        for (folder, expected) in [
            (ThreadFolder::Requests, SEND_HELD_REQUEST),
            (ThreadFolder::Spam, SEND_HELD_SPAM),
            (ThreadFolder::Hidden, SEND_BLOCKED),
            (ThreadFolder::Archived, SEND_BLOCKED),
        ] {
            store
                .set_thread_folders("7", &[("42".into(), folder)])
                .unwrap();
            assert_eq!(kind(), expected, "{folder:?}");
        }
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_held_thread_has_its_own_send_kind_until_it_returns() {
        let dir = std::env::temp_dir().join(format!("messengpui-held-kind-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), "7").unwrap();
        let (threads, _) = map_records(&[thread(42, 2, "synthetic")]);
        store.upsert_threads("7", &threads).unwrap();
        let shared = Shared::new(true);
        let path = dir.join("inbox.sqlite");
        let kind = || send_kind(&path, "7", "42");
        let revision = || shared.route_revision("42".into());
        let move_to = |store: &mut InboxStore, records: &[Record]| {
            shared.save_metadata(store, "7", &map_directory(records), &[]).unwrap();
        };
        let archived = [Record::ThreadArchived { thread_key: 42 }];
        let accepted = [Record::ThreadMovedToInbox { thread_key: 42, parent_thread_key: None }];
        assert_eq!(kind(), SEND_PLAIN);
        for (name, held) in [("pending", SEND_HELD_REQUEST), ("spam", SEND_HELD_SPAM), ("hidden", SEND_HELD_HIDDEN)] {
            let before = revision();
            let Record::Thread(mut row) = thread(42, 2, "synthetic") else { unreachable!() };
            row.folder = Some(name.into());
            move_to(&mut store, &[Record::Thread(row)]);
            assert_eq!(kind(), held, "{name}");
            let filed = revision();
            assert_ne!(before, filed, "{name} retires the open composer's check");
            move_to(&mut store, &accepted);
            assert_eq!(kind(), SEND_PLAIN, "{name}");
            assert_ne!(filed, revision(), "{name}");
        }
        move_to(&mut store, &archived);
        assert_eq!(kind(), SEND_PLAIN);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn repeated_message_ids_keep_the_latest_copy() {
        let records = vec![
            Record::Message(message("mid.1", 42, Some("synthetic first"))),
            Record::Message(message("mid.2", 42, Some("synthetic other"))),
            Record::Message(message("mid.1", 42, Some("synthetic edited"))),
        ];
        let (_, messages) = map_records(&records);
        let shown: Vec<(&str, &str)> = messages.iter().map(|m| (m.id.as_str(), m.body.as_str())).collect();
        assert_eq!(shown, [("mid.2", "synthetic other"), ("mid.1", "synthetic edited")]);
    }

    #[test]
    fn persists_threads_and_messages_with_fresh_checkpoints_and_dedupes() {
        let dir = std::env::temp_dir().join(format!("messengpui-web-connector-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let account = "100000000000001";
        let mut store = InboxStore::open(&path, account).unwrap();
        let (threads, messages) = map_records(&[thread(42, 2, "Synthetic group"), Record::Message(message("mid.1", 42, Some("hi")))]);
        let mut sequence = 0;
        assert_eq!(persist(&mut store, account, &threads, &messages, &mut sequence), Ok(1));
        assert_eq!(persist(&mut store, account, &threads, &messages, &mut sequence), Ok(0));
        assert_eq!(store.thread_meta("42").unwrap().unwrap().name.as_deref(), Some("Synthetic group"));
        assert_eq!(store.message("mid.1").unwrap().unwrap().body, "hi");
        assert_eq!(persist(&mut store, "100000000000009", &threads, &[], &mut sequence), Err(("threads", "owner_mismatch")));
        drop(store);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sends_are_refused_in_read_only_sessions_and_bounded_otherwise() {
        let read_only = Shared::new(false);
        assert_eq!(read_only.queue_text(42, "synthetic"), None);
        let shared = Shared::new(true);
        assert_eq!(shared.queue_text(0, "synthetic"), None);
        assert_eq!(shared.queue_text(42, "   "), None);
        assert_eq!(shared.queue_text(42, &"x".repeat(MAX_TEXT_BYTES + 1)), None);
        for _ in 0..MAX_PENDING_SENDS { assert!(shared.queue_text(42, "synthetic").is_some()); }
        assert_eq!(shared.queue_text(42, "synthetic"), None);
        let status = shared.status_json();
        assert!(status.contains("\"state\":\"queued\"") && !status.contains("synthetic"));
    }

    #[test]
    fn plain_attachment_needs_matching_thread_and_direct_cdn_link() {
        use messenger_protocol::lightspeed::{AttachmentKind,AttachmentRef};
        let dir = std::env::temp_dir().join(format!("messengpui-plain-attachments-{}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"),"7").unwrap();
        let shared = Shared::new(false);
        let (meta,_) = map_records(&[thread(42,1,"fixture")]);
        store.upsert_threads("7", &meta).unwrap();
        let mut incoming = attachments::Incoming::default();
        for (thread, url, added) in [
            (43,"https://example.fbcdn.net/a",0),
            (42,"https://example.invalid/a",1),
            (42,"https://example.fbcdn.net/a",0),
            (42,"https://example.fbcdn.net/a",0),
        ] {
            let records = [Record::Message(message("m",42,None)),Record::Attachment(AttachmentRef { card: None, timestamp_ms: None, playable_ms: None,
                kind:AttachmentKind::Sticker,thread_key:Some(thread), message_id:"m".into(),
                url:Some(url.into()), mime:Some("image/webp".into()),
                index:None, attachment_id:None, filename:None, preview_url:None, fallback:None,
            })];
            assert!(!format!("{records:?}").contains(url));
            assert_eq!(incoming.apply_page(&shared,&mut store,"7",&records,&[],vec![], &mut 0).unwrap().0,added);
        }
        assert_eq!(store.message_detail("m").unwrap().kind,messenger_core::sqlite::inbox::MessageKind::Sticker);
        assert_eq!(lock(&shared.pictures).attachments.len(),1);
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn themed(key: i64, source: ThreadSource, color: Option<i64>) -> Record {
        let Record::Thread(mut row) = thread(key, 2, "synthetic") else { unreachable!() };
        row.source = source;
        row.outgoing_bubble_color = color;
        Record::Thread(row)
    }

    #[test]
    fn bubble_color_accepts_only_opaque_argb_and_never_returns_zero() {
        assert_eq!(Themes::bubble_color(0xFF12_34AB), Some(0xFF12_34ABu32 as i32));
        // The same color sign-extended from a 32-bit value.
        assert_eq!(Themes::bubble_color(0xFF12_34ABu32 as i32 as i64), Some(0xFF12_34ABu32 as i32));
        assert_eq!(Themes::bubble_color(0xFF00_0000), Some(0xFF00_0000u32 as i32), "opaque black is a color");
        for refused in [0, 1, 7, 0x12_34AB, 0x0012_34AB, 0x8012_34AB, 0x01_FF12_34AB, i64::MIN, i64::MAX] {
            assert_eq!(Themes::bubble_color(refused), None, "{refused:#x}");
        }
    }

    #[test]
    fn themes_keep_the_latest_color_and_clear_only_on_a_full_row() {
        let mut themes = Themes::default();
        let (first, second) = (0xFF11_2233, 0xFF44_5566);
        themes.update(&[themed(42, ThreadSource::DeleteThenInsert, Some(first)), themed(43, ThreadSource::DeleteThenInsert, Some(first))]);
        assert_eq!((themes.bubble(42), themes.bubble(43), themes.bubble(44)), (first as u32 as i32, first as u32 as i32, 0));
        themes.update(&[themed(42, ThreadSource::UpdateOrInsert, Some(second))]);
        assert_eq!(themes.bubble(42), second as u32 as i32);
        // An update row without a color says nothing; a replacement row without one clears it.
        themes.update(&[themed(42, ThreadSource::UpdateOrInsert, None)]);
        assert_eq!(themes.bubble(42), second as u32 as i32);
        themes.update(&[themed(42, ThreadSource::DeleteThenInsert, None), themed(43, ThreadSource::DeleteThenInsert, Some(5))]);
        assert_eq!((themes.bubble(42), themes.bubble(43)), (0, 0));
        // Not a thread, or no positive key.
        themes.update(&[Record::Message(message("m", 42, None)), themed(-1, ThreadSource::DeleteThenInsert, Some(first))]);
        assert_eq!(themes.bubble(-1), 0);
    }

    #[test]
    fn themes_are_stored_and_loaded_at_start() {
        let dir = std::env::temp_dir().join(format!("messengpui-themes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let account = "100000000000001";
        let mut store = InboxStore::open(&path, account).unwrap();
        let (a, b) = (0xFF11_2233u32 as i32, 0xFF44_5566u32 as i32);
        let mut first = Themes::default();
        first.update(&[themed(42, ThreadSource::DeleteThenInsert, Some(0xFF11_2233)), themed(43, ThreadSource::DeleteThenInsert, Some(0xFF44_5566))]);
        // The same color again queues nothing new.
        first.update(&[themed(42, ThreadSource::UpdateOrInsert, Some(0xFF11_2233))]);
        store.apply_themes(account, &first.take_pending()).unwrap();
        assert!(first.take_pending().is_empty());
        // A new launch answers before any record arrives.
        let mut next = Themes::default();
        next.load(store.stored_themes(account).unwrap());
        assert_eq!((next.bubble(42), next.bubble(43), next.bubble(44)), (a, b, 0));
        // A color from this launch beats the stored one; a full row without a color clears both memory and store.
        let mut fresh = Themes::default();
        fresh.update(&[themed(42, ThreadSource::UpdateOrInsert, Some(0xFF77_8899))]);
        fresh.load(store.stored_themes(account).unwrap());
        assert_eq!(fresh.bubble(42), 0xFF77_8899u32 as i32);
        next.update(&[themed(43, ThreadSource::DeleteThenInsert, None)]);
        assert_eq!(next.bubble(43), 0);
        store.apply_themes(account, &next.take_pending()).unwrap();
        let mut last = Themes::default();
        last.load(store.stored_themes(account).unwrap());
        assert_eq!((last.bubble(42), last.bubble(43)), (a, 0));
        // Values that are not opaque colors never load.
        let mut stranger = Themes::default();
        stranger.load(vec![("42".into(), 7), ("x".into(), a), ("-3".into(), a)]);
        assert!(stranger.bubbles.is_empty());
        drop(store);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_theme_is_remembered_with_the_colour_from_the_same_row() {
        let root = std::env::temp_dir().join(format!("theme-choices-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let mut store = InboxStore::open(&root.join("inbox"), "7").unwrap();
        let shared = Shared::new(false);
        let apply = |store: &mut InboxStore, theme, color| {
            let Record::Thread(mut row) = thread(42, 2, "Synthetic") else { unreachable!() };
            row.theme_id = theme;
            row.outgoing_bubble_color = color;
            lock(&shared.themes).update(&[Record::Thread(row)]);
            save_themes(&shared, store, "7");
        };
        apply(&mut store, Some(5), None);
        apply(&mut store, None, Some(0xFF11_2233));
        apply(&mut store, Some(5), Some(12));
        assert!(store.theme_choices("7").unwrap().is_empty());
        apply(&mut store, Some(5), Some(0xFF11_2233));
        apply(&mut store, Some(6), Some(0xFF44_5566));
        // A later chat of another theme does not forget an earlier one.
        assert_eq!(store.theme_choices("7").unwrap(),
            vec![(5, 0xFF11_2233u32 as i32), (6, 0xFF44_5566u32 as i32)]);
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn quick_emoji_updates_are_optional_scoped_durable_and_never_trigger_sending() {
        let root = std::env::temp_dir().join(format!("chat-emoji-{}",rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let db=root.join("db");
        let mut store=InboxStore::open(&db,"7").unwrap();
        let shared=Shared::new(true);
        let mut pages=attachments::Incoming::default();
        let mut sequence=0;
        let mut apply=|store:&mut InboxStore,choice:Option<Option<String>>| {
            let Record::Thread(mut data)=thread(42,1,"chat") else {unreachable!()};
            data.custom_emoji=choice;
            let records=[Record::Thread(data)];
            let (threads,messages)=map_records(&records);
            pages.apply_page(&shared,store,"7",&records,&threads,messages,&mut sequence).unwrap();
        };
        apply(&mut store,Some(Some("🌻".into())));
        let first=lock(&shared.status).appearance;
        apply(&mut store,None);
        apply(&mut store,Some(Some("unsupported".into())));
        apply(&mut store,Some(Some("🌻".into())));
        assert_eq!(lock(&shared.status).appearance,first);
        assert!(lock(&shared.outgoing).is_empty());
        assert!(!shared.status_json().contains("🌻"));
        drop(store);
        let mut store=InboxStore::open(&db,"7").unwrap();
        assert_eq!(store.stored_quick_emoji("7").unwrap(),vec![("42".into(),"🌻".into())]);
        assert!(store.stored_quick_emoji("8").is_err());
        assert!(store.apply_quick_emoji("8",&[("42".into(),None)]).is_err());
        assert!(store.apply_quick_emoji("7",&[("42".into(),Some("🌻".repeat(20)))]).is_err());
        apply(&mut store,Some(None));
        assert!(lock(&shared.status).appearance>first);
        assert!(store.stored_quick_emoji("7").unwrap().is_empty());
        assert!(lock(&shared.outgoing).is_empty());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_change_someone_makes_shows_without_the_chats_row() {
        let mut themes = Themes::default();
        themes.update(&[themed(42, ThreadSource::DeleteThenInsert, Some(0xFF11_2233))]);
        themes.take_pending();
        let theme = |color| Record::ThreadUpdate(ThreadUpdate::Theme { thread_key: 42, theme_id: 9, color });
        let emoji = |emoji: &str| Record::ThreadUpdate(ThreadUpdate::Emoji { thread_key: 42, emoji: emoji.into() });
        themes.ids_changed = false;
        themes.update(&[theme(Some(0xFF44_5566)), emoji("🌻")]);
        assert_eq!((themes.theme_id(42), themes.bubble(42), themes.ids_changed), (9, 0xFF44_5566u32 as i32, true));
        assert_eq!(themes.emoji.get(&42).map(String::as_str), Some("🌻"));
        assert_eq!(themes.take_pending().len(), 1);
        themes.update(&[emoji("not one"), emoji("")]);
        assert_eq!((themes.emoji.get(&42), themes.pending_emoji.get(&42)), (None, Some(&None)));

        let named = |name: &str| map_directory(&[Record::ThreadUpdate(ThreadUpdate::Nickname {
            thread_key: 42, contact_id: 7, name: name.into() })]).participants;
        let change = |name: Option<&str>| vec![ParticipantChange::Nickname {
            thread_id: "42".into(), contact_id: "7".into(), name: name.map(Into::into) }];
        assert_eq!((named("Bo"), named("")), (change(Some("Bo")), change(None)));
    }

    #[test]
    fn themes_are_bounded() {
        let mut themes = Themes::default();
        let color = Some(0xFF11_2233);
        for key in 1..=(Themes::LIMIT as i64 + 5) { themes.update(&[themed(key, ThreadSource::DeleteThenInsert, color)]); }
        assert_eq!(themes.bubbles.len(), Themes::LIMIT);
        assert_eq!(themes.bubble(Themes::LIMIT as i64 + 1), 0);
        themes.update(&[themed(1, ThreadSource::DeleteThenInsert, Some(0xFF44_5566))]);
        assert_eq!(themes.bubble(1), 0xFF44_5566u32 as i32);
    }

    #[test]
    fn sending_can_be_switched_live_and_stays_off_by_default() {
        let shared = Shared::new(false);
        assert!(!shared.sending_allowed());
        assert_eq!(shared.queue_text(42, "synthetic"), None);
        shared.set_sending_allowed(true);
        assert!(shared.queue_text(42, "synthetic").is_some());
        shared.set_sending_allowed(false);
        assert_eq!(shared.queue_text(42, "synthetic"), None);
    }

    #[test]
    fn appearance_refreshes_without_changing_messages_and_cannot_mix_group_peers() {
        let path = std::env::temp_dir().join(format!("appearance-{}", rand::random::<u64>()));
        std::fs::create_dir(&path).unwrap();
        let account = "7";
        let mut store = InboxStore::open(&path.join("db"),account).unwrap();
        let shared = Shared::new(false);
        let version = |id: i64| lock(&shared.pictures).version(&id.to_string());
        let change = || lock(&shared.status).appearance;
        let mut update = |records: &[Record]| {
            let (threads, _) = map_records(records);
            let directory = map_directory(records);
            let count = shared.save_metadata(&mut store, account, &directory, &threads).unwrap();
            shared.sync_appearance(&mut store, account, records, &threads, &directory, count != 0);
        };
        let photo = |id, name: &str| {
            let Record::Contact(mut c) = contact(id, Some("fixture")) else { unreachable!() };
            c.profile_picture_url = Some(format!("https://example.fbcdn.net/{name}.jpg"));
            Record::Contact(c)
        };
        update(&[thread(17, 15, ""), participant(17, 7), participant(17, 8),
                 thread(8, 16, ""), participant(8, 7), participant(8, 9), photo(8, "one"), photo(9, "other")]);
        let first = version(17);
        assert!(first > 0);
        assert_eq!(version(8), 0);
        let before = change();
        update(&[photo(8, "one"), participant(17, 8)]);
        assert_eq!(change(), before);
        update(&[photo(8, "two")]);
        assert_eq!(change(), before+1);
        assert_ne!(first, version(17));
        let second = version(17);
        update(&[themed(17, ThreadSource::UpdateOrInsert, Some(0xff112233))]);
        assert_eq!(change(), before+2);
        assert_eq!(version(17), second);
        assert_eq!(lock(&shared.status).messages, 0);
        assert!(!shared.status_json().contains("fbcdn"));
        update(&[participant(17, 9)]);
        assert_eq!(version(17), 0);
        update(&[Record::ParticipantRemoved { thread_key:17, contact_id:9 }]);
        assert_eq!(version(17), second);
        let mut restarted = Pictures::default();
        restarted.load(store.stored_pictures(account).unwrap());
        assert_eq!(restarted.version("17"), second);
        assert_eq!(restarted.version("8"), 0);
        drop(store);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn a_sender_is_found_by_contact_id_and_in_their_one_to_one_chats() {
        let link = |name: &str| format!("https://scontent-a.xx.fbcdn.net/{name}.jpg");
        let mut pictures = Pictures::default();
        pictures.contacts.insert(9, link("morgan"));
        pictures.threads.insert(9, link("plain chat with morgan"));
        pictures.threads.insert(8, link("plain chat with ada"));
        // Encrypted one-to-ones have their own IDs; a group has no single peer.
        pictures.threads.insert(500, link("sealed chat with sam"));
        pictures.threads.insert(600, link("group"));
        pictures.other.insert(500, 10);
        let named = |key: &str| pictures.named(key).cloned();
        assert_eq!(named("c:9"), Some(link("morgan")));
        assert_eq!(named("c:8"), Some(link("plain chat with ada")));
        assert_eq!(named("c:10"), Some(link("sealed chat with sam")));
        assert_eq!(named("9"), Some(link("plain chat with morgan")));
        assert_eq!(named("600"), Some(link("group")));
        for unknown in ["c:11", "c:600x", "c:-1", "c:", "c:09", "d:9"] {
            assert_eq!(named(unknown), None, "{unknown}");
            assert_eq!(pictures.version(unknown), 0);
        }
        // Each person has a stamp of their own, and the same link always has the same one.
        assert!(pictures.version("c:9") > 0);
        assert_ne!(pictures.version("c:9"), pictures.version("c:8"));
        assert_eq!(pictures.version("c:9"), pictures.version("c:9"));
        // A link the CDN refused is gone for the person too.
        pictures.expire(&link("morgan"));
        assert_eq!(pictures.named("c:9").cloned(), Some(link("plain chat with morgan")));
    }

    #[test]
    fn a_picture_keeps_its_version_when_its_link_is_signed_anew() {
        let version = |url: &str| {
            let mut pictures = Pictures::default();
            pictures.threads.insert(5, url.into());
            pictures.version("5")
        };
        let first = version("https://scontent-a.xx.fbcdn.net/v/t1/1_2_n.jpg?stp=c0_s100&_nc_gid=a&oh=1&oe=2");
        assert_eq!(first, version("https://scontent-b.xx.fbcdn.net/v/t1/1_2_n.jpg?stp=c0_s100&_nc_gid=b&oh=3&oe=4"));
        assert_ne!(first, version("https://scontent-a.xx.fbcdn.net/v/t1/1_3_n.jpg?stp=c0_s100&_nc_gid=a&oh=1&oe=2"));
        assert_ne!(first, version("https://scontent-a.xx.fbcdn.net/v/t1/1_2_n.jpg?stp=c0_s200&_nc_gid=a&oh=1&oe=2"));
        // Nothing but the query tells these apart.
        assert_ne!(version("https://scontent-a.xx.fbcdn.net/picture?id=1"), version("https://scontent-a.xx.fbcdn.net/picture?id=2"));
    }

    #[test]
    fn picture_links_are_stored_loaded_and_forgotten_when_refused() {
        let dir = std::env::temp_dir().join(format!("messengpui-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let account = "100000000000001";
        let mut store = InboxStore::open(&path, account).unwrap();
        let good = "https://scontent-a.xx.fbcdn.net/v/t1/a.jpg?oh=1";
        let mut first = Pictures::default();
        first.threads.insert(5, good.into());
        first.learned.insert((true, 5), PictureUpdate { owner: PictureOwner::Thread, id: "5".into(), url: good.into() });
        first.learned.insert((false, 9), PictureUpdate { owner: PictureOwner::Contact, id: "9".into(), url: "https://scontent-b.xx.fbcdn.net/b.jpg".into() });
        let (learned, _) = first.take_pending();
        store.upsert_pictures(account, &learned).unwrap();
        store.upsert_threads(account, &map_records(&[thread(7,1,"")]).0).unwrap();
        store.apply_participants(account, &[ParticipantChange::Add { thread_id: "7".into(), contact_id: account.into() },
            ParticipantChange::Add { thread_id: "7".into(), contact_id: "9".into() }]).unwrap();
        // A new launch has no records yet, and still finds the picture of a thread and of a one-to-one peer.
        let mut next = Pictures::default();
        next.load(store.stored_pictures(account).unwrap());
        assert_eq!(next.url(5).map(String::as_str), Some(good));
        assert_eq!(next.url(7).map(String::as_str), Some("https://scontent-b.xx.fbcdn.net/b.jpg"));
        assert!(next.url(8).is_none());
        // A refused link goes from memory and the store, and a fresh record with it is not stored again.
        next.expire(good);
        assert!(next.url(5).is_none());
        let (learned, forgotten) = next.take_pending();
        assert!(learned.is_empty());
        store.forget_pictures(account, &forgotten).unwrap();
        assert!(store.stored_pictures(account).unwrap().threads.is_empty());
        let mut reload = Pictures::default();
        reload.dead.insert(good.into());
        reload.load(StoredPictures { threads: vec![("5".into(), good.into())], ..Default::default() });
        assert!(reload.url(5).is_none());
        // Links outside the picture hosts never enter.
        let mut stranger = Pictures::default();
        stranger.load(StoredPictures { threads: vec![("5".into(), "https://evil.test/a.jpg".into())], ..Default::default() });
        assert!(stranger.url(5).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_cutover_without_new_metadata_blocks_plain_submissions_after_restart() {
        let dir=std::env::temp_dir().join(format!("messengpui-cutover-{}",rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let path=dir.join("inbox.sqlite");
        let account="7";
        let mut store=InboxStore::open(&path,account).unwrap();
        let (plain,_)=map_records(&[thread(22,1,"synthetic")]);
        let (cutover,_)=map_records(&[Record::ThreadMovedToEncrypted {thread_key:22}]);
        store.upsert_threads(account,&plain).unwrap();
        assert_eq!(send_kind(&path,account,"22"),SEND_PLAIN);
        store.upsert_threads(account,&cutover).unwrap();
        drop(store);
        let mut store=InboxStore::open_existing(&path,account).unwrap();
        assert_eq!(send_kind(&path,account,"22"),SEND_READ_ONLY);
        store.upsert_threads(account,&plain).unwrap();
        assert_eq!(send_kind(&path,account,"22"),SEND_READ_ONLY);
        let (encrypted,_)=map_records(&[thread(22,15,"synthetic")]);
        store.upsert_threads(account,&encrypted).unwrap();
        assert_eq!(store.thread_meta("22").unwrap().unwrap().kind,15);
        assert!(!super::plain::plain_thread(&store,account,"22"));
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn send_kind_tells_plain_encrypted_and_read_only_threads_apart() {
        use messenger_core::sqlite::inbox::ParticipantChange;
        let dir = std::env::temp_dir().join(format!("messengpui-one-to-one-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let account = "100000000000001";
        let mut store = InboxStore::open(&path, account).unwrap();
        let meta = |id: &str, encrypted: bool| ThreadMeta { thread_id: id.into(), name: None, kind: if id.starts_with('g') {16} else if encrypted {15} else if id=="12" {2} else {1}, encrypted,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads(account, &[meta("a", true), meta("11", false), meta("c", true), meta("12", false), meta("d", true), meta("e", true), meta("odd", false), meta("g", true), meta("g-left", true)]).unwrap();
        let add = |thread: &str, who: &str| ParticipantChange::Add { thread_id: thread.into(), contact_id: who.into() };
        store.apply_participants(account, &[add("a", account), add("a", "100000000000002"), add("11", account), add("11", "100000000000002"), add("12", account), add("12", "2"), add("12", "3"),
            add("c", account), add("c", "2"), add("c", "3"), add("d", account), add("e", "2"),
            add("g", account), add("g", "2"), add("g", "3"), add("g-left", "2"), add("g-left", "3")]).unwrap();
        drop(store);
        assert_eq!(send_kind(&path, account, "a"), SEND_ENCRYPTED);
        assert_eq!(send_kind(&path, account, "11"), SEND_PLAIN, "plain one-to-one");
        assert_eq!(send_kind(&path, account, "12"), SEND_PLAIN, "plain group");
        assert_eq!(send_kind(&path, account, "g"), SEND_ENCRYPTED, "encrypted group");
        assert_eq!(send_kind(&path, account, "g-left"), SEND_READ_ONLY, "encrypted group we left");
        assert_eq!(send_kind(&path, account, "c"), SEND_READ_ONLY, "a one-to-one chat with a third person");
        assert_eq!(send_kind(&path, account, "d"), SEND_ENCRYPTED, "the chat with ourselves");
        assert_eq!(send_kind(&path, account, "e"), SEND_READ_ONLY, "encrypted, alone, and not us");
        assert_eq!(send_kind(&path, account, "odd"), SEND_READ_ONLY, "plain but not a numeric key");
        assert_eq!(send_kind(&path, account, "missing"), SEND_READ_ONLY, "unknown");
        assert_eq!(send_kind(&path, "100000000000009", "11"), SEND_READ_ONLY, "another account's view");
        assert_eq!(send_kind(&dir.join("absent.sqlite"), account, "11"), SEND_READ_ONLY);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn status_json_is_content_free_and_bounded() {
        let mut status = Status::new();
        status.fail("logged_out", true);
        for request in 0..(MAX_TRACKED_SENDS as u64 + 5) { status.track_send(request, SendState::Confirmed); }
        let json: serde_json::Value = serde_json::from_str(&status.to_json()).unwrap();
        assert_eq!(json["phase"], "failed");
        assert_eq!(json["error"], "logged_out");
        assert_eq!(json["permanent"], true);
        assert_eq!(json["sends"].as_array().unwrap().len(), MAX_TRACKED_SENDS);
        assert_eq!(json["sends"][0]["request"], 5);
    }

    #[test]
    fn an_id_goes_to_the_next_send_of_its_own_thread_only() {
        let (one, two) = (new_send_id().unwrap(), new_send_id().unwrap());
        assert!(one > 0 && two > one);
        name_next_send(Some(one));
        assert_eq!(std::thread::spawn(take_send_id).join().unwrap(), None);
        assert_eq!((take_send_id(), take_send_id()), (Some(one), None));
        name_next_send(Some(two));
        name_next_send(Some(0));
        assert_eq!(take_send_id(), None);
    }

    #[test]
    fn an_unauthorized_close_is_tried_again_and_only_the_page_ends_a_session() {
        for (unauthorized, error) in [(true, "unauthorized"), (false, "connection_lost")] {
            let mut status = Status::new();
            status.disconnected(unauthorized);
            let json: serde_json::Value = serde_json::from_str(&status.to_json()).unwrap();
            assert_eq!((&json["phase"], &json["error"], &json["permanent"]),
                (&"disconnected".into(), &error.into(), &false.into()));
        }
        assert_eq!(connector_code(&ConnectorError::LoggedOut), ("logged_out", true));
    }

    #[test]
    fn error_details_are_distinct_bounded_and_cut_on_char_boundaries() {
        let mut status = Status::new();
        status.note_error("lightspeed payload: UnsupportedOpcode(9)");
        status.note_error("lightspeed payload: UnsupportedOpcode(9)");
        for index in 0..20 { status.note_error(&format!("stream: AckTimeout {index}")); }
        assert_eq!(status.protocol_errors, 22);
        assert_eq!(status.error_details.len(), MAX_ERROR_DETAILS);
        assert_eq!(status.error_details[0], "lightspeed payload: UnsupportedOpcode(9)");
        let mut long = Status::new();
        long.note_error(&"é".repeat(MAX_ERROR_DETAIL_BYTES));
        assert!(long.error_details[0].len() <= MAX_ERROR_DETAIL_BYTES);
        assert!(long.error_details[0].chars().all(|c| c == 'é'));
        long.synced_databases.push(95);
        let json: serde_json::Value = serde_json::from_str(&long.to_json()).unwrap();
        assert_eq!(json["synced_databases"][0], 95);
        assert_eq!(json["error_details"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn start_rejects_invalid_records_without_spawning() {
        assert_eq!(start(b"{\"schema\":1}", std::env::temp_dir().join("unused.sqlite"), false, None), 0);
        assert_eq!(start(b"not json", std::env::temp_dir().join("unused.sqlite"), false, Some(&[0; 32])), 0);
    }
}
