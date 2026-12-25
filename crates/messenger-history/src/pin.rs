//! Turning the PIN into keys with the help of Messenger's vault, without telling it the PIN.
//!
//! This is the client half of OPAQUE as the vault speaks it: an early draft, not RFC 9807.
//! Ristretto255 with SHA-512 for the oblivious function (`VOPRF06`), PBKDF2 to harden its
//! output, the "base" envelope and 3DH. Read from the MIT-licensed
//! [bytemare/opaque](https://github.com/bytemare/opaque) at `16a10d18` and its `voprf` and
//! `cryptotools`, and checked against logins made by that library.
//!
//! The vault counts a try when a login *starts*. A wrong PIN shows here, on the phone.

use core::num::NonZeroU32;

use curve25519_dalek::constants::RISTRETTO_BASEPOINT_TABLE;
use curve25519_dalek::ristretto::{CompressedRistretto, RistrettoPoint};
use curve25519_dalek::scalar::Scalar;
use curve25519_dalek::traits::IsIdentity;
use hkdf::Hkdf;
use hmac::{Hmac, KeyInit, Mac};
use rand::{CryptoRng, RngCore};
use sha2::{Digest, Sha512};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

use crate::Error;

/// Ciphersuite context: base mode, suite 1.
const GROUP_TAG: &[u8] = b"VOPRF06-HashToGroup-\x00\x00\x01";
const FINAL_TAG: &[u8] = b"VOPRF06-Finalize-\x00\x00\x01";
const SALT: &[u8] = b"OPAQUE_PBKDF2_SALT";
const ROUNDS: NonZeroU32 = NonZeroU32::new(100_000).unwrap();
const FIRST_LEN: usize = 98;
/// The answer without the server's extra information.
const ANSWER_LEN: usize = 323;
const MAX_EXTRA: usize = 1024;

type Key = Zeroizing<[u8; 64]>;

/// A login that was started. It can be finished once.
pub struct PinLogin {
    pin: Zeroizing<Vec<u8>>,
    blind: Scalar,
    ephemeral: Scalar,
    first: [u8; FIRST_LEN],
}

/// What a right PIN gives.
pub struct PinKeys {
    /// The proof to send back.
    pub message: [u8; 64],
    pub(crate) session: Key,
    pub(crate) export: Key,
}

impl Drop for PinLogin {
    fn drop(&mut self) {
        self.blind.zeroize();
        self.ephemeral.zeroize();
    }
}

fn random_scalar<R: RngCore + CryptoRng>(rng: &mut R) -> Scalar {
    loop {
        let mut wide = Zeroizing::new([0u8; 64]);
        rng.fill_bytes(&mut *wide);
        let scalar = Scalar::from_bytes_mod_order_wide(&wide);
        if scalar != Scalar::ZERO {
            return scalar;
        }
    }
}

/// `expand_message_xmd` with SHA-512 for 64 bytes, then the group's own map.
fn hash_to_group(input: &[u8]) -> RistrettoPoint {
    let tag_len = [GROUP_TAG.len() as u8];
    let first = Sha512::new()
        .chain_update([0u8; 128])
        .chain_update(input)
        .chain_update([0, 64, 0])
        .chain_update(GROUP_TAG)
        .chain_update(tag_len)
        .finalize();
    let uniform = Sha512::new()
        .chain_update(first)
        .chain_update([1])
        .chain_update(GROUP_TAG)
        .chain_update(tag_len)
        .finalize();
    RistrettoPoint::from_uniform_bytes(&uniform.into())
}

fn prefixed(hash: &mut Sha512, bytes: &[u8]) {
    hash.update((bytes.len() as u16).to_be_bytes());
    hash.update(bytes);
}

fn expand(key: &[u8], info: &[u8], out: &mut [u8]) -> Result<(), Error> {
    Hkdf::<Sha512>::from_prk(key)
        .and_then(|hkdf| hkdf.expand(info, out).map_err(|_| hkdf::InvalidPrkLength))
        .map_err(|_| Error::Malformed)
}

fn label(key: &[u8], name: &str, context: &[u8]) -> Result<Key, Error> {
    let mut info = vec![0, 64, (7 + name.len()) as u8];
    info.extend_from_slice(b"OPAQUE ");
    info.extend_from_slice(name.as_bytes());
    info.push(context.len() as u8);
    info.extend_from_slice(context);
    let mut out = Zeroizing::new([0; 64]);
    expand(key, &info, &mut *out)?;
    Ok(out)
}

fn mac(key: &[u8], parts: &[&[u8]]) -> [u8; 64] {
    let mut mac = <Hmac<Sha512> as KeyInit>::new_from_slice(key).expect("any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

fn point(bytes: &[u8]) -> Result<RistrettoPoint, Error> {
    CompressedRistretto::from_slice(bytes)
        .ok()
        .and_then(|bytes| bytes.decompress())
        .filter(|point| !point.is_identity())
        .ok_or(Error::Malformed)
}

impl PinLogin {
    pub fn begin<R: RngCore + CryptoRng>(pin: &[u8], rng: &mut R) -> Result<Self, Error> {
        let mut nonce = [0u8; 32];
        rng.fill_bytes(&mut nonce);
        let (blind, ephemeral) = (random_scalar(rng), random_scalar(rng));
        Self::with(pin, blind, nonce, ephemeral)
    }

    pub(crate) fn with(pin: &[u8], blind: Scalar, nonce: [u8; 32], ephemeral: Scalar) -> Result<Self, Error> {
        if pin.is_empty() || pin.len() > 256 {
            return Err(Error::Malformed);
        }
        let mut first = [0u8; FIRST_LEN];
        first[..32].copy_from_slice((hash_to_group(pin) * blind).compress().as_bytes());
        first[32..64].copy_from_slice(&nonce);
        // Two zero bytes: we send no information of our own.
        first[66..].copy_from_slice((RISTRETTO_BASEPOINT_TABLE * &ephemeral).compress().as_bytes());
        Ok(Self { pin: Zeroizing::new(pin.to_vec()), blind, ephemeral, first })
    }

    /// What starts the login, and spends a try.
    pub fn first_message(&self) -> &[u8] {
        &self.first
    }

    /// Read the vault's answer. [`Error::WrongPin`] when the PIN is not the one it was set with.
    pub fn finish(self, answer: &[u8]) -> Result<PinKeys, Error> {
        let extra_len = answer.len().checked_sub(ANSWER_LEN).filter(|n| *n <= MAX_EXTRA).ok_or(Error::Malformed)?;
        if answer[64] != 1 || usize::from(u16::from_be_bytes([answer[257], answer[258]])) != extra_len {
            return Err(Error::Malformed);
        }
        let (evaluated, server_public) = (&answer[..32], &answer[32..64]);
        let (envelope, tag) = (&answer[64..129], &answer[129..193]);
        let server_ephemeral = &answer[225..257];
        let (extra, server_mac) = answer[259..].split_at(extra_len);
        if evaluated == &self.first[..32] {
            return Err(Error::Malformed);
        }
        let (evaluated_point, server_point, server_ephemeral_point) =
            (point(evaluated)?, point(server_public)?, point(server_ephemeral)?);

        // The oblivious function's output, hardened, then the keys of the envelope.
        let unblinded = (evaluated_point * self.blind.invert()).compress();
        let mut hash = Sha512::new();
        prefixed(&mut hash, &self.pin);
        prefixed(&mut hash, unblinded.as_bytes());
        prefixed(&mut hash, FINAL_TAG);
        let output = Zeroizing::new(<[u8; 64]>::from(hash.finalize()));
        let mut hardened = Zeroizing::new([0u8; 64]);
        ring::pbkdf2::derive(ring::pbkdf2::PBKDF2_HMAC_SHA512, ROUNDS, SALT, &*output, &mut *hardened);
        let (inner, secret) = (Hkdf::<Sha512>::extract(Some(&envelope[1..33]), &*hardened).0, &envelope[33..]);
        let key = Zeroizing::new(<[u8; 64]>::from(inner));
        let mut auth: Key = Zeroizing::new([0; 64]);
        expand(&*key, b"AuthKey", &mut *auth)?;
        if !bool::from(mac(&*auth, &[envelope, server_public]).ct_eq(tag)) {
            return Err(Error::WrongPin);
        }
        let mut export: Key = Zeroizing::new([0; 64]);
        expand(&*key, b"ExportKey", &mut *export)?;
        let mut own = Zeroizing::new([0u8; 32]);
        expand(&*key, b"Pad", &mut *own)?;
        own.iter_mut().zip(secret).for_each(|(pad, byte)| *pad ^= byte);
        let own = Option::<Scalar>::from(Scalar::from_canonical_bytes(*own)).ok_or(Error::Malformed)?;
        let own_public = (RISTRETTO_BASEPOINT_TABLE * &own).compress();

        // 3DH over the whole exchange.
        let mut shared = Zeroizing::new([0u8; 96]);
        let agreed = [
            server_ephemeral_point * self.ephemeral,
            server_point * self.ephemeral,
            server_ephemeral_point * own,
        ];
        for (slot, point) in shared.chunks_exact_mut(32).zip(agreed) {
            slot.copy_from_slice(point.compress().as_bytes());
        }
        let mut transcript = Sha512::new();
        transcript.update(b"3DH");
        prefixed(&mut transcript, own_public.as_bytes());
        transcript.update(self.first);
        prefixed(&mut transcript, server_public);
        transcript.update(&answer[..257]);
        let context = transcript.clone().finalize();
        let master = Zeroizing::new(<[u8; 64]>::from(Hkdf::<Sha512>::extract(None, &*shared).0));
        let handshake = label(&*master, "handshake secret", &context)?;
        let session = label(&*master, "session secret", &context)?;
        prefixed(&mut transcript, extra);
        let expected = mac(&*label(&*handshake, "server mac", &[])?, &[&transcript.clone().finalize()]);
        if !bool::from(expected.ct_eq(server_mac)) {
            return Err(Error::Decrypt);
        }
        transcript.update(server_mac);
        let message = mac(&*label(&*handshake, "client mac", &[])?, &[&transcript.finalize()]);
        Ok(PinKeys { message, session, export })
    }
}
