//! Platform-neutral local conversation state.
//!
//! This crate has no connection to Facebook services. A message composed here
//! remains [`MessageStatus::LocalOnly`]; persisting it does not deliver it.

pub mod outbox;
pub mod outbox_storage;
#[cfg(feature = "sqlite")]
pub mod sqlite;

use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fmt,
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

pub type ThreadId = u64;
pub type MessageId = u64;

pub const MAX_MESSAGE_CHARS: usize = 20_000;
const SCHEMA_VERSION: u32 = 1;
static NEXT_TEMP_FILE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MessageStatus {
    /// An incoming message in the local demonstration fixture.
    Received,
    /// Saved on this device only; no remote transport has run.
    LocalOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    pub count: u32,
    pub reacted_by_me: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub body: String,
    pub outgoing: bool,
    pub timestamp_ms: u64,
    pub status: MessageStatus,
    pub reactions: Vec<Reaction>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Thread {
    pub id: ThreadId,
    pub title: String,
    pub initials: String,
    /// An RGB value, without an alpha channel.
    pub color: u32,
    pub online: bool,
    pub unread_count: u32,
    pub messages: Vec<Message>,
    pub draft: String,
}

impl Thread {
    pub fn last_message(&self) -> Option<&Message> {
        self.messages.last()
    }

    pub fn preview(&self) -> &str {
        self.last_message()
            .map_or("Start a conversation", |message| message.body.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatStore {
    pub threads: Vec<Thread>,
    pub selected_thread: Option<ThreadId>,
    next_message_id: MessageId,
}

#[derive(Debug, Serialize, Deserialize)]
struct Snapshot {
    version: u32,
    store: ChatStore,
}

#[derive(Debug)]
pub enum CoreError {
    UnknownThread(ThreadId),
    UnknownMessage(MessageId),
    EmptyMessage,
    MessageTooLong { max_chars: usize },
    InvalidReaction,
    InvalidData(String),
    UnsupportedVersion(u32),
    Io(std::io::Error),
    Json(serde_json::Error),
}

impl fmt::Display for CoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownThread(id) => write!(formatter, "Conversation {id} does not exist"),
            Self::UnknownMessage(id) => write!(formatter, "Message {id} does not exist"),
            Self::EmptyMessage => formatter.write_str("Write a message before sending"),
            Self::MessageTooLong { max_chars } => {
                write!(formatter, "Messages are limited to {max_chars} characters")
            }
            Self::InvalidReaction => {
                formatter.write_str("Choose a nonempty reaction without whitespace")
            }
            Self::InvalidData(reason) => write!(formatter, "Invalid conversation data: {reason}"),
            Self::UnsupportedVersion(version) => {
                write!(formatter, "Unsupported conversation file version {version}")
            }
            Self::Io(error) => write!(formatter, "Conversation storage: {error}"),
            Self::Json(error) => write!(formatter, "Conversation file: {error}"),
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            Self::Json(error) => Some(error),
            _ => None,
        }
    }
}

impl From<std::io::Error> for CoreError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Json(error)
    }
}

impl Default for ChatStore {
    fn default() -> Self {
        Self::demo()
    }
}

impl ChatStore {
    /// Deterministic, invented conversations for exercising the local UI.
    pub fn demo() -> Self {
        const START: u64 = 1_796_866_800_000;
        let definitions = [
            (
                1,
                "Maya Chen",
                "MC",
                0xD9C3FC,
                true,
                2,
                vec![
                    (false, "Hey! Are we still on for coffee tomorrow?"),
                    (true, "Absolutely! The little place by the park?"),
                    (false, "Perfect. See you at 10 ☕"),
                ],
            ),
            (
                2,
                "Weekend plans",
                "WP",
                0xB6DACA,
                false,
                0,
                vec![
                    (false, "Alex: I found a great trail for Saturday 🌿"),
                    (true, "I'm in! Send the location when you get a chance."),
                    (false, "Sam: This is going to be fun!"),
                ],
            ),
            (
                3,
                "Alex Rivera",
                "AR",
                0xF2CCAA,
                true,
                0,
                vec![
                    (false, "Did you get a chance to listen to that album?"),
                    (true, "Yes! Track four is my favorite."),
                    (false, "Right? I knew you'd like it 🎶"),
                ],
            ),
            (
                4,
                "Jordan Lee",
                "JL",
                0xC0D5F5,
                false,
                1,
                vec![
                    (true, "Thanks for the photos!"),
                    (false, "Of course! That sunset was incredible."),
                ],
            ),
            (
                5,
                "Sofia Martins",
                "SM",
                0xEFC7D9,
                true,
                0,
                vec![
                    (false, "Just finished the book you recommended."),
                    (true, "What did you think of the ending?"),
                    (false, "We need to talk about it soon! 📚"),
                ],
            ),
            (
                6,
                "Design friends",
                "DF",
                0xD7D3F8,
                false,
                0,
                vec![
                    (false, "Nico: Sharing a little inspiration for the week ✨"),
                    (true, "These colors are lovely."),
                ],
            ),
            (
                7,
                "Oliver Park",
                "OP",
                0xCFDDAE,
                false,
                0,
                vec![
                    (false, "Made it home safely. Thanks for a great evening!"),
                    (true, "Anytime! Let's do it again soon."),
                ],
            ),
        ];
        let mut next_id = 1;
        let threads = definitions
            .into_iter()
            .enumerate()
            .map(
                |(index, (id, title, initials, color, online, unread_count, bodies))| {
                    let messages = bodies
                        .into_iter()
                        .enumerate()
                        .map(|(offset, (outgoing, body))| {
                            let message = Message {
                                id: next_id,
                                body: body.to_owned(),
                                outgoing,
                                timestamp_ms: START - index as u64 * 3_600_000
                                    + offset as u64 * 60_000,
                                status: if outgoing {
                                    MessageStatus::LocalOnly
                                } else {
                                    MessageStatus::Received
                                },
                                reactions: Vec::new(),
                            };
                            next_id += 1;
                            message
                        })
                        .collect();
                    Thread {
                        id,
                        title: title.to_owned(),
                        initials: initials.to_owned(),
                        color,
                        online,
                        unread_count,
                        messages,
                        draft: String::new(),
                    }
                },
            )
            .collect();
        Self {
            threads,
            selected_thread: None,
            next_message_id: next_id,
        }
    }

    pub fn thread(&self, id: ThreadId) -> Option<&Thread> {
        self.threads.iter().find(|thread| thread.id == id)
    }

    /// Search conversation names and message contents; display newest first.
    pub fn filtered_threads(&self, query: &str) -> Vec<&Thread> {
        let query = query.trim().to_lowercase();
        let mut threads: Vec<_> = self
            .threads
            .iter()
            .filter(|thread| {
                query.is_empty()
                    || thread.title.to_lowercase().contains(&query)
                    || thread
                        .messages
                        .iter()
                        .any(|message| message.body.to_lowercase().contains(&query))
            })
            .collect();
        threads.sort_by(|left, right| {
            let latest = |thread: &Thread| {
                thread
                    .last_message()
                    .map_or(0, |message| message.timestamp_ms)
            };
            latest(right)
                .cmp(&latest(left))
                .then_with(|| left.id.cmp(&right.id))
        });
        threads
    }

    pub fn open_thread(&mut self, id: ThreadId) -> Result<(), CoreError> {
        self.thread_mut(id)?.unread_count = 0;
        self.selected_thread = Some(id);
        Ok(())
    }

    pub fn set_draft(&mut self, id: ThreadId, text: impl Into<String>) -> Result<(), CoreError> {
        self.thread_mut(id)?.draft = text.into();
        Ok(())
    }

    /// Append an outgoing local message. A backwards clock cannot reorder it.
    pub fn send_message(
        &mut self,
        id: ThreadId,
        text: impl AsRef<str>,
        now_ms: u64,
    ) -> Result<MessageId, CoreError> {
        let body = text.as_ref().trim();
        if body.is_empty() {
            return Err(CoreError::EmptyMessage);
        }
        if body.chars().count() > MAX_MESSAGE_CHARS {
            return Err(CoreError::MessageTooLong {
                max_chars: MAX_MESSAGE_CHARS,
            });
        }
        let thread = self.thread(id).ok_or(CoreError::UnknownThread(id))?;
        let timestamp_ms = thread
            .last_message()
            .map_or(now_ms, |message| now_ms.max(message.timestamp_ms));
        let message_id = self.next_message_id;
        let following_id = message_id
            .checked_add(1)
            .ok_or_else(|| CoreError::InvalidData("Message ID space exhausted".into()))?;
        let thread = self.thread_mut(id)?;
        thread.messages.push(Message {
            id: message_id,
            body: body.to_owned(),
            outgoing: true,
            timestamp_ms,
            status: MessageStatus::LocalOnly,
            reactions: Vec::new(),
        });
        thread.draft.clear();
        self.next_message_id = following_id;
        Ok(message_id)
    }

    pub fn toggle_reaction(
        &mut self,
        thread_id: ThreadId,
        message_id: MessageId,
        emoji: impl AsRef<str>,
    ) -> Result<(), CoreError> {
        let emoji = emoji.as_ref();
        if emoji.is_empty()
            || emoji.chars().count() > 16
            || emoji
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(CoreError::InvalidReaction);
        }
        let message = self
            .thread_mut(thread_id)?
            .messages
            .iter_mut()
            .find(|message| message.id == message_id)
            .ok_or(CoreError::UnknownMessage(message_id))?;
        if let Some(index) = message
            .reactions
            .iter()
            .position(|reaction| reaction.emoji == emoji)
        {
            let reaction = &mut message.reactions[index];
            if reaction.reacted_by_me {
                reaction.count -= 1;
                reaction.reacted_by_me = false;
                if reaction.count == 0 {
                    message.reactions.remove(index);
                }
            } else {
                reaction.count = reaction
                    .count
                    .checked_add(1)
                    .ok_or_else(|| CoreError::InvalidData("Reaction count exhausted".into()))?;
                reaction.reacted_by_me = true;
            }
        } else {
            message.reactions.push(Reaction {
                emoji: emoji.to_owned(),
                count: 1,
                reacted_by_me: true,
            });
        }
        Ok(())
    }

    /// Load existing data, seeding only when the path is absent. Corruption is
    /// returned to the caller and is never overwritten by demonstration data.
    pub fn load_or_seed(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        match Self::load(path.as_ref()) {
            Ok(store) => Ok(store),
            Err(CoreError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                let store = Self::demo();
                store.save(path)?;
                Ok(store)
            }
            Err(error) => Err(error),
        }
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, CoreError> {
        Self::from_snapshot_json(&fs::read(path)?)
    }

    /// Decode and validate the versioned snapshot used by every storage backend.
    /// Invalid input is returned to the caller without changing the source.
    pub fn from_snapshot_json(bytes: &[u8]) -> Result<Self, CoreError> {
        let snapshot: Snapshot = serde_json::from_slice(bytes)?;
        if snapshot.version != SCHEMA_VERSION {
            return Err(CoreError::UnsupportedVersion(snapshot.version));
        }
        snapshot.store.validate()?;
        Ok(snapshot.store)
    }

    /// Encode a validated snapshot without assuming a filesystem is available.
    pub fn to_snapshot_json(&self) -> Result<Vec<u8>, CoreError> {
        self.validate()?;
        Ok(serde_json::to_vec_pretty(&Snapshot {
            version: SCHEMA_VERSION,
            store: self.clone(),
        })?)
    }

    /// Validate and atomically replace a JSON snapshot through a sibling file.
    /// A failed write leaves the previous snapshot intact.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<(), CoreError> {
        let bytes = self.to_snapshot_json()?;
        let path = path.as_ref();
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        fs::create_dir_all(parent)?;
        let name = path
            .file_name()
            .ok_or_else(|| CoreError::InvalidData("Storage path must name a file".into()))?;
        let mut temp_name = name.to_os_string();
        temp_name.push(format!(
            ".{}.{}.tmp",
            std::process::id(),
            NEXT_TEMP_FILE.fetch_add(1, Ordering::Relaxed)
        ));
        let temp_path: PathBuf = parent.join(temp_name);
        let result = (|| -> Result<(), CoreError> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp_path)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temp_path, path)?;
            #[cfg(unix)]
            fs::File::open(parent)?.sync_all()?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&temp_path);
        }
        result
    }

    fn thread_mut(&mut self, id: ThreadId) -> Result<&mut Thread, CoreError> {
        self.threads
            .iter_mut()
            .find(|thread| thread.id == id)
            .ok_or(CoreError::UnknownThread(id))
    }

    fn validate(&self) -> Result<(), CoreError> {
        let mut thread_ids = HashSet::new();
        let mut message_ids = HashSet::new();
        let mut maximum_id = 0;
        for thread in &self.threads {
            if thread.id == 0 || !thread_ids.insert(thread.id) {
                return Err(CoreError::InvalidData(
                    "Duplicate or zero conversation ID".into(),
                ));
            }
            if thread.title.trim().is_empty() {
                return Err(CoreError::InvalidData("Empty conversation title".into()));
            }
            let mut previous_time = 0;
            for message in &thread.messages {
                if message.id == 0 || !message_ids.insert(message.id) {
                    return Err(CoreError::InvalidData(
                        "Duplicate or zero message ID".into(),
                    ));
                }
                maximum_id = maximum_id.max(message.id);
                if message.body.trim().is_empty()
                    || message.body.chars().count() > MAX_MESSAGE_CHARS
                {
                    return Err(CoreError::InvalidData("Invalid message body".into()));
                }
                if message.timestamp_ms < previous_time {
                    return Err(CoreError::InvalidData("Messages are out of order".into()));
                }
                if message.outgoing != (message.status == MessageStatus::LocalOnly) {
                    return Err(CoreError::InvalidData(
                        "Message status contradicts its direction".into(),
                    ));
                }
                previous_time = message.timestamp_ms;
                let mut emojis = HashSet::new();
                for reaction in &message.reactions {
                    if reaction.count == 0
                        || reaction.emoji.is_empty()
                        || reaction.emoji.chars().count() > 16
                        || reaction
                            .emoji
                            .chars()
                            .any(|character| character.is_whitespace() || character.is_control())
                        || !emojis.insert(reaction.emoji.as_str())
                    {
                        return Err(CoreError::InvalidData(
                            "Invalid or duplicate reaction".into(),
                        ));
                    }
                }
            }
        }
        if self.next_message_id == 0 || self.next_message_id <= maximum_id {
            return Err(CoreError::InvalidData(
                "Next message ID is not unique".into(),
            ));
        }
        if self
            .selected_thread
            .is_some_and(|id| !thread_ids.contains(&id))
        {
            return Err(CoreError::InvalidData(
                "Selected conversation does not exist".into(),
            ));
        }
        Ok(())
    }
}
