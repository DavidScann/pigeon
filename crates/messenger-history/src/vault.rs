//! Whom to believe when talking to the vault, and what it hands over at the end.

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes128Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use messenger_protocol::e2ee_message::wire::{Limits, Reader};
use ring::signature::{ED25519, RSA_PKCS1_2048_8192_SHA256, UnparsedPublicKey};
use zeroize::Zeroizing;

use crate::Error;
use crate::pin::PinKeys;

/// The four RSA-3072 keys that vouch for the vault's own keys, as PKCS#1. They are public,
/// and the same four are in Messenger's own vault library.
const ROOTS: [&str; 4] = [
    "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",
];

/// Whether one of Messenger's roots signed this vault key.
pub fn vouched_for(key: &[u8], signature: &[u8]) -> bool {
    ROOTS.iter().any(|root| {
        STANDARD.decode(root).is_ok_and(|root| {
            UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, root).verify(key, signature).is_ok()
        })
    })
}

/// Whether the vault signed its answer with a key already [`vouched_for`].
pub fn answer_is_signed(key: &[u8], answer: &[u8], signature: &[u8]) -> bool {
    let mut signed = vec![2];
    signed.extend_from_slice(answer);
    UnparsedPublicKey::new(&ED25519, key).verify(&signed, signature).is_ok()
}

/// Two protobuf fields: sealed bytes and their nonce.
fn sealed_pair(bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>), Error> {
    let bad = |_| Error::Malformed;
    let mut reader = Reader::new(bytes, Limits::default()).map_err(bad)?;
    let (mut sealed, mut nonce) = (None, None);
    while let Some(field) = reader.next_field().map_err(bad)? {
        match field.number {
            1 => sealed = Some(field.bytes().map_err(bad)?.to_vec()),
            2 => nonce = Some(field.bytes().map_err(bad)?.to_vec()),
            _ => {}
        }
    }
    sealed.zip(nonce).filter(|(_, nonce)| nonce.len() == 12).ok_or(Error::Malformed)
}

fn open(key: &[u8; 64], bytes: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    let (sealed, nonce) = sealed_pair(bytes)?;
    Aes128Gcm::new_from_slice(&key[..16])
        .map_err(|_| Error::Malformed)?
        .decrypt(Nonce::from_slice(&nonce), sealed.as_slice())
        .map(Zeroizing::new)
        .map_err(|_| Error::Decrypt)
}

/// The recovery code inside the vault's last answer: sealed for this login, and inside that
/// for the PIN.
pub fn recovery_code(payload: &[u8], keys: &PinKeys) -> Result<Zeroizing<Vec<u8>>, Error> {
    open(&keys.export, &open(&keys.session, payload)?)
}
