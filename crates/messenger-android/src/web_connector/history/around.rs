//! What is missing around a place further back in a chat, opened from a search result, a pin or a
//! quote. The saved stretch around it grows both ways until it meets the start of the chat and
//! the newest stretch.
//!
//! Only the chat on screen is asked about. Its request is never open beside another one for the
//! history of the same chat: all their answers are ranges of that chat.

use super::*;
use messenger_core::sqlite::inbox::HistoryEdges;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Way {
    Older,
    Newer,
}

enum Stage {
    Queued,
    Waiting { way: Way, ms: i64, id: String, task: i64, until: Instant },
    Done(Older, Instant),
}

pub(super) struct Around {
    thread: i64,
    /// The times of the oldest and newest rows that should be there, and of one on screen.
    top_ms: i64,
    at_ms: i64,
    bottom_ms: i64,
    stage: Stage,
    /// Where the stretch around the place starts and ends: 0 at the start of the chat and at the newest.
    from_ms: i64,
    to_ms: i64,
}

pub(super) struct Page {
    pub(super) span: HistorySpan,
    pub(super) to_newest: bool,
    /// False when the server only repeated where it was asked from.
    pub(super) moved: bool,
}

impl Around {
    pub(super) fn holds(&self, thread: i64, now: Instant) -> bool {
        self.thread == thread && matches!(self.stage, Stage::Waiting { until, .. } if now < until)
    }

    /// The page this record describes, when it answers the open request.
    pub(super) fn arrived(&self, record: &Record) -> Option<Page> {
        let Stage::Waiting { way, ms, id, .. } = &self.stage else { return None };
        let (way, ms) = (*way, *ms);
        let ends_here = || HistorySpan { more: way == Way::Newer, ..end_at(self.thread, ms, id) };
        match record {
            Record::MessageRangeLimit(limit) if limit.thread_key == self.thread && limit.timestamp_ms == ms => {
                Some(Page { span: ends_here(), to_newest: way == Way::Newer, moved: true })
            }
            Record::MessageRange(range) if range.thread_key == self.thread => match way {
                Way::Older => {
                    let (span, older) = read_range(range, Some((ms, id.clone())));
                    Some(Page { span: span?, to_newest: false, moved: older? != Older::Failed })
                }
                // The newest messages can arrive meanwhile, and start elsewhere.
                Way::Newer if range.min_timestamp_ms == Some(ms) => {
                    let max_ms = range.max_timestamp_ms.unwrap_or(ms).max(ms);
                    Some(Page {
                        span: HistorySpan { max_ms, ..ends_here() },
                        to_newest: !range.has_more_after,
                        moved: !range.has_more_after || max_ms > ms,
                    })
                }
                Way::Newer => None,
            },
            _ => None,
        }
    }

    /// Whether the server refused the open request.
    pub(super) fn refused(&mut self, task: i64, now: Instant) -> bool {
        let ours = matches!(self.stage, Stage::Waiting { task: id, .. } if id == task);
        if ours {
            self.stage = Stage::Done(Older::Failed, now);
        }
        ours
    }

    pub(super) fn end(&mut self, now: Instant) {
        if !matches!(self.stage, Stage::Done(..)) {
            self.stage = Stage::Done(Older::Failed, now);
        }
    }

    fn edges(&mut self, edges: &HistoryEdges) {
        let ms = |edge: &Option<(i64, String)>| edge.as_ref().map_or(0, |(ms, _)| *ms);
        (self.from_ms, self.to_ms) = (ms(&edges.older), ms(&edges.newer));
    }
}

impl Shared {
    /// Ask for the messages missing from `top_ms` to `bottom_ms` in the stretch around `at_ms`.
    /// One page at a time: what is still missing then is asked for again.
    pub(crate) fn ask_around(&self, thread: &str, top_ms: i64, at_ms: i64, bottom_ms: i64, now: Instant) {
        let Some(thread) = plain::key(thread).filter(|_| self.live()) else { return };
        let around = &mut lock(&self.history).around;
        if let Some(open) = around.as_ref().filter(|a| a.thread == thread) {
            match open.stage {
                Stage::Done(Older::Failed, at) if now < at + COOL_DOWN => return,
                Stage::Done(..) => {}
                _ => return,
            }
        }
        *around = Some(Around { thread, top_ms, at_ms, bottom_ms, stage: Stage::Queued, from_ms: 0, to_ms: 0 });
        self.waker.wake();
    }

    pub(crate) fn around_state(&self, thread: &str) -> (Older, i64, i64) {
        let thread = plain::key(thread);
        lock(&self.history).around.as_ref().filter(|a| Some(a.thread) == thread).map_or(
            (Older::Unavailable, 0, 0),
            |a| match a.stage {
                Stage::Done(older, _) => (older, a.from_ms, a.to_ms),
                _ => (Older::Loading, a.from_ms, a.to_ms),
            },
        )
    }

    fn read_around(&self, store: &mut InboxStore, account: &str, thread: i64, at_ms: i64) -> Option<HistoryEdges> {
        let _writer = inbox_write_lock();
        store.history_around(account, &thread.to_string(), at_ms).unwrap_or_else(|error| {
            lock(&self.status).note_error(&format!("storage: history {}", error.code()));
            None
        })
    }

    /// Returns whether a request ended.
    pub(super) fn dispatch_around(
        &self,
        gateway: &mut impl HistoryGateway,
        store: &mut InboxStore,
        account: &str,
        now: Instant,
    ) -> bool {
        let (thread, top_ms, at_ms, bottom_ms) = {
            let history = &mut *lock(&self.history);
            let Some(around) = &mut history.around else { return false };
            match around.stage {
                Stage::Waiting { until, .. } if now >= until => {
                    around.stage = Stage::Done(Older::Failed, now);
                    return true;
                }
                Stage::Queued => {}
                _ => return false,
            }
            let thread = around.thread;
            let other = history.lookups.holds(thread, now)
                || history.chats.iter().any(|c| c.thread == thread && matches!(c.stage, super::Stage::Waiting { .. }));
            if other {
                return false;
            }
            (thread, around.top_ms, around.at_ms, around.bottom_ms)
        };
        // Java reads the state through that lock, so it is not held here.
        let edges = self.read_around(store, account, thread, at_ms);
        let stage = match &edges {
            None => Stage::Done(Older::Unavailable, now),
            Some(edges) => {
                let newer = edges.newer.as_ref().filter(|(ms, _)| bottom_ms >= *ms).map(|edge| (Way::Newer, edge));
                let older = edges.older.as_ref().filter(|(ms, _)| top_ms <= *ms).map(|edge| (Way::Older, edge));
                match newer.or(older) {
                    None => Stage::Done(Older::Stored, now),
                    Some((way, (ms, id))) => {
                        let task = match way {
                            _ if !self.live() => None,
                            Way::Older => gateway.messages(thread, *ms, id),
                            Way::Newer => gateway.messages_after(thread, *ms, id),
                        };
                        task.map_or(Stage::Done(Older::Failed, now), |task| Stage::Waiting {
                            way,
                            ms: *ms,
                            id: id.clone(),
                            task,
                            until: now + MAX_WAIT,
                        })
                    }
                }
            }
        };
        let done = matches!(stage, Stage::Done(..));
        if let Some(around) = lock(&self.history).around.as_mut().filter(|a| a.thread == thread) {
            around.edges(&edges.unwrap_or_default());
            around.stage = stage;
        }
        done
    }

    /// A page was saved: the stretch reaches further now.
    pub(super) fn around_loaded(&self, store: &mut InboxStore, account: &str, moved: bool, now: Instant) {
        let Some((thread, at_ms)) = lock(&self.history).around.as_ref().map(|a| (a.thread, a.at_ms)) else {
            return;
        };
        let edges = self.read_around(store, account, thread, at_ms);
        if let Some(around) = lock(&self.history).around.as_mut().filter(|a| a.thread == thread) {
            around.edges(&edges.unwrap_or_default());
            around.stage = Stage::Done(if moved { Older::Loaded } else { Older::Failed }, now);
        }
    }
}

#[cfg(test)]
#[path = "around_tests.rs"]
mod tests;
