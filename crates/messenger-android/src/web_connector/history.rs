//! Older messages of a plain chat and older chats, asked for while scrolling.
//!
//! **Unverified on a live account.** Java names what it shows; only the socket
//! thread sends. Every request is read only. One request for a chat is open at
//! a time, and it ends when its range arrives, when the server refuses it or
//! after a time limit. A new mailbox head can also queue a bounded catch-up
//! to the last known message, including while the initial sync is running.
//!
//! Ranges of a chat are stored ([`messenger_core::sqlite::inbox::HistorySpan`]).
//! The ranges of the chat list last for one session, because every session
//! starts again from the newest chats.

use super::*;
use messenger_core::sqlite::inbox::{HistorySpan, MAX_HISTORY_SPANS, OlderHistory};
use messenger_protocol::lightspeed::RangeSource;

mod around;
mod lookups;

const MAX_WAIT: Duration = Duration::from_secs(30);
/// How soon a failed request can be made again.
const COOL_DOWN: Duration = Duration::from_secs(5);
const MAX_CHATS: usize = 32;
/// Limit background backfill after a long absence. Scrolling can continue it.
const MAX_CATCH_UP_PAGES: u8 = 8;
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
    /// The screen has not reached the end of the stored stretch yet.
    Stored = 5,
}

/// The state, and the time of the oldest message that follows on from the
/// newest without a hole, or 0. Rows below that time may have a hole above.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Progress(pub(crate) Older, pub(crate) i64);

enum Stage {
    Queued,
    Waiting {
        task: i64,
        until: Instant,
        before_ms: i64,
        before_id: String,
    },
    Done(Older, Instant, i64),
}

impl Stage {
    fn older(&self) -> Older {
        self.progress().0
    }

    fn progress(&self) -> Progress {
        match self {
            Self::Queued => Progress(Older::Loading, 0),
            Self::Waiting { before_ms, .. } => Progress(Older::Loading, *before_ms),
            Self::Done(older, _, floor_ms) => Progress(*older, *floor_ms),
        }
    }

    fn accepts(&self, now: Instant) -> bool {
        match self {
            Self::Queued | Self::Waiting { .. } => false,
            Self::Done(older, at, _) => *older != Older::Failed || now >= *at + COOL_DOWN,
        }
    }
}

struct Chat {
    thread: i64,
    shown_ms: i64,
    stage: Stage,
    gap: Option<Gap>,
}

struct Gap {
    through_ms: i64,
    pages_left: u8,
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
    lookups: lookups::Lookups,
    around: Option<around::Around>,
}

trait HistoryGateway {
    fn messages(&mut self, thread: i64, before_ms: i64, before_id: &str) -> Option<i64>;
    fn messages_after(&mut self, thread: i64, after_ms: i64, after_id: &str) -> Option<i64>;
    fn threads(&mut self, group: i64, parent: i64, thread: i64, before_ms: i64) -> Option<i64>;
}

impl HistoryGateway for Connector {
    fn messages(&mut self, thread: i64, before_ms: i64, before_id: &str) -> Option<i64> {
        self.fetch_older_messages(thread, before_ms, before_id).ok()
    }
    fn messages_after(&mut self, thread: i64, after_ms: i64, after_id: &str) -> Option<i64> {
        self.fetch_newer_messages(thread, after_ms, after_id).ok()
    }
    fn threads(&mut self, group: i64, parent: i64, thread: i64, before_ms: i64) -> Option<i64> {
        self.fetch_older_threads(group, parent, thread, before_ms)
            .ok()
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

/// A mailbox snapshot can contain only the last row of a burst. If its
/// range starts after our saved head, fetch the adjoining page through the
/// normal history queue. Repeated snapshots and older pages do no work.
/// The chat with the newest message is asked for first.
pub(super) fn new_heads(store: &InboxStore, account: &str, records: &[Record], initial: bool) -> Vec<(i64, i64)> {
    if !initial && !records.iter().any(|r| matches!(r, Record::SyncStart(start) if start.database_id == 1)) {
        return Vec::new();
    }
    let mut gaps: Vec<_> = records.iter().filter_map(|record| {
        let Record::MessageRange(range) = record else { return None };
        if !range.has_more_before || range.has_more_after || range.thread_key <= 0 { return None; }
        let min = range.min_timestamp_ms?;
        if min <= 0 || range.min_message_id.as_ref().is_none_or(|id| id.is_empty() || id.len() > 512) {
            return None;
        }
        let thread = range.thread_key.to_string();
        if !plain::plain_thread(store, account, &thread) { return None; }
        let page = store.history_page(account, &thread, None, 1).ok()?;
        let previous = i64::try_from(page.messages.first()?.timestamp_ms).ok()?;
        (previous > 0 && previous < min)
            .then_some((range.max_timestamp_ms.unwrap_or(min), (range.thread_key, previous)))
    }).collect();
    gaps.sort_by_key(|(newest, _)| std::cmp::Reverse(*newest));
    gaps.into_iter().map(|(_, gap)| gap).take(MAX_CHATS).collect()
}

impl Shared {
    pub(super) fn history_changed(&self) {
        lock(&self.status).history += 1;
    }

    /// Ask for messages before `shown_ms`, the oldest one on screen, or 0 when
    /// every stored one is shown. `i64::MAX` only looks where the hole is.
    pub(crate) fn ask_older(&self, thread: &str, shown_ms: i64, now: Instant) -> Progress {
        let Some(thread) = plain::key(thread).filter(|_| self.live()) else {
            return Progress(Older::Unavailable, 0);
        };
        self.ask_new_pins(&thread.to_string());
        self.queue_history(thread, shown_ms.max(0), None, now)
    }

    /// The newest page often arrives before all three subscriptions have
    /// finished syncing. Keep its gap until the connection can issue reads.
    pub(super) fn catch_up(&self, gaps: &[(i64, i64)], now: Instant) {
        for &(thread, through_ms) in gaps {
            let gap = Gap { through_ms, pages_left: MAX_CATCH_UP_PAGES };
            // older_history returns Stored once the joined span reaches the old head.
            self.queue_history(thread, through_ms.saturating_add(1), Some(gap), now);
        }
    }

    fn queue_history(&self, thread: i64, shown_ms: i64, gap: Option<Gap>, now: Instant) -> Progress {
        let mut history = lock(&self.history);
        let chats = &mut history.chats;
        if let Some(index) = chats.iter().position(|c| c.thread == thread) {
            let chat = &mut chats[index];
            if !chat.stage.accepts(now) {
                if let Some(new) = gap && !matches!(chat.stage, Stage::Done(..)) {
                    // An overlapping snapshot cannot displace the earlier goal,
                    // start a second request or refill the automatic page budget.
                    if let Some(old) = &mut chat.gap {
                        old.through_ms = old.through_ms.min(new.through_ms);
                    } else {
                        chat.gap = Some(new);
                    }
                    chat.shown_ms = chat.shown_ms.min(shown_ms);
                }
                return chat.stage.progress();
            }
            chats.remove(index);
        } else if chats.len() >= MAX_CHATS {
            // Forget the oldest finished one.
            let Some(index) = chats
                .iter()
                .position(|c| matches!(c.stage, Stage::Done(..)))
            else {
                return Progress(Older::Failed, 0);
            };
            chats.remove(index);
        }
        chats.push_back(Chat {
            thread,
            shown_ms,
            stage: Stage::Queued,
            gap,
        });
        self.waker.wake();
        Progress(Older::Loading, 0)
    }

    pub(crate) fn older_state(&self, thread: &str) -> Progress {
        let Some(thread) = plain::key(thread) else {
            return Progress(Older::Unavailable, 0);
        };
        lock(&self.history)
            .chats
            .iter()
            .find(|c| c.thread == thread)
            .map_or(Progress(Older::Unavailable, 0), |c| c.stage.progress())
    }

    /// Ask for chats last active before `shown_ms`, that of the last one on
    /// screen, or 0 when every stored one is shown.
    pub(crate) fn ask_older_chats(&self, shown_ms: i64, now: Instant) -> Older {
        if !self.live() {
            return Older::Unavailable;
        }
        let list = &mut lock(&self.history).list;
        let cooling =
            |(older, at): (Older, Instant)| older == Older::Failed && now < at + COOL_DOWN;
        if list.state() != Older::Loading && !list.done.is_some_and(cooling) {
            list.wanted = Some(shown_ms.max(0));
            self.waker.wake();
        }
        list.state()
    }

    pub(crate) fn older_chats_state(&self) -> Older {
        lock(&self.history).list.state()
    }

    pub(super) fn drain_history(
        &self,
        connector: &mut Connector,
        store: &mut InboxStore,
        account: &str,
    ) {
        self.dispatch_history(connector, store, account, Instant::now());
    }

    fn dispatch_history(
        &self,
        gateway: &mut impl HistoryGateway,
        store: &mut InboxStore,
        account: &str,
        now: Instant,
    ) {
        if lock(&self.status).phase == Phase::Syncing {
            return;
        }
        let mut changed = false;
        let mut queued = Vec::new();
        let mut history = lock(&self.history);
        let Requests { chats, lookups, around, .. } = &mut *history;
        let held = |thread| lookups.holds(thread, now) || around.as_ref().is_some_and(|a| a.holds(thread, now));
        for chat in chats {
            match &chat.stage {
                Stage::Queued if held(chat.thread) => {}
                Stage::Queued => queued.push((chat.thread, chat.shown_ms, chat.gap.is_some())),
                Stage::Waiting { until, .. } if now >= *until => {
                    chat.stage = Stage::Done(Older::Failed, now, chat.stage.progress().1);
                    changed = true;
                }
                _ => {}
            }
        }
        drop(history);
        for (thread, shown_ms, catching_up) in queued {
            // Java reads the state through this lock, so it is not held here.
            let from = {
                let _writer = inbox_write_lock();
                store.older_history(account, &thread.to_string(), shown_ms)
            };
            let done = |older, floor| Stage::Done(older, now, floor);
            let stage = match from {
                Ok(OlderHistory::Before { timestamp_ms, id }) if self.live() => {
                    match gateway.messages(thread, timestamp_ms, &id) {
                        Some(task) => Stage::Waiting {
                            task,
                            until: now + MAX_WAIT,
                            before_ms: timestamp_ms,
                            before_id: id,
                        },
                        None => done(Older::Failed, timestamp_ms),
                    }
                }
                Ok(OlderHistory::Before { timestamp_ms, .. }) => done(Older::Failed, timestamp_ms),
                Ok(OlderHistory::Stored { floor_ms }) => {
                    done(if catching_up { Older::Loaded } else { Older::Stored }, floor_ms)
                }
                Ok(OlderHistory::Complete) => done(Older::Complete, 0),
                Ok(OlderHistory::Unavailable) => done(Older::Unavailable, 0),
                Err(error) => {
                    lock(&self.status).note_error(&format!("storage: history {}", error.code()));
                    done(Older::Failed, 0)
                }
            };
            changed |= matches!(stage, Stage::Done(..));
            let mut history = lock(&self.history);
            if let Some(chat) = history.chats.iter_mut().find(|c| c.thread == thread) {
                chat.stage = stage;
            }
        }
        changed |= self.dispatch_around(gateway, store, account, now);
        self.dispatch_lookups(gateway, store, account, now);
        changed |= self.dispatch_list(gateway, now);
        if changed {
            self.history_changed();
        }
    }

    fn dispatch_list(&self, gateway: &mut impl HistoryGateway, now: Instant) -> bool {
        let online = self.live();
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
                        folder.waiting = Some(Fetch {
                            task,
                            until: now + MAX_WAIT,
                            accepted: false,
                        });
                    }
                    None => list.failed = true,
                }
            }
            ended = true;
        }
        ended && list.settle(now)
    }

    /// Record the ranges of one batch after its rows are stored.
    pub(super) fn observe_history(
        &self,
        store: &mut InboxStore,
        account: &str,
        records: &[Record],
    ) {
        let now = Instant::now();
        let mut spans = Vec::new();
        let mut finished: Vec<(i64, Older, i64)> = Vec::new();
        let mut list_ended = false;
        let mut islands = Vec::new();
        let mut answered = None;
        {
            let mut history = lock(&self.history);
            for record in records {
                if let Some(page) = history.around.as_mut().and_then(|around| around.arrived(record)) {
                    answered = Some(page.moved);
                    islands.push((page.span, page.to_newest));
                    continue;
                }
                match record {
                    Record::MessageRange(range) if range.thread_key > 0 => {
                        if history.lookups.arrived(range) {
                            islands.extend(read_range(range, None).0.map(|span| (span, false)));
                            continue;
                        }
                        let waiting = history.chats.iter().find_map(|c| match &c.stage {
                            Stage::Waiting {
                                before_ms,
                                before_id,
                                ..
                            } if c.thread == range.thread_key
                                && !finished.iter().any(|(thread, ..)| *thread == c.thread) =>
                            {
                                Some((*before_ms, before_id.clone()))
                            }
                            _ => None,
                        });
                        // A repeated one-row mailbox snapshot can cross an outstanding request
                        // for older history. It says nothing about whether that request advanced.
                        if range.has_more_before && !range.has_more_after
                            && waiting.as_ref().is_some_and(|(ms, id)| {
                                range.min_timestamp_ms == Some(*ms)
                                    && range.min_message_id.as_ref() == Some(id)
                            })
                            && records.iter().any(|r| matches!(r, Record::SyncStart(s) if s.database_id == 1))
                        {
                            continue;
                        }
                        let (span, older) = read_range(range, waiting);
                        spans.extend(span);
                        finished.extend(older.map(|older| {
                            let floor = range.min_timestamp_ms.filter(|_| older != Older::Complete);
                            (range.thread_key, older, floor.unwrap_or(0))
                        }));
                    }
                    Record::MessageRangeLimit(limit) => {
                        for chat in &history.chats {
                            if let Stage::Waiting {
                                before_ms,
                                before_id,
                                ..
                            } = &chat.stage
                                && chat.thread == limit.thread_key
                                && *before_ms == limit.timestamp_ms
                                && !finished.iter().any(|(thread, ..)| *thread == chat.thread)
                            {
                                spans.push(end_at(chat.thread, *before_ms, before_id));
                                finished.push((chat.thread, Older::Complete, 0));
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
        for (span, to_newest) in islands {
            let _writer = inbox_write_lock();
            if let Err(error) = store.save_history_around(account, &span, to_newest) {
                lock(&self.status).note_error(&format!("storage: history {}", error.code()));
                answered = answered.map(|_| false);
            }
        }
        if let Some(moved) = answered {
            self.around_loaded(store, account, moved, now);
        }
        if finished.is_empty() && !list_ended && answered.is_none() {
            return;
        }
        {
            let mut history = lock(&self.history);
            for (thread, older, floor) in finished {
                if let Some(chat) = history.chats.iter_mut().find(|c| c.thread == thread) {
                    let (older, floor) = if failed {
                        (Older::Failed, chat.stage.progress().1)
                    } else {
                        (older, floor)
                    };
                    // Re-evaluate the newest *joined* span after each advancing page. A new
                    // head may have arrived while we were waiting for an older range.
                    if matches!(older, Older::Loaded | Older::Complete)
                        && let Some(gap) = &mut chat.gap
                        && gap.pages_left > 1
                    {
                        gap.pages_left -= 1;
                        chat.shown_ms = gap.through_ms.saturating_add(1);
                        chat.stage = Stage::Queued;
                    } else {
                        chat.stage = Stage::Done(older, now, floor);
                    }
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
            let Requests { chats, list, lookups, around } = &mut *history;
            if lookups.answered(task, accepted) {
                return;
            }
            let mut changed = !accepted && around.as_mut().is_some_and(|around| around.refused(task, now));
            for chat in chats {
                if !accepted && matches!(chat.stage, Stage::Waiting { task: id, .. } if id == task)
                {
                    chat.stage = Stage::Done(Older::Failed, now, chat.stage.progress().1);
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
        history.lookups.clear();
        if let Some(around) = &mut history.around {
            around.end(now);
        }
        for chat in &mut history.chats {
            if chat.stage.older() == Older::Loading {
                chat.stage = Stage::Done(Older::Failed, now, chat.stage.progress().1);
            }
        }
        if history.list.state() == Older::Loading {
            history.list = List {
                done: Some((Older::Failed, now)),
                ..List::default()
            };
        }
        drop(history);
        self.history_changed();
    }
}

fn end_at(thread: i64, ms: i64, id: &str) -> HistorySpan {
    HistorySpan {
        thread: thread.to_string(),
        min_ms: ms,
        min_id: id.to_owned(),
        max_ms: ms,
        more: false,
    }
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
            Some((ms, id))
                if !range.has_more_before && range.min_timestamp_ms.unwrap_or(0) <= 0 =>
            {
                (
                    Some(end_at(range.thread_key, ms, &id)),
                    Some(Older::Complete),
                )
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
    use super::{Older, Progress};
    use jni::{
        JNIEnv,
        objects::{JClass, JLongArray, JString},
        sys::{jboolean, jint, jlong},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        time::Instant,
    };

    fn guarded(read: impl FnOnce() -> Option<Older>) -> jint {
        catch_unwind(AssertUnwindSafe(read))
            .ok()
            .flatten()
            .unwrap_or(Older::Unavailable) as jint
    }

    /// The state in the low three bits, and the time where a hole may start above.
    fn packed(read: impl FnOnce() -> Option<Progress>) -> jlong {
        catch_unwind(AssertUnwindSafe(read))
            .ok()
            .flatten()
            .map_or(0, |Progress(older, floor_ms)| {
                floor_ms.clamp(0, i64::MAX >> 3) << 3 | older as jlong
            })
    }

    /// Queue a request unless one is open, and return the state.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_askNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        shown_ms: jlong,
    ) -> jlong {
        packed(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            Some(shared.ask_older(&thread, shown_ms, Instant::now()))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_stateNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
    ) -> jlong {
        packed(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            Some(shared.older_state(&thread))
        })
    }

    /// Ask for the chat's pinned messages that are not saved, or only say whether they are awaited.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_pinsNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        ask: jboolean,
    ) -> jboolean {
        let loading = catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            Some(if ask != 0 { shared.ask_pins(&thread) } else { shared.pins_loading(&thread) })
        }));
        jboolean::from(loading.ok().flatten().unwrap_or(false))
    }

    /// Ask for one message that is not saved, or only say what became of it: 0 while it is looked
    /// up, 1 when it is saved and 2 when it cannot be had.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_messageNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        id: JString<'_>,
        ask: jboolean,
    ) -> jint {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            let id = crate::inbox_jni::read_text(&mut env, &id, 512).ok()?;
            if ask != 0 {
                return Some(if shared.ask_message(&thread, &id) { 0 } else { 2 });
            }
            Some(match shared.message_found(&id) {
                None => 0,
                Some(true) => 1,
                Some(false) => 2,
            })
        }))
        .ok()
        .flatten()
        .unwrap_or(2)
    }

    /// Ask for what is missing around a place in a chat, or only look with an `at_ms` of zero.
    /// The state, and the times where the stretch around it starts and ends, zero for the first
    /// and the newest message of the chat.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_aroundNative<'a>(
        mut env: JNIEnv<'a>,
        _class: JClass<'a>,
        handle: jlong,
        thread: JString<'a>,
        top_ms: jlong,
        at_ms: jlong,
        bottom_ms: jlong,
    ) -> JLongArray<'a> {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = crate::inbox_jni::read_text(&mut env, &thread, 512).ok()?;
            if at_ms > 0 {
                shared.ask_around(&thread, top_ms, at_ms, bottom_ms, Instant::now());
            }
            let (older, from, to) = shared.around_state(&thread);
            let out = env.new_long_array(3).ok()?;
            env.set_long_array_region(&out, 0, &[older as jlong, from, to]).ok()?;
            Some(out)
        }))
        .ok()
        .flatten()
        .unwrap_or_default()
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_askChatsNative(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        shown_ms: jlong,
    ) -> jint {
        guarded(|| {
            Some(super::super::session(handle as u64)?.ask_older_chats(shown_ms, Instant::now()))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeHistory_chatsStateNative(
        _env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jint {
        guarded(|| Some(super::super::session(handle as u64)?.older_chats_state()))
    }
}

#[cfg(test)]
mod tests;
