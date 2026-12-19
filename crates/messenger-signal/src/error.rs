//! Error type shared by every module in the crate.

use std::fmt;

/// Convenience alias.
pub type Result<T> = std::result::Result<T, SignalError>;

/// Everything that can go wrong in the session layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignalError {
    /// A public or private key was malformed, or a DH output was degenerate.
    InvalidKey(&'static str),
    /// An XEdDSA signature did not verify.
    InvalidSignature,
    /// A wire message could not be parsed.
    InvalidMessage(&'static str),
    /// The version byte of a message is not the one we speak.
    UnsupportedVersion(u8),
    /// The truncated HMAC of a `SignalMessage` did not match.
    InvalidMac,
    /// The message key for this counter was already used (replay) or evicted.
    DuplicateMessage,
    /// The counter jumps further ahead than the hard skip bound allows.
    TooFarAhead,
    /// No session exists for this address.
    NoSession,
    /// No sender key exists for this group, sender, or key id.
    NoSenderKey,
    /// The identity key for this address changed or is not trusted.
    UntrustedIdentity,
    /// A prekey or signed prekey referenced by a message is missing.
    MissingPreKey(&'static str),
    /// Decryption of the message body failed (padding, length).
    DecryptionFailed,
    /// Persisted session state could not be read.
    Serialization(String),
    /// Internal invariant broken (a bug or corrupt state).
    InvalidState(&'static str),
}

impl fmt::Display for SignalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey(m) => write!(f, "invalid key: {m}"),
            Self::InvalidSignature => f.write_str("invalid signature"),
            Self::InvalidMessage(m) => write!(f, "invalid message: {m}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported message version byte {v:#04x}"),
            Self::InvalidMac => f.write_str("message authentication failed"),
            Self::DuplicateMessage => f.write_str("duplicate or already-consumed message"),
            Self::TooFarAhead => f.write_str("message counter too far ahead"),
            Self::NoSession => f.write_str("no session for address"),
            Self::NoSenderKey => f.write_str("no sender key for group, sender or key id"),
            Self::UntrustedIdentity => f.write_str("untrusted identity key"),
            Self::MissingPreKey(m) => write!(f, "missing prekey: {m}"),
            Self::DecryptionFailed => f.write_str("message decryption failed"),
            Self::Serialization(m) => write!(f, "serialization: {m}"),
            Self::InvalidState(m) => write!(f, "invalid session state: {m}"),
        }
    }
}

impl std::error::Error for SignalError {}
