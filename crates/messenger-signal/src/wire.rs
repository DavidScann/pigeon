//! `SignalMessage` and `PreKeySignalMessage` wire formats.
//!
//! ```text
//! SignalMessage        = 0x33 || protobuf{1: ratchet key (33B), 2: counter, 3: previous counter,
//!                                         4: ciphertext} || MAC (8 bytes)
//! PreKeySignalMessage  = 0x33 || protobuf{1: one-time prekey id (optional), 2: base key (33B),
//!                                         3: identity key (33B), 4: SignalMessage bytes,
//!                                         5: registration id, 6: signed prekey id}
//! MAC                  = HMAC-SHA256(mac_key, sender identity (33B) || receiver identity (33B)
//!                                           || version byte || protobuf)[..8]
//! ```
//!
//! The version byte holds the message version in its high nibble and the
//! sender's current version in the low nibble: `0x33` for version 3. Field
//! numbers and the exact MAC input are interoperability facts recalled from the
//! protocol, recorded in `CLEAN-ROOM.md` and to be confirmed against captured traffic.

use subtle::ConstantTimeEq;

use crate::error::{Result, SignalError};
use crate::kdf::hmac_sha256;
use crate::keys::PublicKey;
use crate::protobuf::{Reader, Writer};

/// Message version this crate speaks.
pub const CURRENT_VERSION: u8 = 3;
/// First byte of every serialised message: `(3 << 4) | 3`.
pub const VERSION_BYTE: u8 = (CURRENT_VERSION << 4) | CURRENT_VERSION;
/// Truncated MAC length.
pub const MAC_LEN: usize = 8;

fn check_version(byte: u8) -> Result<()> {
    if byte >> 4 == CURRENT_VERSION { Ok(()) } else { Err(SignalError::UnsupportedVersion(byte)) }
}

/// Reject a repeated known field so each header value has one meaning.
fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<()> {
    if slot.replace(value).is_some() {
        return Err(SignalError::InvalidMessage("repeated field"));
    }
    Ok(())
}

/// A ratchet message: header, ciphertext and MAC.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignalMessage {
    ratchet_key: PublicKey,
    counter: u32,
    previous_counter: u32,
    ciphertext: Vec<u8>,
    /// `version || protobuf || mac`.
    serialized: Vec<u8>,
}

fn compute_mac(mac_key: &[u8; 32], sender: &PublicKey, receiver: &PublicKey, body: &[u8]) -> [u8; MAC_LEN] {
    let full = hmac_sha256(mac_key, &[&sender.serialize(), &receiver.serialize(), body]);
    let mut out = [0u8; MAC_LEN];
    out.copy_from_slice(&full[..MAC_LEN]);
    out
}

impl SignalMessage {
    /// Build and authenticate a message.
    pub fn new(
        mac_key: &[u8; 32],
        ratchet_key: PublicKey,
        counter: u32,
        previous_counter: u32,
        ciphertext: Vec<u8>,
        sender_identity: &PublicKey,
        receiver_identity: &PublicKey,
    ) -> Self {
        let mut w = Writer::new();
        w.bytes(1, &ratchet_key.serialize())
            .varint(2, counter.into())
            .varint(3, previous_counter.into())
            .bytes(4, &ciphertext);
        let mut serialized = vec![VERSION_BYTE];
        serialized.extend(w.finish());
        let mac = compute_mac(mac_key, sender_identity, receiver_identity, &serialized);
        serialized.extend_from_slice(&mac);
        Self { ratchet_key, counter, previous_counter, ciphertext, serialized }
    }

    /// Parse without verifying the MAC (the MAC key is not known yet).
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 1 + MAC_LEN {
            return Err(SignalError::InvalidMessage("message too short"));
        }
        check_version(bytes[0])?;
        let body = &bytes[1..bytes.len() - MAC_LEN];
        let (mut ratchet, mut counter, mut previous, mut ciphertext) = (None, None, None, None);
        let mut r = Reader::new(body);
        while let Some((field, value)) = r.next_field()? {
            match field {
                1 => set_once(&mut ratchet, PublicKey::deserialize(value.as_bytes()?)?)?,
                2 => set_once(&mut counter, value.as_u32()?)?,
                3 => set_once(&mut previous, value.as_u32()?)?,
                4 => set_once(&mut ciphertext, value.as_bytes()?.to_vec())?,
                _ => {}
            }
        }
        Ok(Self {
            ratchet_key: ratchet.ok_or(SignalError::InvalidMessage("missing ratchet key"))?,
            counter: counter.unwrap_or(0),
            previous_counter: previous.unwrap_or(0),
            ciphertext: ciphertext.ok_or(SignalError::InvalidMessage("missing ciphertext"))?,
            serialized: bytes.to_vec(),
        })
    }

    /// Check the MAC with the identities as seen by the *receiver of this message's flow*:
    /// `sender_identity` is the author's identity key, `receiver_identity` the recipient's.
    pub fn verify_mac(&self, mac_key: &[u8; 32], sender_identity: &PublicKey, receiver_identity: &PublicKey) -> Result<()> {
        let split = self.serialized.len() - MAC_LEN;
        let expected = compute_mac(mac_key, sender_identity, receiver_identity, &self.serialized[..split]);
        if bool::from(expected.ct_eq(&self.serialized[split..])) { Ok(()) } else { Err(SignalError::InvalidMac) }
    }

    /// Sender's ratchet public key.
    pub fn ratchet_key(&self) -> &PublicKey {
        &self.ratchet_key
    }
    /// Counter in the sender's chain.
    pub fn counter(&self) -> u32 {
        self.counter
    }
    /// Messages in the sender's previous chain.
    pub fn previous_counter(&self) -> u32 {
        self.previous_counter
    }
    /// AES-CBC ciphertext.
    pub fn ciphertext(&self) -> &[u8] {
        &self.ciphertext
    }
    /// Full wire bytes (`version || protobuf || mac`).
    pub fn serialized(&self) -> &[u8] {
        &self.serialized
    }
}

/// Session-establishing message: X3DH values plus the first `SignalMessage`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreKeySignalMessage {
    /// Sender's registration id.
    pub registration_id: u32,
    /// One-time prekey used, if any.
    pub pre_key_id: Option<u32>,
    /// Signed prekey used.
    pub signed_pre_key_id: u32,
    /// Sender's X3DH base key.
    pub base_key: PublicKey,
    /// Sender's identity key.
    pub identity_key: PublicKey,
    /// The embedded ratchet message.
    pub message: SignalMessage,
}

impl PreKeySignalMessage {
    /// Serialise to wire bytes.
    pub fn serialize(&self) -> Vec<u8> {
        let mut w = Writer::new();
        if let Some(id) = self.pre_key_id {
            w.varint(1, id.into());
        }
        w.bytes(2, &self.base_key.serialize())
            .bytes(3, &self.identity_key.serialize())
            .bytes(4, self.message.serialized())
            .varint(5, self.registration_id.into())
            .varint(6, self.signed_pre_key_id.into());
        let mut out = vec![VERSION_BYTE];
        out.extend(w.finish());
        out
    }

    /// Parse wire bytes. The embedded message's MAC is verified later, once
    /// the session keys exist.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let (first, body) = bytes.split_first().ok_or(SignalError::InvalidMessage("empty message"))?;
        check_version(*first)?;
        let (mut reg, mut pre, mut spk, mut base, mut ident, mut msg) = (None, None, None, None, None, None);
        let mut r = Reader::new(body);
        while let Some((field, value)) = r.next_field()? {
            match field {
                1 => set_once(&mut pre, value.as_u32()?)?,
                2 => set_once(&mut base, PublicKey::deserialize(value.as_bytes()?)?)?,
                3 => set_once(&mut ident, PublicKey::deserialize(value.as_bytes()?)?)?,
                4 => set_once(&mut msg, SignalMessage::from_bytes(value.as_bytes()?)?)?,
                5 => set_once(&mut reg, value.as_u32()?)?,
                6 => set_once(&mut spk, value.as_u32()?)?,
                _ => {}
            }
        }
        Ok(Self {
            registration_id: reg.unwrap_or(0),
            pre_key_id: pre,
            signed_pre_key_id: spk.ok_or(SignalError::InvalidMessage("missing signed prekey id"))?,
            base_key: base.ok_or(SignalError::InvalidMessage("missing base key"))?,
            identity_key: ident.ok_or(SignalError::InvalidMessage("missing identity key"))?,
            message: msg.ok_or(SignalError::InvalidMessage("missing inner message"))?,
        })
    }
}

/// Either kind of outgoing ciphertext.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CiphertextMessage {
    /// `<enc type="msg">`.
    Signal(SignalMessage),
    /// `<enc type="pkmsg">`.
    PreKey(PreKeySignalMessage),
}

impl CiphertextMessage {
    /// Wire bytes of the message.
    pub fn serialize(&self) -> Vec<u8> {
        match self {
            Self::Signal(m) => m.serialized().to_vec(),
            Self::PreKey(m) => m.serialize(),
        }
    }

    /// Parse the bytes of an `<enc>` element; `enc_type` is `"msg"` or `"pkmsg"`.
    pub fn parse(enc_type: &str, bytes: &[u8]) -> Result<Self> {
        match enc_type {
            "msg" => SignalMessage::from_bytes(bytes).map(Self::Signal),
            "pkmsg" => PreKeySignalMessage::from_bytes(bytes).map(Self::PreKey),
            _ => Err(SignalError::InvalidMessage("unknown enc type")),
        }
    }

    /// The stanza `<enc type=…>` string.
    pub fn enc_type(&self) -> &'static str {
        match self {
            Self::Signal(_) => "msg",
            Self::PreKey(_) => "pkmsg",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::KeyPair;
    use rand::rngs::OsRng;

    fn msg(mac_key: &[u8; 32], from: &PublicKey, to: &PublicKey) -> SignalMessage {
        SignalMessage::new(mac_key, *KeyPair::generate(&mut OsRng).public(), 300, 7, vec![9; 32], from, to)
    }

    #[test]
    fn signal_message_layout_round_trip_and_mac() {
        let (a, b) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mk = [3u8; 32];
        let m = msg(&mk, a.public(), b.public());
        let bytes = m.serialized();
        assert_eq!(bytes[0], 0x33);
        assert_eq!(bytes[1], 0x0a, "field 1, length-delimited");
        assert_eq!(bytes[2], 33);
        assert_eq!(bytes[3], 0x05, "ratchet key is 0x05-prefixed");
        let parsed = SignalMessage::from_bytes(bytes).unwrap();
        assert_eq!(parsed, m);
        assert_eq!((parsed.counter(), parsed.previous_counter()), (300, 7));
        parsed.verify_mac(&mk, a.public(), b.public()).unwrap();
    }

    #[test]
    fn mac_binds_both_identities_in_order_and_the_key() {
        let (a, b, c) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mk = [3u8; 32];
        let m = msg(&mk, a.public(), b.public());
        assert_eq!(m.verify_mac(&mk, b.public(), a.public()), Err(SignalError::InvalidMac));
        assert_eq!(m.verify_mac(&mk, a.public(), c.public()), Err(SignalError::InvalidMac));
        assert_eq!(m.verify_mac(&[4u8; 32], a.public(), b.public()), Err(SignalError::InvalidMac));
    }

    #[test]
    fn any_flipped_bit_breaks_the_mac_or_the_parse() {
        let (a, b) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mk = [3u8; 32];
        let bytes = msg(&mk, a.public(), b.public()).serialized().to_vec();
        for i in 0..bytes.len() {
            let mut bad = bytes.clone();
            bad[i] ^= 0x10;
            let ok = SignalMessage::from_bytes(&bad)
                .and_then(|m| m.verify_mac(&mk, a.public(), b.public()));
            assert!(ok.is_err(), "flip at byte {i} went undetected");
        }
    }

    #[test]
    fn version_byte_is_enforced() {
        let (a, b) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mut bytes = msg(&[1u8; 32], a.public(), b.public()).serialized().to_vec();
        for v in [0x22u8, 0x23, 0x44, 0x00] {
            bytes[0] = v;
            assert_eq!(SignalMessage::from_bytes(&bytes), Err(SignalError::UnsupportedVersion(v)));
        }
        bytes[0] = 0x34; // newer sender, same message version: accepted
        assert!(SignalMessage::from_bytes(&bytes).is_ok());
    }

    #[test]
    fn truncated_and_malformed_messages_are_rejected() {
        let (a, b) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let bytes = msg(&[1u8; 32], a.public(), b.public()).serialized().to_vec();
        for len in 0..bytes.len() {
            let r = SignalMessage::from_bytes(&bytes[..len]);
            assert!(r.is_err() || r.unwrap().verify_mac(&[1u8; 32], a.public(), b.public()).is_err());
        }
        assert!(SignalMessage::from_bytes(&[0x33; 9]).is_err());
    }

    #[test]
    fn prekey_message_round_trip_with_and_without_one_time_prekey() {
        let (a, b) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        for pre in [Some(77u32), None] {
            let pk = PreKeySignalMessage {
                registration_id: 0xdead_beef,
                pre_key_id: pre,
                signed_pre_key_id: 12,
                base_key: *KeyPair::generate(&mut OsRng).public(),
                identity_key: *a.public(),
                message: msg(&[5u8; 32], a.public(), b.public()),
            };
            let bytes = pk.serialize();
            assert_eq!(bytes[0], 0x33);
            assert_eq!(PreKeySignalMessage::from_bytes(&bytes).unwrap(), pk);
            let wrapped = CiphertextMessage::PreKey(pk);
            assert_eq!(wrapped.enc_type(), "pkmsg");
            assert_eq!(wrapped.serialize(), bytes);
        }
    }

    #[test]
    fn prekey_message_rejects_missing_fields_bad_keys_and_repeats() {
        let (a, b) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let inner = msg(&[5u8; 32], a.public(), b.public());
        let mut w = Writer::new();
        w.bytes(2, &a.public().serialize()).bytes(4, inner.serialized()).varint(6, 1);
        let mut missing_identity = vec![0x33];
        missing_identity.extend(w.finish());
        assert!(PreKeySignalMessage::from_bytes(&missing_identity).is_err());

        let mut w = Writer::new();
        w.bytes(2, a.public().raw()) // 32 bytes, no 0x05 prefix
            .bytes(3, &a.public().serialize()).bytes(4, inner.serialized()).varint(6, 1);
        let mut unprefixed = vec![0x33];
        unprefixed.extend(w.finish());
        assert!(PreKeySignalMessage::from_bytes(&unprefixed).is_err());

        let mut w = Writer::new();
        w.bytes(2, &a.public().serialize()).bytes(3, &a.public().serialize())
            .bytes(4, inner.serialized()).varint(6, 1).varint(6, 2);
        let mut repeated = vec![0x33];
        repeated.extend(w.finish());
        assert!(PreKeySignalMessage::from_bytes(&repeated).is_err());
    }
}
