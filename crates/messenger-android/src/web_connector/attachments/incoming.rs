//! Join independent gateway records by exact conversation and parent ID.
//! Incomplete entries stay on this account's socket worker. Nothing in the
//! pending queue can be opened, downloaded or reused as a catalog sticker.

use super::*;
use crate::web_connector::cards;
use messenger_core::sqlite::inbox::{
    MAX_CARDS_PER_MESSAGE, MAX_CHANGES, MediaOutcome, MessageCard, PlainCard, PlainMedia, Readable, StoredPlace,
};
use messenger_protocol::e2ee_message::Place;
use messenger_protocol::lightspeed::{AttachmentCta, AttachmentKind, AttachmentRef, Message};

const MAX_WAITING: usize = 128;
const MAX_WAITING_PARTS: usize = 256;
const MAX_WAITING_TEXT: usize = 512 * 1024;
/// Most card buttons kept for one message: three of each card.
const MAX_BUTTONS: usize = 3 * MAX_CARDS_PER_MESSAGE as usize;

#[derive(Default)]
struct Group {
    original: Option<InboxMessage>,
    sticker: Option<i64>,
    reply: Option<String>,
    parts: Vec<Link>,
    placeholder: bool,
    cards: Vec<cards::Row>,
    buttons: Vec<AttachmentCta>,
    /// Has an attachment that is not a card.
    media: bool,
}

/// The button type of a live location.
const LIVE_LOCATION: &str = "xma_live_location_sharing";

/// The place a card's button names, with the card's words for it. Only the address form known
/// from encrypted chats is read, so any other stays the card it was. Unverified live.
fn place(group: &Group) -> Option<StoredPlace> {
    if group.media || !group.parts.is_empty() {
        return None;
    }
    let live = group.buttons.iter().any(|b| b.kind.as_deref() == Some(LIVE_LOCATION));
    group.cards.iter().find_map(|row| {
        let card = &row.card;
        let own = group.buttons.iter().filter(|b| {
            b.attachment_id.is_none() || row.attachment_id.is_none() || b.attachment_id == row.attachment_id
        });
        let name = card.title.as_deref().or(card.header_title.as_deref()).unwrap_or_default();
        let address = card.subtitle.as_deref().unwrap_or_default();
        own.flat_map(|b| [b.native_url.as_deref(), b.action_url.as_deref()])
            .chain([card.action_url.as_deref()])
            .flatten()
            .find_map(|url| Place::from_link(url, name, address, live))
            .map(|found| StoredPlace {
                latitude_e7: found.latitude_e7,
                longitude_e7: found.longitude_e7,
                name: found.name,
                address: found.address,
                live: found.live,
            })
    })
}

/// A card to save once its message's text is saved.
struct Shown {
    key: Key,
    group: Group,
    card: MessageCard,
    /// Saved as this place instead of as the card.
    place: Option<StoredPlace>,
    /// The message has nothing but its card to store.
    only: bool,
}

impl Group {
    fn text_bytes(&self) -> usize {
        let size = |text: &Option<String>| text.as_ref().map_or(0, String::len);
        self.original.as_ref().map_or(0, |m| m.body.len())
            + self.cards.iter().map(|row| {
                let c = &row.card;
                [&c.title, &c.header_title, &c.subtitle, &c.description, &c.header_subtitle, &c.action_url]
                    .into_iter().map(size).sum::<usize>()
                    + c.pictures.iter().map(String::len).sum::<usize>()
            }).sum::<usize>()
            + self.buttons.iter().map(|b| size(&b.action_url) + size(&b.native_url)).sum::<usize>()
    }

    /// What this entry counts for against the waiting limit.
    fn weight(&self) -> usize {
        self.parts.len() + self.cards.len() + self.buttons.len()
    }

    /// A repeated row or button replaces the one it repeats.
    fn button(&mut self, button: &AttachmentCta) {
        let same = self.buttons.iter().position(|b| b.attachment_id == button.attachment_id && b.kind == button.kind);
        match same {
            Some(at) => self.buttons[at] = button.clone(),
            None if self.buttons.len() < MAX_BUTTONS => self.buttons.push(button.clone()),
            None => {}
        }
    }

    fn parent(&mut self, m: &Message, sender: i64) {
        self.original = Some(InboxMessage {
            id: m.message_id.clone(),
            thread_id: m.thread_key.to_string(),
            sender_id: sender.to_string(),
            body: m.text.clone().unwrap_or_default(),
            timestamp_ms: m.timestamp_ms.unwrap_or_default().max(0) as u64,
        });
        self.reply = m.reply_to_message_id.clone().filter(|s| valid_id(s));
        self.sticker = m.sticker_id.filter(|id| *id > 0);
        self.placeholder |= self.sticker.is_some();
        self.media |= self.sticker.is_some();
    }

    fn add(&mut self, a: &AttachmentRef) {
        self.placeholder = true;
        // External cards and pasted links cannot authorize a download.
        if a.kind == AttachmentKind::Xma {
            let Some(card) = &a.card else { return };
            let row = cards::Row { attachment_id: a.attachment_id.clone(), index: a.index, card: card.clone() };
            let same = self.cards.iter().position(|r| r.attachment_id == row.attachment_id && r.index == row.index);
            match same {
                Some(at) => self.cards[at] = row,
                None if self.cards.len() < MAX_CARDS_PER_MESSAGE as usize => self.cards.push(row),
                None => {}
            }
            return;
        }
        self.media = true;
        let Some(url) = &a.url else {
            return;
        };
        let mime = a.mime.as_deref().unwrap_or_default();
        let kind = match mime
            .split('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str()
        {
            _ if a.kind == AttachmentKind::Sticker => MessageKind::Sticker,
            "video" => MessageKind::Video,
            "audio" => MessageKind::Audio,
            "image" | "" => MessageKind::Image,
            _ => MessageKind::Document,
        };
        let part = Link {
            url: url.clone(),
            preview: a.preview_url.clone().filter(|v| {
                v != url
                    && !v.chars().any(char::is_control)
                    && messenger_e2ee::media::avatar_url(v).is_some()
            }),
            kind: Some(kind.code()),
            index: a.index,
            attachment_id: a.attachment_id.clone(),
            filename: a.filename.clone().filter(|s| valid_id(s)),
            ..Link::default()
        };
        if part.valid() {
            merge(&mut self.parts, part);
        }
    }

    fn combine(&mut self, prior: &[Link]) {
        let mut parts = prior.to_vec();
        for mut part in self.parts.drain(..) {
            if part.kind == Some(MessageKind::Sticker.code()) {
                part.sticker = self.sticker;
            }
            merge(&mut parts, part);
        }
        self.parts = parts;
    }
}

/// One message of an answer that lists a chat's attachments.
pub(in crate::web_connector) struct Listed {
    pub id: String,
    pub at: Option<i64>,
    /// Its photos, videos and files that have a usable link.
    pub parts: Vec<Link>,
    /// Its shared link or post.
    pub card: Option<MessageCard>,
}

/// Read such an answer the way the sync reads these rows, by message and in server order.
/// Nothing is stored and nothing waits for its message.
pub(in crate::web_connector) fn listed(rows: &[AttachmentRef], buttons: &[AttachmentCta]) -> Vec<Listed> {
    let mut groups: Vec<(&str, Option<i64>, Group)> = Vec::new();
    let mut places: HashMap<&str, usize> = HashMap::new();
    for row in rows.iter().filter(|row| valid_id(&row.message_id)) {
        let at = *places.entry(&row.message_id).or_insert_with(|| {
            groups.push((&row.message_id, None, Group::default()));
            groups.len() - 1
        });
        groups[at].1 = groups[at].1.or(row.timestamp_ms);
        groups[at].2.add(row);
    }
    for button in buttons {
        if let Some(&at) = places.get(button.message_id.as_str()) {
            groups[at].2.button(button);
        }
    }
    groups
        .into_iter()
        .map(|(id, at, group)| Listed {
            id: id.to_owned(),
            at,
            card: cards::plain(&group.cards, &group.buttons),
            parts: group.parts,
        })
        .collect()
}

#[derive(Default)]
pub(in crate::web_connector) struct Incoming {
    pending: HashMap<Key, Group>,
    order: VecDeque<Key>,
    parts: usize,
    text_bytes: usize,
}

impl Incoming {
    fn take(&mut self, key: &Key) -> Option<Group> {
        let group = self.pending.remove(key)?;
        self.parts -= group.weight();
        self.text_bytes -= group.text_bytes();
        self.order.retain(|k| k != key);
        Some(group)
    }

    fn keep(&mut self, key: Key, group: Group) {
        // Delay the whole caption until the route is known. Writing it alone
        // under an unrecognized key could cause encrypted peer adoption.
        while self.pending.len() >= MAX_WAITING
            || self.parts + group.weight() > MAX_WAITING_PARTS
            || self.text_bytes + group.text_bytes() > MAX_WAITING_TEXT
        {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(entry) = self.pending.remove(&old) {
                self.parts -= entry.weight();
                self.text_bytes -= entry.text_bytes();
            }
        }
        self.parts += group.weight();
        self.text_bytes += group.text_bytes();
        self.order.push_back(key.clone());
        self.pending.insert(key, group);
    }

    /// The production page order also drives the offline join and replay tests.
    pub(in crate::web_connector) fn apply_page(
        &mut self,
        shared: &Shared,
        store: &mut InboxStore,
        account: &str,
        records: &[Record],
        threads: &[ThreadMeta],
        mut messages: Vec<InboxMessage>,
        sequence: &mut u64,
    ) -> Result<(usize, usize), (&'static str, &'static str)> {
        let mut directory = map_directory(records);
        // The chat with yourself has no thread row from the server. Kept with the rest of the page's
        // rows so that a watching composer is told.
        let own = plain::own_thread(store, account, records, threads);
        let mut with_own;
        let threads = match own {
            Some((thread, member)) => {
                directory.participants.push(member);
                with_own = threads.to_vec();
                with_own.push(thread);
                &with_own[..]
            }
            None => threads,
        };
        let mut changes = shared.save_metadata(store, account, &directory, threads)?;
        changes += appearance::renames(store,account,records)?;
        shared.sync_appearance(store, account, records, threads, &directory, changes > 0);
        changes += removals::apply(shared, store, account, records)?;
        changes += withdrawals(shared, store, account, records)?;
        store
            .filter_plain_messages(account, &mut messages)
            .map_err(|e| ("filter", e.code()))?;
        changes += plain::edits(store, account, records, false)?;
        let (media, refreshed, shown) = self.save(shared, store, account, records, &mut messages)?;
        let text = persist(store, account, &[], &messages, sequence)?;
        // After the text, so a card finds its message; before edits and reactions, so they find it.
        let (cards, updated) = self.show(store, account, shown)?;
        changes += plain::edits(store, account, records, true)?;
        changes += plain::incoming(store, account, records)?;
        Ok((media + text + cards, changes + refreshed + updated))
    }

    fn save(
        &mut self,
        shared: &Shared,
        store: &mut InboxStore,
        account: &str,
        records: &[Record],
        messages: &mut Vec<InboxMessage>,
    ) -> Result<(usize, usize, Vec<Shown>), (&'static str, &'static str)> {
        let mut touched = HashSet::new();
        let mut banned = HashSet::new();
        let mut closed = HashSet::new();
        let mut batch = HashMap::<Key, Group>::new();
        let mut order = Vec::new();
        // Withdrawals and cutovers take priority over every other record on this page.
        for record in records {
            match record {
                Record::MessageUnsent(m) => {
                    banned.insert((m.thread_key.to_string(), m.message_id.clone()));
                }
                Record::MessageDeleted(m) => {
                    banned.insert((m.thread_key.to_string(), m.message_id.clone()));
                }
                Record::Message(m) if m.is_unsent || m.is_admin_message => {
                    banned.insert((m.thread_key.to_string(), m.message_id.clone()));
                }
                Record::ThreadDeleted { thread_key }
                | Record::ThreadMovedToEncrypted { thread_key } => {
                    closed.insert(thread_key.to_string());
                }
                Record::Thread(t) if t.thread_type.is_some_and(|k| k.is_end_to_end_encrypted()) => {
                    closed.insert(t.thread_key.to_string());
                }
                Record::ThreadVerified(t)
                    if t.thread_type.is_some_and(|k| k.is_end_to_end_encrypted()) =>
                {
                    closed.insert(t.thread_key.to_string());
                }
                Record::Thread(t) => {
                    touched.insert(t.thread_key.to_string());
                }
                _ => {}
            }
        }
        if !closed.is_empty() || !banned.is_empty() {
            let mut pictures = lock(&shared.pictures);
            for thread in &closed {
                pictures.attachments.forget(thread, None);
            }
            for (thread, id) in &banned {
                pictures.attachments.forget(thread, Some(id));
            }
        }
        if !closed.is_empty() || !banned.is_empty() {
            messages.retain(|m| {
                !closed.contains(&m.thread_id)
                    && !banned.contains(&(m.thread_id.clone(), m.id.clone()))
            });
        }
        if !self.pending.is_empty()
            && (!closed.is_empty() || !banned.is_empty() || !touched.is_empty())
        {
            for key in self.order.clone() {
                if closed.contains(&key.0) || banned.contains(&key) {
                    self.take(&key);
                } else if touched.contains(&key.0) && self.pending[&key].placeholder {
                    batch.insert(key.clone(), self.take(&key).unwrap());
                    order.push(key);
                }
            }
        }
        for record in records {
            let Record::Attachment(a) = record else {
                continue;
            };
            let Some(thread) = a.thread_key.filter(|id| *id > 0) else {
                continue;
            };
            if !valid_id(&a.message_id) {
                continue;
            }
            let key = (thread.to_string(), a.message_id.clone());
            if closed.contains(&key.0) || banned.contains(&key) {
                continue;
            }
            batch
                .entry(key.clone())
                .or_insert_with(|| {
                    order.push(key.clone());
                    self.take(&key).unwrap_or_default()
                })
                .add(a);
        }
        for record in records {
            let Record::AttachmentCta(button) = record else {
                continue;
            };
            let key = (button.thread_key.to_string(), button.message_id.clone());
            if !batch.contains_key(&key) {
                // A button alone says nothing about a message that is not waiting.
                let Some(group) = self.take(&key) else { continue };
                order.push(key.clone());
                batch.insert(key.clone(), group);
            }
            if let Some(group) = batch.get_mut(&key) {
                group.button(button);
            }
        }
        for record in records {
            let Record::Message(m) = record else { continue };
            let Some(sender) = m.sender_id.filter(|s| *s > 0) else {
                continue;
            };
            if m.thread_key <= 0
                || !valid_id(&m.message_id)
                || m.text.as_ref().is_some_and(|s| s.len() > 65536)
            {
                continue;
            }
            let empty = m.text.as_deref().is_none_or(str::is_empty);
            if !empty
                && self.pending.is_empty()
                && batch.is_empty()
                && !m.has_attachments
                && m.sticker_id.is_none()
            {
                continue;
            }
            let key = (m.thread_key.to_string(), m.message_id.clone());
            if closed.contains(&key.0) || banned.contains(&key) {
                continue;
            }
            if !empty
                && !batch.contains_key(&key)
                && !self.pending.contains_key(&key)
                && m.sticker_id.is_none()
            {
                continue;
            }
            let group = batch.entry(key.clone()).or_insert_with(|| {
                order.push(key.clone());
                self.take(&key).unwrap_or_default()
            });
            group.parent(m, sender);
        }
        let mut ready = Vec::new();
        let mut shown = Vec::new();
        for key in order {
            let mut group = batch.remove(&key).unwrap();
            if !group.placeholder {
                // An empty message with no media indication may be followed by
                // a part. Do not make an empty bubble for an unsupported event.
                if group.original.as_ref().is_some_and(|m| m.body.is_empty()) {
                    self.keep(key, group);
                }
                continue;
            }
            let text = group.original.as_ref().is_some_and(|m| !m.body.is_empty());
            if lock(&shared.pictures).attachments.parts(&key.0, &key.1).is_empty()
                && let Some(place) = place(&group)
            {
                shown.push(Shown { key, card: MessageCard::default(), group, only: true, place: Some(place) });
                continue;
            }
            let card = cards::plain(&group.cards, &group.buttons);
            if let Some(card) = &card
                && group.parts.is_empty()
                && (text || !group.media)
                && lock(&shared.pictures).attachments.parts(&key.0, &key.1).is_empty()
            {
                let only = !group.media;
                shown.push(Shown { key, card: card.clone(), group, only, place: None });
                continue;
            }
            if group.parts.is_empty() && text {
                continue; // A shared URL with text remains normal text.
            }
            group.combine(lock(&shared.pictures).attachments.parts(&key.0, &key.1));
            ready.push((key, group, card));
        }
        if ready.is_empty() {
            return Ok((0, 0, shown));
        }
        let mut inserted = 0;
        let mut changed = 0;
        let mut handled = HashSet::new();
        let mut replies = Vec::new();
        let mut remaining = ready.into_iter();
        loop {
            let chunk: Vec<_> = remaining.by_ref().take(MAX_CHANGES).collect();
            if chunk.is_empty() {
                break;
            }
            let updates: Vec<_> = chunk
                .iter()
                .map(|((thread, id), group, _)| PlainMedia {
                    thread,
                    id,
                    original: group.original.as_ref(),
                    kind: group.parts.first().map_or(MessageKind::Other, |part| {
                        part.display_kind(MessageKind::Other)
                    }),
                })
                .collect();
            let outcomes = {
                let _writer = inbox_write_lock();
                store
                    .apply_plain_media(account, &updates)
                    .map_err(|e| ("attachments", e.code()))?
            };
            for ((key, group, card), outcome) in chunk.into_iter().zip(outcomes) {
                handled.insert(key.clone());
                if outcome == MediaOutcome::Pending {
                    self.keep(key, group);
                    continue;
                }
                if outcome == MediaOutcome::Refused {
                    continue;
                }
                if let Some(card) = card {
                    // The media stored the message; the card only joins it.
                    shown.push(Shown { key: key.clone(), group: Group::default(), card, only: false, place: None });
                }
                if group.parts.is_empty() && group.sticker.is_some() {
                    let sticker = group.sticker;
                    self.keep(
                        key.clone(),
                        Group {
                            sticker,
                            ..Group::default()
                        },
                    );
                }
                if let Some(target_id) = group.reply {
                    replies.push(ReplyLink {
                        thread_id: key.0.clone(),
                        message_id: key.1.clone(),
                        target_id,
                    });
                }
                let refreshed = lock(&shared.pictures).attachments.publish(key, group.parts);
                if outcome == MediaOutcome::Inserted {
                    inserted += 1;
                } else if outcome == MediaOutcome::Updated || refreshed {
                    changed += 1;
                }
            }
        }
        messages.retain(|m| !handled.contains(&(m.thread_id.clone(), m.id.clone())));
        changed += save_links(store, account, &replies)?;
        Ok((inserted, changed, shown))
    }

    /// Save cards, each with its message when only the card stored it. One whose message or chat
    /// is not known yet waits like any other attachment.
    fn show(
        &mut self,
        store: &mut InboxStore,
        account: &str,
        shown: Vec<Shown>,
    ) -> Result<(usize, usize), (&'static str, &'static str)> {
        let mut inserted = 0;
        let mut changed = 0;
        let mut replies = Vec::new();
        let (places, shown): (Vec<_>, Vec<_>) = shown.into_iter().partition(|s| s.place.is_some());
        for item in places {
            self.save_place(store, account, item, &mut inserted, &mut changed, &mut replies)?;
        }
        let mut remaining = shown.into_iter();
        loop {
            let chunk: Vec<_> = remaining.by_ref().take(MAX_CHANGES).collect();
            if chunk.is_empty() {
                break;
            }
            let updates: Vec<_> = chunk
                .iter()
                .map(|s| PlainCard {
                    thread: &s.key.0,
                    id: &s.key.1,
                    original: s.group.original.as_ref(),
                    card: &s.card,
                    card_only: s.only,
                })
                .collect();
            let outcomes = {
                let _writer = inbox_write_lock();
                store
                    .apply_plain_cards(account, &updates)
                    .map_err(|e| ("cards", e.code()))?
            };
            for (item, outcome) in chunk.into_iter().zip(outcomes) {
                match outcome {
                    MediaOutcome::Pending => {
                        self.keep(item.key, item.group);
                        continue;
                    }
                    MediaOutcome::Refused => continue,
                    MediaOutcome::Inserted => inserted += 1,
                    MediaOutcome::Updated => changed += 1,
                    MediaOutcome::Unchanged => {}
                }
                if let Some(target_id) = item.group.reply {
                    replies.push(ReplyLink { thread_id: item.key.0, message_id: item.key.1, target_id });
                }
            }
        }
        changed += save_links(store, account, &replies)?;
        Ok((inserted, changed))
    }
}

impl Incoming {
    /// Save a place with its message, marking the message as one.
    fn save_place(
        &mut self,
        store: &mut InboxStore,
        account: &str,
        item: Shown,
        inserted: &mut usize,
        changed: &mut usize,
        replies: &mut Vec<ReplyLink>,
    ) -> Result<(), (&'static str, &'static str)> {
        let Some(place) = &item.place else { return Ok(()) };
        let kind = if place.live { MessageKind::LiveLocation } else { MessageKind::Location };
        let (thread, id) = (&item.key.0, &item.key.1);
        let _writer = inbox_write_lock();
        let outcome = store
            .apply_plain_media(account, &[PlainMedia { thread, id, original: item.group.original.as_ref(), kind }])
            .map_err(|e| ("places", e.code()))?
            .into_iter()
            .next();
        match outcome {
            Some(MediaOutcome::Pending) => {
                self.keep(item.key, item.group);
                return Ok(());
            }
            Some(MediaOutcome::Inserted) => *inserted += 1,
            Some(MediaOutcome::Updated | MediaOutcome::Unchanged) => {}
            _ => return Ok(()),
        }
        let marked = matches!(outcome, Some(MediaOutcome::Updated));
        let Some(message) = store.message(id).map_err(|e| ("places", e.code()))? else { return Ok(()) };
        let saved = store
            .store_readable(account, thread, id, &message.sender_id, Readable::Place(place))
            .map_err(|e| ("places", e.code()))?;
        *changed += usize::from(saved || marked);
        if let Some(target_id) = item.group.reply {
            replies.push(ReplyLink { thread_id: item.key.0, message_id: item.key.1, target_id });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_connector::tests::{message, thread};
    use messenger_protocol::lightspeed::{MessageEdit, UnsentMessage, XmaCard};

    struct Fixture {
        root: PathBuf,
        db: InboxStore,
        shared: Shared,
        pages: Incoming,
        sequence: u64,
    }

    impl Fixture {
        fn new() -> Self {
            let root =
                std::env::temp_dir().join(format!("media-fixture-{}", rand::random::<u64>()));
            std::fs::create_dir(&root).unwrap();
            let path = root.join("db");
            let shared = Shared::new(false);
            shared.inbox.set((path.clone(), "7".into())).unwrap();
            let db = InboxStore::open(&path, "7").unwrap();
            let mut fixture = Fixture {
                root,
                db,
                shared,
                pages: Incoming::default(),
                sequence: 0,
            };
            fixture.apply(&[
                thread(42, 1, "plain"),
                thread(43, 2, "other"),
                thread(44, 15, "encrypted"),
            ]);
            fixture
        }

        fn apply(&mut self, records: &[Record]) -> (usize, usize) {
            let (threads, messages) = map_records(records);
            self.pages
                .apply_page(
                    &self.shared,
                    &mut self.db,
                    "7",
                    records,
                    &threads,
                    messages,
                    &mut self.sequence,
                )
                .unwrap()
        }

        fn parts(&self, id: &str) -> Vec<Link> {
            lock(&self.shared.pictures)
                .attachments
                .parts("42", id)
                .to_vec()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    fn part(id: &str, thread: i64, index: u32, mime: &str) -> Record {
        Record::Attachment(AttachmentRef { card: None, timestamp_ms: None,
            kind: AttachmentKind::Blob,
            preview_url: Some(format!("https://example.fbcdn.net/preview-{index}")),
            thread_key: Some(thread),
            message_id: id.into(),
            index: Some(index),
            attachment_id: Some(format!("item-{index}")),
            filename: Some(format!("synthetic-{index}")),
            url: Some(format!("https://example.fbcdn.net/item-{index}")),
            mime: Some(mime.into()),
        })
    }
    fn unsend(id: &str, thread: i64) -> Record {
        Record::MessageUnsent(UnsentMessage {
            thread_key: thread,
            message_id: id.into(),
            unsent_at_ms: Some(2),
        })
    }

    const CDN: &str = "https://scontent.fbcdn.net/synthetic-picture";

    fn xma(id: &str, thread: i64, item: &str, card: XmaCard) -> Record {
        let Record::Attachment(mut row) = part(id, thread, 0, "image/jpeg") else { panic!() };
        (row.kind, row.attachment_id, row.url, row.preview_url) = (AttachmentKind::Xma, Some(item.into()), None, None);
        row.card = Some(Box::new(card));
        Record::Attachment(row)
    }

    fn titled(title: &str, picture: &str) -> XmaCard {
        XmaCard { title: Some(title.into()), pictures: vec![picture.into()], ..XmaCard::default() }
    }

    fn button(id: &str, thread: i64, item: &str, url: &str) -> Record {
        Record::AttachmentCta(AttachmentCta { thread_key: thread, message_id: id.into(), attachment_id: Some(item.into()),
            kind: Some("xma_web_url".into()), action_url: Some(url.into()), native_url: Some("fb://synthetic".into()) })
    }

    fn sent(id: &str, thread: i64, text: &str) -> Record {
        let mut row = message(id, thread, Some(text));
        row.has_attachments = true;
        Record::Message(row)
    }

    impl Fixture {
        fn card(&self, id: &str) -> Option<MessageCard> {
            self.db.message_card("7", "42", id).unwrap()
        }
        /// The picture of a card, and the addresses asked for to get it.
        fn picture(&self, id: &str) -> (Option<Vec<u8>>, Vec<String>) {
            let mut requests = Vec::new();
            let bytes = self.shared.card_picture("42", id, |url| {
                requests.push(url.to_owned());
                Some(vec![1, 2])
            }, || panic!("a plain chat has no sealed preview"));
            (bytes.map(|b| b.to_vec()), requests)
        }
    }

    #[test]
    fn a_shared_link_shows_its_card_with_or_without_text() {
        let mut f = Fixture::new();
        let wrapped = "https://l.facebook.com/l.php?u=https%3A%2F%2Fexample.org%2Fstory&h=synthetic";
        let page = [sent("a", 42, ""), xma("a", 42, "one", titled("Story", CDN)), button("a", 42, "one", wrapped),
            sent("b", 42, "see example.org/b"), xma("b", 42, "two", titled("Page", CDN)),
            button("b", 42, "two", "https://example.org/b"), button("b", 42, "other", "https://example.org/wrong")];
        assert_eq!(f.apply(&page), (2, 1));
        assert_eq!(f.db.message("a").unwrap().unwrap().body, "");
        assert_eq!(f.db.message("b").unwrap().unwrap().body, "see example.org/b");
        assert_eq!(f.db.message_detail("a").unwrap().kind, MessageKind::Text);
        let card = f.card("a").unwrap();
        assert_eq!((card.url.as_str(), card.host.as_str(), card.shared, card.count), ("https://example.org/story", "example.org", false, 1));
        assert_eq!(f.card("b").unwrap().url, "https://example.org/b");
        assert!(f.pages.pending.is_empty());
        // Neither card is a download.
        assert!(f.shared.parts("42", "a").is_none() && f.parts("a").is_empty());
        assert_eq!(f.apply(&page), (0, 0));
    }

    fn pointed(id: &str, item: &str, url: &str, kind: &str) -> Record {
        Record::AttachmentCta(AttachmentCta { thread_key: 42, message_id: id.into(), attachment_id: Some(item.into()),
            kind: Some(kind.into()), action_url: None, native_url: Some(url.into()) })
    }

    #[test]
    fn a_plain_place_is_saved_from_the_address_of_its_button() {
        let mut f = Fixture::new();
        let card = |title: &str| XmaCard { title: Some(title.into()), subtitle: Some("12 Synthetic Road".into()),
            ..XmaCard::default() };
        let here = "messenger://location_share?lat=10.5&long=-106.25";
        let page = [sent("a", 42, ""), xma("a", 42, "one", card("Pinned spot")), pointed("a", "one", here, "xma_map"),
            sent("b", 42, "coming"), xma("b", 42, "two", card("Live")),
            pointed("b", "two", here, "xma_live_location_sharing"),
            // Another form of address stays the card it was.
            sent("c", 42, ""), xma("c", 42, "three", card("Elsewhere")),
            pointed("c", "three", "fb://synthetic?lat=1&long=2", "xma_map")];
        f.apply(&page);
        for (id, kind, live) in [("a", MessageKind::Location, false), ("b", MessageKind::LiveLocation, true)] {
            let detail = f.db.message_detail(id).unwrap();
            assert_eq!(detail.kind, kind, "{id}");
            assert!(f.card(id).is_none(), "{id}");
            let place = detail.place.as_ref().unwrap();
            assert_eq!((place.latitude_e7, place.longitude_e7, place.live), (105_000_000, -1_062_500_000, live));
            assert_eq!(place.address, "12 Synthetic Road");
        }
        assert_eq!(f.db.message("b").unwrap().unwrap().body, "coming");
        assert_eq!(f.db.message_detail("c").unwrap().kind, MessageKind::Text);
        assert_eq!(f.card("c").unwrap().title, "Elsewhere");
        assert_eq!(f.apply(&page), (0, 0));
        // Unsending takes the place with it.
        f.apply(&[unsend("a", 42)]);
        assert!(f.db.message_detail("a").unwrap().place.is_none());
    }

    #[test]
    fn a_card_that_arrives_first_waits_and_a_later_one_updates_it() {
        let mut f = Fixture::new();
        assert_eq!(f.apply(&[xma("a", 42, "one", titled("First", CDN))]), (0, 0));
        assert!(f.db.message("a").unwrap().is_none());
        // Its button can follow on a later page while it waits.
        assert_eq!(f.apply(&[button("a", 42, "one", "https://example.org/")]), (0, 0));
        assert_eq!(f.apply(&[sent("a", 42, "")]), (1, 0));
        assert_eq!(f.card("a").unwrap().url, "https://example.org/");
        assert_eq!(f.apply(&[xma("a", 42, "one", titled("First", CDN))]), (0, 0));
        assert_eq!(f.apply(&[xma("a", 42, "one", titled("Renamed", CDN))]), (0, 1));
        assert_eq!(f.card("a").unwrap().title, "Renamed");
        assert_eq!(f.card("a").unwrap().url, "https://example.org/");
        // A button alone is for no message.
        assert_eq!(f.apply(&[button("zz", 42, "one", "https://example.org/")]), (0, 0));
        assert!(f.pages.pending.is_empty() && f.pages.parts == 0 && f.pages.text_bytes == 0);
    }

    #[test]
    fn several_cards_show_the_first_and_a_photo_keeps_its_place() {
        let mut f = Fixture::new();
        f.apply(&[sent("a", 42, ""), xma("a", 42, "one", titled("One", CDN)), xma("a", 42, "two", titled("Two", CDN)),
            xma("a", 42, "empty", XmaCard::default()), sent("p", 42, ""), part("p", 42, 0, "image/png"),
            xma("p", 42, "three", titled("Beside", CDN))]);
        let card = f.card("a").unwrap();
        assert_eq!((card.title.as_str(), card.count), ("One", 2));
        assert_eq!(f.db.message_detail("p").unwrap().kind, MessageKind::Image);
        assert_eq!(f.card("p").unwrap().title, "Beside");
        // The card's picture never joins the photo's downloads.
        assert_eq!(f.parts("p").len(), 1);
        // A card with nothing to show keeps the placeholder.
        f.apply(&[sent("n", 42, ""), xma("n", 42, "one", XmaCard::default())]);
        assert_eq!(f.db.message_detail("n").unwrap().kind, MessageKind::Other);
        assert!(f.card("n").is_none());
    }

    #[test]
    fn a_card_picture_is_only_ever_asked_of_the_cdn() {
        let mut f = Fixture::new();
        let outside = XmaCard { title: Some("Outside".into()), pictures: vec![
            "https://example.org/p.jpg".into(), "https://scontent.fbcdn.net.example.org/p.jpg".into(),
            "http://scontent.fbcdn.net/p.jpg".into(), "https://user@scontent.fbcdn.net/p.jpg".into()], ..XmaCard::default() };
        let mut mixed = outside.clone();
        mixed.pictures.push(CDN.into());
        f.apply(&[sent("a", 42, ""), xma("a", 42, "one", outside), sent("b", 42, ""), xma("b", 42, "one", mixed)]);
        assert_eq!(f.card("a").unwrap().picture, "");
        assert_eq!(f.picture("a"), (None, vec![]));
        assert_eq!(f.picture("b"), (Some(vec![1, 2]), vec![CDN.to_owned()]));
        // The address is checked again before any request, whatever was saved.
        let forged = MessageCard { picture: "https://example.org/p.jpg".into(), ..f.card("b").unwrap() };
        let item = PlainCard { thread: "42", id: "b", original: None, card: &forged, card_only: true };
        assert_eq!(f.db.apply_plain_cards("7", &[item]).unwrap(), [MediaOutcome::Updated]);
        assert_eq!(f.picture("b"), (None, vec![]));
    }

    #[test]
    fn unsent_and_closed_messages_get_no_card() {
        let mut f = Fixture::new();
        f.apply(&[sent("a", 42, ""), xma("a", 42, "one", titled("One", CDN))]);
        f.apply(&[unsend("a", 42)]);
        assert!(f.card("a").is_none());
        assert_eq!(f.apply(&[sent("a", 42, ""), xma("a", 42, "one", titled("One", CDN))]).0, 0);
        assert!(f.card("a").is_none());
        assert_eq!(f.picture("a"), (None, vec![]));
        // An encrypted chat takes no gateway card.
        assert_eq!(f.apply(&[sent("s", 44, ""), xma("s", 44, "one", titled("One", CDN))]), (0, 0));
        assert!(f.db.message("s").unwrap().is_none() && f.pages.pending.is_empty());
    }

    #[test]
    fn either_order_and_metadata_last_create_one_row_with_all_valid_parts() {
        for order in [
            [0, 1, 2],
            [0, 2, 1],
            [1, 0, 2],
            [1, 2, 0],
            [2, 0, 1],
            [2, 1, 0],
        ] {
            let mut f = Fixture::new();
            let events = [
                thread(77, 1, "late"),
                Record::Message(message("a", 77, None)),
                part("a", 77, 0, "image/png"),
            ];
            let mut inserted = 0;
            for n in order {
                inserted += f.apply(std::slice::from_ref(&events[n])).0;
            }
            assert_eq!(inserted, 1, "{order:?}");
            assert_eq!(
                f.shared.attachment_kind("77", "a"),
                Some((MessageKind::Image, false))
            );
            assert_eq!(
                lock(&f.shared.pictures).attachments.parts("77", "a").len(),
                1
            );
            assert_eq!(f.apply(&events), (0, 0));
            assert!(f.pages.pending.is_empty());
        }
    }

    #[test]
    fn unknown_route_does_not_publish_a_caption_until_plain_metadata_arrives() {
        let mut f = Fixture::new();
        for key in [71, 72] {
            let id = format!("unknown-{key}");
            f.apply(&[
                Record::Message(message(&id, key, Some("album"))),
                part(&id, key, 0, "image/png"),
            ]);
            assert!(f.db.message(&id).unwrap().is_none());
        }
        assert_eq!(f.pages.text_bytes, 10);
        f.apply(&[thread(71, 15, "private"), thread(72, 1, "plain")]);
        assert_eq!(f.pages.text_bytes, 0);
        assert!(f.db.message("unknown-71").unwrap().is_none());
        assert_eq!(f.db.message("unknown-72").unwrap().unwrap().body, "album");
    }

    #[test]
    fn late_file_preserves_edited_caption_replies_and_reactions() {
        let mut f = Fixture::new();
        let mut caption = message("caption", 42, Some("original"));
        caption.reply_to_message_id = Some("target".into());
        f.apply(&[
            Record::Message(message("target", 42, Some("quote"))),
            Record::Message(caption.clone()),
        ]);
        f.apply(&[Record::MessageEdited(MessageEdit {
            message_id: "caption".into(),
            text: "corrected".into(),
            edit_count: 2,
        })]);
        f.db.apply_reaction("7", "caption", "8", "👍", 1).unwrap();
        let before = f.db.message_detail("caption").unwrap();
        assert!(before.edited && before.reply.is_some() && !before.reactions.is_empty());
        assert_eq!(
            f.apply(&[part("caption", 42, 1, "application/pdf")]),
            (0, 1)
        );
        let mut after = f.db.message_detail("caption").unwrap();
        assert_eq!(after.kind, MessageKind::Document);
        after.kind = MessageKind::Text;
        assert_eq!(after, before);
        assert_eq!(f.db.message("caption").unwrap().unwrap().body, "corrected");
        let wrong = part("caption", 43, 0, "image/png");
        assert_eq!(f.apply(&[wrong]), (0, 0));
        caption.sender_id = Some(1);
        assert_eq!(
            f.apply(&[
                Record::Message(caption),
                part("caption", 42, 0, "image/png")
            ]),
            (0, 0)
        );
        assert_eq!(f.parts("caption").len(), 1);
        assert_eq!(
            f.db.message_detail("caption").unwrap().kind,
            MessageKind::Document
        );
    }

    #[test]
    fn numbered_parts_merge_and_refresh_without_switching_old_selections() {
        let mut f = Fixture::new();
        let records = [
            part("a", 42, 2, "video/mp4"),
            Record::Message(message("a", 42, Some("album"))),
            part("a", 42, 1, "application/pdf"),
            part("a", 42, 2, "video/mp4"),
        ];
        assert_eq!(f.apply(&records), (1, 0));
        assert_eq!(f.apply(&records), (0, 0));
        let choices = f.shared.parts("42", "a").unwrap();
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[0].kind, MessageKind::Document);
        assert_eq!(choices[0].filename.as_deref(), Some("synthetic-1"));
        assert_eq!(choices[1].kind, MessageKind::Video);
        assert!(choices[0].token > 0 && choices[1].token != choices[0].token);
        assert!(f.shared.parts("43", "a").is_none());
        let initial = f.parts("a");
        assert_eq!(initial.len(), 2);
        assert_eq!(initial[0].index, Some(1));
        assert_eq!(f.apply(&[part("a", 42, 0, "image/png")]), (0, 1));
        assert_eq!(
            f.shared.attachment_kind("42", "a"),
            Some((MessageKind::Image, false))
        );
        let Record::Attachment(mut refresh) = part("a", 42, 1, "application/pdf") else {
            unreachable!()
        };
        refresh.url = Some("https://example.fbcdn.net/renewed".into());
        assert_eq!(f.apply(&[Record::Attachment(refresh)]), (0, 1));
        let parts = f.parts("a");
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[1].index, Some(1));
        assert_ne!(parts[1].token, initial[0].token);
        assert_eq!(parts[2].token, initial[1].token);
        assert!(
            lock(&f.shared.pictures)
                .attachments
                .selected("42", "a", initial[0].token)
                .is_none()
        );
        let file = EncryptedFileStore::new(&f.root, "7", &[4; 32])
            .unwrap()
            .plain_links();
        save(&f.shared, Some(&file));
        let loaded = Links::load(&file).unwrap();
        for (a, b) in loaded.parts("42", "a").iter().zip(&parts) {
            assert!(a.url == b.url && a.kind == b.kind && a.filename == b.filename);
        }
        assert_eq!(loaded.len(), 3);
        let bytes = std::fs::read(file.path()).unwrap();
        for private in ["synthetic-1", "renewed", "fbcdn"] {
            assert!(
                !bytes
                    .windows(private.len())
                    .any(|s| s == private.as_bytes())
            );
        }
    }

    #[test]
    fn video_only_fetches_a_distinct_approved_still_for_the_current_primary() {
        let mut f = Fixture::new();
        f.apply(&[
            Record::Message(message("clip", 42, None)),
            part("clip", 42, 1, "video/mp4"),
        ]);
        let token = f.parts("clip")[0].token;
        assert!(
            f.shared
                .plain_preview("42", "clip", token, |url| {
                    assert!(url.ends_with("preview-1"));
                    Some(vec![5])
                })
                .is_some()
        );
        let Record::Attachment(mut a) = part("clip", 42, 0, "video/mp4") else {
            unreachable!()
        };
        a.preview_url = Some("https://example.invalid/still".into());
        f.apply(&[Record::Attachment(a)]);
        for selected in [0, token, f.parts("clip")[0].token] {
            assert!(
                f.shared
                    .plain_preview("42", "clip", selected, |_| panic!("no request"))
                    .is_none()
            );
        }
    }

    #[test]
    fn early_and_late_withdrawals_survive_replay_and_reopen() {
        let mut f = Fixture::new();
        let media = || {
            [
                Record::Message(message("a", 42, Some("caption"))),
                part("a", 42, 1, "image/png"),
            ]
        };
        f.apply(&[part("a", 42, 0, "application/pdf")]);
        f.apply(&[unsend("a", 42)]);
        assert!(f.pages.pending.is_empty());
        f.db = InboxStore::open(&f.root.join("db"), "7").unwrap();
        assert_eq!(f.apply(&media()), (0, 0));
        f.apply(&[Record::Message(message("a", 42, Some("caption")))]);
        assert!(f.db.message("a").unwrap().is_none());
        assert!(f.parts("a").is_empty());
        f.apply(&[Record::Message(message("a", 43, Some("other")))]);
        assert_eq!(f.db.message("a").unwrap().unwrap().thread_id, "43");

        let second = || {
            [
                Record::Message(message("b", 42, None)),
                part("b", 42, 0, "image/png"),
            ]
        };
        assert_eq!(f.apply(&second()), (1, 0));
        assert_eq!(f.apply(&[unsend("b", 43)]), (0, 0));
        assert_eq!(f.parts("b").len(), 1);
        assert_eq!(f.apply(&[unsend("b", 42)]), (0, 1));
        assert_eq!(f.apply(&second()), (0, 0));
        assert!(f.parts("b").is_empty() && f.db.message_detail("b").unwrap().unsent);
        assert!(f.shared.attachment_kind("42", "b").is_none());
    }

    #[test]
    fn encrypted_threads_closed_chats_and_external_cards_do_not_get_links() {
        let mut f = Fixture::new();
        f.apply(&[
            Record::Message(message("a", 44, Some("denied"))),
            part("a", 44, 0, "image/png"),
        ]);
        assert!(f.db.message("a").unwrap().is_none());
        let Record::Attachment(mut external) = part("b", 42, 0, "image/png") else {
            unreachable!()
        };
        external.kind = AttachmentKind::Xma;
        f.apply(&[
            Record::Message(message("b", 42, None)),
            Record::Attachment(external),
        ]);
        assert_eq!(f.db.message_detail("b").unwrap().kind, MessageKind::Other);
        assert!(f.parts("b").is_empty());
        f.apply(&[part("c", 42, 0, "image/png")]);
        assert_eq!(f.pages.parts, 1);
        f.apply(&[Record::ThreadMovedToEncrypted { thread_key: 42 }]);
        assert_eq!(f.pages.parts, 0);
        f.apply(&[
            thread(42, 1, "replay"),
            Record::Message(message("c", 42, Some("denied"))),
            part("c", 42, 0, "image/png"),
        ]);
        assert!(f.parts("c").is_empty() && f.db.message("c").unwrap().is_none());
        assert!(
            f.db.withdraw_plain("8", &[("42".into(), "b".into())])
                .is_err()
        );
        assert!(f.db.apply_plain_media("8", &[]).is_err());
    }

    #[test]
    fn deletion_drops_pending_parts_and_replays_cannot_republish_them() {
        use messenger_protocol::lightspeed::DeletedMessage;
        let mut f = Fixture::new();
        let remove = |thread_key| {
            Record::MessageDeleted(DeletedMessage {
                thread_key,
                message_id: "a".into(),
            })
        };
        let album = || {
            [
                Record::Message(message("a", 42, Some("private caption"))),
                part("a", 42, 0, "image/png"),
            ]
        };
        f.apply(&album());
        assert_eq!(f.parts("a").len(), 1);
        assert_eq!(f.apply(&[remove(43)]), (0, 0));
        assert_eq!(f.parts("a").len(), 1);
        let mut replacement = vec![
            remove(42),
            Record::ThreadDeleted { thread_key: 42 },
            thread(42, 1, "plain"),
        ];
        replacement.extend(album());
        removals::retain_final(&mut replacement);
        assert_eq!(replacement.len(), 3);
        assert_eq!(f.apply(&replacement), (0, 0));
        assert_eq!(f.parts("a").len(), 1);
        assert_eq!(f.apply(&[remove(42)]), (0, 1));
        assert!(f.parts("a").is_empty() && f.db.message("a").unwrap().is_none());
        assert_eq!(f.apply(&album()), (0, 0));
        f.apply(&[part("a", 42, 0, "video/mp4")]);
        assert!(f.parts("a").is_empty() && f.pages.pending.is_empty());
        f.apply(&[part("orphan", 42, 0, "audio/aac")]);
        assert_eq!(f.pages.parts, 1);
        f.apply(&[Record::MessageDeleted(DeletedMessage {
            thread_key: 42,
            message_id: "orphan".into(),
        })]);
        assert_eq!(f.pages.parts, 0);
        f.apply(&[Record::Message(message("orphan", 42, Some("later")))]);
        assert!(f.db.message("orphan").unwrap().is_none());
    }

    #[test]
    fn clear_retires_only_one_route_and_rejects_pre_clear_backfill_after_reopening() {
        let mut f = Fixture::new();
        let revision = f.shared.route_revision("42".into());
        let keep = f.shared.route_revision("43".into());
        let album = || {
            [
                Record::Message(message("a", 42, Some("photo"))),
                part("a", 42, 0, "image/png"),
            ]
        };
        f.apply(&album());
        f.apply(&[part("pending", 42, 0, "audio/aac")]);
        f.apply(&[Record::Message(message("b", 43, Some("keep")))]);
        assert_eq!(f.apply(&[Record::ThreadDeleted { thread_key: 42 }]), (0, 1));
        assert_ne!(revision, f.shared.route_revision("42".into()));
        assert_eq!(keep, f.shared.route_revision("43".into()));
        assert!(f.db.message("b").unwrap().is_some());
        assert!(f.parts("a").is_empty() && f.pages.pending.is_empty());
        assert!(!plain::plain_thread(&f.db, "7", "42"));
        let Record::Thread(mut revived) = thread(42, 1, "new") else {
            unreachable!()
        };
        revived.last_activity_ms = Some(1_700_000_000_600);
        let mut fresh = message("new", 42, Some("new caption"));
        fresh.timestamp_ms = revived.last_activity_ms;
        f.db = InboxStore::open(&f.root.join("db"), "7").unwrap();
        f.apply(&album());
        f.apply(&[
            Record::Thread(revived),
            Record::Message(fresh),
            part("new", 42, 0, "image/png"),
        ]);
        assert!(f.db.message("a").unwrap().is_none());
        assert!(f.parts("a").is_empty());
        assert_eq!(f.parts("new").len(), 1);
        assert_eq!(
            f.db.history_page("7", "42", None, 50)
                .unwrap()
                .messages
                .len(),
            1
        );
    }

    #[test]
    fn thread_delete_never_clears_an_encrypted_or_concurrently_cut_over_chat() {
        let mut f = Fixture::new();
        f.apply(&[Record::Message(message("prior", 42, Some("prior")))]);
        f.apply(&[
            Record::ThreadDeleted { thread_key: 42 },
            Record::ThreadMovedToEncrypted { thread_key: 42 },
            Record::ThreadDeleted { thread_key: 44 },
        ]);
        assert!(f.db.thread_meta("42").unwrap().unwrap().encrypted);
        assert!(f.db.thread_meta("44").unwrap().unwrap().encrypted);
        assert!(f.db.message("prior").unwrap().is_some());
    }

    #[test]
    fn messages_in_the_chat_with_yourself_make_it_a_plain_one_to_one_you_can_write_in() {
        use crate::web_connector::{SEND_PLAIN, SEND_READ_ONLY, send_kind};
        let mut f = Fixture::new();
        let path = f.root.join("db");
        // The account is "7". Nothing is known of its own chat until a message of it arrives.
        assert!(f.db.thread_meta("7").unwrap().is_none());
        assert_eq!(send_kind(&path, "7", "7"), SEND_READ_ONLY);
        // A message of someone else's chat makes nothing.
        f.apply(&[Record::Message(message("elsewhere", 43, Some("hi")))]);
        assert!(f.db.thread_meta("7").unwrap().is_none());
        let mut own = message("mid.self", 7, Some("sample note"));
        own.sender_id = Some(7);
        own.timestamp_ms = Some(1_700_000_000_900);
        f.apply(&[Record::Message(own.clone())]);
        let row = f.db.thread_meta("7").unwrap().unwrap();
        assert_eq!((row.kind, row.encrypted, row.name, row.last_activity_ms), (1, false, None, 1_700_000_000_900));
        assert!(f.db.is_participant("7", "7", "7").unwrap());
        assert_eq!(f.db.message("mid.self").unwrap().unwrap().thread_id, "7");
        assert_eq!(send_kind(&path, "7", "7"), SEND_PLAIN);
        assert!(crate::web_connector::plain::open_plain_thread(&f.db, "7", "7"));
        // Repeating it changes nothing, and the participant list is not doubled.
        f.apply(&[Record::Message(own)]);
        assert_eq!(f.db.thread_meta("7").unwrap().unwrap().last_activity_ms, 1_700_000_000_900);
        // Its title is the account's own saved name.
        f.db.upsert_contacts("7", &[ContactName { contact_id: "7".into(), name: Some("Me Synthetic".into()) }]).unwrap();
        let mut reader = InboxReader::default();
        let titled = reader.thread_metas_page(&path, "7", None, 20).unwrap().threads;
        assert_eq!(titled.iter().find(|t| t.thread_id == "7").unwrap().name.as_deref(), Some("Me Synthetic"));
    }

    #[test]
    fn the_chat_with_yourself_is_made_for_messages_saved_before_and_never_over_another_row() {
        let mut f = Fixture::new();
        // A message saved with no row, as an earlier build left it.
        let old = InboxMessage { id: "mid.old".into(), thread_id: "7".into(), sender_id: "7".into(),
            body: "sample note".into(), timestamp_ms: 1_700_000_000_700 };
        persist(&mut f.db, "7", &[], &[old], &mut 0).unwrap();
        assert!(f.db.thread_meta("7").unwrap().is_none());
        f.apply(&[Record::Message(message("elsewhere", 43, Some("hi")))]);
        let row = f.db.thread_meta("7").unwrap().unwrap();
        assert_eq!((row.kind, row.encrypted, row.last_activity_ms), (1, false, 1_700_000_000_700));
        // A row that is already there, here a cutover, is never replaced by a plain one.
        let mut f = Fixture::new();
        f.apply(&[Record::ThreadMovedToEncrypted { thread_key: 7 }]);
        let mut own = message("mid.self", 7, Some("hi"));
        own.sender_id = Some(7);
        f.apply(&[Record::Message(own)]);
        let row = f.db.thread_meta("7").unwrap().unwrap();
        assert!(row.encrypted);
        assert!(!f.db.is_participant("7", "7", "7").unwrap());
        // A page that deletes or encrypts it, or describes it, makes none of its own.
        let mut f = Fixture::new();
        let mut own = message("mid.self", 7, Some("hi"));
        own.sender_id = Some(7);
        f.apply(&[Record::Message(own.clone()), Record::ThreadDeleted { thread_key: 7 }]);
        assert!(f.db.thread_meta("7").unwrap().is_none());
        f.apply(&[thread(7, 2, "Described"), Record::Message(own)]);
        assert_eq!(f.db.thread_meta("7").unwrap().unwrap().kind, 2);
        assert!(!f.db.is_participant("7", "7", "7").unwrap());
    }

    #[test]
    fn a_one_member_encrypted_chat_stays_read_only() {
        use crate::web_connector::{SEND_READ_ONLY, send_kind};
        let mut f = Fixture::new();
        f.apply(&[thread(1000000000000071, 15, "")]);
        f.db.apply_participants("7", &[ParticipantChange::Add { thread_id: "1000000000000071".into(), contact_id: "7".into() }]).unwrap();
        assert_eq!(send_kind(&f.root.join("db"), "7", "1000000000000071"), SEND_READ_ONLY);
    }

    #[test]
    fn missing_sticker_source_and_unmatched_pages_stay_bounded() {
        let mut f = Fixture::new();
        let mut m = message("a", 42, None);
        m.sticker_id = Some(123);
        f.apply(&[Record::Message(m)]);
        assert!(f.shared.sticker("42", "a").is_none());
        let Record::Attachment(mut a) = part("a", 42, 0, "image/webp") else {
            unreachable!()
        };
        a.kind = AttachmentKind::Sticker;
        f.apply(&[Record::Attachment(a)]);
        assert_eq!(f.shared.sticker("42", "a"), Some(123));
        let mut records = Vec::new();
        for i in 0..MAX_WAITING + 40 {
            for j in 0..3 {
                records.push(part(&format!("u{i}"), 42, j, "image/png"));
            }
        }
        f.apply(&records);
        assert!(f.pages.pending.len() <= MAX_WAITING && f.pages.parts <= MAX_WAITING_PARTS);
        assert_eq!(lock(&f.shared.pictures).attachments.len(), 1);
        let mut album = vec![Record::Message(message("album", 42, None))];
        for i in (0..64).rev() {
            album.push(part("album", 42, i, "image/png"));
        }
        f.apply(&album);
        let kept = f.parts("album");
        assert_eq!(kept.len(), MAX_PARTS);
        assert_eq!(kept[0].index, Some(0));
        assert_eq!(kept.last().unwrap().index, Some((MAX_PARTS - 1) as u32));
    }
}
