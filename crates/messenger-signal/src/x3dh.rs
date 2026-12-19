//! X3DH key agreement (Signal's X3DH specification) in the Signal variant.
//!
//! With identity keys `IK`, signed prekey `SPK`, optional one-time prekey `OPK`
//! (Bob) and ephemeral base key `EK` (Alice):
//!
//! ```text
//! DH1 = DH(IK_A, SPK_B)   DH2 = DH(EK_A, IK_B)
//! DH3 = DH(EK_A, SPK_B)   DH4 = DH(EK_A, OPK_B)   (only with a one-time prekey)
//! SK  = HKDF(salt = 0^32, ikm = 0xFF^32 || DH1 || DH2 || DH3 [|| DH4], info = "WhisperText")
//! ```
//!
//! The 64 output bytes split into the initial root key and the initial chain
//! key. The signed-prekey signature is an XEdDSA signature over the 33-byte
//! serialised signed prekey (`0x05 || key`), the spec's `Encode(SPK)`.

use rand::{CryptoRng, RngCore};
use zeroize::Zeroizing;

use crate::error::Result;
use crate::kdf::hkdf_sha256;
use crate::keys::{IdentityKeyPair, KeyPair, PublicKey};
use crate::secret::Secret;
use crate::xeddsa;

/// HKDF `info` label for the initial secret.
pub const X3DH_INFO: &[u8] = b"WhisperText";

/// What Bob publishes so Alice can start a session without him being online.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreKeyBundle {
    /// Bob's registration id (4 bytes big-endian on the Messenger wire).
    pub registration_id: u32,
    /// Bob's device id.
    pub device_id: u32,
    /// Optional one-time prekey: `(id, public key)`. May be absent when exhausted.
    pub pre_key: Option<(u32, PublicKey)>,
    /// Signed prekey id.
    pub signed_pre_key_id: u32,
    /// Signed prekey public key.
    pub signed_pre_key: PublicKey,
    /// XEdDSA signature by `identity_key` over `signed_pre_key.serialize()`.
    pub signed_pre_key_signature: Vec<u8>,
    /// Bob's identity public key.
    pub identity_key: PublicKey,
}

impl PreKeyBundle {
    /// Check the signed-prekey signature against the bundle's identity key.
    pub fn verify_signature(&self) -> Result<()> {
        xeddsa::verify(
            &self.identity_key,
            &self.signed_pre_key.serialize(),
            &self.signed_pre_key_signature,
        )
    }
}

/// Sign `signed_pre_key` with the identity key (the value that goes in a bundle).
pub fn sign_signed_pre_key<R: RngCore + CryptoRng>(
    identity: &IdentityKeyPair,
    signed_pre_key: &PublicKey,
    rng: &mut R,
) -> Vec<u8> {
    identity.sign(&signed_pre_key.serialize(), rng).to_vec()
}

/// Initial root and chain keys produced by X3DH.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct X3dhKeys {
    /// Initial root key.
    pub root_key: Secret<32>,
    /// Initial chain key.
    pub chain_key: Secret<32>,
}

fn derive(dhs: &[&Secret<32>]) -> Result<X3dhKeys> {
    let mut ikm = Zeroizing::new(Vec::with_capacity(32 * (1 + dhs.len())));
    ikm.extend_from_slice(&[0xffu8; 32]);
    for dh in dhs {
        ikm.extend_from_slice(dh.expose());
    }
    let mut okm = Zeroizing::new([0u8; 64]);
    hkdf_sha256(None, &ikm, X3DH_INFO, &mut *okm)?;
    let mut root = [0u8; 32];
    let mut chain = [0u8; 32];
    root.copy_from_slice(&okm[..32]);
    chain.copy_from_slice(&okm[32..]);
    Ok(X3dhKeys { root_key: Secret::new(root), chain_key: Secret::new(chain) })
}

/// Alice's side: agree with Bob's bundle using her identity key and a fresh base key.
/// The bundle signature is verified first.
pub fn agree_initiator(
    our_identity: &IdentityKeyPair,
    our_base_key: &KeyPair,
    bundle: &PreKeyBundle,
) -> Result<X3dhKeys> {
    bundle.verify_signature()?;
    let dh1 = our_identity.agree(&bundle.signed_pre_key)?;
    let dh2 = our_base_key.agree(&bundle.identity_key)?;
    let dh3 = our_base_key.agree(&bundle.signed_pre_key)?;
    match &bundle.pre_key {
        Some((_, opk)) => {
            let dh4 = our_base_key.agree(opk)?;
            derive(&[&dh1, &dh2, &dh3, &dh4])
        }
        None => derive(&[&dh1, &dh2, &dh3]),
    }
}

/// Bob's side: agree from Alice's identity and base key using our prekeys.
pub fn agree_responder(
    our_identity: &IdentityKeyPair,
    our_signed_pre_key: &KeyPair,
    our_one_time_pre_key: Option<&KeyPair>,
    their_identity: &PublicKey,
    their_base_key: &PublicKey,
) -> Result<X3dhKeys> {
    let dh1 = our_signed_pre_key.agree(their_identity)?;
    let dh2 = our_identity.agree(their_base_key)?;
    let dh3 = our_signed_pre_key.agree(their_base_key)?;
    match our_one_time_pre_key {
        Some(opk) => {
            let dh4 = opk.agree(their_base_key)?;
            derive(&[&dh1, &dh2, &dh3, &dh4])
        }
        None => derive(&[&dh1, &dh2, &dh3]),
    }
}

/// Build a bundle for tests and for publishing our own keys.
pub fn make_bundle<R: RngCore + CryptoRng>(
    registration_id: u32,
    device_id: u32,
    identity: &IdentityKeyPair,
    signed_pre_key_id: u32,
    signed_pre_key: &KeyPair,
    one_time: Option<(u32, &KeyPair)>,
    rng: &mut R,
) -> PreKeyBundle {
    PreKeyBundle {
        registration_id,
        device_id,
        pre_key: one_time.map(|(id, kp)| (id, *kp.public())),
        signed_pre_key_id,
        signed_pre_key: *signed_pre_key.public(),
        signed_pre_key_signature: sign_signed_pre_key(identity, signed_pre_key.public(), rng),
        identity_key: *identity.public(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::SignalError;
    use rand::rngs::OsRng;

    struct Party {
        identity: KeyPair,
        spk: KeyPair,
        opk: KeyPair,
    }

    fn party() -> Party {
        Party {
            identity: KeyPair::generate(&mut OsRng),
            spk: KeyPair::generate(&mut OsRng),
            opk: KeyPair::generate(&mut OsRng),
        }
    }

    #[test]
    fn agreement_with_one_time_prekey() {
        let (alice, bob) = (party(), party());
        let bundle = make_bundle(7, 1, &bob.identity, 3, &bob.spk, Some((9, &bob.opk)), &mut OsRng);
        let base = KeyPair::generate(&mut OsRng);
        let a = agree_initiator(&alice.identity, &base, &bundle).unwrap();
        let b = agree_responder(&bob.identity, &bob.spk, Some(&bob.opk), alice.identity.public(), base.public()).unwrap();
        assert_eq!(a, b);
        assert_ne!(a.root_key, a.chain_key);
    }

    #[test]
    fn agreement_without_one_time_prekey() {
        let (alice, bob) = (party(), party());
        let bundle = make_bundle(7, 1, &bob.identity, 3, &bob.spk, None, &mut OsRng);
        let base = KeyPair::generate(&mut OsRng);
        let a = agree_initiator(&alice.identity, &base, &bundle).unwrap();
        let b = agree_responder(&bob.identity, &bob.spk, None, alice.identity.public(), base.public()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn one_time_prekey_changes_the_secret() {
        let (alice, bob) = (party(), party());
        let base = KeyPair::generate(&mut OsRng);
        let with = make_bundle(7, 1, &bob.identity, 3, &bob.spk, Some((9, &bob.opk)), &mut OsRng);
        let without = make_bundle(7, 1, &bob.identity, 3, &bob.spk, None, &mut OsRng);
        assert_ne!(
            agree_initiator(&alice.identity, &base, &with).unwrap(),
            agree_initiator(&alice.identity, &base, &without).unwrap()
        );
    }

    #[test]
    fn mismatched_one_time_prekey_disagrees() {
        let (alice, bob) = (party(), party());
        let bundle = make_bundle(7, 1, &bob.identity, 3, &bob.spk, Some((9, &bob.opk)), &mut OsRng);
        let base = KeyPair::generate(&mut OsRng);
        let a = agree_initiator(&alice.identity, &base, &bundle).unwrap();
        let b = agree_responder(&bob.identity, &bob.spk, None, alice.identity.public(), base.public()).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn bad_signed_prekey_signature_is_rejected() {
        let (alice, bob) = (party(), party());
        let mut bundle = make_bundle(7, 1, &bob.identity, 3, &bob.spk, None, &mut OsRng);
        bundle.signed_pre_key_signature[5] ^= 1;
        let base = KeyPair::generate(&mut OsRng);
        assert_eq!(agree_initiator(&alice.identity, &base, &bundle), Err(SignalError::InvalidSignature));
    }

    #[test]
    fn substituted_signed_prekey_or_identity_is_rejected() {
        let (alice, bob, mallory) = (party(), party(), party());
        let base = KeyPair::generate(&mut OsRng);
        let mut swapped_spk = make_bundle(7, 1, &bob.identity, 3, &bob.spk, None, &mut OsRng);
        swapped_spk.signed_pre_key = *mallory.spk.public();
        assert!(agree_initiator(&alice.identity, &base, &swapped_spk).is_err());
        let mut swapped_identity = make_bundle(7, 1, &bob.identity, 3, &bob.spk, None, &mut OsRng);
        swapped_identity.identity_key = *mallory.identity.public();
        assert!(agree_initiator(&alice.identity, &base, &swapped_identity).is_err());
    }

    #[test]
    fn signature_covers_the_33_byte_serialised_key() {
        let bob = party();
        let sig = sign_signed_pre_key(&bob.identity, bob.spk.public(), &mut OsRng);
        bob.identity.public().verify(&bob.spk.public().serialize(), &sig).unwrap();
        assert!(bob.identity.public().verify(bob.spk.public().raw(), &sig).is_err());
    }
}
