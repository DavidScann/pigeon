//! Older messages of a plain chat and older chats, asked for while scrolling.
//!
//! **Unverified on a live account.** Java names what it shows; only the socket
//! thread sends. Every request is read only. One request for a chat is open at
//! a time, and it ends when its range arrives, when the server refuses it or
//! after a time limit. Nothing is asked for again without a new call from Java.
//!
//! Ranges of a chat are stored ([`messenger_core::sqlite::inbox::HistorySpan`]).
//! The ranges of the chat list last for one session, because every session
//! starts again from the newest chats.

use super::*;
use messenger_core::sqlite::inbox::{HistorySpan, MAX_HISTORY_SPANS, OlderHistory};
use messenger_protocol::lightspeed::RangeSource;

const MAX_WAIT: Duration = Duration::from_secs(30);
/// How soon a failed request can be made again.
const COOL_DOWN: Duration = Duration::from_secs(5);
const MAX_CHATS: usize = 32;
/// Folders of the chat list whose ranges are followed.
const MAX_FOLDERS: usize = 16;

/// What Java sees. The numbers are part of the JNI contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub(crate) enum Older {
    /// Offline, not a plain chat, or never asked for.
    Unavailable = 0,
    Loading = 1,
    /// A page arrived or was already stored: read the inbox again.
    Loaded = 2,
    /// Nothing older exists.
    Complete = 3,
    Failed = 4,
}

enum Stage {
    Queued,
    Waiting {
        task: i64,
        until: Instant,
        before_ms: i64,
        before_id: String,
    },
    Done(Older, Instant),
}

impl Stage {
    fn older(&self) -> Older {
        match self {
            Self::Queued | Self::Waiting { .. } => Older::Loading,
            Self::Done(older, _) => *older,
        }
    }

    fn accepts(&self, now: Instant) -> bool {
        match self {
            Self::Queued | Self::Waiting { .. } => false,
            Self::Done(older, at) => *older != Older::Failed || now >= *at + COOL_DOWN,
        }
    }
}

struct Chat {
    thread: i64,
    shown_ms: i64,
    stage: Stage,
}

/// How far one folder of the chat list is loaded.
struct Folder {
    min_ms: i64,
    min_thread: i64,
    more: bool,
    waiting: Option<Fetch>,
}

struct Fetch {
    task: i64,
    until: Instant,
    accepted: bool,
}

#[derive(Default)]
struct List {
    /// By sync group and parent thread key.
    folders: BTreeMap<(i64, i64), Folder>,
    wanted: Option<i64>,
    done: Option<(Older, Instant)>,
    progress: bool,
    failed: bool,
}

#[derive(Default)]
pub(crate) struct Requests {
    /// Oldest request first.
    chats: VecDeque<Chat>,
    list: List,
}

trait HistoryGateway {
    fn messages(&mut self, thread: i64, before_ms: i64, before_id: &str) -> Option<i64>;
    fn threads(&mut self, group: i64, parent: i64, thread: i64, before_ms: i64) -> Option<i64>;
}

impl HistoryGateway for Connector {
    fn messages(&mut self, thread: i64, before_ms: i64, before_id: &str) -> Option<i64> {
        self.fetch_older_messages(thread, before_ms, before_id).ok()
    }
    fn threads(&mut self, group: i64, parent: i64, thread: i64, before_ms: i64) -> Option<i64> {
        self.fetch_older_threads(group, parent, thread, before_ms).ok()
    }
}

impl List {
    fn state(&self) -> Older {
        if self.wanted.is_some() || self.folders.values().any(|f| f.waiting.is_some()) {
            Older::Loading
        } else {
            self.done.map_or(Older::Unavailable, |(older, _)| older)
        }
    }

    /// Record the result once no folder is waiting. Returns whether it changed.
    fn settle(&mut self, now: Instant) -> bool {
        if self.folders.values().any(|f| f.waiting.is_some()) {
            return false;
        }
        let older = if self.progress {
            Older::Loaded
        } else if self.failed {
            Older::Failed
        } else {
            Older::Complete
        };
        self.done = Some((older, now));
        true
    }

    /// Returns whether a waiting request ended.
    fn range(&mut self, key: (i64, i64), min: Option<(i64, i64)>, more: bool) -> bool {
        if !self.folders.contains_key(&key) && self.folders.len() >= MAX_FOLDERS {
            return false;
        }
        let Some((min_ms, min_thread)) = min.filter(|(ms, _)| *ms > 0) else {
            // An end without a position is only an answer about this folder.
            let Some(folder) = self.folders.get_mut(&key).filter(|_| !more) else {
                return false;
            };
            folder.more = false;
            return folder.waiting.take().is_some();
        };
        let folder = self.folders.entry(key).or_insert(Folder {
            min_ms: i64::MAX,
            min_thread: 0,
            more: true,
            waiting: None,
        });
        if min_ms > folder.min_ms {
            return false; // The newest page again.
        }
        // The server can keep claiming that there is more without moving.
        let moved = (min_ms, min_thread) != (folder.min_ms, folder.min_thread);
        let answered = folder.waiting.take().is_some();
        folder.more = more && (moved || !answered);
        (folder.min_ms, folder.min_thread) = (min_ms, min_thread);
        self.progress |= answered && moved;
        answered
    }
}

impl Shared {
    fn online(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && lock(&self.status).phase == Phase::Live
    }

    fn history_changed(&self) {
        lock(&self.status).history += 1;
    }

    /// Ask for messages before `shown_ms`, the oldest one on screen, or 0 when
    /// every stored one is shown.
    pub(crate) fn ask_older(&self, thread: &str, shown_ms: i64, now: Instant) -> Older {
        let Some(thread) = plain::key(thread).filter(|_| self.online()) else {
            return Older::Unavailable;
        };
        let mut history = lock(&self.history);
        let chats = &mut history.chats;
        if let Some(index) = chats.iter().position(|c| c.thread == thread) {
            if !chats[index].stage.accepts(now) {
                return chats[index].stage.older();
            }
            chats.remove(index);
        } else if chats.len() >= MAX_CHATS {
            // Forget the oldest finished one.
            let Some(index) = chats.iter().position(|c| matches!(c.stage, Stage::Done(..))) else {
                return Older::Failed;
            };
            chats.remove(index);
        }
        chats.push_back(Chat {
            thread,
            shown_ms: shown_ms.max(0),
            stage: Stage::Queued,
        });
        Older::Loading
    }

    pub(crate) fn older_state(&self, thread: &str) -> Older {
        let Some(thread) = plain::key(thread) else {
            return Older::Unavailable;
        };
        lock(&self.history)
            .chats
            .iter()
            .find(|c| c.thread == thread)
            .map_or(Older::Unavailable, |c| c.stage.older())
    }

    /// Ask for chats last active before `shown_ms`, that of the last one on
    /// screen, or 0 when every stored one is shown.
    pub(crate) fn ask_older_chats(&self, shown_ms: i64, now: Instant) -> Older {
        if !self.online() {
            return Older::Unavailable;
        }
        let list = &mut lock(&self.history).list;
        let cooling = |(older, at): (Older, Instant)| older == Older::Failed && now < at + COOL_DOWN;
        if list.state() != Older::Loading && !list.done.is_some_and(cooling) {
            list.wanted = Some(shown_ms.max(0));
        }
        list.state()
    }

    pub(crate) fn older_chats_state(&self) -> Older {
        lock(&self.history).list.state()
    }

    pub(super) fn drain_history(&self, connector: &mut Connector, store: &mut InboxStore, account: &str) {
        self.dispatch_history(connector, store, account, Instant::now());
    }

    fn dispatch_history(
        &self,
        gateway: &mut impl HistoryGateway,
        store: &mut InboxStore,
        account: &str,
        now: Instant,
    ) {
        let mut changed = false;
        let mut queued = Vec::new();
        for chat in &mut lock(&self.history).chats {
            match &chat.stage {
                Stage::Queued => queued.push((chat.thread, chat.shown_ms)),
                Stage::Waiting { until, .. } if now >= *until => {
                    chat.stage = Stage::Done(Older::Failed, now);
                    changed = true;
                }
                _ => {}
            }
        }
        for (thread, shown_ms) in queued {
            // Java reads the state through this lock, so it is not held here.
            let from = {
                let _writer = inbox_write_lock();
                store.older_history(account, &thread.to_string(), shown_ms)
            };
            let done = |older| Stage::Done(older, now);
            let stage = match from {
                Ok(OlderHistory::Before { timestamp_ms, id }) if self.online() => {
                    match gateway.messages(thread, timestamp_ms, &id) {
                        Some(task) => Stage::Waiting {
                            task,
                            until: now + MAX_WAIT,
                            before_ms: timestamp_ms,
                            before_id: id,
                        },
                        None => done(Older::Failed),
                    }
                }
                Ok(OlderHistory::Before { .. }) => done(Older::Failed),
                Ok(OlderHistory::Stored) => done(Older::Loaded),
                Ok(OlderHistory::Complete) => done(Older::Complete),
                Ok(OlderHistory::Unavailable) => done(Older::Unavailable),
                Err(error) => {
                    lock(&self.status).note_error(&format!("storage: history {}", error.code()));
                    done(Older::Failed)
                }
            };
            changed |= matches!(stage, Stage::Done(..));
            let mut history = lock(&self.history);
            if let Some(chat) = history.chats.iter_mut().find(|c| c.thread == thread) {
                chat.stage = stage;
            }
        }
        changed |= self.dispatch_list(gateway, now);
        if changed {
            self.history_changed();
        }
    }

    fn dispatch_list(&self, gateway: &mut impl HistoryGateway, now: Instant) -> bool {
        let online = self.online();
        let list = &mut lock(&self.history).list;
        let mut ended = false;
        for folder in list.folders.values_mut() {
            if let Some(fetch) = folder.waiting.take_if(|fetch| now >= fetch.until) {
                // Accepted, but no older position came: this folder has ended.
                folder.more &= !fetch.accepted;
                list.failed |= !fetch.accepted;
                ended = true;
            }
        }
        if let Some(shown_ms) = list.wanted.take() {
            (list.progress, list.failed) = (false, !online);
            if list.folders.is_empty() {
                list.done = Some((Older::Unavailable, now));
                return true;
            }
            for (&(group, parent), folder) in &mut list.folders {
                if !folder.more || !online {
                    continue;
                }
                if folder.min_ms < shown_ms {
                    // Chats down to the last one shown are already stored.
                    list.progress = true;
                    continue;
                }
                match gateway.threads(group, parent, folder.min_thread, folder.min_ms) {
                    Some(task) => {
                        folder.waiting = Some(Fetch { task, until: now + MAX_WAIT, accepted: false });
                    }
                    None => list.failed = true,
                }
            }
            ended = true;
        }
        ended && list.settle(now)
    }

    /// Record the ranges of one batch after its rows are stored.
    pub(super) fn observe_history(&self, store: &mut InboxStore, account: &str, records: &[Record]) {
        let now = Instant::now();
        let mut spans = Vec::new();
        let mut finished = Vec::new();
        let mut list_ended = false;
        {
            let mut history = lock(&self.history);
            for record in records {
                match record {
                    Record::MessageRange(range) if range.thread_key > 0 => {
                        let waiting = history.chats.iter().find_map(|c| match &c.stage {
                            Stage::Waiting { before_ms, before_id, .. }
                                if c.thread == range.thread_key
                                    && !finished.iter().any(|(thread, _)| *thread == c.thread) =>
                            {
                                Some((*before_ms, before_id.clone()))
                            }
                            _ => None,
                        });
                        let (span, older) = read_range(range, waiting);
                        spans.extend(span);
                        finished.extend(older.map(|older| (range.thread_key, older)));
                    }
                    Record::MessageRangeLimit(limit) => {
                        for chat in &history.chats {
                            if let Stage::Waiting { before_ms, before_id, .. } = &chat.stage
                                && chat.thread == limit.thread_key
                                && *before_ms == limit.timestamp_ms
                                && !finished.iter().any(|(thread, _)| *thread == chat.thread)
                            {
                                spans.push(end_at(chat.thread, *before_ms, before_id));
                                finished.push((chat.thread, Older::Complete));
                            }
                        }
                    }
                    Record::ThreadsRange(range) if range.source == RangeSource::SyncGroup => {
                        list_ended |= history.list.range(
                            (range.sync_group, range.parent_thread_key.unwrap_or(0)),
                            range.min_last_activity_ms.zip(range.min_thread_key),
                            range.has_more_before,
                        );
                    }
                    _ => {}
                }
            }
            list_ended = list_ended && history.list.settle(now);
        }
        let mut failed = false;
        for chunk in spans.chunks(MAX_HISTORY_SPANS) {
            let _writer = inbox_write_lock();
            if let Err(error) = store.save_history(account, chunk) {
                // The messages are stored. Only the position is lost.
                lock(&self.status).note_error(&format!("storage: history {}", error.code()));
                failed = true;
            }
        }
        if finished.is_empty() && !list_ended {
            return;
        }
        {
            let mut history = lock(&self.history);
            for (thread, older) in finished {
                if let Some(chat) = history.chats.iter_mut().find(|c| c.thread == thread) {
                    chat.stage = Stage::Done(if failed { Older::Failed } else { older }, now);
                }
            }
        }
        self.history_changed();
    }

    /// The task ended. An accepted one still waits for its range, which may
    /// follow on the sync stream.
    pub(super) fn history_answered(&self, task: i64, accepted: bool) {
        let now = Instant::now();
        let changed = {
            let mut history = lock(&self.history);
            let Requests { chats, list } = &mut *history;
            let mut changed = false;
            for chat in chats {
                if !accepted && matches!(chat.stage, Stage::Waiting { task: id, .. } if id == task) {
                    chat.stage = Stage::Done(Older::Failed, now);
                    changed = true;
                }
            }
            let mut ended = false;
            for folder in list.folders.values_mut() {
                let Some(fetch) = folder.waiting.as_mut().filter(|f| f.task == task) else {
                    continue;
                };
                fetch.accepted = accepted;
                if !accepted {
                    folder.waiting = None;
                    list.failed = true;
                    ended = true;
                }
            }
            changed | (ended && list.settle(now))
        };
        if changed {
            self.history_changed();
        }
    }

    /// The session ended: retire whatever is waiting.
    pub(super) fn finish_history(&self) {
        let now = Instant::now();
        let mut history = lock(&self.history);
        for chat in &mut history.chats {
            if chat.stage.older() == Older::Loading {
                chat.stage = Stage::Done(Older::Failed, now);
            }
        }
        if history.list.state() == Older::Loading {
            history.list = List { done: Some((Older::Failed, now)), ..List::default() };
        }
        drop(history);
        self.history_changed();
    }
}

fn end_at(thread: i64, ms: i64, id: &str) -> HistorySpan {
    HistorySpan { thread: thread.to_string(), min_ms: ms, min_id: id.to_owned(), max_ms: ms, more: false }
}

/// The stretch to store, and the result when the range answers the open
/// request, which started at `waiting`.
fn read_range(
    range: &messenger_protocol::lightspeed::MessageRange,
    waiting: Option<(i64, String)>,
) -> (Option<HistorySpan>, Option<Older>) {
    let bottom = range
        .min_timestamp_ms
        .zip(range.min_message_id.as_deref())
        .filter(|(ms, id)| *ms > 0 && !id.is_empty() && id.len() <= 512);
    let Some((min_ms, min_id)) = bottom else {
        // An empty page. With nothing before it, the chat starts at the reference.
        return match waiting {
            Some((ms, id)) if !range.has_more_before && range.min_timestamp_ms.unwrap_or(0) <= 0 => {
                (Some(end_at(range.thread_key, ms, &id)), Some(Older::Complete))
            }
            _ => (None, None),
        };
    };
    let mut span = HistorySpan {
        thread: range.thread_key.to_string(),
        min_ms,
        min_id: min_id.to_owned(),
        max_ms: range.max_timestamp_ms.unwrap_or(min_ms).max(min_ms),
        more: range.has_more_before,
    };
    let Some((before_ms, _)) = waiting.filter(|(before_ms, _)| span.max_ms <= *before_ms) else {
        return (Some(span), None);
    };
    // The page was requested from here, so nothing lies between.
    span.max_ms = before_ms;
    let older = if !span.more && min_ms >= before_ms {
        Older::Complete
    } else if min_ms >= before_ms {
        Older::Failed // It did not move: asking again would repeat this page.
    } else {
        Older::Loaded
    };
    (Some(span), Some(older))
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::Older;
    use jni::{
        JNIEnv,
        objects::{JClass, JString},
        sys::{jint, jlong},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        time::Instant,
    };

    fn guarded(read: impl FnOnce() -> Option<Older>) -> jint {
        catch_unwind(AssertUnwindSafe(read)).ok().flatten().unwrap_or(Older::Unavailable) as jint
    }

    /// Queue a request unless one is open, and return the state.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_askNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>, shown_ms: jlong,
    ) -> jint {
        guarded(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            Some(shared.ask_older(&thread, shown_ms, Instant::now()))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_stateNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, thread: JString<'_>,
    ) -> jint {
        guarded(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            Some(shared.older_state(&thread))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_askChatsNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, shown_ms: jlong,
    ) -> jint {
        guarded(|| Some(super::super::session(handle as u64)?.ask_older_chats(shown_ms, Instant::now())))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_chatsStateNative(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jint {
        guarded(|| Some(super::super::session(handle as u64)?.older_chats_state()))
    }
}

#[cfg(test)]
mod tests;
