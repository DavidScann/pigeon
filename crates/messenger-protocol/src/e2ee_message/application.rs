//! Middle layer: `MessageApplication`.
//!
//! Mirrors `WAMsgApplication.proto` (whatsmeow). Decoded fields:
//! - `MessageApplication.payload (1).subProtocol (4)`: `SubProtocolPayload`, a oneof of
//!   `consumerMessage (2)`, `businessMessage (3)`, `paymentMessage (4)`,
//!   `multiDevice (5)`, `voip (6)` and `armadillo (7)`, each a `WACommon.SubProtocol`.
//! - `MessageApplication.metadata (2)`: `Metadata` (`forwardingScore`, `isForwarded`,
//!   `frankingKey`, `frankingVersion`, `quotedMessage`, `threadType`, `groupID`, and the
//!   `chatEphemeralSetting` expiration). The quoted message's own payload is not decoded.
//!
//! `payload.coreContent (1)`, `signal (2)` and `applicationData (3)` are reported as unsupported.

use core::fmt;

use super::common::{Redacted, SubProtocolRef, decode_sub_protocol};
use super::wire::{Reader, WireError};

/// `Metadata.ThreadType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadType {
    Default,
    VanishMode,
    DisappearingMessages,
    Unknown(i32),
}

impl ThreadType {
    fn from_i32(v: i32) -> Self {
        match v {
            0 => Self::Default,
            1 => Self::VanishMode,
            2 => Self::DisappearingMessages,
            other => Self::Unknown(other),
        }
    }
}

/// `Metadata.QuotedMessage` reply context (without the quoted payload).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct QuotedRef {
    /// `stanzaID = 1`.
    pub stanza_id: Option<String>,
    /// `remoteJID = 2`.
    pub remote_jid: Option<String>,
    /// `participant = 3`.
    pub participant: Option<String>,
}

impl fmt::Debug for QuotedRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QuotedRef")
            .field("stanza_id", &Redacted(&self.stanza_id))
            .field("remote_jid", &Redacted(&self.remote_jid))
            .field("participant", &Redacted(&self.participant))
            .finish()
    }
}

/// Application-level metadata. `Debug` hides the franking key and group id.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ApplicationMeta {
    pub quoted: Option<QuotedRef>,
    /// `forwardingScore = 5`.
    pub forwarding_score: Option<u32>,
    /// `isForwarded = 6`.
    pub is_forwarded: Option<bool>,
    /// `frankingKey = 8`.
    pub franking_key: Option<Vec<u8>>,
    /// `frankingVersion = 9`.
    pub franking_version: Option<i32>,
    /// `threadType = 11`.
    pub thread_type: Option<ThreadType>,
    /// `groupID = 13`.
    pub group_id: Option<String>,
    /// `groupSize = 14`.
    pub group_size: Option<u32>,
    /// `groupIndex = 15`, absent for the first.
    pub group_index: Option<u32>,
    /// `chatEphemeralSetting (1)`: the sender's disappearing message setting.
    pub ephemeral: Option<EphemeralSetting>,
}

/// One of several pictures or videos sent together. Each is a message of its own.
#[derive(Clone, PartialEq, Eq)]
pub struct PhotoSet {
    /// The same for all of them.
    pub id: String,
    pub size: u32,
    /// Its place among them, from 0.
    pub index: u32,
}

impl PhotoSet {
    /// Most characters of an ID, and most pictures, that are believed.
    const MAX_ID: usize = 64;
    const MAX_SIZE: u32 = 1_000;

    /// `None` for what is alone or makes no sense.
    pub fn new(id: &str, size: u32, index: u32) -> Option<Self> {
        let named = (1..=Self::MAX_ID).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_graphic());
        (named && (2..=Self::MAX_SIZE).contains(&size) && index < size).then(|| Self { id: id.to_owned(), size, index })
    }
}

impl fmt::Debug for PhotoSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PhotoSet").field("size", &self.size).field("index", &self.index).finish_non_exhaustive()
    }
}

impl ApplicationMeta {
    /// The set the message is one of.
    pub fn photo_set(&self) -> Option<PhotoSet> {
        PhotoSet::new(self.group_id.as_deref()?, self.group_size?, self.group_index.unwrap_or(0))
    }
}

/// `EphemeralSetting`, as stated. What an absent or unknown value means is the
/// reader's decision.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EphemeralSetting {
    /// `ephemeralExpiration = 2`, seconds. 0 when absent.
    pub expiration_secs: u32,
    /// `ephemeralSettingTimestamp = 3`.
    pub setting_timestamp: Option<i64>,
    /// `isEphemeralSettingReset = 4`.
    pub reset: Option<bool>,
    /// `ephemeralityType = 5`: 0 unknown, 1 seen once, 2 timed from seen, 3 from sent.
    pub kind: u32,
}

impl fmt::Debug for ApplicationMeta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApplicationMeta")
            .field("quoted", &self.quoted)
            .field("forwarding_score", &self.forwarding_score)
            .field("is_forwarded", &self.is_forwarded)
            .field("franking_key", &Redacted(&self.franking_key))
            .field("franking_version", &self.franking_version)
            .field("thread_type", &self.thread_type)
            .field("group_id", &Redacted(&self.group_id))
            .field("group_size", &self.group_size)
            .field("group_index", &self.group_index)
            .field("ephemeral", &self.ephemeral)
            .finish()
    }
}

/// What the application payload carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplicationPayload<'a> {
    /// `SubProtocolPayload.consumerMessage`: `ConsumerApplication` bytes.
    Consumer(SubProtocolRef<'a>),
    /// `SubProtocolPayload.armadillo`: `Armadillo` bytes, where shares arrive.
    Armadillo(SubProtocolRef<'a>),
    /// Any other sub-protocol or payload kind, by name (for example `"armadillo"`).
    Other(&'static str),
    /// No payload at all.
    Missing,
}

/// Decoded `MessageApplication`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplicationLayer<'a> {
    pub payload: ApplicationPayload<'a>,
    pub meta: ApplicationMeta,
}

pub fn decode_application<'a>(r: &mut Reader<'a>) -> Result<ApplicationLayer<'a>, WireError> {
    let mut payload = ApplicationPayload::Missing;
    let mut meta = ApplicationMeta::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut p = f.nested(r)?;
                payload = decode_payload(&mut p)?;
            }
            2 => {
                let mut m = f.nested(r)?;
                meta = decode_metadata(&mut m)?;
            }
            _ => {}
        }
    }
    Ok(ApplicationLayer { payload, meta })
}

fn decode_payload<'a>(r: &mut Reader<'a>) -> Result<ApplicationPayload<'a>, WireError> {
    // `Payload.content` is a oneof: the last member present wins.
    let mut out = ApplicationPayload::Missing;
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => out = ApplicationPayload::Other("coreContent"),
            2 => out = ApplicationPayload::Other("signal"),
            3 => out = ApplicationPayload::Other("applicationData"),
            4 => {
                let mut sp = f.nested(r)?;
                out = decode_sub_protocol_payload(&mut sp)?;
            }
            _ => {}
        }
    }
    Ok(out)
}

fn decode_sub_protocol_payload<'a>(r: &mut Reader<'a>) -> Result<ApplicationPayload<'a>, WireError> {
    // `SubProtocolPayload.subProtocol` is a oneof: the last member present wins.
    let mut out = ApplicationPayload::Missing;
    while let Some(f) = r.next_field()? {
        let kind = match f.number {
            2 => {
                let mut sub = f.nested(r)?;
                out = ApplicationPayload::Consumer(decode_sub_protocol(&mut sub)?);
                continue;
            }
            3 => "businessMessage",
            4 => "paymentMessage",
            5 => "multiDevice",
            6 => "voip",
            7 => {
                // Lenient: one that does not parse is still a named, unsupported kind.
                if let Ok(sub) = f.nested(r).and_then(|mut sub| decode_sub_protocol(&mut sub)) {
                    out = ApplicationPayload::Armadillo(sub);
                    continue;
                }
                "armadillo"
            }
            _ => continue,
        };
        out = ApplicationPayload::Other(kind);
    }
    Ok(out)
}

fn decode_ephemeral(r: &mut Reader<'_>, out: &mut EphemeralSetting) -> Result<(), WireError> {
    // Too large a number stays large rather than wrapping into another one.
    let narrow = |v: u64| u32::try_from(v).unwrap_or(u32::MAX);
    while let Some(f) = r.next_field()? {
        match f.number {
            2 => out.expiration_secs = narrow(f.uint64()?),
            // A badly formed extra must not cost the message it came with.
            3 => out.setting_timestamp = f.int64().ok(),
            4 => out.reset = f.boolean().ok(),
            5 => out.kind = f.uint64().map_or(0, narrow),
            _ => {}
        }
    }
    Ok(())
}

fn decode_metadata(r: &mut Reader<'_>) -> Result<ApplicationMeta, WireError> {
    let mut out = ApplicationMeta::default();
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                let mut setting = f.nested(r)?;
                decode_ephemeral(&mut setting, out.ephemeral.get_or_insert_default())?;
            }
            5 => out.forwarding_score = Some(f.uint32()?),
            6 => out.is_forwarded = Some(f.boolean()?),
            8 => out.franking_key = Some(f.bytes()?.to_vec()),
            9 => out.franking_version = Some(f.int32()?),
            10 => {
                let mut q = f.nested(r)?;
                let mut quoted = QuotedRef::default();
                while let Some(qf) = q.next_field()? {
                    match qf.number {
                        1 => quoted.stanza_id = Some(qf.owned_string()?),
                        2 => quoted.remote_jid = Some(qf.owned_string()?),
                        3 => quoted.participant = Some(qf.owned_string()?),
                        _ => {}
                    }
                }
                out.quoted = Some(quoted);
            }
            11 => out.thread_type = Some(ThreadType::from_i32(f.int32()?)),
            13 => out.group_id = Some(f.owned_string()?),
            // Only how it is laid out: a badly formed one must not cost the message.
            14 => out.group_size = f.uint32().ok(),
            15 => out.group_index = f.uint32().ok(),
            _ => {}
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e2ee_message::wire::{Limits, Writer};

    fn decode(bytes: &[u8]) -> Result<ApplicationLayer<'_>, WireError> {
        decode_application(&mut Reader::new(bytes, Limits::default()).unwrap())
    }

    fn sub(payload: &[u8], version: i32) -> Writer {
        let mut w = Writer::new();
        w.bytes(1, payload).int32(2, version);
        w
    }

    fn app_with_sub(field: u32, payload: &[u8]) -> Vec<u8> {
        let mut sp = Writer::new();
        sp.int32(1, 0).message(field, &sub(payload, 1));
        let mut p = Writer::new();
        p.message(4, &sp);
        let mut top = Writer::new();
        top.message(1, &p);
        top.finish()
    }

    #[test]
    fn consumer_payload_and_metadata() {
        let mut quoted = Writer::new();
        quoted.string(1, "mid.q").string(2, "9@msgr").string(3, "8@msgr").bytes(4, b"skipped");
        let mut eph = Writer::new();
        eph.uint64(2, 86400).uint64(3, 1_700_000_000);
        let mut meta = Writer::new();
        meta.message(1, &eph)
            .uint64(5, 3)
            .boolean(6, true)
            .bytes(8, &[7; 32])
            .int32(9, 0)
            .message(10, &quoted)
            .int32(11, 1)
            .string(13, "group");
        let mut bytes = app_with_sub(2, b"CONSUMER");
        let mut top = Writer::new();
        top.message(2, &meta);
        bytes.extend_from_slice(top.as_slice());

        let layer = decode(&bytes).unwrap();
        match layer.payload {
            ApplicationPayload::Consumer(sp) => {
                assert_eq!((sp.payload, sp.version), (&b"CONSUMER"[..], Some(1)));
            }
            other => panic!("unexpected {other:?}"),
        }
        let m = &layer.meta;
        assert_eq!(m.quoted.as_ref().unwrap().stanza_id.as_deref(), Some("mid.q"));
        assert_eq!(m.forwarding_score, Some(3));
        assert_eq!(m.is_forwarded, Some(true));
        assert_eq!(m.franking_key.as_deref(), Some(&[7u8; 32][..]));
        assert_eq!(m.franking_version, Some(0));
        assert_eq!(m.thread_type, Some(ThreadType::VanishMode));
        assert_eq!(m.group_id.as_deref(), Some("group"));
        assert_eq!(m.ephemeral, Some(EphemeralSetting { expiration_secs: 86400, setting_timestamp: Some(1_700_000_000), reset: None, kind: 0 }));
    }

    #[test]
    fn other_sub_protocols_are_named() {
        for (field, name) in [(3, "businessMessage"), (4, "paymentMessage"), (5, "multiDevice"), (6, "voip")] {
            let bytes = app_with_sub(field, b"x");
            assert_eq!(decode(&bytes).unwrap().payload, ApplicationPayload::Other(name));
        }
        let bytes = app_with_sub(7, b"x");
        assert!(matches!(decode(&bytes).unwrap().payload, ApplicationPayload::Armadillo(sub) if sub.payload == b"x"));
        // One that does not parse is only named.
        let mut sp = Writer::new();
        sp.bytes(7, b"x");
        let mut p = Writer::new();
        p.message(4, &sp);
        let mut top = Writer::new();
        top.message(1, &p);
        assert_eq!(decode(top.as_slice()).unwrap().payload, ApplicationPayload::Other("armadillo"));
    }

    #[test]
    fn non_subprotocol_payloads_are_named() {
        for (field, name) in [(1, "coreContent"), (2, "signal"), (3, "applicationData")] {
            let empty = Writer::new();
            let mut p = Writer::new();
            p.message(field, &empty);
            let mut top = Writer::new();
            top.message(1, &p);
            assert_eq!(decode(top.as_slice()).unwrap().payload, ApplicationPayload::Other(name));
        }
    }

    #[test]
    fn empty_is_missing_and_debug_hides_secrets() {
        let layer = decode(&[]).unwrap();
        assert_eq!(layer.payload, ApplicationPayload::Missing);
        let meta = ApplicationMeta { franking_key: Some(vec![1; 32]), group_id: Some("g1".into()), ..Default::default() };
        let shown = format!("{meta:?}");
        assert!(shown.contains("<redacted>"));
        assert!(!shown.contains("g1"));
    }

    #[test]
    fn the_whole_setting_is_decoded_and_odd_values_do_not_cost_the_message() {
        let setting = |write: &dyn Fn(&mut Writer)| {
            let mut inner = Writer::new();
            write(&mut inner);
            let mut meta = Writer::new();
            meta.message(1, &inner);
            let mut top = Writer::new();
            top.message(2, &meta);
            decode(top.as_slice()).map(|layer| layer.meta.ephemeral)
        };
        let all = setting(&|w| {
            w.uint64(2, 30).uint64(3, 7).boolean(4, true).uint64(5, 1);
        });
        let expected = EphemeralSetting { expiration_secs: 30, setting_timestamp: Some(7), reset: Some(true), kind: 1 };
        assert_eq!(all.unwrap(), Some(expected));
        // Present but empty: the sender said something, and it states nothing.
        assert_eq!(setting(&|_| {}).unwrap(), Some(EphemeralSetting::default()));
        let huge = setting(&|w| {
            w.uint64(2, (1 << 32) + 5).uint64(5, u64::MAX);
        });
        let huge = huge.unwrap().unwrap();
        assert_eq!((huge.expiration_secs, huge.kind), (u32::MAX, u32::MAX));
        let wrong = setting(&|w| {
            w.uint64(2, 60).bytes(3, b"x").bytes(4, b"x").bytes(5, b"x");
        });
        assert_eq!(wrong.unwrap(), Some(EphemeralSetting { expiration_secs: 60, ..Default::default() }));
        assert_eq!(decode(&[]).unwrap().meta.ephemeral, None);
    }

    #[test]
    fn malformed_metadata_is_an_error() {
        let mut meta = Writer::new();
        meta.uint64(8, 1); // frankingKey must be length-delimited
        let mut top = Writer::new();
        top.message(2, &meta);
        assert_eq!(decode(top.as_slice()).unwrap_err(), WireError::UnexpectedWireType { field: 8 });
    }
}
