//! A plain chat's media, files and links from the server, for the shared media screen.
//!
//! **Unverified on a live account.** Java queues a command here; only the
//! socket thread sends it. The request is read only: it needs a live session
//! but not "Allow sending".
//!
//! - What an answer holds fills the screen and nothing else. It is never stored,
//!   so it cannot make a message, move a chat, or change what is unread,
//!   notified or known of the history. Entries and their links live in memory
//!   and go when the screen closes or the session ends.
//! - One visit at a time, one request at a time, at most [`MAX_REQUESTS`] a
//!   visit. A page is asked for only when Java calls.
//! - What the saved part of a list already shows is left out, and so is what
//!   was unsent, removed or cleared here.

use super::*;
use messenger_core::sqlite::inbox::{
    GALLERY_CHECK_MAX, GalleryTab, InboxReader, MAX_SEARCH_HITS, MessageKind, SearchHit,
};
use messenger_protocol::{gateway::media::MediaGroup, lightspeed::ThreadMediaPage};
use std::{collections::HashSet, mem, path::Path};

const MAX_WAIT: Duration = Duration::from_secs(30);
/// Local caps on one visit, not protocol limits.
const MAX_REQUESTS: usize = 20;
const MAX_ITEMS: usize = 1_000;
/// Strings before the entries of a result, and for each entry.
const HEADER: usize = 4;
const FIELDS: usize = 6;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Idle,
    Pending,
    Done,
    Failed,
    /// Not an unencrypted chat, so the server is not asked.
    Unsupported,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unsupported => "unsupported",
        }
    }
}

/// One message on one list.
struct Item {
    id: String,
    /// The message's time, or 0 when the answer did not say.
    at: i64,
    kind: MessageKind,
    /// A file's name.
    name: String,
    /// A link's address.
    url: String,
    saved: bool,
}

/// The paging of one of the three lists.
struct Tab {
    state: State,
    queued: bool,
    /// The oldest attachment received: its time and message.
    before: Option<(i64, String)>,
    /// There may be an older page.
    more: bool,
    /// Every attachment this list's requests have been given.
    seen: HashSet<(String, String)>,
    answers: usize,
    /// What the last answer held, without content.
    report: String,
}

impl Default for Tab {
    fn default() -> Self {
        Self {
            state: State::Idle,
            queued: false,
            before: None,
            more: true,
            seen: HashSet::new(),
            answers: 0,
            report: String::new(),
        }
    }
}

struct Visit {
    id: u64,
    thread: i64,
    tabs: [Tab; 3],
    /// What each list was given, in the order it came.
    items: [Vec<Item>; 3],
    sent: usize,
    open: Option<(usize, i64, Instant)>,
}

#[derive(Default)]
pub(crate) struct Requests {
    visit: Option<Visit>,
}

trait MediaGateway {
    fn attachments(
        &mut self,
        thread: i64,
        group: MediaGroup,
        before: Option<(i64, &str)>,
    ) -> Option<i64>;
}

impl MediaGateway for Connector {
    fn attachments(
        &mut self,
        thread: i64,
        group: MediaGroup,
        before: Option<(i64, &str)>,
    ) -> Option<i64> {
        self.fetch_thread_attachments(thread, group, before).ok()
    }
}

fn group(tab: usize) -> MediaGroup {
    [MediaGroup::Media, MediaGroup::Files, MediaGroup::Links][tab]
}

const LISTS: [GalleryTab; 3] = [GalleryTab::Media, GalleryTab::Files, GalleryTab::Links];

/// The lists a message of an answer belongs on.
fn entries(found: &attachments::Listed) -> impl Iterator<Item = (usize, Item)> + '_ {
    let at = found.at.unwrap_or(0);
    let entry = move |kind, name: String, url: String| Item {
        id: found.id.clone(),
        at,
        kind,
        name,
        url,
        saved: false,
    };
    let file = found.parts.first().and_then(|first| {
        let kind = MessageKind::from_code(first.kind?)?;
        let list = match kind {
            MessageKind::Image | MessageKind::Video | MessageKind::Gif => 0,
            MessageKind::Voice | MessageKind::Audio | MessageKind::Document => 1,
            _ => return None,
        };
        let name = first.filename.clone().unwrap_or_default();
        Some((list, entry(kind, name, String::new())))
    });
    let link = found
        .card
        .as_ref()
        .filter(|card| !card.url.is_empty())
        .map(|card| (2, entry(MessageKind::Text, String::new(), card.url.clone())));
    file.into_iter().chain(link)
}

/// Leave out what was unsent, removed or cleared here and note what is saved.
/// With `listed`, also leave out what the saved part of the list already shows.
fn sift(
    path: &Path,
    store: &mut InboxStore,
    account: &str,
    thread: i64,
    list: usize,
    items: Vec<Item>,
    listed: bool,
) -> Result<Vec<Item>, &'static str> {
    let thread = thread.to_string();
    let mut shown = HashSet::new();
    if listed {
        let ids: Vec<String> = items.iter().map(|item| item.id.clone()).collect();
        let mut reader = InboxReader::default();
        for ids in ids.chunks(GALLERY_CHECK_MAX) {
            let page = reader
                .gallery_current(path, account, &thread, LISTS[list], ids)
                .map_err(|error| error.code())?;
            shown.extend(page.items.into_iter().map(|item| item.id));
        }
    }
    let mut answers = Vec::with_capacity(items.len());
    for batch in items.chunks(MAX_SEARCH_HITS) {
        let asked: Vec<_> = batch.iter().map(|item| (item.id.as_str(), item.at)).collect();
        let _writer = inbox_write_lock();
        answers.extend(
            store
                .search_hits(account, &thread, &asked)
                .map_err(|error| error.code())?,
        );
    }
    Ok(items
        .into_iter()
        .zip(answers)
        .filter(|(item, answer)| *answer != SearchHit::Gone && !shown.contains(&item.id))
        .map(|(item, answer)| Item {
            saved: answer == SearchHit::Saved,
            ..item
        })
        .collect())
}

impl Shared {
    /// Start a visit of one chat's lists, replacing any earlier one. Nothing is
    /// sent until a list asks for a page.
    pub(crate) fn open_shared_media(&self, thread: &str) -> Option<u64> {
        let thread = plain::key(thread).filter(|_| self.live())?;
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        lock(&self.shared_media).visit = Some(Visit {
            id,
            thread,
            tabs: Default::default(),
            items: Default::default(),
            sent: 0,
            open: None,
        });
        lock(&self.pictures).attachments.release_held();
        Some(id)
    }

    /// Queue the next page of a list, or the one that failed. False when there
    /// is none to ask for, or a request of the visit is already open.
    pub(crate) fn queue_shared_media(&self, id: u64, list: usize) -> bool {
        if !self.live() {
            return false;
        }
        let mut requests = lock(&self.shared_media);
        let Some(visit) = requests.visit.as_mut().filter(|v| v.id == id) else {
            return false;
        };
        let busy = visit.open.is_some() || visit.tabs.iter().any(|tab| tab.queued);
        let spent = visit.sent >= MAX_REQUESTS;
        let Some(tab) = visit.tabs.get_mut(list) else {
            return false;
        };
        if busy || spent || !tab.more || tab.state == State::Unsupported {
            return false;
        }
        tab.queued = true;
        tab.state = State::Pending;
        true
    }

    /// The state of a list's paging, `1` when another page may be asked for, how
    /// many pages were answered and what the last one held (no content). Then
    /// six strings for each entry the server added to the list: message ID,
    /// time (0 when unknown), kind, `1` when the message is saved, file name
    /// and address.
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn shared_media_result(&self, id: u64, list: usize) -> Vec<String> {
        let requests = lock(&self.shared_media);
        let found = requests
            .visit
            .as_ref()
            .filter(|v| v.id == id)
            .and_then(|v| Some((v.sent, v.tabs.get(list)?, v.items.get(list)?)));
        let Some((sent, tab, items)) = found else {
            return vec![State::Failed.name().into(), "0".into(), "0".into(), String::new()];
        };
        let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
        let mut out = Vec::with_capacity(HEADER + items.len() * FIELDS);
        out.push(tab.state.name().to_owned());
        out.push(flag(tab.more && sent < MAX_REQUESTS && tab.state != State::Unsupported));
        out.push(tab.answers.to_string());
        out.push(tab.report.clone());
        for item in items {
            out.push(item.id.clone());
            out.push(item.at.to_string());
            out.push(item.kind.code().to_string());
            out.push(flag(item.saved));
            out.push(item.name.clone());
            out.push(item.url.clone());
        }
        out
    }

    /// The screen closed: forget everything about the visit.
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn close_shared_media(&self, id: u64) {
        let mut requests = lock(&self.shared_media);
        if requests.visit.take_if(|v| v.id == id).is_some() {
            drop(requests);
            lock(&self.pictures).attachments.release_held();
        }
    }

    pub(super) fn drain_shared_media(&self, connector: &mut Connector, store: &InboxStore) {
        self.dispatch_shared_media(connector, store, Instant::now());
    }

    fn dispatch_shared_media(
        &self,
        gateway: &mut impl MediaGateway,
        store: &InboxStore,
        now: Instant,
    ) {
        let (id, thread, list, before) = {
            let mut requests = lock(&self.shared_media);
            let Some(visit) = requests.visit.as_mut() else {
                return;
            };
            if let Some((list, _, until)) = visit.open
                && now >= until
            {
                visit.open = None;
                visit.tabs[list].state = State::Failed;
            }
            let Some(list) = visit.tabs.iter().position(|tab| tab.queued) else {
                return;
            };
            mem::take(&mut visit.tabs[list].queued);
            (visit.id, visit.thread, list, visit.tabs[list].before.clone())
        };
        // Java reads through the lock, so it is not held across these.
        let plain = match store.thread_meta(&thread.to_string()) {
            Ok(Some(meta)) if !meta.encrypted && matches!(meta.kind, 1 | 2) => Ok(()),
            Ok(_) => Err(State::Unsupported),
            Err(error) => {
                lock(&self.status).note_error(&format!("storage: shared media {}", error.code()));
                Err(State::Failed)
            }
        };
        let tried = plain.is_ok() && self.live();
        let sent = plain.and_then(|()| {
            tried
                .then(|| {
                    let before = before.as_ref().map(|(at, id)| (*at, id.as_str()));
                    gateway.attachments(thread, group(list), before)
                })
                .flatten()
                .ok_or(State::Failed)
        });
        let mut requests = lock(&self.shared_media);
        let Some(visit) = requests.visit.as_mut().filter(|v| v.id == id) else {
            return;
        };
        visit.sent += usize::from(tried);
        match sent {
            Ok(task) => visit.open = Some((list, task, now + MAX_WAIT)),
            Err(state) => visit.tabs[list].state = state,
        }
    }

    /// An answer. `None` when the request failed or what came could not be read.
    pub(super) fn shared_media_found(
        &self,
        task: i64,
        page: Option<ThreadMediaPage>,
        store: &mut InboxStore,
        account: &str,
    ) {
        let (id, thread, list, known) = {
            let mut requests = lock(&self.shared_media);
            let Some(visit) = requests.visit.as_mut() else {
                return;
            };
            let Some((list, ..)) = visit.open.filter(|open| open.1 == task) else {
                return;
            };
            visit.open = None;
            if page.is_none() {
                visit.tabs[list].state = State::Failed;
                return;
            }
            let known: [HashSet<String>; 3] =
                std::array::from_fn(|i| visit.items[i].iter().map(|item| item.id.clone()).collect());
            (visit.id, visit.thread, list, known)
        };
        let Some(page) = page else { return };
        let listed = attachments::listed(&page.rows, &page.buttons);
        let mut fresh: [Vec<Item>; 3] = Default::default();
        for found in &listed {
            for (on, item) in entries(found) {
                if !known[on].contains(&item.id) {
                    fresh[on].push(item);
                }
            }
        }
        let offered: usize = fresh.iter().map(Vec::len).sum();
        let mut kept: [Vec<Item>; 3] = Default::default();
        let mut failed = None;
        for (on, items) in fresh.into_iter().enumerate() {
            if items.is_empty() {
                continue;
            }
            let sifted = self
                .inbox
                .get()
                .ok_or("unavailable")
                .and_then(|(path, _)| sift(path, store, account, thread, on, items, true));
            match sifted {
                Ok(items) => kept[on] = items,
                Err(code) => failed = Some(code),
            }
        }
        if let Some(code) = failed {
            lock(&self.status).note_error(&format!("storage: shared media {code}"));
        }

        let mut requests = lock(&self.shared_media);
        let Some(visit) = requests.visit.as_mut().filter(|v| v.id == id) else {
            return;
        };
        let tab = &mut visit.tabs[list];
        if failed.is_some() {
            tab.state = State::Failed;
            return;
        }
        // The next page starts from the oldest attachment received. Another
        // page is worth asking for only when this one had something older or new.
        let mut new = false;
        let mut older = false;
        for row in &page.rows {
            let part = row
                .attachment_id
                .clone()
                .unwrap_or_else(|| row.index.map_or_else(String::new, |i| i.to_string()));
            let unseen = tab.seen.insert((row.message_id.clone(), part));
            new |= unseen;
            let Some(at) = row.timestamp_ms else { continue };
            let oldest = tab.before.as_ref().map(|(oldest, _)| *oldest);
            if oldest.is_none_or(|oldest| at < oldest) {
                older = true;
                tab.before = Some((at, row.message_id.clone()));
            } else if unseen && oldest == Some(at) {
                tab.before = Some((at, row.message_id.clone()));
            }
        }
        // Rows were never read on this list, so an answer in other words is no end: the screen says
        // that it could not load, and offers to try again.
        let unread = tab.seen.is_empty() && page.puzzling();
        tab.more = unread || new || older;
        tab.state = if unread { State::Failed } else { State::Done };
        tab.answers += 1;
        let added: usize = kept.iter().map(Vec::len).sum();
        tab.report = format!(
            "group={} procedures={} rows={} buttons={} other_chat={} unreadable={} strange={} entries={offered} added={added}",
            group(list) as u8,
            page.procedures.join(","),
            page.rows.len(),
            page.buttons.len(),
            page.other_chat,
            page.unreadable,
            page.strange,
        );
        let mut held = Vec::new();
        for (on, items) in kept.into_iter().enumerate() {
            let room = MAX_ITEMS.saturating_sub(visit.items.iter().map(Vec::len).sum());
            for item in items.into_iter().take(room) {
                if on != 2 {
                    held.push(item.id.clone());
                }
                visit.items[on].push(item);
            }
        }
        drop(requests);
        let mut pictures = lock(&self.pictures);
        let thread = thread.to_string();
        for found in listed {
            if !held.contains(&found.id) {
                continue;
            }
            for part in found.parts {
                pictures.attachments.hold((thread.clone(), found.id.clone()), part);
            }
        }
    }

    /// Something was unsent, removed or cleared: check the entries again. Call
    /// after it is stored.
    pub(super) fn recheck_shared_media(&self, store: &mut InboxStore, account: &str) {
        let (id, thread, items) = {
            let mut requests = lock(&self.shared_media);
            let Some(visit) = requests.visit.as_mut() else {
                return;
            };
            if visit.items.iter().all(Vec::is_empty) {
                return;
            }
            (visit.id, visit.thread, mem::take(&mut visit.items))
        };
        let Some((path, _)) = self.inbox.get() else {
            return;
        };
        let mut gone = Vec::new();
        let items = items.map(|items| {
            let ids: Vec<String> = items.iter().map(|item| item.id.clone()).collect();
            // Unreadable storage cannot vouch for any entry.
            let kept = sift(path, store, account, thread, 0, items, false).unwrap_or_default();
            let still: HashSet<&str> = kept.iter().map(|item| item.id.as_str()).collect();
            gone.extend(ids.into_iter().filter(|id| !still.contains(id.as_str())));
            kept
        });
        if let Some(visit) = lock(&self.shared_media).visit.as_mut().filter(|v| v.id == id) {
            visit.items = items;
        }
        let thread = thread.to_string();
        let mut pictures = lock(&self.pictures);
        for id in gone {
            pictures.attachments.forget(&thread, Some(&id));
        }
    }

    pub(super) fn observe_shared_media(
        &self,
        store: &mut InboxStore,
        account: &str,
        records: &[Record],
    ) {
        if records.iter().any(|record| {
            matches!(
                record,
                Record::MessageUnsent(_) | Record::MessageDeleted(_) | Record::ThreadDeleted { .. }
            )
        }) {
            self.recheck_shared_media(store, account);
        }
    }

    /// The session ended. What it listed goes with it.
    pub(super) fn finish_shared_media(&self) {
        lock(&self.shared_media).visit = None;
        lock(&self.pictures).attachments.release_held();
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use jni::{
        JNIEnv,
        objects::{JClass, JObject, JString},
        sys::{JNI_FALSE, JNI_TRUE, jboolean, jint, jlong, jobjectArray},
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// Returns a visit number, or 0 when the session cannot ask.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSharedMedia_openNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            shared.open_shared_media(&thread).map(|id| id as jlong)
        }))
        .ok()
        .flatten()
        .unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSharedMedia_moreNative(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        visit: jlong,
        list: jint,
    ) -> jboolean {
        catch_unwind(|| {
            super::super::session(handle as u64).is_some_and(|shared| {
                usize::try_from(list).is_ok_and(|list| shared.queue_shared_media(visit as u64, list))
            })
        })
        .map_or(JNI_FALSE, |queued| if queued { JNI_TRUE } else { JNI_FALSE })
    }

    /// Null when the session is gone. See [`super::Shared::shared_media_result`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSharedMedia_resultNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        visit: jlong,
        list: jint,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let values = shared.shared_media_result(visit as u64, usize::try_from(list).ok()?);
            let array = env
                .new_object_array(values.len() as i32, "java/lang/String", JObject::null())
                .ok()?;
            for (index, value) in values.iter().enumerate() {
                let text = env.auto_local(env.new_string(value).ok()?);
                env.set_object_array_element(&array, index as i32, &text)
                    .ok()?;
            }
            Some(array.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSharedMedia_closeNative(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        visit: jlong,
    ) {
        let _ = catch_unwind(|| {
            if let Some(shared) = super::super::session(handle as u64) {
                shared.close_shared_media(visit as u64);
            }
        });
    }
}

#[cfg(test)]
mod tests;
