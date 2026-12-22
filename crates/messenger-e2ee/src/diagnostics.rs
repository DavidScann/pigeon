//! What the client reports about itself, with nothing sensitive in it.
//!
//! [`Diagnostics`] holds phases, counters and error codes. There are no
//! JIDs, message ids, keys, tokens or message content in this module's
//! types, so they are safe to log, show in a status screen and attach to a
//! bug report.

use crate::connection::CloseReason;
use std::fmt;

/// Where the connection is in its life.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Created, nothing sent yet.
    Idle,
    /// The Noise handshake is under way.
    Handshaking,
    /// The handshake finished; waiting for `<success>`.
    Authenticating,
    /// Open; checking prekeys and announcing presence.
    SettingUp,
    /// Fully set up and receiving.
    Online,
    Closed,
}

/// What kind of thing went wrong, without any detail that could identify
/// content or a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Handshake,
    Certificate,
    /// `<failure reason=N>`; `detail` is `N`.
    ConnectFailure,
    /// `<stream:error code=N>`; `detail` is `N` when numeric.
    StreamError,
    Transport,
    Frame,
    Decode,
    KeepAlive,
    Timeout,
    Protocol,
    PrekeyUpload,
    Storage,
    /// A message could not be decrypted; `detail` is the failure kind's code.
    Decrypt,
    SignOut,
    /// A send request ended without a message on the wire; `detail` is
    /// [`crate::send::NotSentReason::code`].
    Send,
}

/// A compact error code: a kind and an optional number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorCode {
    pub kind: ErrorKind,
    pub detail: Option<u32>,
}

impl ErrorCode {
    pub const fn new(kind: ErrorKind) -> Self {
        Self { kind, detail: None }
    }

    pub const fn with_detail(kind: ErrorKind, detail: u32) -> Self {
        Self {
            kind,
            detail: Some(detail),
        }
    }

    pub fn from_close(reason: &CloseReason) -> Self {
        use crate::{failure::ConnectFailure as F, handshake::HandshakeError};
        match reason {
            CloseReason::ConnectFailure(failure) => {
                let code = match failure {
                    F::Generic => Some(400),
                    F::LoggedOut => Some(401),
                    F::TemporaryBan { .. } => Some(402),
                    F::Locked => Some(403),
                    F::ClientOutdated => Some(405),
                    F::Banned => Some(406),
                    F::BadUserAgent => Some(409),
                    F::CatExpired => Some(413),
                    F::CatInvalid => Some(414),
                    F::DeviceNotFound => Some(415),
                    F::ClientUnknown => Some(418),
                    F::InternalServerError => Some(500),
                    F::ServiceUnavailable => Some(503),
                    F::Other { reason, .. } => *reason,
                };
                Self {
                    kind: ErrorKind::ConnectFailure,
                    detail: code,
                }
            }
            CloseReason::StreamError(error) => {
                use crate::failure::StreamError as S;
                let code = match error {
                    S::Reconnect => Some(515),
                    S::DeviceRemoved => Some(401),
                    S::ServiceUnavailable => Some(503),
                    S::CatExpired => Some(413),
                    S::CatInvalid => Some(414),
                    S::Replaced => None,
                    S::Other { code, .. } => code.as_deref().and_then(|c| c.parse().ok()),
                };
                Self {
                    kind: ErrorKind::StreamError,
                    detail: code,
                }
            }
            CloseReason::Handshake(HandshakeError::Cert(_)) => Self::new(ErrorKind::Certificate),
            CloseReason::Handshake(_) | CloseReason::Transport(_) => {
                Self::new(ErrorKind::Handshake)
            }
            CloseReason::Frame(_) => Self::new(ErrorKind::Frame),
            CloseReason::Decode(_) => Self::new(ErrorKind::Decode),
            CloseReason::Protocol(_) => Self::new(ErrorKind::Protocol),
            CloseReason::HandshakeTimeout | CloseReason::AuthTimeout => {
                Self::new(ErrorKind::Timeout)
            }
            CloseReason::KeepAliveFailed => Self::new(ErrorKind::KeepAlive),
            CloseReason::TransportClosed { code } => Self {
                kind: ErrorKind::Transport,
                detail: code.map(u32::from),
            },
            CloseReason::Local => Self::new(ErrorKind::Transport),
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.detail {
            Some(detail) => write!(f, "{:?}:{detail}", self.kind),
            None => write!(f, "{:?}", self.kind),
        }
    }
}

/// Phases, counts and error codes. `Debug` is derived because there is
/// nothing to redact.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Diagnostics {
    phase: Option<Phase>,
    /// `<message>` stanzas received.
    pub stanzas_received: u32,
    /// Messages decrypted and decoded into events.
    pub messages_delivered: u32,
    /// Messages that could not be decrypted or decoded.
    pub decrypt_failures: u32,
    /// Messages skipped because their id was already processed.
    pub duplicates: u32,
    pub receipts_sent: u32,
    pub acks_sent: u32,
    pub prekeys_uploaded: u32,
    pub keepalive_misses: u32,
    pub connects: u32,
    /// Message stanzas handed to the transport (at most one per request).
    pub sends_transmitted: u32,
    pub sends_confirmed: u32,
    pub sends_rejected: u32,
    pub sends_unconfirmed: u32,
    pub sends_not_sent: u32,
    /// Unreadable messages we asked the sender for again.
    pub retries_asked: u32,
    /// Copies given to a device that could not read ours.
    pub resends: u32,
    pub last_error: Option<ErrorCode>,
}

impl Diagnostics {
    pub fn phase(&self) -> Phase {
        self.phase.unwrap_or(Phase::Idle)
    }

    pub(crate) fn set_phase(&mut self, phase: Phase) {
        self.phase = Some(phase);
    }

    pub(crate) fn fail(&mut self, code: ErrorCode) {
        self.last_error = Some(code);
    }
}
