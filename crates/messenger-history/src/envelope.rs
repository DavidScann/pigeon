//! The two sealed forms: "AES-GCM-Extended" for everything stored, and the public-key
//! envelope that carries a new epoch's entropy.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use messenger_signal::kdf::hkdf_sha256;
use messenger_signal::{PrivateKey, PublicKey};
use zeroize::Zeroizing;

use crate::Error;

/// Bytes in front of the ciphertext: 16 for the subkey and 12 for GCM.
const NONCE_LEN: usize = 28;
const TAG_LEN: usize = 16;
/// Largest stored envelope accepted (implementation choice).
pub(crate) const MAX_ENVELOPE: usize = 2 << 20;
/// Version byte, ephemeral key, 32 bytes of entropy and the tag.
const ENTROPY_ENVELOPE_LEN: usize = 1 + 32 + 32 + TAG_LEN;

/// HChaCha20 (draft-irtf-cfrg-xchacha, section 2.2). Written here because no locked crate
/// builds with it exposed.
pub(crate) fn hchacha20(key: &[u8; 32], input: &[u8; 16]) -> Zeroizing<[u8; 32]> {
    fn quarter(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
        s[a] = s[a].wrapping_add(s[b]);
        s[d] = (s[d] ^ s[a]).rotate_left(16);
        s[c] = s[c].wrapping_add(s[d]);
        s[b] = (s[b] ^ s[c]).rotate_left(12);
        s[a] = s[a].wrapping_add(s[b]);
        s[d] = (s[d] ^ s[a]).rotate_left(8);
        s[c] = s[c].wrapping_add(s[d]);
        s[b] = (s[b] ^ s[c]).rotate_left(7);
    }
    let mut state = Zeroizing::new([0u32; 16]);
    state[..4].copy_from_slice(&[0x6170_7865, 0x3320_646e, 0x7962_2d32, 0x6b20_6574]);
    for (word, bytes) in state[4..].iter_mut().zip(key.chunks_exact(4).chain(input.chunks_exact(4))) {
        *word = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    }
    for _ in 0..10 {
        quarter(&mut state, 0, 4, 8, 12);
        quarter(&mut state, 1, 5, 9, 13);
        quarter(&mut state, 2, 6, 10, 14);
        quarter(&mut state, 3, 7, 11, 15);
        quarter(&mut state, 0, 5, 10, 15);
        quarter(&mut state, 1, 6, 11, 12);
        quarter(&mut state, 2, 7, 8, 13);
        quarter(&mut state, 3, 4, 9, 14);
    }
    let mut out = Zeroizing::new([0u8; 32]);
    for (bytes, word) in out.chunks_exact_mut(4).zip(state[..4].iter().chain(&state[12..])) {
        bytes.copy_from_slice(&word.to_le_bytes());
    }
    out
}

fn gcm_open(key: &[u8; 32], nonce: &[u8], aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    Aes256Gcm::new(key.into())
        .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad })
        .map(Zeroizing::new)
        .map_err(|_| Error::Decrypt)
}

/// Open `nonce(28) ‖ ciphertext ‖ tag` and strip the padding: the plaintext is a big-endian
/// `u32` length, that many bytes, then filler.
pub(crate) fn open(key: &[u8; 32], aad: &[u8], envelope: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    if envelope.len() < NONCE_LEN + TAG_LEN || envelope.len() > MAX_ENVELOPE {
        return Err(Error::Malformed);
    }
    let (nonce, sealed) = envelope.split_first_chunk::<NONCE_LEN>().ok_or(Error::Malformed)?;
    let (head, subnonce) = nonce.split_first_chunk::<16>().ok_or(Error::Malformed)?;
    let subkey = hchacha20(key, head);
    let padded = gcm_open(&subkey, subnonce, aad, sealed)?;
    let (length, rest) = padded.split_first_chunk::<4>().ok_or(Error::Malformed)?;
    let length = usize::try_from(u32::from_be_bytes(*length)).map_err(|_| Error::Malformed)?;
    let data = rest.get(..length).ok_or(Error::Malformed)?;
    Ok(Zeroizing::new(data.to_vec()))
}

/// Open the entropy of a new epoch: `0x01 ‖ ephemeral(32) ‖ AES-256-GCM`, keyed by both
/// agreements with our storage key and by the pre-shared key.
///
/// The paper authenticates the caller's `aad` with GCM; the public client authenticates the
/// whole HKDF info string. Either is accepted: whichever one authenticates.
pub(crate) fn open_entropy(
    storage: &PrivateKey,
    sender_auth: &[u8; 32],
    psk: &[u8; 32],
    aad: &[u8],
    envelope: &[u8],
) -> Result<Zeroizing<[u8; 32]>, Error> {
    if envelope.len() != ENTROPY_ENVELOPE_LEN {
        return Err(Error::Malformed);
    }
    let (version, rest) = envelope.split_first().ok_or(Error::Malformed)?;
    if *version != 1 {
        return Err(Error::Unsupported);
    }
    let (ephemeral, sealed) = rest.split_first_chunk::<32>().ok_or(Error::Malformed)?;

    let mut secrets = Zeroizing::new([0u8; 64]);
    for (half, public) in secrets.chunks_exact_mut(32).zip([sender_auth, ephemeral]) {
        let shared = storage.agree(&PublicKey::from_raw(*public)).map_err(|_| Error::Decrypt)?;
        half.copy_from_slice(shared.expose());
    }
    let mut info = vec![1];
    info.extend_from_slice(sender_auth);
    info.extend_from_slice(storage.public_key().raw());
    info.extend_from_slice(ephemeral);
    info.extend_from_slice(aad);

    let mut key = Zeroizing::new([0u8; 32]);
    hkdf_sha256(Some(psk), &*secrets, &info, &mut *key).map_err(|_| Error::Malformed)?;
    let nonce = [0u8; 12];
    let plain = gcm_open(&key, &nonce, aad, sealed).or_else(|_| gcm_open(&key, &nonce, &info, sealed))?;
    let mut entropy = Zeroizing::new([0u8; 32]);
    if plain.len() != entropy.len() {
        return Err(Error::Malformed);
    }
    entropy.copy_from_slice(&plain);
    Ok(entropy)
}
