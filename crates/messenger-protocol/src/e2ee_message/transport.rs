//! Outer layer: `MessageTransport`.
//!
//! Mirrors `WAMsgTransport.proto` (whatsmeow). Decoded fields:
//! - `MessageTransport.payload (1).applicationPayload (1)`: a `WACommon.SubProtocol`
//!   holding the `MessageApplication` bytes.
//! - `MessageTransport.protocol (2).integral (1)`: `padding (1)` and
//!   `DSM (2) { destinationJID (1), phash (2) }`.
//! - `MessageTransport.protocol (2).ancillary (2).skdm (2)`:
//!   `SenderKeyDistributionMessage { groupID (1), axolotlSenderKeyDistributionMessage (2) }`.
//!
//! Other ancillary parts (`deviceListMetadata`, `icdc`, `backupDirective`) are skipped.

use core::fmt;

use super::common::{SubProtocolRef, decode_sub_protocol};
use super::wire::{Reader, WireError};

/// `Integral.DeviceSentMessage`: present only on copies for the sender's own other devices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeviceSentMessage {
    /// `destinationJID = 1`: the chat the message belongs to.
    pub destination_jid: Option<String>,
    /// `phash = 2`.
    pub phash: Option<String>,
}

/// `Ancillary.SenderKeyDistributionMessage`. `Debug` hides the key material.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SenderKeyDistribution {
    /// `groupID = 1`.
    pub group_id: Option<String>,
    /// `axolotlSenderKeyDistributionMessage = 2`: serialized Signal SKDM bytes.
    pub distribution_message: Vec<u8>,
}

impl fmt::Debug for SenderKeyDistribution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SenderKeyDistribution")
            .field("group_id", &self.group_id)
            .field("distribution_message", &format_args!("<redacted {} bytes>", self.distribution_message.len()))
            .finish()
    }
}

/// Transport-level metadata. The padding itself is dropped; only its length is kept.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransportMeta {
    /// Length of `integral.padding`, `0` if absent.
    pub padding_len: usize,
    pub dsm: Option<DeviceSentMessage>,
    pub sender_key_distribution: Option<SenderKeyDistribution>,
}

/// Decoded `MessageTransport`, borrowing the application bytes from the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportLayer<'a> {
    /// `payload.applicationPayload`, if present.
    pub application_payload: Option<SubProtocolRef<'a>>,
    pub meta: TransportMeta,
}

pub fn decode_transport<'a>(r: &mut Reader<'a>) -> Result<TransportLayer<'a>, WireError> {
    let mut application_payload = None;
    let mut meta = TransportMeta::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut payload = f.nested(r)?;
                while let Some(pf) = payload.next_field()? {
                    if pf.number == 1 {
                        let mut sub = pf.nested(&payload)?;
                        application_payload = Some(decode_sub_protocol(&mut sub)?);
                    }
                }
            }
            2 => {
                let mut protocol = f.nested(r)?;
                decode_protocol(&mut protocol, &mut meta)?;
            }
            _ => {}
        }
    }
    Ok(TransportLayer { application_payload, meta })
}

fn decode_protocol(r: &mut Reader<'_>, meta: &mut TransportMeta) -> Result<(), WireError> {
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut integral = f.nested(r)?;
                while let Some(i) = integral.next_field()? {
                    match i.number {
                        1 => meta.padding_len = i.bytes()?.len(),
                        2 => {
                            let mut dsm = i.nested(&integral)?;
                            meta.dsm = Some(decode_dsm(&mut dsm)?);
                        }
                        _ => {}
                    }
                }
            }
            2 => {
                let mut ancillary = f.nested(r)?;
                while let Some(a) = ancillary.next_field()? {
                    if a.number == 2 {
                        let mut skdm = a.nested(&ancillary)?;
                        meta.sender_key_distribution = Some(decode_skdm(&mut skdm)?);
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn decode_dsm(r: &mut Reader<'_>) -> Result<DeviceSentMessage, WireError> {
    let mut out = DeviceSentMessage::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => out.destination_jid = Some(f.owned_string()?),
            2 => out.phash = Some(f.owned_string()?),
            _ => {}
        }
    }
    Ok(out)
}

fn decode_skdm(r: &mut Reader<'_>) -> Result<SenderKeyDistribution, WireError> {
    let mut out = SenderKeyDistribution::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => out.group_id = Some(f.owned_string()?),
            2 => out.distribution_message = f.bytes()?.to_vec(),
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e2ee_message::wire::{Limits, Writer};

    fn decode(bytes: &[u8]) -> Result<TransportLayer<'_>, WireError> {
        decode_transport(&mut Reader::new(bytes, Limits::default()).unwrap())
    }

    #[test]
    fn decodes_payload_dsm_skdm_and_padding() {
        let mut sub = Writer::new();
        sub.bytes(1, b"APP").int32(2, 2);
        let mut payload = Writer::new();
        payload.message(1, &sub).int32(3, 0);
        let mut dsm = Writer::new();
        dsm.string(1, "123@msgr").string(2, "ph");
        let mut integral = Writer::new();
        integral.bytes(1, &[3, 3, 3]).message(2, &dsm);
        let mut skdm = Writer::new();
        skdm.string(1, "grp").bytes(2, &[9, 9]);
        let mut ancillary = Writer::new();
        ancillary.message(2, &skdm).bytes(3, b"ignored dlm");
        let mut protocol = Writer::new();
        protocol.message(1, &integral).message(2, &ancillary);
        let mut top = Writer::new();
        top.message(1, &payload).message(2, &protocol).uint64(77, 1);
        let bytes = top.finish();

        let layer = decode(&bytes).unwrap();
        let app = layer.application_payload.unwrap();
        assert_eq!((app.payload, app.version), (&b"APP"[..], Some(2)));
        assert_eq!(layer.meta.padding_len, 3);
        let dsm = layer.meta.dsm.unwrap();
        assert_eq!(dsm.destination_jid.as_deref(), Some("123@msgr"));
        assert_eq!(dsm.phash.as_deref(), Some("ph"));
        let skdm = layer.meta.sender_key_distribution.unwrap();
        assert_eq!(skdm.group_id.as_deref(), Some("grp"));
        assert_eq!(skdm.distribution_message, vec![9, 9]);
    }

    #[test]
    fn empty_transport_has_no_payload() {
        let layer = decode(&[]).unwrap();
        assert!(layer.application_payload.is_none());
        assert_eq!(layer.meta, TransportMeta::default());
    }

    #[test]
    fn skdm_debug_hides_key_bytes() {
        let skdm = SenderKeyDistribution { group_id: Some("g".into()), distribution_message: vec![0xab; 4] };
        let shown = format!("{skdm:?}");
        assert!(shown.contains("redacted 4 bytes"));
        assert!(!shown.contains("171"));
    }

    #[test]
    fn truncated_transport_is_an_error() {
        let mut sub = Writer::new();
        sub.bytes(1, b"APP");
        let mut payload = Writer::new();
        payload.message(1, &sub);
        let mut top = Writer::new();
        top.message(1, &payload);
        let bytes = top.finish();
        for cut in 1..bytes.len() {
            assert!(decode(&bytes[..cut]).is_err(), "cut {cut}");
        }
    }
}
