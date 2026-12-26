//! Pinned messages from before the history saved here, asked for when a chat's list of pins opens.
//!
//! The server names pins by message ID alone. An ID says about when its message was sent, so the
//! page of history around that time is asked for with the ordinary read-only request.
//!
//! - One request is open at a time, and never beside one for older history of the same chat: both
//!   answers are ranges of that chat, and one taken for the other would hide a hole.
//! - The page is saved as messages and never as a loaded range. It borders on nothing.

use super::*;
use messenger_protocol::connector::sent_about;

/// The clock of a sender's device may be behind the server's.
const MARGIN_MS: i64 = 60_000;
/// It may also be ahead: how many pages back to look for one message.
const MAX_PAGES: u8 = 3;
const MAX_ANSWER_WAIT: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Pins {
    /// The chat whose list was opened last, until its pins are looked up.
    wanted: Option<i64>,
    thread: i64,
    /// Latest pinned first.
    left: VecDeque<String>,
    open: Option<Page>,
}

struct Page {
    thread: i64,
    pin: String,
    pages_left: u8,
    before_ms: i64,
    task: i64,
    until: Instant,
    /// Its oldest message and whether there are older ones, once it has been saved.
    bottom: Option<(i64, String, bool)>,
}

impl Pins {
    fn loading(&self, thread: i64) -> bool {
        self.wanted == Some(thread)
            || self.thread == thread && !self.left.is_empty()
            || self.open.as_ref().is_some_and(|page| page.thread == thread)
    }

    /// Whether an answer about this chat may still be a pin's. Older history waits for that one page
    /// and then goes before the next pin.
    pub(super) fn holds(&self, thread: i64, now: Instant) -> bool {
        self.open.as_ref().is_some_and(|page| page.thread == thread && page.bottom.is_none() && now < page.until)
    }

    /// Notes the range of a saved page. True when it is the open request's and says nothing about
    /// the ranges of the chat; the newest messages can arrive meanwhile.
    pub(super) fn arrived(&mut self, range: &messenger_protocol::lightspeed::MessageRange) -> bool {
        let Some(page) = self.open.as_mut().filter(|page| {
            page.thread == range.thread_key
                && range.max_timestamp_ms.or(range.min_timestamp_ms).unwrap_or(0) <= page.before_ms
        }) else {
            return false;
        };
        let id = range.min_message_id.clone().unwrap_or_default();
        page.bottom = Some((range.min_timestamp_ms.unwrap_or(0), id, range.has_more_before));
        true
    }

    /// The task ended. An accepted one still waits for its range. True when it was a pin's.
    pub(super) fn answered(&mut self, task: i64, accepted: bool) -> bool {
        let ours = self.open.as_ref().is_some_and(|page| page.task == task);
        if ours && !accepted {
            self.open = None;
        }
        ours
    }

    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }
}

impl Shared {
    /// Ask for the pinned messages of a chat that are not saved here. The last list opened wins.
    pub(crate) fn ask_pins(&self, thread: &str) -> bool {
        let Some(thread) = plain::key(thread).filter(|_| self.live()) else {
            return false;
        };
        let pins = &mut lock(&self.history).pins;
        if !pins.loading(thread) {
            pins.wanted = Some(thread);
            pins.left.clear();
            self.waker.wake();
        }
        true
    }

    /// Whether more pinned messages of the chat may still arrive.
    pub(crate) fn pins_loading(&self, thread: &str) -> bool {
        plain::key(thread).is_some_and(|thread| lock(&self.history).pins.loading(thread))
    }

    pub(super) fn dispatch_pins(
        &self,
        gateway: &mut impl HistoryGateway,
        store: &InboxStore,
        account: &str,
        now: Instant,
    ) {
        let wanted = {
            let pins = &mut lock(&self.history).pins;
            pins.open.take_if(|page| now >= page.until);
            pins.wanted
        };
        if let Some(thread) = wanted {
            let left = store.unsaved_pins(account, &thread.to_string()).unwrap_or_else(|error| {
                lock(&self.status).note_error(&format!("storage: pins {}", error.code()));
                Vec::new()
            });
            let pins = &mut lock(&self.history).pins;
            pins.wanted.take_if(|wanted| *wanted == thread);
            (pins.thread, pins.left) = (thread, left.into());
        }
        let mut history = lock(&self.history);
        let Requests { chats, pins, .. } = &mut *history;
        let scrolled = |thread| {
            chats.iter().any(|c| c.thread == thread && matches!(c.stage, Stage::Waiting { .. }))
        };
        if pins.open.as_ref().is_some_and(|page| scrolled(page.thread)) {
            return;
        }
        if let Some(page) = pins.open.take_if(|page| page.bottom.is_some())
            && let Some((bottom_ms, bottom_id, more)) = page.bottom
            && more
            && page.pages_left > 0
            && (1..page.before_ms).contains(&bottom_ms)
            && !bottom_id.is_empty()
            && !saved(store, &page.pin)
        {
            pins.open = gateway.messages(page.thread, bottom_ms, &bottom_id).map(|task| Page {
                pages_left: page.pages_left - 1,
                before_ms: bottom_ms,
                task,
                until: now + MAX_ANSWER_WAIT,
                bottom: None,
                ..page
            });
        }
        while pins.open.is_none() {
            let thread = pins.thread;
            if scrolled(thread) {
                return;
            }
            let Some(pin) = pins.left.pop_front() else { return };
            // A page asked for an earlier pin may have held this one.
            if saved(store, &pin) {
                continue;
            }
            let Some(before_ms) = sent_about(&pin).map(|ms| ms + MARGIN_MS) else { continue };
            pins.open = gateway.messages(thread, before_ms, &pin).map(|task| Page {
                thread,
                pin,
                pages_left: MAX_PAGES - 1,
                before_ms,
                task,
                until: now + MAX_ANSWER_WAIT,
                bottom: None,
            });
        }
    }
}

fn saved(store: &InboxStore, id: &str) -> bool {
    store.message_even_if_due(id).is_ok_and(|message| message.is_some())
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
