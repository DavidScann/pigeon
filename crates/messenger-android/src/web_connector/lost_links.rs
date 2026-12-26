//! New links for the files of saved messages of plain chats that have none here.
//!
//! Links are kept for a limited number of messages, so one from further back has none left. When
//! such a message is shown, the page of attachments that ends with it is asked for, with the same
//! read-only request as the shared media screen. It brings the ones before it as well, so
//! scrolling back needs one request for every twenty or so. The server's lists leave some files
//! out, as of December 2026 some videos. Those are looked up in the history around their message.
//!
//! The rows go the way of any others of the sync. One request is open at a time, the message
//! shown last goes first, and the shared media screen goes before both: the server closes a page
//! with the chat and list it is of, and not with whom it is for.

use super::attachments::Key;
use super::*;
use messenger_core::sqlite::inbox::MessageKind;
use messenger_protocol::{connector::sent_about, gateway::media::MediaGroup};

const MAX_WAIT: Duration = Duration::from_secs(8);
/// How long a message that got no link is not asked about again.
const REST: Duration = Duration::from_secs(600);
/// Local caps, not protocol limits.
const MAX_QUEUE: usize = 64;
const MAX_ASKED: usize = 4_096;

#[derive(Default)]
pub(crate) struct Requests {
    /// The message shown last is at the end.
    queue: VecDeque<Key>,
    open: Option<Open>,
    /// The one being dealt with while no lock is held.
    at: Option<Key>,
    asked: HashMap<Key, Instant>,
}

struct Open {
    thread: i64,
    group: MediaGroup,
    key: Key,
    task: i64,
    until: Instant,
}

fn group(kind: MessageKind) -> Option<MediaGroup> {
    match kind {
        MessageKind::Image | MessageKind::Video | MessageKind::Gif => Some(MediaGroup::Media),
        MessageKind::Voice | MessageKind::Audio | MessageKind::Document => Some(MediaGroup::Files),
        _ => None,
    }
}

impl Shared {
    /// Note that a message is shown and has no link. Only a look in memory, for the main thread.
    pub(super) fn lost_link(&self, thread: &str, id: &str, now: Instant) {
        if !self.live() || plain::key(thread).is_none() || sent_about(id).is_none() {
            return;
        }
        let key = (thread.to_owned(), id.to_owned());
        let mut requests = lock(&self.lost_links);
        if requests.asked.get(&key).is_some_and(|at| now.saturating_duration_since(*at) < REST) {
            return;
        }
        requests.queue.retain(|queued| *queued != key);
        if requests.queue.len() >= MAX_QUEUE {
            requests.queue.pop_front();
        }
        requests.queue.push_back(key);
        drop(requests);
        self.waker.wake();
    }

    /// Wait for the link of a message that is being opened. For a worker thread.
    pub(super) fn await_link(&self, thread: &str, id: &str) {
        let has = || !lock(&self.pictures).attachments.shown(thread, id).is_empty();
        if has() {
            return;
        }
        let start = Instant::now();
        self.lost_link(thread, id, start);
        let key = (thread.to_owned(), id.to_owned());
        while start.elapsed() < MAX_WAIT && self.live() && !has() {
            let coming = {
                let requests = lock(&self.lost_links);
                requests.queue.contains(&key)
                    || requests.at.as_ref() == Some(&key)
                    || requests.open.as_ref().is_some_and(|open| open.key == key)
            };
            if !coming && !self.file_coming(id) {
                return;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    }

    /// Whether a page of this chat may still be one asked for here.
    pub(super) fn lost_links_open(&self, thread: i64, now: Instant) -> bool {
        lock(&self.lost_links).open.as_ref().is_some_and(|open| open.thread == thread && now < open.until)
    }

    pub(super) fn drain_lost_links(&self, connector: &mut Connector, store: &InboxStore) {
        self.dispatch_lost_links(store, Instant::now(), |thread, group, before_ms| {
            connector.fetch_thread_attachments(thread, group, Some(before_ms)).ok()
        });
    }

    fn dispatch_lost_links(
        &self,
        store: &InboxStore,
        now: Instant,
        mut send: impl FnMut(i64, MediaGroup, i64) -> Option<i64>,
    ) {
        loop {
            let key = {
                let mut requests = lock(&self.lost_links);
                requests.open.take_if(|open| now >= open.until);
                if requests.open.is_some() {
                    return;
                }
                requests.at = requests.queue.back().cloned();
                let Some(key) = requests.at.clone() else { return };
                key
            };
            // Storage is read and the request made with no lock held.
            let (thread, id) = &key;
            let target = plain::key(thread).filter(|_| self.live());
            if target.is_some_and(|thread| self.shared_media_open(thread)) {
                lock(&self.lost_links).at = None;
                return;
            }
            // The page asked for another message may have held this one.
            let wanted = lock(&self.pictures).attachments.shown(thread, id).is_empty();
            let found = target.filter(|_| wanted).and_then(|chat| {
                let (kind, encrypted) = self.attachment_kind(thread, id)?;
                if encrypted {
                    return None;
                }
                if kind == MessageKind::Sticker {
                    self.ask_file(chat, id);
                }
                let group = group(kind)?;
                let at = store.message_even_if_due(id).ok()??.timestamp_ms;
                let task = send(chat, group, i64::try_from(at).ok()?.checked_add(1)?)?;
                Some(Open { thread: chat, group, key: key.clone(), task, until: now + MAX_WAIT })
            });
            let mut requests = lock(&self.lost_links);
            requests.queue.retain(|queued| *queued != key);
            if requests.asked.len() >= MAX_ASKED {
                requests.asked.clear();
            }
            requests.asked.insert(key, now);
            requests.open = found;
            requests.at = None;
        }
    }

    /// The request was answered. The page follows on the sync stream.
    pub(super) fn lost_links_answered(&self, task: i64, accepted: bool) {
        lock(&self.lost_links).open.take_if(|open| !accepted && open.task == task);
    }

    /// Call after the attachments of the batch are stored.
    pub(super) fn observe_lost_links(&self, records: &[Record]) {
        for record in records {
            if let Record::AttachmentRange(range) = record {
                let asked = lock(&self.lost_links)
                    .open
                    .take_if(|open| open.thread == range.thread_key && open.group as i64 == range.group);
                if let Some(Open { thread, key: (chat, id), .. }) = asked
                    && lock(&self.pictures).attachments.shown(&chat, &id).is_empty()
                {
                    self.ask_file(thread, &id);
                }
            }
        }
    }

    pub(super) fn finish_lost_links(&self) {
        *lock(&self.lost_links) = Requests::default();
    }
}

#[cfg(test)]
mod tests;
