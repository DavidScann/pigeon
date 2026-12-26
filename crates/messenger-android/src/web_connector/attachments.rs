//! Plain media locators. Their URLs can authorize a download, so keep only
//! a bounded, account-encrypted index in the app's no-backup directory.
//! There is no plaintext on-disk fallback when the account key is missing.

mod incoming;
mod selection;
pub(super) use incoming::{Incoming, Listed, listed};

use super::*;
use crate::e2ee_store::EncryptedFileStore;
use messenger_core::sqlite::inbox::{InboxReader, MessageKind};
use messenger_protocol::connector::sent_about;
use serde::{Deserialize, Serialize};

/// Links in memory. An older one is asked for again when it is shown: see `lost_links`.
const MAX_LINKS: usize = 2_048;
/// Links kept across a restart, of the messages sent last.
const MAX_SAVED: usize = 512;
const MAX_INDEX_BYTES: usize = 6 * 1024 * 1024;

const MAX_PARTS: usize = 32;
/// Selection tokens of server-listed links start here, so they never repeat a saved one.
const HELD_TOKENS: i64 = 1 << 40;
pub(super) type Key = (String, String);

// A repeated key on disk is another attachment of the same message. Old
// single-link files do not include a kind, filename, position or part ID.
#[derive(Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Link {
    pub url: String,
    pub sticker: Option<i64>,
    #[serde(default)]
    pub kind: Option<i64>,
    #[serde(default)]
    pub preview: Option<String>,
    #[serde(default)]
    pub index: Option<u32>,
    #[serde(default)]
    pub attachment_id: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    /// How long a video plays, as its row said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playable_ms: Option<u32>,
    /// The page to ask for a new address, when it is not the usual one for the kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    /// Local selection token. Replacing a link invalidates stale UI choices.
    #[serde(skip)]
    pub token: i64,
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
}

impl Link {
    fn valid(&self) -> bool {
        self.sticker.is_none_or(|s| {
            s > 0
                && self
                    .kind
                    .is_none_or(|kind| kind == MessageKind::Sticker.code())
        }) && self.kind.is_none_or(|k| (1..=6).contains(&k))
            && self.attachment_id.as_deref().is_none_or(valid_id)
            && self.filename.as_deref().is_none_or(valid_id)
            && self.preview.as_deref().is_none_or(|address| {
                !address.chars().any(char::is_control)
                    && messenger_e2ee::media::avatar_url(address).is_some()
            })
            && self.fallback.as_deref().is_none_or(messenger_protocol::web_session::file_address::valid)
            && !self.url.chars().any(char::is_control)
            && messenger_e2ee::media::avatar_url(&self.url).is_some()
    }

    fn same_part(&self, other: &Self) -> bool {
        match (&self.attachment_id, &other.attachment_id) {
            (Some(a), Some(b)) => a == b,
            _ => {
                self.url == other.url
                    || self.index == other.index && self.index.is_some()
                    || self.kind.is_none()
                    || other.kind.is_none()
            }
        }
    }

    pub(super) fn display_kind(&self, legacy: MessageKind) -> MessageKind {
        self.kind.and_then(MessageKind::from_code).unwrap_or(legacy)
    }
}

/// Only the socket writer merges and publishes groups. Workers get immutable
/// snapshots and must resolve a selection token again after a transfer.
fn merge(parts: &mut Vec<Link>, mut part: Link) {
    if let Some(existing) = parts.iter_mut().find(|p| p.same_part(&part)) {
        part.attachment_id = part
            .attachment_id
            .or_else(|| existing.attachment_id.clone());
        part.index = part.index.or(existing.index);
        part.playable_ms = part.playable_ms.or(existing.playable_ms);
        part.fallback = part.fallback.or_else(|| existing.fallback.clone());
        part.filename = part.filename.or_else(|| existing.filename.clone());
        if part.kind == Some(MessageKind::Sticker.code()) {
            part.sticker = part.sticker.or(existing.sticker);
        }
        part.token = existing.token;
        if part == *existing {
            return;
        }
        // A newer address of the same attachment: what was chosen or is being played goes on.
        if part.attachment_id.is_none() || part.attachment_id != existing.attachment_id || part.kind != existing.kind {
            part.token = 0;
        }
        *existing = part;
    } else {
        parts.push(part);
    }
    parts.sort_by_key(|p| p.index.unwrap_or(u32::MAX));
    parts.truncate(MAX_PARTS);
}

#[derive(Default)]
pub(super) struct Links {
    entries: HashMap<Key, Vec<Link>>,
    order: VecDeque<Key>,
    size: usize,
    next: i64,
    dirty: bool,
    /// Links the server listed for the shared media screen. Memory only: never saved, and never
    /// seen by the sync.
    held: HashMap<Key, Vec<Link>>,
    held_next: i64,
}

impl Links {
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.size
    }

    /// The length of a message that is one video, in seconds. One shorter than that counts as one.
    pub(super) fn video_seconds(&self, thread: &str, id: &str) -> Option<u32> {
        match self.parts(thread, id) {
            [only] => only.playable_ms.map(|ms| (ms / 1000).max(1)),
            _ => None,
        }
    }

    pub(super) fn parts(&self, thread: &str, id: &str) -> &[Link] {
        self.entries
            .get(&(thread.to_owned(), id.to_owned()))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn get(&self, thread: &str, id: &str) -> Option<&Link> {
        self.parts(thread, id).first()
    }

    /// What a tile or the viewer may use: the saved links, else the ones the server listed.
    pub(super) fn shown(&self, thread: &str, id: &str) -> &[Link] {
        let saved = self.parts(thread, id);
        if !saved.is_empty() {
            return saved;
        }
        self.held
            .get(&(thread.to_owned(), id.to_owned()))
            .map_or(&[], Vec::as_slice)
    }

    pub(super) fn selected(&self, thread: &str, id: &str, token: i64) -> Option<&Link> {
        self.shown(thread, id)
            .iter()
            .find(|p| p.token == token && token > 0)
    }

    /// Keep a server-listed link while the screen that asked for it is open.
    pub(super) fn hold(&mut self, key: Key, link: Link) {
        if plain::key(&key.0).is_none() || !valid_id(&key.1) || !link.valid() {
            return;
        }
        let parts = self.held.entry(key).or_default();
        merge(parts, link);
        for part in parts {
            if part.token == 0 {
                self.held_next += 1;
                part.token = HELD_TOKENS + self.held_next;
            }
        }
    }

    /// A newer address of a part, or of its still. The part stays the same one.
    pub(super) fn renew(&mut self, thread: &str, id: &str, token: i64, address: &str, still: bool) {
        let key = (thread.to_owned(), id.to_owned());
        let saved = self.entries.get_mut(&key);
        let was_saved = saved.is_some();
        let Some(part) = saved.or_else(|| self.held.get_mut(&key))
            .and_then(|parts| parts.iter_mut().find(|part| part.token == token && token > 0)) else { return };
        if still {
            part.preview = Some(address.to_owned());
        } else {
            part.url = address.to_owned();
        }
        self.dirty |= was_saved;
    }

    pub(super) fn release_held(&mut self) {
        self.held.clear();
    }

    pub(super) fn remember(&mut self, key: Key, link: Link) {
        if plain::key(&key.0).is_none() || !valid_id(&key.1) || !link.valid() {
            return;
        }
        let mut parts = self.entries.get(&key).cloned().unwrap_or_default();
        merge(&mut parts, link);
        self.publish(key, parts);
    }

    fn publish(&mut self, key: Key, mut parts: Vec<Link>) -> bool {
        if parts.is_empty() || self.entries.get(&key) == Some(&parts) {
            return false;
        }
        if let Some(old) = self.entries.remove(&key) {
            self.size -= old.len();
            self.order.retain(|k| k != &key);
        }
        // Evict a whole message. Losing only its first item could silently
        // replace a displayed photo with another file on the next tap.
        while self.size + parts.len() > MAX_LINKS {
            let Some(old) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&old) {
                self.size -= removed.len();
            }
        }
        for part in &mut parts {
            if part.token == 0 {
                self.next += 1;
                part.token = self.next;
            }
        }
        self.size += parts.len();
        self.order.push_back(key.clone());
        self.entries.insert(key, parts);
        self.dirty = true;
        true
    }

    pub(super) fn forget(&mut self, thread: &str, id: Option<&str>) {
        let keep = |k: &Key| k.0 != thread || id.is_some_and(|id| id != k.1);
        self.held.retain(|k, _| keep(k));
        let before = self.entries.len();
        self.entries.retain(|k, _| keep(k));
        if before != self.entries.len() {
            self.order.retain(keep);
            self.size = self.entries.values().map(Vec::len).sum();
            self.dirty = true;
        }
    }

    // Copy the bounded list under the mutex, then serialize off the UI lock.
    fn snapshot(&mut self) -> Option<Vec<(Key, Link)>> {
        if !self.dirty {
            return None;
        }
        self.dirty = false;
        // Old pages come while scrolling back. They must not push out what a start shows first.
        let mut keys: Vec<&Key> = self.order.iter().collect();
        keys.sort_by_key(|key| sent_about(&key.1).unwrap_or(i64::MAX));
        let mut room = MAX_SAVED;
        let from = keys.iter().rposition(|key| match room.checked_sub(self.entries[*key].len()) {
            Some(left) => {
                room = left;
                false
            }
            None => true,
        });
        Some(
            keys[from.map_or(0, |at| at + 1)..]
                .iter()
                .flat_map(|k| self.entries[*k].iter().map(move |v| ((*k).clone(), v.clone())))
                .collect(),
        )
    }

    fn encode(rows: &[(Key, Link)]) -> Option<Zeroizing<Vec<u8>>> {
        // Escaped strings can exceed the byte budget even below the item
        // limit. Omit the oldest complete groups from the saved copy.
        let mut slice = rows;
        loop {
            let bytes = Zeroizing::new(serde_json::to_vec(slice).ok()?);
            if bytes.len() <= MAX_INDEX_BYTES {
                return Some(bytes);
            }
            let mut skip = (slice.len() / 4).max(1);
            while skip < slice.len() && slice[skip].0 == slice[skip - 1].0 {
                skip += 1;
            }
            slice = &slice[skip..];
        }
    }

    fn load(file: &EncryptedFileStore) -> Option<Self> {
        let bytes = file.read().ok()??;
        if bytes.len() > MAX_INDEX_BYTES {
            return None;
        }
        let rows: Vec<(Key, Link)> = serde_json::from_slice(&bytes).ok()?;
        if rows.len() > MAX_LINKS {
            return None;
        }
        let mut loaded = Self::default();
        for (key, link) in rows {
            loaded.remember(key, link);
        }
        loaded.dirty = false;
        Some(loaded)
    }
}

pub(super) fn restore(shared: &Shared, file: Option<&EncryptedFileStore>) {
    if let Some(index) = file.and_then(Links::load) {
        lock(&shared.pictures).attachments = index;
    }
}

pub(super) fn save(shared: &Shared, file: Option<&EncryptedFileStore>) {
    let Some(file) = file else { return };
    let Some(rows) = lock(&shared.pictures).attachments.snapshot() else {
        return;
    };
    let bytes = Links::encode(&rows);
    if !shared.stop.load(Ordering::Acquire) && bytes.is_none_or(|b| file.write(&b).is_err()) {
        lock(&shared.pictures).attachments.dirty = true;
        lock(&shared.status).note_error("storage: attachment links unavailable");
    }
}

thread_local! {
    static READER: std::cell::RefCell<InboxReader> = std::cell::RefCell::new(InboxReader::default());
}

impl Shared {
    /// Read on the caller's media worker. Never hold a session mutex during disk I/O.
    pub(super) fn attachment_kind(&self, thread: &str, id: &str) -> Option<(MessageKind, bool)> {
        if self.stop.load(Ordering::Acquire) || !valid_id(thread) || !valid_id(id) {
            return None;
        }
        let (path, owner) = self.inbox.get()?;
        let saved = READER
            .with_borrow_mut(|r| r.attachment_kind(path, owner, thread, id))
            .ok()?;
        // Of a message that is not saved here, only a server-listed link says what it is.
        saved.or_else(|| {
            let pictures = lock(&self.pictures);
            let first = pictures.attachments.shown(thread, id).first()?;
            Some((MessageKind::from_code(first.kind?)?, false))
        })
    }

    pub(super) fn sticker(&self, thread: &str, id: &str) -> Option<i64> {
        let sticker = lock(&self.pictures).attachments.get(thread, id)?.sticker?;
        (self.attachment_kind(thread, id) == Some((MessageKind::Sticker, false))).then_some(sticker)
    }
}

/// Keep the local tombstone and forget any direct link. Cross-thread IDs
/// and encrypted targets can never be modified by these records.
pub(super) fn withdrawals(
    shared: &Shared,
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let mut changes = Vec::new();
    for record in records {
        let (key, id) = match record {
            Record::MessageUnsent(m) => (m.thread_key, &m.message_id),
            Record::Message(m) if m.is_unsent => (m.thread_key, &m.message_id),
            Record::ThreadDeleted { thread_key }
            | Record::ThreadMovedToEncrypted { thread_key } => {
                lock(&shared.pictures)
                    .attachments
                    .forget(&thread_key.to_string(), None);
                continue;
            }
            _ => continue,
        };
        let thread = key.to_string();
        if key <= 0 || !valid_id(id) {
            continue;
        }
        lock(&shared.pictures).attachments.forget(&thread, Some(id));
        changes.push((thread, id.clone()));
    }
    if changes.is_empty() {
        return Ok(0);
    }
    let _writer = inbox_write_lock();
    let mut changed = 0;
    for chunk in changes.chunks(messenger_core::sqlite::inbox::MAX_CHANGES) {
        changed += store
            .withdraw_plain(account, chunk)
            .map_err(|e| ("unsend", e.code()))?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_protocol::lightspeed::UnsentMessage;
    const URL: &str = "https://example.fbcdn.net/synthetic.webp";
    fn link() -> Link {
        Link {
            url: URL.into(),
            sticker: Some(123),
            ..Link::default()
        }
    }

    #[test]
    fn a_video_keeps_its_length_through_a_new_link_and_a_save() {
        let part = |playable_ms| Link { url: URL.into(), kind: Some(MessageKind::Video.code()), playable_ms, ..Link::default() };
        let mut links = Links::default();
        let key = || ("42".to_owned(), "v".to_owned());
        links.remember(key(), part(Some(65_400)));
        links.remember(key(), part(None));
        assert_eq!(links.video_seconds("42", "v"), Some(65));
        links.remember(("42".into(), "short".into()), part(Some(300)));
        links.remember(("42".into(), "unsaid".into()), part(None));
        assert_eq!((links.video_seconds("42", "short"), links.video_seconds("42", "unsaid")), (Some(1), None));
        let saved: Link = serde_json::from_str(&serde_json::to_string(&part(Some(7))).unwrap()).unwrap();
        assert_eq!(saved.playable_ms, Some(7));
        // Files saved before this have no such field.
        assert_eq!(serde_json::from_str::<Link>(&format!(r#"{{"url":"{URL}","sticker":null}}"#)).unwrap().playable_ms, None);
    }

    #[test]
    fn links_of_the_messages_sent_last_are_the_ones_saved() {
        use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
        let id = |n: u64| {
            let mut bytes = vec![0x80; 13];
            bytes.extend(((1_700_000_000_000 + n) << 16).to_be_bytes());
            format!("mid.${}x", URL_SAFE_NO_PAD.encode(bytes))
        };
        let mut links = Links::default();
        // Scrolling back: the older ones come later.
        for n in (0..MAX_SAVED as u64 + 100).rev() {
            links.remember(("42".into(), id(n)), link());
        }
        let saved = links.snapshot().unwrap();
        assert_eq!(saved.len(), MAX_SAVED);
        assert_eq!(saved[0].0.1, id(100));
        assert_eq!(saved.last().unwrap().0.1, id(MAX_SAVED as u64 + 99));
        assert!(links.get("42", &id(0)).is_some(), "still here until the next start");
    }

    #[test]
    fn persisted_links_are_bounded_authenticated_and_checked_against_the_inbox() {
        let root = std::env::temp_dir().join(format!(
            "messengpui-attachment-check-{}",
            rand::random::<u64>()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "7").unwrap();
        let file = EncryptedFileStore::new(&root, "7", &[3; 32])
            .unwrap()
            .plain_links();
        let legacy =
            br#"[[["42","old"],{"url":"https://example.fbcdn.net/old.png","sticker":null}]]"#;
        file.write(legacy).unwrap();
        let old = Links::load(&file).unwrap();
        assert_eq!(
            old.get("42", "old")
                .unwrap()
                .display_kind(MessageKind::Image),
            MessageKind::Image
        );
        let first = Shared::new(false);
        {
            let mut pictures = lock(&first.pictures);
            let index = &mut pictures.attachments;
            index.remember(
                ("42".into(), "bad".into()),
                Link {
                    url: "https://example.invalid/".into(),
                    sticker: None,
                    ..Link::default()
                },
            );
            assert_eq!(index.len(), 0);
            for i in 0..MAX_LINKS + 5 {
                index.remember(("42".into(), format!("m{i}")), link());
            }
            assert_eq!(index.len(), MAX_LINKS);
            assert!(index.get("42", "m0").is_none());
            index.remember(("42".into(), "latest".into()), link());
        }
        save(&first, Some(&file));
        assert!(
            !std::fs::read(file.path())
                .unwrap()
                .windows(URL.len())
                .any(|s| s == URL.as_bytes())
        );
        let wrong = EncryptedFileStore::new(&root, "7", &[4; 32])
            .unwrap()
            .plain_links();
        assert!(Links::load(&wrong).is_none());
        let next = Shared::new(false);
        next.inbox.set((path.clone(), "7".into())).unwrap();
        restore(&next, Some(&file));
        assert_eq!(lock(&next.pictures).attachments.len(), MAX_SAVED);
        assert!(next.sticker("42", "latest").is_none());
        store
            .upsert_threads(
                "7",
                &[ThreadMeta {
                    thread_id: "42".into(),
                    name: None,
                    kind: 1,
                    encrypted: false,
                    last_activity_ms: 1,
                    unread_count: None,
                    has_messages: false,
                }],
            )
            .unwrap();
        store
            .insert_attachment(
                "7",
                &InboxMessage {
                    id: "latest".into(),
                    thread_id: "42".into(),
                    sender_id: "9".into(),
                    body: "caption".into(),
                    timestamp_ms: 5,
                },
                MessageKind::Sticker,
            )
            .unwrap();
        assert_eq!(next.sticker("42", "latest"), Some(123));
        assert_eq!(next.sticker("43", "latest"), None);
        let remove = |key| {
            Record::MessageUnsent(UnsentMessage {
                thread_key: key,
                message_id: "latest".into(),
                unsent_at_ms: Some(7),
            })
        };
        assert_eq!(withdrawals(&next, &mut store, "7", &[remove(43)]), Ok(0));
        assert_eq!(withdrawals(&next, &mut store, "7", &[remove(42)]), Ok(1));
        assert!(store.message_detail("latest").unwrap().unsent);
        assert_eq!(next.sticker("42", "latest"), None);
        assert_eq!(next.attachment_kind("42", "latest"), None);
        save(&next, Some(&file));
        assert!(Links::load(&file).unwrap().get("42", "latest").is_none());
        std::fs::remove_dir_all(root).unwrap();
    }
}
