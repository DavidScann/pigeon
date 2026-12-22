//! Local, per-thread composition alongside an append-only received inbox.
//! A pending entry carries no delivery state and schedules no work.

use super::{
    InboxPage, InboxReader, MAX_BODY_BYTES, MESSAGE_BY_ID, MessageRef, StorageError, error,
    local::Companion, read_progress, valid_id,
};
use crate::MAX_MESSAGE_CHARS;
use rusqlite::{Connection, params, types::ValueRef};
use std::path::Path;

const STORE: Companion = Companion {
    suffix: ".compose",
    app_id: 0x4d474350,
    schema: &SCHEMA,
    schema_v2: Some(&[SCHEMA[0], SCHEMA[1], REPLIES, SCHEMA[2]]),
    set_owner: "INSERT INTO compose_meta VALUES(1,?1)",
    read_owner: "SELECT singleton,account FROM compose_meta LIMIT 2",
};
const MAX_PENDING: usize = 50;
const MAX_CLIENT_BYTES: usize = 128;
const PREVIEW_CHARS: usize = 160;
// A client ID is nonempty, leaving the empty key for the draft. The first
// quoted write adds only these references in the same transaction. Existing
// drafts and queue entries do not need to be rewritten or copied.
const REPLIES: &str = "CREATE TABLE compose_replies(
        thread_id TEXT NOT NULL,
        client_id TEXT NOT NULL,
        message_id TEXT NOT NULL,
        PRIMARY KEY(thread_id,client_id)
    ) STRICT, WITHOUT ROWID";
// Keep the exact three definitions in name order. No triggers, views or
// other objects may run as part of a write. The pending key orders by the
// revision at enqueue time, even for equal or decreasing wall clocks.
const SCHEMA: [&str; 3] = [
    "CREATE TABLE compose_meta(
        singleton INTEGER PRIMARY KEY CHECK(singleton=1),
        account TEXT NOT NULL
    ) STRICT",
    "CREATE TABLE compose_pending(
        thread_id TEXT NOT NULL,
        sequence INTEGER NOT NULL CHECK(sequence>0),
        client_id TEXT NOT NULL,
        body TEXT NOT NULL,
        timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0),
        PRIMARY KEY(thread_id,sequence)
    ) STRICT, WITHOUT ROWID",
    "CREATE TABLE compose_threads(
        thread_id TEXT PRIMARY KEY,
        revision INTEGER NOT NULL CHECK(revision>0),
        draft TEXT NOT NULL,
        pending_count INTEGER NOT NULL CHECK(pending_count BETWEEN 0 AND 50)
    ) STRICT, WITHOUT ROWID",
];

/// All changes compare the last observed revision for this conversation.
/// A retry of a still-pending identical queue operation is a read.
#[derive(Clone, Copy, Debug)]
pub enum ComposeAction<'a> {
    Load,
    Save {
        expected: u64,
        draft: &'a str,
    },
    Queue {
        expected: u64,
        client_id: &'a str,
        body: &'a str,
        timestamp_ms: u64,
    },
    Remove {
        expected: u64,
        client_id: &'a str,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComposeSnapshot {
    pub revision: u64,
    pub draft: String,
    pub reply: Option<ReplyTarget>,
    /// Oldest enqueue first, independent of the supplied timestamps.
    pub pending: Vec<PendingText>,
}

/// A successful revision-checked save leaves all pending entries untouched.
/// A consumer retaining that exact revision can keep its own immutable queue.
#[derive(Debug, PartialEq, Eq)]
pub struct SavedDraft {
    pub revision: u64,
    pub draft: String,
    pub reply: Option<ReplyTarget>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Projection {
    Full,
    DraftOnly,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingText {
    pub client_id: String,
    pub body: String,
    pub timestamp_ms: u64,
    pub reply: Option<ReplyTarget>,
}

/// Sender and text come from the received inbox. Only the opaque ID persists.
#[derive(Clone, PartialEq, Eq)]
pub struct ReplyTarget {
    pub message_id: String,
    pub sender_id: String,
    pub excerpt: String,
    /// The original sender's nickname in the chat, else their saved name. Only a page of received
    /// messages fills it in; drafts and unsent items leave it empty.
    pub sender_name: Option<String>,
}

/// Local activity alongside a received thread head. Only one short excerpt
/// crosses the UI boundary. Drafts take precedence over the newest pending item.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ComposePreview {
    pub revision: u64,
    pub is_draft: bool,
    pub pending_count: usize,
    pub excerpt: String,
}

/// The received snapshot and its cursors are independent of the companion.
/// On success, previews align one-for-one with the received heads in this page.
#[derive(Debug)]
pub struct ThreadPage {
    pub received: InboxPage,
    pub previews: Result<Vec<ComposePreview>, StorageError>,
}

impl InboxReader {
    /// Check the owner and existing history on every operation. Only the
    /// sibling database is writable. Use an app-private directory with a
    /// stable inbox name and no external compose writers, file replacements
    /// or concurrent schema changes. A failed first initialization may leave
    /// an incomplete file, which subsequent calls preserve and refuse.
    pub fn compose(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        action: ComposeAction<'_>,
    ) -> Result<ComposeSnapshot, StorageError> {
        self.compose_with_reply(path, account, thread, action, None)
    }

    /// Save or enqueue a reply to an exact message in the same conversation.
    /// None on Save clears the draft target. Queue consumes the draft and its
    /// target together. Load and Remove take no target and preserve the draft.
    pub fn compose_with_reply(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        action: ComposeAction<'_>,
        reply_id: Option<&str>,
    ) -> Result<ComposeSnapshot, StorageError> {
        self.compose_projected(path, account, thread, action, reply_id, Projection::Full)
    }

    /// Save only a draft, checking the same owner, revision, pending data and
    /// references as a full save without copying the pending message bodies.
    pub fn save_draft(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        expected: u64,
        draft: &str,
        reply_id: Option<&str>,
    ) -> Result<SavedDraft, StorageError> {
        let state = self.compose_projected(
            path,
            account,
            thread,
            ComposeAction::Save { expected, draft },
            reply_id,
            Projection::DraftOnly,
        )?;
        Ok(SavedDraft {
            revision: state.revision,
            draft: state.draft,
            reply: state.reply,
        })
    }

    fn compose_projected(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        action: ComposeAction<'_>,
        reply_id: Option<&str>,
        projection: Projection,
    ) -> Result<ComposeSnapshot, StorageError> {
        debug_assert!(
            projection == Projection::Full || matches!(action, ComposeAction::Save { .. })
        );
        valid_id(thread)?;
        let history = if let Some(id) = reply_id {
            if matches!(action, ComposeAction::Load | ComposeAction::Remove { .. }) {
                return Err(error("input_invalid", "Unexpected reply target"));
            }
            self.history_from_message(path, account, thread, id, 1)?
        } else {
            self.history_page(path, account, thread, None, 1)?
        };
        let Some(message) = history
            .messages
            .first()
            .filter(|m| m.thread_id == thread && reply_id.is_none_or(|id| id == m.id))
        else {
            return Err(error("input_invalid", "Unknown inbox conversation"));
        };
        let reply = reply_id.map(|_| ReplyTarget::new(message.into()));
        action.validate()?;
        let mut load = |db: &Connection| {
            let mut state = ComposeSnapshot::read(db, thread, projection)?;
            state.resolve_replies(db, self, path, account, thread)?;
            Ok::<_, StorageError>(state)
        };
        if matches!(action, ComposeAction::Load) {
            return STORE.read(path, account, ComposeSnapshot::default, load);
        }
        STORE.write(
            path,
            account,
            || {
                let empty = ComposeSnapshot::default();
                Ok((!empty.changes(action, reply_id)?).then_some(empty))
            },
            |db| {
                let mut state = load(db)?;
                if state.changes(action, reply_id)? {
                    state.apply(db, thread, action, reply)?;
                }
                Ok(state)
            },
        )
    }

    /// Verify the received owner and materialize one ordinary page first. Only its
    /// existing thread IDs are eligible for previews. Never create or repair a file.
    pub fn threads_with_previews(
        &mut self,
        path: &Path,
        account: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ThreadPage, StorageError> {
        let received = self.threads_page(path, account, cursor, limit)?;
        let previews = previews(path, account, &received);
        Ok(ThreadPage { received, previews })
    }
}

fn valid_text(text: &str) -> bool {
    text.len() <= MAX_BODY_BYTES
        && (text.len() <= MAX_MESSAGE_CHARS || text.chars().count() <= MAX_MESSAGE_CHARS)
}

// SQLite TEXT may contain arbitrary bytes. Check the byte bound before
// decoding, and validate the entire value, including text after embedded NULs.
fn checked_text(value: ValueRef<'_>) -> Result<&str, StorageError> {
    let ValueRef::Text(bytes) = value else {
        return Err(corrupt());
    };
    if bytes.len() > MAX_BODY_BYTES {
        return Err(corrupt());
    }
    let text = simdutf8::basic::from_utf8(bytes).map_err(|_| corrupt())?;
    if !valid_text(text) {
        return Err(corrupt());
    }
    Ok(text)
}

fn valid_client(id: &str) -> bool {
    id.len() <= MAX_CLIENT_BYTES && valid_id(id).is_ok()
}

impl ComposeAction<'_> {
    fn validate(self) -> Result<(), StorageError> {
        let (expected, valid) = match self {
            Self::Load => return Ok(()),
            Self::Save { expected, draft } => (expected, valid_text(draft)),
            Self::Queue {
                expected,
                client_id,
                body,
                timestamp_ms,
            } => (
                expected,
                valid_client(client_id)
                    && valid_text(body)
                    && !body.trim().is_empty()
                    && timestamp_ms <= i64::MAX as u64,
            ),
            Self::Remove {
                expected,
                client_id,
            } => (expected, valid_client(client_id)),
        };
        if !valid || expected > i64::MAX as u64 {
            return Err(error("input_invalid", "Invalid composition request"));
        }
        Ok(())
    }
}

fn corrupt() -> StorageError {
    error("storage_corrupt", "Invalid local composition data")
}

pub(super) fn excerpt(text: &str) -> String {
    match text.char_indices().nth(PREVIEW_CHARS) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn checked_head<'r>(row: &'r rusqlite::Row<'_>) -> Result<(u64, &'r str, usize), StorageError> {
    let revision = row.get::<_, i64>(0)?;
    let draft = checked_text(row.get_ref(1)?)?;
    let count = usize::try_from(row.get::<_, i64>(2)?).map_err(|_| corrupt())?;
    if revision <= 0 || count > MAX_PENDING {
        return Err(corrupt());
    }
    Ok((revision as u64, draft, count))
}

const HEAD: &str = "SELECT revision,draft,pending_count FROM compose_threads WHERE thread_id=?1";

fn has_replies(db: &Connection) -> Result<bool, StorageError> {
    Ok(db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))? == 2)
}

pub(super) fn previews(
    path: &Path,
    account: &str,
    page: &InboxPage,
) -> Result<Vec<ComposePreview>, StorageError> {
    if page.messages.is_empty() {
        return Ok(Vec::new());
    }
    STORE.read(
        path,
        account,
        || vec![ComposePreview::default(); page.messages.len()],
        |tx| {
            let mut result = Vec::with_capacity(page.messages.len());
            let mut heads = tx.prepare(HEAD)?;
            let mut draft_replies = has_replies(tx)?
                .then(|| {
                    tx.prepare(
                "SELECT EXISTS(SELECT 1 FROM compose_replies WHERE thread_id=?1 AND client_id='')",
            )
                })
                .transpose()?;
            // Read at most 51 index keys and one pending body per requested head.
            // No scan of other conversations and no materialization of older bodies.
            let mut counts = tx.prepare(
                "SELECT count(*) FROM (SELECT 1 FROM compose_pending
            WHERE thread_id=?1 LIMIT ?2)",
            )?;
            let mut latest = tx.prepare(
                "SELECT sequence,client_id,body,timestamp_ms FROM compose_pending
            WHERE thread_id=?1 ORDER BY sequence DESC LIMIT 1",
            )?;
            for message in &page.messages {
                let thread = &message.thread_id;
                let mut rows = heads.query([thread])?;
                let (revision, draft, pending_count) = match rows.next()? {
                    Some(head) => checked_head(head)?,
                    None => (0, "", 0),
                };
                let actual: i64 =
                    counts.query_row(params![thread, MAX_PENDING as i64 + 1], |r| r.get(0))?;
                if actual != pending_count as i64 {
                    return Err(corrupt());
                }
                let is_draft = !draft.is_empty()
                    || match &mut draft_replies {
                        Some(lookup) => lookup.query_row([thread], |r| r.get::<_, bool>(0))?,
                        None => false,
                    };
                if revision == 0 && is_draft {
                    return Err(corrupt());
                }
                let excerpt = if is_draft || pending_count == 0 {
                    excerpt(draft)
                } else {
                    let mut items = latest.query([thread])?;
                    let (_, _, body, _) =
                        checked_pending(items.next()?.ok_or_else(corrupt)?, revision)?;
                    excerpt(body)
                };
                result.push(ComposePreview {
                    revision,
                    is_draft,
                    pending_count,
                    excerpt,
                });
            }
            Ok(result)
        },
    )
}

fn checked_pending<'r>(
    row: &'r rusqlite::Row<'_>,
    revision: u64,
) -> Result<(i64, &'r str, &'r str, i64), StorageError> {
    let sequence = row.get::<_, i64>(0)?;
    let client_id = row.get_ref(1)?.as_str().map_err(|_| corrupt())?;
    let body = checked_text(row.get_ref(2)?)?;
    let timestamp_ms = row.get::<_, i64>(3)?;
    if sequence <= 0
        || sequence as u64 > revision
        || !valid_client(client_id)
        || body.trim_start().is_empty()
        || timestamp_ms < 0
    {
        return Err(corrupt());
    }
    Ok((sequence, client_id, body, timestamp_ms))
}

impl std::fmt::Debug for ReplyTarget {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplyTarget").field("excerpt_bytes",&self.excerpt.len()).finish_non_exhaustive()
    }
}

impl ReplyTarget {
    fn new(message: MessageRef<'_>) -> Self {
        Self {
            message_id: message.id.into(),
            sender_id: message.sender_id.into(),
            excerpt: excerpt(message.body),
            sender_name: None,
        }
    }
}

fn target_id(reply: &Option<ReplyTarget>) -> Option<&str> {
    reply.as_ref().map(|r| r.message_id.as_str())
}

impl ComposeSnapshot {
    fn read(db: &Connection, thread: &str, projection: Projection) -> Result<Self, StorageError> {
        let mut state = Self::default();
        let mut count = 0;
        let mut lookup = db.prepare(HEAD)?;
        let mut threads = lookup.query([thread])?;
        if let Some(row) = threads.next()? {
            let (revision, draft, pending_count) = checked_head(row)?;
            count = pending_count;
            state.revision = revision;
            state.draft = draft.to_owned();
        }
        let mut lookup = db.prepare(
            "SELECT sequence,client_id,body,timestamp_ms FROM compose_pending
            WHERE thread_id=?1 ORDER BY sequence LIMIT ?2",
        )?;
        let mut rows = lookup.query(params![thread, MAX_PENDING as i64 + 1])?;
        state.pending.reserve_exact(count);
        let mut last = 0;
        while let Some(row) = rows.next()? {
            let (sequence, client_id, body, timestamp_ms) = checked_pending(row, state.revision)?;
            if state.pending.len() >= count
                || sequence <= last
                || state.pending.iter().any(|item| item.client_id == client_id)
            {
                return Err(corrupt());
            }
            state.pending.push(PendingText {
                client_id: client_id.to_owned(),
                // Only Save can omit the payload. It still needs every key to
                // validate quotes and the count to preserve the thread head.
                body: if projection == Projection::Full {
                    body.to_owned()
                } else {
                    String::new()
                },
                timestamp_ms: timestamp_ms as u64,
                reply: None,
            });
            last = sequence;
        }
        if state.pending.len() != count {
            return Err(corrupt());
        }
        Ok(state)
    }

    fn resolve_replies(
        &mut self,
        db: &Connection,
        reader: &mut InboxReader,
        path: &Path,
        account: &str,
        thread: &str,
    ) -> Result<(), StorageError> {
        if !has_replies(db)? {
            return Ok(());
        }
        let mut lookup = db.prepare(
            "SELECT client_id,message_id FROM compose_replies WHERE thread_id=?1 LIMIT ?2",
        )?;
        let mut rows = lookup.query(params![thread, MAX_PENDING as i64 + 2])?;
        let mut keys = Vec::new();
        while let Some(row) = rows.next()? {
            let client = row.get_ref(0)?.as_str().map_err(|_| corrupt())?;
            let id = row.get_ref(1)?.as_str().map_err(|_| corrupt())?;
            if self.revision == 0 || keys.len() > self.pending.len() || valid_id(id).is_err() {
                return Err(corrupt());
            }
            let index = if client.is_empty() {
                None
            } else {
                Some(
                    self.pending
                        .iter()
                        .position(|p| p.client_id == client)
                        .ok_or_else(corrupt)?,
                )
            };
            keys.push((index, id.to_owned()));
        }
        if keys.is_empty() {
            return Ok(());
        }
        // One verified received snapshot and one prepared statement for all
        // 51 possible references, independent of total history length.
        let targets = reader.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            let mut messages = tx.prepare(MESSAGE_BY_ID)?;
            keys.iter()
                .map(|(index, id)| {
                    let mut rows = messages.query([id])?;
                    let message = MessageRef::checked_row(rows.next()?.ok_or_else(corrupt)?)?;
                    if message.thread_id != thread || message.id != id {
                        return Err(corrupt());
                    }
                    let mut body = super::mentions::named(tx, account, thread, id, message.body.to_owned())?;
                    if body.is_empty() {
                        body = super::cards::label_of(tx, id)?.unwrap_or_default();
                    }
                    Ok((*index, ReplyTarget { excerpt: excerpt(&body), ..ReplyTarget::new(message) }))
                })
                .collect::<Result<Vec<_>, StorageError>>()
        })?;
        for (index, target) in targets {
            match index {
                Some(i) => self.pending[i].reply = Some(target),
                None => self.reply = Some(target),
            }
        }
        Ok(())
    }

    fn changes(
        &self,
        action: ComposeAction<'_>,
        reply_id: Option<&str>,
    ) -> Result<bool, StorageError> {
        use ComposeAction::*;
        let conflict = || {
            error(
                "compose_conflict",
                "Composition revision or client ID changed",
            )
        };
        if let Queue {
            client_id,
            body,
            timestamp_ms,
            ..
        } = action
        {
            if let Some(prior) = self.pending.iter().find(|item| item.client_id == client_id) {
                return if prior.body == body
                    && prior.timestamp_ms == timestamp_ms
                    && target_id(&prior.reply) == reply_id
                {
                    Ok(false)
                } else {
                    Err(conflict())
                };
            }
        }
        match action {
            Load => Ok(false),
            Save { expected, .. } | Queue { expected, .. } | Remove { expected, .. }
                if expected != self.revision =>
            {
                Err(conflict())
            }
            Save { draft, .. } => Ok(self.draft != draft || target_id(&self.reply) != reply_id),
            Queue { .. } if self.pending.len() >= MAX_PENDING => {
                Err(error("compose_full", "Local pending queue is full"))
            }
            Remove { client_id, .. }
                if !self.pending.iter().any(|item| item.client_id == client_id) =>
            {
                Err(conflict())
            }
            _ => Ok(true),
        }
    }

    fn apply(
        &mut self,
        db: &Connection,
        thread: &str,
        action: ComposeAction<'_>,
        reply: Option<ReplyTarget>,
    ) -> Result<(), StorageError> {
        use ComposeAction::*;
        if self.revision == i64::MAX as u64 {
            return Err(error("storage_exhausted", "Composition revision exhausted"));
        }
        self.revision += 1;
        if reply.is_some() && !has_replies(db)? {
            db.execute(REPLIES, [])?;
            db.pragma_update(None, "user_version", 2)?;
        }
        if let Remove { client_id, .. } = action {
            if self
                .pending
                .iter()
                .any(|p| p.client_id == client_id && p.reply.is_some())
            {
                db.execute(
                    "DELETE FROM compose_replies WHERE thread_id=?1 AND client_id=?2",
                    [thread, client_id],
                )?;
            }
        } else if !matches!(action, Save { .. }) || target_id(&self.reply) != target_id(&reply) {
            if self.reply.take().is_some() {
                db.execute(
                    "DELETE FROM compose_replies WHERE thread_id=?1 AND client_id=''",
                    [thread],
                )?;
            }
            if let Some(target) = &reply {
                let key = match action {
                    Queue { client_id, .. } => client_id,
                    _ => "",
                };
                db.execute(
                    "INSERT INTO compose_replies VALUES(?1,?2,?3)",
                    [thread, key, &target.message_id],
                )?;
            }
        }
        match action {
            Load => unreachable!(),
            Save { draft, .. } => {
                self.draft = draft.to_owned();
                self.reply = reply;
            }
            Queue {
                client_id,
                body,
                timestamp_ms,
                ..
            } => {
                db.execute(
                    "INSERT INTO compose_pending VALUES(?1,?2,?3,?4,?5)",
                    params![
                        thread,
                        self.revision as i64,
                        client_id,
                        body,
                        timestamp_ms as i64
                    ],
                )?;
                self.pending.push(PendingText {
                    client_id: client_id.into(),
                    body: body.into(),
                    timestamp_ms,
                    reply,
                });
                self.draft.clear();
            }
            Remove { client_id, .. } => {
                if db.execute(
                    "DELETE FROM compose_pending WHERE thread_id=?1 AND client_id=?2",
                    params![thread, client_id],
                )? != 1
                {
                    return Err(corrupt());
                }
                self.pending.retain(|item| item.client_id != client_id);
            }
        }
        db.execute(
            "INSERT INTO compose_threads VALUES(?1,?2,?3,?4)
             ON CONFLICT(thread_id) DO UPDATE SET revision=excluded.revision,
                 draft=excluded.draft,pending_count=excluded.pending_count",
            params![
                thread,
                self.revision as i64,
                self.draft,
                self.pending.len() as i64
            ],
        )?;
        Ok(())
    }
}
