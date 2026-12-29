//! What happens to a stored message after it arrived: edits, unsends, attachments and reactions.
//!
//! Additive tables sit beside `inbox_messages`, which is left exactly as it was (search relies
//! on its exact definition): `inbox_message_state` holds one row only for a message that is not
//! plain text or has been edited or unsent, and `inbox_reactions` holds one row per
//! (message, reacting person). `inbox_replies` holds links without copying the quoted body. A store created before them gains the tables the next time a writer
//! opens it, with every message kept; readers of a store that has not been migrated simply see
//! plain messages.
//!
//! The text stays in `inbox_messages.body`: an edit replaces it and an unsend clears it, so search,
//! which reads only bodies, finds the new text and never the old. Message text and emoji are
//! personal data: nothing here logs or formats one outside a returned value.

use super::{InboxMessage, InboxStore, StorageError, error, insert_message, read_progress, valid_id, validate_message};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::HashMap;

pub(super) const STATE_TABLE: &str = "CREATE TABLE inbox_message_state(message_id TEXT PRIMARY KEY,kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 31),edited_at_ms INTEGER CHECK(edited_at_ms IS NULL OR edited_at_ms>=0),unsent INTEGER NOT NULL CHECK(unsent IN (0,1))) STRICT";
/// The table of inboxes made before there were more than eight kinds. Readers take either; the
/// next writer rebuilds it.
const NARROW_STATE_TABLE: &str = "CREATE TABLE inbox_message_state(message_id TEXT PRIMARY KEY,kind INTEGER NOT NULL CHECK(kind BETWEEN 0 AND 7),edited_at_ms INTEGER CHECK(edited_at_ms IS NULL OR edited_at_ms>=0),unsent INTEGER NOT NULL CHECK(unsent IN (0,1))) STRICT";
pub(super) const REACTIONS_TABLE: &str = "CREATE TABLE inbox_reactions(message_id TEXT NOT NULL,sender_id TEXT NOT NULL,emoji TEXT NOT NULL,timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0),PRIMARY KEY(message_id,sender_id)) STRICT";

pub(super) const EDITS_TABLE: &str = "CREATE TABLE inbox_edit_versions(message_id TEXT PRIMARY KEY,edit_count INTEGER NOT NULL CHECK(edit_count>0)) STRICT";

pub(super) const REPLIES_TABLE: &str = "CREATE TABLE inbox_replies(message_id TEXT PRIMARY KEY,target_id TEXT NOT NULL CHECK(target_id<>message_id)) STRICT";

/// A reply received in a conversation. IDs are never printed in diagnostics.
pub struct ReplyLink {
    pub thread_id: String,
    pub message_id: String,
    pub target_id: String,
}

impl std::fmt::Debug for ReplyLink {
    fn fmt(&self, f:&mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplyLink").finish_non_exhaustive()
    }
}

/// Most changes accepted by one call.
pub const MAX_CHANGES: usize = 1_000;
/// Most message IDs resolved in one read: a full history page.
pub const MAX_DETAIL_LOOKUPS: usize = 100;
/// Longest reaction, in bytes. A family or flag sequence with skin tones fits well inside it.
pub const MAX_EMOJI_BYTES: usize = 64;
/// Most reaction rows kept. A reaction past the cap is dropped, never an error, so a sync cannot
/// stall on an oversized account. A removed reaction keeps its (empty) row so that an older
/// reaction arriving late cannot bring it back.
const MAX_REACTION_ROWS: i64 = 500_000;
/// Most distinct reactions shown for one message.
const MAX_SHOWN_REACTIONS: usize = 8;
const MAX_BODY_BYTES: usize = 64 * 1024;

/// What a stored message is. The codes are stored and are also what Java receives, so they never
/// change meaning: `Text` is 0 and has no state row of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MessageKind {
    #[default]
    Text,
    Image,
    Video,
    /// Push-to-talk voice note.
    Voice,
    Audio,
    Document,
    Sticker,
    /// Attachment of a kind this client does not recognize.
    Other,
    // The kinds below stand for a message that only says what came. Nothing of it is kept.
    // Code 8 is what Java calls an event line, so no stored message has it.
    ViewOnce,
    Location,
    LiveLocation,
    Contact,
    Poll,
    Invite,
    /// Camera media that stays in the chat.
    Camera,
    /// An encrypted video that plays as a GIF. Its file is a video like any other.
    Gif,
    /// An earlier message brought up again. Its reply link names that message.
    Bumped,
    // A picture or video to be opened once. The kind says how often it may still be opened; its
    // keys are the app's sealed file and are never stored here. A replay one becomes a once one
    // when first opened, and a once one a viewed one.
    OncePhoto,
    OnceVideo,
    ReplayPhoto,
    ReplayVideo,
    ViewedPhoto,
    ViewedVideo,
}

impl MessageKind {
    pub fn code(self) -> i64 {
        match self {
            Self::Text => 0,
            Self::Image => 1,
            Self::Video => 2,
            Self::Voice => 3,
            Self::Audio => 4,
            Self::Document => 5,
            Self::Sticker => 6,
            Self::Other => 7,
            Self::ViewOnce => 9,
            Self::Location => 10,
            Self::LiveLocation => 11,
            Self::Contact => 12,
            Self::Poll => 13,
            Self::Invite => 14,
            Self::Camera => 15,
            Self::Gif => 16,
            Self::Bumped => 17,
            Self::OncePhoto => 18,
            Self::OnceVideo => 19,
            Self::ReplayPhoto => 20,
            Self::ReplayVideo => 21,
            Self::ViewedPhoto => 22,
            Self::ViewedVideo => 23,
        }
    }

    /// What an opening leaves of a view-once message, or None where there is nothing to open.
    pub fn after_opening(self) -> Option<Self> {
        Some(match self {
            Self::ReplayPhoto => Self::OncePhoto,
            Self::ReplayVideo => Self::OnceVideo,
            Self::OncePhoto => Self::ViewedPhoto,
            Self::OnceVideo => Self::ViewedVideo,
            _ => return None,
        })
    }

    /// The line shown for a message of which only the type is known, or None. Android's
    /// `NativeInbox.Message.placeholder` says the same.
    pub fn unshown_line(self) -> Option<&'static str> {
        Some(match self {
            Self::ViewOnce => "Sent a view-once photo or video. Open Messenger to see it.",
            Self::Location => "Shared a location. Open Messenger to see it.",
            Self::LiveLocation => "Shared a live location. Open Messenger to see it.",
            Self::Contact => "Shared contact details. Open Messenger to see them.",
            Self::Poll => "Created a poll. Open Messenger to see it.",
            Self::Invite => "Sent a group invite. Open Messenger to see it.",
            Self::Camera => "Sent a photo or video. Open Messenger to see it.",
            Self::Bumped => "Bumped a message.",
            Self::OncePhoto | Self::ReplayPhoto => "▶\u{fe0e} View photo",
            Self::OnceVideo | Self::ReplayVideo => "▶\u{fe0e} View video",
            Self::ViewedPhoto => "View once photo, viewed",
            Self::ViewedVideo => "View once video, viewed",
            _ => return None,
        })
    }

    /// The line for a message of this kind whose content is saved and shown here.
    pub fn shown_line(self) -> Option<&'static str> {
        Some(match self {
            Self::Location => "Shared a location.",
            Self::LiveLocation => "Shared a live location.",
            Self::Poll => "Created a poll.",
            Self::Contact => "Shared contact details.",
            _ => return None,
        })
    }

    /// Mirror the visible attachment text used when starting a draft on
    /// Android. Rebuild it from current message state, never a saved quote.
    /// `shown` is set when what the message says is saved here.
    pub(super) fn reply_text(self, body: &str, shown: Option<&'static str>) -> String {
        let label = match self {
            Self::Text => return super::compose::excerpt(body),
            Self::Image => "📷 Photo",
            Self::Video => "🎥 Video",
            Self::Gif => "GIF",
            Self::Voice => "🎤 Voice message",
            Self::Audio => "🎵 Audio",
            Self::Document => "📄 File",
            Self::Sticker => "Sticker",
            Self::Other => "📎 Attachment",
            Self::ViewOnce | Self::Location | Self::LiveLocation | Self::Contact | Self::Poll
                | Self::Invite | Self::Camera | Self::Bumped | Self::OncePhoto | Self::OnceVideo | Self::ReplayPhoto
                | Self::ReplayVideo | Self::ViewedPhoto | Self::ViewedVideo => shown.or_else(|| self.unshown_line()).unwrap_or_default(),
        };
        if body.is_empty() { return label.into(); }
        super::compose::excerpt(&format!("{label}\n{body}"))
    }

    pub fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => Self::Text,
            1 => Self::Image,
            2 => Self::Video,
            3 => Self::Voice,
            4 => Self::Audio,
            5 => Self::Document,
            6 => Self::Sticker,
            7 => Self::Other,
            9 => Self::ViewOnce,
            10 => Self::Location,
            11 => Self::LiveLocation,
            12 => Self::Contact,
            13 => Self::Poll,
            14 => Self::Invite,
            15 => Self::Camera,
            16 => Self::Gif,
            17 => Self::Bumped,
            18 => Self::OncePhoto,
            19 => Self::OnceVideo,
            20 => Self::ReplayPhoto,
            21 => Self::ReplayVideo,
            22 => Self::ViewedPhoto,
            23 => Self::ViewedVideo,
            _ => return None,
        })
    }
}

/// One reaction and how many people chose it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionCount {
    pub emoji: String,
    pub count: u32,
}

/// Everything a reader needs beyond the stored row. The default is a plain, untouched message.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageDetail {
    pub kind: MessageKind,
    pub edited: bool,
    pub unsent: bool,
    /// Most chosen first; never present for an unsent message.
    pub reactions: Vec<ReactionCount>,
    /// The viewer’s saved choice, even when outside the most common eight.
    pub my_reaction: Option<String>,
    /// Resolved from the current original in this conversation.
    pub reply: Option<super::ReplyTarget>,
    /// The heading of a reply to a story or a note, in the server's words.
    pub reply_line: Option<String>,
    /// Sent on from another chat.
    pub forwarded: bool,
    /// The pictures it was sent together with, and its place among them.
    pub set: Option<(String, u32)>,
    /// Someone else's device has our message. Always set on a seen one.
    pub delivered: bool,
    /// Someone else has read our message.
    pub seen: bool,
    /// Who read our message in a group, ready to show.
    pub seen_by: Option<String>,
    /// The people whose newest read message is this one, whoever sent it: the first few, and how many more.
    pub readers: Vec<super::SeenReader>,
    pub more_readers: u32,
    /// An event line of the chat, not a message. It can only be shown.
    pub event: bool,
    /// Mentions to emphasise in the shown body: offset and length in UTF-16 units.
    pub mentions: Vec<(u32, u32)>,
    /// Whom each of them names, in the same order. Empty for everyone.
    pub mentioned: Vec<String>,
    /// Everyone in the chat sees it as pinned.
    pub pinned: bool,
    /// The link or shared post the message carries.
    pub card: Option<super::MessageCard>,
    /// The shared place the message is.
    pub place: Option<super::StoredPlace>,
    /// The contact card the message is.
    pub contact: Option<super::StoredContact>,
    /// The question and options of the poll the message is.
    pub poll_text: Option<super::StoredPoll>,
    /// Its counted votes, when the poll's key was kept.
    pub poll_votes: Option<super::Poll>,
    /// How many earlier texts are kept for an edited message.
    pub earlier: u32,
    /// 1 to 3 for a quick reaction its sender held to send larger.
    pub hot_emoji_size: Option<u8>,
}

impl MessageDetail {
    /// Compact summary under a message, such as `❤️ 2  😂 1`. Empty when there are no reactions.
    pub fn reaction_summary(&self) -> String {
        let mut text = String::new();
        for reaction in &self.reactions {
            if !text.is_empty() {
                text.push_str("  ");
            }
            text.push_str(&reaction.emoji);
            text.push(' ');
            text.push_str(&reaction.count.to_string());
        }
        text
    }
}

/// One change to apply to the inbox, in arrival order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InboxChange {
    /// A message that is an attachment. `message.body` is its caption, or empty.
    Attachment { message: InboxMessage, kind: MessageKind },
    /// Replace the text of a message its own sender wrote. The newest `edited_at_ms` wins.
    Edit { message_id: String, sender_id: String, text: String, edited_at_ms: u64 },
    /// Unsend (delete for everyone) a message. Only its sender may.
    Unsend { message_id: String, sender_id: String },
    /// One reaction per (message, sender); an empty emoji removes it. The target need not be
    /// stored yet. The newest `timestamp_ms` wins.
    Reaction { message_id: String, sender_id: String, emoji: String, timestamp_ms: u64 },
}

/// What one change did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeOutcome {
    Applied,
    /// Nothing to do: a repeat, an older edit or reaction, or a message already stored.
    Unchanged,
    /// An edit or unsend for a message that is not stored.
    MissingTarget,
    /// Not the target's sender, or an edit of an unsent message.
    Refused,
    /// Past a storage cap.
    Dropped,
}

/// True when both tables exist with exactly the definitions this store creates.
/// A foreign definition is refused rather than trusted.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    Ok(state_table(connection)?.is_some() && exact(connection, "inbox_reactions", REACTIONS_TABLE)?)
}

/// Whether the state table is there, and if so whether it is the narrow one.
fn state_table(connection: &Connection) -> Result<Option<bool>, StorageError> {
    match schema_of(connection, "inbox_message_state")?.as_deref() {
        None => Ok(None),
        Some(STATE_TABLE) => Ok(Some(false)),
        Some(NARROW_STATE_TABLE) => Ok(Some(true)),
        Some(_) => Err(unsupported()),
    }
}

fn unsupported() -> StorageError { error("schema_unsupported", "Unsupported inbox database schema") }

fn schema_of(connection: &Connection, name: &str) -> Result<Option<String>, StorageError> {
    // A page asks this for many tables. Kept compiled, it still reads the schema every time.
    Ok(connection
        .prepare_cached("SELECT sql FROM sqlite_schema WHERE name=?1 COLLATE NOCASE AND type IN ('table','view')")?
        .query_row([name], |r| r.get(0))
        .optional()?)
}

/// Rebuilds the narrow table with every row. The sticker index goes with the old table and is
/// made again if it was there.
fn widen(tx: &Transaction<'_>) -> Result<(), StorageError> {
    let index: Option<String> = tx.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='inbox_live_stickers' AND type='index'", [], |r| r.get(0))
        .optional()?;
    tx.execute_batch("ALTER TABLE inbox_message_state RENAME TO inbox_message_state_narrow")?;
    tx.execute_batch(STATE_TABLE)?;
    tx.execute_batch("INSERT INTO inbox_message_state SELECT message_id,kind,edited_at_ms,unsent FROM inbox_message_state_narrow;
        DROP TABLE inbox_message_state_narrow")?;
    if let Some(index) = index {
        tx.execute_batch(&index)?;
    }
    Ok(())
}

pub(super) fn exact(connection: &Connection, name: &str, expected: &str) -> Result<bool, StorageError> {
    match schema_of(connection, name)?.as_deref() {
        None => Ok(false),
        Some(sql) if sql == expected => Ok(true),
        Some(_) => Err(unsupported()),
    }
}

/// Create the missing companion tables.
pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    match state_table(tx)? {
        None => tx.execute_batch(STATE_TABLE)?,
        Some(true) => widen(tx)?,
        Some(false) => {}
    }
    for (name, ddl) in [("inbox_reactions", REACTIONS_TABLE), ("inbox_replies", REPLIES_TABLE), ("inbox_edit_versions", EDITS_TABLE)] {
        if !exact(tx, name, ddl)? {
            tx.execute_batch(ddl)?;
        }
    }
    Ok(())
}

fn validate_emoji(emoji: &str) -> Result<(), StorageError> {
    if emoji.len() > MAX_EMOJI_BYTES || emoji.chars().any(char::is_control) {
        return Err(error("input_invalid", "Invalid inbox reaction"));
    }
    Ok(())
}

fn validate_change(change: &InboxChange) -> Result<(), StorageError> {
    let bad = || error("input_invalid", "Invalid inbox change");
    match change {
        InboxChange::Attachment { message, kind } => {
            validate_message(message)?;
            if *kind == MessageKind::Text {
                return Err(bad());
            }
        }
        InboxChange::Edit { message_id, sender_id, text, edited_at_ms } => {
            valid_id(message_id)?;
            valid_id(sender_id)?;
            if text.is_empty() || text.len() > MAX_BODY_BYTES || *edited_at_ms > i64::MAX as u64 {
                return Err(bad());
            }
        }
        InboxChange::Unsend { message_id, sender_id } => {
            valid_id(message_id)?;
            valid_id(sender_id)?;
        }
        InboxChange::Reaction { message_id, sender_id, emoji, timestamp_ms } => {
            valid_id(message_id)?;
            valid_id(sender_id)?;
            validate_emoji(emoji)?;
            if *timestamp_ms > i64::MAX as u64 {
                return Err(bad());
            }
        }
    }
    Ok(())
}

fn apply_one(tx: &Transaction<'_>, change: &InboxChange) -> Result<ChangeOutcome, StorageError> {
    // A change to a message this device removed is finished with, not missing its target.
    if let InboxChange::Edit { message_id, .. } | InboxChange::Unsend { message_id, .. }
        | InboxChange::Reaction { message_id, .. } = change
    {
        if super::removals::removed_here(tx, message_id)? {
            return Ok(ChangeOutcome::Unchanged);
        }
    }
    match change {
        InboxChange::Attachment { message, kind } => {
            if !insert_message(tx, message)? {
                return Ok(ChangeOutcome::Unchanged);
            }
            tx.execute(
                "INSERT INTO inbox_message_state(message_id,kind,edited_at_ms,unsent) VALUES(?1,?2,NULL,0)
                 ON CONFLICT(message_id) DO UPDATE SET kind=excluded.kind",
                params![message.id, kind.code()],
            )?;
            Ok(ChangeOutcome::Applied)
        }
        InboxChange::Edit { message_id, sender_id, text, edited_at_ms } => {
            let Some(stored_sender) = sender_of(tx, message_id)? else { return Ok(ChangeOutcome::MissingTarget) };
            let (edited_at, unsent) = state_of(tx, message_id)?;
            if stored_sender != *sender_id || unsent {
                return Ok(ChangeOutcome::Refused);
            }
            let at = *edited_at_ms as i64;
            if edited_at.is_some_and(|seen| seen >= at) {
                return Ok(ChangeOutcome::Unchanged);
            }
            super::cards::edited(tx, message_id, text)?;
            super::hot_emoji::forget(tx, message_id)?;
            super::readable::keep(tx, message_id, text, *edited_at_ms)?;
            tx.execute("UPDATE inbox_messages SET body=?2 WHERE id=?1", params![message_id, text])?;
            tx.execute(
                "INSERT INTO inbox_message_state(message_id,kind,edited_at_ms,unsent) VALUES(?1,0,?2,0)
                 ON CONFLICT(message_id) DO UPDATE SET edited_at_ms=excluded.edited_at_ms",
                params![message_id, at],
            )?;
            Ok(ChangeOutcome::Applied)
        }
        InboxChange::Unsend { message_id, sender_id } => {
            let Some(stored_sender) = sender_of(tx, message_id)? else { return Ok(ChangeOutcome::MissingTarget) };
            if stored_sender != *sender_id {
                return Ok(ChangeOutcome::Refused);
            }
            if state_of(tx, message_id)?.1 {
                return Ok(ChangeOutcome::Unchanged);
            }
            // The row stays so the conversation keeps its place; only the text goes.
            super::cards::forget(tx, message_id)?;
            super::hot_emoji::forget(tx, message_id)?;
            super::pins::forget_message(tx, message_id)?;
            tx.execute("UPDATE inbox_messages SET body='' WHERE id=?1", [message_id])?;
            tx.execute(
                "INSERT INTO inbox_message_state(message_id,kind,edited_at_ms,unsent) VALUES(?1,0,NULL,1)
                 ON CONFLICT(message_id) DO UPDATE SET unsent=1",
                [message_id],
            )?;
            Ok(ChangeOutcome::Applied)
        }
        InboxChange::Reaction { message_id, sender_id, emoji, timestamp_ms } => {
            let at = *timestamp_ms as i64;
            let known: Option<(i64, String)> = tx
                .query_row(
                    "SELECT timestamp_ms,emoji FROM inbox_reactions WHERE message_id=?1 AND sender_id=?2",
                    [message_id, sender_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match known {
                Some((seen, _)) if seen >= at => Ok(ChangeOutcome::Unchanged),
                Some((_, before)) => {
                    tx.execute(
                        "UPDATE inbox_reactions SET emoji=?3,timestamp_ms=?4 WHERE message_id=?1 AND sender_id=?2",
                        params![message_id, sender_id, emoji, at],
                    )?;
                    // The same emoji under a newer stamp is the same reaction, told already.
                    if !emoji.is_empty() && before != *emoji {
                        super::reaction_news::note(tx, message_id, sender_id)?;
                    }
                    Ok(ChangeOutcome::Applied)
                }
                None => {
                    let rows: i64 = tx.query_row("SELECT count(*) FROM inbox_reactions", [], |r| r.get(0))?;
                    if rows >= MAX_REACTION_ROWS {
                        return Ok(ChangeOutcome::Dropped);
                    }
                    tx.execute(
                        "INSERT INTO inbox_reactions(message_id,sender_id,emoji,timestamp_ms) VALUES(?1,?2,?3,?4)",
                        params![message_id, sender_id, emoji, at],
                    )?;
                    if !emoji.is_empty() {
                        super::reaction_news::note(tx, message_id, sender_id)?;
                    }
                    Ok(ChangeOutcome::Applied)
                }
            }
        }
    }
}

fn openable(connection: &Connection, account: &str, thread: &str, id: &str)
    -> Result<Option<MessageKind>, StorageError> {
    let code: Option<i64> = connection.query_row(
        "SELECT s.kind FROM inbox_messages m JOIN inbox_message_state s ON s.message_id=m.id
         WHERE m.id=?1 AND m.thread_id=?2 AND m.sender_id<>?3 AND s.unsent=0",
        [id, thread, account], |r| r.get(0)).optional()?;
    Ok(code.and_then(MessageKind::from_code).filter(|kind| kind.after_opening().is_some()))
}

fn sender_of(connection: &Connection, id: &str) -> Result<Option<String>, StorageError> {
    Ok(connection.query_row("SELECT sender_id FROM inbox_messages WHERE id=?1", [id], |r| r.get(0)).optional()?)
}

/// The stored edit time and unsent flag; `(None, false)` for a message without a state row.
fn state_of(connection: &Connection, id: &str) -> Result<(Option<i64>, bool), StorageError> {
    let row: Option<(Option<i64>, i64)> = connection
        .query_row("SELECT edited_at_ms,unsent FROM inbox_message_state WHERE message_id=?1", [id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    Ok(row.map_or((None, false), |(edited, unsent)| (edited, unsent != 0)))
}

/// A stored message whose text is no longer the text it arrived with: replaying the original
/// delivery must not conflict with it. `thread`, `sender` and `time` must still match.
pub(super) fn text_replaced(connection: &Connection, message: &InboxMessage) -> Result<bool, StorageError> {
    if !available(connection)? {
        return Ok(false);
    }
    Ok(connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM inbox_messages m JOIN inbox_message_state s ON s.message_id=m.id
         WHERE m.id=?1 AND m.thread_id=?2 AND m.sender_id=?3 AND m.timestamp_ms=?4
           AND (s.edited_at_ms IS NOT NULL OR s.unsent=1))",
        params![message.id, message.thread_id, message.sender_id, message.timestamp_ms as i64],
        |r| r.get(0),
    )?)
}

/// A plain-thread reaction must match an existing target. A server deletion
/// has no timestamp, so it clears the emoji without moving its last watermark.
pub struct ThreadReaction {
    pub thread_id: String,
    pub message_id: String,
    pub sender_id: String,
    pub emoji: String,
    pub timestamp_ms: Option<u64>,
}

/// LightSpeed uses a per-message edit count rather than an edit timestamp.
/// A full row also pins the original thread and author. A standalone edit
/// names only the message, so the existing account-bound row supplies both.
pub struct PlainEdit<'a> {
    pub message_id: &'a str,
    pub original: Option<(&'a str, &'a str)>,
    pub version: i64,
    pub text: &'a str,
}

impl InboxStore {
    /// Apply server edits only to known, live, ordinary plain messages. The
    /// zero edit time is a display marker for an unknown time, never a revision.
    pub fn apply_plain_edits(&mut self, account:&str, updates:&[PlainEdit<'_>]) -> Result<usize,StorageError> {
        if account!=self.account {return Err(error("owner_mismatch","Inbox belongs to another account"));}
        if updates.len()>MAX_CHANGES {return Err(error("input_invalid","Too many plain edits"));}
        let tx=self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx,account)?;
        if !available(&tx)? || !exact(&tx,"inbox_edit_versions",EDITS_TABLE)? || super::threads_schema(&tx)?.is_none() {
            return Err(error("schema_unsupported","Inbox edit state unavailable"));
        }
        let mut changed=0;
        {
            let mut advance=tx.prepare(
                "INSERT INTO inbox_edit_versions(message_id,edit_count)
                 SELECT m.id,?2 FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
                 LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND t.encrypted=0 AND t.kind IN (1,2)
                 AND coalesce(s.unsent,0)=0 AND coalesce(s.kind,0)=0
                 AND (?3 IS NULL OR (m.thread_id=?3 AND m.sender_id=?4))
                 ON CONFLICT(message_id) DO UPDATE SET edit_count=?2 WHERE edit_count<?2")?;
            let mut body=tx.prepare("UPDATE inbox_messages SET body=?2 WHERE id=?1")?;
            let mut state=tx.prepare(
                "INSERT INTO inbox_message_state(message_id,kind,edited_at_ms,unsent) VALUES(?1,0,0,0)
                 ON CONFLICT(message_id) DO UPDATE SET edited_at_ms=coalesce(edited_at_ms,0)")?;
            for edit in updates {
                if edit.version<=0 || edit.text.is_empty() || edit.text.len()>MAX_BODY_BYTES || valid_id(edit.message_id).is_err() {continue;}
                let (thread,sender)=edit.original.unzip();
                if advance.execute(params![edit.message_id,edit.version,thread,sender])?==0 {continue;}
                super::cards::edited(&tx,edit.message_id,edit.text)?;
                super::hot_emoji::forget(&tx,edit.message_id)?;
                // The server's edit count says nothing about when.
                super::readable::keep(&tx,edit.message_id,edit.text,0)?;
                body.execute([edit.message_id,edit.text])?;
                state.execute([edit.message_id])?;
                changed+=1;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// An original may arrive after the reply. Resolve its thread and excerpt at
    /// read time so adoption, edits and unsends never leave stale text behind.
    pub fn link_replies(&mut self, account: &str, links: &[ReplyLink]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if links.len() > MAX_CHANGES { return Err(error("input_invalid", "Too many inbox reply links")); }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !exact(&tx, "inbox_replies", REPLIES_TABLE)? {
            return Err(error("schema_unsupported", "Inbox reply links are unavailable"));
        }
        let mut changed = 0;
        {
            let mut insert = tx.prepare(
                "INSERT INTO inbox_replies(message_id,target_id)
                 SELECT id,?3 FROM inbox_messages WHERE id=?1 AND thread_id=?2 AND id<>?3
                 ON CONFLICT(message_id) DO NOTHING")?;
            for link in links {
                valid_id(&link.thread_id)?;
                valid_id(&link.message_id)?;
                valid_id(&link.target_id)?;
                changed += insert.execute([&link.message_id,&link.thread_id,&link.target_id])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn apply_thread_reactions(&mut self, account: &str, changes: &[ThreadReaction]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if changes.len() > MAX_CHANGES { return Err(error("input_invalid", "Too many inbox changes")); }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? || super::threads_schema(&tx)?.is_none() {
            return Err(error("schema_unsupported", "Inbox message changes are unavailable"));
        }
        let mut count = 0;
        {
            let mut target = tx.prepare(
                "SELECT EXISTS(SELECT 1 FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
                    LEFT JOIN inbox_message_state s ON s.message_id=m.id
                    WHERE m.id=?1 AND m.thread_id=?2 AND t.encrypted=0 AND coalesce(s.unsent,0)=0)")?;
            let mut remove = tx.prepare("UPDATE inbox_reactions SET emoji='' WHERE message_id=?1 AND sender_id=?2 AND emoji<>''")?;
            for change in changes {
                valid_id(&change.thread_id)?;
                valid_id(&change.message_id)?;
                valid_id(&change.sender_id)?;
                if !target.query_row([&change.message_id, &change.thread_id], |r| r.get::<_,bool>(0))? { continue; }
                match change.timestamp_ms {
                    Some(timestamp_ms) => {
                        let row = InboxChange::Reaction { message_id: change.message_id.clone(), sender_id: change.sender_id.clone(),
                            emoji: change.emoji.clone(), timestamp_ms };
                        validate_change(&row)?;
                        if apply_one(&tx, &row)? == ChangeOutcome::Applied { count += 1; }
                    }
                    None if change.emoji.is_empty() => count += remove.execute([&change.message_id, &change.sender_id])?,
                    None => return Err(error("input_invalid", "Missing reaction time")),
                }
            }
        }
        tx.commit()?;
        Ok(count)
    }

    /// Apply changes in order in one immediate transaction and report each outcome in the same
    /// order. Invalid input rejects the whole call; a missing target, a wrong sender or a stale
    /// timestamp is an outcome, never an error. A reaction whose message is not stored yet is kept.
    pub fn apply_changes(&mut self, account: &str, changes: &[InboxChange]) -> Result<Vec<ChangeOutcome>, StorageError> {
        self.apply_changes_expiring(account, changes, &[], 0)
    }

    /// [apply_changes](Self::apply_changes), saving each new attachment's deadline with it.
    pub fn apply_changes_expiring(&mut self, account: &str, changes: &[InboxChange], timers: &[super::MessageTimer],
        now_ms: u64) -> Result<Vec<ChangeOutcome>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if changes.len() > MAX_CHANGES {
            return Err(error("input_invalid", "Too many inbox changes"));
        }
        for change in changes {
            validate_change(change)?;
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox message changes are unavailable"));
        }
        let mut outcomes = Vec::with_capacity(changes.len());
        for change in changes {
            let timer = match change {
                InboxChange::Attachment { message, .. } => timers.iter().find(|t| t.message_id == message.id),
                _ => None,
            };
            if let Some(timer) = timer { super::expiry::arriving(&tx, account, timer, now_ms)?; }
            outcomes.push(apply_one(&tx, change)?);
            if let Some(timer) = timer { super::expiry::record(&tx, timer)?; }
        }
        tx.commit()?;
        Ok(outcomes)
    }

    fn apply_single(&mut self, account: &str, change: InboxChange) -> Result<ChangeOutcome, StorageError> {
        Ok(self.apply_changes(account, &[change])?[0])
    }

    /// Store an attachment as a message row with its kind and caption. Idempotent.
    pub fn insert_attachment(&mut self, account: &str, message: &InboxMessage, kind: MessageKind) -> Result<ChangeOutcome, StorageError> {
        self.apply_single(account, InboxChange::Attachment { message: message.clone(), kind })
    }

    /// Replace a message's text and mark it edited. See [`InboxChange::Edit`].
    pub fn apply_edit(&mut self, account: &str, message_id: &str, sender_id: &str, text: &str, edited_at_ms: u64) -> Result<ChangeOutcome, StorageError> {
        self.apply_single(
            account,
            InboxChange::Edit {
                message_id: message_id.into(),
                sender_id: sender_id.into(),
                text: text.into(),
                edited_at_ms,
            },
        )
    }

    /// Unsend a message: the row stays, its text goes. See [`InboxChange::Unsend`].
    pub fn apply_unsend(&mut self, account: &str, message_id: &str, sender_id: &str) -> Result<ChangeOutcome, StorageError> {
        self.apply_single(account, InboxChange::Unsend { message_id: message_id.into(), sender_id: sender_id.into() })
    }

    /// Set or remove (empty emoji) one person's reaction. See [`InboxChange::Reaction`].
    pub fn apply_reaction(&mut self, account: &str, message_id: &str, sender_id: &str, emoji: &str, timestamp_ms: u64) -> Result<ChangeOutcome, StorageError> {
        self.apply_single(
            account,
            InboxChange::Reaction {
                message_id: message_id.into(),
                sender_id: sender_id.into(),
                emoji: emoji.into(),
                timestamp_ms,
            },
        )
    }

    /// The kind of a view-once message of this chat that may be opened now: someone else's, still
    /// here and not used up.
    pub fn view_once(&self, account: &str, thread: &str, id: &str) -> Result<Option<MessageKind>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(thread)?;
        valid_id(id)?;
        if !available(&self.connection)? { return Ok(None); }
        openable(&self.connection, account, thread, id)
    }

    /// Uses up one opening. `erase` drops the keys once none is left; it runs before the change is
    /// committed, and where it fails nothing changes. False where there was nothing to open.
    pub fn spend_view_once(&mut self, account: &str, thread: &str, id: &str, erase: impl FnOnce() -> bool)
        -> Result<bool, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(thread)?;
        valid_id(id)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? { return Ok(false); }
        let Some(next) = openable(&tx, account, thread, id)?.and_then(MessageKind::after_opening) else {
            return Ok(false);
        };
        tx.execute("UPDATE inbox_message_state SET kind=?2 WHERE message_id=?1", params![id, next.code()])?;
        if next.after_opening().is_none() && !erase() { return Ok(false); }
        tx.commit()?;
        Ok(true)
    }

    /// The videos and GIFs of encrypted chats, by their IDs. None once [`Self::films_seen_through`] was called.
    pub fn sealed_films(&self, account: &str) -> Result<Vec<String>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if self.connection.table_exists(None, "inbox_films_seen_through")? { return Ok(Vec::new()); }
        let mut found = self.connection.prepare(
            "SELECT s.message_id FROM inbox_message_state s JOIN inbox_messages m ON m.id=s.message_id
             JOIN inbox_threads t ON t.thread_id=m.thread_id WHERE s.kind IN (?1,?2) AND s.unsent=0 AND t.encrypted=1")?;
        let ids = found.query_map(params![MessageKind::Video.code(), MessageKind::Gif.code()], |row| row.get(0))?.collect::<Result<_, _>>()?;
        Ok(ids)
    }

    /// The films saved by earlier versions were looked at, which is not needed again.
    pub fn films_seen_through(&mut self) -> Result<(), StorageError> {
        Ok(self.connection.execute_batch("CREATE TABLE IF NOT EXISTS inbox_films_seen_through(done INTEGER)")?)
    }

    /// These were saved as videos or GIFs, and are photos. Gives how many were changed.
    pub fn films_are_photos(&mut self, account: &str, ids: &[String]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        let mut changed = 0;
        for id in ids {
            changed += tx.execute("UPDATE inbox_message_state SET kind=?2 WHERE message_id=?1 AND kind IN (?3,?4) AND unsent=0",
                params![id, MessageKind::Image.code(), MessageKind::Video.code(), MessageKind::Gif.code()])?;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// `viewer`, in the chat its notice came under, opened our view-once message `id`. It reads as
    /// viewed from then on. False for anything else, and where it already does.
    pub fn view_once_played(&mut self, account: &str, chat: &str, viewer: &str, id: &str)
        -> Result<bool, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(chat)?;
        valid_id(viewer)?;
        valid_id(id)?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? || super::threads_schema(&tx)?.is_none() { return Ok(false); }
        // Ours is filed under the thread; the notice may name the other person's account instead.
        let changed = tx.execute(
            "UPDATE inbox_message_state SET kind=CASE WHEN kind IN (?5,?7) THEN ?9 ELSE ?10 END
             WHERE message_id=?1 AND unsent=0 AND kind IN (?5,?6,?7,?8) AND EXISTS(
                 SELECT 1 FROM inbox_messages m WHERE m.id=?1 AND m.sender_id=?2 AND (m.thread_id IN (?3,?4)
                     OR EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=m.thread_id AND p.contact_id=?4)))",
            params![id, account, chat, viewer, MessageKind::OncePhoto.code(), MessageKind::OnceVideo.code(),
                MessageKind::ReplayPhoto.code(), MessageKind::ReplayVideo.code(), MessageKind::ViewedPhoto.code(),
                MessageKind::ViewedVideo.code()],
        )?;
        tx.commit()?;
        Ok(changed > 0)
    }

    /// The detail of one stored or not-yet-stored message; the default for an untouched one.
    pub fn message_detail(&self, id: &str) -> Result<MessageDetail, StorageError> {
        valid_id(id)?;
        let tx = self.connection.unchecked_transaction()?;
        let found = details_for(&tx, &self.account, &[id.to_owned()])?.remove(id).unwrap_or_default();
        tx.commit()?;
        Ok(found)
    }

    /// Details for the given message IDs (at most 100), for the rows on a history page. A message
    /// with nothing to show is absent, and a store without the tables returns none.
    pub(super) fn message_details_in_transaction(
        tx: &Transaction<'_>,
        account: &str,
        ids: &[String],
    ) -> Result<HashMap<String, MessageDetail>, StorageError> {
        if ids.len() > MAX_DETAIL_LOOKUPS {
            return Err(error("input_invalid", "Too many inbox detail lookups"));
        }
        for id in ids {
            valid_id(id)?;
        }
        read_progress(tx, account)?;
        details_for(tx, account, ids)
    }
}

fn details_for(connection: &Connection, account: &str, ids: &[String]) -> Result<HashMap<String, MessageDetail>, StorageError> {
    let mut found = HashMap::new();
    if ids.is_empty() || !available(connection)? {
        return Ok(found);
    }
    let mut state = connection.prepare("SELECT kind,edited_at_ms IS NOT NULL,unsent FROM inbox_message_state WHERE message_id=?1")?;
    let mut mine = connection.prepare(
        "SELECT emoji FROM inbox_reactions WHERE message_id=?1 AND sender_id=?2 AND emoji<>''")?;
    let mut tally = connection.prepare(
        "SELECT emoji,count(*) AS n,min(timestamp_ms) AS first FROM inbox_reactions
         WHERE message_id=?1 AND emoji<>'' GROUP BY emoji ORDER BY n DESC,first ASC,emoji ASC LIMIT ?2",
    )?;
    for id in ids {
        let mut detail = MessageDetail::default();
        let row: Option<(i64, bool, bool)> = state
            .query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? != 0)))
            .optional()?;
        if let Some((code, edited, unsent)) = row {
            // An unknown code is a damaged row: show the text, never guess a kind.
            detail.kind = MessageKind::from_code(code).unwrap_or_default();
            detail.edited = edited;
            detail.unsent = unsent;
        }
        if !detail.unsent {
            let mut rows = tally.query(params![id, MAX_SHOWN_REACTIONS as i64])?;
            while let Some(row) = rows.next()? {
                let count: i64 = row.get(1)?;
                detail.reactions.push(ReactionCount { emoji: row.get(0)?, count: u32::try_from(count).unwrap_or(u32::MAX) });
            }
            if !detail.reactions.is_empty() {
                detail.my_reaction = mine.query_row([id,account], |r| r.get(0)).optional()?;
            }
        }
        if detail != MessageDetail::default() {
            found.insert(id.clone(), detail);
        }
    }
    // A single bounded lookup per page, including originals outside this page.
    if exact(connection, "inbox_replies", REPLIES_TABLE)? {
        let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
        let mut query = connection.prepare(&format!(
            "SELECT l.message_id, t.id, t.sender_id, substr(t.body,1,161), coalesce(s.kind,0), t.thread_id FROM inbox_replies l
              JOIN inbox_messages m ON m.id=l.message_id
              JOIN inbox_messages t ON t.id=l.target_id AND t.thread_id=m.thread_id
              LEFT JOIN inbox_message_state s ON s.message_id=t.id
              WHERE l.message_id IN ({placeholders}) AND coalesce(s.unsent,0)=0"))?;
        let mut rows = query.query(rusqlite::params_from_iter(ids))?;
        // One name lookup per person quoted on this page, however many replies quote them.
        let mut names: HashMap<(String, String), Option<String>> = HashMap::new();
        while let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let detail = found.entry(id).or_default();
            if detail.unsent { continue; }
            let message_id: String = row.get(1)?;
            let sender_id: String = row.get(2)?;
            valid_id(&message_id)?;
            valid_id(&sender_id)?;
            let kind = MessageKind::from_code(row.get(4)?).unwrap_or_default();
            let thread_id: String = row.get(5)?;
            let mut body = super::mentions::named(connection, account, &thread_id, &message_id, row.get(3)?)?;
            if body.is_empty() && kind == MessageKind::Text {
                body = super::cards::label_of(connection, &message_id)?.unwrap_or_default();
            }
            let shown = super::readable::line(connection, &message_id, kind)?;
            let excerpt = kind.reply_text(&body, shown);
            let sender_name = match names.entry((thread_id, sender_id.clone())) {
                std::collections::hash_map::Entry::Occupied(known) => known.get().clone(),
                std::collections::hash_map::Entry::Vacant(unknown) => {
                    let (thread_id, sender_id) = unknown.key();
                    let name = super::InboxStore::short_name_in_thread(connection, thread_id, sender_id)?;
                    unknown.insert(name).clone()
                }
            };
            detail.reply = Some(super::ReplyTarget {message_id,sender_id,excerpt,sender_name});
        }
    }
    super::extras::fill(connection, ids, &mut found)?;
    super::cards::fill(connection, ids, &mut found)?;
    super::hot_emoji::fill(connection, ids, &mut found)?;
    super::readable::fill(connection, ids, &mut found)?;
    super::sealed_votes::fill(connection, account, &mut found)?;
    super::receipts::fill(connection, account, ids, &mut found)?;
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str, at: u64) -> InboxMessage {
        InboxMessage { id: id.into(), thread_id: "7".into(), sender_id: "2".into(), body: String::new(), timestamp_ms: at }
    }

    #[test]
    fn every_code_round_trips_and_an_unknown_one_stays_unknown() {
        let kinds = [MessageKind::Text, MessageKind::Image, MessageKind::Video, MessageKind::Voice, MessageKind::Audio,
            MessageKind::Document, MessageKind::Sticker, MessageKind::Other, MessageKind::ViewOnce, MessageKind::Location,
            MessageKind::LiveLocation, MessageKind::Contact, MessageKind::Poll, MessageKind::Invite, MessageKind::Camera,
            MessageKind::Gif, MessageKind::Bumped, MessageKind::OncePhoto, MessageKind::OnceVideo, MessageKind::ReplayPhoto,
            MessageKind::ReplayVideo, MessageKind::ViewedPhoto, MessageKind::ViewedVideo];
        for kind in kinds {
            assert_eq!(MessageKind::from_code(kind.code()), Some(kind));
            // A line is for the kinds from past the event line's code to the camera's, a bump and view once.
            assert_eq!(kind.unshown_line().is_some(), (9..16).contains(&kind.code()) || kind.code() >= 17, "{kind:?}");
            if let Some(line) = kind.unshown_line() {
                assert_eq!(kind.reply_text("", None), line);
            }
            if let Some(line) = kind.unshown_line().filter(|_| kind.code() < 16) {
                assert!(line.ends_with("Open Messenger to see it.") || line.ends_with("Open Messenger to see them."));
            }
        }
        for code in [-1, 8, 24, 31] {
            assert_eq!(MessageKind::from_code(code), None);
        }
    }

    #[test]
    fn a_narrow_state_table_is_read_as_it_is_and_widened_by_the_next_writer_with_its_rows() {
        let dir = std::env::temp_dir().join(format!("messenger-inbox-widen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let _ = std::fs::remove_file(&path);
        {
            let mut store = InboxStore::open(&path, "100").unwrap();
            // The table an earlier version made, with a sticker row and its index.
            store.connection.execute_batch(&format!("DROP TABLE inbox_message_state; {NARROW_STATE_TABLE};
                CREATE INDEX inbox_live_stickers ON inbox_message_state(message_id) WHERE kind=6 AND unsent=0")).unwrap();
            store.insert_attachment("100", &message("sticker", 1), MessageKind::Sticker).unwrap();
            store.apply_unsend("100", "sticker", "2").unwrap();
            store.insert_attachment("100", &message("photo", 2), MessageKind::Image).unwrap();
        }
        let old = InboxStore::open_read_only(&path, "100").unwrap();
        assert_eq!(old.message_detail("photo").unwrap().kind, MessageKind::Image);
        assert!(old.message_detail("sticker").unwrap().unsent);
        drop(old);

        let mut store = InboxStore::open(&path, "100").unwrap();
        assert_eq!(schema_of(&store.connection, "inbox_message_state").unwrap().as_deref(), Some(STATE_TABLE));
        assert!(schema_of(&store.connection, "inbox_message_state_narrow").unwrap().is_none());
        let indexed: i64 = store.connection.query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='inbox_live_stickers' AND tbl_name='inbox_message_state'",
            [], |r| r.get(0)).unwrap();
        assert_eq!(indexed, 1);
        assert_eq!(store.message_detail("photo").unwrap().kind, MessageKind::Image);
        assert!(store.message_detail("sticker").unwrap().unsent);
        store.insert_attachment("100", &message("place", 3), MessageKind::Location).unwrap();
        assert_eq!(store.message_detail("place").unwrap().kind, MessageKind::Location);
        // A code this build does not know shows the text, as before.
        store.connection.execute("UPDATE inbox_message_state SET kind=30 WHERE message_id='place'", []).unwrap();
        assert_eq!(store.message_detail("place").unwrap().kind, MessageKind::Text);
        drop(store);
        InboxStore::open(&path, "100").unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_film_that_is_a_photo_is_saved_as_one() {
        let dir = std::env::temp_dir().join(format!("messenger-inbox-films-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, "100").unwrap();
        for (at, (id, kind)) in [("gif", MessageKind::Gif), ("video", MessageKind::Video), ("voice", MessageKind::Voice)].into_iter().enumerate() {
            store.insert_attachment("100", &message(id, at as u64 + 1), kind).unwrap();
        }
        assert!(store.sealed_films("100").unwrap().is_empty(), "an ordinary chat's are what the server says");
        let chat = super::super::ThreadMeta { thread_id: "7".into(), name: None, kind: 15, encrypted: true, last_activity_ms: 1, unread_count: None, has_messages: true };
        store.upsert_threads("100", &[chat]).unwrap();
        let mut films = store.sealed_films("100").unwrap();
        films.sort();
        assert_eq!(films, ["gif", "video"]);
        assert_eq!(store.films_are_photos("100", &["gif".into(), "voice".into(), "none".into()]).unwrap(), 1);
        assert_eq!(["gif", "video", "voice"].map(|id| store.message_detail(id).unwrap().kind), [MessageKind::Image, MessageKind::Video, MessageKind::Voice]);
        store.films_seen_through().unwrap();
        drop(store);
        let store = InboxStore::open(&path, "100").unwrap();
        assert!(store.sealed_films("100").unwrap().is_empty());
        assert!(store.sealed_films("101").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_view_once_is_spent_only_when_its_keys_are_dropped_and_a_replay_takes_two() {
        let dir = std::env::temp_dir().join(format!("messenger-inbox-once-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, "100").unwrap();
        store.insert_attachment("100", &message("once", 1), MessageKind::OncePhoto).unwrap();
        store.insert_attachment("100", &message("twice", 2), MessageKind::ReplayVideo).unwrap();
        let row = |store: &InboxStore, id: &str| -> (i64, String) {
            store.connection.query_row("SELECT s.kind,m.body FROM inbox_messages m JOIN inbox_message_state s ON
                s.message_id=m.id WHERE m.id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap()
        };

        assert_eq!(store.view_once("100", "7", "once").unwrap(), Some(MessageKind::OncePhoto));
        assert_eq!(store.view_once("100", "8", "once").unwrap(), None);
        // Keys that cannot be dropped leave it unused.
        assert!(!store.spend_view_once("100", "7", "once", || false).unwrap());
        assert_eq!(row(&store, "once").0, MessageKind::OncePhoto.code());
        let mut erased = 0;
        assert!(store.spend_view_once("100", "7", "once", || { erased += 1; true }).unwrap());
        assert!(!store.spend_view_once("100", "7", "once", || { erased += 1; true }).unwrap());
        assert_eq!((erased, row(&store, "once")), (1, (MessageKind::ViewedPhoto.code(), String::new())));
        assert_eq!(store.view_once("100", "7", "once").unwrap(), None);

        // The first of two openings keeps the keys.
        assert!(store.spend_view_once("100", "7", "twice", || panic!("one opening is left")).unwrap());
        assert_eq!(row(&store, "twice").0, MessageKind::OnceVideo.code());
        assert!(store.spend_view_once("100", "7", "twice", || true).unwrap());
        assert_eq!(row(&store, "twice").0, MessageKind::ViewedVideo.code());
        assert!(!store.spend_view_once("100", "7", "twice", || true).unwrap());

        // Ours is not ours to open, and only a chat that holds it may say it was viewed.
        let ours = InboxMessage { sender_id: "100".into(), ..message("mine", 3) };
        store.insert_attachment("100", &ours, MessageKind::OncePhoto).unwrap();
        assert_eq!(store.view_once("100", "7", "mine").unwrap(), None);
        assert!(!store.view_once_played("100", "9", "9", "mine").unwrap());
        assert!(!store.view_once_played("100", "7", "100", "once").unwrap());
        assert!(store.view_once_played("100", "7", "2", "mine").unwrap());
        assert_eq!(row(&store, "mine").0, MessageKind::ViewedPhoto.code());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
