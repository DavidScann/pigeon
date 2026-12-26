//! Encode a plain text message through the same layers, for sending.
//!
//! Field numbers mirror the decode side (see [`super::transport`],
//! [`super::application`], [`super::content`]); the layering follows the
//! notes §4.2 and §4.5:
//!
//! 1. `ConsumerApplication{ payload.content.messageText{ text } }`, wrapped in
//!    `SubProtocol{ payload, version = 1 }`.
//! 2. `MessageApplication{ payload.subProtocol{ futureProof = PLACEHOLDER, consumerMessage },
//!    metadata{ frankingKey = 32 random bytes, frankingVersion = 0 } }`.
//!    The same bytes go to every device, and the franking tag is an HMAC-SHA256
//!    over them, computed by the caller.
//! 3. `MessageTransport{ payload{ applicationPayload{ payload, version = 2 },
//!    futureProof = PLACEHOLDER }, protocol.integral{ padding, DSM } }`, built per
//!    target device. `DSM` is set only for the sender's own other devices.
//!
//! Padding is `n` bytes, each equal to `n`, with `n` random in 1..=15.

use super::EphemeralSetting;
use core::fmt;

use rand::{Rng, RngCore};

use super::decode::{APPLICATION_PAYLOAD_VERSION, CONSUMER_APPLICATION_VERSION};
use super::share::ARMADILLO_APPLICATION_VERSION;
use super::sync::SyncAction;
use super::wire::Writer;
use crate::mention::{self, Mention};

/// `FutureProofBehavior.PLACEHOLDER` (`WACommon.proto`).
const FUTURE_PROOF_PLACEHOLDER: i32 = 0;

/// Length of `Metadata.frankingKey`.
pub const FRANKING_KEY_LEN: usize = 32;
/// Largest text this encoder accepts, in UTF-8 bytes.
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
/// Largest reaction emoji this encoder accepts, in UTF-8 bytes.
pub const MAX_REACTION_BYTES: usize = 64;
/// Longest disappearing setting the web client sends: 90 days.
pub const MAX_TIMER_SECS: u32 = 90 * 24 * 60 * 60;
/// Padding length bounds (inclusive).
pub const MIN_PADDING_LEN: usize = 1;
pub const MAX_PADDING_LEN: usize = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EncodeError {
    EmptyText,
    TextTooLong { len: usize, max: usize },
    /// Padding must be 1..=15 bytes.
    InvalidPaddingLen(usize),
    EmptyDestination,
    /// A reaction must name the message it reacts to.
    EmptyTarget,
    /// A reaction emoji is longer than [`MAX_REACTION_BYTES`].
    ReactionTooLong { len: usize, max: usize },
    UnsupportedCaption,
    /// A mention span does not fit the text, or names no one person.
    InvalidMention,
    /// A disappearing setting longer than [`MAX_TIMER_SECS`].
    TimerTooLong { secs: u32 },
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyText => write!(f, "message text is empty"),
            Self::TextTooLong { len, max } => write!(f, "message text of {len} bytes exceeds {max}"),
            Self::InvalidPaddingLen(n) => write!(f, "padding length {n} is outside 1..=15"),
            Self::EmptyDestination => write!(f, "device-sent destination is empty"),
            Self::EmptyTarget => write!(f, "message target is missing or invalid"),
            Self::ReactionTooLong { len, max } => write!(f, "reaction of {len} bytes exceeds {max}"),
            Self::UnsupportedCaption => write!(f, "this attachment does not support a caption"),
            Self::InvalidMention => write!(f, "a mention does not match the text"),
            Self::TimerTooLong { secs } => write!(f, "disappearing setting of {secs} seconds is too long"),
        }
    }
}

impl std::error::Error for EncodeError {}

// Every content encoder below takes `timer`, the chat's disappearing setting to state beside the
// content. `None` adds nothing. Reactions, edits and unsends never state one.

/// Build the `MessageApplication` bytes for a text message.
pub fn encode_text_application(text: &str, franking_key: &[u8; FRANKING_KEY_LEN], timer: Option<&EphemeralSetting>)
    -> Result<Vec<u8>, EncodeError> {
    text_application(text, &[], None, franking_key, timer, false)
}

/// A link with its card, or a reply that is one, in the form Messenger's Android app sends (read
/// from its own messages on 2026-12-26): `Armadillo.payload (1).content (1).extendedContentMessage (4)`
/// with `targetType = 2` of a link, `xmaLayoutType = 6` 0, one button `ctas = 7` that opens
/// `nativeURL = 4`, `previews = 8` of version 2, `titleText = 9`, `subtitleText = 10`, no overlay
/// glyph (16) and `messageText = 20`, empty when the link is all there is. It does not show a
/// link sent as `extendedTextMessage` at all.
pub fn encode_link_application(card: &super::Share, reply: Option<(&str, &str)>, franking_key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    const OPEN_NATIVE: i32 = 11;
    const NO_GLYPH: i32 = 5;
    const PREVIEW_VERSION: i32 = 2;
    let quoted = reply.map(|(stanza_id, sender)| quoted_key(stanza_id, sender)).transpose()?;
    let text = card.message_text.as_deref().unwrap_or_default();
    if let Some(story) = &card.story {
        // As Messenger quotes a story: `associatedMessage = 1` is the answer, a whole message, with
        // `sentWithMessageID = 19`; `targetID = 4`, `targetExpiringAtSec = 5`, no title. Seen live on
        // 2026-12-26: Messenger drops a card without `xmaLayoutType = 6`, and says nothing of it.
        let mut said = Writer::new();
        said.bytes(1, &text_application(text, &[], None, franking_key, timer, false)?).int32(2, 1);
        let mut button = Writer::new();
        button.int32(1, OPEN_NATIVE);
        if let Some(url) = card.actions.first().and_then(|(native, _)| native.as_deref()) { button.string(4, url); }
        let mut share = Writer::new();
        share.message(1, &said).int32(2, super::share::STORY_REPLY).string(4, &story.card)
            .uint64(5, u64::try_from(story.expires).unwrap_or_default()).int32(6, 0).message(7, &button);
        if let Some(preview) = &card.preview {
            let mut sub = Writer::new();
            sub.bytes(1, preview).int32(2, PREVIEW_VERSION);
            share.message(8, &sub);
        }
        share.int32(16, NO_GLYPH).string(19, &story.sent_with);
        return Ok(armadillo_content(4, &share, franking_key, timer, quoted.as_ref()));
    }
    let (Some(url), Some(title)) = (card.actions.first().and_then(|(native, _)| native.as_deref()), card.title.as_deref())
        else { return Err(EncodeError::EmptyText) };
    if text.len() > MAX_TEXT_BYTES {
        return Err(EncodeError::TextTooLong { len: text.len(), max: MAX_TEXT_BYTES });
    }
    let mut button = Writer::new();
    button.int32(1, OPEN_NATIVE).string(4, url);
    let mut share = Writer::new();
    share.int32(2, super::share::EXTERNAL_LINK).int32(6, 0).message(7, &button);
    if let Some(preview) = &card.preview {
        let mut sub = Writer::new();
        sub.bytes(1, preview).int32(2, PREVIEW_VERSION);
        share.message(8, &sub);
    }
    share.string(9, title);
    if let Some(subtitle) = &card.subtitle { share.string(10, subtitle); }
    share.int32(16, NO_GLYPH);
    share.string(20, text);
    Ok(armadillo_content(4, &share, franking_key, timer, quoted.as_ref()))
}

/// [`encode_text_application`] for a text passed on from another message.
pub fn encode_forwarded_text(text: &str, franking_key: &[u8; FRANKING_KEY_LEN], timer: Option<&EphemeralSetting>)
    -> Result<Vec<u8>, EncodeError> {
    text_application(text, &[], None, franking_key, timer, true)
}

/// Where the sender is now, in the share form a working public client sends:
/// `Armadillo.payload (1).content (1).extendedContentMessage (4)` with `targetType = 2`
/// (2003, `MSG_LOCATION_SHARING_V2`) and one button `ctas = 7` of `buttonType = 1`
/// (11, `OPEN_NATIVE`) whose `nativeURL = 4` states the point. Unverified against a live
/// account.
pub fn encode_location_application(point: super::Point, franking_key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>, reply: Option<(&str, &str)>) -> Result<Vec<u8>, EncodeError> {
    let quoted = reply.map(|(stanza_id, sender)| quoted_key(stanza_id, sender)).transpose()?;
    const LOCATION: i32 = 2003;
    const OPEN_NATIVE: i32 = 11;
    let mut button = Writer::new();
    button.int32(1, OPEN_NATIVE).string(4, &point.link());
    let mut share = Writer::new();
    share.int32(2, LOCATION).message(7, &button);
    let mut content = Writer::new();
    content.message(4, &share);
    let mut payload = Writer::new();
    payload.message(1, &content);
    let mut armadillo = Writer::new();
    armadillo.message(1, &payload);
    // `SubProtocolPayload.armadillo = 7`.
    Ok(envelope(7, armadillo.as_slice(), ARMADILLO_APPLICATION_VERSION, franking_key, quoted.as_ref(), timer, false, None))
}

/// A one-to-one reply carries a stanza ID and the quoted sender's bare
/// Messenger JID. No copy of the original text is included.
pub fn encode_reply_application(text: &str, stanza_id: &str, sender: &str, franking_key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    text_application(text, &[], Some(&quoted_key(stanza_id, sender)?), franking_key, timer, false)
}

/// A group text or reply with "@Name" spans. The text keeps the readable names; each span travels
/// both as `Mention { mentionType = 1 (PROFILE), mentionedJID = 2, offset = 3, length = 4 }` in
/// UTF-16 units and in `mentionedJID`. Public clients name a member as `<id>@msgr`. Whether
/// Messenger highlights this form has not been checked live. Without spans the bytes are those of
/// [`encode_text_application`] or [`encode_reply_application`].
pub fn encode_mention_application(text: &str, mentions: &[Mention], reply: Option<(&str, &str)>,
    franking_key: &[u8; FRANKING_KEY_LEN], timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    if !mention::fits(text, mentions) || mentions.iter().any(|m| m.everyone) {
        return Err(EncodeError::InvalidMention);
    }
    let quoted = reply.map(|(stanza_id, sender)| quoted_key(stanza_id, sender)).transpose()?;
    text_application(text, mentions, quoted.as_ref(), franking_key, timer, false)
}

fn quoted_key(stanza_id: &str, sender: &str) -> Result<Writer, EncodeError> {
    if stanza_id.trim().is_empty() || stanza_id.len() > 512 || stanza_id.chars().any(char::is_control)
        || sender.len()>20 || !sender.bytes().all(|b| b.is_ascii_digit()) || sender.parse::<u64>().map_or(true, |n|n==0) {
        return Err(EncodeError::EmptyTarget);
    }
    let mut quoted = Writer::new();
    quoted.string(1, stanza_id).string(3, &format!("{sender}@msgr"));
    Ok(quoted)
}

fn text_application(text: &str, mentions: &[Mention], quote: Option<&Writer>, franking_key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>, forwarded: bool) -> Result<Vec<u8>, EncodeError> {
    if text.is_empty() {
        return Err(EncodeError::EmptyText);
    }
    if text.len() > MAX_TEXT_BYTES {
        return Err(EncodeError::TextTooLong { len: text.len(), max: MAX_TEXT_BYTES });
    }

    // WAConsumerApplication.ConsumerApplication.payload(1).content(1).messageText(1).text(1)
    let mut message_text = Writer::new();
    message_text.string(1, text);
    for mention in mentions {
        message_text.string(2, &format!("{}@msgr", mention.id));
    }
    for mention in mentions {
        let mut span = Writer::new();
        span.int32(1, 0).string(2, &format!("{}@msgr", mention.id))
            .uint64(3, u64::from(mention.offset)).uint64(4, u64::from(mention.length));
        message_text.message(4, &span);
    }
    let mut content = Writer::new();
    content.message(1, &message_text);
    let mut payload = Writer::new();
    payload.message(1, &content);
    encode_payload(&payload, franking_key, quote, timer, forwarded, None)
}

/// Encode one uploaded attachment through the same application and franking envelope.
pub fn encode_media_application(media: &super::MediaStub, key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    media_application(media, key, timer, false, None)
}

/// [`encode_media_application`] as a reply, quoting as [`encode_reply_application`] does.
pub fn encode_media_reply(media: &super::MediaStub, stanza_id: &str, sender: &str, key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    media_application(media, key, timer, false, Some(&quoted_key(stanza_id, sender)?))
}

/// [`encode_media_application`] for a file passed on from another message. Never a view-once one.
pub fn encode_forwarded_media(media: &super::MediaStub, key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    if media.view_once { return Err(EncodeError::EmptyText); }
    media_application(media, key, timer, true, None)
}

fn media_application(media: &super::MediaStub, key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>, forwarded: bool, quote: Option<&Writer>) -> Result<Vec<u8>, EncodeError> {
    use super::MediaKind::*;
    if media.view_once {
        return encode_view_once(media, key, timer, quote);
    }
    let field = match media.kind {
        Some(Image) => 2, Some(Document) => 7, Some(Audio) => 8, Some(Video) => 9, Some(Sticker) => 12,
        None => return Err(EncodeError::EmptyText),
    };
    let mut sub = Writer::new();
    sub.bytes(1, &media.transport_payload).int32(2, media.transport_version.unwrap_or(1));
    let mut body = Writer::new();
    body.message(1, &sub);
    // ImageMessage and VideoMessage field 2 is a nested MessageText.
    // Document and audio use the same field number for different data.
    if let Some(caption) = &media.caption {
        if !matches!(field, 2 | 9) { return Err(EncodeError::UnsupportedCaption); }
        if caption.text.len() > MAX_TEXT_BYTES {
            return Err(EncodeError::TextTooLong { len: caption.text.len(), max: MAX_TEXT_BYTES });
        }
        if !caption.text.is_empty() {
            let mut text = Writer::new();
            text.string(1, &caption.text);
            body.message(2, &text);
        }
    }
    if field == 7 {
        if let Some(name) = &media.file_name { body.string(2, name); }
    }
    if field == 8 { body.boolean(2, media.voice_note.unwrap_or(false)); }
    let mut content = Writer::new();
    content.message(field, &body);
    encode_payload(Writer::new().message(1, &content), key, quote, timer, forwarded, media.set.as_ref())
}

/// A picture or video to be opened once: `ravenMessageMsgr (14)` with `ephemeralType = 1` 0 and
/// the same transport as an ordinary one. It carries no caption. Unverified against a live account.
fn encode_view_once(media: &super::MediaStub, key: &[u8; FRANKING_KEY_LEN], timer: Option<&EphemeralSetting>,
    quote: Option<&Writer>)
    -> Result<Vec<u8>, EncodeError> {
    let field = match media.kind {
        Some(super::MediaKind::Image) => 2,
        Some(super::MediaKind::Video) => 3,
        _ => return Err(EncodeError::EmptyText),
    };
    if media.caption.as_ref().is_some_and(|caption| !caption.text.is_empty()) {
        return Err(EncodeError::UnsupportedCaption);
    }
    let mut sub = Writer::new();
    sub.bytes(1, &media.transport_payload).int32(2, media.transport_version.unwrap_or(1));
    let mut raven = Writer::new();
    raven.int32(1, 0).message(field, &sub);
    Ok(armadillo_content(14, &raven, key, timer, quote))
}

/// Tells the sender of a view-once picture or video that it was opened:
/// `ravenActionNotifMessage (6) { key = 1, actionTimestamp = 2, actionType = 3 }`, 0 for played.
/// Unverified against a live account.
pub fn encode_played_application(key: &super::common::MessageKey, at_ms: u64,
    franking_key: &[u8; FRANKING_KEY_LEN]) -> Result<Vec<u8>, EncodeError> {
    if key.id.as_deref().is_none_or(str::is_empty) {
        return Err(EncodeError::EmptyTarget);
    }
    let mut notice = Writer::new();
    notice.message(1, &encode_message_key(key)).uint64(2, at_ms).int32(3, 0);
    Ok(armadillo_content(6, &notice, franking_key, None, None))
}

/// `Armadillo.payload.content.bumpExistingMessage (11)`: only the key of the message brought up.
pub fn encode_bump_application(key: &super::common::MessageKey, franking_key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    if key.id.as_deref().is_none_or(str::is_empty) {
        return Err(EncodeError::EmptyTarget);
    }
    let mut bump = Writer::new();
    bump.message(1, &encode_message_key(key));
    Ok(armadillo_content(11, &bump, franking_key, timer, None))
}

/// An answer to a note: `noteReplyMessage (13) { noteText = 2, noteTimestampMS = 3, textContent = 4 }`,
/// where the time is when the note ends. The page leaves the note's ID (1) out.
pub fn encode_note_reply_application(text: &str, note: &str, ends_ms: u64, franking_key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>) -> Result<Vec<u8>, EncodeError> {
    if text.is_empty() { return Err(EncodeError::EmptyText); }
    if text.len().max(note.len()) > MAX_TEXT_BYTES {
        return Err(EncodeError::TextTooLong { len: text.len().max(note.len()), max: MAX_TEXT_BYTES });
    }
    let (mut quoted, mut own, mut reply) = (Writer::new(), Writer::new(), Writer::new());
    quoted.string(1, note);
    own.string(1, text);
    reply.message(2, &quoted).uint64(3, ends_ms).message(4, &own);
    Ok(armadillo_content(13, &reply, franking_key, timer, None))
}

/// One member of `Armadillo.payload (1).content (1)` in its envelope.
fn armadillo_content(field: u32, body: &Writer, franking_key: &[u8; FRANKING_KEY_LEN],
    timer: Option<&EphemeralSetting>, quote: Option<&Writer>) -> Vec<u8> {
    let mut content = Writer::new();
    content.message(field, body);
    let mut payload = Writer::new();
    payload.message(1, &content);
    let mut armadillo = Writer::new();
    armadillo.message(1, &payload);
    // `SubProtocolPayload.armadillo = 7`.
    envelope(7, armadillo.as_slice(), ARMADILLO_APPLICATION_VERSION, franking_key, quote, timer, false, None)
}

/// Encode a reaction through the same application and franking envelope.
///
/// `ReactionMessage { key = 1 { remoteJID = 1, fromMe = 2, ID = 3, participant = 4 }, text = 2,
/// senderTimestampMS = 4 }` is `Content.reactionMessage` (16), the member the receive side decodes.
/// An empty emoji removes the sender's reaction. The key must carry the target id.
pub fn encode_reaction_application(reaction: &super::Reaction, franking_key: &[u8; FRANKING_KEY_LEN]) -> Result<Vec<u8>, EncodeError> {
    if reaction.key.id.as_deref().is_none_or(str::is_empty) {
        return Err(EncodeError::EmptyTarget);
    }
    if reaction.emoji.len() > MAX_REACTION_BYTES {
        return Err(EncodeError::ReactionTooLong { len: reaction.emoji.len(), max: MAX_REACTION_BYTES });
    }
    let mut key = Writer::new();
    if let Some(jid) = &reaction.key.remote_jid { key.string(1, jid); }
    if let Some(from_me) = reaction.key.from_me { key.boolean(2, from_me); }
    if let Some(id) = &reaction.key.id { key.string(3, id); }
    if let Some(participant) = &reaction.key.participant { key.string(4, participant); }
    let mut body = Writer::new();
    body.message(1, &key).string(2, &reaction.emoji);
    if let Some(at) = reaction.sender_timestamp_ms { body.uint64(4, at as u64); }
    let mut content = Writer::new();
    content.message(16, &body);
    encode_content(&content, franking_key, None)
}

/// Encode an edit through the same application and franking envelope.
///
/// `EditMessage { key = 1 { remoteJID = 1, fromMe = 2, ID = 3, participant = 4 }, message = 2
/// (MessageText), timestampMS = 3 }` is `Content.editMessage` (19), the member the receive side
/// decodes. The key must carry the target message id; `new_text` is the replacement text. Mentions
/// are not carried: an edit replaces the text only.
pub fn encode_edit_application(edit: &super::Edit, franking_key: &[u8; FRANKING_KEY_LEN]) -> Result<Vec<u8>, EncodeError> {
    if edit.key.id.as_deref().is_none_or(str::is_empty) {
        return Err(EncodeError::EmptyTarget);
    }
    if edit.new_text.text.is_empty() {
        return Err(EncodeError::EmptyText);
    }
    if edit.new_text.text.len() > MAX_TEXT_BYTES {
        return Err(EncodeError::TextTooLong { len: edit.new_text.text.len(), max: MAX_TEXT_BYTES });
    }
    let mut body = Writer::new();
    body.message(1, &encode_message_key(&edit.key));
    let mut text = Writer::new();
    text.string(1, &edit.new_text.text);
    body.message(2, &text);
    if let Some(at) = edit.timestamp_ms { body.uint64(3, at as u64); }
    let mut content = Writer::new();
    content.message(19, &body);
    encode_content(&content, franking_key, None)
}

/// Encode an unsend (revoke) through the same application and franking envelope.
///
/// `ApplicationData.revoke (1)` → `RevokeMessage { key = 1 }` is the `Payload.applicationData` (2)
/// branch — a sibling of `Content`, not a member of it — which is why this does not go through
/// [`encode_content`]. The key must carry the target message id.
pub fn encode_revoke_application(revoke: &super::Revoke, franking_key: &[u8; FRANKING_KEY_LEN]) -> Result<Vec<u8>, EncodeError> {
    if revoke.key.id.as_deref().is_none_or(str::is_empty) {
        return Err(EncodeError::EmptyTarget);
    }
    let mut revoke_msg = Writer::new();
    revoke_msg.message(1, &encode_message_key(&revoke.key));
    let mut app_data = Writer::new();
    app_data.message(1, &revoke_msg);
    let mut payload = Writer::new();
    payload.message(2, &app_data);
    encode_payload(&payload, franking_key, None, None, false, None)
}

/// A change of the chat's disappearing setting, 0 for off: `MessageApplication` with metadata and
/// no payload at all, in the form the web client sends (`SendMsgArgsToProtobuf`):
/// `chatEphemeralSetting { ephemeralExpiration = 2, isEphemeralSettingReset = 4 (false) }` without
/// a time of its own, `forwardingScore = 5` (0), `frankingKey = 8`, `frankingVersion = 9` (0).
/// Only for a one-to-one chat. Unverified against a live account.
pub fn encode_timer_application(expiration_secs: u32, franking_key: &[u8; FRANKING_KEY_LEN]) -> Result<Vec<u8>, EncodeError> {
    if expiration_secs > MAX_TIMER_SECS {
        return Err(EncodeError::TimerTooLong { secs: expiration_secs });
    }
    let mut setting = Writer::new();
    setting.uint64(2, u64::from(expiration_secs)).boolean(4, false);
    let mut metadata = Writer::new();
    metadata.message(1, &setting).uint64(5, 0).bytes(8, franking_key).int32(9, 0);
    let mut app = Writer::new();
    app.message(2, &metadata);
    Ok(app.finish())
}

/// A deletion for the account's own other devices, as `Armadillo.payload.applicationData.metadataSync`
/// with one action. The caller addresses it to those devices alone. See [`super::sync`] for the
/// field numbers. Unverified against a live account.
pub fn encode_sync_application(action: &SyncAction, franking_key: &[u8; FRANKING_KEY_LEN]) -> Result<Vec<u8>, EncodeError> {
    let named = |text: &Option<String>| text.as_deref().is_some_and(|text| !text.is_empty());
    // `MetadataSyncAction { chatAction = 101, messageAction = 102 }`.
    let mut entry = Writer::new();
    match action {
        SyncAction::DeleteMessage(key) => {
            if !named(&key.id) || !named(&key.remote_jid) || key.from_me.is_none() {
                return Err(EncodeError::EmptyTarget);
            }
            // `SyncMessageAction { key = 1, messageDelete = 101 }`.
            let mut body = Writer::new();
            body.message(1, &encode_message_key(key)).message(101, &Writer::new());
            entry.message(102, &body);
        }
        SyncAction::DeleteChat { chat_id, last_message_timestamp } => {
            if chat_id.is_empty() || *last_message_timestamp <= 0 {
                return Err(EncodeError::EmptyTarget);
            }
            // `SyncChatAction { chatID = 1, chatDelete = 102 { messageRange = 1 {
            // lastMessageTimestamp = 1 } } }`.
            let mut range = Writer::new();
            range.uint64(1, *last_message_timestamp as u64);
            let mut delete = Writer::new();
            delete.message(1, &range);
            let mut body = Writer::new();
            body.string(1, chat_id).message(102, &delete);
            entry.message(101, &body);
        }
    }
    let mut sync = Writer::new();
    sync.message(2, &entry);
    let mut data = Writer::new();
    data.message(1, &sync);
    let mut payload = Writer::new();
    payload.message(2, &data);
    let mut armadillo = Writer::new();
    armadillo.message(1, &payload);
    // `SubProtocolPayload.armadillo = 7`.
    Ok(envelope(7, armadillo.as_slice(), ARMADILLO_APPLICATION_VERSION, franking_key, None, None, false, None))
}

/// `WACommon.MessageKey`, the target reference shared by reactions, edits and revokes.
fn encode_message_key(key: &super::common::MessageKey) -> Writer {
    let mut out = Writer::new();
    if let Some(jid) = &key.remote_jid { out.string(1, jid); }
    if let Some(from_me) = key.from_me { out.boolean(2, from_me); }
    if let Some(id) = &key.id { out.string(3, id); }
    if let Some(participant) = &key.participant { out.string(4, participant); }
    out
}

fn encode_content(content: &Writer, franking_key: &[u8; FRANKING_KEY_LEN], timer: Option<&EphemeralSetting>)
    -> Result<Vec<u8>, EncodeError> {
    let mut payload = Writer::new();
    payload.message(1, content);
    encode_payload(&payload, franking_key, None, timer, false, None)
}

/// Wrap a built `Payload` — either its `content` (1) or its `applicationData` (2) branch — in the
/// `ConsumerApplication` → `SubProtocol` → `MessageApplication` envelope.
fn encode_payload(payload: &Writer, franking_key: &[u8; FRANKING_KEY_LEN], quote: Option<&Writer>,
    timer: Option<&EphemeralSetting>, forwarded: bool, set: Option<&super::PhotoSet>) -> Result<Vec<u8>, EncodeError> {
    let mut consumer = Writer::new();
    consumer.message(1, payload);
    // `SubProtocolPayload.consumerMessage = 2`.
    Ok(envelope(2, consumer.as_slice(), CONSUMER_APPLICATION_VERSION, franking_key, quote, timer, forwarded, set))
}

/// `MessageApplication` around one sub-protocol message, in the `field` that names its kind.
fn envelope(field: u32, message: &[u8], version: i32, franking_key: &[u8; FRANKING_KEY_LEN], quote: Option<&Writer>,
    timer: Option<&EphemeralSetting>, forwarded: bool, set: Option<&super::PhotoSet>) -> Vec<u8> {
    // WACommon.SubProtocol { payload = 1, version = 2 }
    let mut sub = Writer::new();
    sub.bytes(1, message).int32(2, version);

    // WAMsgApplication.MessageApplication.SubProtocolPayload { futureProof = 1, ... }
    let mut sub_payload = Writer::new();
    sub_payload.int32(1, FUTURE_PROOF_PLACEHOLDER).message(field, &sub);
    // MessageApplication.Payload.subProtocol = 4; MessageApplication.payload = 1
    let mut app_payload = Writer::new();
    app_payload.message(4, &sub_payload);
    // MessageApplication.Metadata { chatEphemeralSetting = 1, frankingKey = 8, frankingVersion = 9 }
    let mut metadata = Writer::new();
    if let Some(setting) = timer {
        // EphemeralSetting { ephemeralExpiration = 2, ephemeralSettingTimestamp = 3,
        // ephemeralityType = 5 }, the fields a working public client states on content. The
        // reset flag (4) is not one of them.
        let mut stated = Writer::new();
        stated.uint64(2, u64::from(setting.expiration_secs));
        if let Some(at) = setting.setting_timestamp.filter(|at| *at > 0) {
            stated.uint64(3, at as u64);
        }
        stated.uint64(5, u64::from(setting.kind));
        metadata.message(1, &stated);
    }
    // `forwardingScore = 5` counts how often it was passed on, `isForwarded = 6`.
    if forwarded { metadata.uint64(5, 1).boolean(6, true); }
    metadata.bytes(8, franking_key).int32(9, 0);
    if let Some(quoted) = quote { metadata.message(10, quoted); }
    // `groupID = 13`, `groupSize = 14`, `groupIndex = 15`.
    if let Some(set) = set {
        metadata.string(13, &set.id).uint64(14, u64::from(set.size)).uint64(15, u64::from(set.index));
    }

    let mut app = Writer::new();
    app.message(1, &app_payload).message(2, &metadata);
    app.finish()
}

/// Wrap `MessageApplication` bytes in a `MessageTransport` with explicit padding length.
///
/// `dsm_destination` is the chat the message belongs to; pass it only for the
/// sender's own other devices.
pub fn encode_transport(
    application: &[u8],
    padding_len: usize,
    dsm_destination: Option<&str>,
) -> Result<Vec<u8>, EncodeError> {
    transport(Some(application), padding_len, dsm_destination, None)
}

/// The one plaintext a group message seals with the sender key. It names its own
/// message for the backup (`Ancillary.backupDirective = 5 { messageID = 1, actionType = 2 }`).
pub fn encode_group_transport(application: &[u8], padding_len: usize, message_id: &str) -> Result<Vec<u8>, EncodeError> {
    /// `BackupDirective.ActionType.UPSERT`.
    const UPSERT: i32 = 1;
    if message_id.is_empty() {
        return Err(EncodeError::EmptyTarget);
    }
    let mut backup = Writer::new();
    backup.string(1, message_id).int32(2, UPSERT);
    let mut ancillary = Writer::new();
    ancillary.message(5, &backup);
    transport(Some(application), padding_len, None, Some(&ancillary))
}

/// A sender-key distribution for one device: no application payload, only
/// `Ancillary.skdm = 2 { groupID = 1, axolotlSenderKeyDistributionMessage = 2 }`.
/// It carries a chain key, so it may only travel inside a pairwise session.
pub fn encode_distribution_transport(
    group_id: &str,
    distribution: &[u8],
    padding_len: usize,
    dsm_destination: Option<&str>,
) -> Result<Vec<u8>, EncodeError> {
    let ancillary = distribution_ancillary(group_id, distribution)?;
    transport(None, padding_len, dsm_destination, Some(&ancillary))
}

/// A group message for the one device that could not read the shared copy, with
/// our sender key beside it. Pairwise sessions only, for the same reason.
pub fn encode_group_copy_transport(
    group_id: &str,
    distribution: &[u8],
    application: &[u8],
    padding_len: usize,
) -> Result<Vec<u8>, EncodeError> {
    let ancillary = distribution_ancillary(group_id, distribution)?;
    transport(Some(application), padding_len, None, Some(&ancillary))
}

fn distribution_ancillary(group_id: &str, distribution: &[u8]) -> Result<Writer, EncodeError> {
    if group_id.is_empty() || distribution.is_empty() {
        return Err(EncodeError::EmptyDestination);
    }
    let mut skdm = Writer::new();
    skdm.string(1, group_id).bytes(2, distribution);
    let mut ancillary = Writer::new();
    ancillary.message(2, &skdm);
    Ok(ancillary)
}

fn transport(
    application: Option<&[u8]>,
    padding_len: usize,
    dsm_destination: Option<&str>,
    ancillary: Option<&Writer>,
) -> Result<Vec<u8>, EncodeError> {
    if !(MIN_PADDING_LEN..=MAX_PADDING_LEN).contains(&padding_len) {
        return Err(EncodeError::InvalidPaddingLen(padding_len));
    }
    if dsm_destination == Some("") {
        return Err(EncodeError::EmptyDestination);
    }
    let mut transport = Writer::new();
    if let Some(application) = application {
        // WACommon.SubProtocol, version 2 for the Messenger application payload.
        let mut app_sub = Writer::new();
        app_sub.bytes(1, application).int32(2, APPLICATION_PAYLOAD_VERSION);
        // MessageTransport.Payload { applicationPayload = 1, futureProof = 3 }
        let mut payload = Writer::new();
        payload.message(1, &app_sub).int32(3, FUTURE_PROOF_PLACEHOLDER);
        transport.message(1, &payload);
    }

    // MessageTransport.Protocol.Integral { padding = 1, DSM = 2 { destinationJID = 1 } }
    let mut integral = Writer::new();
    integral.bytes(1, &vec![padding_len as u8; padding_len]);
    if let Some(destination) = dsm_destination {
        let mut dsm = Writer::new();
        dsm.string(1, destination);
        integral.message(2, &dsm);
    }
    // MessageTransport.Protocol { integral = 1, ancillary = 2 }
    let mut protocol = Writer::new();
    protocol.message(1, &integral);
    if let Some(ancillary) = ancillary {
        protocol.message(2, ancillary);
    }
    transport.message(2, &protocol);
    Ok(transport.finish())
}

/// Random padding length in 1..=15.
pub fn random_padding_len<R: RngCore + ?Sized>(rng: &mut R) -> usize {
    rng.gen_range(MIN_PADDING_LEN..=MAX_PADDING_LEN)
}

/// Fresh franking key.
pub fn random_franking_key<R: RngCore + ?Sized>(rng: &mut R) -> [u8; FRANKING_KEY_LEN] {
    let mut key = [0u8; FRANKING_KEY_LEN];
    rng.fill_bytes(&mut key);
    key
}

/// A text message encoded for one target device. `Debug` hides every byte.
#[derive(Clone, PartialEq, Eq)]
pub struct EncodedText {
    /// Serialized `MessageApplication`: input to the franking HMAC, shared by all devices.
    pub application: Vec<u8>,
    /// Serialized `MessageTransport`: the plaintext to Signal-encrypt for this device.
    pub transport: Vec<u8>,
    /// The franking key embedded in `application`.
    pub franking_key: [u8; FRANKING_KEY_LEN],
}

impl fmt::Debug for EncodedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncodedText")
            .field("application_len", &self.application.len())
            .field("transport_len", &self.transport.len())
            .field("franking_key", &"<redacted>")
            .finish()
    }
}

/// Encode a text message for one device: fresh franking key, random padding.
///
/// For several devices, call [`encode_text_application`] once, then
/// [`encode_transport`] per device so the franking key and tag stay shared.
pub fn encode_text_message<R: RngCore + ?Sized>(
    text: &str,
    dsm_destination: Option<&str>,
    rng: &mut R,
) -> Result<EncodedText, EncodeError> {
    let franking_key = random_franking_key(rng);
    let application = encode_text_application(text, &franking_key, None)?;
    let transport = encode_transport(&application, random_padding_len(rng), dsm_destination)?;
    Ok(EncodedText { application, transport, franking_key })
}

#[cfg(test)]
mod tests {
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    use super::*;
    use crate::e2ee_message::content::Content;
    use crate::e2ee_message::decode::decode_message;

    #[test]
    fn a_link_reads_back_as_its_card() {
        use crate::e2ee_message::{Content, Share, decode_message};
        let key = [7; FRANKING_KEY_LEN];
        let mut card = Share { target_type: 2000, title: Some("Title".into()), subtitle: Some("About".into()),
            message_text: Some("see https://example.org/a".into()), preview: Some(b"descriptor".to_vec()),
            actions: vec![(Some("https://example.org/a".into()), None)], ..Share::default() };
        let bytes = encode_link_application(&card, Some(("m1", "42")), &key, None).unwrap();
        let message = decode_message(&encode_transport(&bytes, 1, None).unwrap()).unwrap();
        assert_eq!(message.application.quoted.unwrap().stanza_id.as_deref(), Some("m1"));
        let Content::Share(found) = message.content else { panic!() };
        assert_eq!(found, card);
        assert!(!found.card().unwrap().shared);
        // The link alone: its text is there and empty, as Messenger sends it.
        card.message_text = None;
        let bytes = encode_link_application(&card, None, &key, None).unwrap();
        assert!(bytes.windows(5).any(|at| at == [0x80, 1, 5, 0xa2, 1]) && bytes.windows(3).any(|at| at == [0xa2, 1, 0]));
        card.actions.clear();
        assert!(encode_link_application(&card, None, &key, None).is_err());
    }

    #[test]
    fn photo_and_video_caption_round_trip_as_one_message() {
        use crate::e2ee_message::{MediaStub, MediaKind::*, common::MessageText};
        let key = [7; FRANKING_KEY_LEN];
        let mut photo = MediaStub { transport_payload: vec![1, 2, 3], transport_version: Some(1),
            caption: Some(MessageText::plain("snow 🎿\n雪")), ..MediaStub::default() };
        for kind in [Image, Video] {
            photo.kind = Some(kind);
            let app = encode_media_application(&photo, &key, None).unwrap();
            let decoded = decode_message(&encode_transport(&app, 4, None).unwrap()).unwrap();
            assert_eq!(decoded.content, Content::Media(photo.clone()));
            assert!(!format!("{:?}", decoded.content).contains("snow"));
        }
        for kind in [Audio, Sticker, Document] {
            photo.kind = Some(kind);
            assert_eq!(encode_media_application(&photo,&key, None), Err(EncodeError::UnsupportedCaption));
        }
        photo.kind = Some(Image);
        photo.caption = Some(MessageText::plain("雪".repeat(MAX_TEXT_BYTES / 3 + 1)));
        assert!(matches!(encode_media_application(&photo,&key, None), Err(EncodeError::TextTooLong { .. })));
    }

    #[test]
    fn view_once_media_and_its_played_notice_round_trip() {
        use crate::e2ee_message::{Content, MediaKind, MediaStub, common::MessageKey, decode_message};
        let decoded = |application: &[u8]| decode_message(&encode_transport(application, 3, None).unwrap()).unwrap();
        for kind in [MediaKind::Image, MediaKind::Video] {
            let once = MediaStub { kind: Some(kind), view_once: true, transport_version: Some(1),
                transport_payload: vec![0x0a, 0x01, 0x09], ..MediaStub::default() };
            let application = encode_media_application(&once, &[7; 32], None).unwrap();
            assert_eq!(decoded(&application).content, Content::ViewOnce { media: once.clone(), replay: false });
            let captioned = MediaStub { caption: Some(crate::e2ee_message::common::MessageText::plain("no")), ..once };
            assert_eq!(encode_media_application(&captioned, &[7; 32], None), Err(EncodeError::UnsupportedCaption));
        }
        let file = MediaStub { kind: Some(MediaKind::Document), view_once: true, ..MediaStub::default() };
        assert!(encode_media_application(&file, &[7; 32], None).is_err());

        let key = MessageKey { remote_jid: Some("200@msgr".into()), from_me: Some(false), id: Some("m1".into()),
            participant: None };
        let application = encode_played_application(&key, 1_700_000_000_000, &[7; 32]).unwrap();
        assert_eq!(decoded(&application).content, Content::ViewOncePlayed(key.clone()));
        let nameless = MessageKey { id: None, ..key };
        assert_eq!(encode_played_application(&nameless, 1, &[7; 32]), Err(EncodeError::EmptyTarget));
    }

    #[test]
    fn reply_context_is_inside_the_application_and_preserves_the_body() {
        let key = [42; FRANKING_KEY_LEN];
        let bytes = encode_reply_application("new text", "synthetic-original", "123", &key, None).unwrap();
        let decoded = decode_message(&encode_transport(&bytes, 4, None).unwrap()).unwrap();
        assert_eq!(decoded.content.plain_text(), Some("new text"));
        let quote = decoded.application.quoted.unwrap();
        assert_eq!(quote.stanza_id.as_deref(), Some("synthetic-original"));
        assert_eq!(quote.participant.as_deref(), Some("123@msgr"));
        assert!(quote.remote_jid.is_none());
        assert!(!format!("{quote:?}").contains("synthetic-original"));
        for (target,sender) in [("","123"),("bad\n","123"),("a",""),("a","0"),("a","not-a-jid"),(&"a".repeat(513),"123")] {
            assert_eq!(encode_reply_application("t",target,sender,&key, None),Err(EncodeError::EmptyTarget));
        }
        assert_eq!(encode_reply_application("","t","123",&key, None),Err(EncodeError::EmptyText));
    }

    #[test]
    fn a_text_without_a_mention_keeps_its_exact_bytes() {
        let key = [3; FRANKING_KEY_LEN];
        assert_eq!(
            encode_mention_application("hi @Ann", &[], None, &key, None).unwrap(),
            encode_text_application("hi @Ann", &key, None).unwrap()
        );
        assert_eq!(
            encode_mention_application("hi @Ann", &[], Some(("synthetic-original", "123")), &key, None).unwrap(),
            encode_reply_application("hi @Ann", "synthetic-original", "123", &key, None).unwrap()
        );
    }

    /// The bytes below were printed by the encoder as it was before it could state a setting.
    /// `{K}` stands for the 32 bytes of the franking key.
    const TEXT: &str = "0a1422120800120e0a0a0a080a060a040a026869100112244220{K}4800";

    fn hex(bytes: Vec<u8>) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect::<String>().replace(&"03".repeat(FRANKING_KEY_LEN), "{K}")
    }

    /// A text, reply, mention, photo, sticker and voice message, in that order.
    fn every_content(timer: Option<&EphemeralSetting>) -> [Vec<u8>; 6] {
        use crate::e2ee_message::{MediaKind, MediaStub, common::MessageText};
        let key = [3; FRANKING_KEY_LEN];
        let media = |kind, caption: Option<&str>, voice_note| MediaStub { kind: Some(kind), transport_payload: vec![9, 8],
            caption: caption.map(MessageText::plain), voice_note, ..MediaStub::default() };
        let span = Mention { offset: 0, length: 2, everyone: false, id: 7 };
        [
            encode_text_application("hi", &key, timer),
            encode_reply_application("hi", "m1", "7", &key, timer),
            encode_mention_application("@A", &[span], None, &key, timer),
            encode_media_application(&media(MediaKind::Image, Some("c"), None), &key, timer),
            encode_media_application(&media(MediaKind::Sticker, None, None), &key, timer),
            encode_media_application(&media(MediaKind::Audio, None, Some(true)), &key, timer),
        ].map(Result::unwrap)
    }

    #[test]
    fn without_a_timer_the_bytes_are_what_they_were_before_timers() {
        assert_eq!(every_content(None).map(hex), [
            TEXT,
            "0a1422120800120e0a0a0a080a060a040a026869100112324220{K}4800520c0a026d311a0637406d736772",
            "0a2c222a080012260a220a200a1e0a1c0a024041120637406d736772220e0800120637406d73677218002002100112244220{K}4800",
            "0a1d221b080012170a130a110a0f120d0a060a020908100112030a0163100112244220{K}4800",
            "0a182216080012120a0e0a0c0a0a62080a060a0209081001100112244220{K}4800",
            "0a1a2218080012140a100a0e0a0c420a0a060a02090810011001100112244220{K}4800",
        ]);
    }

    #[test]
    fn a_file_and_a_place_quote_as_a_text_does() {
        use crate::e2ee_message::{MediaKind, MediaStub};
        let key = [7u8; FRANKING_KEY_LEN];
        let quoted = |bytes: Vec<u8>| decode_message(&encode_transport(&bytes, 4, None).unwrap()).unwrap().application.quoted;
        let text = quoted(encode_reply_application("hi", "m1", "77", &key, None).unwrap());
        assert!(text.is_some());
        for (kind, view_once) in [(MediaKind::Image, false), (MediaKind::Video, false), (MediaKind::Document, false),
            (MediaKind::Audio, false), (MediaKind::Sticker, false), (MediaKind::Image, true)] {
            let stub = MediaStub { kind: Some(kind), view_once, transport_payload: vec![10, 0], ..MediaStub::default() };
            assert_eq!(quoted(encode_media_reply(&stub, "m1", "77", &key, None).unwrap()), text, "{kind:?}");
            assert_eq!(quoted(encode_media_application(&stub, &key, None).unwrap()), None);
            assert!(encode_media_reply(&stub, "", "77", &key, None).is_err());
        }
        let point = crate::e2ee_message::Point::new(1.5, 2.0).unwrap();
        assert_eq!(quoted(encode_location_application(point, &key, None, Some(("m1", "77"))).unwrap()), text);
    }

    #[test]
    fn a_forwarded_message_says_so_between_the_timer_and_the_franking_key() {
        use crate::e2ee_message::{MediaKind, MediaStub, common::MessageText};
        let key = [7u8; FRANKING_KEY_LEN];
        let timer = EphemeralSetting { expiration_secs: 30, setting_timestamp: Some(1_700_000_000), reset: None, kind: 2 };
        let photo = MediaStub { kind: Some(MediaKind::Image), transport_payload: vec![10, 0], transport_version: Some(1),
            caption: Some(MessageText::plain("c")), ..MediaStub::default() };
        for timer in [None, Some(&timer)] {
            for (marked, plain) in [
                (encode_forwarded_text("hi", &key, timer), encode_text_application("hi", &key, timer)),
                (encode_forwarded_media(&photo, &key, timer), encode_media_application(&photo, &key, timer)),
            ] {
                let (marked, plain) = (marked.unwrap(), plain.unwrap());
                assert_eq!(marked.len(), plain.len() + 4);
                assert!(hex(marked.clone()).contains("280130014220"));
                let read = |app: &[u8]| decode_message(&encode_transport(app, 4, None).unwrap()).unwrap();
                let (marked, plain) = (read(&marked), read(&plain));
                assert_eq!((marked.application.is_forwarded, plain.application.is_forwarded), (Some(true), None));
                assert_eq!(marked.application.ephemeral, plain.application.ephemeral);
                assert_eq!(marked.content, plain.content);
            }
        }
        assert!(encode_forwarded_media(&MediaStub { view_once: true, ..photo }, &key, None).is_err());
    }

    #[test]
    fn pictures_sent_together_name_their_set_and_their_place() {
        use crate::e2ee_message::{MediaKind, MediaStub, PhotoSet};
        let photo = |set| MediaStub { kind: Some(MediaKind::Image), transport_payload: vec![10, 0], set, ..MediaStub::default() };
        let read = |set, quoted: bool| {
            let app = if quoted { encode_media_reply(&photo(set), "mid.q", "200", &[7; 32], None) }
                else { encode_media_application(&photo(set), &[7; 32], None) }.unwrap();
            let meta = decode_message(&encode_transport(&app, 4, None).unwrap()).unwrap().application;
            assert_eq!(meta.quoted.is_some(), quoted);
            meta.photo_set()
        };
        for index in 0..3 {
            let set = PhotoSet::new("0A1B-2C", 3, index);
            assert!(set.is_some());
            assert_eq!(read(set.clone(), index == 1), set);
        }
        assert_eq!(read(None, false), None);
        for (id, size, index) in [("", 2, 0), ("a", 1, 0), ("a", 2, 2), ("a b", 2, 0), (&*"x".repeat(65), 2, 0), ("a", 5_000, 0)] {
            assert_eq!(PhotoSet::new(id, size, index), None);
        }
        assert!(!format!("{:?}", PhotoSet::new("secret", 2, 0)).contains("secret"));
    }

    #[test]
    fn a_timer_is_stated_first_in_the_metadata_of_every_content() {
        let timer = EphemeralSetting { expiration_secs: 86_400, setting_timestamp: Some(1_700_000_000), reset: Some(true), kind: 3 };
        // chatEphemeralSetting { expiration = 2, its time = 3, kind = 5 }; the reset flag is left out.
        let stated = "0a0c1080a3051880e2cfaa062803";
        assert_eq!(hex(every_content(Some(&timer))[0].clone()),
            TEXT.replace("122442", &format!("1232{stated}42")));
        for (bytes, plain) in every_content(Some(&timer)).into_iter().zip(every_content(None)) {
            assert_eq!(bytes.len(), plain.len() + stated.len() / 2);
            assert!(hex(bytes.clone()).contains(&format!("{stated}4220")));
            let decoded = decode_message(&encode_transport(&bytes, 4, None).unwrap()).unwrap();
            assert_eq!(decoded.application.ephemeral, Some(EphemeralSetting { reset: None, ..timer }));
        }
        // No believable time of its own: none is stated. An unknown kind is stated as 0.
        for setting_timestamp in [None, Some(0), Some(-1)] {
            let timer = EphemeralSetting { expiration_secs: 60, setting_timestamp, reset: None, kind: 0 };
            assert!(hex(every_content(Some(&timer))[0].clone()).contains("0a04103c28004220"), "{setting_timestamp:?}");
        }
    }

    #[test]
    fn a_mention_must_fit_the_text_and_name_one_person() {
        let key = [3; FRANKING_KEY_LEN];
        let span = Mention { offset: 3, length: 4, everyone: false, id: 123 };
        let text = "🚲 @Ann";
        let bytes = encode_mention_application(text, &[span], None, &key, None).unwrap();
        assert_ne!(bytes, encode_text_application(text, &key, None).unwrap());
        assert!(bytes.windows(8).any(|w| w == b"123@msgr"));
        assert_eq!(
            encode_mention_application("hi @Ann", &[Mention { offset: 4, ..span }], None, &key, None),
            Err(EncodeError::InvalidMention)
        );
        assert_eq!(
            encode_mention_application(text, &[Mention { everyone: true, ..span }], None, &key, None),
            Err(EncodeError::InvalidMention)
        );
        assert_eq!(
            encode_mention_application(text, &[span], Some(("x", "0")), &key, None),
            Err(EncodeError::EmptyTarget)
        );
    }

    #[test]
    fn text_round_trips_through_every_layer() {
        let mut rng = StdRng::seed_from_u64(7);
        for text in ["hello", "héllo wörld 👍", "multi\nline\ttext", &"x".repeat(MAX_TEXT_BYTES)] {
            let enc = encode_text_message(text, None, &mut rng).unwrap();
            let msg = decode_message(&enc.transport).unwrap();
            assert_eq!(msg.content, Content::Text(crate::e2ee_message::common::MessageText::plain(text)));
            assert_eq!(msg.application.franking_key.as_deref(), Some(&enc.franking_key[..]));
            assert_eq!(msg.application.franking_version, Some(0));
            assert!(msg.transport.dsm.is_none());
            assert!((1..=15).contains(&msg.transport.padding_len));
        }
    }

    #[test]
    fn group_and_distribution_transports_decode_to_their_own_layers() {
        use crate::e2ee_message::{transport::decode_transport, wire::{Limits, Reader}};
        let app = encode_text_application("synthetic group text", &[7; FRANKING_KEY_LEN], None).unwrap();
        let sealed = encode_group_transport(&app, 5, "123456").unwrap();
        let decoded = decode_message(&sealed).unwrap();
        assert_eq!(decoded.content.plain_text(), Some("synthetic group text"));
        assert!(decoded.transport.dsm.is_none() && decoded.transport.sender_key_distribution.is_none());
        // backupDirective { messageID, actionType = UPSERT }
        assert!(sealed.windows(12).any(|w| w == [0x2a, 10, 0x0a, 6, b'1', b'2', b'3', b'4', b'5', b'6', 0x10, 1]));

        for dsm in [None, Some("77@g.us")] {
            let bytes = encode_distribution_transport("77@g.us", &[1, 2, 3], 4, dsm).unwrap();
            let layer = decode_transport(&mut Reader::new(&bytes, Limits::default()).unwrap()).unwrap();
            assert!(layer.application_payload.is_none(), "a distribution shows nothing");
            let skdm = layer.meta.sender_key_distribution.unwrap();
            assert_eq!((skdm.group_id.as_deref(), skdm.distribution_message.as_slice()), (Some("77@g.us"), &[1u8, 2, 3][..]));
            assert_eq!(layer.meta.dsm.and_then(|d| d.destination_jid).as_deref(), dsm);
        }
        assert_eq!(encode_group_transport(&app, 5, ""), Err(EncodeError::EmptyTarget));
        assert_eq!(encode_distribution_transport("", &[1], 5, None), Err(EncodeError::EmptyDestination));
        assert_eq!(encode_distribution_transport("7@g.us", &[], 5, None), Err(EncodeError::EmptyDestination));
    }

    #[test]
    fn dsm_is_emitted_only_when_asked() {
        let mut rng = StdRng::seed_from_u64(1);
        let enc = encode_text_message("hi", Some("4242@msgr"), &mut rng).unwrap();
        let msg = decode_message(&enc.transport).unwrap();
        assert_eq!(msg.transport.dsm.unwrap().destination_jid.as_deref(), Some("4242@msgr"));
        assert_eq!(msg.content.plain_text(), Some("hi"));
    }

    #[test]
    fn padding_bytes_equal_their_length() {
        for n in 1..=15usize {
            let t = encode_transport(b"", n, None).unwrap();
            // padding is the 1..=15 byte value `n` repeated; find the run in the output
            let needle = vec![n as u8; n];
            assert!(t.windows(n).any(|w| w == needle.as_slice()), "n = {n}");
            let msg = decode_message(&t).unwrap();
            assert_eq!(msg.transport.padding_len, n);
            assert_eq!(msg.content, Content::Unsupported("empty"));
        }
    }

    #[test]
    fn shared_application_bytes_across_devices() {
        let mut rng = StdRng::seed_from_u64(3);
        let key = random_franking_key(&mut rng);
        let app = encode_text_application("same", &key, None).unwrap();
        let own = encode_transport(&app, 4, Some("1@msgr")).unwrap();
        let peer = encode_transport(&app, 9, None).unwrap();
        assert_ne!(own, peer);
        let (own, peer) = (decode_message(&own).unwrap(), decode_message(&peer).unwrap());
        assert_eq!(own.content, peer.content);
        assert_eq!(own.application, peer.application);
        assert!(own.transport.dsm.is_some() && peer.transport.dsm.is_none());
    }

    #[test]
    fn exact_bytes_for_minimal_message() {
        let app = encode_text_application("hi", &[0u8; 32], None).unwrap();
        let mut expected = vec![0x0a, 0x14]; // payload(1)
        expected.extend([0x22, 0x12]); // subProtocol(4)
        expected.extend([0x08, 0x00]); // futureProof = 0
        expected.extend([0x12, 0x0e]); // consumerMessage(2)
        expected.extend([0x0a, 0x0a, 0x0a, 0x08, 0x0a, 0x06, 0x0a, 0x04, 0x0a, 0x02, b'h', b'i']);
        expected.extend([0x10, 0x01]);
        // metadata(2){ frankingKey(8) 32 zero bytes, frankingVersion(9)=0 }
        expected.extend([0x12, 0x24, 0x42, 0x20]);
        expected.extend([0u8; 32]);
        expected.extend([0x48, 0x00]);
        assert_eq!(app, expected);
    }

    #[test]
    fn a_timer_change_is_metadata_alone_in_exact_bytes() {
        let key = [7u8; FRANKING_KEY_LEN];
        let expected = |setting: &[u8]| {
            // metadata(2){ chatEphemeralSetting(1), forwardingScore(5)=0, frankingKey(8), frankingVersion(9)=0 }
            let mut metadata = vec![0x0a, setting.len() as u8];
            metadata.extend_from_slice(setting);
            metadata.extend([0x28, 0x00, 0x42, 0x20]);
            metadata.extend(key);
            metadata.extend([0x48, 0x00]);
            let mut app = vec![0x12, metadata.len() as u8];
            app.extend(metadata);
            app
        };
        // ephemeralExpiration(2), isEphemeralSettingReset(4)=false; no time (3) and no kind (5).
        assert_eq!(encode_timer_application(86_400, &key).unwrap(), expected(&[0x10, 0x80, 0xa3, 0x05, 0x20, 0x00]));
        // Off is stated, not left out.
        assert_eq!(encode_timer_application(0, &key).unwrap(), expected(&[0x10, 0x00, 0x20, 0x00]));

        // Our own decoder reads it back: a setting, and no content at all.
        for secs in [0, 86_400, MAX_TIMER_SECS] {
            let transport = encode_transport(&encode_timer_application(secs, &key).unwrap(), 3, None).unwrap();
            let decoded = decode_message(&transport).unwrap();
            assert_eq!(decoded.content, Content::Unsupported("empty"));
            assert_eq!(decoded.application.ephemeral,
                Some(EphemeralSetting { expiration_secs: secs, setting_timestamp: None, reset: Some(false), kind: 0 }));
            assert_eq!(decoded.application.forwarding_score, Some(0));
            assert_eq!(decoded.application.franking_key.as_deref(), Some(&key[..]));
            assert_eq!(decoded.application.franking_version, Some(0));
        }
        assert_eq!(encode_timer_application(MAX_TIMER_SECS + 1, &key),
            Err(EncodeError::TimerTooLong { secs: MAX_TIMER_SECS + 1 }));
    }

    fn reaction(id: &str, emoji: &str) -> crate::e2ee_message::Reaction {
        use crate::e2ee_message::common::MessageKey;
        crate::e2ee_message::Reaction {
            key: MessageKey { remote_jid: Some("4242@msgr".into()), from_me: Some(false), id: Some(id.into()), participant: None },
            emoji: emoji.into(),
            sender_timestamp_ms: Some(1_700_000_000_123),
        }
    }

    #[test]
    fn reaction_round_trips_and_an_empty_emoji_removes() {
        let mut rng = StdRng::seed_from_u64(11);
        for emoji in ["👍", "❤️", "👩🏽‍💻", "🇻🇳", ""] {
            let key = random_franking_key(&mut rng);
            let app = encode_reaction_application(&reaction("synthetic.target", emoji), &key).unwrap();
            let transport = encode_transport(&app, 3, None).unwrap();
            let msg = decode_message(&transport).unwrap();
            assert_eq!(msg.content, Content::Reaction(reaction("synthetic.target", emoji)));
            assert_eq!(msg.application.franking_key.as_deref(), Some(&key[..]));
        }
    }

    #[test]
    fn reaction_needs_a_target_and_a_short_emoji() {
        let key = [0u8; 32];
        let mut none = reaction("x", "👍");
        none.key.id = None;
        assert_eq!(encode_reaction_application(&none, &key), Err(EncodeError::EmptyTarget));
        assert_eq!(encode_reaction_application(&reaction("", "👍"), &key), Err(EncodeError::EmptyTarget));
        assert_eq!(
            encode_reaction_application(&reaction("x", &"👍".repeat(17)), &key),
            Err(EncodeError::ReactionTooLong { len: 68, max: MAX_REACTION_BYTES })
        );
    }

    fn edit_target(id: &str, text: &str) -> crate::e2ee_message::Edit {
        use crate::e2ee_message::common::{MessageKey, MessageText};
        crate::e2ee_message::Edit {
            key: MessageKey { remote_jid: Some("4242@msgr".into()), from_me: Some(true), id: Some(id.into()), participant: None },
            new_text: MessageText::plain(text),
            timestamp_ms: Some(1_700_000_000_456),
        }
    }

    #[test]
    fn edit_round_trips_through_every_layer() {
        let mut rng = StdRng::seed_from_u64(13);
        let key = random_franking_key(&mut rng);
        let edit = edit_target("synthetic.target", "corrected text");
        let app = encode_edit_application(&edit, &key).unwrap();
        let transport = encode_transport(&app, 3, None).unwrap();
        let msg = decode_message(&transport).unwrap();
        assert_eq!(msg.content, Content::Edit(edit));
        assert_eq!(msg.application.franking_key.as_deref(), Some(&key[..]));
    }

    #[test]
    fn edit_needs_a_target_and_replacement_text() {
        let key = [0u8; 32];
        let mut none = edit_target("x", "y");
        none.key.id = None;
        assert_eq!(encode_edit_application(&none, &key), Err(EncodeError::EmptyTarget));
        assert_eq!(encode_edit_application(&edit_target("x", ""), &key), Err(EncodeError::EmptyText));
        assert_eq!(
            encode_edit_application(&edit_target("x", &"y".repeat(MAX_TEXT_BYTES + 1)), &key),
            Err(EncodeError::TextTooLong { len: MAX_TEXT_BYTES + 1, max: MAX_TEXT_BYTES })
        );
    }

    fn revoke_target(id: &str) -> crate::e2ee_message::Revoke {
        use crate::e2ee_message::common::MessageKey;
        crate::e2ee_message::Revoke {
            key: MessageKey { remote_jid: Some("4242@msgr".into()), from_me: Some(true), id: Some(id.into()), participant: None },
        }
    }

    #[test]
    fn revoke_round_trips_through_every_layer() {
        let mut rng = StdRng::seed_from_u64(17);
        let key = random_franking_key(&mut rng);
        let revoke = revoke_target("synthetic.target");
        let app = encode_revoke_application(&revoke, &key).unwrap();
        let transport = encode_transport(&app, 3, None).unwrap();
        let msg = decode_message(&transport).unwrap();
        assert_eq!(msg.content, Content::Revoke(revoke));
        assert_eq!(msg.application.franking_key.as_deref(), Some(&key[..]));
    }

    #[test]
    fn revoke_needs_a_target() {
        let key = [0u8; 32];
        let mut none = revoke_target("x");
        none.key.id = None;
        assert_eq!(encode_revoke_application(&none, &key), Err(EncodeError::EmptyTarget));
        assert_eq!(encode_revoke_application(&revoke_target(""), &key), Err(EncodeError::EmptyTarget));
    }

    #[test]
    fn rejects_bad_inputs() {
        let key = [0u8; 32];
        assert_eq!(encode_text_application("", &key, None), Err(EncodeError::EmptyText));
        assert_eq!(
            encode_text_application(&"x".repeat(MAX_TEXT_BYTES + 1), &key, None),
            Err(EncodeError::TextTooLong { len: MAX_TEXT_BYTES + 1, max: MAX_TEXT_BYTES })
        );
        assert_eq!(encode_transport(b"", 0, None), Err(EncodeError::InvalidPaddingLen(0)));
        assert_eq!(encode_transport(b"", 16, None), Err(EncodeError::InvalidPaddingLen(16)));
        assert_eq!(encode_transport(b"", 3, Some("")), Err(EncodeError::EmptyDestination));
    }

    #[test]
    fn random_helpers_stay_in_range() {
        let mut rng = StdRng::seed_from_u64(99);
        let mut seen = [false; 16];
        for _ in 0..2000 {
            let n = random_padding_len(&mut rng);
            assert!((1..=15).contains(&n));
            seen[n] = true;
        }
        assert!(seen[1..].iter().all(|s| *s));
        assert_ne!(random_franking_key(&mut rng), random_franking_key(&mut rng));
    }

    #[test]
    fn debug_hides_everything() {
        let mut rng = StdRng::seed_from_u64(5);
        let enc = encode_text_message("top secret text", None, &mut rng).unwrap();
        let shown = format!("{enc:?}");
        assert!(!shown.contains("secret"));
        assert!(shown.contains("redacted"));
    }
}
