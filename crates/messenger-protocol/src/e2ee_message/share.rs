//! A shared post, reel, story or link in an encrypted chat:
//! `Armadillo.payload (1).content (1).extendedContentMessage (4)`.
//!
//! Mirrors `WAArmadilloApplication.proto` and `WAArmadilloXMA.proto` (whatsmeow). Only what a
//! card shows is read: `targetType = 2`, `ctas = 7` (`actionURL = 3`, `nativeURL = 4`),
//! `previews = 8`, `titleText = 9`, `subtitleText = 10`, `headerTitle = 15`,
//! `messageText = 20`, `headerSubtitle = 21`, `xmaDataclass = 22` and `contentRef = 23`.
//! Unverified against a live account.
//!
//! `Debug` hides every string and the preview.

use core::fmt;

use super::common::{MessageText, SubProtocolRef, decode_message_key, decode_message_text, decode_sub_protocol};
use super::content::{Content, MediaKind, MediaStub, Unshown, well_formed};
use super::readable::{self, Contact, Place};
use super::wire::{Reader, WireError};
use crate::link_card::{self, Card};

/// Version of `SubProtocolPayload.armadillo`.
pub const ARMADILLO_APPLICATION_VERSION: i32 = 1;
/// `ExtendedContentType.EXTERNAL_LINK_SHARE`: a link rather than a post.
pub const EXTERNAL_LINK: i32 = 2000;
/// `ExtendedContentType.FB_STORY_REPLY`.
pub const STORY_REPLY: i32 = 1001;
/// `ExtendedContentType.MSG_LOCATION_SHARING_V2`.
const LOCATION: i32 = 2003;
/// `ExtendedContentType.MSG_CONTACT`.
const CONTACT: i32 = 2010;
/// `ExtendedContentType.MSG_RECEIVER_FETCH`: each reader asks the server what the card shows.
const ASKED_FOR: i32 = 2006;
/// Longest reference kept.
pub const MAX_REFERENCE_BYTES: usize = 16 * 1024;
/// Call invitations and records. They are not shares (implementation choice).
const CALLS: core::ops::RangeInclusive<i32> = 3000..=3099;
const MAX_ACTIONS: usize = 8;
/// Largest preview descriptor kept, the same bound as other media descriptors.
pub const MAX_PREVIEW_BYTES: usize = 256 * 1024;

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Share {
    pub target_type: i32,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub header_title: Option<String>,
    pub header_subtitle: Option<String>,
    /// Text the sender typed with the share.
    pub message_text: Option<String>,
    /// Each button's `nativeURL` and `actionURL`.
    pub actions: Vec<(Option<String>, Option<String>)>,
    /// The first preview's encrypted-media descriptor.
    pub preview: Option<Vec<u8>>,
    /// The card's content as the sender's app wrote it.
    pub content: Option<String>,
    /// What to ask the server for the content with, when the message does not carry it.
    pub reference: Option<String>,
    /// The story this answers.
    pub story: Option<Story>,
}

/// A story as an answer to it names it: `targetID (4)` and `targetExpiringAtSec (5)`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Story {
    /// Its card's number.
    pub card: String,
    /// Until when it is there, in seconds.
    pub expires: i64,
    /// `sentWithMessageID (19)`: a random UUID the sender gives the quoted card.
    pub sent_with: String,
}

impl Share {
    /// The place of a location share whose button states a point in range. Any other share,
    /// or one whose point cannot be read, stays a share.
    pub fn place(&self) -> Option<Place> {
        if self.target_type != LOCATION {
            return None;
        }
        let (latitude, longitude) =
            self.actions.iter().find_map(|(native, _)| readable::linked(native.as_deref()?))?;
        let name = self.title.as_deref().or(self.header_title.as_deref()).unwrap_or_default();
        let address = self.subtitle.as_deref().or(self.header_subtitle.as_deref()).unwrap_or_default();
        let mut place = Place::new(latitude, longitude, name, address, false)?;
        place.typed.clone_from(&self.message_text);
        Some(place)
    }

    /// The contact of a contact share that states a number or an address. It is read from the
    /// ordinary card fields: the name from the title, the rest from the lines under it and from
    /// `tel:` and `mailto:` buttons. Unverified against a live account.
    pub fn contact(&self) -> Option<Contact> {
        if self.target_type != CONTACT {
            return None;
        }
        let name = self.title.as_deref().or(self.header_title.as_deref()).unwrap_or_default();
        let links = self.actions.iter()
            .flat_map(|(native, action)| [native.as_deref(), action.as_deref()])
            .flatten();
        let texts = [&self.subtitle, &self.header_subtitle].into_iter().filter_map(Option::as_deref);
        let mut contact = Contact::new(name, texts, links)?;
        contact.typed.clone_from(&self.message_text);
        Some(contact)
    }

    /// What may be shown and opened. `None` when there is neither text nor a usable address.
    pub fn card(&self) -> Option<Card> {
        let urls: Vec<Option<&str>> = self.actions.iter()
            .flat_map(|(native, action)| [native.as_deref(), action.as_deref()])
            .collect();
        let written = link_card::card(
            self.target_type != EXTERNAL_LINK,
            &[self.title.as_deref(), self.header_title.as_deref(), (self.target_type == STORY_REPLY).then_some("Story")],
            &[self.subtitle.as_deref(), self.header_subtitle.as_deref()],
            &urls,
        );
        // The picture it may name is not taken: the sender chose where it is.
        written.or_else(|| link_card::content(self.content.as_deref()?).map(|(card, _)| card))
    }
}

impl fmt::Debug for Share {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Share")
            .field("target_type", &self.target_type)
            .field("actions", &self.actions.len())
            .field("preview_len", &self.preview.as_ref().map(Vec::len))
            .field("reference", &self.reference.is_some())
            .finish_non_exhaustive()
    }
}

/// The share inside an armadillo sub-protocol message. `None` for any other armadillo content,
/// another version, or bytes that do not parse: all of those stay unsupported.
pub(super) fn decode<'a>(parent: &Reader<'a>, sub: SubProtocolRef<'a>) -> Option<Share> {
    if sub.version != Some(ARMADILLO_APPLICATION_VERSION) {
        return None;
    }
    let mut root = parent.child(sub.payload).ok()?;
    let mut payload = member(&mut root, 1)?;
    let mut content = oneof(&mut payload, 1)?;
    let mut share = oneof(&mut content, 4)?;
    decode_share(&mut share).ok().filter(|share| !CALLS.contains(&share.target_type))
}

/// Camera media, `Armadillo.payload.content.ravenMessage (5)` or `ravenMessageMsgr (14)`:
/// `ephemeralType = 1` (0 view once, 1 replay once, 2 keep in chat), `imageMessage = 2` or
/// `videoMessage = 3`. What is kept in the chat is an ordinary picture or video. A descriptor
/// that cannot be read leaves only the line naming it. `None` without a picture or video that
/// parses. Unverified against a live account.
pub(super) fn camera_media<'a>(parent: &Reader<'a>, sub: SubProtocolRef<'a>) -> Option<Content> {
    if sub.version != Some(ARMADILLO_APPLICATION_VERSION) {
        return None;
    }
    let mut root = parent.child(sub.payload).ok()?;
    let mut payload = member(&mut root, 1)?;
    let mut content = oneof(&mut payload, 1)?;
    let mut raven = None;
    while let Some(f) = content.next_field().ok()? {
        raven = if matches!(f.number, 5 | 14) { Some(f.nested(&content).ok()?) } else { None };
    }
    let mut raven = raven?;
    let (mut media, mut ephemeral) = (None, 0);
    while let Some(f) = raven.next_field().ok()? {
        match f.number {
            1 => ephemeral = f.int32().ok()?,
            2 => media = Some((MediaKind::Image, f.nested(&raven).ok()?)),
            3 => media = Some((MediaKind::Video, f.nested(&raven).ok()?)),
            _ => {}
        }
    }
    let (kind, mut body) = media?;
    let mut bytes = body.clone();
    if !well_formed(&mut bytes) {
        return None;
    }
    let stub = decode_sub_protocol(&mut body).ok()
        .filter(|sub| sub.version == Some(MEDIA_TRANSPORT_VERSION)
            && raven.child(sub.payload).is_ok_and(|mut transport| well_formed(&mut transport)))
        .map(|sub| MediaStub {
            kind: Some(kind),
            view_once: matches!(ephemeral, 0 | 1),
            transport_version: sub.version,
            transport_payload: sub.payload.to_vec(),
            ..MediaStub::default()
        });
    Some(match (ephemeral, stub) {
        (0 | 1, Some(media)) => Content::ViewOnce { media, replay: ephemeral == 1 },
        (0 | 1, None) => Content::Unshown(Unshown::ViewOnce),
        (2, Some(media)) => Content::Media(media),
        // Unreadable, or a value that says nothing about how long it stays.
        _ => Content::Unshown(Unshown::Media),
    })
}

/// The version a picture's transport sub-protocol states.
const MEDIA_TRANSPORT_VERSION: i32 = 1;

/// The other members of `Armadillo.payload.content` that are shown: `commonSticker (1)`,
/// `screenshotAction (3)`, `ravenActionNotifMessage (6)`, `imageGalleryMessage (8)`,
/// `paymentsTransactionMessage (10)`, `bumpExistingMessage (11)` and `noteReplyMessage (13)`. `None` for the rest, another version
/// and bytes that do not parse. Unverified against a live account.
pub(super) fn other<'a>(parent: &Reader<'a>, sub: SubProtocolRef<'a>) -> Option<Content> {
    if sub.version != Some(ARMADILLO_APPLICATION_VERSION) {
        return None;
    }
    let mut root = parent.child(sub.payload).ok()?;
    let mut payload = member(&mut root, 1)?;
    let mut content = oneof(&mut payload, 1)?;
    let mut last = None;
    while let Some(f) = content.next_field().ok()? {
        last = Some((f.number, f.nested(&content).ok()?));
    }
    let (number, mut body) = last?;
    match number {
        // `stickerType = 1`: the small, medium and large like.
        1 => matches!(int_field(&mut body, 1)?, 1..=3).then(|| Content::Text(MessageText::plain("\u{1f44d}"))),
        // `screenshotType = 1`: a picture or a recording.
        3 => match int_field(&mut body, 1)? {
            1 => Some(Content::Screenshot { recording: false }),
            2 => Some(Content::Screenshot { recording: true }),
            _ => None,
        },
        6 => played(&mut body),
        8 => gallery(&mut body),
        // `extendedContentMessage = 5`: only a share that gives a card.
        10 => {
            let share = decode_share(&mut member(&mut body, 5)?).ok()?;
            (!CALLS.contains(&share.target_type) && share.card().is_some()).then_some(Content::Share(share))
        }
        // `key = 1`.
        11 => {
            let key = decode_message_key(&mut member(&mut body, 1)?).ok()?;
            key.id.as_deref().is_some_and(|id| !id.is_empty()).then_some(Content::Bump(key))
        }
        // `textContent = 4`, in a oneof with a sticker (5) and a video (6). The note's own words
        // (`noteText = 2`) are not read.
        13 => {
            let mut text = None;
            while let Some(f) = body.next_field().ok()? {
                match f.number {
                    4 => text = Some(f.nested(&body).ok()?),
                    5 | 6 => text = None,
                    _ => {}
                }
            }
            let text = decode_message_text(&mut text?).ok()?;
            (!text.text.is_empty()).then_some(Content::Text(text))
        }
        _ => None,
    }
}

/// `key = 1`, `actionType = 3`: only that it was played (0). The other actions are not read.
fn played(body: &mut Reader<'_>) -> Option<Content> {
    let (mut key, mut action) = (None, None);
    while let Some(f) = body.next_field().ok()? {
        match f.number {
            1 => key = Some(decode_message_key(&mut f.nested(body).ok()?).ok()?),
            3 => action = Some(f.int32().ok()?),
            _ => {}
        }
    }
    let key = key.filter(|key| key.id.as_deref().is_some_and(|id| !id.is_empty()))?;
    (action == Some(0)).then_some(Content::ViewOncePlayed(key))
}

/// `images = 1`, repeated. One picture that can be read is that picture; anything else that was
/// sent is named as camera media. `None` without any picture.
fn gallery(body: &mut Reader<'_>) -> Option<Content> {
    let (mut count, mut picture) = (0, None);
    while let Some(f) = body.next_field().ok()? {
        if f.number != 1 {
            continue;
        }
        body.check_repeated(1, count).ok()?;
        count += 1;
        let mut image = f.nested(body).ok()?;
        let sub = decode_sub_protocol(&mut image).ok()?;
        let readable = sub.version == Some(MEDIA_TRANSPORT_VERSION)
            && body.child(sub.payload).is_ok_and(|mut transport| well_formed(&mut transport));
        picture = readable.then(|| MediaStub {
            kind: Some(MediaKind::Image),
            transport_version: sub.version,
            transport_payload: sub.payload.to_vec(),
            ..MediaStub::default()
        });
    }
    match (count, picture) {
        (0, _) => None,
        (1, Some(picture)) => Some(Content::Media(picture)),
        _ => Some(Content::Unshown(Unshown::Media)),
    }
}

/// The last integer in `field`, or 0. `None` when the bytes do not parse.
fn int_field(r: &mut Reader<'_>, field: u32) -> Option<i32> {
    let mut out = 0;
    while let Some(f) = r.next_field().ok()? {
        if f.number == field {
            out = f.int32().ok()?;
        }
    }
    Some(out)
}

/// The nested message in `field`, the last one winning.
pub(super) fn member<'a>(r: &mut Reader<'a>, field: u32) -> Option<Reader<'a>> {
    let mut out = None;
    while let Some(f) = r.next_field().ok()? {
        if f.number == field {
            out = Some(f.nested(r).ok()?);
        }
    }
    out
}

/// The nested message in `field` of a oneof: any later field replaces it.
pub(super) fn oneof<'a>(r: &mut Reader<'a>, field: u32) -> Option<Reader<'a>> {
    let mut out = None;
    while let Some(f) = r.next_field().ok()? {
        out = if f.number == field { Some(f.nested(r).ok()?) } else { None };
    }
    out
}

fn decode_share(r: &mut Reader<'_>) -> Result<Share, WireError> {
    let mut out = Share::default();
    let mut previews = 0;
    let (mut story, mut said) = (Story::default(), None);
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut associated = f.nested(r)?;
                said = Some(decode_sub_protocol(&mut associated)?.payload.to_vec());
            }
            4 => story.card = f.owned_string()?,
            5 => story.expires = f.int64()?,
            19 => story.sent_with = f.owned_string()?,
            2 => out.target_type = f.int32()?,
            7 => {
                r.check_repeated(7, out.actions.len())?;
                if out.actions.len() == MAX_ACTIONS {
                    continue;
                }
                let mut action = f.nested(r)?;
                let (mut native, mut url) = (None, None);
                while let Some(a) = action.next_field()? {
                    match a.number {
                        3 => url = Some(a.owned_string()?),
                        4 => native = Some(a.owned_string()?),
                        _ => {}
                    }
                }
                out.actions.push((native, url));
            }
            8 => {
                r.check_repeated(8, previews)?;
                previews += 1;
                if previews == 1 {
                    let mut preview = f.nested(r)?;
                    let sub = decode_sub_protocol(&mut preview)?;
                    out.preview = (!sub.payload.is_empty() && sub.payload.len() <= MAX_PREVIEW_BYTES)
                        .then(|| sub.payload.to_vec());
                }
            }
            9 => out.title = Some(f.owned_string()?),
            10 => out.subtitle = Some(f.owned_string()?),
            15 => out.header_title = Some(f.owned_string()?),
            20 => out.message_text = Some(f.owned_string()?),
            21 => out.header_subtitle = Some(f.owned_string()?),
            22 => out.content = Some(f.owned_string()?).filter(|text| text.len() <= link_card::MAX_CONTENT_BYTES),
            23 => out.reference = Some(f.owned_string()?).filter(|text| (1..=MAX_REFERENCE_BYTES).contains(&text.len())),
            _ => {}
        }
    }
    if out.target_type != ASKED_FOR {
        out.reference = None;
    }
    if out.target_type == STORY_REPLY {
        out.story = Some(story).filter(|story| !story.card.is_empty());
        // The answer itself is a message of its own inside the card.
        if out.message_text.as_deref().is_none_or(str::is_empty)
            && let Some(Ok((_, Content::Text(text)))) = said.as_deref().map(super::decode::decode_application_content) {
            out.message_text = Some(text.text);
        }
    }
    Ok(out)
}
