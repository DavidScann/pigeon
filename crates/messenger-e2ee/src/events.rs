//! What the client hands to its owner.

use crate::{diagnostics::ErrorCode, failure::Action, jid::Jid};
use messenger_protocol::e2ee_message::{Content, EphemeralSetting};
use std::fmt;

/// Why a message could not be turned into an event. No content, no keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecryptFailureKind {
    /// The stanza lacks an id, sender, or any usable `<enc>` child.
    MalformedStanza,
    /// The server dropped the message and sent no ciphertext.
    Unavailable,
    /// An `<enc>` type or version this client does not handle.
    UnsupportedEnc,
    /// The ciphertext does not parse.
    MalformedCiphertext,
    /// No session with the sender (a `msg` before any `pkmsg`).
    NoSession,
    /// No sender-key chain for the group member yet.
    NoSenderKey,
    /// The sender's identity key changed or is not trusted.
    UntrustedIdentity,
    /// The prekey the sender used is gone or never existed.
    MissingPreKey,
    /// The authentication code or signature is wrong.
    BadAuthentication,
    /// The message key was already used, or the message is too old.
    Duplicate,
    /// The message counter jumps further ahead than allowed.
    TooFarAhead,
    /// Decryption worked but the plaintext is not a message we can read.
    UndecodablePlaintext,
    /// Anything else the Signal layer reports.
    Other,
}

impl DecryptFailureKind {
    /// A stable small number for logs.
    pub const fn code(self) -> u32 {
        match self {
            Self::MalformedStanza => 1,
            Self::Unavailable => 2,
            Self::UnsupportedEnc => 3,
            Self::MalformedCiphertext => 4,
            Self::NoSession => 5,
            Self::NoSenderKey => 6,
            Self::UntrustedIdentity => 7,
            Self::MissingPreKey => 8,
            Self::BadAuthentication => 9,
            Self::Duplicate => 10,
            Self::TooFarAhead => 11,
            Self::UndecodablePlaintext => 12,
            Self::Other => 99,
        }
    }
}

/// A message that could not be read. Carries the id so the UI can show a
/// placeholder; never carries bytes from the message.
#[derive(Clone, PartialEq, Eq)]
pub struct DecryptFailed {
    pub kind: DecryptFailureKind,
    pub message_id: Option<String>,
    pub chat: Option<Jid>,
}

impl fmt::Debug for DecryptFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecryptFailed")
            .field("kind", &self.kind)
            .field("has_message_id", &self.message_id.is_some())
            .finish_non_exhaustive()
    }
}

/// A decoded incoming message.
#[derive(Clone, PartialEq, Eq)]
pub struct IncomingMessage {
    /// The conversation: a user JID without device, or the group JID.
    pub chat: Jid,
    /// The LightSpeed thread key this chat maps to (research notes §5:
    /// the JID's user part). `None` when the server is not one we map.
    pub thread_key: Option<String>,
    /// The sending device.
    pub sender: Jid,
    pub message_id: String,
    /// The stanza's `t`, Unix seconds, when it had one.
    pub timestamp: Option<u64>,
    /// Sent by one of our own other devices.
    pub from_me: bool,
    pub is_group: bool,
    /// Only the reference is retained. Original text is resolved in this thread on read.
    pub reply_to: Option<String>,
    /// Its sender sent it on from another chat.
    pub forwarded: bool,
    /// The pictures it was sent together with.
    pub set: Option<messenger_protocol::e2ee_message::PhotoSet>,
    /// The sender's disappearing message setting, as stated.
    pub ephemeral: Option<EphemeralSetting>,
    pub content: Content,
}

impl fmt::Debug for IncomingMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // JIDs and ids identify people and conversations; `content`'s own
        // `Debug` hides text, links and file names.
        f.debug_struct("IncomingMessage")
            .field("chat", &"<redacted>")
            .field("sender", &"<redacted>")
            .field("is_group", &self.is_group)
            .field("from_me", &self.from_me)
            .field("content", &self.content)
            .finish_non_exhaustive()
    }
}

/// Which marker of the offline backlog arrived.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfflineStage {
    /// `<ib><offline_preview …/>`: a count of what is queued.
    Preview { count: Option<u32> },
    /// `<ib><offline …/>`: the backlog is delivered.
    Complete { count: Option<u32> },
}

/// Why a client ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientClose {
    Connection(crate::connection::CloseReason),
    SetupTimeout,
    /// The device state could not be stored; nothing more is safe to do.
    Storage,
    /// [`crate::client::Client::close`] was called.
    Requested,
    /// The device was removed from the account.
    SignedOut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClientEvent {
    /// The connection moved to a new phase.
    Phase(crate::diagnostics::Phase),
    /// Open, prekeys checked, presence announced. Messages follow.
    Ready,
    PrekeysUploaded {
        count: u32,
    },
    PrekeyUploadFailed {
        code: Option<u32>,
    },
    KeepAliveTimeout {
        error_count: u32,
    },
    KeepAliveRestored,
    Offline(OfflineStage),
    /// Ephemeral signal for an incoming call alert, never an acceptance. `caller` is the sender's
    /// account id (0 when it is not numeric): the owner may map it to a conversation but must not
    /// store it. `answered` is true when the call ended because someone answered or rejected it,
    /// so it was not missed (an implementation choice from the stanza's tag and `reason`).
    Call { token: u64, offer: bool, video: bool, timestamp: u64, caller: u64, answered: bool },
    /// A call in an encrypted chat started or ended, by either side. Its acknowledgement does not
    /// wait for the owner.
    CallNotice(Box<crate::call_notice::CallNotice>),
    ChatActivity(crate::activity::ChatActivity),
    /// A group notice that states a change a chat shows a line for. Its acknowledgement
    /// does not wait for the owner.
    Group(Box<crate::group_notice::GroupNotice>),
    Message(Box<IncomingMessage>),
    DecryptFailed(DecryptFailed),
    /// Storage failed; the connection is being closed.
    StorageFailed,
    Closed {
        reason: ClientClose,
        /// What the owner should do next.
        action: Action,
        code: ErrorCode,
    },
}
