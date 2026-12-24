//! Searching one unencrypted chat, or all of them, on the server, on the running session.
//!
//! Java queues a command here; only the
//! socket thread sends it. The request is read only: it needs a live session
//! but not "Allow sending", and nothing else is sent with it.
//!
//! - Only the newest search is kept, so an answer to an earlier one is dropped.
//! - One page is open at a time. A failed one is asked for again only when Java
//!   calls again.
//! - Queries, snippets and names live in memory only, stay out of the status
//!   JSON, logs and `Debug`, and go when the search is closed or the session
//!   ends.

use super::*;
use messenger_core::sqlite::inbox::SearchHit;
use messenger_protocol::{
    gateway::search::valid_query,
    lightspeed::{ChatHits, MessageHit, MessageSearchPage},
};
use std::{collections::HashSet, mem};

const MAX_WAIT: Duration = Duration::from_secs(30);
/// Local caps on one search, not protocol limits.
const MAX_PAGES: usize = 20;
const MAX_HITS: usize = messenger_core::sqlite::inbox::MAX_SEARCH_HITS;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    Done,
    Failed,
    /// Not an unencrypted chat, so the server is not asked.
    Unsupported,
}

impl State {
    fn name(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unsupported => "unsupported",
        }
    }
}

struct Found {
    hit: MessageHit,
    saved: bool,
}

struct Search {
    id: u64,
    /// `None` for all chats.
    thread: Option<i64>,
    query: Zeroizing<String>,
    /// Where the next page starts. `None` before the first one and after the last.
    cursor: Option<String>,
    /// A page is waiting for the socket thread.
    queued: bool,
    task: Option<(i64, Instant)>,
    state: State,
    hits: Vec<Found>,
    /// In place of `hits` when all chats are searched.
    chats: Vec<ChatHits>,
    /// Every message or chat ID the server has named, shown or not.
    seen: HashSet<String>,
    pages: usize,
}

#[derive(Default)]
pub(crate) struct Requests {
    search: Option<Search>,
}

trait SearchGateway {
    fn search(
        &mut self,
        thread: Option<i64>,
        query: &str,
        cursor: Option<&str>,
    ) -> Option<i64>;
}

impl SearchGateway for Connector {
    fn search(
        &mut self,
        thread: Option<i64>,
        query: &str,
        cursor: Option<&str>,
    ) -> Option<i64> {
        self.search_messages(thread, query, cursor).ok()
    }
}

/// The hits that may still be shown, with whether each is saved here.
fn check(
    store: &mut InboxStore,
    account: &str,
    thread: i64,
    hits: impl IntoIterator<Item = MessageHit>,
) -> Result<Vec<Found>, &'static str> {
    let hits: Vec<MessageHit> = hits.into_iter().collect();
    let asked: Vec<_> = hits
        .iter()
        .map(|hit| (hit.message_id.as_str(), hit.timestamp_ms))
        .collect();
    let answers = {
        let _writer = inbox_write_lock();
        store
            .search_hits(account, &thread.to_string(), &asked)
            .map_err(|error| error.code())?
    };
    Ok(hits
        .into_iter()
        .zip(answers)
        .filter(|(_, answer)| *answer != SearchHit::Gone)
        .map(|(hit, answer)| Found {
            hit,
            saved: answer == SearchHit::Saved,
        })
        .collect())
}

/// The chats that are saved here and still have something to show. A single match that is saved is
/// the phone's own to find, and one that is gone is not shown.
fn check_chats(store: &mut InboxStore, account: &str, chats: Vec<ChatHits>) -> Result<Vec<ChatHits>, &'static str> {
    let mut kept = Vec::new();
    for chat in chats {
        let thread = chat.thread_key.to_string();
        let known = store.thread_meta(&thread).map_err(|error| error.code())?.is_some_and(|meta| !meta.encrypted);
        let shown = known && match &chat.only {
            None => true,
            Some((id, _)) => {
                let _writer = inbox_write_lock();
                store.search_hits(account, &thread, &[(id, chat.timestamp_ms)]).map_err(|error| error.code())?
                    == [SearchHit::Unsaved]
            }
        };
        if shown {
            kept.push(chat);
        }
    }
    Ok(kept)
}

impl Shared {
    /// Queue a search of one chat, or of all when `thread` is empty, replacing any earlier one. `None` when the
    /// session is not online or the request cannot be made.
    pub(crate) fn queue_message_search(&self, thread: &str, query: &str) -> Option<u64> {
        let query = query.trim();
        let thread = if thread.is_empty() { None } else { Some(plain::key(thread)?) };
        if !valid_query(query) || !self.live() {
            return None;
        }
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        lock(&self.message_search).search = Some(Search {
            id,
            thread,
            query: Zeroizing::new(query.to_owned()),
            cursor: None,
            queued: true,
            task: None,
            state: State::Pending,
            hits: Vec::new(),
            chats: Vec::new(),
            seen: HashSet::new(),
            pages: 0,
        });
        Some(id)
    }

    /// Queue the next page, or the one that failed. False when there is none
    /// to ask for or one is already open.
    pub(crate) fn queue_message_search_more(&self, id: u64) -> bool {
        if !self.live() {
            return false;
        }
        let mut requests = lock(&self.message_search);
        let Some(search) = requests.search.as_mut().filter(|s| {
            s.id == id && s.cursor.is_some() && matches!(s.state, State::Done | State::Failed)
        }) else {
            return false;
        };
        search.queued = true;
        search.state = State::Pending;
        true
    }

    /// `None` while a page is pending. Otherwise the state, `1` when the server
    /// has more, then five strings for each match: message ID, time, sender
    /// name (empty when unknown), snippet and `1` when the message is saved. When
    /// all chats were searched: chat ID, time, chat name, the text of its only
    /// match or nothing, and the number of matches.
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn message_search_result(&self, id: u64) -> Option<Vec<String>> {
        let requests = lock(&self.message_search);
        let Some(search) = requests.search.as_ref().filter(|s| s.id == id) else {
            return Some(vec![State::Failed.name().into(), "0".into()]);
        };
        if search.state == State::Pending {
            return None;
        }
        let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
        let mut out = vec![search.state.name().to_owned(), flag(search.cursor.is_some())];
        for found in &search.hits {
            out.push(found.hit.message_id.clone());
            out.push(found.hit.timestamp_ms.to_string());
            out.push(found.hit.sender.clone().unwrap_or_default());
            out.push(found.hit.snippet.clone());
            out.push(flag(found.saved));
        }
        for chat in &search.chats {
            out.push(chat.thread_key.to_string());
            out.push(chat.timestamp_ms.to_string());
            out.push(chat.name.clone().unwrap_or_default());
            out.push(chat.only.as_ref().map(|(_, text)| text.clone()).unwrap_or_default());
            out.push(chat.count.to_string());
        }
        Some(out)
    }

    /// The search screen closed: forget everything about it.
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn close_message_search(&self, id: u64) {
        let mut requests = lock(&self.message_search);
        requests.search.take_if(|s| s.id == id);
    }

    pub(super) fn drain_message_search(&self, connector: &mut Connector, store: &InboxStore) {
        self.dispatch_message_search(connector, store, Instant::now());
    }

    fn dispatch_message_search(
        &self,
        gateway: &mut impl SearchGateway,
        store: &InboxStore,
        now: Instant,
    ) {
        let (id, thread, query, cursor) = {
            let mut requests = lock(&self.message_search);
            let Some(search) = requests.search.as_mut() else {
                return;
            };
            if search.task.is_some_and(|(_, until)| now >= until) {
                search.task = None;
                search.state = State::Failed;
            }
            if !mem::take(&mut search.queued) {
                return;
            }
            (search.id, search.thread, search.query.clone(), search.cursor.clone())
        };
        // Java reads through the lock, so it is not held across these.
        let allowed = match thread.map_or(Ok(None), |thread| store.thread_meta(&thread.to_string())) {
            Ok(None) if thread.is_none() => Ok(()),
            Ok(Some(meta)) if !meta.encrypted && matches!(meta.kind, 1 | 2) => Ok(()),
            Ok(_) => Err(State::Unsupported),
            Err(error) => {
                lock(&self.status).note_error(&format!("storage: search {}", error.code()));
                Err(State::Failed)
            }
        };
        let sent = allowed.and_then(|()| {
            self.live()
                .then(|| gateway.search(thread, &query, cursor.as_deref()))
                .flatten()
                .ok_or(State::Failed)
        });
        if let Some(search) = lock(&self.message_search).search.as_mut().filter(|s| s.id == id) {
            match sent {
                Ok(task) => search.task = Some((task, now + MAX_WAIT)),
                Err(state) => search.state = state,
            }
        }
    }

    pub(super) fn messages_found(
        &self,
        task: i64,
        page: Option<MessageSearchPage>,
        store: &mut InboxStore,
        account: &str,
    ) {
        if let Some(page) = &page
            && page.unreadable + page.unrelated > 0
        {
            // Counts only, so a wrong column guess shows up on a live account.
            lock(&self.status).note_error(&format!(
                "message search: {} unreadable and {} unrelated rows ignored",
                page.unreadable, page.unrelated
            ));
        }
        let current = |s: &&mut Search| s.task.is_some_and(|(id, _)| id == task);
        let (id, thread, fresh, chats, next) = {
            let mut requests = lock(&self.message_search);
            let Some(search) = requests.search.as_mut().filter(current) else {
                return;
            };
            search.task = None;
            let Some(page) = page.filter(MessageSearchPage::answered) else {
                search.state = State::Failed;
                return;
            };
            let fresh: Vec<MessageHit> = page
                .hits
                .into_iter()
                .filter(|hit| search.seen.insert(hit.message_id.clone()))
                .collect();
            let chats: Vec<ChatHits> = page
                .chats
                .into_iter()
                .filter(|chat| search.seen.insert(chat.thread_key.to_string()))
                .collect();
            search.pages += 1;
            // A server that claims more without moving, or adds nothing, would
            // be asked forever by a list that stays short.
            let next = page.next_cursor.filter(|next| {
                (!fresh.is_empty() || !chats.is_empty())
                    && search.cursor.as_ref() != Some(next)
                    && search.pages < MAX_PAGES
                    && search.seen.len() < MAX_HITS
            });
            (search.id, search.thread, fresh, chats, next)
        };
        let checked = match thread {
            Some(thread) => check(store, account, thread, fresh).map(|found| (found, Vec::new())),
            None => check_chats(store, account, chats).map(|chats| (Vec::new(), chats)),
        };
        let mut requests = lock(&self.message_search);
        let Some(search) = requests.search.as_mut().filter(|s| s.id == id) else {
            return;
        };
        match checked {
            Ok((found, chats)) => {
                let room = MAX_HITS.saturating_sub(search.hits.len());
                search.hits.extend(found.into_iter().take(room));
                search.chats.extend(chats);
                search.cursor = next;
                search.state = State::Done;
            }
            Err(code) => {
                lock(&self.status).note_error(&format!("storage: search {code}"));
                search.state = State::Failed;
            }
        }
    }

    /// Something was unsent, removed or cleared: look the matches up again so
    /// that a snippet does not outlive its message. Call after it is stored.
    pub(super) fn recheck_message_search(&self, store: &mut InboxStore, account: &str) {
        let (id, thread, hits, chats) = {
            let mut requests = lock(&self.message_search);
            let Some(search) = requests.search.as_mut().filter(|s| !s.hits.is_empty() || !s.chats.is_empty()) else {
                return;
            };
            let hits: Vec<MessageHit> = search.hits.iter().map(|f| f.hit.clone()).collect();
            (search.id, search.thread, hits, search.chats.clone())
        };
        // Unreadable storage cannot vouch for any snippet.
        let checked = thread.and_then(|thread| check(store, account, thread, hits).ok()).unwrap_or_default();
        let chats = check_chats(store, account, chats).unwrap_or_default();
        if let Some(search) = lock(&self.message_search).search.as_mut().filter(|s| s.id == id) {
            search.hits = checked;
            search.chats = chats;
        }
    }

    pub(super) fn observe_message_search(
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
            self.recheck_message_search(store, account);
        }
    }

    /// The session ended. Its snippets go with it.
    pub(super) fn finish_message_search(&self) {
        lock(&self.message_search).search = None;
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use jni::{
        JNIEnv,
        objects::{JClass, JObject, JString},
        sys::{JNI_FALSE, JNI_TRUE, jboolean, jlong, jobjectArray},
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// Returns a search number, or 0 when the session cannot search.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSearch_searchNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        query: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            let query = crate::inbox_jni::read_text(&mut env, &query, 1_024).ok()?;
            shared
                .queue_message_search(&thread, &query)
                .map(|id| id as jlong)
        }))
        .ok()
        .flatten()
        .unwrap_or(0)
    }

    /// Null while pending. See [`super::Shared::message_search_result`].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSearch_resultNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        search: jlong,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let values = match super::super::session(handle as u64) {
                Some(shared) => shared.message_search_result(search as u64)?,
                None => vec!["failed".to_owned(), "0".to_owned()],
            };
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
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSearch_moreNative(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        search: jlong,
    ) -> jboolean {
        catch_unwind(|| {
            super::super::session(handle as u64)
                .is_some_and(|shared| shared.queue_message_search_more(search as u64))
        })
        .map_or(JNI_FALSE, |queued| if queued { JNI_TRUE } else { JNI_FALSE })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeSearch_closeNative(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        search: jlong,
    ) {
        let _ = catch_unwind(|| {
            if let Some(shared) = super::super::session(handle as u64) {
                shared.close_message_search(search as u64);
            }
        });
    }
}

#[cfg(test)]
mod tests;
