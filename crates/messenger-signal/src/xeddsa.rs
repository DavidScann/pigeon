//! XEdDSA signatures (Signal's XEdDSA specification, section 4).
//!
//! An X25519 key pair signs and verifies Ed25519-style signatures:
//!
//! * the Montgomery public key `u` maps to the Edwards point `A` with sign bit 0;
//! * signing recomputes `A = kB` from the private scalar and negates `k` when
//!   `A` has sign bit 1, so the signer's `A` always equals the converted `u`;
//! * the nonce is `r = hash1(a || M || Z) mod q` with 64 fresh random bytes `Z`;
//! * verification is the Ed25519 equation `R == sB - hA`, with `A` taken at
//!   the sign bit carried in the top bit of the signature's last byte.
//!
//! That last point is how deployed clients sign: they keep `k` as it is and
//! store `A`'s sign bit in the signature (the top bit of `s`, always zero for a
//! reduced `s`) instead of negating. A verifier that assumes sign bit 0 rejects
//! about half of their signatures. Signatures made here carry bit 0 there and
//! verify either way.
//!
//! `hash1(X)` is SHA-512 of `X` prefixed with `2^256 - 2` in little-endian
//! (byte `0xFE`, then 31 bytes of `0xFF`), which separates the nonce hash from
//! the challenge hash `h = SHA-512(R || A || M)`.

use curve25519_dalek::edwards::EdwardsPoint;
use curve25519_dalek::scalar::{Scalar, clamp_integer};
use curve25519_dalek::MontgomeryPoint;
use rand::{CryptoRng, RngCore};
use sha2::{Digest, Sha512};
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

use crate::error::{Result, SignalError};
use crate::keys::{KeyPair, PrivateKey, PublicKey};

/// Signature length in bytes (`R || s`).
pub const SIGNATURE_LEN: usize = 64;

/// Sign `message` with `private` using 64 random bytes from `rng`.
pub fn sign<R: RngCore + CryptoRng>(
    private: &PrivateKey,
    message: &[u8],
    rng: &mut R,
) -> [u8; SIGNATURE_LEN] {
    let mut z = [0u8; 64];
    rng.fill_bytes(&mut z);
    let sig = sign_with_nonce(private, message, &z);
    z.zeroize();
    sig
}

/// Sign with caller-supplied 64-byte randomness `z` (exposed for tests).
pub fn sign_with_nonce(private: &PrivateKey, message: &[u8], z: &[u8; 64]) -> [u8; SIGNATURE_LEN] {
    let mut k = Scalar::from_bytes_mod_order(clamp_integer(*private.raw()));
    let big_a = EdwardsPoint::mul_base(&k).compress();
    let mut a_bytes = big_a.to_bytes();
    let negate = a_bytes[31] >> 7 == 1;
    a_bytes[31] &= 0x7f; // A has sign bit 0
    let mut a = if negate { -k } else { k };
    k.zeroize();

    let mut hash1_prefix = [0xffu8; 32];
    hash1_prefix[0] = 0xfe;
    let mut r_hash = Sha512::new();
    r_hash.update(hash1_prefix);
    r_hash.update(a.as_bytes());
    r_hash.update(message);
    r_hash.update(z);
    let r_wide: [u8; 64] = r_hash.finalize().into();
    let mut r = Scalar::from_bytes_mod_order_wide(&r_wide);
    let big_r = EdwardsPoint::mul_base(&r).compress();

    let h = challenge(big_r.as_bytes(), &a_bytes, message);
    let s = r + h * a;
    a.zeroize();
    r.zeroize();

    let mut sig = [0u8; SIGNATURE_LEN];
    sig[..32].copy_from_slice(big_r.as_bytes());
    sig[32..].copy_from_slice(s.as_bytes());
    sig
}

/// `h = SHA-512(R || A || M) mod q`.
fn challenge(r: &[u8; 32], a: &[u8; 32], message: &[u8]) -> Scalar {
    let mut hash = Sha512::new();
    hash.update(r);
    hash.update(a);
    hash.update(message);
    let wide: [u8; 64] = hash.finalize().into();
    Scalar::from_bytes_mod_order_wide(&wide)
}

/// True if the 32 little-endian bytes encode an integer `>= 2^255 - 19`.
fn u_not_canonical(u: &[u8; 32]) -> bool {
    if u[31] & 0x80 != 0 {
        return true;
    }
    u[31] == 0x7f && u[1..31].iter().all(|b| *b == 0xff) && u[0] >= 0xed
}

/// Verify an XEdDSA signature. Returns `Ok(())` or [`SignalError::InvalidSignature`].
pub fn verify(public: &PublicKey, message: &[u8], signature: &[u8]) -> Result<()> {
    let sig: &[u8; SIGNATURE_LEN] = signature.try_into().map_err(|_| SignalError::InvalidSignature)?;
    if u_not_canonical(public.raw()) {
        return Err(SignalError::InvalidSignature);
    }
    let sign_bit = sig[63] >> 7;
    let a_point = MontgomeryPoint(*public.raw())
        .to_edwards(sign_bit)
        .ok_or(SignalError::InvalidSignature)?;
    if a_point.is_small_order() {
        return Err(SignalError::InvalidSignature);
    }
    let a_bytes = a_point.compress().to_bytes();

    let mut r_bytes = [0u8; 32];
    r_bytes.copy_from_slice(&sig[..32]);
    let mut s_bytes = [0u8; 32];
    s_bytes.copy_from_slice(&sig[32..]);
    s_bytes[31] &= 0x7f; // the sign bit of A, not part of s
    // Stricter than the spec's `s < 2^253`: require the canonical `s < q`,
    // which every honest signer produces.
    let s: Option<Scalar> = Scalar::from_canonical_bytes(s_bytes).into();
    let s = s.ok_or(SignalError::InvalidSignature)?;

    let h = challenge(&r_bytes, &a_bytes, message);
    // R' = sB - hA. Comparing encodings also rejects non-canonical R.
    let r_check = EdwardsPoint::vartime_double_scalar_mul_basepoint(&-h, &a_point, &s).compress();
    if bool::from(r_check.as_bytes().ct_eq(&r_bytes)) {
        Ok(())
    } else {
        Err(SignalError::InvalidSignature)
    }
}

impl KeyPair {
    /// XEdDSA-sign `message` with this key pair's private key.
    pub fn sign<R: RngCore + CryptoRng>(&self, message: &[u8], rng: &mut R) -> [u8; SIGNATURE_LEN] {
        sign(self.private(), message, rng)
    }
}

impl PublicKey {
    /// Verify an XEdDSA signature made by the matching private key.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<()> {
        verify(self, message, signature)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn round_trip_over_many_keys_covers_both_sign_bits() {
        let mut seen = [false; 2];
        for i in 0..64u8 {
            let kp = KeyPair::generate(&mut OsRng);
            let a = EdwardsPoint::mul_base(&Scalar::from_bytes_mod_order(clamp_integer(*kp.private().raw())));
            seen[(a.compress().as_bytes()[31] >> 7) as usize] = true;
            let msg = vec![i; i as usize];
            let sig = kp.sign(&msg, &mut OsRng);
            kp.public().verify(&msg, &sig).unwrap();
        }
        assert!(seen[0] && seen[1], "test keys must exercise both Edwards sign bits");
    }

    /// Signs the way deployed clients do: `k` is never negated and the sign bit
    /// of `A` travels in the top bit of the signature's last byte.
    fn sign_keeping_sign_bit(private: &PrivateKey, message: &[u8], z: &[u8; 64]) -> [u8; SIGNATURE_LEN] {
        let k = Scalar::from_bytes_mod_order(clamp_integer(*private.raw()));
        let a_bytes = EdwardsPoint::mul_base(&k).compress().to_bytes();
        let mut prefix = [0xffu8; 32];
        prefix[0] = 0xfe;
        let r_wide: [u8; 64] = Sha512::new()
            .chain_update(prefix)
            .chain_update(k.as_bytes())
            .chain_update(message)
            .chain_update(z)
            .finalize()
            .into();
        let r = Scalar::from_bytes_mod_order_wide(&r_wide);
        let big_r = EdwardsPoint::mul_base(&r).compress();
        let s = r + challenge(big_r.as_bytes(), &a_bytes, message) * k;
        let mut sig = [0u8; SIGNATURE_LEN];
        sig[..32].copy_from_slice(big_r.as_bytes());
        sig[32..].copy_from_slice(s.as_bytes());
        sig[63] |= a_bytes[31] & 0x80;
        sig
    }

    #[test]
    fn signatures_carrying_the_sign_bit_verify_and_the_bit_is_checked() {
        let mut seen = [false; 2];
        for i in 0..64u8 {
            let kp = KeyPair::generate(&mut OsRng);
            let msg = [5u8, i];
            let sig = sign_keeping_sign_bit(kp.private(), &msg, &[i; 64]);
            seen[(sig[63] >> 7) as usize] = true;
            kp.public().verify(&msg, &sig).unwrap();
            let mut flipped = sig;
            flipped[63] ^= 0x80;
            assert!(kp.public().verify(&msg, &flipped).is_err(), "the bit picks A; the other A must fail");
        }
        assert!(seen[0] && seen[1], "test keys must exercise both Edwards sign bits");
    }

    #[test]
    fn wrong_key_fails() {
        let a = KeyPair::generate(&mut OsRng);
        let b = KeyPair::generate(&mut OsRng);
        let sig = a.sign(b"hello", &mut OsRng);
        assert_eq!(b.public().verify(b"hello", &sig), Err(SignalError::InvalidSignature));
    }

    #[test]
    fn tampered_message_fails() {
        let a = KeyPair::generate(&mut OsRng);
        let sig = a.sign(b"hello", &mut OsRng);
        assert!(a.public().verify(b"hellp", &sig).is_err());
        assert!(a.public().verify(b"hello!", &sig).is_err());
    }

    #[test]
    fn tampered_signature_fails() {
        let a = KeyPair::generate(&mut OsRng);
        let sig = a.sign(b"hello", &mut OsRng);
        for i in [0usize, 31, 32, 63] {
            let mut bad = sig;
            bad[i] ^= 0x01;
            assert!(a.public().verify(b"hello", &bad).is_err(), "byte {i}");
        }
        assert!(a.public().verify(b"hello", &sig[..63]).is_err());
    }

    #[test]
    fn nonce_randomises_signature_but_both_verify() {
        let a = KeyPair::generate(&mut OsRng);
        let s1 = sign_with_nonce(a.private(), b"m", &[1u8; 64]);
        let s2 = sign_with_nonce(a.private(), b"m", &[2u8; 64]);
        assert_ne!(s1, s2);
        a.public().verify(b"m", &s1).unwrap();
        a.public().verify(b"m", &s2).unwrap();
        assert_eq!(s1, sign_with_nonce(a.private(), b"m", &[1u8; 64]));
    }

    #[test]
    fn non_canonical_s_is_rejected() {
        let a = KeyPair::generate(&mut OsRng);
        let mut sig = a.sign(b"m", &mut OsRng);
        sig[63] |= 0xf0;
        assert!(a.public().verify(b"m", &sig).is_err());
    }

    #[test]
    fn small_order_and_non_canonical_public_keys_are_rejected() {
        let sig = [0u8; 64];
        assert!(verify(&PublicKey::from_raw([0u8; 32]), b"m", &sig).is_err());
        let mut p = [0xffu8; 32];
        p[31] = 0x7f;
        assert!(verify(&PublicKey::from_raw(p), b"m", &sig).is_err());
    }
}
