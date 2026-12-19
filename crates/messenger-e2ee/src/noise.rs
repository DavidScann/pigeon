//! `Noise_XX_25519_AESGCM_SHA256` primitives: the symmetric state, the
//! X25519 key pair and the post-handshake transport cipher.
//!
//! This is the textbook symmetric state of the Noise framework with these
//! facts from the WhatsApp-style stack:
//!
//! - The protocol name is 28 bytes, so it is zero-padded to 32 bytes and used
//!   directly as the initial hash and chaining key.
//! - The prologue is the 4-byte connection header.
//! - The AES-GCM nonce is 8 zero bytes followed by a 4-byte big-endian
//!   counter. That equals the 4-zero-byte + 8-byte big-endian layout of the
//!   Noise specification for every counter below 2^32, so the public
//!   `cacophony` vectors apply. Counters never wrap here: a cipher refuses
//!   to run past `u32::MAX` messages.
//! - After the handshake the two transport keys come from HKDF over an empty
//!   input: the first 32 bytes are the initiator's write key, the second 32
//!   its read key.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use curve25519_dalek::montgomery::MontgomeryPoint;
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use std::fmt;
use zeroize::Zeroizing;

/// Protocol name zero-padded to 32 bytes.
pub const PROTOCOL_NAME: [u8; 32] = *b"Noise_XX_25519_AESGCM_SHA256\0\0\0\0";
pub const TAG_LEN: usize = 16;
pub const KEY_LEN: usize = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoiseError {
    /// The peer's public key is a low-order point and yields an all-zero
    /// shared secret.
    WeakPublicKey,
    /// An AEAD tag did not verify, or the ciphertext is shorter than a tag.
    Decrypt,
    /// 2^32 messages were already sent or received with this key.
    CounterExhausted,
}

impl fmt::Display for NoiseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::WeakPublicKey => "peer public key produced an all-zero shared secret",
            Self::Decrypt => "AEAD decryption failed",
            Self::CounterExhausted => "noise nonce counter is exhausted",
        })
    }
}

impl std::error::Error for NoiseError {}

/// An X25519 key pair. The secret is wiped on drop and hidden from `Debug`.
#[derive(Clone)]
pub struct KeyPair {
    secret: Zeroizing<[u8; KEY_LEN]>,
    public: [u8; KEY_LEN],
}

impl KeyPair {
    /// Builds a pair from a 32-byte secret. Clamping happens inside the scalar
    /// multiplication, so any 32 bytes are acceptable.
    pub fn from_secret(secret: [u8; KEY_LEN]) -> Self {
        let public = MontgomeryPoint::mul_base_clamped(secret).to_bytes();
        Self {
            secret: Zeroizing::new(secret),
            public,
        }
    }

    pub fn generate<R: rand::RngCore + rand::CryptoRng>(rng: &mut R) -> Self {
        let mut secret = [0u8; KEY_LEN];
        rng.fill_bytes(&mut secret);
        let pair = Self::from_secret(secret);
        zeroize::Zeroize::zeroize(&mut secret);
        pair
    }

    pub fn public(&self) -> &[u8; KEY_LEN] {
        &self.public
    }

    /// X25519 with the peer's public key. Rejects an all-zero result.
    pub fn diffie_hellman(
        &self,
        peer: &[u8; KEY_LEN],
    ) -> Result<Zeroizing<[u8; KEY_LEN]>, NoiseError> {
        let shared = MontgomeryPoint(*peer).mul_clamped(*self.secret).to_bytes();
        if shared.iter().fold(0u8, |acc, byte| acc | byte) == 0 {
            return Err(NoiseError::WeakPublicKey);
        }
        Ok(Zeroizing::new(shared))
    }
}

impl fmt::Debug for KeyPair {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KeyPair")
            .field("public", &self.public)
            .field("secret", &"<redacted>")
            .finish()
    }
}

fn nonce(counter: u32) -> Nonce<<Aes256Gcm as aes_gcm::AeadCore>::NonceSize> {
    let mut iv = [0u8; 12];
    iv[8..].copy_from_slice(&counter.to_be_bytes());
    iv.into()
}

/// One AES-256-GCM key with its message counter.
struct CipherState {
    cipher: Aes256Gcm,
    counter: u32,
    exhausted: bool,
}

impl CipherState {
    fn new(key: &[u8; KEY_LEN]) -> Self {
        Self {
            cipher: Aes256Gcm::new_from_slice(key).expect("key is 32 bytes"),
            counter: 0,
            exhausted: false,
        }
    }

    fn advance(&mut self) -> Result<u32, NoiseError> {
        if self.exhausted {
            return Err(NoiseError::CounterExhausted);
        }
        let current = self.counter;
        match current.checked_add(1) {
            Some(next) => self.counter = next,
            None => self.exhausted = true,
        }
        Ok(current)
    }

    fn encrypt(&mut self, aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, NoiseError> {
        let counter = self.advance()?;
        self.cipher
            .encrypt(
                &nonce(counter),
                Payload {
                    msg: plaintext,
                    aad,
                },
            )
            .map_err(|_| NoiseError::Decrypt)
    }

    fn decrypt(&mut self, aad: &[u8], ciphertext: &[u8]) -> Result<Vec<u8>, NoiseError> {
        if ciphertext.len() < TAG_LEN {
            return Err(NoiseError::Decrypt);
        }
        if self.exhausted {
            return Err(NoiseError::CounterExhausted);
        }
        let plaintext = self
            .cipher
            .decrypt(
                &nonce(self.counter),
                Payload {
                    msg: ciphertext,
                    aad,
                },
            )
            .map_err(|_| NoiseError::Decrypt)?;
        // Only a successful decryption consumes a counter value.
        self.advance()?;
        Ok(plaintext)
    }
}

fn hkdf_pair(
    chaining_key: &[u8; KEY_LEN],
    input: &[u8],
) -> (Zeroizing<[u8; KEY_LEN]>, Zeroizing<[u8; KEY_LEN]>) {
    let hkdf = Hkdf::<Sha256>::new(Some(chaining_key), input);
    let mut out = Zeroizing::new([0u8; 2 * KEY_LEN]);
    hkdf.expand(&[], &mut *out)
        .expect("64 bytes is within the HKDF limit");
    let mut first = Zeroizing::new([0u8; KEY_LEN]);
    let mut second = Zeroizing::new([0u8; KEY_LEN]);
    first.copy_from_slice(&out[..KEY_LEN]);
    second.copy_from_slice(&out[KEY_LEN..]);
    (first, second)
}

/// The Noise symmetric state: running hash, chaining key and the handshake
/// cipher, which exists only once a key has been mixed in.
pub struct SymmetricState {
    hash: [u8; 32],
    chaining_key: Zeroizing<[u8; KEY_LEN]>,
    cipher: Option<CipherState>,
}

impl SymmetricState {
    /// Starts the XX handshake with `prologue` mixed into the hash.
    pub fn new(prologue: &[u8]) -> Self {
        let mut state = Self {
            hash: PROTOCOL_NAME,
            chaining_key: Zeroizing::new(PROTOCOL_NAME),
            cipher: None,
        };
        state.mix_hash(prologue);
        state
    }

    pub fn handshake_hash(&self) -> &[u8; 32] {
        &self.hash
    }

    pub fn mix_hash(&mut self, data: &[u8]) {
        let mut hasher = Sha256::new();
        hasher.update(self.hash);
        hasher.update(data);
        self.hash = hasher.finalize().into();
    }

    /// Folds a DH result or other key material into the chaining key and
    /// installs a fresh cipher with its counter at 0.
    pub fn mix_key(&mut self, input: &[u8]) {
        let (chaining_key, key) = hkdf_pair(&self.chaining_key, input);
        self.chaining_key = chaining_key;
        self.cipher = Some(CipherState::new(&key));
    }

    /// Encrypts with the running hash as associated data, then mixes the
    /// ciphertext into the hash. Before any key exists the data passes
    /// through unchanged, as the Noise specification says.
    pub fn encrypt_and_hash(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, NoiseError> {
        let ciphertext = match &mut self.cipher {
            Some(cipher) => cipher.encrypt(&self.hash, plaintext)?,
            None => plaintext.to_vec(),
        };
        self.mix_hash(&ciphertext);
        Ok(ciphertext)
    }

    pub fn decrypt_and_hash(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, NoiseError> {
        let plaintext = match &mut self.cipher {
            Some(cipher) => cipher.decrypt(&self.hash, ciphertext)?,
            None => ciphertext.to_vec(),
        };
        self.mix_hash(ciphertext);
        Ok(plaintext)
    }

    /// Ends the handshake. The initiator writes with the first key and reads
    /// with the second; the responder does the opposite.
    pub fn split(self, initiator: bool) -> TransportCipher {
        let (first, second) = hkdf_pair(&self.chaining_key, &[]);
        let (write, read) = if initiator {
            (first, second)
        } else {
            (second, first)
        };
        TransportCipher {
            write: CipherState::new(&write),
            read: CipherState::new(&read),
        }
    }
}

impl fmt::Debug for SymmetricState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SymmetricState").finish_non_exhaustive()
    }
}

/// Post-handshake cipher pair. Frames carry no associated data.
pub struct TransportCipher {
    write: CipherState,
    read: CipherState,
}

impl TransportCipher {
    pub fn encrypt(&mut self, plaintext: &[u8]) -> Result<Vec<u8>, NoiseError> {
        self.write.encrypt(&[], plaintext)
    }

    pub fn decrypt(&mut self, ciphertext: &[u8]) -> Result<Vec<u8>, NoiseError> {
        self.read.decrypt(&[], ciphertext)
    }

    #[cfg(test)]
    fn set_counters(&mut self, write: u32, read: u32) {
        self.write.counter = write;
        self.read.counter = read;
    }
}

impl fmt::Debug for TransportCipher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TransportCipher").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    }

    fn key32(s: &str) -> [u8; 32] {
        hex(s).try_into().unwrap()
    }

    /// First vector for `Noise_XX_25519_AESGCM_SHA256` from the public
    /// `cacophony` test suite (also shipped with `snow`), exercising the
    /// symmetric state through all three handshake messages and the first
    /// transport messages in both directions.
    #[test]
    fn matches_the_public_cacophony_xx_vector() {
        let prologue = hex("4a6f686e2047616c74");
        let init_s = KeyPair::from_secret(key32(
            "e61ef9919cde45dd5f82166404bd08e38bceb5dfdfded0a34c8df7ed542214d1",
        ));
        let init_e = KeyPair::from_secret(key32(
            "893e28b9dc6ca8d611ab664754b8ceb7bac5117349a4439a6b0569da977c464a",
        ));
        let resp_s = KeyPair::from_secret(key32(
            "4a3acbfdb163dec651dfa3194dece676d437029c62a408b4c5ea9114246e4893",
        ));
        let resp_e = KeyPair::from_secret(key32(
            "bbdb4cdbd309f1a1f2e1456967fe288cadd6f712d65dc7b7793d5e63da6b375b",
        ));

        // -> e
        let mut init = SymmetricState::new(&prologue);
        let mut resp = SymmetricState::new(&prologue);
        init.mix_hash(init_e.public());
        let msg1_payload = hex("4c756477696720766f6e204d69736573");
        let mut msg1 = init_e.public().to_vec();
        msg1.extend(init.encrypt_and_hash(&msg1_payload).unwrap());
        assert_eq!(
            msg1,
            hex(
                "ca35def5ae56cec33dc2036731ab14896bc4c75dbb07a61f879f8e3afa4c79444c756477696720766f6e204d69736573"
            )
        );
        resp.mix_hash(&msg1[..32]);
        assert_eq!(resp.decrypt_and_hash(&msg1[32..]).unwrap(), msg1_payload);

        // <- e, ee, s, es
        resp.mix_hash(resp_e.public());
        resp.mix_key(&*resp_e.diffie_hellman(init_e.public()).unwrap());
        let mut msg2 = resp_e.public().to_vec();
        msg2.extend(resp.encrypt_and_hash(resp_s.public()).unwrap());
        resp.mix_key(&*resp_s.diffie_hellman(init_e.public()).unwrap());
        msg2.extend(
            resp.encrypt_and_hash(&hex("4d757272617920526f746862617264"))
                .unwrap(),
        );
        assert_eq!(
            msg2,
            hex(
                "95ebc60d2b1fa672c1f46a8aa265ef51bfe38e7ccb39ec5be34069f144808843757117acceb05bd7a45733bc22015c97a9d0cbaf41b80446d5988ff5127235d76b79eade70f473d6a4ef521fdcbeda5340d01e028ba793fc059f2724a83af05f12dda0448a7621a926b379a92477fd"
            )
        );

        init.mix_hash(&msg2[..32]);
        init.mix_key(&*init_e.diffie_hellman(resp_e.public()).unwrap());
        let server_static: [u8; 32] = init
            .decrypt_and_hash(&msg2[32..80])
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(&server_static, resp_s.public());
        init.mix_key(&*init_e.diffie_hellman(&server_static).unwrap());
        assert_eq!(
            init.decrypt_and_hash(&msg2[80..]).unwrap(),
            hex("4d757272617920526f746862617264")
        );

        // -> s, se
        let mut msg3 = init.encrypt_and_hash(init_s.public()).unwrap();
        init.mix_key(&*init_s.diffie_hellman(resp_e.public()).unwrap());
        msg3.extend(
            init.encrypt_and_hash(&hex("462e20412e20486179656b"))
                .unwrap(),
        );
        assert_eq!(
            msg3,
            hex(
                "c90f1cf77eba4e50edb038991565e36c9758943a989229b6051244dc4fbecb6946744b401af2ee1a5881b65fbb87fd07cb6a328ececc9ce6ce84c399dc332d4fd521fa4bb7f467ce909395"
            )
        );

        let client_static: [u8; 32] = resp
            .decrypt_and_hash(&msg3[..48])
            .unwrap()
            .try_into()
            .unwrap();
        assert_eq!(&client_static, init_s.public());
        resp.mix_key(&*resp_e.diffie_hellman(&client_static).unwrap());
        assert_eq!(
            resp.decrypt_and_hash(&msg3[48..]).unwrap(),
            hex("462e20412e20486179656b")
        );

        let expected_hash =
            key32("1b7aefb1125762aa21a252890d00af54519638b76437444538f9a52f21e2e0dc");
        assert_eq!(init.handshake_hash(), &expected_hash);
        assert_eq!(resp.handshake_hash(), &expected_hash);

        // Transport: the vector's remaining messages, no associated data.
        let mut init_t = init.split(true);
        let mut resp_t = resp.split(false);
        // Vector messages 4, 5 and 6 alternate responder, initiator, responder.
        let m4 = hex("4361726c204d656e676572");
        let ct4 = resp_t.encrypt(&m4).unwrap();
        assert_eq!(
            ct4,
            hex("bc3fa77f6aca3e8466d7dc6bea10013e88a6a29add5132b461806c")
        );
        assert_eq!(init_t.decrypt(&ct4).unwrap(), m4);
        let m5 = hex("4a65616e2d426170746973746520536179");
        let ct5 = init_t.encrypt(&m5).unwrap();
        assert_eq!(
            ct5,
            hex("250b01074cdfe0df2ecf8ccbf1737b15a2ddb5b52fd9a396604e9c793cee3b3bb9")
        );
        assert_eq!(resp_t.decrypt(&ct5).unwrap(), m5);
        let m6 = hex("457567656e2042f6686d20766f6e2042617765726b");
        let ct6 = resp_t.encrypt(&m6).unwrap();
        assert_eq!(
            ct6,
            hex("449d4d433b3cdc3d02bf6fc881774b9df54366ebcffb9689bb13f14709822cd7ef42bcdb4d")
        );
        assert_eq!(init_t.decrypt(&ct6).unwrap(), m6);
    }

    #[test]
    fn transport_directions_pair_up_and_counters_advance() {
        let mut a = SymmetricState::new(b"hdr");
        let mut b = SymmetricState::new(b"hdr");
        a.mix_key(b"shared");
        b.mix_key(b"shared");
        let (mut a, mut b) = (a.split(true), b.split(false));
        for round in 0..5u8 {
            let ct = a.encrypt(&[round; 10]).unwrap();
            assert_eq!(b.decrypt(&ct).unwrap(), [round; 10]);
            let ct = b.encrypt(&[round; 3]).unwrap();
            assert_eq!(a.decrypt(&ct).unwrap(), [round; 3]);
        }
        // Replay and tampering both fail, and a failure does not burn a counter.
        let ct = a.encrypt(b"next").unwrap();
        let mut bad = ct.clone();
        bad[0] ^= 1;
        assert_eq!(b.decrypt(&bad), Err(NoiseError::Decrypt));
        assert_eq!(b.decrypt(&ct).unwrap(), b"next");
        assert_eq!(b.decrypt(&ct), Err(NoiseError::Decrypt));
        assert_eq!(b.decrypt(&[0; 15]), Err(NoiseError::Decrypt));
    }

    #[test]
    fn counter_stops_at_u32_max() {
        let mut a = SymmetricState::new(b"x");
        a.mix_key(b"k");
        let mut t = a.split(true);
        t.set_counters(u32::MAX, 0);
        assert!(t.encrypt(b"last").is_ok());
        assert_eq!(
            t.encrypt(b"one too many"),
            Err(NoiseError::CounterExhausted)
        );
    }

    #[test]
    fn low_order_public_keys_are_rejected() {
        let pair = KeyPair::from_secret([7; 32]);
        assert_eq!(
            pair.diffie_hellman(&[0; 32]).unwrap_err(),
            NoiseError::WeakPublicKey
        );
        let mut one = [0u8; 32];
        one[0] = 1;
        assert_eq!(
            pair.diffie_hellman(&one).unwrap_err(),
            NoiseError::WeakPublicKey
        );
    }

    #[test]
    fn x25519_matches_rfc7748() {
        let alice = KeyPair::from_secret(key32(
            "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a",
        ));
        let bob = KeyPair::from_secret(key32(
            "5dab087e624a8a4b79e17f8b83800ee66f3bb1292618b6fd1c2f8b27ff88e0eb",
        ));
        assert_eq!(
            alice.public(),
            &key32("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
        );
        let shared = key32("4a5d9d5ba4ce2de1728e3bf480350f25e07e21c947d19e3376f09b3c1e161742");
        assert_eq!(*alice.diffie_hellman(bob.public()).unwrap(), shared);
        assert_eq!(*bob.diffie_hellman(alice.public()).unwrap(), shared);
    }

    #[test]
    fn debug_hides_secrets() {
        let text = format!("{:?}", KeyPair::from_secret([9; 32]));
        assert!(text.contains("redacted"));
    }
}
