//! Plain media locators. Their URLs can authorize a download, so keep only
//! a bounded, account-encrypted index in the app's no-backup directory.
//! There is no plaintext on-disk fallback when the account key is missing.

use super::*;
use crate::e2ee_store::EncryptedFileStore;
use messenger_core::sqlite::inbox::{InboxReader, MessageKind};
use serde::{Deserialize, Serialize};

const MAX_LINKS: usize = 512;
const MAX_INDEX_BYTES: usize = 6 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Link {
    pub url: String,
    pub sticker: Option<i64>,
}

#[derive(Default)]
pub(super) struct Links {
    entries: HashMap<(String, String), Link>,
    order: VecDeque<(String, String)>,
    dirty: bool,
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
}

impl Links {
    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn get(&self, thread: &str, id: &str) -> Option<&Link> {
        self.entries.get(&(thread.to_owned(), id.to_owned()))
    }

    pub(super) fn remember(&mut self, key: (String, String), link: Link) {
        if plain::key(&key.0).is_none()
            || !valid_id(&key.1)
            || link.sticker.is_some_and(|s| s <= 0)
            || link.url.chars().any(char::is_control)
            || messenger_e2ee::media::avatar_url(&link.url).is_none()
            || self.entries.get(&key) == Some(&link)
        {
            return;
        }
        if self.entries.contains_key(&key) {
            self.order.retain(|k| k != &key);
        } else if self.entries.len() >= MAX_LINKS
            && let Some(old) = self.order.pop_front()
        {
            self.entries.remove(&old);
        }
        self.order.push_back(key.clone());
        self.entries.insert(key, link);
        self.dirty = true;
    }

    pub(super) fn forget(&mut self, thread: &str, id: Option<&str>) {
        let keep = |k: &(String, String)| k.0 != thread || id.is_some_and(|id| id != k.1);
        let before = self.entries.len();
        self.entries.retain(|k, _| keep(k));
        if before != self.entries.len() {
            self.order.retain(keep);
            self.dirty = true;
        }
    }

    fn snapshot(&mut self) -> Option<Zeroizing<Vec<u8>>> {
        if !self.dirty {
            return None;
        }
        let items: Vec<_> = self
            .order
            .iter()
            .filter_map(|k| self.entries.get(k).map(|v| (k, v)))
            .collect();
        let encoded = Zeroizing::new(serde_json::to_vec(&items).ok()?);
        self.dirty = false;
        (encoded.len() <= MAX_INDEX_BYTES).then_some(encoded)
    }

    fn load(file: &EncryptedFileStore) -> Option<Self> {
        let bytes = file.read().ok()??;
        if bytes.len() > MAX_INDEX_BYTES {
            return None;
        }
        let rows: Vec<((String, String), Link)> = serde_json::from_slice(&bytes).ok()?;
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
    let snapshot = lock(&shared.pictures).attachments.snapshot();
    if let Some(bytes) = snapshot
        && !shared.stop.load(Ordering::Acquire)
        && file.write(&bytes).is_err()
    {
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
        READER
            .with_borrow_mut(|r| r.attachment_kind(path, owner, thread, id))
            .ok()
            .flatten()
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
        if !valid_id(id) || !plain::plain_thread(store, account, &thread) {
            continue;
        }
        lock(&shared.pictures).attachments.forget(&thread, Some(id));
        if let Ok(Some(message)) = store.message(id)
            && message.thread_id == thread
        {
            changes.push(messenger_core::sqlite::inbox::InboxChange::Unsend {
                message_id: id.clone(),
                sender_id: message.sender_id,
            });
        }
    }
    if changes.is_empty() {
        return Ok(0);
    }
    let outcomes = e2ee_connector::persist_changes(store, account, &changes)?;
    Ok(outcomes
        .into_iter()
        .filter(|o| *o == messenger_core::sqlite::inbox::ChangeOutcome::Applied)
        .count())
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
        }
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
        let first = Shared::new(false);
        {
            let mut pictures = lock(&first.pictures);
            let index = &mut pictures.attachments;
            index.remember(
                ("42".into(), "bad".into()),
                Link {
                    url: "https://example.invalid/".into(),
                    sticker: None,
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
        assert_eq!(lock(&next.pictures).attachments.len(), MAX_LINKS);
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
