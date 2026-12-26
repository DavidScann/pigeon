//! Full decode chain: decrypted Signal plaintext to typed content.
//!
//! `MessageTransport` (application payload version 2)
//! → `MessageApplication` (consumer sub-protocol version 1)
//! → `ConsumerApplication` → `Content`.
//!
//! Field numbers are cited in [`super::transport`], [`super::application`] and
//! [`super::content`]. Version dispatch follows whatsmeow's `armadillomessage.go`:
//! application payload version 2 is the Facebook/Messenger path; version 3 is
//! Instagram and is rejected here.

use core::fmt;

use super::application::{ApplicationMeta, ApplicationPayload, decode_application};
use super::content::{Content, decode_consumer};
use super::share;
use super::sync;
use super::transport::{TransportMeta, decode_transport};
use super::wire::{Limits, Reader, WireError};

/// Version of `MessageTransport.payload.applicationPayload` for Messenger.
pub const APPLICATION_PAYLOAD_VERSION: i32 = 2;
/// Version of `SubProtocolPayload.consumerMessage`.
pub const CONSUMER_APPLICATION_VERSION: i32 = 1;

/// Failure while decoding a decrypted message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DecodeError {
    /// Malformed protobuf in the named layer.
    Wire { layer: &'static str, source: WireError },
    /// A layer that must be present is absent.
    MissingLayer(&'static str),
    /// A sub-protocol carries a version this decoder does not handle.
    UnsupportedVersion { layer: &'static str, version: Option<i32> },
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wire { layer, source } => write!(f, "{layer}: {source}"),
            Self::MissingLayer(layer) => write!(f, "missing {layer}"),
            Self::UnsupportedVersion { layer, version: Some(v) } => write!(f, "{layer}: unsupported version {v}"),
            Self::UnsupportedVersion { layer, version: None } => write!(f, "{layer}: missing version"),
        }
    }
}

impl std::error::Error for DecodeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Wire { source, .. } => Some(source),
            _ => None,
        }
    }
}

fn in_layer(layer: &'static str) -> impl FnOnce(WireError) -> DecodeError {
    move |source| DecodeError::Wire { layer, source }
}

/// A fully decoded message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedMessage {
    /// Transport metadata: padding length, DSM, sender key distribution.
    pub transport: TransportMeta,
    /// Application metadata: quoted message, franking key, group id, and so on.
    pub application: ApplicationMeta,
    pub content: Content,
}

/// Decode with the default [`Limits`].
pub fn decode_message(plaintext: &[u8]) -> Result<DecodedMessage, DecodeError> {
    decode_message_with_limits(plaintext, Limits::default())
}

/// Decode decrypted Signal plaintext. Never panics on malformed input.
pub fn decode_message_with_limits(plaintext: &[u8], limits: Limits) -> Result<DecodedMessage, DecodeError> {
    let mut root = Reader::new(plaintext, limits).map_err(in_layer("MessageTransport"))?;
    let transport = decode_transport(&mut root).map_err(in_layer("MessageTransport"))?;

    let app = transport.application_payload.ok_or(DecodeError::MissingLayer("applicationPayload"))?;
    if app.version != Some(APPLICATION_PAYLOAD_VERSION) {
        return Err(DecodeError::UnsupportedVersion { layer: "applicationPayload", version: app.version });
    }
    let app_reader = root.child(app.payload).map_err(in_layer("MessageApplication"))?;
    let (application, content) = application_content(app_reader)?;

    Ok(DecodedMessage { transport: transport.meta, application, content })
}

/// Decode a bare `MessageApplication`, with no transport around it: the form stored
/// message history holds. Never panics on malformed input.
pub fn decode_application_content(bytes: &[u8]) -> Result<(ApplicationMeta, Content), DecodeError> {
    let reader = Reader::new(bytes, Limits::default()).map_err(in_layer("MessageApplication"))?;
    application_content(reader)
}

fn application_content(mut app_reader: Reader<'_>) -> Result<(ApplicationMeta, Content), DecodeError> {
    let application = decode_application(&mut app_reader).map_err(in_layer("MessageApplication"))?;

    let content = match application.payload {
        ApplicationPayload::Consumer(consumer) => {
            if consumer.version != Some(CONSUMER_APPLICATION_VERSION) {
                return Err(DecodeError::UnsupportedVersion { layer: "consumerMessage", version: consumer.version });
            }
            let mut r = app_reader.child(consumer.payload).map_err(in_layer("ConsumerApplication"))?;
            decode_consumer(&mut r).map_err(in_layer("ConsumerApplication"))?
        }
        ApplicationPayload::Armadillo(armadillo) if let Some(actions) = sync::decode(&app_reader, armadillo) => {
            Content::Sync(actions)
        }
        ApplicationPayload::Armadillo(armadillo) => share::decode(&app_reader, armadillo)
            .map(|share| match (share.place(), share.contact()) {
                (Some(place), _) => Content::Place(place),
                (None, Some(contact)) => Content::Contact(contact),
                (None, None) => Content::Share(share),
            })
            .or_else(|| share::camera_media(&app_reader, armadillo))
            .or_else(|| share::other(&app_reader, armadillo))
            .unwrap_or(Content::Unsupported("armadillo")),
        ApplicationPayload::Other(kind) => Content::Unsupported(kind),
        ApplicationPayload::Missing => Content::Unsupported("empty"),
    };

    Ok((application.meta, content))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e2ee_message::content::{MediaKind, MediaStub, Unshown};
    use crate::e2ee_message::wire::Writer;

    /// Length-delimited field, hand-encoded (independent of `Writer`).
    fn ld(field: u8, body: &[u8]) -> Vec<u8> {
        assert!(body.len() < 128 && field < 16);
        let mut out = vec![(field << 3) | 2, body.len() as u8];
        out.extend_from_slice(body);
        out
    }

    fn cat(parts: &[Vec<u8>]) -> Vec<u8> {
        parts.concat()
    }

    /// Hand-built fixture: "hi" nested as in the layer tree of the notes (§3.3).
    fn synthetic_hi() -> Vec<u8> {
        // ConsumerApplication{ payload(1){ content(1){ messageText(1){ text(1)="hi" } } } }
        let consumer = ld(1, &ld(1, &ld(1, &ld(1, b"hi"))));
        assert_eq!(consumer, [0x0a, 0x08, 0x0a, 0x06, 0x0a, 0x04, 0x0a, 0x02, b'h', b'i']);
        // SubProtocol{ payload(1)=consumer, version(2)=1 }
        let consumer_sub = cat(&[ld(1, &consumer), vec![0x10, 0x01]]);
        // MessageApplication{ payload(1){ subProtocol(4){ futureProof(1)=0, consumerMessage(2) } },
        //                     metadata(2){ frankingKey(8), frankingVersion(9)=0 } }
        let sub_payload = cat(&[vec![0x08, 0x00], ld(2, &consumer_sub)]);
        let app = cat(&[
            ld(1, &ld(4, &sub_payload)),
            ld(2, &cat(&[ld(8, &[0xAA; 32]), vec![0x48, 0x00]])),
        ]);
        // MessageTransport{ payload(1){ applicationPayload(1){ payload=app, version=2 }, futureProof(3)=0 },
        //                   protocol(2){ integral(1){ padding(1)=03 03 03, DSM(2){destinationJID, phash} } ,
        //                                ancillary(2){ skdm(2){ groupID, bytes } } } }
        let app_sub = cat(&[ld(1, &app), vec![0x10, 0x02]]);
        let payload = cat(&[ld(1, &app_sub), vec![0x18, 0x00]]);
        let dsm = cat(&[ld(1, b"4242@msgr"), ld(2, b"")]);
        let integral = cat(&[ld(1, &[3, 3, 3]), ld(2, &dsm)]);
        let skdm = cat(&[ld(1, b"grp"), ld(2, &[1, 2, 3, 4])]);
        let protocol = cat(&[ld(1, &integral), ld(2, &ld(2, &skdm))]);
        cat(&[ld(1, &payload), ld(2, &protocol)])
    }

    #[test]
    fn decodes_synthetic_fixture() {
        let msg = decode_message(&synthetic_hi()).unwrap();
        assert_eq!(msg.content.plain_text(), Some("hi"));
        assert_eq!(msg.transport.padding_len, 3);
        assert_eq!(msg.transport.dsm.as_ref().unwrap().destination_jid.as_deref(), Some("4242@msgr"));
        let skdm = msg.transport.sender_key_distribution.as_ref().unwrap();
        assert_eq!(skdm.group_id.as_deref(), Some("grp"));
        assert_eq!(skdm.distribution_message, vec![1, 2, 3, 4]);
        assert_eq!(msg.application.franking_key.as_deref(), Some(&[0xAA; 32][..]));
        assert_eq!(msg.application.franking_version, Some(0));
    }

    #[test]
    fn every_truncation_is_a_typed_error_or_a_clean_decode() {
        let bytes = synthetic_hi();
        for cut in 0..bytes.len() {
            // Must never panic; a cut at a field boundary may still decode.
            let _ = decode_message(&bytes[..cut]);
        }
        assert!(decode_message(&bytes[..bytes.len() - 1]).is_err());
    }

    #[test]
    fn rejects_wrong_versions_and_missing_layers() {
        assert_eq!(decode_message(&[]).unwrap_err(), DecodeError::MissingLayer("applicationPayload"));

        let wrap = |app_version: i32, consumer_version: i32| {
            let mut consumer_sub = Writer::new();
            consumer_sub.bytes(1, &ld(1, &ld(1, &ld(1, &ld(1, b"x"))))).int32(2, consumer_version);
            let mut sp = Writer::new();
            sp.message(2, &consumer_sub);
            let mut p = Writer::new();
            p.message(4, &sp);
            let mut app = Writer::new();
            app.message(1, &p);
            let mut app_sub = Writer::new();
            app_sub.bytes(1, app.as_slice()).int32(2, app_version);
            let mut payload = Writer::new();
            payload.message(1, &app_sub);
            let mut top = Writer::new();
            top.message(1, &payload);
            top.finish()
        };
        assert!(decode_message(&wrap(2, 1)).is_ok());
        assert_eq!(
            decode_message(&wrap(3, 1)).unwrap_err(),
            DecodeError::UnsupportedVersion { layer: "applicationPayload", version: Some(3) }
        );
        assert_eq!(
            decode_message(&wrap(2, 7)).unwrap_err(),
            DecodeError::UnsupportedVersion { layer: "consumerMessage", version: Some(7) }
        );
    }

    #[test]
    fn armadillo_and_other_subprotocols_are_unsupported_kinds() {
        let mut inner = Writer::new();
        inner.bytes(1, b"xma").int32(2, 1);
        let mut sp = Writer::new();
        sp.message(7, &inner);
        let mut p = Writer::new();
        p.message(4, &sp);
        let mut app = Writer::new();
        app.message(1, &p);
        let mut app_sub = Writer::new();
        app_sub.bytes(1, app.as_slice()).int32(2, 2);
        let mut payload = Writer::new();
        payload.message(1, &app_sub);
        let mut top = Writer::new();
        top.message(1, &payload);
        let msg = decode_message(top.as_slice()).unwrap();
        assert_eq!(msg.content, Content::Unsupported("armadillo"));
    }

    /// A message whose sub-protocol is `armadillo`, holding `body` at `version`.
    fn armadillo(body: &[u8], version: i32) -> Vec<u8> {
        let mut inner = Writer::new();
        inner.bytes(1, body).int32(2, version);
        let mut sp = Writer::new();
        sp.message(7, &inner);
        let mut p = Writer::new();
        p.message(4, &sp);
        let mut app = Writer::new();
        app.message(1, &p);
        let mut app_sub = Writer::new();
        app_sub.bytes(1, app.as_slice()).int32(2, 2);
        let mut payload = Writer::new();
        payload.message(1, &app_sub);
        let mut top = Writer::new();
        top.message(1, &payload);
        top.finish()
    }

    /// `Armadillo{ payload{ content{ extendedContentMessage } } }`
    fn extended(target_type: i32, fill: impl Fn(&mut Writer)) -> Vec<u8> {
        let mut share = Writer::new();
        share.int32(2, target_type);
        fill(&mut share);
        let mut content = Writer::new();
        content.message(4, &share);
        let mut payload = Writer::new();
        payload.message(1, &content);
        let mut root = Writer::new();
        root.message(1, &payload);
        root.finish()
    }

    fn content(body: &[u8]) -> Content {
        decode_message(&armadillo(body, 1)).unwrap().content
    }

    #[test]
    fn a_shared_post_is_read_at_its_field_numbers() {
        let body = extended(1000, |share| {
            let mut action = Writer::new();
            action.string(2, "View").string(3, "https://l.facebook.com/l.php?u=https%3A%2F%2Fexample.org%2Fpost").string(4, "fb://post/1");
            let mut preview = Writer::new();
            preview.bytes(1, b"descriptor").int32(2, 2);
            share.message(7, &action).message(8, &preview).message(8, &Writer::new())
                .string(9, "Title").string(10, "Subtitle").string(15, "Header").string(20, "Look").string(21, "Under");
        });
        let Content::Share(share) = content(&body) else { panic!() };
        assert_eq!(share.message_text.as_deref(), Some("Look"));
        assert_eq!((share.header_title.as_deref(), share.header_subtitle.as_deref()), (Some("Header"), Some("Under")));
        assert_eq!(share.preview.as_deref(), Some(&b"descriptor"[..]));
        let card = share.card().unwrap();
        assert!(card.shared);
        assert_eq!((card.title.as_str(), card.subtitle.as_str()), ("Title", "Subtitle"));
        // The native address is not a web address, so the action address is used and unwrapped.
        assert_eq!((card.url.as_str(), card.host.as_str()), ("https://example.org/post", "example.org"));
        let debug = format!("{share:?}");
        for private in ["Title", "Look", "example", "descriptor"] {
            assert!(!debug.contains(private));
        }
    }

    fn location_share(url: &str, typed: Option<&str>) -> Vec<u8> {
        extended(2003, |share| {
            let mut action = Writer::new();
            action.int32(1, 11).string(4, url);
            share.message(7, &action).string(9, "Synthetic café").string(10, "1 Example Street");
            if let Some(typed) = typed {
                share.string(20, typed);
            }
        })
    }

    #[test]
    fn what_we_send_as_a_location_reads_back_as_the_same_place() {
        let point = crate::e2ee_message::Point::new(-10.25, 106.123_456_7).unwrap();
        let timer = crate::e2ee_message::EphemeralSetting {
            expiration_secs: 60, setting_timestamp: Some(1), reset: None, kind: 1,
        };
        for stated in [None, Some(&timer)] {
            let application = crate::e2ee_message::encode::encode_location_application(point, &[7; 32], stated, None).unwrap();
            let transport = crate::e2ee_message::encode::encode_transport(&application, 3, None).unwrap();
            let decoded = decode_message(&transport).unwrap();
            let Content::Place(place) = decoded.content else { panic!() };
            assert_eq!((place.latitude_e7, place.longitude_e7, place.live), (-102_500_000, 1_061_234_570, false));
            assert_eq!((place.name.as_str(), place.address.as_str(), place.typed), ("", "", None));
            assert_eq!(decoded.application.franking_key.as_deref(), Some(&[7; 32][..]));
            assert_eq!(decoded.application.ephemeral.is_some(), stated.is_some());
        }
    }

    #[test]
    fn a_location_share_with_a_readable_point_is_a_place() {
        let body = location_share("messenger://location_share?lat=10.5&long=-106.25", Some("meet here"));
        let Content::Place(place) = content(&body) else { panic!() };
        assert_eq!((place.latitude_e7, place.longitude_e7, place.live), (105_000_000, -1_062_500_000, false));
        assert_eq!((place.name.as_str(), place.address.as_str()), ("Synthetic café", "1 Example Street"));
        assert_eq!(place.typed.as_deref(), Some("meet here"));
        assert!(!format!("{place:?}").contains("meet"));
        // A point that cannot be read leaves the share as it always was.
        for url in ["messenger://location_share?lat=91&long=0", "messenger://location_share?lat=NaN&long=0",
            "https://example.org/?lat=1&long=2", "messenger://location_share?long=2"]
        {
            assert!(matches!(content(&location_share(url, None)), Content::Share(share) if share.card().is_some()), "{url}");
        }
        // The same button on any other share is not a place.
        let body = extended(1000, |share| {
            let mut action = Writer::new();
            action.string(4, "messenger://location_share?lat=1&long=2");
            share.message(7, &action).string(9, "Post");
        });
        assert!(matches!(content(&body), Content::Share(_)));
    }

    #[test]
    fn a_contact_share_that_states_a_way_to_reach_someone_is_a_contact() {
        let contact = |target: i32, sub: &str| extended(target, |share| {
            let mut action = Writer::new();
            action.string(3, "mailto:sample@example.org");
            share.message(7, &action).string(9, "Sample Person").string(10, sub).string(20, "here");
        });
        let Content::Contact(found) = content(&contact(2010, "+1 555 010 0199")) else { panic!() };
        assert_eq!((found.name.as_str(), found.typed.as_deref(), found.details.len()), ("Sample Person", Some("here"), 2));
        // Nothing to reach them by leaves the card it always was, as does any other share.
        let none = extended(2010, |share| { share.string(9, "Sample Person").string(10, "Sample words"); });
        assert!(matches!(content(&none), Content::Share(_)));
        assert!(matches!(content(&contact(1000, "+1 555 010 0199")), Content::Share(_)));
    }

    #[test]
    fn an_unknown_target_is_a_generic_card_and_a_link_share_is_a_link() {
        let body = extended(31_337, |share| { share.string(9, "Something"); });
        let Content::Share(share) = content(&body) else { panic!() };
        assert!(share.card().unwrap().shared);
        let body = extended(2000, |share| { share.string(9, "Page"); });
        let Content::Share(share) = content(&body) else { panic!() };
        assert!(!share.card().unwrap().shared);
        // Neither text nor a usable address: nothing to show.
        let body = extended(1000, |share| {
            let mut action = Writer::new();
            action.string(4, "fb://post/1").string(3, "javascript:x");
            share.message(7, &action);
        });
        let Content::Share(share) = content(&body) else { panic!() };
        assert_eq!(share.card(), None);
    }

    #[test]
    fn what_we_answer_a_note_or_story_with_reads_back() {
        use crate::e2ee_message::{Share, share::Story, encode::{encode_link_application, encode_note_reply_application, encode_transport}};
        let read = |application: Vec<u8>| decode_message(&encode_transport(&application, 3, None).unwrap()).unwrap().content;
        let note = encode_note_reply_application("an answer", "the note", 9_000, &[7; 32], None).unwrap();
        // `noteReplyMessage (13)`: its text (2), when it ends (3) and the answer (4).
        let body = [&[0x6a, 26, 0x12, 10, 0x0a, 8][..], b"the note", &[0x18, 0xa8, 0x46, 0x22, 11, 0x0a, 9], b"an answer"].concat();
        assert!(note.windows(body.len() - 2).any(|at| at == &body[2..]), "{note:x?}");
        let Content::Text(text) = read(note) else { panic!() };
        assert_eq!(text.text, "an answer");
        assert!(encode_note_reply_application("", "the note", 1, &[7; 32], None).is_err());

        let card = Share { target_type: 1001, message_text: Some("nice".into()), preview: Some(b"descriptor".to_vec()),
            actions: vec![(Some("https://www.facebook.com/stories/1".into()), None)], story: Some(Story { card: "55".into(), expires: 900, sent_with: "an-id".into() }), ..Share::default() };
        let bytes = encode_link_application(&card, None, &[7; 32], None).unwrap();
        // `targetType (2)`, `targetID (4)`, `targetExpiringAtSec (5)`, and `xmaLayoutType (6)`, without which Messenger drops it.
        assert!(bytes.windows(12).any(|at| at == [0x10, 0xe9, 7, 0x22, 2, b'5', b'5', 0x28, 0x84, 7, 0x30, 0]), "{bytes:x?}");
        let Content::Share(found) = read(bytes) else { panic!() };
        assert_eq!(found, card);
        assert_eq!(found.card().unwrap().title, "Story");
    }

    #[test]
    fn what_we_send_as_a_bump_reads_back_as_the_same_key() {
        use crate::e2ee_message::{common::MessageKey, encode::{encode_bump_application, encode_transport}};
        let key = MessageKey { remote_jid: Some("200@msgr".into()), from_me: Some(false), id: Some("m1".into()), participant: None };
        let transport = encode_transport(&encode_bump_application(&key, &[7; 32], None).unwrap(), 3, None).unwrap();
        assert_eq!(decode_message(&transport).unwrap().content, Content::Bump(key));
        assert!(encode_bump_application(&MessageKey::default(), &[7; 32], None).is_err());
    }

    #[test]
    fn a_share_may_carry_its_content_or_only_what_to_ask_with() {
        let share = |target: i32, field: u32, text: &str| {
            let body = extended(target, |share| { share.string(field, text); });
            let Content::Share(share) = content(&body) else { panic!() };
            share
        };
        let named = share(2006, 23, r#"{"fetch_params":{"id":"SECRET"}}"#);
        assert_eq!(named.card(), None);
        assert_eq!(named.reference.as_deref(), Some(r#"{"fetch_params":{"id":"SECRET"}}"#));
        assert!(!format!("{named:?}").contains("SECRET"));
        assert_eq!(share(1000, 23, "x").reference, None, "only one kind is asked for");
        assert_eq!(share(2006, 23, &"x".repeat(20_000)).reference, None);
        assert_eq!(share(4000, 22, r#"{"title":"A reel"}"#).card().unwrap().title, "A reel");
    }

    #[test]
    fn camera_media_is_named_by_whether_it_stays() {
        let raven = |member: u32, ephemeral: i32, media: u32| {
            let mut picture = Writer::new();
            picture.bytes(1, b"synthetic").int32(2, 1);
            let mut raven = Writer::new();
            if ephemeral != 0 {
                raven.int32(1, ephemeral);
            }
            raven.message(media, &picture);
            let mut content = Writer::new();
            content.message(member, &raven);
            let mut payload = Writer::new();
            payload.message(1, &content);
            let mut root = Writer::new();
            root.message(1, &payload);
            root.finish()
        };
        for member in [5, 14] {
            for media in [2, 3] {
                for (ephemeral, kind) in [(0, Unshown::ViewOnce), (1, Unshown::ViewOnce), (2, Unshown::Media), (9, Unshown::Media)] {
                    assert_eq!(content(&raven(member, ephemeral, media)), Content::Unshown(kind), "{member} {media} {ephemeral}");
                }
            }
            // No picture or video: nothing says that anything was sent.
            assert_eq!(content(&raven(member, 0, 7)), Content::Unsupported("armadillo"));
        }
        // Another member with the same body, and another version.
        assert_eq!(content(&raven(6, 0, 2)), Content::Unsupported("armadillo"));
        let other = decode_message(&armadillo(&raven(5, 0, 2), 2)).unwrap().content;
        assert_eq!(other, Content::Unsupported("armadillo"));
    }

    #[test]
    fn readable_camera_media_is_a_picture_a_view_once_one_or_a_line() {
        // A transport that parses: one field.
        let transport = [0x0a, 0x01, b'x'];
        let raven = |ephemeral: Option<i32>, member: u32, payload: &[u8], version: i32| {
            let mut sub = Writer::new();
            sub.bytes(1, payload).int32(2, version);
            let mut raven = Writer::new();
            if let Some(ephemeral) = ephemeral {
                raven.int32(1, ephemeral);
            }
            raven.message(member, &sub);
            raven
        };
        for member in [5, 14] {
            for (field, kind) in [(2, MediaKind::Image), (3, MediaKind::Video)] {
                let read = |ephemeral| content(&wrapped(member, &raven(ephemeral, field, &transport, 1)));
                let stub = |view_once| MediaStub { kind: Some(kind), view_once, transport_version: Some(1),
                    transport_payload: transport.to_vec(), ..MediaStub::default() };
                // Absent is the first value, view once.
                for ephemeral in [None, Some(0)] {
                    assert_eq!(read(ephemeral), Content::ViewOnce { media: stub(true), replay: false });
                }
                assert_eq!(read(Some(1)), Content::ViewOnce { media: stub(true), replay: true });
                assert_eq!(read(Some(2)), Content::Media(stub(false)));
                assert_eq!(read(Some(9)), Content::Unshown(Unshown::Media));
                // A transport that cannot be read, or another version of it, leaves the line.
                for (payload, version) in [(&[0xff][..], 1), (&[], 1), (&transport[..], 2)] {
                    let broken = |ephemeral| content(&wrapped(member, &raven(Some(ephemeral), field, payload, version)));
                    assert_eq!(broken(0), Content::Unshown(Unshown::ViewOnce));
                    assert_eq!(broken(2), Content::Unshown(Unshown::Media));
                }
            }
        }
        only_version_one(&wrapped(14, &raven(Some(0), 2, &transport, 1)));
    }

    #[test]
    fn a_played_notice_names_the_message_and_other_actions_are_not_read() {
        let notice = |id: Option<&str>, action: Option<i32>| written(|body| {
            if let Some(id) = id {
                body.message(1, &written(|key| { key.boolean(2, false).string(3, id); }));
            }
            body.uint64(2, 1_700_000_000_000);
            if let Some(action) = action {
                body.int32(3, action);
            }
        });
        let Content::ViewOncePlayed(key) = content(&wrapped(6, &notice(Some("m1"), Some(0)))) else { panic!() };
        assert_eq!((key.id.as_deref(), key.from_me), (Some("m1"), Some(false)));
        for body in [notice(Some("m1"), Some(1)), notice(Some("m1"), Some(2)), notice(Some("m1"), None),
            notice(Some(""), Some(0)), notice(None, Some(0)), written(|body| { body.bytes(1, &[0xff]).int32(3, 0); })] {
            refused(6, &body);
        }
        only_version_one(&wrapped(6, &notice(Some("m1"), Some(0))));
    }

    /// `Armadillo{ payload{ content{ <member> } } }`
    fn wrapped(member: u32, body: &Writer) -> Vec<u8> {
        let mut content = Writer::new();
        content.message(member, body);
        let mut payload = Writer::new();
        payload.message(1, &content);
        let mut root = Writer::new();
        root.message(1, &payload);
        root.finish()
    }

    fn written(fill: impl Fn(&mut Writer)) -> Writer {
        let mut out = Writer::new();
        fill(&mut out);
        out
    }

    /// The member decodes to nothing: unsupported, also at another version and when cut short.
    fn refused(member: u32, body: &Writer) {
        assert_eq!(content(&wrapped(member, body)), Content::Unsupported("armadillo"), "{member}");
    }

    fn only_version_one(body: &[u8]) {
        for version in [0, 2] {
            assert_eq!(decode_message(&armadillo(body, version)).unwrap().content, Content::Unsupported("armadillo"));
        }
        for cut in 0..body.len() {
            let _ = content(&body[..cut]);
        }
    }

    #[test]
    fn a_like_sticker_is_a_thumbs_up_message() {
        for size in 1..=3 {
            let body = wrapped(1, &written(|w| { w.int32(1, size); }));
            assert_eq!(content(&body).plain_text(), Some("\u{1f44d}"));
            only_version_one(&body);
        }
        refused(1, &Writer::new());
        refused(1, &written(|w| { w.int32(1, 4); }));
        refused(1, &written(|w| { w.string(1, "1"); }));
    }

    #[test]
    fn a_screenshot_and_a_recording_are_told_apart() {
        for (kind, recording) in [(1, false), (2, true)] {
            let body = wrapped(3, &written(|w| { w.int32(1, kind); }));
            assert_eq!(content(&body), Content::Screenshot { recording });
            only_version_one(&body);
        }
        refused(3, &Writer::new());
        refused(3, &written(|w| { w.int32(1, 3); }));
    }

    #[test]
    fn a_gallery_of_one_picture_is_that_picture() {
        let image = |version: i32, payload: &[u8]| written(|w| { w.bytes(1, payload).int32(2, version); });
        let gallery = |images: &[Writer]| written(|w| for image in images { w.message(1, image); });
        let good = image(1, &[0x08, 0x01]);
        let body = wrapped(8, &gallery(&[image(1, &[0x08, 0x01])]));
        let Content::Media(stub) = content(&body) else { panic!() };
        assert_eq!((stub.kind, stub.transport_version, stub.transport_payload.as_slice()),
            (Some(crate::e2ee_message::MediaKind::Image), Some(1), &[0x08, 0x01][..]));
        only_version_one(&body);
        for images in [vec![good, image(1, &[0x08, 0x02])], vec![image(2, &[0x08, 0x01])], vec![image(1, &[])],
            vec![image(1, &[0xff])]]
        {
            assert_eq!(content(&wrapped(8, &gallery(&images))), Content::Unshown(Unshown::Media));
        }
        refused(8, &Writer::new());
        refused(8, &written(|w| { w.bytes(1, &[0xff]); }));
    }

    #[test]
    fn a_payment_is_shown_only_as_the_card_it_carries() {
        let payment = |target: i32, title: &str| written(|w| {
            let share = written(|share| {
                share.int32(2, target);
                if !title.is_empty() {
                    share.string(9, title);
                }
            });
            w.int32(1, 7).message(5, &share);
        });
        let body = wrapped(10, &payment(1000, "Synthetic payment"));
        assert!(matches!(content(&body), Content::Share(share) if share.card().is_some()));
        only_version_one(&body);
        refused(10, &payment(1000, ""));
        refused(10, &payment(3000, "Call"));
        refused(10, &written(|w| { w.int32(1, 7); }));
        refused(10, &written(|w| { w.bytes(5, &[0xff]); }));
    }

    #[test]
    fn a_bump_names_the_message_it_brings_up() {
        let bump = |id: &str| written(|w| { w.message(1, &written(|key| { key.string(3, id); })); });
        let body = wrapped(11, &bump("synthetic-target"));
        let Content::Bump(key) = content(&body) else { panic!() };
        assert_eq!(key.id.as_deref(), Some("synthetic-target"));
        only_version_one(&body);
        refused(11, &bump(""));
        refused(11, &Writer::new());
        refused(11, &written(|w| { w.bytes(1, &[0xff]); }));
    }

    #[test]
    fn a_reply_to_a_note_is_its_text() {
        let words = |text: &str| written(|w| { w.string(1, text); });
        let body = wrapped(13, &written(|w| {
            w.string(1, "note").message(2, &words("Secret note")).message(4, &words("Secret reply"));
        }));
        let found = content(&body);
        assert_eq!(found.plain_text(), Some("Secret reply"));
        assert!(!format!("{found:?}").contains("Secret"));
        only_version_one(&body);
        // No reply text, or a sticker or video that replaced it in the oneof.
        refused(13, &written(|w| { w.message(2, &words("note")); }));
        refused(13, &written(|w| { w.message(4, &words("")); }));
        for later in [5, 6] {
            refused(13, &written(|w| { w.message(4, &words("x")).message(later, &Writer::new()); }));
        }
        refused(13, &written(|w| { w.bytes(4, &[0xff]); }));
        // The members nothing is read from.
        for member in [6, 7, 15, 18] {
            refused(member, &written(|w| { w.int32(1, 1); }));
        }
    }

    #[test]
    fn other_armadillo_content_stays_unsupported() {
        let unsupported = Content::Unsupported("armadillo");
        assert_eq!(content(b"xma"), unsupported);
        assert_eq!(content(&[]), unsupported);
        // A call record, another member of the oneof, another version and a broken string.
        assert_eq!(content(&extended(3002, |share| { share.string(9, "Call"); })), unsupported);
        let mut sticker = Writer::new();
        sticker.message(1, &Writer::new());
        let mut payload = Writer::new();
        payload.message(1, &sticker);
        let mut root = Writer::new();
        root.message(1, &payload);
        assert_eq!(content(root.as_slice()), unsupported);
        let body = extended(1000, |share| { share.string(9, "t"); });
        assert_eq!(decode_message(&armadillo(&body, 2)).unwrap().content, unsupported);
        assert_eq!(content(&extended(1000, |share| { share.bytes(9, &[0xff]); })), unsupported);
        for cut in 0..body.len() {
            let _ = content(&body[..cut]);
        }
    }

    #[test]
    fn errors_name_the_failing_layer() {
        // application bytes are garbage (truncated length)
        let app_sub = cat(&[ld(1, &[0x0a, 0x09, 0x01]), vec![0x10, 0x02]]);
        let top = ld(1, &ld(1, &app_sub));
        match decode_message(&top).unwrap_err() {
            DecodeError::Wire { layer, source } => {
                assert_eq!(layer, "MessageApplication");
                assert_eq!(source, WireError::Truncated);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn size_and_depth_limits_apply() {
        let bytes = synthetic_hi();
        let tiny = Limits { max_total: 8, ..Limits::default() };
        assert!(matches!(
            decode_message_with_limits(&bytes, tiny),
            Err(DecodeError::Wire { source: WireError::InputTooLarge { .. }, .. })
        ));
        let shallow = Limits { max_depth: 3, ..Limits::default() };
        assert!(matches!(
            decode_message_with_limits(&bytes, shallow),
            Err(DecodeError::Wire { source: WireError::DepthExceeded, .. })
        ));
    }

    #[test]
    fn debug_of_decoded_message_hides_text() {
        let msg = decode_message(&synthetic_hi()).unwrap();
        let shown = format!("{msg:?}");
        assert!(!shown.contains("\"hi\""));
        assert!(shown.contains("redacted"));
    }
}
