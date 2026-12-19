//! X25519 key pairs on `curve25519-dalek` (Montgomery form).
//!
//! Private keys are kept as the raw 32 random bytes and clamped on use
//! (RFC 7748 section 5), so they round-trip through storage unchanged.
//! Public keys serialise to the 33-byte form `0x05 || u` that Signal and
//! Messenger use on the wire.

use curve25519_dalek::MontgomeryPoint;
use rand::{CryptoRng, RngCore};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Result, SignalError};
use crate::secret::{Secret, hex_decode, hex_encode};

/// Key-type prefix byte for Curve25519 public keys.
pub const DJB_TYPE: u8 = 0x05;
/// Length of a serialised public key (`0x05 || 32 bytes`).
pub const SERIALIZED_PUBLIC_KEY_LEN: usize = 33;

/// An X25519 public key (Montgomery u-coordinate).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct PublicKey([u8; 32]);

impl PublicKey {
    /// From the raw 32-byte u-coordinate.
    pub fn from_raw(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Raw 32-byte u-coordinate.
    pub fn raw(&self) -> &[u8; 32] {
        &self.0
    }

    /// 33-byte form: `0x05 || u`.
    pub fn serialize(&self) -> [u8; SERIALIZED_PUBLIC_KEY_LEN] {
        let mut out = [0u8; SERIALIZED_PUBLIC_KEY_LEN];
        out[0] = DJB_TYPE;
        out[1..].copy_from_slice(&self.0);
        out
    }

    /// Parse the 33-byte `0x05`-prefixed form. Anything else is rejected.
    pub fn deserialize(bytes: &[u8]) -> Result<Self> {
        if bytes.len() != SERIALIZED_PUBLIC_KEY_LEN {
            return Err(SignalError::InvalidKey("public key must be 33 bytes"));
        }
        if bytes[0] != DJB_TYPE {
            return Err(SignalError::InvalidKey("unknown key type byte"));
        }
        let mut raw = [0u8; 32];
        raw.copy_from_slice(&bytes[1..]);
        Ok(Self(raw))
    }
}

impl std::fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "PublicKey({})", hex_encode(&self.0))
    }
}

impl Serialize for PublicKey {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&hex_encode(&self.0))
    }
}

impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        let v = hex_decode(&s).map_err(serde::de::Error::custom)?;
        let arr: [u8; 32] = v.try_into().map_err(|_| serde::de::Error::custom("public key must be 32 bytes"))?;
        Ok(Self(arr))
    }
}

/// An X25519 private key (32 raw bytes, clamped on use). Zeroised on drop.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct PrivateKey(Secret<32>);

impl PrivateKey {
    /// From raw bytes (no clamping applied to the stored form).
    pub fn from_raw(bytes: [u8; 32]) -> Self {
        Self(Secret::new(bytes))
    }

    /// Raw stored bytes.
    pub fn raw(&self) -> &[u8; 32] {
        self.0.expose()
    }

    /// The public key `clamp(k) * 9`.
    pub fn public_key(&self) -> PublicKey {
        PublicKey(MontgomeryPoint::mul_base_clamped(*self.0.expose()).to_bytes())
    }

    /// X25519 Diffie-Hellman (RFC 7748). Rejects an all-zero output, which
    /// only arises from low-order public keys.
    pub fn agree(&self, their: &PublicKey) -> Result<Secret<32>> {
        let out = MontgomeryPoint(their.0).mul_clamped(*self.0.expose()).to_bytes();
        if out.iter().all(|b| *b == 0) {
            return Err(SignalError::InvalidKey("low-order point in key agreement"));
        }
        Ok(Secret::new(out))
    }
}

/// A private key with its public key.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct KeyPair {
    private: PrivateKey,
    public: PublicKey,
}

/// Identity keys are ordinary X25519 pairs; XEdDSA lets them sign.
pub type IdentityKeyPair = KeyPair;

impl KeyPair {
    /// Fresh random pair.
    pub fn generate<R: RngCore + CryptoRng>(rng: &mut R) -> Self {
        let mut bytes = [0u8; 32];
        rng.fill_bytes(&mut bytes);
        let kp = Self::from_private(PrivateKey::from_raw(bytes));
        zeroize::Zeroize::zeroize(&mut bytes);
        kp
    }

    /// Build the pair for an existing private key.
    pub fn from_private(private: PrivateKey) -> Self {
        let public = private.public_key();
        Self { private, public }
    }

    /// Private half.
    pub fn private(&self) -> &PrivateKey {
        &self.private
    }

    /// Public half.
    pub fn public(&self) -> &PublicKey {
        &self.public
    }

    /// DH between our private key and `their` public key.
    pub fn agree(&self, their: &PublicKey) -> Result<Secret<32>> {
        self.private.agree(their)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    fn h32(s: &str) -> [u8; 32] {
        hex_decode(s).unwrap().try_into().unwrap()
    }

    fn x25519(k: &str, u: &str) -> [u8; 32] {
        *PrivateKey::from_raw(h32(k)).agree(&PublicKey::from_raw(h32(u))).unwrap().expose()
    }

    // RFC 7748 section 5.2.
    #[test]
    fn rfc7748_vector_1() {
        assert_eq!(
            x25519("a546e36bf0527c9d3b16154b82465edd62144c0ac1fc5a18506a2244ba449ac4",
                   "e6db6867583030db3594c1a424b15f7c726624ec26b3353b10a903a6d0ab1c4c"),
            h32("c3da55379de9c6908e94ea4df28d084f32eccf03491c71f754b4075577a28552")
        );
    }

    #[test]
    fn rfc7748_vector_2_masks_high_bit_of_u() {
        assert_eq!(
            x25519("4b66e9d4d1b4673c5ad22691957d6af5c11b6421e0ea01d42ca4169e7918ba0d",
                   "e5210f12786811d3f4b7959d0538ae2c31dbe7106fc03c3efc4cd549c715a493"),
            h32("95cbde9476e8907d7aade45cb4b873f88b595a68799fa152e6f8f7647aac7957")
        );
    }

    // RFC 7748 section 6.1.
    #[test]
    fn rfc7748_diffie_hellman_example() {
        let a = KeyPair::from_private(PrivateKey::from_raw(h32(
            "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a")));
        let b = KeyPair::from_private(PrivateKey::from_raw(h32(
            "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb")));
        assert_eq!(*a.public().raw(), h32("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a"));
        assert_eq!(*b.public().raw(), h32("de9edb7d7b7dc1b4d35b61c2ece435373f8343c85b78674dadfc7e146f882b4f"));
        let k = h32("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        assert_eq!(*a.agree(b.public()).unwrap().expose(), k);
        assert_eq!(*b.agree(a.public()).unwrap().expose(), k);
    }

    #[test]
    fn serialized_form_is_0x05_prefixed() {
        let kp = KeyPair::generate(&mut OsRng);
        let ser = kp.public().serialize();
        assert_eq!(ser.len(), 33);
        assert_eq!(ser[0], 0x05);
        assert_eq!(&ser[1..], kp.public().raw());
        assert_eq!(PublicKey::deserialize(&ser).unwrap(), *kp.public());
    }

    #[test]
    fn deserialize_rejects_bad_prefix_and_length() {
        let mut ser = KeyPair::generate(&mut OsRng).public().serialize();
        assert!(PublicKey::deserialize(&ser[1..]).is_err());
        assert!(PublicKey::deserialize(&ser[..32]).is_err());
        ser[0] = 0x06;
        assert!(PublicKey::deserialize(&ser).is_err());
    }

    #[test]
    fn low_order_public_key_is_rejected() {
        let kp = KeyPair::generate(&mut OsRng);
        assert!(kp.agree(&PublicKey::from_raw([0u8; 32])).is_err());
    }

    #[test]
    fn serde_round_trip_and_debug_redaction() {
        let kp = KeyPair::generate(&mut OsRng);
        let json = serde_json::to_string(&kp).unwrap();
        assert_eq!(serde_json::from_str::<KeyPair>(&json).unwrap(), kp);
        assert!(!format!("{kp:?}").contains(&hex_encode(kp.private().raw())));
    }
}
