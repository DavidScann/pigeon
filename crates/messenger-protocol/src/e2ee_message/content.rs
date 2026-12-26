//! Innermost layer: `ConsumerApplication` content.
//!
//! Mirrors `WAConsumerApplication.proto` (whatsmeow):
//! - `ConsumerApplication.payload (1)`: `Payload`, a oneof of `content (1)`,
//!   `applicationData (2)`, `signal (3)` and `subProtocol (4)`.
//! - `Content` oneof: `messageText (1)`, `imageMessage (2)`, `extendedTextMessage (5)`,
//!   `documentMessage (7)`, `audioMessage (8)`, `videoMessage (9)`, `stickerMessage (12)`,
//!   `reactionMessage (16)`, `editMessage (19)`. Locations `(4, 11)`, polls `(17)` and votes on
//!   them `(18)` are read by [`super::readable`]; where that refuses a location or poll, and for
//!   contacts `(3, 10)`, invites `(13)` and view-once media `(14)`, the message is reported by type
//!   only. The rest are unsupported.
//! - `ApplicationData.revoke (1)`: `RevokeMessage { key (1) }`.
//!
//! Media messages are stubs: the kind, caption or file name, and the opaque
//! `WACommon.SubProtocol` that carries the transport details. Nothing is downloaded.
//!
//! Every `Debug` impl here hides message text, emoji, links and file names.

use core::fmt;

use super::common::{
    MessageKey, MessageText, Redacted, decode_message_key, decode_message_text, decode_sub_protocol,
};
use super::readable::{self, Contact, Place, PollText, PollVote};
use super::share::{MAX_PREVIEW_BYTES, Share};
use super::sync::SyncAction;
use super::wire::{Reader, WireError};
use crate::link_card::{self, Card};

/// Decoded message content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Content {
    /// `Content.messageText`.
    Text(MessageText),
    /// `Content.extendedTextMessage` (link previews and similar).
    ExtendedText(ExtendedText),
    /// `Content.reactionMessage`.
    Reaction(Reaction),
    /// `Content.editMessage`.
    Edit(Edit),
    /// `ApplicationData.revoke`: delete for everyone.
    Revoke(Revoke),
    /// Deletions another device of the account made. Only that device's word counts: see
    /// [`super::sync`].
    Sync(Vec<SyncAction>),
    /// Image, video, audio, document or sticker. No download.
    Media(MediaStub),
    /// A shared post, reel, story or link.
    Share(Share),
    /// A location, or a live location, whose point could be read.
    Place(Place),
    /// A contact card that states a number or an address.
    Contact(Contact),
    /// A poll whose question and options could be read.
    Poll(PollText),
    /// A sealed vote on a poll. It is not a message of its own.
    PollVote(PollVote),
    /// Someone took a screenshot of the chat, or recorded the screen. A line, not a message.
    Screenshot { recording: bool },
    /// A message brought up again; `key.id` is the one meant.
    Bump(MessageKey),
    /// A picture or video to be opened once, or twice with `replay`.
    ViewOnce { media: MediaStub, replay: bool },
    /// Word that a view-once picture or video was opened; `key.id` is the one meant.
    ViewOncePlayed(MessageKey),
    /// Something a person sent that is named here by its type and otherwise not read.
    Unshown(Unshown),
    /// Anything else, by name.
    Unsupported(&'static str),
}

/// A message whose type is known to be something a person sent. Nothing from its body is kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unshown {
    ViewOnce,
    /// Camera media that its sender let stay in the chat.
    Media,
    Location,
    LiveLocation,
    /// One contact or several.
    Contacts,
    Poll,
    /// An invitation to a group.
    Invite,
}

/// Whether `body` holds at least one field and every field parses. An empty or broken body says
/// nothing about whether anything was sent.
pub(super) fn well_formed(body: &mut Reader<'_>) -> bool {
    let mut any = false;
    loop {
        match body.next_field() {
            Ok(Some(_)) => any = true,
            Ok(None) => return any,
            Err(_) => return false,
        }
    }
}

impl Content {
    /// Plain text of a text or extended-text message.
    pub fn plain_text(&self) -> Option<&str> {
        match self {
            Self::Text(t) => Some(&t.text),
            Self::ExtendedText(e) => Some(&e.text.text),
            _ => None,
        }
    }
}

/// `ExtendedTextMessage`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ExtendedText {
    /// `text = 1`.
    pub text: MessageText,
    /// `matchedText = 2`.
    pub matched_text: Option<String>,
    /// `canonicalURL = 3`.
    pub canonical_url: Option<String>,
    /// `description = 4`.
    pub description: Option<String>,
    /// `title = 5`.
    pub title: Option<String>,
    /// `thumbnail = 6`: the preview picture's encrypted-media descriptor.
    pub thumbnail: Option<Vec<u8>>,
}

impl ExtendedText {
    /// The link preview as a card: it needs a title or a description, or a picture to go with
    /// an address. A link alone stays plain text.
    pub fn card(&self) -> Option<Card> {
        let card = link_card::card(
            false,
            &[self.title.as_deref()],
            &[self.description.as_deref()],
            &[self.canonical_url.as_deref(), self.matched_text.as_deref()],
        )?;
        let described = !card.title.is_empty() || !card.subtitle.is_empty();
        (described || self.thumbnail.is_some()).then_some(card)
    }
}

impl fmt::Debug for ExtendedText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExtendedText")
            .field("text", &self.text)
            .field("matched_text", &Redacted(&self.matched_text))
            .field("canonical_url", &Redacted(&self.canonical_url))
            .field("description", &Redacted(&self.description))
            .field("title", &Redacted(&self.title))
            .field("thumbnail_len", &self.thumbnail.as_ref().map(Vec::len))
            .finish()
    }
}

/// `ReactionMessage`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Reaction {
    /// `key = 1`: the reacted-to message; `key.id` is the target id.
    pub key: MessageKey,
    /// `text = 2`: the emoji. Empty means the reaction was removed.
    pub emoji: String,
    /// `senderTimestampMS = 4`.
    pub sender_timestamp_ms: Option<i64>,
}

impl Reaction {
    pub fn target_id(&self) -> Option<&str> {
        self.key.id.as_deref()
    }
}

impl fmt::Debug for Reaction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reaction")
            .field("key", &self.key)
            .field("emoji", &format_args!("<redacted {} bytes>", self.emoji.len()))
            .field("sender_timestamp_ms", &self.sender_timestamp_ms)
            .finish()
    }
}

/// `EditMessage`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    /// `key = 1`: the edited message; `key.id` is the target id.
    pub key: MessageKey,
    /// `message = 2`: the replacement text.
    pub new_text: MessageText,
    /// `timestampMS = 3`.
    pub timestamp_ms: Option<i64>,
}

impl Edit {
    pub fn target_id(&self) -> Option<&str> {
        self.key.id.as_deref()
    }
}

/// `RevokeMessage`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Revoke {
    /// `key = 1`: the deleted message; `key.id` is the target id.
    pub key: MessageKey,
}

impl Revoke {
    pub fn target_id(&self) -> Option<&str> {
        self.key.id.as_deref()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    Document,
    Sticker,
}

/// Media message without any download. The `WACommon.SubProtocol` payload is kept
/// opaque for a later media layer.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MediaStub {
    pub kind: Option<MediaKind>,
    /// To be opened once: it is sent and read in its own form, never as an ordinary attachment.
    pub view_once: bool,
    /// `caption` for image and video.
    pub caption: Option<MessageText>,
    /// `DocumentMessage.fileName = 2`.
    pub file_name: Option<String>,
    /// `AudioMessage.PTT = 2`.
    pub voice_note: Option<bool>,
    /// Version of the opaque media sub-protocol message.
    pub transport_version: Option<i32>,
    /// Opaque media sub-protocol payload bytes.
    pub transport_payload: Vec<u8>,
    /// Of what is sent: the pictures it goes with. A received one states it in its metadata.
    pub set: Option<super::PhotoSet>,
}

impl fmt::Debug for MediaStub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaStub")
            .field("view_once", &self.view_once)
            .field("kind", &self.kind)
            .field("caption", &self.caption)
            .field("file_name", &Redacted(&self.file_name))
            .field("voice_note", &self.voice_note)
            .field("transport_version", &self.transport_version)
            .field("transport_payload_len", &self.transport_payload.len())
            .field("set", &self.set)
            .finish()
    }
}

/// Decode a `ConsumerApplication`.
pub fn decode_consumer(r: &mut Reader<'_>) -> Result<Content, WireError> {
    let mut out = Content::Unsupported("empty");
    while let Some(f) = r.next_field()? {
        if f.number == 1 {
            let mut payload = f.nested(r)?;
            out = decode_payload(&mut payload)?;
        }
    }
    Ok(out)
}

fn decode_payload(r: &mut Reader<'_>) -> Result<Content, WireError> {
    // `Payload.payload` is a oneof: the last member present wins.
    let mut out = Content::Unsupported("empty");
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut c = f.nested(r)?;
                out = decode_content(&mut c)?;
            }
            2 => {
                let mut data = f.nested(r)?;
                out = decode_application_data(&mut data)?;
            }
            3 => out = Content::Unsupported("signal"),
            4 => out = Content::Unsupported("subProtocol"),
            _ => {}
        }
    }
    Ok(out)
}

fn decode_application_data(r: &mut Reader<'_>) -> Result<Content, WireError> {
    let mut out = Content::Unsupported("applicationData");
    while let Some(f) = r.next_field()? {
        if f.number == 1 {
            let mut revoke = f.nested(r)?;
            let mut value = Revoke::default();
            while let Some(rf) = revoke.next_field()? {
                if rf.number == 1 {
                    let mut key = rf.nested(&revoke)?;
                    value.key = decode_message_key(&mut key)?;
                }
            }
            out = Content::Revoke(value);
        }
    }
    Ok(out)
}

fn decode_content(r: &mut Reader<'_>) -> Result<Content, WireError> {
    // `Content.content` is a oneof: the last member present wins.
    let mut out = Content::Unsupported("empty");
    while let Some(f) = r.next_field()? {
        let mut body = match f.number {
            1..=14 | 16..=19 => f.nested(r)?,
            _ => continue,
        };
        out = match f.number {
            1 => Content::Text(decode_message_text(&mut body)?),
            2 => decode_media(MediaKind::Image, &mut body)?,
            5 => Content::ExtendedText(decode_extended_text(&mut body)?),
            7 => decode_media(MediaKind::Document, &mut body)?,
            8 => decode_media(MediaKind::Audio, &mut body)?,
            9 => decode_media(MediaKind::Video, &mut body)?,
            12 => decode_media(MediaKind::Sticker, &mut body)?,
            16 => Content::Reaction(decode_reaction(&mut body)?),
            19 => Content::Edit(decode_edit(&mut body)?),
            3 => unshown(&mut body, Unshown::Contacts, "contactMessage"),
            4 => readable::location(&mut body.clone(), false).map_or_else(
                || unshown(&mut body, Unshown::Location, "locationMessage"), Content::Place),
            6 => Content::Unsupported("statusTextMessage"),
            10 => unshown(&mut body, Unshown::Contacts, "contactsArrayMessage"),
            11 => readable::location(&mut body.clone(), true).map_or_else(
                || unshown(&mut body, Unshown::LiveLocation, "liveLocationMessage"), Content::Place),
            13 => unshown(&mut body, Unshown::Invite, "groupInviteMessage"),
            14 => unshown(&mut body, Unshown::ViewOnce, "viewOnceMessage"),
            17 => readable::poll(&mut body.clone()).map_or_else(
                || unshown(&mut body, Unshown::Poll, "pollCreationMessage"), Content::Poll),
            _ => readable::poll_vote(&mut body).map_or(Content::Unsupported("pollUpdateMessage"), Content::PollVote),
        };
    }
    Ok(out)
}

fn unshown(body: &mut Reader<'_>, kind: Unshown, name: &'static str) -> Content {
    if well_formed(body) { Content::Unshown(kind) } else { Content::Unsupported(name) }
}

fn decode_extended_text(r: &mut Reader<'_>) -> Result<ExtendedText, WireError> {
    let mut out = ExtendedText::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut t = f.nested(r)?;
                out.text = decode_message_text(&mut t)?;
            }
            2 => out.matched_text = Some(f.owned_string()?),
            3 => out.canonical_url = Some(f.owned_string()?),
            4 => out.description = Some(f.owned_string()?),
            5 => out.title = Some(f.owned_string()?),
            6 => {
                // A picture that does not parse loses only the picture.
                let payload = f.nested(r).ok()
                    .and_then(|mut thumbnail| decode_sub_protocol(&mut thumbnail).ok().map(|sub| sub.payload))
                    .filter(|payload| !payload.is_empty() && payload.len() <= MAX_PREVIEW_BYTES);
                out.thumbnail = payload.map(<[u8]>::to_vec);
            }
            _ => {}
        }
    }
    Ok(out)
}

fn decode_reaction(r: &mut Reader<'_>) -> Result<Reaction, WireError> {
    let mut out = Reaction::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut k = f.nested(r)?;
                out.key = decode_message_key(&mut k)?;
            }
            2 => out.emoji = f.owned_string()?,
            4 => out.sender_timestamp_ms = Some(f.int64()?),
            _ => {}
        }
    }
    Ok(out)
}

fn decode_edit(r: &mut Reader<'_>) -> Result<Edit, WireError> {
    let mut out = Edit::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut k = f.nested(r)?;
                out.key = decode_message_key(&mut k)?;
            }
            2 => {
                let mut t = f.nested(r)?;
                out.new_text = decode_message_text(&mut t)?;
            }
            3 => out.timestamp_ms = Some(f.int64()?),
            _ => {}
        }
    }
    Ok(out)
}

/// Image/Video/Audio/Document/Sticker messages share a shape: field 1 is the
/// opaque `SubProtocol`; field 2 is a caption (image, video), a file name
/// (document) or the voice-note flag (audio).
fn decode_media(kind: MediaKind, r: &mut Reader<'_>) -> Result<Content, WireError> {
    let mut out = MediaStub { kind: Some(kind), ..MediaStub::default() };
    while let Some(f) = r.next_field()? {
        match (f.number, kind) {
            (1, _) => {
                let mut sp = f.nested(r)?;
                let sub = decode_sub_protocol(&mut sp)?;
                out.transport_version = sub.version;
                out.transport_payload = sub.payload.to_vec();
            }
            (2, MediaKind::Image | MediaKind::Video) => {
                let mut c = f.nested(r)?;
                out.caption = Some(decode_message_text(&mut c)?);
            }
            (2, MediaKind::Document) => out.file_name = Some(f.owned_string()?),
            (2, MediaKind::Audio) => out.voice_note = Some(f.boolean()?),
            _ => {}
        }
    }
    Ok(Content::Media(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e2ee_message::wire::{Limits, Writer};

    fn decode(bytes: &[u8]) -> Result<Content, WireError> {
        decode_consumer(&mut Reader::new(bytes, Limits::default()).unwrap())
    }

    /// `ConsumerApplication{ payload{ content{ <field> = body } } }`
    fn content(field: u32, body: &Writer) -> Vec<u8> {
        let mut c = Writer::new();
        c.message(field, body);
        let mut p = Writer::new();
        p.message(1, &c);
        let mut top = Writer::new();
        top.message(1, &p);
        top.finish()
    }

    fn text(s: &str) -> Writer {
        let mut w = Writer::new();
        w.string(1, s);
        w
    }

    fn key(id: &str) -> Writer {
        let mut w = Writer::new();
        w.string(1, "55@msgr").boolean(2, false).string(3, id).string(4, "66@msgr");
        w
    }

    fn sub(payload: &[u8], version: i32) -> Writer {
        let mut w = Writer::new();
        w.bytes(1, payload).int32(2, version);
        w
    }

    #[test]
    fn text_with_mentions() {
        let mut mention = Writer::new();
        mention.int32(1, 0).string(2, "77@msgr").uint64(3, 4).uint64(4, 5);
        let mut t = text("hey @bob");
        t.string(2, "77@msgr").message(4, &mention).uint64(99, 1);
        let c = decode(&content(1, &t)).unwrap();
        let Content::Text(t) = &c else { panic!("{c:?}") };
        assert_eq!(t.text, "hey @bob");
        assert_eq!(t.mentioned_jids, vec!["77@msgr"]);
        assert_eq!(t.mentions.len(), 1);
        assert_eq!((t.mentions[0].offset, t.mentions[0].length), (4, 5));
        assert_eq!(c.plain_text(), Some("hey @bob"));
    }

    #[test]
    fn extended_text() {
        let mut e = Writer::new();
        e.message(1, &text("look https://x.test")).string(2, "https://x.test").string(3, "https://x.test/c").string(4, "d").string(5, "t");
        let c = decode(&content(5, &e)).unwrap();
        let Content::ExtendedText(e) = &c else { panic!("{c:?}") };
        assert_eq!(e.text.text, "look https://x.test");
        assert_eq!(e.canonical_url.as_deref(), Some("https://x.test/c"));
        assert_eq!(e.title.as_deref(), Some("t"));
        assert_eq!(c.plain_text(), Some("look https://x.test"));
    }

    #[test]
    fn extended_text_cards_need_something_to_show() {
        let mut thumbnail = Writer::new();
        thumbnail.bytes(1, b"descriptor").int32(2, 2);
        let mut e = Writer::new();
        e.message(1, &text("look")).string(3, "https://example.org/a").string(5, "Title").message(6, &thumbnail);
        let Content::ExtendedText(e) = decode(&content(5, &e)).unwrap() else { panic!() };
        assert_eq!(e.thumbnail.as_deref(), Some(&b"descriptor"[..]));
        let card = e.card().unwrap();
        assert_eq!((card.shared, card.title.as_str(), card.host.as_str()), (false, "Title", "example.org"));
        assert!(!format!("{e:?}").contains("descriptor"));

        // The canonical address wins; the matched text is used when it is unusable.
        let matched = ExtendedText { canonical_url: Some("fb://x".into()), matched_text: Some("https://example.org/m".into()),
            description: Some("About".into()), ..ExtendedText::default() };
        assert_eq!(matched.card().unwrap().url, "https://example.org/m");
        let bare = ExtendedText { matched_text: Some("https://example.org/m".into()), ..ExtendedText::default() };
        assert_eq!(bare.card(), None);

        // A broken picture keeps the text.
        let mut e = Writer::new();
        e.message(1, &text("look")).string(5, "Title").string(6, "\u{7f}\u{7f}");
        let Content::ExtendedText(e) = decode(&content(5, &e)).unwrap() else { panic!() };
        assert_eq!((e.thumbnail, e.title.as_deref()), (None, Some("Title")));
    }

    #[test]
    fn reaction() {
        let mut r = Writer::new();
        r.message(1, &key("mid.target")).string(2, "👍").uint64(4, 1_700_000_000_123);
        let c = decode(&content(16, &r)).unwrap();
        let Content::Reaction(r) = c else { panic!() };
        assert_eq!(r.target_id(), Some("mid.target"));
        assert_eq!(r.emoji, "👍");
        assert_eq!(r.sender_timestamp_ms, Some(1_700_000_000_123));
        assert_eq!(r.key.participant.as_deref(), Some("66@msgr"));
        assert_eq!(r.key.from_me, Some(false));
    }

    #[test]
    fn edit() {
        let mut e = Writer::new();
        e.message(1, &key("mid.edit")).message(2, &text("fixed")).uint64(3, 42);
        let c = decode(&content(19, &e)).unwrap();
        let Content::Edit(e) = c else { panic!() };
        assert_eq!(e.target_id(), Some("mid.edit"));
        assert_eq!(e.new_text.text, "fixed");
        assert_eq!(e.timestamp_ms, Some(42));
    }

    #[test]
    fn revoke_lives_in_application_data() {
        let mut revoke = Writer::new();
        revoke.message(1, &key("mid.gone"));
        let mut data = Writer::new();
        data.message(1, &revoke);
        let mut p = Writer::new();
        p.message(2, &data);
        let mut top = Writer::new();
        top.message(1, &p);
        let c = decode(top.as_slice()).unwrap();
        let Content::Revoke(r) = c else { panic!() };
        assert_eq!(r.target_id(), Some("mid.gone"));
    }

    #[test]
    fn media_stubs() {
        let mut image = Writer::new();
        image.message(1, &sub(b"IMG", 1)).message(2, &text("cap"));
        let Content::Media(m) = decode(&content(2, &image)).unwrap() else { panic!() };
        assert_eq!(m.kind, Some(MediaKind::Image));
        assert_eq!(m.caption.unwrap().text, "cap");
        assert_eq!((m.transport_payload, m.transport_version), (b"IMG".to_vec(), Some(1)));

        let mut video = Writer::new();
        video.message(1, &sub(b"VID", 1)).message(2, &text("clip"));
        let Content::Media(m) = decode(&content(9, &video)).unwrap() else { panic!() };
        assert_eq!(m.kind, Some(MediaKind::Video));
        assert_eq!(m.caption.unwrap().text, "clip");

        let mut audio = Writer::new();
        audio.message(1, &sub(b"AUD", 1)).boolean(2, true);
        let Content::Media(m) = decode(&content(8, &audio)).unwrap() else { panic!() };
        assert_eq!((m.kind, m.voice_note), (Some(MediaKind::Audio), Some(true)));

        let mut doc = Writer::new();
        doc.message(1, &sub(b"DOC", 1)).string(2, "report.pdf");
        let Content::Media(m) = decode(&content(7, &doc)).unwrap() else { panic!() };
        assert_eq!((m.kind, m.file_name.as_deref()), (Some(MediaKind::Document), Some("report.pdf")));

        let mut sticker = Writer::new();
        sticker.message(1, &sub(b"STK", 1));
        let Content::Media(m) = decode(&content(12, &sticker)).unwrap() else { panic!() };
        assert_eq!(m.kind, Some(MediaKind::Sticker));
        assert!(m.caption.is_none());
    }

    #[test]
    fn everything_else_is_unsupported() {
        let empty = Writer::new();
        // Empty bodies: nothing says that anything was sent.
        for (field, name) in [
            (3, "contactMessage"),
            (4, "locationMessage"),
            (6, "statusTextMessage"),
            (10, "contactsArrayMessage"),
            (11, "liveLocationMessage"),
            (13, "groupInviteMessage"),
            (14, "viewOnceMessage"),
            (17, "pollCreationMessage"),
            (18, "pollUpdateMessage"),
        ] {
            assert_eq!(decode(&content(field, &empty)).unwrap(), Content::Unsupported(name));
        }
        // Unknown content member and empty messages.
        assert_eq!(decode(&content(40, &empty)).unwrap(), Content::Unsupported("empty"));
        assert_eq!(decode(&[]).unwrap(), Content::Unsupported("empty"));
    }

    #[test]
    fn what_a_person_sent_but_is_not_read_is_named_by_type() {
        let mut body = Writer::new();
        body.string(1, "synthetic");
        for (field, kind) in [(3, Unshown::Contacts), (4, Unshown::Location), (10, Unshown::Contacts),
            (11, Unshown::LiveLocation), (13, Unshown::Invite), (14, Unshown::ViewOnce), (17, Unshown::Poll)] {
            let found = decode(&content(field, &body)).unwrap();
            assert_eq!(found, Content::Unshown(kind), "field {field}");
            assert!(!format!("{found:?}").contains("synthetic"));
        }
        // A vote, a status and an unknown member are not messages here.
        for field in [6, 18, 40] {
            assert!(matches!(decode(&content(field, &body)).unwrap(), Content::Unsupported(_)), "field {field}");
        }
        // A body that does not parse is not believed, and does not fail the message.
        let mut broken = Writer::new();
        broken.bytes(1, b"x");
        let mut bytes = content(4, &broken);
        // Make the inner field claim more bytes than the body holds.
        let at = bytes.len() - 2;
        bytes[at] = 9;
        assert_eq!(decode(&bytes).unwrap(), Content::Unsupported("locationMessage"));
    }

    #[test]
    fn a_readable_location_or_poll_keeps_what_it_says() {
        let mut point = Writer::new();
        point.fixed64(1, 10.5f64.to_bits()).fixed64(2, (-106.25f64).to_bits()).string(3, "Synthetic pier");
        let mut body = Writer::new();
        body.message(1, &point).string(2, "1 Example Street");
        let Content::Place(place) = decode(&content(4, &body)).unwrap() else { panic!() };
        assert_eq!((place.latitude_e7, place.name.as_str(), place.live), (105_000_000, "Synthetic pier", false));
        // Field 2 of a live location is its accuracy, not an address.
        let mut live = Writer::new();
        live.message(1, &point).uint64(2, 12).uint64(3, 1);
        let Content::Place(place) = decode(&content(11, &live)).unwrap() else { panic!() };
        assert!(place.live && place.address.is_empty());
        assert!(!format!("{place:?}").contains("pier"));

        let mut option = Writer::new();
        option.string(1, "Monday");
        let mut poll = Writer::new();
        poll.bytes(1, b"synthetic-key").string(2, "Which day?").message(3, &option).uint64(4, 1);
        let found = decode(&content(17, &poll)).unwrap();
        let Content::Poll(text) = &found else { panic!("{found:?}") };
        assert_eq!((text.question.as_str(), text.options.as_slice()), ("Which day?", &["Monday".to_owned()][..]));
        assert!(!format!("{found:?}").contains("Monday") && !format!("{found:?}").contains("synthetic"));
        // A point out of range is the line it was before.
        let mut far = Writer::new();
        far.fixed64(1, 200.0f64.to_bits()).fixed64(2, 0.0f64.to_bits());
        let mut body = Writer::new();
        body.message(1, &far);
        assert_eq!(decode(&content(4, &body)).unwrap(), Content::Unshown(Unshown::Location));
        assert_eq!(decode(&content(11, &body)).unwrap(), Content::Unshown(Unshown::LiveLocation));
    }

    #[test]
    fn unknown_fields_are_skipped_at_every_level() {
        let mut t = text("kept");
        t.uint64(50, 1).bytes(51, b"zz");
        let mut c = Writer::new();
        c.message(1, &t).fixed32(60, 1);
        let mut p = Writer::new();
        p.message(1, &c).fixed64(61, 1);
        let mut top = Writer::new();
        top.message(1, &p).string(62, "x");
        assert_eq!(decode(top.as_slice()).unwrap().plain_text(), Some("kept"));
    }

    #[test]
    fn malformed_and_truncated_inputs_error_without_panicking() {
        let mut r = Writer::new();
        r.message(1, &key("mid")).string(2, "👍");
        let bytes = content(16, &r);
        let mut errors = 0;
        for cut in 0..bytes.len() {
            if decode(&bytes[..cut]).is_err() {
                errors += 1;
            }
        }
        assert!(errors > 0);
        // text field with the wrong wire type
        let mut bad = Writer::new();
        bad.uint64(1, 5);
        assert_eq!(decode(&content(1, &bad)).unwrap_err(), WireError::UnexpectedWireType { field: 1 });
        // invalid UTF-8 in text
        let mut bad = Writer::new();
        bad.bytes(1, &[0xff, 0xfe]);
        assert_eq!(decode(&content(1, &bad)).unwrap_err(), WireError::InvalidUtf8 { field: 1 });
    }

    #[test]
    fn debug_hides_text_emoji_and_file_names() {
        let c = Content::Text(MessageText::plain("secret words"));
        assert!(!format!("{c:?}").contains("secret"));
        let r = Reaction { emoji: "🔥".into(), ..Reaction::default() };
        assert!(!format!("{r:?}").contains('🔥'));
        let m = MediaStub { file_name: Some("tax-return.pdf".into()), caption: Some(MessageText::plain("private cap")), ..Default::default() };
        let shown = format!("{m:?}");
        assert!(!shown.contains("tax-return") && !shown.contains("private"));
        let e = ExtendedText { text: MessageText::plain("hidden"), title: Some("hidden title".into()), ..Default::default() };
        assert!(!format!("{e:?}").contains("hidden"));
        let edit = Edit { new_text: MessageText::plain("new secret"), ..Default::default() };
        assert!(!format!("{edit:?}").contains("secret"));
    }
}
