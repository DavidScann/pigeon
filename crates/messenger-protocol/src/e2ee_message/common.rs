//! Messages shared by several layers.
//!
//! Mirrors `WACommon.proto` (whatsmeow): `SubProtocol`, `MessageKey`,
//! `MessageText`, `Mention`.

use core::fmt;

use super::wire::{Reader, WireError};

/// `WACommon.SubProtocol { optional bytes payload = 1; optional int32 version = 2; }`
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct SubProtocolRef<'a> {
    pub payload: &'a [u8],
    pub version: Option<i32>,
}

impl fmt::Debug for SubProtocolRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SubProtocolRef")
            .field("payload_len", &self.payload.len())
            .field("version", &self.version)
            .finish()
    }
}

pub(crate) fn decode_sub_protocol<'a>(r: &mut Reader<'a>) -> Result<SubProtocolRef<'a>, WireError> {
    let mut out = SubProtocolRef { payload: &[], version: None };
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => out.payload = f.bytes()?,
            2 => out.version = Some(f.int32()?),
            _ => {}
        }
    }
    Ok(out)
}

/// Shows `Some(<redacted>)` / `None` instead of the value.
pub(crate) struct Redacted<'a, T>(pub &'a Option<T>);

impl<T> fmt::Debug for Redacted<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(_) => f.write_str("Some(<redacted>)"),
            None => f.write_str("None"),
        }
    }
}

/// `WACommon.MessageKey`: names a message in a chat (reaction, edit and revoke targets).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MessageKey {
    /// `remoteJID = 1`.
    pub remote_jid: Option<String>,
    /// `fromMe = 2`.
    pub from_me: Option<bool>,
    /// `ID = 3`: the target message id.
    pub id: Option<String>,
    /// `participant = 4`.
    pub participant: Option<String>,
}

impl fmt::Debug for MessageKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageKey")
            .field("remote_jid", &Redacted(&self.remote_jid))
            .field("from_me", &self.from_me)
            .field("id", &self.id)
            .field("participant", &Redacted(&self.participant))
            .finish()
    }
}

pub(crate) fn decode_message_key(r: &mut Reader<'_>) -> Result<MessageKey, WireError> {
    let mut out = MessageKey::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => out.remote_jid = Some(f.owned_string()?),
            2 => out.from_me = Some(f.boolean()?),
            3 => out.id = Some(f.owned_string()?),
            4 => out.participant = Some(f.owned_string()?),
            _ => {}
        }
    }
    Ok(out)
}

/// `WACommon.Mention`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Mention {
    /// `mentionedJID = 2`.
    pub jid: Option<String>,
    /// `offset = 3`.
    pub offset: u32,
    /// `length = 4`.
    pub length: u32,
}

impl fmt::Debug for Mention {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Mention")
            .field("jid", &Redacted(&self.jid))
            .field("offset", &self.offset)
            .field("length", &self.length)
            .finish()
    }
}

/// `WACommon.MessageText`. `Debug` hides the text and mentioned ids.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MessageText {
    /// `text = 1`.
    pub text: String,
    /// `mentionedJID = 2` (repeated).
    pub mentioned_jids: Vec<String>,
    /// `mentions = 4` (repeated). `commands = 3` is not decoded.
    pub mentions: Vec<Mention>,
}

impl MessageText {
    pub fn plain(text: impl Into<String>) -> Self {
        Self { text: text.into(), ..Self::default() }
    }
}

impl fmt::Debug for MessageText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageText")
            .field("text", &format_args!("<redacted {} bytes>", self.text.len()))
            .field("mentioned_jids", &self.mentioned_jids.len())
            .field("mentions", &self.mentions.len())
            .finish()
    }
}

pub(crate) fn decode_message_text(r: &mut Reader<'_>) -> Result<MessageText, WireError> {
    let mut out = MessageText::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => out.text = f.owned_string()?,
            2 => {
                r.check_repeated(2, out.mentioned_jids.len())?;
                out.mentioned_jids.push(f.owned_string()?);
            }
            4 => {
                r.check_repeated(4, out.mentions.len())?;
                let mut m = f.nested(r)?;
                out.mentions.push(decode_mention(&mut m)?);
            }
            _ => {}
        }
    }
    Ok(out)
}

fn decode_mention(r: &mut Reader<'_>) -> Result<Mention, WireError> {
    let mut out = Mention::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            2 => out.jid = Some(f.owned_string()?),
            3 => out.offset = f.uint32()?,
            4 => out.length = f.uint32()?,
            _ => {}
        }
    }
    Ok(out)
}
