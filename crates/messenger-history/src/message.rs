//! Messages the owner's own devices wrote to the mailbox, with their reactions, edits and
//! unsends.
//!
//! Sender-written copies are opened in [`crate::copies`]. Not read: the older MIME-like echo
//! documents.

use core::fmt;

use messenger_protocol::e2ee_message::application::ApplicationMeta;
use messenger_protocol::e2ee_message::wire::{Limits, Reader};
use messenger_protocol::e2ee_message::{Content, DecodeError, decode_application_content};
use messenger_signal::kdf::hkdf_sha256;
use zeroize::Zeroizing;

use crate::envelope;
use crate::epoch::Epochs;
use crate::{Error, check_id};

/// Most reactions, edits and unsends read for one message (implementation choice).
pub const MAX_SUPPLEMENTS: usize = 1024;
/// Longest message ID accepted, in bytes.
const MAX_MESSAGE_ID: usize = 256;

/// How the message key is derived from the epoch root.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncryptionVersion {
    V0,
    V2,
    V3,
    V4,
}

impl EncryptionVersion {
    /// From the record's `encryption_version` text.
    pub fn from_name(name: &str) -> Result<Self, Error> {
        match name {
            "" | "UNKNOWN" => Ok(Self::V0),
            "ENCRYPTION_KDF_WITH_VERSION" => Ok(Self::V2),
            "ENCRYPTION_KDF_WITH_NULL_SALT" => Ok(Self::V3),
            "ENCRYPTION_KDF_WITH_NULL_SALT_DF_CANARY" => Ok(Self::V4),
            _ => Err(Error::Unsupported),
        }
    }
}

/// One encrypted `BackupMessage` of a record, with what the record says about it.
pub struct Stanza<'a> {
    pub epoch_id: &'a str,
    /// The record's `epoch_anon_id`.
    pub sequence: u64,
    pub version: EncryptionVersion,
    /// `protobuf_timestamp_ms`.
    pub timestamp_ms: u64,
    pub ciphertext: &'a [u8],
}

/// The conversation the records were asked for.
pub struct Thread<'a> {
    pub owner_id: &'a str,
    /// The other person's account ID in a one-to-one chat, the group's ID in a group.
    pub id: &'a str,
    pub is_group: bool,
}

/// One message and its supplements.
pub struct Record<'a> {
    pub message: Stanza<'a>,
    pub supplements: &'a [Stanza<'a>],
}

/// A person's current reaction.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonReaction {
    pub sender_id: String,
    pub emoji: String,
}

/// A restored message. `Debug` shows no identifier or content.
#[derive(PartialEq, Eq)]
pub struct Message {
    pub sender_id: String,
    pub message_id: String,
    pub timestamp_ms: u64,
    /// `None` once the sender unsent it. An edit replaces it.
    pub content: Option<Content>,
    pub application: ApplicationMeta,
    pub edited: bool,
    pub reactions: Vec<PersonReaction>,
    /// Supplements that were not applied because they did not decrypt, did not parse, did not
    /// fit their record or came from someone else than the sender. One of them may have been
    /// an unsend.
    pub refused: usize,
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Message")
            .field("unsent", &self.content.is_none())
            .field("edited", &self.edited)
            .field("reactions", &self.reactions.len())
            .field("refused", &self.refused)
            .finish_non_exhaustive()
    }
}

/// A decrypted `BackupMessage`, whichever way it was stored.
pub struct Opened {
    pub(crate) sender_id: String,
    pub(crate) message_id: String,
    pub(crate) timestamp_ms: u64,
    /// The `MessageApplication` bytes. `None` for an event, an admin note or a transformed
    /// message, which are not read.
    pub(crate) application: Option<Zeroizing<Vec<u8>>>,
}

impl Epochs {
    /// The key name of a supplement, from its `sk_ciphertext`.
    pub fn supplement_key_name(
        &self,
        epoch_id: &str,
        sequence: u64,
        sk_ciphertext: &[u8],
    ) -> Result<Zeroizing<Vec<u8>>, Error> {
        let mut key = Zeroizing::new([0u8; 32]);
        hkdf_sha256(
            Some(&[0; 10]),
            self.root(epoch_id, sequence)?,
            b"kdf_info:mailbox_root_key_v2>supplemental_enc_key",
            &mut *key,
        )
        .map_err(|_| Error::Malformed)?;
        envelope::open(&key, b"supplemental_enc_aad", sk_ciphertext)
    }
}

pub(crate) fn message_key(
    root: &[u8; 32],
    sequence: u64,
    version: EncryptionVersion,
    thread_id: &str,
) -> Result<Zeroizing<[u8; 32]>, Error> {
    let base = format!("message_key_in_epoch_{sequence}");
    let (salt, info) = match version {
        EncryptionVersion::V0 => (Some(thread_id.as_bytes()), base),
        // The 2023 paper prints this without the underscore before "cipher".
        EncryptionVersion::V2 => (Some(thread_id.as_bytes()), format!("{base}_cipher_version_2")),
        EncryptionVersion::V3 => (None, format!("{base}_cipher_version_3_thread_{thread_id}")),
        EncryptionVersion::V4 => (None, format!("{base}_cipher_version_4_thread_{thread_id}")),
    };
    let mut key = Zeroizing::new([0; 32]);
    hkdf_sha256(salt, root, info.as_bytes(), &mut *key).map_err(|_| Error::Malformed)?;
    Ok(key)
}

impl Opened {
    /// Its writer must be in the chat. In a one-to-one chat only its two people can have written.
    pub(crate) fn check(&self, thread: &Thread<'_>) -> Result<(), Error> {
        let stranger = !thread.is_group && self.sender_id != thread.owner_id && self.sender_id != thread.id;
        if stranger { Err(Error::Stranger) } else { Ok(()) }
    }

    /// With the record's time. The one inside can differ, and Messenger goes by the record.
    fn at(mut self, thread: &Thread<'_>, timestamp_ms: u64) -> Result<Self, Error> {
        self.check(thread)?;
        self.timestamp_ms = timestamp_ms;
        Ok(self)
    }
}

/// A record the mailbox holds unencrypted.
pub fn open_unencrypted(thread: &Thread<'_>, timestamp_ms: u64, bytes: &[u8]) -> Result<Opened, Error> {
    parse_backup(bytes)?.at(thread, timestamp_ms)
}

/// Decrypt one stanza and check that what is inside fits the chat.
pub fn open_stanza(epochs: &Epochs, thread: &Thread<'_>, stanza: &Stanza<'_>) -> Result<Opened, Error> {
    let root = epochs.root(stanza.epoch_id, stanza.sequence)?;
    let key = message_key(root, stanza.sequence, stanza.version, thread.id)?;
    let aad = format!("message_thread_{}", thread.id);
    parse_backup(&envelope::open(&key, aad.as_bytes(), stanza.ciphertext)?)?.at(thread, stanza.timestamp_ms)
}

pub(crate) fn parse_backup(bytes: &[u8]) -> Result<Opened, Error> {
    let bad = |_| Error::Malformed;
    let mut reader = Reader::new(bytes, Limits::default()).map_err(bad)?;
    let (mut metadata, mut payload) = (None, None);
    while let Some(field) = reader.next_field().map_err(bad)? {
        match field.number {
            1 => set_once(&mut metadata, field.nested(&reader).map_err(bad)?)?,
            2 => set_once(&mut payload, Some(Zeroizing::new(field.bytes().map_err(bad)?.to_vec())))?,
            5..=7 => set_once(&mut payload, None)?,
            _ => {}
        }
    }
    let mut metadata = metadata.ok_or(Error::Malformed)?;
    let application = payload.ok_or(Error::Malformed)?;
    let (mut sender_id, mut message_id, mut timestamp) = (None, None, None);
    while let Some(field) = metadata.next_field().map_err(bad)? {
        match field.number {
            1 => set_once(&mut sender_id, field.string().map_err(bad)?)?,
            2 => set_once(&mut message_id, field.string().map_err(bad)?)?,
            3 => set_once(&mut timestamp, field.int64().map_err(bad)?)?,
            _ => {}
        }
    }
    let sender_id = sender_id.ok_or(Error::Malformed)?;
    let message_id = message_id.ok_or(Error::Malformed)?;
    check_id(sender_id)?;
    if message_id.is_empty() || message_id.len() > MAX_MESSAGE_ID {
        return Err(Error::Malformed);
    }
    Ok(Opened {
        sender_id: sender_id.to_owned(),
        message_id: message_id.to_owned(),
        timestamp_ms: timestamp.and_then(|t| u64::try_from(t).ok()).ok_or(Error::Malformed)?,
        application,
    })
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), Error> {
    if slot.replace(value).is_some() { Err(Error::Malformed) } else { Ok(()) }
}

pub(crate) fn decode(application: &[u8]) -> Result<(ApplicationMeta, Content), Error> {
    decode_application_content(application).map_err(|error| match error {
        DecodeError::UnsupportedVersion { .. } => Error::Unsupported,
        _ => Error::Malformed,
    })
}

/// Decrypt a message and apply its supplements: the latest reaction of each person (an empty
/// one removes it), the latest edit and any unsend, the last two only from the sender.
///
/// A supplement that cannot be applied is counted in [`Message::refused`]; one in an epoch
/// not yet known fails the whole record with [`Error::UnknownEpoch`], so that the caller can
/// add the epoch and try again.
pub fn open_record(epochs: &Epochs, thread: &Thread<'_>, record: &Record<'_>) -> Result<Message, Error> {
    check_id(thread.owner_id)?;
    check_id(thread.id)?;
    if record.supplements.len() > MAX_SUPPLEMENTS {
        return Err(Error::Malformed);
    }
    let parent = open_stanza(epochs, thread, &record.message)?;
    assemble(parent, record.supplements.iter().map(|stanza| open_stanza(epochs, thread, stanza)))
}

/// A message from its opened parts, by the rules of [`open_record`].
pub fn assemble(
    parent: Opened,
    supplements: impl IntoIterator<Item = Result<Opened, Error>>,
) -> Result<Message, Error> {
    let (application, content) = match &parent.application {
        Some(bytes) => decode(bytes)?,
        None => (ApplicationMeta::default(), Content::Unsupported("backup")),
    };
    let mut message = Message {
        sender_id: parent.sender_id,
        message_id: parent.message_id,
        timestamp_ms: parent.timestamp_ms,
        content: Some(content),
        application,
        edited: false,
        reactions: Vec::new(),
        refused: 0,
    };

    let mut changes = Vec::new();
    for opened in supplements {
        let opened = opened.and_then(|backup| {
            let content = backup.application.as_ref().map(|bytes| decode(bytes)).transpose()?;
            Ok((backup.timestamp_ms, backup.sender_id, content))
        });
        match opened {
            Ok((time, sender, Some((_, content)))) => changes.push((time, sender, content)),
            Ok((_, _, None)) => {}
            Err(Error::UnknownEpoch) => return Err(Error::UnknownEpoch),
            Err(_) => message.refused += 1,
        }
    }
    // Stable, so of two with the same time the one listed last wins.
    changes.sort_by_key(|(time, _, _)| *time);

    let mut unsent = false;
    for (_, sender, change) in changes {
        let own = sender == message.sender_id;
        match change {
            Content::Reaction(reaction) => {
                message.reactions.retain(|r| r.sender_id != sender);
                if !reaction.emoji.is_empty() {
                    message.reactions.push(PersonReaction { sender_id: sender, emoji: reaction.emoji });
                }
            }
            Content::Edit(edit) => {
                let text = matches!(message.content, Some(Content::Text(_) | Content::ExtendedText(_)));
                if own && text {
                    message.content = Some(Content::Text(edit.new_text));
                    message.edited = true;
                } else {
                    message.refused += 1;
                }
            }
            Content::Revoke(_) if own => unsent = true,
            Content::Revoke(_) => message.refused += 1,
            _ => {}
        }
    }
    if unsent {
        message.content = None;
        message.application = ApplicationMeta::default();
        message.edited = false;
        message.reactions.clear();
    }
    Ok(message)
}
