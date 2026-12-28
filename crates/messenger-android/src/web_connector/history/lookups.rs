//! Messages looked up in a chat's history because something names them: a pin or a search result
//! from before the history saved here, or a file whose link is not here any more.
//!
//! An ID says about when its message was sent, so the page of history around that time is asked
//! for with the ordinary read-only request.
//!
//! - One request is open at a time, and never beside one for older history of the same chat: both
//!   answers are ranges of that chat, and one taken for the other would hide a hole.
//! - The range of the page is recorded apart from the newest one: see [`around`](super::around).

use super::*;
use messenger_protocol::connector::sent_about;

/// The clock of a sender's device may be behind the server's.
const MARGIN_MS: i64 = 60_000;
/// It may also be ahead: how many pages back to look for one message.
const MAX_PAGES: u8 = 3;
const MAX_ANSWER_WAIT: Duration = Duration::from_secs(10);
/// Local caps.
const MAX_FILES: usize = 32;
const MAX_ENDED: usize = 8;
/// Most pins of one chat looked up in a session because the chat was opened.
const MAX_OPENED: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq)]
enum What {
    /// Somebody waits to be taken to it, so it goes first.
    Message,
    Pin,
    /// Its message is saved, and the link of its file is wanted.
    File,
}

#[derive(Clone)]
struct Want {
    thread: i64,
    id: String,
    what: What,
}

#[derive(Default)]
pub(super) struct Lookups {
    /// The chat whose pins are wanted, until they are looked up, and whether its list was opened: then all
    /// of them, and else those that this session has not looked for yet.
    pinned: Option<(i64, bool)>,
    /// The pins looked for in this session, by chat.
    tried: HashMap<i64, HashSet<String>>,
    left: VecDeque<Want>,
    open: Option<Page>,
    /// The one being dealt with while no lock is held.
    at: Option<Want>,
    /// The messages looked up last, and whether each is saved now.
    ended: VecDeque<(String, bool)>,
}

struct Page {
    want: Want,
    pages_left: u8,
    before_ms: i64,
    task: i64,
    until: Instant,
    /// Its oldest message and whether there are older ones, once it has been saved.
    bottom: Option<(i64, String, bool)>,
}

impl Lookups {
    fn waits(&self, is: impl Fn(&Want) -> bool) -> bool {
        self.left.iter().chain(&self.at).any(&is) || self.open.as_ref().is_some_and(|page| is(&page.want))
    }

    fn pins_loading(&self, thread: i64) -> bool {
        self.pinned.is_some_and(|(pinned, _)| pinned == thread) || self.waits(|want| want.thread == thread && want.what == What::Pin)
    }

    /// Whether an answer about this chat may still be one asked for here. Older history waits for
    /// that one page and then goes before the next.
    pub(super) fn holds(&self, thread: i64, now: Instant) -> bool {
        self.open.as_ref().is_some_and(|page| page.want.thread == thread && page.bottom.is_none() && now < page.until)
    }

    /// Notes the range of a saved page. True when it is the open request's and says nothing about
    /// the ranges of the chat; the newest messages can arrive meanwhile.
    pub(super) fn arrived(&mut self, range: &messenger_protocol::lightspeed::MessageRange) -> bool {
        let Some(page) = self.open.as_mut().filter(|page| {
            page.want.thread == range.thread_key
                && range.max_timestamp_ms.or(range.min_timestamp_ms).unwrap_or(0) <= page.before_ms
        }) else {
            return false;
        };
        let id = range.min_message_id.clone().unwrap_or_default();
        page.bottom = Some((range.min_timestamp_ms.unwrap_or(0), id, range.has_more_before));
        true
    }

    /// The task ended. An accepted one still waits for its range. True when it was asked for here.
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
        self.want_pins(thread, true);
        true
    }

    /// A chat was opened: its pins come before its older history does. A pin that could not be had is not
    /// asked for each time.
    pub(crate) fn ask_new_pins(&self, thread: &str) {
        if let Some(thread) = plain::key(thread).filter(|_| self.live()) {
            self.want_pins(thread, false);
        }
    }

    fn want_pins(&self, thread: i64, all: bool) {
        let lookups = &mut lock(&self.history).lookups;
        if !lookups.pins_loading(thread) {
            lookups.pinned = Some((thread, all));
            lookups.left.retain(|want| want.what != What::Pin);
            self.waker.wake();
        } else if all && let Some(pinned) = &mut lookups.pinned {
            pinned.1 = true;
        }
    }

    /// Whether more pinned messages of the chat may still arrive.
    pub(crate) fn pins_loading(&self, thread: &str) -> bool {
        plain::key(thread).is_some_and(|thread| lock(&self.history).lookups.pins_loading(thread))
    }

    /// Ask for one message, to open the chat at it. The last one asked for wins.
    pub(crate) fn ask_message(&self, thread: &str, id: &str) -> bool {
        let Some(thread) = plain::key(thread).filter(|_| self.live() && sent_about(id).is_some()) else {
            return false;
        };
        let lookups = &mut lock(&self.history).lookups;
        lookups.ended.retain(|(ended, _)| ended != id);
        lookups.left.retain(|want| want.what != What::Message);
        lookups.left.push_front(Want { thread, id: id.to_owned(), what: What::Message });
        self.waker.wake();
        true
    }

    /// `None` while the message is looked up, then whether it is saved here.
    pub(crate) fn message_found(&self, id: &str) -> Option<bool> {
        let lookups = &lock(&self.history).lookups;
        if lookups.waits(|want| want.id == id && want.what == What::Message) {
            return None;
        }
        Some(lookups.ended.iter().any(|(ended, saved)| ended == id && *saved))
    }

    /// Look for the link of a saved message's file in the history around it.
    pub(in crate::web_connector) fn ask_file(&self, thread: i64, id: &str) {
        let lookups = &mut lock(&self.history).lookups;
        if lookups.left.iter().filter(|want| want.what == What::File).count() < MAX_FILES {
            lookups.left.push_back(Want { thread, id: id.to_owned(), what: What::File });
        }
    }

    pub(in crate::web_connector) fn file_coming(&self, id: &str) -> bool {
        lock(&self.history).lookups.waits(|want| want.id == id && want.what == What::File)
    }

    fn here(&self, store: &InboxStore, want: &Want) -> bool {
        match want.what {
            What::File => !lock(&self.pictures).attachments.shown(&want.thread.to_string(), &want.id).is_empty(),
            _ => store.message_even_if_due(&want.id).is_ok_and(|message| message.is_some()),
        }
    }

    pub(super) fn dispatch_lookups(
        &self,
        gateway: &mut impl HistoryGateway,
        store: &InboxStore,
        account: &str,
        now: Instant,
    ) {
        let (pinned, over) = {
            let lookups = &mut lock(&self.history).lookups;
            (lookups.pinned, lookups.open.take_if(|page| now >= page.until))
        };
        if let Some(page) = over {
            self.looked_up(store, page.want);
        }
        self.dispatch_next(gateway, store, account, pinned, now);
        lock(&self.history).lookups.at = None;
    }

    fn dispatch_next(
        &self,
        gateway: &mut impl HistoryGateway,
        store: &InboxStore,
        account: &str,
        pinned: Option<(i64, bool)>,
        now: Instant,
    ) {
        if let Some((thread, all)) = pinned {
            let mut ids = store.unsaved_pins(account, &thread.to_string()).unwrap_or_else(|error| {
                lock(&self.status).note_error(&format!("storage: pins {}", error.code()));
                Vec::new()
            });
            let lookups = &mut lock(&self.history).lookups;
            if !all && let Some(tried) = lookups.tried.get(&thread) {
                ids.retain(|id| !tried.contains(id));
                ids.truncate(MAX_OPENED.saturating_sub(tried.len()));
            }
            if !all { ids.truncate(MAX_OPENED); }
            // Latest pinned first, and before the files.
            for id in ids.into_iter().rev() {
                let at = lookups.left.iter().take_while(|want| want.what == What::Message).count();
                lookups.left.insert(at, Want { thread, id, what: What::Pin });
            }
            lookups.pinned.take_if(|pinned| *pinned == (thread, all));
        }
        let scrolled = |thread| {
            let history = lock(&self.history);
            history.around.as_ref().is_some_and(|around| around.holds(thread, now))
                || history.chats.iter().any(|c| c.thread == thread && matches!(c.stage, Stage::Waiting { .. }))
        };
        let read = {
            let lookups = &mut lock(&self.history).lookups;
            match &lookups.open {
                Some(page) if page.bottom.is_none() => return,
                _ => {
                    let read = lookups.open.take();
                    lookups.at = read.as_ref().map(|page| page.want.clone());
                    read
                }
            }
        };
        // No lock is held while storage is read. Only this thread opens a page.
        let mut next = read.and_then(|page| {
            let (bottom_ms, bottom_id, more) = page.bottom?;
            let on = more
                && page.pages_left > 0
                && (1..page.before_ms).contains(&bottom_ms)
                && !bottom_id.is_empty()
                && !self.here(store, &page.want);
            if !on {
                self.looked_up(store, page.want);
                return None;
            }
            Some((page.want, page.pages_left - 1, bottom_ms, bottom_id))
        });
        loop {
            let (want, pages_left, before_ms, before_id) = match next.take() {
                Some(next) => next,
                None => {
                    let want = {
                        let lookups = &mut lock(&self.history).lookups;
                        lookups.at = lookups.left.pop_front();
                        let Some(want) = lookups.at.clone() else { return };
                        want
                    };
                    if want.what == What::Pin {
                        lock(&self.history).lookups.tried.entry(want.thread).or_default().insert(want.id.clone());
                    }
                    // A page asked for something else may have held this one.
                    let before = sent_about(&want.id).filter(|_| !self.here(store, &want));
                    let Some(ms) = before else {
                        self.looked_up(store, want);
                        continue;
                    };
                    let id = want.id.clone();
                    (want, MAX_PAGES - 1, ms + MARGIN_MS, id)
                }
            };
            if scrolled(want.thread) {
                // From the start again, once the reader's page is here.
                lock(&self.history).lookups.left.push_front(want);
                return;
            }
            let Some(task) = gateway.messages(want.thread, before_ms, &before_id) else {
                self.looked_up(store, want);
                continue;
            };
            let until = now + MAX_ANSWER_WAIT;
            lock(&self.history).lookups.open = Some(Page { want, pages_left, before_ms, task, until, bottom: None });
            return;
        }
    }

    fn looked_up(&self, store: &InboxStore, want: Want) {
        if want.what != What::Message {
            return;
        }
        let saved = self.here(store, &want);
        let lookups = &mut lock(&self.history).lookups;
        lookups.ended.truncate(MAX_ENDED - 1);
        lookups.ended.push_front((want.id, saved));
    }
}

#[cfg(test)]
#[path = "lookups_tests.rs"]
mod tests;
