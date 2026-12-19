//! Sender keys (group messaging): chain keys, message keys and per-sender state.
//!
//! Every member of a group owns one *sender chain* per group. The chain is a
//! hash ratchet, simpler than the Double Ratchet because it never takes DH
//! input:
//!
//! ```text
//! seed        = HMAC-SHA256(chain_key, 0x01)        message key seed
//! chain_key'  = HMAC-SHA256(chain_key, 0x02)        chain advance
//! okm (48 B)  = HKDF-SHA256(salt = none, ikm = seed, info = "WhisperGroup")
//! iv          = okm[0..16]        cipher_key = okm[16..48]      (AES-256-CBC)
//! ```
//!
//! The chain-key seed bytes follow notes section 3.4; the HKDF label and the
//! IV/key split are recalled interoperability facts, listed in the README
//! section "Interop verification". The chain, not DH, gives forward secrecy:
//! once a message key is derived the chain key moves on.
//!
//! A receiver tolerates reordering with bounded effort: a jump of more than
//! [`MAX_FUTURE_ITERATIONS`] is rejected, and at most [`MAX_SKIPPED_KEYS`]
//! skipped keys are kept per sender state (oldest evicted).
//!
//! [`SenderKeyState::message_key_for`] mutates state before the caller has
//! verified the ciphertext, so the group layer works on a clone and commits it
//! only on success.

use std::collections::VecDeque;

use aes::Aes256;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use rand::{CryptoRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{Result, SignalError};
use crate::kdf::{hkdf_sha256, hmac_sha256};
use crate::keys::{KeyPair, PrivateKey, PublicKey};
use crate::secret::Secret;
use crate::xeddsa;

/// Largest iteration jump accepted within one chain.
pub const MAX_FUTURE_ITERATIONS: u32 = 2000;
/// Skipped message keys retained per sender state.
pub const MAX_SKIPPED_KEYS: usize = 2000;
/// Sender states retained per `(group, sender)`; older ones serve late messages after rotation.
pub const MAX_STATES: usize = 5;

const MESSAGE_KEY_SEED: [u8; 1] = [0x01];
const CHAIN_KEY_SEED: [u8; 1] = [0x02];
const MESSAGE_KEY_INFO: &[u8] = b"WhisperGroup";

/// A chain key and the iteration it will produce the next message key for.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SenderChainKey {
    key: Secret<32>,
    iteration: u32,
}

impl SenderChainKey {
    /// Chain key `key` positioned at `iteration`.
    pub fn new(key: [u8; 32], iteration: u32) -> Self {
        Self { key: Secret::new(key), iteration }
    }

    /// Iteration this chain key derives the message key for.
    pub fn iteration(&self) -> u32 {
        self.iteration
    }

    /// The raw chain key (secret: only for distribution messages and tests).
    pub fn key(&self) -> &Secret<32> {
        &self.key
    }

    /// Message key for the current iteration.
    pub fn sender_message_key(&self) -> Result<SenderMessageKey> {
        let seed = Zeroizing::new(hmac_sha256(self.key.expose(), &[&MESSAGE_KEY_SEED]));
        SenderMessageKey::derive(self.iteration, &seed)
    }

    /// The chain key for the next iteration.
    pub fn next(&self) -> Result<Self> {
        let iteration = self
            .iteration
            .checked_add(1)
            .ok_or(SignalError::InvalidState("sender chain iteration overflow"))?;
        Ok(Self { key: Secret::new(hmac_sha256(self.key.expose(), &[&CHAIN_KEY_SEED])), iteration })
    }
}

/// IV and cipher key protecting one group message.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SenderMessageKey {
    iteration: u32,
    iv: Secret<16>,
    cipher_key: Secret<32>,
}

impl SenderMessageKey {
    fn derive(iteration: u32, seed: &[u8; 32]) -> Result<Self> {
        let mut okm = Zeroizing::new([0u8; 48]);
        hkdf_sha256(None, seed, MESSAGE_KEY_INFO, &mut *okm)?;
        let mut iv = [0u8; 16];
        let mut cipher_key = [0u8; 32];
        iv.copy_from_slice(&okm[..16]);
        cipher_key.copy_from_slice(&okm[16..]);
        Ok(Self { iteration, iv: Secret::new(iv), cipher_key: Secret::new(cipher_key) })
    }

    /// Iteration this key belongs to.
    pub fn iteration(&self) -> u32 {
        self.iteration
    }

    /// CBC initialisation vector.
    pub fn iv(&self) -> &Secret<16> {
        &self.iv
    }

    /// AES-256 key.
    pub fn cipher_key(&self) -> &Secret<32> {
        &self.cipher_key
    }

    /// AES-256-CBC with PKCS#7 padding.
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let enc = cbc::Encryptor::<Aes256>::new_from_slices(self.cipher_key.expose(), self.iv.expose())
            .map_err(|_| SignalError::InvalidState("bad cipher key length"))?;
        Ok(enc.encrypt_padded_vec::<Pkcs7>(plaintext))
    }

    /// Inverse of [`SenderMessageKey::encrypt`]. Padding errors map to `DecryptionFailed`.
    pub fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>> {
        let dec = cbc::Decryptor::<Aes256>::new_from_slices(self.cipher_key.expose(), self.iv.expose())
            .map_err(|_| SignalError::InvalidState("bad cipher key length"))?;
        dec.decrypt_padded_vec::<Pkcs7>(ciphertext).map_err(|_| SignalError::DecryptionFailed)
    }
}

/// One sender chain with its signing key and skipped message keys.
///
/// Our own state holds the signing private key; states received through a
/// distribution message hold only the public key.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SenderKeyState {
    key_id: u32,
    chain: SenderChainKey,
    signing_public: PublicKey,
    signing_private: Option<PrivateKey>,
    skipped: VecDeque<SenderMessageKey>,
}

impl SenderKeyState {
    /// Fresh random chain and signing key for our own sends.
    pub fn generate<R: RngCore + CryptoRng>(rng: &mut R) -> Self {
        let mut chain_key = [0u8; 32];
        rng.fill_bytes(&mut chain_key);
        let signing = KeyPair::generate(rng);
        let state = Self {
            key_id: rng.next_u32(),
            chain: SenderChainKey::new(chain_key, 0),
            signing_public: *signing.public(),
            signing_private: Some(signing.private().clone()),
            skipped: VecDeque::new(),
        };
        zeroize::Zeroize::zeroize(&mut chain_key);
        state
    }

    /// State for a remote sender, from the fields of its distribution message.
    pub fn from_distribution(key_id: u32, chain: SenderChainKey, signing_public: PublicKey) -> Self {
        Self { key_id, chain, signing_public, signing_private: None, skipped: VecDeque::new() }
    }

    /// Identifier of this chain, chosen by its owner.
    pub fn key_id(&self) -> u32 {
        self.key_id
    }

    /// The chain key and iteration the next message uses.
    pub fn chain(&self) -> &SenderChainKey {
        &self.chain
    }

    /// Iteration of the next message on this chain.
    pub fn iteration(&self) -> u32 {
        self.chain.iteration()
    }

    /// Public key that verifies this chain's messages.
    pub fn signing_public(&self) -> &PublicKey {
        &self.signing_public
    }

    /// Do we own this chain (can we sign and send)?
    pub fn can_sign(&self) -> bool {
        self.signing_private.is_some()
    }

    /// Number of skipped keys currently held.
    pub fn skipped_len(&self) -> usize {
        self.skipped.len()
    }

    /// XEdDSA-sign `message` with the chain's signing key.
    pub fn sign<R: RngCore + CryptoRng>(&self, message: &[u8], rng: &mut R) -> Result<[u8; xeddsa::SIGNATURE_LEN]> {
        let private = self.signing_private.as_ref().ok_or(SignalError::InvalidState("sender key is receive-only"))?;
        Ok(xeddsa::sign(private, message, rng))
    }

    /// Verify a signature against the chain's signing public key.
    pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result<()> {
        self.signing_public.verify(message, signature)
    }

    /// Message key for our next send; advances the chain.
    pub fn next_sending_key(&mut self) -> Result<SenderMessageKey> {
        let key = self.chain.sender_message_key()?;
        self.chain = self.chain.next()?;
        Ok(key)
    }

    /// Message key for `iteration` on a receive path.
    ///
    /// Past iterations come from the skipped-key store (and are consumed, so a
    /// replay fails with `DuplicateMessage`). Future iterations advance the
    /// chain, keeping the keys passed over, up to the bounds. Errors leave
    /// the state untouched; callers must still work on a clone because a later
    /// padding failure must not commit a successful advance.
    pub fn message_key_for(&mut self, iteration: u32) -> Result<SenderMessageKey> {
        let current = self.chain.iteration();
        if iteration < current {
            let pos = self
                .skipped
                .iter()
                .position(|k| k.iteration() == iteration)
                .ok_or(SignalError::DuplicateMessage)?;
            return self.skipped.remove(pos).ok_or(SignalError::DuplicateMessage);
        }
        if iteration - current > MAX_FUTURE_ITERATIONS {
            return Err(SignalError::TooFarAhead);
        }
        let mut chain = self.chain.clone();
        let mut skipped = std::mem::take(&mut self.skipped);
        while chain.iteration() < iteration {
            skipped.push_back(chain.sender_message_key()?);
            if skipped.len() > MAX_SKIPPED_KEYS {
                skipped.pop_front();
            }
            chain = chain.next()?;
        }
        let key = chain.sender_message_key()?;
        self.chain = chain.next()?;
        self.skipped = skipped;
        Ok(key)
    }
}

/// Every sender state known for one `(group, sender)`, newest first.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SenderKeyRecord {
    states: VecDeque<SenderKeyState>,
}

impl SenderKeyRecord {
    /// Empty record.
    pub fn new() -> Self {
        Self::default()
    }

    /// Is there no state at all?
    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// Number of states held.
    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// The newest state: the one used for sending.
    pub fn current(&self) -> Option<&SenderKeyState> {
        self.states.front()
    }

    /// The state with `key_id`.
    pub fn state(&self, key_id: u32) -> Option<&SenderKeyState> {
        self.states.iter().find(|s| s.key_id() == key_id)
    }

    /// Mutable access to the state with `key_id`.
    pub fn state_mut(&mut self, key_id: u32) -> Option<&mut SenderKeyState> {
        self.states.iter_mut().find(|s| s.key_id() == key_id)
    }

    /// Make `state` the newest, replacing any state with the same id and
    /// dropping the oldest beyond [`MAX_STATES`].
    pub fn push_current(&mut self, state: SenderKeyState) {
        self.states.retain(|s| s.key_id() != state.key_id());
        self.states.push_front(state);
        self.states.truncate(MAX_STATES);
    }

    /// Serialise (JSON, contains secrets).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|e| SignalError::Serialization(e.to_string()))
    }

    /// Restore from [`SenderKeyRecord::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes).map_err(|e| SignalError::Serialization(e.to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    fn chain() -> SenderChainKey {
        SenderChainKey::new([0x42; 32], 0)
    }

    #[test]
    fn derivation_uses_the_documented_seeds() {
        let c = chain();
        // message key: HKDF(seed = HMAC(ck, 0x01)); chain advance: HMAC(ck, 0x02)
        let seed = hmac_sha256(&[0x42; 32], &[&[0x01]]);
        let mut okm = [0u8; 48];
        hkdf_sha256(None, &seed, b"WhisperGroup", &mut okm).unwrap();
        let mk = c.sender_message_key().unwrap();
        assert_eq!(mk.iv().expose()[..], okm[..16]);
        assert_eq!(mk.cipher_key().expose()[..], okm[16..]);
        let next = c.next().unwrap();
        assert_eq!(next.key().expose(), &hmac_sha256(&[0x42; 32], &[&[0x02]]));
        assert_eq!(next.iteration(), 1);
        assert_ne!(next.sender_message_key().unwrap(), mk);
    }

    #[test]
    fn chain_is_deterministic() {
        let a = chain().next().unwrap().next().unwrap();
        let b = chain().next().unwrap().next().unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn chain_iteration_overflow_is_an_error() {
        assert!(SenderChainKey::new([1; 32], u32::MAX).next().is_err());
    }

    #[test]
    fn cbc_round_trip_and_wrong_key() {
        let k0 = chain().sender_message_key().unwrap();
        let k1 = chain().next().unwrap().sender_message_key().unwrap();
        let ct = k0.encrypt(b"hello group").unwrap();
        assert_eq!(k0.decrypt(&ct).unwrap(), b"hello group");
        assert!(k1.decrypt(&ct).map(|p| p != b"hello group").unwrap_or(true));
    }

    fn pair() -> (SenderKeyState, SenderKeyState) {
        let own = SenderKeyState::generate(&mut OsRng);
        let remote = SenderKeyState::from_distribution(own.key_id(), own.chain().clone(), *own.signing_public());
        (own, remote)
    }

    #[test]
    fn in_order_send_and_receive() {
        let (mut own, mut remote) = pair();
        for i in 0..5u32 {
            let sk = own.next_sending_key().unwrap();
            assert_eq!(sk.iteration(), i);
            assert_eq!(remote.message_key_for(i).unwrap(), sk);
        }
        assert_eq!(remote.skipped_len(), 0);
        assert!(own.can_sign() && !remote.can_sign());
    }

    #[test]
    fn out_of_order_keys_are_kept_and_consumed_once() {
        let (mut own, mut remote) = pair();
        let keys: Vec<_> = (0..4).map(|_| own.next_sending_key().unwrap()).collect();
        assert_eq!(remote.message_key_for(3).unwrap(), keys[3]);
        assert_eq!(remote.skipped_len(), 3);
        assert_eq!(remote.message_key_for(1).unwrap(), keys[1]);
        assert_eq!(remote.message_key_for(0).unwrap(), keys[0]);
        assert_eq!(remote.message_key_for(2).unwrap(), keys[2]);
        assert_eq!(remote.skipped_len(), 0);
        for i in 0..4 {
            assert_eq!(remote.message_key_for(i), Err(SignalError::DuplicateMessage));
        }
    }

    #[test]
    fn jump_beyond_bound_is_rejected_and_state_is_untouched() {
        let (_, mut remote) = pair();
        assert_eq!(remote.message_key_for(MAX_FUTURE_ITERATIONS + 1), Err(SignalError::TooFarAhead));
        assert_eq!(remote.iteration(), 0);
        assert_eq!(remote.skipped_len(), 0);
        // exactly at the bound is fine
        assert!(remote.message_key_for(MAX_FUTURE_ITERATIONS).is_ok());
    }

    #[test]
    fn skipped_keys_are_evicted_oldest_first() {
        let (_, mut remote) = pair();
        // Two max-size jumps leave more skipped keys than we keep.
        remote.message_key_for(MAX_FUTURE_ITERATIONS).unwrap();
        let second = MAX_FUTURE_ITERATIONS * 2;
        remote.message_key_for(second).unwrap();
        assert_eq!(remote.skipped_len(), MAX_SKIPPED_KEYS);
        // The oldest keys (iteration 0..) were evicted; the newest skipped one remains.
        assert_eq!(remote.message_key_for(0), Err(SignalError::DuplicateMessage));
        assert!(remote.message_key_for(second - 1).is_ok());
    }

    #[test]
    fn record_keeps_newest_first_and_bounds_states() {
        let mut rec = SenderKeyRecord::new();
        assert!(rec.is_empty() && rec.current().is_none());
        let mut ids = Vec::new();
        for _ in 0..MAX_STATES + 2 {
            let s = SenderKeyState::generate(&mut OsRng);
            ids.push(s.key_id());
            rec.push_current(s);
        }
        assert_eq!(rec.len(), MAX_STATES);
        assert_eq!(rec.current().unwrap().key_id(), *ids.last().unwrap());
        assert!(rec.state(ids[0]).is_none());
        assert!(rec.state(ids[ids.len() - MAX_STATES]).is_some());
    }

    #[test]
    fn record_round_trips_through_bytes() {
        let (mut own, mut remote) = pair();
        for _ in 0..3 {
            own.next_sending_key().unwrap();
        }
        remote.message_key_for(2).unwrap();
        let mut rec = SenderKeyRecord::new();
        rec.push_current(remote);
        let back = SenderKeyRecord::from_bytes(&rec.to_bytes().unwrap()).unwrap();
        let mut restored = back.current().unwrap().clone();
        assert_eq!(restored.iteration(), 3);
        assert_eq!(restored.skipped_len(), 2);
        assert!(restored.message_key_for(0).is_ok());
        assert!(SenderKeyRecord::from_bytes(b"nope").is_err());
    }

    #[test]
    fn signing_requires_ownership() {
        let (own, remote) = pair();
        let sig = own.sign(b"m", &mut OsRng).unwrap();
        remote.verify(b"m", &sig).unwrap();
        assert!(remote.verify(b"x", &sig).is_err());
        assert!(remote.sign(b"m", &mut OsRng).is_err());
    }
}
