//! Reading the owner's own encrypted message history with the owner's own recovery code.
//!
//! Offline only: bytes and parsed values go in, decrypted values come out. There is no
//! networking, storage, device registration or PIN handling here, and nothing links this
//! crate yet.
//!
//! The order of use is [`RecoveryKey::derive`] from the code, [`VirtualDevice::open`] on the
//! secrets the server holds for it, [`VirtualDevice::epochs`] and then [`Epochs::add_older`]
//! and [`Epochs::add_newer`] until the needed epochs are known, and [`open_record`].
//!
//! Sources: Meta's Labyrinth papers (2023-12-06, and version 1.1 of 2026-05) and the facts in
//! `orchestration/2026-12-20-daily-driver/reports/R27-encrypted-history-facts.md`. Field
//! numbers of `BackupMessage` are interoperability facts from whatsmeow's
//! `WAArmadilloBackupMessage.proto` and `WAArmadilloBackupCommon.proto` (MPL-2.0); the files
//! are not copied. **None of this has been checked against the real service.**
//!
//! Everything taken from the server is treated as hostile.

use core::fmt;

mod code;
mod copies;
mod device;
mod enrol;
mod envelope;
mod epoch;
mod message;
mod pin;
mod vault;
#[cfg(test)]
mod testing;
#[cfg(test)]
mod vector_tests;

pub use code::RecoveryKey;
pub use copies::{Copy, KeyMaker, MessageKey, SealedKey, open_copy};
pub use device::{EncryptedSecrets, VirtualDevice};
pub use enrol::{Enrolment, Member};
pub use epoch::{Epochs, MAX_EPOCHS, NewerEpoch, OlderEpoch};
pub use message::{
    EncryptionVersion, MAX_SUPPLEMENTS, Message, PersonReaction, Record, Stanza, Opened, Thread, assemble, open_record, open_stanza,
    open_unencrypted,
};
pub use pin::{PinKeys, PinLogin};
pub use vault::{answer_is_signed, recovery_code, vouched_for};

/// Why something could not be read. No variant carries any input, key or identifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// A length, encoding or structure is wrong, or a limit is exceeded.
    Malformed,
    /// Authentication failed: wrong key, wrong context or altered bytes.
    Decrypt,
    /// A fingerprint, epoch number, sender or time does not agree.
    Mismatch,
    /// A version this crate does not read.
    Unsupported,
    /// The PIN is not the one the vault was set with.
    WrongPin,
    /// The epoch is not among those known so far.
    UnknownEpoch,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "malformed history data",
            Self::Decrypt => "history data did not decrypt",
            Self::Mismatch => "history data does not agree with itself",
            Self::Unsupported => "unsupported history version",
            Self::WrongPin => "wrong PIN",
            Self::UnknownEpoch => "unknown history epoch",
        })
    }
}

impl std::error::Error for Error {}

/// Longest account, thread or epoch identifier accepted, in bytes.
const MAX_ID_LEN: usize = 64;

fn check_id(id: &str) -> Result<(), Error> {
    if id.is_empty() || id.len() > MAX_ID_LEN { Err(Error::Malformed) } else { Ok(()) }
}
