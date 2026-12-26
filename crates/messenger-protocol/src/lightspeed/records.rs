//! Typed records for the stored-procedure calls the first client slice uses.
//!
//! Each mapping reads arguments by position. A known procedure with fewer
//! arguments than its highest position read, a value of the wrong type, or
//! an absent identity field is a [`RecordError`]. Extra trailing arguments
//! are ignored, because the server appends columns over time. A field
//! marked "tail" below may be past the end; it then reads as absent. An
//! absent flag reads as `false`. Every other procedure becomes
//! [`Record::Unhandled`] with its arguments intact.
//!
//! | Procedure | Record | Positions read |
//! | --- | --- | --- |
//! | `deleteThenInsertThread` | [`Thread`] | 0 activity, 1 read watermark, 2 snippet, 3 name, 4 picture, 7 key, 9 type, 10 folder, 89 unread count (tail) |
//! | `updateOrInsertThread` | [`Thread`] | as above, without an unread count |
//!
//! `Thread::outgoing_bubble_color` is a tail field read at 33 for `deleteThenInsertThread` and at 37 for
//! `updateOrInsertThread`. `Thread::theme_id` follows one column later, at 34 and 38. The positions and the field names come from the public mautrix/meta table
//! definitions, a protocol reference only (this code is independent). They are not confirmed by a capture
//! from this project, so the value is display-only and a wrong or missing one reads as absent.
//! | `verifyThreadExists` | [`ThreadIdentity`] | 0 key, 1 type, 2 folder, 3 parent key, 5 sync group |
//! | `updateThreadSnippet` | [`ThreadSnippet`] | 0 key, 1 snippet, 2 admin flag, 3 sender |
//! | `syncUpdateThreadName` | [`ThreadUpdate`] | 0 name, 1 key |
//! | `setThreadImageURL` | [`ThreadUpdate`] | 0 key, 1 URL, 2 fallback |
//! | `updateThreadCustomEmoji` | [`ThreadUpdate`] | 0 key, 1 emoji |
//! | `updateThreadTheme` | [`ThreadUpdate`] | 0 key, 1 theme, 2 color of our bubbles |
//! | `updateThreadParticipantNickname` | [`ThreadUpdate`] | 0 key, 1 contact, 2 nickname |
//! | `updateOrInsertEditMessageHistory` | [`EarlierVersion`] | 0 message ID, 1 key, 2 time, 3 text |
//! | `deleteThread` | `ThreadDeleted` | 0 key |
//! | `moveThreadToE2EECutoverFolder` | `ThreadMovedToEncrypted` | 0 key |
//! | `moveThreadToArchivedFolder` | `ThreadArchived` | 0 key |
//! | `moveThreadToInboxAndUpdateParent` | `ThreadMovedToInbox` | 0 key, 1 parent key |
//! | `upsertMessage`, `insertMessage` | [`Message`] | 0 text, 3 thread, 5 timestamp, 8 message ID, 9 otid, 10 sender, 11 sticker, 12 admin flag, 17 unsent flag, 23 reply source ID, 56 held-emoji size on `upsertMessage` only |
//! | `deleteThenInsertMessage` | [`UnsentMessage`] when 17 is set, else [`Message`] | as above, plus 18 unsent time, 55 held-emoji size |
//! | `editMessage` | [`MessageEdit`] | 0 message ID, 2 replacement, 3 edit count |
//! | `deleteMessage` | [`DeletedMessage`] | 0 thread, 1 message ID |
//! | `setPinnedMessage` | [`PinnedMessage`] | 0 thread, 1 message ID, 2 pinned time; 3 (authority) is not read |
//! | `clearPinnedMessages` | `PinsCleared` | 0 thread |
//! | `setOrUnsetPinnedMessage` | [`SealedPin`] | encrypted chats: 0 offline threading ID, 1 time, 2 state (1 or 2 pinned), 3 thread |
//! | `insertAttachment` | [`AttachmentRef`] | 32 thread, 37 message ID |
//! | `insertBlobAttachment` | [`AttachmentRef`] | 27 thread, 32 message ID |
//! | `insertStickerAttachment` | [`AttachmentRef`] | 14 thread, 18 message ID |
//! | `insertXmaAttachment` | [`AttachmentRef`] | 25 thread, 30 message ID; card tail: 8, 9, 54, 104, 114 pictures, 11 MIME, 57 action URL, 58 title, 59 subtitle, 63 description, 102, 103 header texts |
//! | `insertAttachmentCta` | [`AttachmentCta`] | 1 attachment ID, 3 thread, 5 message ID, 7 type, 9 action URL, 10 native URL (tail) |
//! | `replaceOptimsiticMessage` | [`SendConfirmation`] | 0 otid, 1 message ID |
//! | `markOptimisticMessageFailed` | [`SendFailure`] | 0 otid, 1 message |
//! | `verifyContactRowExists` | [`Contact`] | 0 ID, 2 picture, 3 name |
//! | `deleteThenInsertContact` | [`Contact`] | 0 ID, 2 picture, 5 large picture, 9 name, 43 username (tail) |
//! | `upsertTheme` | [`ThemeRow`] | 0 theme ID, 2 fallback color, 3 reverse radial, 8 background address; a row without an ID stays unhandled |
//! | `addParticipantIdToGroupThread` | [`ThreadParticipant`] | 0 thread, 1 contact, 2 read watermark (tail), 4 delivered watermark (tail), 5 nickname (tail), 6 admin flag (tail) |
//! | `removeParticipantFromThread` | `ParticipantRemoved` | 0 thread, 1 contact |
//! | `removeAllParticipantsForThread` | `ParticipantsCleared` | 0 thread |
//! | `upsertReaction` | [`ReactionUpdate`] | 0 thread, 1 time, 2 message, 3 actor, 4 emoji |
//! | `deleteReaction` | [`ReactionUpdate`] | 0 thread, 1 message, 2 actor |
//! | `replaceOptimisticReaction` | [`ReactionUpdate`] | 0 thread, 1 actor, 2 message |
//! | `updateTypingIndicator` | [`TypingIndicator`] | 0 thread, 1 sender, 2 typing |
//! | `updateReadReceipt` | [`ReadReceipt`] | 0 watermark, 1 thread, 2 contact, 3 action time (tail) |
//! | `updateDeliveryReceipt` | [`DeliveryReceipt`] | 0 watermark, 1 thread, 2 contact |
//! | `markThreadRead` | [`ThreadRead`] | 0 watermark, 1 thread |
//! | `markThreadReadV2` | [`ThreadRead`] | 0 thread, 1 watermark |
//! | `updateThreadMuteSetting` | `ThreadMute` | 0 thread, 1 mute expiry (ms; negative until turned off) |
//! | polls, see [`super::polls`] | [`PollRow`] | a row that does not check out stays unhandled |
//! | `resetUserBlockStatus` | `UserBlockStatus` | 0 contact, 1 block action, 2 success, 3 status (optional), 4 unblocked since (ms) |
//! | `executeFirstBlockForSyncTransaction` | [`SyncTransactionStart`] | 0 database, 1 epoch, 2 current cursor, 3 next cursor, 4 status, 5 send params, 6 min sync time, 7 can ignore time, 8 channel |
//! | `executeFirstBlockForSyncTransactionV4` | [`SyncTransactionStart`] | as above with 4 sequence ID, and 5 to 9 shifted by one |
//! | `executeFinallyBlockForSyncTransaction` | [`SyncTransactionEnd`] | 0 flush flag, 1 database, 2 epoch |
//! | `handleSyncFailure` | [`SyncFailure`] | 0 database, 1 message |
//! | `upsertSyncGroupThreadsRange` | [`ThreadsRange`] | 0 sync group, 1 parent key, 2 min activity, 3 more before, 4 loading before, 5 min thread key |
//! | `upsertInboxThreadsRange` | [`ThreadsRange`] | 0 sync group, 1 min activity, 2 more before, 3 loading before, 4 min thread key |
//! | `threadsRangesQuery` | [`ThreadsRangeQuery`] | 0 parent key, 2 is-after, then 4 and 5 if after, else 3 and 6, 7 extra pages |
//! | `insertNewMessageRange` | [`MessageRange`] | 0 thread, 3 min ID, 4 max ID, 5 min time, 6 max time, 7 more before, 8 more after |
//! | `updateExistingMessageRange` | [`MessageRangeLimit`] | 0 thread, 1 time, 2 and 3 flags |
//! | `upsertAttachmentRange` | [`AttachmentRange`] | 0 thread, 1 media group, 2 min time, 3 more before |
//! | `upsertSequenceId` | `SequenceId` | 0 last applied sequence |
//! | `taskExists`, `removeTask` | [`TaskSignal`] | 0 task ID |
//! | `mailboxTaskCompletionApiOnTaskCompletion` | [`TaskSignal`] | 0 task ID, 1 success |
//! | `handleFailedTask` | [`TaskFailure`] | 0 task ID, 1 otid, 2 message |
//! | `issueNewError` | [`TaskError`] | 0 task ID, 1 code, 2 title, 3 message |
//!
//! The two pinned message procedures come from one public source and are unverified on a live
//! account. A call whose columns do not check out stays [`Record::Unhandled`].
//!
//! `Thread::needs_approval` is read at 5 of both thread rows and `Thread::disappearing` at 25 of
//! `deleteThenInsertThread` alone, where the column's place is stated. Both are unverified live.
//!
//! `Thread::mute_expire_time_ms` is a tail field read at 14 of both thread rows. It and the mute
//! procedure's positions come from the same public definitions and are unverified on a live account.
//! A `updateThreadMuteSetting` call whose columns do not check out stays [`Record::Unhandled`], and a
//! non-integer mute column reads as absent, so neither can stop a sync.

use super::decode::{LightSpeedResponse, ProcedureCall};
use super::emoji_only;
use crate::mention::{self, Mention};
use super::polls::{self, PollRow};
use super::value::{ByteLen, Value, ValueKind};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// Procedure names with typed records, spelled exactly as the server
/// spells them.
pub mod procedure {
    pub const DELETE_THEN_INSERT_THREAD: &str = "deleteThenInsertThread";
    pub const UPDATE_OR_INSERT_THREAD: &str = "updateOrInsertThread";
    pub const VERIFY_THREAD_EXISTS: &str = "verifyThreadExists";
    pub const UPDATE_THREAD_SNIPPET: &str = "updateThreadSnippet";
    pub const SYNC_UPDATE_THREAD_NAME: &str = "syncUpdateThreadName";
    pub const SET_THREAD_IMAGE_URL: &str = "setThreadImageURL";
    pub const DELETE_THREAD: &str = "deleteThread";
    pub const MOVE_THREAD_TO_E2EE_CUTOVER_FOLDER: &str = "moveThreadToE2EECutoverFolder";
    pub const MOVE_THREAD_TO_ARCHIVED_FOLDER: &str = "moveThreadToArchivedFolder";
    pub const MOVE_THREAD_TO_INBOX: &str = "moveThreadToInboxAndUpdateParent";
    pub const UPSERT_MESSAGE: &str = "upsertMessage";
    pub const INSERT_MESSAGE: &str = "insertMessage";
    pub const DELETE_THEN_INSERT_MESSAGE: &str = "deleteThenInsertMessage";
    pub const EDIT_MESSAGE: &str = "editMessage";
    pub const DELETE_MESSAGE: &str = "deleteMessage";
    pub const SET_PINNED_MESSAGE: &str = "setPinnedMessage";
    pub const CLEAR_PINNED_MESSAGES: &str = "clearPinnedMessages";
    /// The same for an encrypted chat: web module `LSSetOrUnsetPinnedMessage`.
    pub const SET_OR_UNSET_PINNED_MESSAGE: &str = "setOrUnsetPinnedMessage";
    pub const INSERT_ATTACHMENT: &str = "insertAttachment";
    pub const INSERT_BLOB_ATTACHMENT: &str = "insertBlobAttachment";
    pub const INSERT_STICKER_ATTACHMENT: &str = "insertStickerAttachment";
    pub const INSERT_XMA_ATTACHMENT: &str = "insertXmaAttachment";
    pub const INSERT_ATTACHMENT_CTA: &str = "insertAttachmentCta";
    /// The server's own spelling, letters transposed.
    pub const REPLACE_OPTIMISTIC_MESSAGE: &str = "replaceOptimsiticMessage";
    pub const MARK_OPTIMISTIC_MESSAGE_FAILED: &str = "markOptimisticMessageFailed";
    pub const VERIFY_CONTACT_ROW_EXISTS: &str = "verifyContactRowExists";
    pub const DELETE_THEN_INSERT_CONTACT: &str = "deleteThenInsertContact";
    pub const ADD_PARTICIPANT: &str = "addParticipantIdToGroupThread";
    pub const REMOVE_PARTICIPANT: &str = "removeParticipantFromThread";
    pub const REMOVE_ALL_PARTICIPANTS: &str = "removeAllParticipantsForThread";
    pub const UPSERT_REACTION: &str = "upsertReaction";
    pub const DELETE_REACTION: &str = "deleteReaction";
    pub const REPLACE_REACTION: &str = "replaceOptimisticReaction";
    pub const UPDATE_TYPING: &str = "updateTypingIndicator";
    pub const UPDATE_READ_RECEIPT: &str = "updateReadReceipt";
    pub const UPDATE_DELIVERY_RECEIPT: &str = "updateDeliveryReceipt";
    pub const MARK_THREAD_READ: &str = "markThreadRead";
    pub const MARK_THREAD_READ_V2: &str = "markThreadReadV2";
    pub const UPDATE_THREAD_MUTE: &str = "updateThreadMuteSetting";
    pub const RESET_USER_BLOCK_STATUS: &str = "resetUserBlockStatus";
    pub const UPDATE_THREAD_EMOJI: &str = "updateThreadCustomEmoji";
    pub const UPDATE_THREAD_THEME: &str = "updateThreadTheme";
    pub const UPDATE_NICKNAME: &str = "updateThreadParticipantNickname";
    pub const EDIT_HISTORY: &str = "updateOrInsertEditMessageHistory";
    pub const UPSERT_THEME: &str = "upsertTheme";
    pub const UPSERT_GRADIENT_COLOR: &str = "upsertGradientColor";
    pub const EXECUTE_FIRST_BLOCK: &str = "executeFirstBlockForSyncTransaction";
    pub const EXECUTE_FIRST_BLOCK_V4: &str = "executeFirstBlockForSyncTransactionV4";
    pub const EXECUTE_FINALLY_BLOCK: &str = "executeFinallyBlockForSyncTransaction";
    pub const HANDLE_SYNC_FAILURE: &str = "handleSyncFailure";
    pub const UPSERT_SYNC_GROUP_THREADS_RANGE: &str = "upsertSyncGroupThreadsRange";
    pub const UPSERT_INBOX_THREADS_RANGE: &str = "upsertInboxThreadsRange";
    pub const THREADS_RANGES_QUERY: &str = "threadsRangesQuery";
    pub const INSERT_NEW_MESSAGE_RANGE: &str = "insertNewMessageRange";
    pub const UPDATE_EXISTING_MESSAGE_RANGE: &str = "updateExistingMessageRange";
    pub const UPSERT_ATTACHMENT_RANGE: &str = "upsertAttachmentRange";
    pub const UPSERT_SEQUENCE_ID: &str = "upsertSequenceId";
    pub const TASK_EXISTS: &str = "taskExists";
    pub const REMOVE_TASK: &str = "removeTask";
    pub const TASK_COMPLETION: &str = "mailboxTaskCompletionApiOnTaskCompletion";
    pub const HANDLE_FAILED_TASK: &str = "handleFailedTask";
    pub const ISSUE_NEW_ERROR: &str = "issueNewError";

    /// Every name above whose mapping is strict. `updateThreadMuteSetting`, `resetUserBlockStatus`,
    /// `upsertTheme`, `insertAttachmentCta`, `updateThreadCustomEmoji`, `updateThreadTheme`,
    /// `updateThreadParticipantNickname` and `updateOrInsertEditMessageHistory` are left out: an
    /// unexpected shape of one stays unhandled.
    pub const TYPED: &[&str] = &[
        DELETE_THEN_INSERT_THREAD,
        UPDATE_OR_INSERT_THREAD,
        VERIFY_THREAD_EXISTS,
        UPDATE_THREAD_SNIPPET,
        SYNC_UPDATE_THREAD_NAME,
        SET_THREAD_IMAGE_URL,
        DELETE_THREAD,
        MOVE_THREAD_TO_E2EE_CUTOVER_FOLDER,
        MOVE_THREAD_TO_ARCHIVED_FOLDER,
        MOVE_THREAD_TO_INBOX,
        UPSERT_MESSAGE,
        INSERT_MESSAGE,
        DELETE_THEN_INSERT_MESSAGE,
        EDIT_MESSAGE,
        DELETE_MESSAGE,
        INSERT_ATTACHMENT,
        INSERT_BLOB_ATTACHMENT,
        INSERT_STICKER_ATTACHMENT,
        INSERT_XMA_ATTACHMENT,
        REPLACE_OPTIMISTIC_MESSAGE,
        MARK_OPTIMISTIC_MESSAGE_FAILED,
        VERIFY_CONTACT_ROW_EXISTS,
        DELETE_THEN_INSERT_CONTACT,
        ADD_PARTICIPANT,
        REMOVE_PARTICIPANT,
        REMOVE_ALL_PARTICIPANTS,
        UPSERT_REACTION,
        DELETE_REACTION,
        REPLACE_REACTION,
        UPDATE_TYPING,
        UPDATE_READ_RECEIPT,
        UPDATE_DELIVERY_RECEIPT,
        MARK_THREAD_READ,
        MARK_THREAD_READ_V2,
        EXECUTE_FIRST_BLOCK,
        EXECUTE_FIRST_BLOCK_V4,
        EXECUTE_FINALLY_BLOCK,
        HANDLE_SYNC_FAILURE,
        UPSERT_SYNC_GROUP_THREADS_RANGE,
        UPSERT_INBOX_THREADS_RANGE,
        THREADS_RANGES_QUERY,
        INSERT_NEW_MESSAGE_RANGE,
        UPDATE_EXISTING_MESSAGE_RANGE,
        UPSERT_ATTACHMENT_RANGE,
        UPSERT_SEQUENCE_ID,
        TASK_EXISTS,
        REMOVE_TASK,
        TASK_COMPLETION,
        HANDLE_FAILED_TASK,
        ISSUE_NEW_ERROR,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordError {
    /// The call has fewer arguments than the positions this mapping reads.
    TooFewArguments {
        procedure: &'static str,
        needed: usize,
        found: usize,
    },
    /// An argument has a different type from the one the protocol uses.
    WrongType {
        procedure: &'static str,
        index: usize,
        expected: ValueKind,
        found: ValueKind,
    },
    /// An identity argument is undefined, null or empty.
    MissingValue {
        procedure: &'static str,
        index: usize,
    },
}

impl fmt::Display for RecordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LightSpeed record rejected: {self:?}")
    }
}

impl std::error::Error for RecordError {}

/// A thread type number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ThreadType(pub i64);

/// Whether a thread's message text can travel over the gateway socket.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadEncryption {
    /// A known type without end-to-end encryption.
    NotEncrypted,
    /// End-to-end encrypted. The gateway carries metadata only.
    EndToEnd,
    /// Not a type this crate knows. Treat it as unsupported.
    Unrecognized,
}

impl ThreadType {
    pub const ONE_TO_ONE: Self = Self(1);
    pub const GROUP: Self = Self(2);
    /// Older "secret conversation" threads.
    pub const SECRET_ONE_TO_ONE: Self = Self(7);
    pub const SECRET_GROUP_DISAPPEARING: Self = Self(8);
    pub const SECRET_ONE_TO_ONE_DISAPPEARING: Self = Self(13);
    /// Default-encrypted chats carried over the WhatsApp-protocol socket.
    pub const ENCRYPTED_ONE_TO_ONE: Self = Self(15);
    pub const ENCRYPTED_GROUP: Self = Self(16);

    pub fn encryption(self) -> ThreadEncryption {
        match self.0 {
            7 | 8 | 13 | 15 | 16 => ThreadEncryption::EndToEnd,
            1..=6 | 10 | 11 | 14 | 17..=26 | 101 | 102 | 150..=155 | 200 | 201 => {
                ThreadEncryption::NotEncrypted
            }
            _ => ThreadEncryption::Unrecognized,
        }
    }

    pub fn is_end_to_end_encrypted(self) -> bool {
        self.encryption() == ThreadEncryption::EndToEnd
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadSource {
    DeleteThenInsert,
    UpdateOrInsert,
}

/// An inbox row. Text fields are chat content.
#[derive(Clone, PartialEq)]
pub struct Thread {
    pub source: ThreadSource,
    pub thread_key: i64,
    pub thread_type: Option<ThreadType>,
    pub name: Option<String>,
    pub picture_url: Option<String>,
    pub snippet: Option<String>,
    pub last_activity_ms: Option<i64>,
    pub last_read_watermark_ms: Option<i64>,
    pub folder: Option<String>,
    pub unread_count: Option<i64>,
    /// The color the chat's participants chose for outgoing bubbles, as the server sends it. Absent when
    /// the column is missing, null or not an integer.
    pub outgoing_bubble_color: Option<i64>,
    /// The ID of the theme the chat uses. Absent when the column is missing, null or not a
    /// positive integer.
    pub theme_id: Option<i64>,
    /// Missing or unrecognized, explicitly cleared, or supplied in a thread row.
    pub custom_emoji: Option<Option<String>>,
    /// Whether the account has the chat pinned. Always absent for now: see `chat_pins`.
    pub server_pinned: Option<bool>,
    /// The account-wide mute: negative until turned off, 0 not muted, else a Unix time in ms.
    /// Absent when the column is missing, null or not an integer.
    pub mute_expire_time_ms: Option<i64>,
    /// Whether an admin must approve new members. Absent unless the column is a boolean.
    pub needs_approval: Option<bool>,
    /// Whether a disappearing timer is set. Only `deleteThenInsertThread` says; the time's unit
    /// is unknown, so this is never a reason to delete anything. Absent when not said.
    pub disappearing: Option<bool>,
}

impl Thread {
    /// Unread when the last activity is newer than the read watermark.
    /// Falls back to the unread count when a timestamp is absent.
    pub fn unread(&self) -> Option<bool> {
        match (self.last_activity_ms, self.last_read_watermark_ms) {
            (Some(activity), Some(watermark)) => Some(activity > watermark),
            _ => self.unread_count.map(|count| count > 0),
        }
    }

    /// [`ThreadEncryption::Unrecognized`] when the type is absent.
    pub fn encryption(&self) -> ThreadEncryption {
        self.thread_type
            .map_or(ThreadEncryption::Unrecognized, ThreadType::encryption)
    }
}

/// `verifyThreadExists`: the server names a thread and its type.
#[derive(Clone, PartialEq)]
pub struct ThreadIdentity {
    pub thread_key: i64,
    pub thread_type: Option<ThreadType>,
    pub folder: Option<String>,
    pub parent_thread_key: Option<i64>,
    pub sync_group: Option<i64>,
}

#[derive(Clone, PartialEq)]
pub struct ThreadSnippet {
    pub thread_key: i64,
    pub snippet: Option<String>,
    pub is_admin_snippet: bool,
    pub sender_id: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageSource {
    Upsert,
    Insert,
    DeleteThenInsert,
}

/// A message row. Only plain text is carried; attachments are a flag.
#[derive(Clone, PartialEq)]
pub struct Message {
    pub source: MessageSource,
    pub thread_key: i64,
    pub message_id: String,
    /// The client's offline threading ID, which ties a send to its echo.
    pub offline_threading_id: Option<String>,
    pub sender_id: Option<i64>,
    pub timestamp_ms: Option<i64>,
    pub text: Option<String>,
    pub sticker_id: Option<i64>,
    pub is_admin_message: bool,
    pub is_unsent: bool,
    pub edit_count: Option<i64>,
    pub reply_to_message_id: Option<String>,
    /// What the server says of the message this one answers, for when that is not saved here.
    pub quote: Option<ReplyQuote>,
    /// Sent on from another chat: `upsertMessage` position 43 or `deleteThenInsertMessage` 42.
    pub forwarded: bool,
    /// "@Name" spans of `text`, unchecked against it.
    pub mentions: Vec<Mention>,
    /// 1 to 3 when the sender held the quick reaction to send it larger: `upsertMessage` position
    /// 56 or `deleteThenInsertMessage` 55. Kept only for a text of one to three emoji and nothing
    /// else; `insertMessage` is not read, as its position is not established.
    pub hot_emoji_size: Option<u8>,
    /// Set by a sticker on the row, or by an attachment record for this
    /// thread and message ID in the same response (see [`records`]).
    pub has_attachments: bool,
}

impl Message {
    pub fn is_reply(&self) -> bool {
        self.reply_to_message_id
            .as_deref()
            .is_some_and(|id| !id.is_empty())
    }
}

/// The answered message as a reply's own row describes it: positions 24 to 35 of `upsertMessage`
/// and `deleteThenInsertMessage`, as the web client's own `LSDeleteThenInsertMessage` names them.
#[derive(Clone, PartialEq, Eq)]
pub struct ReplyQuote {
    /// The answered thing is a message of the chat, not a story or a note.
    pub of_message: bool,
    pub sender_id: Option<i64>,
    /// Its text. Empty for a picture and the like.
    pub text: String,
    /// The server's own line, such as "You replied to a story".
    pub line: String,
    /// The type of the picture or video it shows, such as `image/jpeg`.
    pub mime: String,
}

impl fmt::Debug for ReplyQuote {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReplyQuote").field("of_message", &self.of_message).finish_non_exhaustive()
    }
}

/// `updateOrInsertEditMessageHistory`: a text an edited message had before.
#[derive(Clone, PartialEq, Eq)]
pub struct EarlierVersion {
    pub message_id: String,
    pub thread_key: i64,
    /// When that text was written.
    pub timestamp_ms: i64,
    pub text: String,
}

impl fmt::Debug for EarlierVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EarlierVersion").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct MessageEdit {
    pub message_id:String,
    pub text:String,
    pub edit_count:i64,
}

impl fmt::Debug for MessageEdit {
    fn fmt(&self,f:&mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageEdit").field("text_bytes",&self.text.len()).finish_non_exhaustive()
    }
}

/// `deleteThenInsertMessage` with the unsent flag: the sender unsent it.
#[derive(Clone, PartialEq)]
pub struct UnsentMessage {
    pub thread_key: i64,
    pub message_id: String,
    pub unsent_at_ms: Option<i64>,
}

#[derive(Clone, PartialEq)]
pub struct DeletedMessage {
    pub thread_key: i64,
    pub message_id: String,
}

/// `setPinnedMessage`: a message everyone in the chat sees as pinned. The time's unit is not
/// verified, so it only orders the chat's pins.
#[derive(Clone, PartialEq)]
pub struct PinnedMessage {
    pub thread_key: i64,
    pub message_id: String,
    pub pinned_at: i64,
}

/// `setOrUnsetPinnedMessage`: a message of an encrypted chat was pinned or unpinned for everyone.
/// It is named by its offline threading ID, which is the encrypted message's own ID.
#[derive(Clone, PartialEq)]
pub struct SealedPin {
    pub thread_key: i64,
    pub message_id: String,
    pub pinned_at: i64,
    pub pinned: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AttachmentKind {
    Generic,
    Blob,
    Sticker,
    Xma,
}

/// A single remote attachment. The short-lived URL is sensitive and omitted from Debug.
#[derive(Clone, PartialEq)]
pub struct AttachmentRef {
    pub kind: AttachmentKind,
    /// Stable part identity, when present. Never use a signed download URL as an ID.
    pub attachment_id: Option<String>,
    pub preview_url: Option<String>,
    pub index: Option<u32>,
    pub filename: Option<String>,
    pub url: Option<String>,
    /// The page of the site that gives a new address once that one is over, as sent. See
    /// [`crate::web_session::file_address`].
    pub fallback: Option<String>,
    pub mime: Option<String>,
    pub thread_key: Option<i64>,
    pub message_id: String,
    /// The message's time, from the column before the message ID. `None` unless it looks like
    /// a time in milliseconds. Only the list of a chat's attachments reads it.
    pub timestamp_ms: Option<i64>,
    /// How long a video or sound plays. Position from public definitions.
    pub playable_ms: Option<u32>,
    /// What an `insertXmaAttachment` row says to show. `None` for every other attachment.
    pub card: Option<Box<XmaCard>>,
}

/// Longest card column read, in bytes.
const MAX_CARD_FIELD_BYTES: usize = 8_192;
/// Longest message ID a pinned message row may carry.
const MAX_PINNED_ID: usize = 512;
/// The longest offline threading ID read from an encrypted pin row.
const MAX_OFFLINE_ID: usize = 32;

/// The card columns of a shared link or post, as sent. See [`crate::link_card`] for what of it
/// may be shown or opened. The claimed source column is not read: the shown host comes from the
/// address itself.
#[derive(Clone, Default, PartialEq)]
pub struct XmaCard {
    pub title: Option<String>,
    pub header_title: Option<String>,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub header_subtitle: Option<String>,
    pub action_url: Option<String>,
    /// Still pictures, best first.
    pub pictures: Vec<String>,
}

impl fmt::Debug for XmaCard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("XmaCard").field("pictures", &self.pictures.len()).finish_non_exhaustive()
    }
}

/// `insertAttachmentCta`: one button of the attachment `attachment_id` of a message.
#[derive(Clone, PartialEq)]
pub struct AttachmentCta {
    pub thread_key: i64,
    pub message_id: String,
    pub attachment_id: Option<String>,
    /// The button's type, such as `xma_web_url`.
    pub kind: Option<String>,
    pub action_url: Option<String>,
    pub native_url: Option<String>,
}

impl fmt::Debug for AttachmentCta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttachmentCta").finish_non_exhaustive()
    }
}

/// The server accepted a send: the optimistic row becomes this message ID.
#[derive(Clone, PartialEq)]
pub struct SendConfirmation {
    pub offline_threading_id: String,
    pub message_id: String,
}

#[derive(Clone, PartialEq)]
pub struct SendFailure {
    pub offline_threading_id: String,
    pub message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContactSource {
    VerifyRowExists,
    DeleteThenInsert,
}

#[derive(Clone, PartialEq)]
pub struct Contact {
    pub source: ContactSource,
    pub contact_id: i64,
    pub name: Option<String>,
    /// The large rendition when the row has one.
    pub profile_picture_url: Option<String>,
    /// The person's username, from a full contact row. Absent when the row holds none, or it is
    /// not text. The position is taken from public definitions and is unverified.
    pub username: Option<String>,
    /// What the web client shows where a whole name is too long. Position from public definitions.
    pub first_name: Option<String>,
    /// Whether the account blocked this person, from the row's blocked-by-viewer column: 1 and 2
    /// yes, 0 no, and `None` for anything else, which says nothing. Messenger's own
    /// queries take these three values; how 1 and 2 differ is not known. **The
    /// column's position is one public source's and is unverified.**
    pub blocked: Option<bool>,
}

/// The blocked-by-viewer column, lenient: an absent or odd value never stops a sync.
fn blocked_flag(value: Option<i64>) -> Option<bool> {
    match value {
        Some(0) => Some(false),
        Some(1 | 2) => Some(true),
        _ => None,
    }
}

/// A contact belongs to a thread. Despite the name, 1:1 threads receive
/// these rows too.
#[derive(Clone, PartialEq)]
pub struct ThreadParticipant {
    pub thread_key: i64,
    pub contact_id: i64,
    /// Empty when this person has no nickname in the thread; `None` when the row did not say.
    pub nickname: Option<String>,
    pub is_admin: bool,
    /// This person has read up to this time.
    pub read_watermark_ms: Option<i64>,
    /// Messages up to this time have reached one of this person's devices.
    pub delivered_watermark_ms: Option<i64>,
}

/// A replacement acknowledges the optimistic update but has no new emoji.
#[derive(Clone, PartialEq)]
pub enum ReactionAction {
    Set { timestamp_ms: i64, emoji: String },
    Delete,
    Replaced,
}

#[derive(Clone, PartialEq)]
pub struct ReactionUpdate {
    pub thread_key: i64,
    pub message_id: String,
    pub actor_id: i64,
    pub action: ReactionAction,
}

impl fmt::Debug for ReactionUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ReactionUpdate").finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq)]
pub struct TypingIndicator {
    pub thread_key: i64,
    pub sender_id: i64,
    pub typing: bool,
}

impl fmt::Debug for TypingIndicator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TypingIndicator").field("typing", &self.typing).finish_non_exhaustive()
    }
}

/// Another participant read up to a point.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadReceipt {
    pub thread_key: i64,
    pub contact_id: i64,
    pub read_watermark_ms: Option<i64>,
    pub read_action_ms: Option<i64>,
}

/// Another participant's device received up to a point.
#[derive(Clone, Debug, PartialEq)]
pub struct DeliveryReceipt {
    pub thread_key: i64,
    pub contact_id: i64,
    pub delivered_watermark_ms: Option<i64>,
}

/// The viewer's own read watermark for a thread.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadRead {
    pub thread_key: i64,
    pub last_read_watermark_ms: Option<i64>,
}

/// Opens a sync transaction for one database and carries its cursors.
#[derive(Clone, PartialEq)]
pub struct SyncTransactionStart {
    pub database_id: i64,
    pub epoch_id: Option<i64>,
    pub current_cursor: Option<String>,
    pub next_cursor: Option<String>,
    /// Only in the V4 form.
    pub current_sequence_id: Option<i64>,
    pub sync_status: Option<i64>,
    pub send_sync_params: bool,
    pub min_time_to_sync_ms: Option<i64>,
    pub can_ignore_timestamp: bool,
    pub sync_channel: Option<i64>,
}

impl SyncTransactionStart {
    /// The status that asks the client to resynchronise the database.
    pub const STATUS_RESYNC: i64 = 3;

    pub fn is_resync(&self) -> bool {
        self.sync_status == Some(Self::STATUS_RESYNC)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SyncTransactionEnd {
    pub should_flush: bool,
    pub database_id: i64,
    pub epoch_id: Option<i64>,
}

#[derive(Clone, PartialEq)]
pub struct SyncFailure {
    pub database_id: i64,
    pub message: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeSource {
    SyncGroup,
    Inbox,
}

/// How far back the thread list for a sync group is loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadsRange {
    pub source: RangeSource,
    pub sync_group: i64,
    pub parent_thread_key: Option<i64>,
    pub min_last_activity_ms: Option<i64>,
    pub min_thread_key: Option<i64>,
    pub has_more_before: bool,
    pub is_loading_before: bool,
}

/// A thread-list page request echoed by the server.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadsRangeQuery {
    pub parent_thread_key: Option<i64>,
    pub is_after: bool,
    pub reference_thread_key: Option<i64>,
    pub reference_activity_ms: Option<i64>,
    pub additional_pages_to_fetch: Option<i64>,
}

/// The span of a thread's history that the response covers.
#[derive(Clone, PartialEq)]
pub struct MessageRange {
    pub thread_key: i64,
    pub min_message_id: Option<String>,
    pub max_message_id: Option<String>,
    pub min_timestamp_ms: Option<i64>,
    pub max_timestamp_ms: Option<i64>,
    pub has_more_before: bool,
    pub has_more_after: bool,
}

/// Nothing lies beyond the edge of a span the client already holds. It answers
/// a history request that found no more messages.
#[derive(Clone, Debug, PartialEq)]
pub struct MessageRangeLimit {
    pub thread_key: i64,
    pub timestamp_ms: i64,
    /// Two flags whose exact meaning is not known.
    pub flags: (bool, bool),
}

/// How far back a chat's media, files or links have been sent. It closes a page of them.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachmentRange {
    pub thread_key: i64,
    /// The number of a [`crate::gateway::media::MediaGroup`].
    pub group: i64,
    pub min_timestamp_ms: Option<i64>,
    pub has_more_before: bool,
}

#[derive(Clone, PartialEq)]
pub struct TaskFailure {
    pub task_id: i64,
    pub offline_threading_id: Option<String>,
    pub message: Option<String>,
}

#[derive(Clone, PartialEq)]
pub struct TaskError {
    pub task_id: i64,
    pub code: Option<i64>,
    pub title: Option<String>,
    pub message: Option<String>,
}

/// How the server reports a client task's outcome.
#[derive(Clone, Debug, PartialEq)]
pub enum TaskSignal {
    /// The server checks the task is still queued, usually before removing it.
    Exists {
        task_id: i64,
    },
    /// The task is done and leaves the queue.
    Removed {
        task_id: i64,
    },
    Completed {
        task_id: i64,
        success: bool,
    },
    Failed(TaskFailure),
    Error(TaskError),
}

/// Longest theme background address kept.
pub const MAX_THEME_URL_BYTES: usize = 4_096;

/// `upsertTheme`: one look of a chat theme, light or dark. The server sends these for themes made
/// for one chat, which are in no list and which the query for a single theme does not find. The
/// positions were checked with two themes in both looks. The gradient colors are rows of their own ([`GradientColor`]).
#[derive(Clone, PartialEq, Eq)]
pub struct ThemeRow {
    pub theme_id: i64,
    pub fallback_color: Option<i64>,
    pub reverse_radial: bool,
    pub label: String,
    pub background_url: Option<String>,
    /// The theme this is the dark look of, or `None` for the theme itself.
    pub normal_theme_id: Option<i64>,
    /// `app_color_mode` 2.
    pub dark: bool,
    /// ARGB, in the order of the theme list's `THEME_PARTS`; 0 for none.
    pub parts: [i32; 9],
}

/// `upsertGradientColor`: one color of a theme's gradients.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GradientColor {
    pub theme_id: i64,
    /// Orders the colors of a kind.
    pub index: i64,
    pub color: i32,
    /// 0 for our bubbles, 1 for received ones, 2 for the background.
    pub kind: i64,
}

/// A color as the server writes it: a signed or unsigned ARGB value.
fn argb(value: Option<i64>) -> Option<i32> {
    let value = value?;
    i32::try_from(value).ok().or_else(|| u32::try_from(value).ok().map(|raw| raw as i32))
}

impl fmt::Debug for ThemeRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThemeRow")
            .field("background", &self.background_url.is_some())
            .finish_non_exhaustive()
    }
}

/// `resetUserBlockStatus`: what became of a block or unblock of one contact.
#[derive(Clone, PartialEq, Eq)]
pub struct UserBlockStatus {
    pub contact_id: i64,
    /// 1 blocks, 0 unblocks.
    pub action: i64,
    /// Only a successful row says anything about who is blocked.
    pub success: bool,
    /// Meaning unverified, so nothing is decided from it.
    pub blocked_by_viewer_status: Option<i64>,
    pub unblocked_since_ms: Option<i64>,
}

impl fmt::Debug for UserBlockStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserBlockStatus")
            .field("action", &self.action)
            .field("success", &self.success)
            .finish_non_exhaustive()
    }
}

/// `updateThreadMuteSetting`: the account-wide mute changed.
#[derive(Clone, PartialEq, Eq)]
pub struct ThreadMute {
    pub thread_key: i64,
    /// Negative until turned off, 0 not muted, else a Unix time in ms.
    pub expire_time_ms: i64,
}

impl fmt::Debug for ThreadMute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadMute").finish_non_exhaustive()
    }
}

/// An explicit update differs from a sparse thread row. An empty value
/// clears that field. A missing or malformed column leaves it alone.
#[derive(Clone, PartialEq)]
pub enum ThreadUpdate {
    Name { thread_key: i64, name: Option<String> },
    Image { thread_key: i64, url: Option<String>, fallback: Option<String> },
    /// The chat's quick reaction, empty for the usual one.
    Emoji { thread_key: i64, emoji: String },
    /// The chat's theme and the color of our bubbles in it.
    Theme { thread_key: i64, theme_id: i64, color: Option<i64> },
    /// What one person is called in the chat, empty for no nickname.
    Nickname { thread_key: i64, contact_id: i64, name: String },
}

impl fmt::Debug for ThreadUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self {
            Self::Name { .. } => "ThreadName",
            Self::Image { .. } => "ThreadImage",
            Self::Emoji { .. } => "ThreadEmoji",
            Self::Theme { .. } => "ThreadTheme",
            Self::Nickname { .. } => "ThreadNickname",
        };
        f.debug_struct(kind).finish_non_exhaustive()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Record {
    Thread(Thread),
    Theme(ThemeRow),
    GradientColor(GradientColor),
    ThreadVerified(ThreadIdentity),
    ThreadSnippet(ThreadSnippet),
    ThreadUpdate(ThreadUpdate),
    ThreadDeleted {
        thread_key: i64,
    },
    /// The thread moved to end-to-end encryption.
    ThreadMovedToEncrypted {
        thread_key: i64,
    },
    /// The thread moved to the archived folder.
    ThreadArchived {
        thread_key: i64,
    },
    /// The thread returned to the inbox, for example when a request was accepted.
    ThreadMovedToInbox {
        thread_key: i64,
        parent_thread_key: Option<i64>,
    },
    Message(Message),
    MessageEdited(MessageEdit),
    EarlierVersion(EarlierVersion),
    MessageUnsent(UnsentMessage),
    MessageDeleted(DeletedMessage),
    MessagePinned(PinnedMessage),
    /// The chat's pinned messages are forgotten; the ones that stay are set again after it.
    PinsCleared {
        thread_key: i64,
    },
    /// One pin of an encrypted chat. `PinsCleared` says nothing about these.
    SealedPin(SealedPin),
    Attachment(AttachmentRef),
    /// A button of an attachment. It can hold the address a card opens.
    AttachmentCta(AttachmentCta),
    SendConfirmed(SendConfirmation),
    SendFailed(SendFailure),
    Contact(Contact),
    ParticipantAdded(ThreadParticipant),
    ParticipantRemoved {
        thread_key: i64,
        contact_id: i64,
    },
    /// Every participant of the thread is dropped; adds follow.
    ParticipantsCleared {
        thread_key: i64,
    },
    Reaction(ReactionUpdate),
    Typing(TypingIndicator),
    ReadReceipt(ReadReceipt),
    DeliveryReceipt(DeliveryReceipt),
    ThreadRead(ThreadRead),
    ThreadMute(ThreadMute),
    UserBlockStatus(UserBlockStatus),
    SyncStart(SyncTransactionStart),
    SyncEnd(SyncTransactionEnd),
    SyncFailed(SyncFailure),
    ThreadsRange(ThreadsRange),
    ThreadsRangeQuery(ThreadsRangeQuery),
    MessageRange(MessageRange),
    MessageRangeLimit(MessageRangeLimit),
    AttachmentRange(AttachmentRange),
    SequenceId {
        last_applied: i64,
    },
    Task(TaskSignal),
    Poll(PollRow),
    /// A procedure without a typed record, kept whole.
    Unhandled {
        name: String,
        args: Vec<Value>,
    },
}

impl Record {
    pub fn from_call(call: &ProcedureCall) -> Result<Self, RecordError> {
        use procedure as p;
        let values = call.args.as_slice();
        Ok(match call.name.as_str() {
            p::DELETE_THEN_INSERT_THREAD => Record::Thread(thread(
                Args::new(p::DELETE_THEN_INSERT_THREAD, values, 11)?,
                ThreadSource::DeleteThenInsert,
                Some(89),
            )?),
            p::UPDATE_OR_INSERT_THREAD => Record::Thread(thread(
                Args::new(p::UPDATE_OR_INSERT_THREAD, values, 11)?,
                ThreadSource::UpdateOrInsert,
                None,
            )?),
            p::VERIFY_THREAD_EXISTS => {
                let a = Args::new(p::VERIFY_THREAD_EXISTS, values, 6)?;
                Record::ThreadVerified(ThreadIdentity {
                    thread_key: a.i64(0)?,
                    thread_type: a.opt_i64(1)?.map(ThreadType),
                    folder: a.opt_string(2)?,
                    parent_thread_key: a.opt_i64(3)?,
                    sync_group: a.opt_i64(5)?,
                })
            }
            p::UPDATE_THREAD_SNIPPET => {
                let a = Args::new(p::UPDATE_THREAD_SNIPPET, values, 4)?;
                Record::ThreadSnippet(ThreadSnippet {
                    thread_key: a.i64(0)?,
                    snippet: a.opt_string(1)?,
                    is_admin_snippet: a.flag(2)?,
                    sender_id: a.opt_i64(3)?,
                })
            }
            p::SYNC_UPDATE_THREAD_NAME => {
                let a = Args::new(p::SYNC_UPDATE_THREAD_NAME,values,2)?;
                let thread_key = a.i64(1)?;
                let name = match a.get(0) {
                    Value::String(value) if value.len()<=512 => Some(value.clone()),
                    Value::Null => Some(String::new()),
                    _ => None,
                };
                Record::ThreadUpdate(ThreadUpdate::Name { thread_key, name })
            }
            p::SET_THREAD_IMAGE_URL => {
                let a = Args::new(p::SET_THREAD_IMAGE_URL,values,2)?;
                let thread_key = a.i64(0)?;
                let value = |i| match a.get(i) {
                    Value::String(value) if value.len()<=8192 => Some(value.clone()),
                    Value::Null => Some(String::new()),
                    _ => None,
                };
                Record::ThreadUpdate(ThreadUpdate::Image { thread_key, url:value(1),fallback:value(2) })
            }
            p::DELETE_THREAD => Record::ThreadDeleted {
                thread_key: Args::new(p::DELETE_THREAD, values, 1)?.i64(0)?,
            },
            p::MOVE_THREAD_TO_E2EE_CUTOVER_FOLDER => Record::ThreadMovedToEncrypted {
                thread_key: Args::new(p::MOVE_THREAD_TO_E2EE_CUTOVER_FOLDER, values, 1)?.i64(0)?,
            },
            p::MOVE_THREAD_TO_ARCHIVED_FOLDER => Record::ThreadArchived {
                thread_key: Args::new(p::MOVE_THREAD_TO_ARCHIVED_FOLDER, values, 1)?.i64(0)?,
            },
            p::MOVE_THREAD_TO_INBOX => {
                let a = Args::new(p::MOVE_THREAD_TO_INBOX, values, 1)?;
                Record::ThreadMovedToInbox {
                    thread_key: a.i64(0)?,
                    parent_thread_key: a.opt_i64(1)?,
                }
            }
            p::UPSERT_MESSAGE => Record::Message(message(
                &Args::new(p::UPSERT_MESSAGE, values, 24)?,
                MessageSource::Upsert,
            )?),
            p::INSERT_MESSAGE => Record::Message(message(
                &Args::new(p::INSERT_MESSAGE, values, 24)?,
                MessageSource::Insert,
            )?),
            p::DELETE_THEN_INSERT_MESSAGE => {
                let a = Args::new(p::DELETE_THEN_INSERT_MESSAGE, values, 24)?;
                let row = message(&a, MessageSource::DeleteThenInsert)?;
                if row.is_unsent {
                    Record::MessageUnsent(UnsentMessage {
                        thread_key: row.thread_key,
                        message_id: row.message_id,
                        unsent_at_ms: a.opt_i64(18)?,
                    })
                } else {
                    Record::Message(row)
                }
            }
            p::EDIT_MESSAGE => {
                let a = Args::new(p::EDIT_MESSAGE,values,4)?;
                Record::MessageEdited(MessageEdit { message_id:a.string(0)?, text:a.string(2)?,edit_count:a.i64(3)? })
            }
            p::DELETE_MESSAGE => {
                let a = Args::new(p::DELETE_MESSAGE, values, 2)?;
                Record::MessageDeleted(DeletedMessage {
                    thread_key: a.i64(0)?,
                    message_id: a.string(1)?,
                })
            }
            p::INSERT_ATTACHMENT => attachment(
                p::INSERT_ATTACHMENT,
                values,
                AttachmentKind::Generic,
                32,
                37,
            )?,
            p::INSERT_BLOB_ATTACHMENT => attachment(
                p::INSERT_BLOB_ATTACHMENT,
                values,
                AttachmentKind::Blob,
                27,
                32,
            )?,
            p::INSERT_STICKER_ATTACHMENT => attachment(
                p::INSERT_STICKER_ATTACHMENT,
                values,
                AttachmentKind::Sticker,
                14,
                18,
            )?,
            p::INSERT_XMA_ATTACHMENT => attachment(
                p::INSERT_XMA_ATTACHMENT,
                values,
                AttachmentKind::Xma,
                25,
                30,
            )?,
            p::REPLACE_OPTIMISTIC_MESSAGE => {
                let a = Args::new(p::REPLACE_OPTIMISTIC_MESSAGE, values, 2)?;
                Record::SendConfirmed(SendConfirmation {
                    offline_threading_id: a.string(0)?,
                    message_id: a.string(1)?,
                })
            }
            p::MARK_OPTIMISTIC_MESSAGE_FAILED => {
                let a = Args::new(p::MARK_OPTIMISTIC_MESSAGE_FAILED, values, 2)?;
                Record::SendFailed(SendFailure {
                    offline_threading_id: a.string(0)?,
                    message: a.opt_string(1)?,
                })
            }
            p::VERIFY_CONTACT_ROW_EXISTS => {
                let a = Args::new(p::VERIFY_CONTACT_ROW_EXISTS, values, 4)?;
                Record::Contact(Contact {
                    source: ContactSource::VerifyRowExists,
                    contact_id: a.i64(0)?,
                    profile_picture_url: a.opt_string(2)?,
                    name: a.opt_string(3)?,
                    username: None,
                    first_name: a.opt_string(21).unwrap_or(None),
                    blocked: blocked_flag(a.opt_i64(11).unwrap_or(None)),
                })
            }
            p::DELETE_THEN_INSERT_CONTACT => {
                let a = Args::new(p::DELETE_THEN_INSERT_CONTACT, values, 10)?;
                let small = a.opt_string(2)?;
                let large = a.opt_string(5)?.filter(|url| !url.is_empty());
                Record::Contact(Contact {
                    source: ContactSource::DeleteThenInsert,
                    contact_id: a.i64(0)?,
                    profile_picture_url: large.or(small),
                    name: a.opt_string(9)?,
                    // A tail column we only match links against never stops a sync.
                    username: a.opt_string(43).unwrap_or(None),
                    first_name: a.opt_string(18).unwrap_or(None),
                    blocked: blocked_flag(a.opt_i64(14).unwrap_or(None)),
                })
            }
            p::ADD_PARTICIPANT => {
                let a = Args::new(p::ADD_PARTICIPANT, values, 2)?;
                Record::ParticipantAdded(ThreadParticipant {
                    thread_key: a.i64(0)?,
                    contact_id: a.i64(1)?,
                    // A row that reaches the position and holds nothing has no nickname.
                    // A shorter row says nothing about it.
                    nickname: a.opt_string(5)?.or_else(|| (values.len() > 5).then(String::new)),
                    is_admin: a.flag(6)?,
                    // A column we only read for a mark never costs us the membership row.
                    read_watermark_ms: a.opt_i64(2).unwrap_or(None),
                    delivered_watermark_ms: a.opt_i64(4).unwrap_or(None),
                })
            }
            p::REMOVE_PARTICIPANT => {
                let a = Args::new(p::REMOVE_PARTICIPANT, values, 2)?;
                Record::ParticipantRemoved {
                    thread_key: a.i64(0)?,
                    contact_id: a.i64(1)?,
                }
            }
            p::REMOVE_ALL_PARTICIPANTS => Record::ParticipantsCleared {
                thread_key: Args::new(p::REMOVE_ALL_PARTICIPANTS, values, 1)?.i64(0)?,
            },
            p::UPSERT_REACTION => {
                let a = Args::new(p::UPSERT_REACTION, values, 5)?;
                Record::Reaction(ReactionUpdate {
                    thread_key: a.i64(0)?,
                    message_id: a.string(2)?,
                    actor_id: a.i64(3)?,
                    action: ReactionAction::Set { timestamp_ms: a.i64(1)?, emoji: a.string(4)? },
                })
            }
            p::DELETE_REACTION => {
                let a = Args::new(p::DELETE_REACTION, values, 3)?;
                Record::Reaction(ReactionUpdate {
                    thread_key: a.i64(0)?,
                    message_id: a.string(1)?,
                    actor_id: a.i64(2)?,
                    action: ReactionAction::Delete,
                })
            }
            p::REPLACE_REACTION => {
                let a = Args::new(p::REPLACE_REACTION, values, 3)?;
                Record::Reaction(ReactionUpdate {
                    thread_key: a.i64(0)?,
                    actor_id: a.i64(1)?,
                    message_id: a.string(2)?,
                    action: ReactionAction::Replaced,
                })
            }
            p::UPDATE_TYPING => {
                let a = Args::new(p::UPDATE_TYPING, values, 3)?;
                Record::Typing(TypingIndicator { thread_key: a.i64(0)?, sender_id: a.i64(1)?, typing: a.flag(2)? })
            }
            p::UPDATE_READ_RECEIPT => {
                let a = Args::new(p::UPDATE_READ_RECEIPT, values, 3)?;
                Record::ReadReceipt(ReadReceipt {
                    read_watermark_ms: a.opt_i64(0)?,
                    thread_key: a.i64(1)?,
                    contact_id: a.i64(2)?,
                    read_action_ms: a.opt_i64(3)?,
                })
            }
            p::UPDATE_DELIVERY_RECEIPT => {
                let a = Args::new(p::UPDATE_DELIVERY_RECEIPT, values, 3)?;
                Record::DeliveryReceipt(DeliveryReceipt {
                    delivered_watermark_ms: a.opt_i64(0)?,
                    thread_key: a.i64(1)?,
                    contact_id: a.i64(2)?,
                })
            }
            p::MARK_THREAD_READ => {
                let a = Args::new(p::MARK_THREAD_READ, values, 2)?;
                Record::ThreadRead(ThreadRead {
                    last_read_watermark_ms: a.opt_i64(0)?,
                    thread_key: a.i64(1)?,
                })
            }
            p::MARK_THREAD_READ_V2 => {
                let a = Args::new(p::MARK_THREAD_READ_V2, values, 2)?;
                Record::ThreadRead(ThreadRead {
                    thread_key: a.i64(0)?,
                    last_read_watermark_ms: a.opt_i64(1)?,
                })
            }
            p::EXECUTE_FIRST_BLOCK => Record::SyncStart(sync_start(
                &Args::new(p::EXECUTE_FIRST_BLOCK, values, 9)?,
                false,
            )?),
            p::EXECUTE_FIRST_BLOCK_V4 => Record::SyncStart(sync_start(
                &Args::new(p::EXECUTE_FIRST_BLOCK_V4, values, 10)?,
                true,
            )?),
            p::EXECUTE_FINALLY_BLOCK => {
                let a = Args::new(p::EXECUTE_FINALLY_BLOCK, values, 3)?;
                Record::SyncEnd(SyncTransactionEnd {
                    should_flush: a.flag(0)?,
                    database_id: a.i64(1)?,
                    epoch_id: a.opt_i64(2)?,
                })
            }
            p::HANDLE_SYNC_FAILURE => {
                let a = Args::new(p::HANDLE_SYNC_FAILURE, values, 2)?;
                Record::SyncFailed(SyncFailure {
                    database_id: a.i64(0)?,
                    message: a.opt_string(1)?,
                })
            }
            p::UPSERT_SYNC_GROUP_THREADS_RANGE => {
                let a = Args::new(p::UPSERT_SYNC_GROUP_THREADS_RANGE, values, 6)?;
                Record::ThreadsRange(ThreadsRange {
                    source: RangeSource::SyncGroup,
                    sync_group: a.i64(0)?,
                    parent_thread_key: a.opt_i64(1)?,
                    min_last_activity_ms: a.opt_i64(2)?,
                    has_more_before: a.flag(3)?,
                    is_loading_before: a.flag(4)?,
                    min_thread_key: a.opt_i64(5)?,
                })
            }
            p::UPSERT_INBOX_THREADS_RANGE => {
                let a = Args::new(p::UPSERT_INBOX_THREADS_RANGE, values, 5)?;
                Record::ThreadsRange(ThreadsRange {
                    source: RangeSource::Inbox,
                    sync_group: a.i64(0)?,
                    parent_thread_key: None,
                    min_last_activity_ms: a.opt_i64(1)?,
                    has_more_before: a.flag(2)?,
                    is_loading_before: a.flag(3)?,
                    min_thread_key: a.opt_i64(4)?,
                })
            }
            p::THREADS_RANGES_QUERY => {
                let a = Args::new(p::THREADS_RANGES_QUERY, values, 8)?;
                let is_after = a.flag(2)?;
                // The reference thread and time swap places with direction.
                let (thread_at, activity_at) = if is_after { (4, 5) } else { (3, 6) };
                Record::ThreadsRangeQuery(ThreadsRangeQuery {
                    parent_thread_key: a.opt_i64(0)?,
                    is_after,
                    reference_thread_key: a.opt_i64(thread_at)?,
                    reference_activity_ms: a.opt_i64(activity_at)?,
                    additional_pages_to_fetch: a.opt_i64(7)?,
                })
            }
            p::INSERT_NEW_MESSAGE_RANGE => {
                let a = Args::new(p::INSERT_NEW_MESSAGE_RANGE, values, 9)?;
                Record::MessageRange(MessageRange {
                    thread_key: a.i64(0)?,
                    min_message_id: a.opt_string(3)?,
                    max_message_id: a.opt_string(4)?,
                    min_timestamp_ms: a.opt_i64(5)?,
                    max_timestamp_ms: a.opt_i64(6)?,
                    has_more_before: a.flag(7)?,
                    has_more_after: a.flag(8)?,
                })
            }
            p::UPDATE_EXISTING_MESSAGE_RANGE => {
                let a = Args::new(p::UPDATE_EXISTING_MESSAGE_RANGE, values, 4)?;
                Record::MessageRangeLimit(MessageRangeLimit {
                    thread_key: a.i64(0)?,
                    timestamp_ms: a.i64(1)?,
                    flags: (a.flag(2)?, a.flag(3)?),
                })
            }
            p::UPSERT_ATTACHMENT_RANGE => {
                let a = Args::new(p::UPSERT_ATTACHMENT_RANGE, values, 4)?;
                Record::AttachmentRange(AttachmentRange {
                    thread_key: a.i64(0)?,
                    group: a.i64(1)?,
                    min_timestamp_ms: a.opt_i64(2)?,
                    has_more_before: a.flag(3)?,
                })
            }
            p::UPSERT_SEQUENCE_ID => Record::SequenceId {
                last_applied: Args::new(p::UPSERT_SEQUENCE_ID, values, 1)?.i64(0)?,
            },
            p::TASK_EXISTS => Record::Task(TaskSignal::Exists {
                task_id: Args::new(p::TASK_EXISTS, values, 1)?.i64(0)?,
            }),
            p::REMOVE_TASK => Record::Task(TaskSignal::Removed {
                task_id: Args::new(p::REMOVE_TASK, values, 1)?.i64(0)?,
            }),
            p::TASK_COMPLETION => {
                let a = Args::new(p::TASK_COMPLETION, values, 2)?;
                Record::Task(TaskSignal::Completed {
                    task_id: a.i64(0)?,
                    success: a.flag(1)?,
                })
            }
            p::HANDLE_FAILED_TASK => {
                let a = Args::new(p::HANDLE_FAILED_TASK, values, 3)?;
                Record::Task(TaskSignal::Failed(TaskFailure {
                    task_id: a.i64(0)?,
                    offline_threading_id: a.opt_string(1)?,
                    message: a.opt_string(2)?,
                }))
            }
            p::ISSUE_NEW_ERROR => {
                let a = Args::new(p::ISSUE_NEW_ERROR, values, 4)?;
                Record::Task(TaskSignal::Error(TaskError {
                    task_id: a.i64(0)?,
                    code: a.opt_i64(1)?,
                    title: a.opt_string(2)?,
                    message: a.opt_string(3)?,
                }))
            }
            // Lenient, all four: the positions are the web client's own, and a row of another shape is left alone.
            p::UPDATE_THREAD_EMOJI | p::UPDATE_THREAD_THEME | p::UPDATE_NICKNAME | p::EDIT_HISTORY
                if chat_change(call.name.as_str(), values).is_some() =>
            {
                chat_change(call.name.as_str(), values).expect("checked above")
            }
            // Lenient on purpose, like the mute row below.
            p::SET_PINNED_MESSAGE
                if matches!((values.first(), values.get(1), values.get(2)),
                    (Some(Value::I64(thread)), Some(Value::String(id)), Some(Value::I64(at)))
                        if *thread > 0 && *at >= 0 && !id.trim().is_empty() && id.len() <= MAX_PINNED_ID
                            && !id.chars().any(char::is_control)) =>
            {
                let a = Args::new(p::SET_PINNED_MESSAGE, values, 3)?;
                Record::MessagePinned(PinnedMessage {
                    thread_key: a.i64(0)?,
                    message_id: a.string(1)?,
                    pinned_at: a.i64(2)?,
                })
            }
            p::CLEAR_PINNED_MESSAGES
                if matches!(values.first(), Some(Value::I64(thread)) if *thread > 0) =>
            {
                Record::PinsCleared { thread_key: Args::new(p::CLEAR_PINNED_MESSAGES, values, 1)?.i64(0)? }
            }
            // Lenient as well.
            p::SET_OR_UNSET_PINNED_MESSAGE
                if matches!((values.first(), values.get(1), values.get(2), values.get(3)),
                    (Some(Value::String(id)), Some(Value::I64(at)), Some(Value::I64(_)), Some(Value::I64(thread)))
                        if *thread > 0 && *at >= 0 && !id.is_empty() && id.len() <= MAX_OFFLINE_ID
                            && id.bytes().all(|byte| byte.is_ascii_digit())) =>
            {
                let a = Args::new(p::SET_OR_UNSET_PINNED_MESSAGE, values, 4)?;
                Record::SealedPin(SealedPin {
                    thread_key: a.i64(3)?,
                    message_id: a.string(0)?,
                    pinned_at: a.i64(1)?,
                    // As the web client reads it: any other state is an unpin.
                    pinned: matches!(a.i64(2)?, 1 | 2),
                })
            }
            // Lenient as well: a card without its button is still a card.
            p::INSERT_ATTACHMENT_CTA
                if matches!((values.get(3), values.get(5)),
                    (Some(Value::I64(thread)), Some(Value::String(id))) if *thread > 0 && !id.is_empty()) =>
            {
                let a = Args::new(p::INSERT_ATTACHMENT_CTA, values, 6)?;
                Record::AttachmentCta(AttachmentCta {
                    thread_key: a.i64(3)?,
                    message_id: a.string(5)?,
                    attachment_id: a.text(1),
                    kind: a.text(7),
                    action_url: a.text(9),
                    native_url: a.text(10),
                })
            }
            // Lenient on purpose: an unexpected shape stays unhandled instead of rejecting a response.
            p::UPDATE_THREAD_MUTE if matches!((values.first(), values.get(1)), (Some(Value::I64(key)), Some(Value::I64(_))) if *key > 0) =>
            {
                let a = Args::new(p::UPDATE_THREAD_MUTE, values, 2)?;
                Record::ThreadMute(ThreadMute {
                    thread_key: a.i64(0)?,
                    expire_time_ms: a.i64(1)?,
                })
            }
            // Lenient: what does not read is left out.
            p::UPSERT_THEME if matches!(values.first(), Some(Value::I64(id)) if *id > 0) => {
                let a = Args::new(p::UPSERT_THEME, values, 1)?;
                Record::Theme(ThemeRow {
                    theme_id: a.i64(0)?,
                    fallback_color: a.opt_i64(2).unwrap_or(None),
                    reverse_radial: a.flag(3).unwrap_or(false),
                    background_url: a.opt_string(8).unwrap_or(None)
                        .filter(|url| url.len() <= MAX_THEME_URL_BYTES && url.starts_with("https://")),
                    label: a.opt_string(4).unwrap_or(None).unwrap_or_default(),
                    normal_theme_id: a.opt_i64(12).unwrap_or(None).filter(|id| *id > 0),
                    dark: a.opt_i64(13).unwrap_or(None) == Some(2),
                    parts: [14, 16, 17, 15, 24, 18, 21, 25, 28]
                        .map(|at| argb(a.opt_i64(at).unwrap_or(None)).unwrap_or(0)),
                })
            }
            p::UPSERT_GRADIENT_COLOR
                if matches!(values, [Value::I64(id), Value::I64(_), Value::I64(color), Value::I64(_), ..]
                    if *id > 0 && argb(Some(*color)).is_some()) =>
            {
                let a = Args::new(p::UPSERT_GRADIENT_COLOR, values, 4)?;
                Record::GradientColor(GradientColor {
                    theme_id: a.i64(0)?,
                    index: a.i64(1)?,
                    color: argb(a.opt_i64(2)?).unwrap_or(0),
                    kind: a.i64(3)?,
                })
            }
            // Lenient for the same reason. The two tail columns read as absent when odd.
            p::RESET_USER_BLOCK_STATUS
                if matches!(
                    (values.first(), values.get(1), values.get(2)),
                    (Some(Value::I64(contact)), Some(Value::I64(_)), Some(Value::Bool(_)))
                        if *contact > 0
                ) =>
            {
                let a = Args::new(p::RESET_USER_BLOCK_STATUS, values, 3)?;
                Record::UserBlockStatus(UserBlockStatus {
                    contact_id: a.i64(0)?,
                    action: a.i64(1)?,
                    success: a.flag(2)?,
                    blocked_by_viewer_status: a.opt_i64(3).unwrap_or(None),
                    unblocked_since_ms: a.opt_i64(4).unwrap_or(None),
                })
            }
            _ => match polls::row(call) {
                Some(row) => Record::Poll(row),
                None => Record::Unhandled {
                    name: call.name.clone(),
                    args: call.args.clone(),
                },
            },
        })
    }
}

/// Map every followed call, in order. The first error rejects the whole
/// response, so a caller never advances a sync cursor past a row it could
/// not read. Calls in [`LightSpeedResponse::not_taken`] are not mapped.
///
/// Attachments arrive as separate calls. A [`Message`] whose thread and ID match an
/// [`AttachmentRef`] anywhere in the response gets `has_attachments`.
pub fn records(response: &LightSpeedResponse) -> Result<Vec<Record>, RecordError> {
    let mut out = response
        .calls
        .iter()
        .map(Record::from_call)
        .collect::<Result<Vec<_>, _>>()?;
    out.extend(polls::cards(&response.calls).into_iter().map(Record::Poll));
    let mut attached = HashMap::<String, HashSet<i64>>::new();
    for record in &out {
        if let Record::Attachment(part) = record && let Some(thread) = part.thread_key {
            attached.entry(part.message_id.clone()).or_default().insert(thread);
        }
    }
    if !attached.is_empty() {
        for record in &mut out {
            if let Record::Message(message) = record
                && attached.get(&message.message_id).is_some_and(|threads| threads.contains(&message.thread_key))
            {
                message.has_attachments = true;
            }
        }
    }
    Ok(out)
}

fn thread(
    a: Args<'_>,
    source: ThreadSource,
    unread_count_at: Option<usize>,
) -> Result<Thread, RecordError> {
    Ok(Thread {
        source,
        last_activity_ms: a.opt_i64(0)?,
        last_read_watermark_ms: a.opt_i64(1)?,
        snippet: a.opt_string(2)?,
        name: a.opt_string(3)?,
        picture_url: a.opt_string(4)?,
        thread_key: a.i64(7)?,
        thread_type: a.opt_i64(9)?.map(ThreadType),
        folder: a.opt_string(10)?,
        unread_count: match unread_count_at {
            Some(index) => a.opt_i64(index)?,
            None => None,
        },
        // Optional CustomEmoji from the public messagix table definitions.
        // A missing field on a partial row does not clear the saved choice.
        custom_emoji: match a.get(if source == ThreadSource::DeleteThenInsert {31} else {35}) {
            Value::Null => Some(None),
            Value::String(s) if s.is_empty() => Some(None),
            Value::String(s) if s.len()<=64 && !s.chars().any(char::is_control) => Some(Some(s.clone())),
            _ => None,
        },
        outgoing_bubble_color: a
            .opt_i64(match source {
                ThreadSource::DeleteThenInsert => 33,
                ThreadSource::UpdateOrInsert => 37,
            })
            .unwrap_or(None),
        theme_id: a
            .opt_i64(match source {
                ThreadSource::DeleteThenInsert => 34,
                ThreadSource::UpdateOrInsert => 38,
            })
            .unwrap_or(None)
            .filter(|id| *id > 0),
        server_pinned: super::chat_pins::server_pinned(a.values),
        mute_expire_time_ms: a.opt_i64(14).unwrap_or(None),
        needs_approval: match a.get(5) {
            Value::Bool(on) => Some(*on),
            _ => None,
        },
        // The row replaces the chat, so an empty column says there is no timer.
        disappearing: match (source, a.values.get(25)) {
            (ThreadSource::DeleteThenInsert, Some(Value::Null)) => Some(false),
            (ThreadSource::DeleteThenInsert, Some(Value::I64(ttl))) if *ttl >= 0 => Some(*ttl > 0),
            _ => None,
        },
    })
}

/// Longest text of a chat change that is kept, in bytes.
const MAX_CHANGE_BYTES: usize = 64 * 1024;

/// A change to a chat, or an earlier text of a message, that comes without the whole row.
fn chat_change(name: &str, values: &[Value]) -> Option<Record> {
    use procedure as p;
    let id = |at: usize| match values.get(at) {
        Some(Value::I64(id)) if *id > 0 => Some(*id),
        _ => None,
    };
    // Null, unset and the empty text all clear the field. A row that ends before it is odd.
    let text = |at: usize, most: usize| match values.get(at)? {
        Value::Null | Value::Undefined => Some(String::new()),
        Value::String(text) if text.len() <= most => Some(text.clone()),
        _ => None,
    };
    Some(match name {
        p::UPDATE_THREAD_EMOJI => {
            Record::ThreadUpdate(ThreadUpdate::Emoji { thread_key: id(0)?, emoji: text(1, 64)? })
        }
        p::UPDATE_THREAD_THEME => Record::ThreadUpdate(ThreadUpdate::Theme {
            thread_key: id(0)?,
            theme_id: id(1)?,
            color: match values.get(2) {
                Some(Value::I64(color)) => Some(*color),
                _ => None,
            },
        }),
        p::UPDATE_NICKNAME => Record::ThreadUpdate(ThreadUpdate::Nickname {
            thread_key: id(0)?,
            contact_id: id(1)?,
            name: text(2, 512)?,
        }),
        p::EDIT_HISTORY => Record::EarlierVersion(EarlierVersion {
            message_id: match values.first()? {
                Value::String(id) if !id.trim().is_empty() && id.len() <= MAX_PINNED_ID => id.clone(),
                _ => return None,
            },
            thread_key: id(1)?,
            timestamp_ms: id(2)?,
            text: text(3, MAX_CHANGE_BYTES).filter(|text| !text.is_empty())?,
        }),
        _ => return None,
    })
}

fn message(a: &Args<'_>, source: MessageSource) -> Result<Message, RecordError> {
    let sticker_id = a.opt_i64(11)?;
    let text = a.opt_string(0)?;
    let reply_to_message_id = a.opt_string(23)?;
    let mentions = mentions(a);
    // Only a plain quick reaction is sent larger, never a reply, a mention or a sticker.
    let hot_emoji_size = hot_emoji_size(a, text.as_deref(), source).filter(|_| {
        sticker_id.is_none_or(|id| id == 0)
            && reply_to_message_id.as_deref().is_none_or(str::is_empty)
            && mentions.is_empty()
    });
    Ok(Message {
        source,
        text,
        thread_key: a.i64(3)?,
        timestamp_ms: a.opt_i64(5)?,
        message_id: a.string(8)?,
        offline_threading_id: a.opt_string(9)?,
        sender_id: a.opt_i64(10)?,
        sticker_id,
        is_admin_message: a.flag(12)?,
        is_unsent: a.flag(17)?,
        // This column shifts on the delete-then-insert variant. Older rows omit it.
        edit_count: a.opt_i64(if source == MessageSource::DeleteThenInsert {67} else {68}).ok().flatten().filter(|n| *n>0),
        quote: reply_quote(a, source),
        forwarded: forwarded(a, source),
        reply_to_message_id,
        mentions,
        hot_emoji_size,
        has_attachments: sticker_id.is_some_and(|id| id != 0),
    })
}

/// Longest quoted text or line kept, in characters. What is shown is shorter still.
const MAX_QUOTE_CHARS: usize = 200;

/// A decoration: a column of another kind reads as absent and never costs the message. Position 26
/// is 1 only while the answered message can be shown; one that was unsent has another value.
fn reply_quote(a: &Args<'_>, source: MessageSource) -> Option<ReplyQuote> {
    if source == MessageSource::Insert || a.opt_i64(26).ok().flatten() != Some(1) {
        return None;
    }
    let text = |at| {
        let value = a.opt_string(at).ok().flatten().unwrap_or_default();
        value.chars().take(MAX_QUOTE_CHARS).collect::<String>()
    };
    let quote = ReplyQuote {
        of_message: a.opt_i64(24).ok().flatten() == Some(1),
        sender_id: a.opt_i64(29).ok().flatten().filter(|id| *id > 0),
        text: text(28),
        line: text(27),
        mime: text(35),
    };
    (quote.of_message || !quote.line.trim().is_empty()).then_some(quote)
}

fn forwarded(a: &Args<'_>, source: MessageSource) -> bool {
    let at = match source {
        MessageSource::Upsert => 43,
        MessageSource::DeleteThenInsert => 42,
        MessageSource::Insert => return false,
    };
    matches!(a.get(at), Value::Bool(true))
}

/// The held quick reaction's size. The column is optional and its value is never trusted: a
/// value of another kind or outside 1 to 3, or text that is not a few emoji, means no size.
fn hot_emoji_size(a: &Args<'_>, text: Option<&str>, source: MessageSource) -> Option<u8> {
    let index = match source {
        MessageSource::Upsert => 56,
        MessageSource::DeleteThenInsert => 55,
        MessageSource::Insert => return None,
    };
    let size = u8::try_from(a.opt_i64(index).ok().flatten()?).ok().filter(|size| (1..=3).contains(size))?;
    text.is_some_and(emoji_only::is_short_emoji_only).then_some(size)
}

/// Positions 19 to 22 hold offsets, lengths, ids and types, on every message row variant. A row
/// whose values are of another kind simply mentions nobody.
fn mentions(a: &Args<'_>) -> Vec<Mention> {
    let list = |index| a.opt_string(index).ok().flatten().unwrap_or_default();
    mention::parse_lists(&list(21), &list(19), &list(20), &list(22))
}

fn attachment(
    procedure: &'static str,
    values: &[Value],
    kind: AttachmentKind,
    thread_at: usize,
    message_at: usize,
) -> Result<Record, RecordError> {
    let a = Args::new(procedure, values, thread_at.max(message_at) + 1)?;
    // LightSpeed uses different offsets for the playable object and the still
    // preview. Ignore malformed optional fields without losing the parent message.
    let (playable, preview, mime) = match kind {
        AttachmentKind::Generic => (5,10,35),
        AttachmentKind::Blob => (3,8,30),
        AttachmentKind::Sticker => (0,4,3),
        AttachmentKind::Xma => (4,8,7),
    };
    let value = |i| a.opt_string(i).ok().flatten().filter(|v| !v.is_empty() && v.len() <= 8192);
    // Per-procedure offsets in the public messagix table definitions.
    // Older rows end at the message ID. Ignore absent or malformed optional tails.
    let (id_at, index_at, filename_at) = match kind {
        AttachmentKind::Generic => (39, 26, Some(1)),
        AttachmentKind::Blob => (34, 23, Some(0)),
        AttachmentKind::Sticker => (19, 12, None),
        AttachmentKind::Xma => (32, 20, None),
    };
    let attachment_id = value(id_at).filter(|id| id.len() <= 512 && !id.trim().is_empty()
        && !id.chars().any(char::is_control));
    let index = a.opt_i64(index_at).ok().flatten().and_then(|i| i.try_into().ok());
    let filename = filename_at.and_then(value).filter(|name| name.len() <= 512
        && !name.chars().any(char::is_control));
    let source = value(playable);
    let (url, mime) = if source.is_some() {
        (source, value(playable+3).or_else(||value(mime)))
    } else {
        let image = match kind {
            AttachmentKind::Sticker => value(20),
            AttachmentKind::Blob => value(45),
            AttachmentKind::Generic => value(62),
            _ => None,
        };
        let image_mime = match kind {
            AttachmentKind::Generic => value(18),
            AttachmentKind::Sticker => value(11),
            _ => None,
        };
        if image.is_some() {
            (image, image_mime.or_else(|| value(preview+3)))
        } else {
            (value(preview), value(preview+3))
        }
    };
    // A still rendition may be used for the bubble. Keep it distinct
    // from the playable object the viewer needs.
    let preview_url = value(preview).filter(|candidate| Some(candidate) != url.as_ref()
        && value(preview + 3).is_none_or(|mime| mime.starts_with("image/")));
    let card = (kind == AttachmentKind::Xma).then(|| {
        // Positions from the same public definitions, unverified against a live account.
        let image = value(11).is_none_or(|mime| mime.starts_with("image/"));
        Box::new(XmaCard {
            title: a.text(58),
            header_title: a.text(102),
            subtitle: a.text(59),
            description: a.text(63),
            header_subtitle: a.text(103),
            action_url: a.text(57),
            pictures: [8, 9, 114, 54, 104].into_iter()
                .filter(|at| image || !matches!(at, 8 | 9))
                .filter_map(|at| a.text(at))
                .collect(),
        })
    });
    Ok(Record::Attachment(AttachmentRef {
        card,
        kind, url, mime, attachment_id, preview_url, index, filename,
        // Right after the address itself.
        fallback: matches!(kind, AttachmentKind::Generic | AttachmentKind::Blob).then(|| value(playable + 1)).flatten(),
        thread_key: a.opt_i64(thread_at)?,
        message_id: a.string(message_at)?,
        playable_ms: match kind {
            AttachmentKind::Generic => Some(25),
            AttachmentKind::Blob => Some(22),
            AttachmentKind::Sticker | AttachmentKind::Xma => None,
        }.and_then(|at| a.opt_i64(at).ok().flatten()).and_then(|ms| ms.try_into().ok()).filter(|ms| *ms > 0),
        timestamp_ms: a.opt_i64(message_at - 1).ok().flatten()
            .filter(|ms| (1_000_000_000_000..crate::gateway::media::FIRST_PAGE_TIMESTAMP_MS).contains(ms)),
    }))
}

fn sync_start(a: &Args<'_>, v4: bool) -> Result<SyncTransactionStart, RecordError> {
    // V4 inserts the sequence ID at position 4 and shifts the rest.
    let shift = usize::from(v4);
    Ok(SyncTransactionStart {
        database_id: a.i64(0)?,
        epoch_id: a.opt_i64(1)?,
        current_cursor: a.opt_string(2)?,
        next_cursor: a.opt_string(3)?,
        current_sequence_id: if v4 { a.opt_i64(4)? } else { None },
        sync_status: a.opt_i64(4 + shift)?,
        send_sync_params: a.flag(5 + shift)?,
        min_time_to_sync_ms: a.opt_i64(6 + shift)?,
        can_ignore_timestamp: a.flag(7 + shift)?,
        sync_channel: a.opt_i64(8 + shift)?,
    })
}

static UNDEFINED: Value = Value::Undefined;

/// Positional, typed access to one call's arguments.
struct Args<'a> {
    procedure: &'static str,
    values: &'a [Value],
}

impl<'a> Args<'a> {
    /// `needed` is one past the highest non-tail position the mapping reads.
    fn new(
        procedure: &'static str,
        values: &'a [Value],
        needed: usize,
    ) -> Result<Self, RecordError> {
        if values.len() < needed {
            return Err(RecordError::TooFewArguments {
                procedure,
                needed,
                found: values.len(),
            });
        }
        Ok(Self { procedure, values })
    }

    fn get(&self, index: usize) -> &'a Value {
        self.values.get(index).unwrap_or(&UNDEFINED)
    }

    /// An optional display column: a short enough, non-empty string, or nothing. Never an error.
    fn text(&self, index: usize) -> Option<String> {
        match self.get(index) {
            Value::String(text) if !text.is_empty() && text.len() <= MAX_CARD_FIELD_BYTES => Some(text.clone()),
            _ => None,
        }
    }

    fn wrong(&self, index: usize, expected: ValueKind) -> RecordError {
        RecordError::WrongType {
            procedure: self.procedure,
            index,
            expected,
            found: self.get(index).kind(),
        }
    }

    fn missing(&self, index: usize) -> RecordError {
        RecordError::MissingValue {
            procedure: self.procedure,
            index,
        }
    }

    fn opt_i64(&self, index: usize) -> Result<Option<i64>, RecordError> {
        match self.get(index) {
            Value::I64(value) => Ok(Some(*value)),
            value if value.is_absent() => Ok(None),
            _ => Err(self.wrong(index, ValueKind::I64)),
        }
    }

    fn i64(&self, index: usize) -> Result<i64, RecordError> {
        self.opt_i64(index)?.ok_or_else(|| self.missing(index))
    }

    fn opt_string(&self, index: usize) -> Result<Option<String>, RecordError> {
        match self.get(index) {
            Value::String(text) => Ok(Some(text.clone())),
            value if value.is_absent() => Ok(None),
            _ => Err(self.wrong(index, ValueKind::String)),
        }
    }

    /// An identity string: present and non-empty.
    fn string(&self, index: usize) -> Result<String, RecordError> {
        self.opt_string(index)?
            .filter(|text| !text.is_empty())
            .ok_or_else(|| self.missing(index))
    }

    fn flag(&self, index: usize) -> Result<bool, RecordError> {
        match self.get(index) {
            Value::Bool(value) => Ok(*value),
            value if value.is_absent() => Ok(false),
            _ => Err(self.wrong(index, ValueKind::Bool)),
        }
    }
}

fn text(value: &Option<String>) -> ByteLen<'_> {
    ByteLen(value.as_deref())
}

fn id(value: &str) -> ByteLen<'_> {
    ByteLen(Some(value))
}

impl fmt::Debug for Thread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Thread")
            .field("source", &self.source)
            .field("thread_key", &self.thread_key)
            .field("thread_type", &self.thread_type)
            .field("name", &text(&self.name))
            .field("picture_url", &text(&self.picture_url))
            .field("snippet", &text(&self.snippet))
            .field("last_activity_ms", &self.last_activity_ms)
            .field("last_read_watermark_ms", &self.last_read_watermark_ms)
            .field("folder", &text(&self.folder))
            .field("unread_count", &self.unread_count)
            .finish()
    }
}

impl fmt::Debug for ThreadIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadIdentity")
            .field("thread_key", &self.thread_key)
            .field("thread_type", &self.thread_type)
            .field("folder", &text(&self.folder))
            .field("parent_thread_key", &self.parent_thread_key)
            .field("sync_group", &self.sync_group)
            .finish()
    }
}

impl fmt::Debug for ThreadSnippet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadSnippet")
            .field("thread_key", &self.thread_key)
            .field("snippet", &text(&self.snippet))
            .field("is_admin_snippet", &self.is_admin_snippet)
            .field("sender_id", &self.sender_id)
            .finish()
    }
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message")
            .field("source", &self.source)
            .field("thread_key", &self.thread_key)
            .field("message_id", &id(&self.message_id))
            .field("offline_threading_id", &text(&self.offline_threading_id))
            .field("sender_id", &self.sender_id)
            .field("timestamp_ms", &self.timestamp_ms)
            .field("text", &text(&self.text))
            .field("sticker_id", &self.sticker_id)
            .field("is_admin_message", &self.is_admin_message)
            .field("is_unsent", &self.is_unsent)
            .field("reply_to_message_id", &text(&self.reply_to_message_id))
            .field("mentions", &self.mentions.len())
            .field("hot_emoji_size", &self.hot_emoji_size)
            .field("has_attachments", &self.has_attachments)
            .finish()
    }
}

impl fmt::Debug for UnsentMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnsentMessage")
            .field("thread_key", &self.thread_key)
            .field("message_id", &id(&self.message_id))
            .field("unsent_at_ms", &self.unsent_at_ms)
            .finish()
    }
}

impl fmt::Debug for SealedPin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SealedPin").field("pinned", &self.pinned).finish_non_exhaustive()
    }
}

impl fmt::Debug for PinnedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PinnedMessage").finish_non_exhaustive()
    }
}

impl fmt::Debug for DeletedMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeletedMessage")
            .field("thread_key", &self.thread_key)
            .field("message_id", &id(&self.message_id))
            .finish()
    }
}

impl fmt::Debug for AttachmentRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AttachmentRef")
            .field("kind", &self.kind)
            .field("thread_key", &self.thread_key)
            .field("message_id", &id(&self.message_id))
            .finish()
    }
}

impl fmt::Debug for SendConfirmation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendConfirmation")
            .field("offline_threading_id", &id(&self.offline_threading_id))
            .field("message_id", &id(&self.message_id))
            .finish()
    }
}

impl fmt::Debug for SendFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendFailure")
            .field("offline_threading_id", &id(&self.offline_threading_id))
            .field("message", &text(&self.message))
            .finish()
    }
}

impl fmt::Debug for Contact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Contact")
            .field("source", &self.source)
            .field("contact_id", &self.contact_id)
            .field("name", &text(&self.name))
            .field("profile_picture_url", &text(&self.profile_picture_url))
            .field("username", &text(&self.username))
            .field("first_name", &text(&self.first_name))
            .finish()
    }
}

impl fmt::Debug for ThreadParticipant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ThreadParticipant")
            .field("thread_key", &self.thread_key)
            .field("contact_id", &self.contact_id)
            .field("nickname", &text(&self.nickname))
            .field("is_admin", &self.is_admin)
            .field("delivered_watermark_ms", &self.delivered_watermark_ms)
            .finish()
    }
}

impl fmt::Debug for SyncTransactionStart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncTransactionStart")
            .field("database_id", &self.database_id)
            .field("epoch_id", &self.epoch_id)
            .field("current_cursor", &text(&self.current_cursor))
            .field("next_cursor", &text(&self.next_cursor))
            .field("current_sequence_id", &self.current_sequence_id)
            .field("sync_status", &self.sync_status)
            .field("send_sync_params", &self.send_sync_params)
            .field("min_time_to_sync_ms", &self.min_time_to_sync_ms)
            .field("can_ignore_timestamp", &self.can_ignore_timestamp)
            .field("sync_channel", &self.sync_channel)
            .finish()
    }
}

impl fmt::Debug for SyncFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SyncFailure")
            .field("database_id", &self.database_id)
            .field("message", &text(&self.message))
            .finish()
    }
}

impl fmt::Debug for MessageRange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageRange")
            .field("thread_key", &self.thread_key)
            .field("min_message_id", &text(&self.min_message_id))
            .field("max_message_id", &text(&self.max_message_id))
            .field("min_timestamp_ms", &self.min_timestamp_ms)
            .field("max_timestamp_ms", &self.max_timestamp_ms)
            .field("has_more_before", &self.has_more_before)
            .field("has_more_after", &self.has_more_after)
            .finish()
    }
}

impl fmt::Debug for TaskFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskFailure")
            .field("task_id", &self.task_id)
            .field("offline_threading_id", &text(&self.offline_threading_id))
            .field("message", &text(&self.message))
            .finish()
    }
}

impl fmt::Debug for TaskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TaskError")
            .field("task_id", &self.task_id)
            .field("code", &self.code)
            .field("title", &text(&self.title))
            .field("message", &text(&self.message))
            .finish()
    }
}
