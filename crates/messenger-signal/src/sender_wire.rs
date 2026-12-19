//! `SenderKeyDistributionMessage` and `SenderKeyMessage` wire formats.
//!
//! ```text
//! SenderKeyDistributionMessage = 0x33 || protobuf{1: chain id, 2: iteration,
//!                                                 3: chain key (32B), 4: signing key (33B)}
//! SenderKeyMessage             = 0x33 || protobuf{1: chain id, 2: iteration, 3: ciphertext}
//!                                     || XEdDSA signature (64B)
//! signature                    = XEdDSA(signing key, version byte || protobuf)
//! ```
//!
//! The version byte is the same `0x33` used by the one-to-one messages. The
//! field numbers, the signed range and the 33-byte (`0x05`-prefixed) form of the
//! signing key are recalled interoperability facts, to be confirmed against
//! captured traffic (see the README section "Interop verification").

use crate::error::{Result, SignalError};
use crate::keys::PublicKey;
use crate::protobuf::{Reader, Writer};
use crate::secret::Secret;
use crate::sender_key::SenderChainKey;
use crate::wire::{CURRENT_VERSION, VERSION_BYTE};
use crate::xeddsa::SIGNATURE_LEN;

fn check_version(byte: u8) -> Result<()> {
    if byte >> 4 == CURRENT_VERSION { Ok(()) } else { Err(SignalError::UnsupportedVersion(byte)) }
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<()> {
    if slot.replace(value).is_some() {
        return Err(SignalError::InvalidMessage("repeated field"));
    }
    Ok(())
}

/// Hands a group member the current state of our sender chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SenderKeyDistributionMessage {
    key_id: u32,
    chain: SenderChainKey,
    signing_public: PublicKey,
}

impl SenderKeyDistributionMessage {
    /// Build from chain fields.
    pub fn new(key_id: u32, chain: SenderChainKey, signing_public: PublicKey) -> Self {
        Self { key_id, chain, signing_public }
    }

    /// Chain id.
    pub fn key_id(&self) -> u32 {
        self.key_id
    }
    /// Iteration the chain key is positioned at.
    pub fn iteration(&self) -> u32 {
        self.chain.iteration()
    }
    /// The chain key at that iteration.
    pub fn chain(&self) -> &SenderChainKey {
        &self.chain
    }
    /// Key that verifies the sender's messages.
    pub fn signing_public(&self) -> &PublicKey {
        &self.signing_public
    }

    /// `version || protobuf`. Contains the chain key: send only over a 1:1 session.
    pub fn serialize(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.varint(1, self.key_id.into())
            .varint(2, self.chain.iteration().into())
            .bytes(3, self.chain.key().expose())
            .bytes(4, &self.signing_public.serialize());
        let mut out = vec![VERSION_BYTE];
        out.extend(w.finish());
        out
    }

    /// Parse. Unknown fields are ignored; every known field is required except
    /// that an absent id or iteration reads as 0.
    pub fn deserialize(bytes: &[u8]) -> Result<Self> {
        let (&version, body) = bytes.split_first().ok_or(SignalError::InvalidMessage("message too short"))?;
        check_version(version)?;
        let (mut id, mut iteration, mut chain_key, mut signing) = (None, None, None, None);
        let mut r = Reader::new(body);
        while let Some((field, value)) = r.next_field()? {
            match field {
                1 => set_once(&mut id, value.as_u32()?)?,
                2 => set_once(&mut iteration, value.as_u32()?)?,
                3 => {
                    let key: [u8; 32] = value
                        .as_bytes()?
                        .try_into()
                        .map_err(|_| SignalError::InvalidMessage("chain key must be 32 bytes"))?;
                    set_once(&mut chain_key, Secret::new(key))?
                }
                4 => set_once(&mut signing, PublicKey::deserialize(value.as_bytes()?)?)?,
                _ => {}
            }
        }
        let chain_key = chain_key.ok_or(SignalError::InvalidMessage("missing chain key"))?;
        Ok(Self {
            key_id: id.unwrap_or(0),
            chain: SenderChainKey::new(*chain_key.expose(), iteration.unwrap_or(0)),
            signing_public: signing.ok_or(SignalError::InvalidMessage("missing signing key"))?,
        })
    }
}

/// A signed group ciphertext.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SenderKeyMessage {
    key_id: u32,
    iteration: u32,
    ciphertext: Vec<u8>,
    /// `version || protobuf || signature`.
    serialized: Vec<u8>,
}

impl SenderKeyMessage {
    /// Assemble the unsigned body (`version || protobuf`) to be signed.
    pub fn signing_input(key_id: u32, iteration: u32, ciphertext: &[u8]) -> Vec<u8> {
        let mut w = Writer::new();
        w.varint(1, key_id.into()).varint(2, iteration.into()).bytes(3, ciphertext);
        let mut out = vec![VERSION_BYTE];
        out.extend(w.finish());
        out
    }

    /// Attach `signature` to a body from [`SenderKeyMessage::signing_input`].
    pub fn from_signed_parts(key_id: u32, iteration: u32, ciphertext: Vec<u8>, signature: &[u8; SIGNATURE_LEN]) -> Self {
        let mut serialized = Self::signing_input(key_id, iteration, &ciphertext);
        serialized.extend_from_slice(signature);
        Self { key_id, iteration, ciphertext, serialized }
    }

    /// Parse without verifying the signature (the signing key is chosen by `key_id`).
    pub fn deserialize(bytes: &[u8]) -> Result<Self> {
        if bytes.len() < 1 + SIGNATURE_LEN {
            return Err(SignalError::InvalidMessage("message too short"));
        }
        check_version(bytes[0])?;
        let body = &bytes[1..bytes.len() - SIGNATURE_LEN];
        let (mut id, mut iteration, mut ciphertext) = (None, None, None);
        let mut r = Reader::new(body);
        while let Some((field, value)) = r.next_field()? {
            match field {
                1 => set_once(&mut id, value.as_u32()?)?,
                2 => set_once(&mut iteration, value.as_u32()?)?,
                3 => set_once(&mut ciphertext, value.as_bytes()?.to_vec())?,
                _ => {}
            }
        }
        Ok(Self {
            key_id: id.unwrap_or(0),
            iteration: iteration.unwrap_or(0),
            ciphertext: ciphertext.ok_or(SignalError::InvalidMessage("missing ciphertext"))?,
            serialized: bytes.to_vec(),
        })
    }

    /// Verify the XEdDSA signature with the sender's signing key.
    pub fn verify_signature(&self, signing_public: &PublicKey) -> Result<()> {
        let split = self.serialized.len() - SIGNATURE_LEN;
        signing_public.verify(&self.serialized[..split], &self.serialized[split..])
    }

    /// Chain id.
    pub fn key_id(&self) -> u32 {
        self.key_id
    }
    /// Iteration of the message key used.
    pub fn iteration(&self) -> u32 {
        self.iteration
    }
    /// AES-CBC ciphertext.
    pub fn ciphertext(&self) -> &[u8] {
        &self.ciphertext
    }
    /// Full wire bytes.
    pub fn serialized(&self) -> &[u8] {
        &self.serialized
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::KeyPair;
    use rand::rngs::OsRng;

    fn skdm() -> SenderKeyDistributionMessage {
        let signing = KeyPair::generate(&mut OsRng);
        SenderKeyDistributionMessage::new(0x1234_5678, SenderChainKey::new([9; 32], 300), *signing.public())
    }

    #[test]
    fn skdm_round_trips_and_has_the_recalled_layout() {
        let m = skdm();
        let bytes = m.serialize();
        assert_eq!(bytes[0], 0x33);
        assert_eq!(bytes[1], 0x08); // field 1, varint
        assert_eq!(SenderKeyDistributionMessage::deserialize(&bytes).unwrap(), m);
        // field 2 = 300 encodes as ac 02
        assert!(bytes.windows(3).any(|w| w == [0x10, 0xac, 0x02]));
        // chain key (field 3, len 32) then signing key (field 4, len 33)
        assert!(bytes.windows(2).any(|w| w == [0x1a, 0x20]));
        assert!(bytes.windows(2).any(|w| w == [0x22, 0x21]));
        assert_eq!(bytes.len(), 1 + 6 + 3 + 34 + 35);
    }

    #[test]
    fn skdm_rejects_bad_input() {
        let good = skdm().serialize();
        assert!(SenderKeyDistributionMessage::deserialize(&[]).is_err());
        let mut v = good.clone();
        v[0] = 0x22;
        assert_eq!(SenderKeyDistributionMessage::deserialize(&v), Err(SignalError::UnsupportedVersion(0x22)));
        assert!(SenderKeyDistributionMessage::deserialize(&good[..good.len() - 1]).is_err());
        // short chain key
        let mut w = Writer::new();
        w.varint(1, 1).varint(2, 0).bytes(3, &[0; 31]).bytes(4, &skdm().signing_public().serialize());
        let mut short = vec![0x33];
        short.extend(w.finish());
        assert!(SenderKeyDistributionMessage::deserialize(&short).is_err());
        // missing signing key
        let mut w = Writer::new();
        w.varint(1, 1).bytes(3, &[0; 32]);
        let mut missing = vec![0x33];
        missing.extend(w.finish());
        assert!(SenderKeyDistributionMessage::deserialize(&missing).is_err());
        // repeated field
        let mut dup = good.clone();
        dup.extend([0x08, 0x01]);
        assert!(SenderKeyDistributionMessage::deserialize(&dup).is_err());
    }

    #[test]
    fn skdm_ignores_unknown_fields() {
        let m = skdm();
        let mut bytes = m.serialize();
        bytes.extend([0xa0, 0x06, 0x07]); // field 100 varint
        assert_eq!(SenderKeyDistributionMessage::deserialize(&bytes).unwrap(), m);
    }

    fn signed(signing: &KeyPair, id: u32, it: u32, ct: &[u8]) -> SenderKeyMessage {
        let body = SenderKeyMessage::signing_input(id, it, ct);
        let sig = signing.sign(&body, &mut OsRng);
        SenderKeyMessage::from_signed_parts(id, it, ct.to_vec(), &sig)
    }

    #[test]
    fn sender_key_message_round_trips_and_verifies() {
        let signing = KeyPair::generate(&mut OsRng);
        let m = signed(&signing, 7, 5, &[0xaa; 32]);
        let back = SenderKeyMessage::deserialize(m.serialized()).unwrap();
        assert_eq!(back, m);
        assert_eq!((back.key_id(), back.iteration(), back.ciphertext()), (7, 5, &[0xaa; 32][..]));
        assert_eq!(m.serialized()[0], 0x33);
        assert_eq!(m.serialized().len(), 1 + 2 + 2 + 2 + 32 + 64);
        back.verify_signature(signing.public()).unwrap();
        let other = KeyPair::generate(&mut OsRng);
        assert_eq!(back.verify_signature(other.public()), Err(SignalError::InvalidSignature));
    }

    #[test]
    fn every_flipped_byte_breaks_parse_or_signature() {
        let signing = KeyPair::generate(&mut OsRng);
        let bytes = signed(&signing, 7, 5, b"0123456789abcdef").serialized().to_vec();
        for i in 0..bytes.len() {
            let mut t = bytes.clone();
            t[i] ^= 0x01;
            let ok = SenderKeyMessage::deserialize(&t).and_then(|m| m.verify_signature(signing.public()));
            assert!(ok.is_err(), "flip at byte {i} accepted");
        }
    }

    #[test]
    fn sender_key_message_rejects_short_and_versionless() {
        assert!(SenderKeyMessage::deserialize(&[0x33; 64]).is_err());
        let signing = KeyPair::generate(&mut OsRng);
        let mut bytes = signed(&signing, 1, 0, b"x").serialized().to_vec();
        bytes[0] = 0x43;
        assert_eq!(SenderKeyMessage::deserialize(&bytes), Err(SignalError::UnsupportedVersion(0x43)));
        // no ciphertext field
        let body = {
            let mut w = Writer::new();
            w.varint(1, 1);
            let mut v = vec![0x33];
            v.extend(w.finish());
            v.extend([0u8; 64]);
            v
        };
        assert!(SenderKeyMessage::deserialize(&body).is_err());
    }
}
