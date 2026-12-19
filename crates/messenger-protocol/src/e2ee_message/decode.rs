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
    let mut app_reader = root.child(app.payload).map_err(in_layer("MessageApplication"))?;
    let application = decode_application(&mut app_reader).map_err(in_layer("MessageApplication"))?;

    let content = match application.payload {
        ApplicationPayload::Consumer(consumer) => {
            if consumer.version != Some(CONSUMER_APPLICATION_VERSION) {
                return Err(DecodeError::UnsupportedVersion { layer: "consumerMessage", version: consumer.version });
            }
            let mut r = app_reader.child(consumer.payload).map_err(in_layer("ConsumerApplication"))?;
            decode_consumer(&mut r).map_err(in_layer("ConsumerApplication"))?
        }
        ApplicationPayload::Other(kind) => Content::Unsupported(kind),
        ApplicationPayload::Missing => Content::Unsupported("empty"),
    };

    Ok(DecodedMessage { transport: transport.meta, application: application.meta, content })
}

#[cfg(test)]
mod tests {
    use super::*;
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
