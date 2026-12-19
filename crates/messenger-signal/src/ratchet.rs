//! Double Ratchet, Signal variant (Signal's Double Ratchet specification).
//!
//! Key schedule:
//!
//! * root ratchet: `(root', chain) = HKDF(salt = root, ikm = DH, info = "WhisperRatchet")`, 64 bytes;
//! * chain step: message-key seed `HMAC(chain, 0x01)`, next chain key `HMAC(chain, 0x02)`;
//! * message keys: `HKDF(salt = 0^32, ikm = seed, info = "WhisperMessageKeys")`, 80 bytes
//!   split into AES-256 key (32), HMAC-SHA256 key (32) and CBC IV (16).
//!
//! Differences from the spec's abstract algorithm, all following Signal:
//!
//! * the initiator keeps the X3DH chain key as a receiver chain for Bob's signed
//!   prekey, and the responder keeps it as a sender chain, so either side can
//!   send before it has received anything;
//! * receiver chains are retained (the last [`MAX_RECEIVER_CHAINS`]), so a late
//!   message from an older ratchet key still decrypts without eager skipping;
//! * skipped message keys are stored per `(ratchet key, counter)`.
//!
//! Bounds: a message may jump at most [`MAX_SKIP`] counters ahead of its chain,
//! and at most [`MAX_SKIPPED_KEYS`] skipped keys are kept (oldest evicted).
//!
//! [`SessionState::receive_keys`] mutates state before the caller has verified the
//! MAC, so callers must work on a clone and commit it only on success; the
//! [`crate::session`] layer does exactly that.

use std::collections::VecDeque;

use aes::Aes256;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use rand::{CryptoRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{Result, SignalError};
use crate::kdf::{hkdf_sha256, hmac_sha256};
use crate::keys::{KeyPair, PublicKey};
use crate::secret::Secret;
use crate::x3dh::X3dhKeys;

/// Largest counter jump accepted within one chain.
pub const MAX_SKIP: u32 = 2000;
/// Largest number of skipped message keys kept across all chains.
pub const MAX_SKIPPED_KEYS: usize = 2000;
/// Receiver chains retained (one per remote ratchet key).
pub const MAX_RECEIVER_CHAINS: usize = 5;
/// Session format version (message version byte is `0x33`).
pub const SESSION_VERSION: u8 = 3;

const ROOT_INFO: &[u8] = b"WhisperRatchet";
const MESSAGE_KEYS_INFO: &[u8] = b"WhisperMessageKeys";

/// Keys protecting one message.
#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct MessageKeys {
    /// AES-256-CBC key.
    pub cipher_key: Secret<32>,
    /// HMAC-SHA256 key for the message MAC.
    pub mac_key: Secret<32>,
    /// CBC initialisation vector.
    pub iv: Secret<16>,
    /// Message counter within its chain.
    pub counter: u32,
}

impl MessageKeys {
    fn derive(seed: &[u8; 32], counter: u32) -> Result<Self> {
        let mut okm = Zeroizing::new([0u8; 80]);
        hkdf_sha256(None, seed, MESSAGE_KEYS_INFO, &mut *okm)?;
        let mut cipher_key = [0u8; 32];
        let mut mac_key = [0u8; 32];
        let mut iv = [0u8; 16];
        cipher_key.copy_from_slice(&okm[..32]);
        mac_key.copy_from_slice(&okm[32..64]);
        iv.copy_from_slice(&okm[64..]);
        Ok(Self {
            cipher_key: Secret::new(cipher_key),
            mac_key: Secret::new(mac_key),
            iv: Secret::new(iv),
            counter,
        })
    }

    /// AES-256-CBC with PKCS#7 padding.
    pub fn encrypt(&self, plaintext: &[u8]) -> Result<Vec<u8>> {
        let enc = cbc::Encryptor::<Aes256>::new_from_slices(self.cipher_key.expose(), self.iv.expose())
            .map_err(|_| SignalError::InvalidState("bad cipher key length"))?;
        Ok(enc.encrypt_padded_vec::<Pkcs7>(plaintext))
    }

    /// Inverse of [`MessageKeys::encrypt`]. Padding errors map to `DecryptionFailed`.
    pub fn decrypt(&self, ciphertext: &[u8]) -> Result<Vec<u8>> {
        let dec = cbc::Decryptor::<Aes256>::new_from_slices(self.cipher_key.expose(), self.iv.expose())
            .map_err(|_| SignalError::InvalidState("bad cipher key length"))?;
        dec.decrypt_padded_vec::<Pkcs7>(ciphertext)
            .map_err(|_| SignalError::DecryptionFailed)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ChainKey {
    key: Secret<32>,
    /// Counter of the *next* message key this chain yields.
    index: u32,
}

impl ChainKey {
    /// Take the message keys at the current index and advance the chain.
    fn step(&mut self) -> Result<MessageKeys> {
        let seed = Zeroizing::new(hmac_sha256(self.key.expose(), &[&[0x01]]));
        let keys = MessageKeys::derive(&seed, self.index)?;
        self.key = Secret::new(hmac_sha256(self.key.expose(), &[&[0x02]]));
        self.index = self.index.checked_add(1).ok_or(SignalError::InvalidState("chain exhausted"))?;
        Ok(keys)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SenderChain {
    ratchet: KeyPair,
    chain: ChainKey,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ReceiverChain {
    ratchet: PublicKey,
    chain: ChainKey,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct SkippedKey {
    ratchet: PublicKey,
    keys: MessageKeys,
}

/// Prekey bookkeeping kept until the peer answers, so outgoing messages are
/// wrapped in `PreKeySignalMessage`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPreKey {
    /// One-time prekey id used, if any.
    pub pre_key_id: Option<u32>,
    /// Signed prekey id used.
    pub signed_pre_key_id: u32,
    /// Alice's X3DH base (ephemeral) key.
    pub base_key: PublicKey,
}

/// Keys and header values for one outgoing message.
#[derive(Debug)]
pub struct SendKeys {
    /// Our current ratchet public key (goes in the message header).
    pub ratchet_key: PublicKey,
    /// Message counter in the sending chain.
    pub counter: u32,
    /// Number of messages sent in the previous sending chain.
    pub previous_counter: u32,
    /// Keys for this message.
    pub keys: MessageKeys,
}

/// One direction-agnostic session with a single remote device.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionState {
    version: u8,
    /// Our identity public key.
    pub local_identity: PublicKey,
    /// Their identity public key.
    pub remote_identity: PublicKey,
    /// Our registration id.
    pub local_registration_id: u32,
    /// Their registration id.
    pub remote_registration_id: u32,
    root_key: Secret<32>,
    sender: Option<SenderChain>,
    receivers: Vec<ReceiverChain>,
    previous_counter: u32,
    skipped: VecDeque<SkippedKey>,
    /// Set on the initiator until the first reply arrives.
    pub pending_pre_key: Option<PendingPreKey>,
    /// Alice's X3DH base key, used to recognise a repeated `PreKeySignalMessage`.
    pub base_key: PublicKey,
}

fn kdf_root(root: &Secret<32>, dh: &Secret<32>) -> Result<(Secret<32>, Secret<32>)> {
    let mut okm = Zeroizing::new([0u8; 64]);
    hkdf_sha256(Some(root.expose()), dh.expose(), ROOT_INFO, &mut *okm)?;
    let mut new_root = [0u8; 32];
    let mut chain = [0u8; 32];
    new_root.copy_from_slice(&okm[..32]);
    chain.copy_from_slice(&okm[32..]);
    Ok((Secret::new(new_root), Secret::new(chain)))
}

impl SessionState {
    /// Alice: start from X3DH output and Bob's signed prekey as his first ratchet key.
    #[allow(clippy::too_many_arguments)]
    pub fn new_initiator<R: RngCore + CryptoRng>(
        x3dh: X3dhKeys,
        local_identity: PublicKey,
        remote_identity: PublicKey,
        local_registration_id: u32,
        remote_registration_id: u32,
        their_ratchet_key: PublicKey,
        base_key: PublicKey,
        pending: PendingPreKey,
        rng: &mut R,
    ) -> Result<Self> {
        let ratchet = KeyPair::generate(rng);
        let (root_key, chain_key) = kdf_root(&x3dh.root_key, &ratchet.agree(&their_ratchet_key)?)?;
        Ok(Self {
            version: SESSION_VERSION,
            local_identity,
            remote_identity,
            local_registration_id,
            remote_registration_id,
            root_key,
            sender: Some(SenderChain { ratchet, chain: ChainKey { key: chain_key, index: 0 } }),
            receivers: vec![ReceiverChain {
                ratchet: their_ratchet_key,
                chain: ChainKey { key: x3dh.chain_key, index: 0 },
            }],
            previous_counter: 0,
            skipped: VecDeque::new(),
            pending_pre_key: Some(pending),
            base_key,
        })
    }

    /// Bob: start from X3DH output with our signed prekey as the first ratchet key pair.
    pub fn new_responder(
        x3dh: X3dhKeys,
        local_identity: PublicKey,
        remote_identity: PublicKey,
        local_registration_id: u32,
        remote_registration_id: u32,
        our_ratchet_key: KeyPair,
        base_key: PublicKey,
    ) -> Self {
        Self {
            version: SESSION_VERSION,
            local_identity,
            remote_identity,
            local_registration_id,
            remote_registration_id,
            root_key: x3dh.root_key,
            sender: Some(SenderChain {
                ratchet: our_ratchet_key,
                chain: ChainKey { key: x3dh.chain_key, index: 0 },
            }),
            receivers: Vec::new(),
            previous_counter: 0,
            skipped: VecDeque::new(),
            pending_pre_key: None,
            base_key,
        }
    }

    /// Session format version.
    pub fn version(&self) -> u8 {
        self.version
    }

    /// Our current ratchet public key.
    pub fn sender_ratchet_key(&self) -> Option<&PublicKey> {
        self.sender.as_ref().map(|s| s.ratchet.public())
    }

    /// Number of skipped message keys currently stored.
    pub fn skipped_key_count(&self) -> usize {
        self.skipped.len()
    }

    /// Number of retained receiver chains.
    pub fn receiver_chain_count(&self) -> usize {
        self.receivers.len()
    }

    /// Advance the sending chain and return the keys for the next outgoing message.
    pub fn next_send_keys(&mut self) -> Result<SendKeys> {
        let previous_counter = self.previous_counter;
        let sender = self.sender.as_mut().ok_or(SignalError::InvalidState("no sending chain"))?;
        let keys = sender.chain.step()?;
        Ok(SendKeys {
            ratchet_key: *sender.ratchet.public(),
            counter: keys.counter,
            previous_counter,
            keys,
        })
    }

    /// Keys for an incoming message with header `(ratchet_key, counter)`.
    ///
    /// Performs a DH ratchet step for an unseen ratchet key, stores keys for any
    /// skipped counters, and consumes a stored key for out-of-order delivery.
    /// A counter whose key was already used (or evicted) is `DuplicateMessage`.
    /// **Mutates state before authentication**: call it on a clone.
    pub fn receive_keys<R: RngCore + CryptoRng>(
        &mut self,
        ratchet_key: &PublicKey,
        counter: u32,
        rng: &mut R,
    ) -> Result<MessageKeys> {
        let pos = match self.receivers.iter().position(|c| c.ratchet == *ratchet_key) {
            Some(p) => p,
            None => self.dh_ratchet(ratchet_key, rng)?,
        };

        let index = self.receivers[pos].chain.index;
        if counter < index {
            let found = self
                .skipped
                .iter()
                .position(|s| s.ratchet == *ratchet_key && s.keys.counter == counter);
            return match found {
                Some(i) => Ok(self.skipped.remove(i).expect("position is in range").keys),
                None => Err(SignalError::DuplicateMessage),
            };
        }
        if counter - index > MAX_SKIP {
            return Err(SignalError::TooFarAhead);
        }
        while self.receivers[pos].chain.index < counter {
            let keys = self.receivers[pos].chain.step()?;
            if self.skipped.len() >= MAX_SKIPPED_KEYS {
                self.skipped.pop_front();
            }
            self.skipped.push_back(SkippedKey { ratchet: *ratchet_key, keys });
        }
        self.receivers[pos].chain.step()
    }

    /// Receive-side DH ratchet: derive the new receiver chain, then rotate our
    /// own ratchet key pair and sending chain. Returns the receiver chain position.
    fn dh_ratchet<R: RngCore + CryptoRng>(&mut self, their_new: &PublicKey, rng: &mut R) -> Result<usize> {
        let sender = self.sender.as_ref().ok_or(SignalError::InvalidState("no sending chain"))?;
        let (root1, recv_chain) = kdf_root(&self.root_key, &sender.ratchet.agree(their_new)?)?;
        let previous_counter = sender.chain.index;

        let new_pair = KeyPair::generate(rng);
        let (root2, send_chain) = kdf_root(&root1, &new_pair.agree(their_new)?)?;

        self.receivers.push(ReceiverChain {
            ratchet: *their_new,
            chain: ChainKey { key: recv_chain, index: 0 },
        });
        if self.receivers.len() > MAX_RECEIVER_CHAINS {
            self.receivers.remove(0);
        }
        self.root_key = root2;
        self.previous_counter = previous_counter;
        self.sender = Some(SenderChain { ratchet: new_pair, chain: ChainKey { key: send_chain, index: 0 } });
        Ok(self.receivers.len() - 1)
    }

    /// Persist as JSON bytes. Contains secrets: protect at rest.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|e| SignalError::Serialization(e.to_string()))
    }

    /// Restore from [`SessionState::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let s: Self = serde_json::from_slice(bytes).map_err(|e| SignalError::Serialization(e.to_string()))?;
        if s.version != SESSION_VERSION {
            return Err(SignalError::UnsupportedVersion(s.version));
        }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::x3dh::{agree_initiator, agree_responder, make_bundle};
    use rand::rngs::OsRng;

    /// Alice (initiator) and Bob (responder) sessions from a real X3DH run.
    fn pair() -> (SessionState, SessionState) {
        let alice_id = KeyPair::generate(&mut OsRng);
        let bob_id = KeyPair::generate(&mut OsRng);
        let bob_spk = KeyPair::generate(&mut OsRng);
        let bob_opk = KeyPair::generate(&mut OsRng);
        let bundle = make_bundle(2, 1, &bob_id, 1, &bob_spk, Some((5, &bob_opk)), &mut OsRng);
        let base = KeyPair::generate(&mut OsRng);
        let ak = agree_initiator(&alice_id, &base, &bundle).unwrap();
        let bk = agree_responder(&bob_id, &bob_spk, Some(&bob_opk), alice_id.public(), base.public()).unwrap();
        let alice = SessionState::new_initiator(
            ak, *alice_id.public(), *bob_id.public(), 1, 2, *bob_spk.public(), *base.public(),
            PendingPreKey { pre_key_id: Some(5), signed_pre_key_id: 1, base_key: *base.public() },
            &mut OsRng,
        ).unwrap();
        let bob = SessionState::new_responder(
            bk, *bob_id.public(), *alice_id.public(), 2, 1, bob_spk, *base.public());
        (alice, bob)
    }

    fn send(s: &mut SessionState) -> SendKeys {
        s.next_send_keys().unwrap()
    }

    fn recv(s: &mut SessionState, k: &SendKeys) -> Result<MessageKeys> {
        s.receive_keys(&k.ratchet_key, k.counter, &mut OsRng)
    }

    #[test]
    fn in_order_both_directions_with_many_ratchet_steps() {
        let (mut a, mut b) = pair();
        for round in 0..20u32 {
            for i in 0..3 {
                let k = send(&mut a);
                assert_eq!(k.counter, i);
                assert_eq!(recv(&mut b, &k).unwrap(), k.keys, "round {round}");
            }
            for i in 0..2 {
                let k = send(&mut b);
                assert_eq!(k.counter, i);
                assert_eq!(recv(&mut a, &k).unwrap(), k.keys, "round {round}");
            }
        }
    }

    #[test]
    fn ratchet_key_rotates_on_each_direction_change_and_pn_is_reported() {
        let (mut a, mut b) = pair();
        let a1 = send(&mut a);
        let a2 = send(&mut a);
        recv(&mut b, &a1).unwrap();
        recv(&mut b, &a2).unwrap();
        let b1 = send(&mut b);
        assert_ne!(b1.ratchet_key, a1.ratchet_key);
        assert_eq!(b1.previous_counter, 0);
        recv(&mut a, &b1).unwrap();
        let a3 = send(&mut a);
        assert_ne!(a3.ratchet_key, a1.ratchet_key);
        assert_eq!(a3.previous_counter, 2);
        assert_eq!(a3.counter, 0);
    }

    #[test]
    fn message_keys_are_unique_per_message() {
        let (mut a, _) = pair();
        let k1 = send(&mut a);
        let k2 = send(&mut a);
        assert_ne!(k1.keys.cipher_key, k2.keys.cipher_key);
        assert_ne!(k1.keys.mac_key, k2.keys.mac_key);
        assert_ne!(k1.keys.cipher_key, k1.keys.mac_key);
    }

    #[test]
    fn out_of_order_within_a_chain() {
        let (mut a, mut b) = pair();
        let msgs: Vec<_> = (0..6).map(|_| send(&mut a)).collect();
        for &i in &[3usize, 1, 0, 5, 2, 4] {
            assert_eq!(recv(&mut b, &msgs[i]).unwrap(), msgs[i].keys, "message {i}");
        }
        assert_eq!(b.skipped_key_count(), 0);
    }

    #[test]
    fn late_message_from_an_older_chain_still_decrypts() {
        let (mut a, mut b) = pair();
        let a0 = send(&mut a);
        let a1 = send(&mut a);
        recv(&mut b, &a0).unwrap();
        let b0 = send(&mut b);
        recv(&mut a, &b0).unwrap();
        let a2 = send(&mut a); // new ratchet key
        assert_eq!(recv(&mut b, &a2).unwrap(), a2.keys);
        assert_eq!(recv(&mut b, &a1).unwrap(), a1.keys, "a1 arrives after the ratchet moved on");
    }

    #[test]
    fn replay_is_rejected() {
        let (mut a, mut b) = pair();
        let k = send(&mut a);
        recv(&mut b, &k).unwrap();
        assert_eq!(recv(&mut b, &k), Err(SignalError::DuplicateMessage));
        // A replay of a previously skipped-then-consumed key as well.
        let k1 = send(&mut a);
        let k2 = send(&mut a);
        recv(&mut b, &k2).unwrap();
        recv(&mut b, &k1).unwrap();
        assert_eq!(recv(&mut b, &k1), Err(SignalError::DuplicateMessage));
    }

    #[test]
    fn jump_beyond_skip_bound_is_rejected_and_boundary_is_allowed() {
        let (mut a, mut b) = pair();
        let mut last = send(&mut a);
        for _ in 0..MAX_SKIP {
            last = send(&mut a); // counter MAX_SKIP
        }
        assert_eq!(last.counter, MAX_SKIP);
        let mut b2 = b.clone();
        assert_eq!(recv(&mut b2, &last).unwrap(), last.keys);
        let too_far = send(&mut a); // counter MAX_SKIP + 1
        assert_eq!(recv(&mut b, &too_far), Err(SignalError::TooFarAhead));
    }

    #[test]
    fn skipped_key_store_is_bounded_and_evicts_oldest() {
        let (mut a, mut b) = pair();
        let first = send(&mut a); // counter 0, never delivered until later
        let mut msgs = vec![];
        for _ in 0..(2 * MAX_SKIP as usize + 3) {
            msgs.push(send(&mut a));
        }
        // Deliver far-ahead messages in hops of at most MAX_SKIP.
        for hop in [MAX_SKIP as usize, 2 * MAX_SKIP as usize] {
            recv(&mut b, &msgs[hop - 1]).unwrap();
            assert!(b.skipped_key_count() <= MAX_SKIPPED_KEYS);
        }
        assert_eq!(b.skipped_key_count(), MAX_SKIPPED_KEYS);
        assert_eq!(recv(&mut b, &first), Err(SignalError::DuplicateMessage), "oldest key evicted");
        // A recent skipped key is still there.
        let recent = &msgs[2 * MAX_SKIP as usize - 3];
        assert_eq!(recv(&mut b, recent).unwrap(), recent.keys);
    }

    #[test]
    fn old_receiver_chains_are_evicted_past_the_limit() {
        let (mut a, mut b) = pair();
        let a0 = send(&mut a);
        let a1 = send(&mut a);
        recv(&mut b, &a0).unwrap();
        for _ in 0..(MAX_RECEIVER_CHAINS + 1) {
            let bk = send(&mut b);
            recv(&mut a, &bk).unwrap();
            let ak = send(&mut a);
            recv(&mut b, &ak).unwrap();
        }
        assert_eq!(b.receiver_chain_count(), MAX_RECEIVER_CHAINS);
        // a0's chain is gone: a1 can no longer be decrypted to its real keys.
        assert_ne!(recv(&mut b, &a1).ok(), Some(a1.keys.clone()));
    }

    #[test]
    fn responder_can_send_first_using_the_x3dh_chain() {
        let (mut a, mut b) = pair();
        let k = send(&mut b);
        assert_eq!(recv(&mut a, &k).unwrap(), k.keys);
    }

    #[test]
    fn cbc_round_trip_and_wrong_key() {
        let (mut a, mut b) = pair();
        let k = send(&mut a);
        let ct = k.keys.encrypt(b"hello ratchet").unwrap();
        assert_ne!(&ct[..], b"hello ratchet");
        assert_eq!(ct.len() % 16, 0);
        let kb = recv(&mut b, &k).unwrap();
        assert_eq!(kb.decrypt(&ct).unwrap(), b"hello ratchet");
        let other = send(&mut a);
        assert!(!matches!(other.keys.decrypt(&ct), Ok(p) if p == b"hello ratchet"));
    }

    #[test]
    fn serialisation_round_trip_mid_conversation() {
        let (mut a, mut b) = pair();
        let a0 = send(&mut a);
        let a1 = send(&mut a);
        recv(&mut b, &a1).unwrap(); // leaves one skipped key
        let b0 = send(&mut b);
        let mut a2 = SessionState::from_bytes(&a.to_bytes().unwrap()).unwrap();
        let mut b2 = SessionState::from_bytes(&b.to_bytes().unwrap()).unwrap();
        assert_eq!(b2.skipped_key_count(), 1);
        assert_eq!(recv(&mut b2, &a0).unwrap(), a0.keys);
        assert_eq!(recv(&mut a2, &b0).unwrap(), b0.keys);
        let json = String::from_utf8(a.to_bytes().unwrap()).unwrap();
        assert!(json.contains("root_key"), "state is plain JSON");
    }

    #[test]
    fn from_bytes_rejects_garbage_and_wrong_version() {
        assert!(SessionState::from_bytes(b"not json").is_err());
        let (a, _) = pair();
        let text = String::from_utf8(a.to_bytes().unwrap()).unwrap().replacen("\"version\":3", "\"version\":2", 1);
        assert_eq!(SessionState::from_bytes(text.as_bytes()).unwrap_err(), SignalError::UnsupportedVersion(2));
    }
}
