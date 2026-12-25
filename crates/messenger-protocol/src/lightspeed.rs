//! LightSpeed response decoding for the web-session gateway route.
//!
//! A LightSpeed response is a small program. It is a tree of numbered steps
//! that the official web client runs against its local database, and almost
//! every effect is a call to a named stored procedure. This module evaluates
//! the tree offline, without that database, and lists the procedure calls in
//! execution order ([`Decoder`]). A second layer maps the calls that the
//! first client slice needs onto typed records by argument position
//! ([`Record`], [`records`]).
//!
//! Opcode numbers, procedure names and argument positions are protocol
//! facts. They were checked against the public mautrix-meta client, which is
//! AGPL-3.0. This crate is MIT, and none of that client's code or comments
//! is reused here.
//!
//! # Evaluation policy
//!
//! - Only the opcodes in [`opcode::SUPPORTED`] run. Any other opcode is a
//!   [`DecodeError::UnsupportedOpcode`], because an unknown step can change
//!   control flow and guessing would be unsafe.
//! - Native operations (7) and server log lines (49) are opaque. They are
//!   counted, not run. If one contains a stored-procedure call, the whole
//!   response is refused, so no call is lost inside it.
//! - A stored procedure's result and the device clock are client-local, so
//!   they evaluate to [`Value::Unknown`]. A condition that depends on one
//!   cannot be decided offline. The decoder then follows the `then` arm and
//!   marks its calls `guarded_by_local_state`. It dry-runs the `else` arm
//!   from the slot state before the condition, and lists those calls in
//!   [`LightSpeedResponse::not_taken`]. Following the `then` arm matches what
//!   the reference client does for guards such as "if the task exists,
//!   remove it".
//! - A condition with a known value picks one arm. The other arm is not run
//!   and not listed: the program itself skips it.
//! - Every called procedure must appear in the response's declared list
//!   (`sp` on the socket). An undeclared call is refused.
//! - Depth, total work, string length, call count, argument count, slot
//!   numbers and collection sizes are bounded by [`DecodeLimits`].
//!
//! Text stays in ordinary `String`s. `Debug` output shows only the byte
//! length of strings, so logs do not carry message text, names or cursors.

mod admins;
mod chat_pins;
mod decode;
mod emoji_only;
mod facts;
mod people;
mod polls;
mod presence;
mod records;
mod search;
#[cfg(feature = "shape-recorder")]
pub mod shape;
mod thread_media;
mod value;

pub use decode::{
    DecodeError, DecodeLimits, Decoder, LightSpeedResponse, Limit, ProcedureCall, PublishResponse,
    decode_payload, decode_publish_response, opcode,
};
pub use records::{
    AttachmentCta, AttachmentKind, AttachmentRef, Contact, ContactSource, DeletedMessage, EarlierVersion, Message, MessageEdit, ReplyQuote, MessageRange,
    MessageRangeLimit,
    MessageSource, PinnedMessage, SealedPin, RangeSource, ReactionAction, ReactionUpdate, TypingIndicator, ReadReceipt, DeliveryReceipt, Record, RecordError, SendConfirmation, SendFailure,
    SyncFailure, SyncTransactionEnd, SyncTransactionStart, TaskError, TaskFailure, TaskSignal,
    Thread, ThreadEncryption, ThreadIdentity, ThreadMute, ThreadParticipant, ThreadRead, ThreadSnippet,
    ThreadSource, ThreadType, ThreadUpdate,
    ThreadsRange, ThreadsRangeQuery, GradientColor, ThemeRow, UnsentMessage, UserBlockStatus, XmaCard, procedure, records,
};
pub use admins::{AdminChange, admin_changes, admin_status};
pub use facts::{ChatFact, chat_facts, invite_link};
pub use polls::{PollChange, PollRow};
pub use presence::{PresenceRow, presence_rows};
pub use people::{MAX_PEOPLE, Person, is_search_row, people};
pub use search::{
    ChatHits, MAX_MESSAGE_HITS, MessageHit, MessageSearchPage, is_message_search_row, message_search_page,
};
pub use thread_media::{MAX_MEDIA_ROWS, ThreadMediaPage, thread_media_page};
pub use value::{Value, ValueKind};

#[cfg(test)]
mod decode_tests;
#[cfg(test)]
mod record_tests;
