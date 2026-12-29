//! Device-local annotations for immutable received messages. They neither
//! advance inbox progress nor generate receipts or outgoing records.

use super::{
    ComposePreview, InboxMessage, InboxPage, InboxReader, PageRequest, StorageError, compose,
    error, local::Companion, valid_id,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::{collections::{HashMap, HashSet}, path::Path};

const STORE: Companion = Companion {
    suffix: ".activity",
    app_id: 0x4d474143,
    schema_v2: None,
    schema: &[
        "CREATE TABLE activity_meta(
            singleton INTEGER PRIMARY KEY CHECK(singleton=1),
            account TEXT NOT NULL
        ) STRICT",
        "CREATE TABLE activity_reactions(
            thread_id TEXT NOT NULL,
            message_id TEXT NOT NULL,
            revision INTEGER NOT NULL CHECK(revision>0),
            reaction INTEGER NOT NULL CHECK(reaction BETWEEN 0 AND 6),
            PRIMARY KEY(thread_id,message_id)
        ) STRICT, WITHOUT ROWID",
        "CREATE TABLE activity_threads(
            thread_id TEXT PRIMARY KEY,
            revision INTEGER NOT NULL CHECK(revision>0),
            head TEXT NOT NULL,
            unread INTEGER NOT NULL CHECK(unread IN (0,1))
        ) STRICT, WITHOUT ROWID",
    ],
    set_owner: "INSERT INTO activity_meta VALUES(1,?1)",
    read_owner: "SELECT singleton,account FROM activity_meta LIMIT 2",
};

/// Local palette in the same order as the sample conversation picker.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum LocalReaction {
    #[default]
    None,
    Heart,
    Like,
    Laugh,
    Wow,
    Sad,
    Angry,
}

impl TryFrom<i64> for LocalReaction {
    type Error = StorageError;

    fn try_from(value: i64) -> Result<Self, Self::Error> {
        use LocalReaction::*;
        match value {
            0 => Ok(None),
            1 => Ok(Heart),
            2 => Ok(Like),
            3 => Ok(Laugh),
            4 => Ok(Wow),
            5 => Ok(Sad),
            6 => Ok(Angry),
            _ => Err(error("input_invalid", "Unknown local reaction")),
        }
    }
}

/// Unknown means this device has no marker, or this row isn't a thread head.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ReadState {
    #[default]
    Unknown,
    Read,
    Unread,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LocalActivity {
    pub reaction: LocalReaction,
    pub reaction_revision: u64,
    pub read: ReadState,
    pub read_revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActivityChange {
    React(LocalReaction),
    MarkRead,
    MarkUnread,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActivityResult {
    pub current: LocalActivity,
    /// A newer choice won. Return it without applying the stale request.
    pub conflict: bool,
}

#[derive(Debug)]
pub struct ActivityPage {
    pub received: InboxPage,
    /// Only thread pages have draft previews.
    pub previews: Option<Result<Vec<ComposePreview>, StorageError>>,
    /// One entry per returned message. A failed local projection never hides history.
    pub activity: Result<Vec<LocalActivity>, StorageError>,
}

/// One page for Android. All three projections of the main inbox come
/// from one checked SQLite snapshot. Local draft and activity companions
/// are read after that transaction closes, just as for a basic activity page.
pub struct ConversationPage {
    pub page: ActivityPage,
    /// The sender's name in that chat, by message ID.
    pub names: HashMap<String, String>,
    pub details: HashMap<String, super::MessageDetail>,
    /// The poll announced by an event line, by that line's ID.
    pub polls: HashMap<String, super::Poll>,
}

fn check_cursor(request: PageRequest<'_>, cursor: Option<&str>) -> Result<(), StorageError> {
    if matches!(
        (request, cursor),
        (PageRequest::FromMessage { .. }, Some(_)) | (PageRequest::Newer(_), None)
    ) {
        return Err(error("input_invalid", "Invalid activity page cursor"));
    }
    Ok(())
}

impl InboxReader {
    pub fn page_with_activity(
        &mut self,
        path: &Path,
        account: &str,
        request: PageRequest<'_>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ActivityPage, StorageError> {
        check_cursor(request, cursor)?;
        let received = self.page(path, account, request, cursor, limit)?;
        Ok(Self::with_companions(
            path, account, request, cursor, received, &HashSet::new(),
        ))
    }

    pub fn conversation_page(
        &mut self,
        path: &Path,
        account: &str,
        request: PageRequest<'_>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ConversationPage, StorageError> {
        check_cursor(request, cursor)?;
        type Extras = (InboxPage, HashMap<String, String>, HashMap<String, super::MessageDetail>, HashMap<String, String>, HashMap<String, super::Poll>);
        let (received, names, details, bodies, polls): Extras = self.read_checked(path, account, |tx| {
            let page = super::InboxStore::rows_in_transaction(tx, account, request, cursor, limit, true)?;
            let ids: Vec<String> = page.messages.iter().map(|m| m.id.clone()).collect();
            // An unavailable optional table leaves its own projection empty,
            // never discarding a valid message page or mixing snapshots.
            // A search page spans chats, and each chat has its own nicknames.
            let mut known = HashMap::<(&str, &str), Option<String>>::new();
            let mut names = HashMap::new();
            for m in &page.messages {
                let name = known
                    .entry((&m.thread_id, &m.sender_id))
                    .or_insert_with(|| {
                        super::InboxStore::name_in_thread(tx, &m.thread_id, &m.sender_id).unwrap_or_default()
                    });
                if let Some(name) = name {
                    names.insert(m.id.clone(), name.clone());
                }
            }
            let mut details = super::InboxStore::message_details_in_transaction(tx, account, &ids)
                .unwrap_or_default();
            // "Alex replied to you" says the first name, as the name of the one replied to does.
            for m in page.messages.iter().filter(|m| details.get(&m.id).is_some_and(|detail| detail.reply.is_some())) {
                if let Ok(Some(name)) = super::InboxStore::short_name_in_thread(tx, &m.thread_id, &m.sender_id) {
                    names.insert(m.id.clone(), name);
                }
            }
            // Not optional: a line that lost its mark would be offered as a message.
            let mut lines = HashSet::new();
            for id in super::events::among(tx, &ids)? {
                details.insert(id.to_owned(), super::MessageDetail { event: true, ..Default::default() });
                lines.insert(id);
            }
            // A poll hangs off its event line. Only a chat's own pages have lines, and a poll
            // that cannot be read leaves the plain line.
            let polls = match page.messages.first() {
                Some(first) => super::polls::for_lines(tx, account, &first.thread_id, &lines).unwrap_or_default(),
                None => HashMap::new(),
            };
            // One read for the whole page. A chat's own pages only, as with polls.
            if let Some(first) = page.messages.first() {
                let pinned = super::pins::of_chat(tx, &first.thread_id).unwrap_or_default();
                for m in page.messages.iter().filter(|m| pinned.contains(&m.id)) {
                    let detail = details.entry(m.id.clone()).or_default();
                    detail.pinned = !detail.unsent && !detail.event;
                }
            }
            drop(known);
            // Mentions decorate a message; a stored identifier in its text is shown as a name.
            let mut bodies = HashMap::<String, String>::new();
            let mentioning = super::mentions::among(tx, &ids).unwrap_or_default();
            for m in page.messages.iter().filter(|m| mentioning.contains(&m.id)) {
                if details.get(&m.id).is_some_and(|detail| detail.event || detail.unsent) {
                    continue;
                }
                let shown = super::mentions::present(tx, account, &m.thread_id, &m.id, &m.body)
                    .unwrap_or_default();
                if let Some(shown) = shown.filter(|shown| !shown.spans.is_empty()) {
                    let detail = details.entry(m.id.clone()).or_default();
                    (detail.mentions, detail.mentioned) = (shown.spans, shown.people);
                    if let Some(body) = shown.body {
                        bodies.insert(m.id.clone(), body);
                    }
                }
            }
            Ok((page, names, details, bodies, polls))
        })?;
        let events: HashSet<String> = details.iter().filter(|(_, detail)| detail.event).map(|(id, _)| id.clone()).collect();
        let mut page = Self::with_companions(path, account, request, cursor, received, &events);
        // Only the shown copy changes, after local activity was matched against the saved text.
        for message in &mut page.received.messages {
            if let Some(body) = bodies.get(&message.id) {
                message.body.clone_from(body);
            }
        }
        Ok(ConversationPage {
            page,
            names,
            details,
            polls,
        })
    }

    fn with_companions(
        path: &Path,
        account: &str,
        request: PageRequest<'_>,
        cursor: Option<&str>,
        received: InboxPage,
        events: &HashSet<String>,
    ) -> ActivityPage {
        let threads = matches!(request, PageRequest::Threads);
        let latest = matches!(request, PageRequest::History(_)) && cursor.is_none();
        let previews = threads.then(|| compose::previews(path, account, &received));
        let activity = if received.messages.is_empty() {
            Ok(Vec::new())
        } else {
            STORE.read(
                path,
                account,
                || vec![LocalActivity::default(); received.messages.len()],
                |db| {
                    let mut lookup = Lookup::new(db)?;
                    // The read marker belongs to the newest message, never to an event line.
                    let head = received
                        .messages
                        .iter()
                        .position(|message| !events.contains(&message.id));
                    received
                        .messages
                        .iter()
                        .enumerate()
                        .map(|(index, message)| {
                            if events.contains(&message.id) {
                                Ok(LocalActivity::default())
                            } else {
                                lookup.get(message, threads || latest && Some(index) == head)
                            }
                        })
                        .collect()
                },
            )
        };
        ActivityPage {
            received,
            previews,
            activity,
        }
    }

    /// Compare and set an absolute choice. A removed reaction keeps its revision
    /// so an old click cannot bring it back. Thread markers reference an observed
    /// head ID. A subsequent new head is automatically projected as unread.
    pub fn change_activity(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        id: &str,
        expected: u64,
        change: ActivityChange,
    ) -> Result<ActivityResult, StorageError> {
        valid_id(thread)?;
        valid_id(id)?;
        if expected > i64::MAX as u64 {
            return Err(error("input_invalid", "Invalid activity revision"));
        }
        let marker = !matches!(change, ActivityChange::React(_));
        let page = if marker {
            self.history_page(path, account, thread, None, 1)?
        } else {
            self.history_from_message(path, account, thread, id, 1)?
        };
        let message = page
            .messages
            .first()
            .ok_or_else(|| error("input_invalid", "Unknown conversation"))?;
        if message.thread_id != thread || message.id != id {
            return Err(error("activity_stale", "The received conversation changed"));
        }
        STORE.write(
            path,
            account,
            || Ok(LocalActivity::default().unchanged(change, expected)),
            |db| {
                let mut result = Lookup::new(db)?.get(message, marker)?;
                if let Some(reply) = result.unchanged(change, expected) {
                    return Ok(reply);
                }
                let next = i64::try_from(expected + 1)
                    .map_err(|_| error("storage_exhausted", "Activity revision exhausted"))?;
                match change {
                    ActivityChange::React(reaction) => {
                        db.execute(
                            "INSERT INTO activity_reactions VALUES(?1,?2,?3,?4)
                        ON CONFLICT(thread_id,message_id) DO UPDATE SET
                        revision=excluded.revision,reaction=excluded.reaction",
                            params![thread, id, next, reaction as u8],
                        )?;
                        result.reaction = reaction;
                        result.reaction_revision = next as u64;
                    }
                    ActivityChange::MarkRead | ActivityChange::MarkUnread => {
                        let unread = change == ActivityChange::MarkUnread;
                        db.execute(
                            "INSERT INTO activity_threads VALUES(?1,?2,?3,?4)
                        ON CONFLICT(thread_id) DO UPDATE SET
                        revision=excluded.revision,head=excluded.head,unread=excluded.unread",
                            params![thread, next, id, unread],
                        )?;
                        result.read = if unread {
                            ReadState::Unread
                        } else {
                            ReadState::Read
                        };
                        result.read_revision = next as u64;
                    }
                }
                Ok(ActivityResult {
                    current: result,
                    conflict: false,
                })
            },
        )
    }
}

impl LocalActivity {
    fn unchanged(self, change: ActivityChange, expected: u64) -> Option<ActivityResult> {
        let (revision, same) = match change {
            ActivityChange::React(next) => (self.reaction_revision, self.reaction == next),
            ActivityChange::MarkRead => (self.read_revision, self.read == ReadState::Read),
            ActivityChange::MarkUnread => (self.read_revision, self.read == ReadState::Unread),
        };
        (same || expected != revision).then_some(ActivityResult {
            current: self,
            conflict: !same,
        })
    }
}

struct Lookup<'a> {
    reaction: rusqlite::Statement<'a>,
    marker: rusqlite::Statement<'a>,
}

fn corrupt() -> StorageError {
    error("storage_corrupt", "Invalid local activity")
}

impl<'a> Lookup<'a> {
    fn new(db: &'a Connection) -> Result<Self, StorageError> {
        Ok(Self {
            reaction: db.prepare("SELECT revision,reaction FROM activity_reactions WHERE thread_id=?1 AND message_id=?2")?,
            marker: db.prepare("SELECT revision,head,unread FROM activity_threads WHERE thread_id=?1")?,
        })
    }

    fn get(&mut self, message: &InboxMessage, head: bool) -> Result<LocalActivity, StorageError> {
        let mut result = LocalActivity::default();
        let reaction: Option<(i64, i64)> = self
            .reaction
            .query_row(params![message.thread_id, message.id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?;
        if let Some((revision, value)) = reaction {
            if revision <= 0 {
                return Err(corrupt());
            }
            result.reaction_revision = revision as u64;
            result.reaction = LocalReaction::try_from(value).map_err(|_| corrupt())?;
        }
        if head {
            let mut rows = self.marker.query([&message.thread_id])?;
            if let Some(row) = rows.next()? {
                let revision: i64 = row.get(0)?;
                let seen = row.get_ref(1)?.as_str().map_err(|_| corrupt())?;
                let unread: i64 = row.get(2)?;
                if revision <= 0 || valid_id(seen).is_err() || !(0..=1).contains(&unread) {
                    return Err(corrupt());
                }
                result.read_revision = revision as u64;
                result.read = if unread != 0 || seen != message.id {
                    ReadState::Unread
                } else {
                    ReadState::Read
                };
            }
        }
        Ok(result)
    }
}
