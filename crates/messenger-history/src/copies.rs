//! Copies of a message that its sender's device wrote straight into the owner's mailbox
//! (version 1.1 of the storage protocol, "Minos" in Messenger's code).
//!
//! Each message is sealed with a message encryption key; that key is sealed to the mailbox
//! with a hybrid of X25519 and ML-KEM-768. Facts are from Meta's 1.1 paper and from
//! reading the public client [mautrix/meta](https://github.com/mautrix/meta) (AGPL-3.0) at
//! `c63fafc7`; the test copies were sealed by running that client. None of its text is copied,
//! but this file was written with that source at hand and takes the same steps in the same order.

use core::fmt::Write;

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::aes::Aes256;
use aes_gcm::aes::cipher::BlockEncrypt;
use aes_gcm::{Aes128Gcm, Aes256Gcm, Nonce};
use hkdf::Hkdf;
use messenger_signal::kdf::{hkdf_sha256, hmac_sha256};
use messenger_signal::{PrivateKey, PublicKey};
use ml_kem::ml_kem_768::DecapsulationKey;
use ml_kem::{Decapsulate, KeyExport};
use sha2::Sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::epoch::Epochs;
use crate::message::{Opened, Thread, parse_backup};
use crate::{Error, check_id};

/// SHA-256 of `minos encrypted backup protocol\n`.
pub(crate) const KDF_SALT: [u8; 32] = [
    0x62, 0xb9, 0x88, 0x19, 0xba, 0xde, 0x10, 0x74, 0xe9, 0x0f, 0x97, 0x2d, 0x80, 0x88, 0x21, 0x0b,
    0xcb, 0xf8, 0x62, 0x29, 0xb0, 0xd1, 0x19, 0x0f, 0xb0, 0x96, 0x6a, 0x43, 0xb1, 0x43, 0x91, 0xf3,
];
const KEM_CIPHERTEXT: usize = 1088;
const SEALED_KEY_HEAD: usize = 1 + 32 + KEM_CIPHERTEXT;
const MAX_COPY: usize = 2 << 20;

/// Who sealed the message key to this mailbox.
pub enum KeyMaker<'a> {
    /// A device of the storage protocol.
    Storage { auth_public: &'a [u8], epoch_head: &'a [u8] },
    /// The sender's chat device, which signs its one-time key.
    Chat { ephemeral_public: &'a [u8], signature: &'a [u8] },
}

/// A message key as the mailbox stores it.
pub struct SealedKey<'a> {
    pub id: &'a [u8],
    pub roster_hash: &'a [u8],
    pub sealed: &'a [u8],
    /// `mek_encryption_version`.
    pub version: u64,
    pub epoch_id: &'a str,
    pub sequence: u64,
    pub epoch_head: &'a [u8],
    pub maker: KeyMaker<'a>,
}

/// One sender-written copy.
pub struct Copy<'a> {
    /// The person the server says wrote it.
    pub sender_id: &'a str,
    /// The message's own ID, or a supplement's.
    pub message_id: &'a str,
    pub key_id: &'a [u8],
    pub sealed: &'a [u8],
    pub timestamp_ms: u64,
    /// The sender's identity key, `0x04` in front.
    pub signing_public: &'a [u8],
    pub signature: &'a [u8],
    /// `message_encryption_version`.
    pub version: u64,
    /// `message_metadata_version`.
    pub metadata_version: u64,
}

/// An opened message key. Wiped on drop.
pub struct MessageKey(Zeroizing<Vec<u8>>);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn extract(suite: &[u8], salt: &[u8], label: &str, input: &[u8]) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(hmac_sha256(salt, &[b"HPKE-v1", suite, label.as_bytes(), input]))
}

fn expand<const N: usize>(suite: &[u8], key: &[u8; 32], label: &str, info: &[u8]) -> Result<Zeroizing<[u8; N]>, Error> {
    let mut context = (N as u16).to_be_bytes().to_vec();
    for part in [&b"HPKE-v1"[..], suite, label.as_bytes(), info] {
        context.extend_from_slice(part);
    }
    let mut out = Zeroizing::new([0u8; N]);
    Hkdf::<Sha256>::from_prk(key)
        .map_err(|_| Error::Malformed)?
        .expand(&context, &mut *out)
        .map_err(|_| Error::Malformed)?;
    Ok(out)
}

fn derive<const N: usize>(salt: Option<&[u8]>, key: &[u8], info: &str) -> Result<Zeroizing<[u8; N]>, Error> {
    let mut out = Zeroizing::new([0u8; N]);
    hkdf_sha256(salt, key, info.as_bytes(), &mut *out).map_err(|_| Error::Malformed)?;
    Ok(out)
}

const KEM: &[u8] = b"KEM\x00\x20";
const HPKE: &[u8] = b"HPKE\x00\x02\x00\x01\x00\x02";

/// The mailbox's two private keys in one epoch.
fn mailbox_keys(root: &[u8; 32], sequence: u64) -> Result<(PrivateKey, DecapsulationKey), Error> {
    let info = format!("minos.kdf.export_root_key.encryption_keypair:epoch_number={sequence}");
    let seed = derive::<32>(Some(&KDF_SALT), root, &info)?;
    let private = expand::<32>(KEM, &extract(KEM, &[], "dkp_prk", &*seed), "sk", &[])?;
    let mut kem_seed = Zeroizing::new([0u8; 64]);
    kem_seed[..32].copy_from_slice(&*derive::<32>(None, &*seed, "mlkem768.derive_keypair.d")?);
    kem_seed[32..].copy_from_slice(&*derive::<32>(None, &*seed, "mlkem768.derive_keypair.z")?);
    Ok((PrivateKey::from_raw(*private), DecapsulationKey::from_seed((*kem_seed).into())))
}

fn public(bytes: &[u8]) -> Result<PublicKey, Error> {
    <[u8; 32]>::try_from(bytes).map(PublicKey::from_raw).map_err(|_| Error::Malformed)
}

fn open_key(
    (private, kem): (PrivateKey, DecapsulationKey),
    auth: &[u8],
    sealed: &[u8],
    aad: &str,
) -> Result<Zeroizing<Vec<u8>>, Error> {
    let auth = match auth {
        [3, key @ ..] => public(key)?,
        _ => return Err(Error::Malformed),
    };
    if sealed.len() < SEALED_KEY_HEAD + 16 || sealed.len() > SEALED_KEY_HEAD + 128 || sealed[0] != 3 {
        return Err(Error::Malformed);
    }
    let (ephemeral, kem_sealed) = (public(&sealed[1..33])?, &sealed[33..SEALED_KEY_HEAD]);
    let mut agreed = Zeroizing::new([0u8; 64]);
    agreed[..32].copy_from_slice(private.agree(&ephemeral).map_err(|_| Error::Decrypt)?.expose());
    agreed[32..].copy_from_slice(private.agree(&auth).map_err(|_| Error::Decrypt)?.expose());
    let context = [&ephemeral.raw()[..], private.public_key().raw(), auth.raw()].concat();
    let classic = expand::<32>(KEM, &extract(KEM, &[], "eae_prk", &*agreed), "shared_secret", &context)?;
    let quantum = kem.decapsulate_slice(kem_sealed).map_err(|_| Error::Malformed)?;
    let combined = Zeroizing::new(
        [&classic[..], quantum.as_slice(), ephemeral.raw(), kem_sealed, kem.encapsulation_key().to_bytes().as_slice()].concat(),
    );
    let shared = derive::<32>(None, &combined, "hawk_final")?;
    let mut schedule = vec![2];
    schedule.extend_from_slice(&*extract(HPKE, &[], "psk_id_hash", &[]));
    schedule.extend_from_slice(&*extract(HPKE, &[], "info_hash", &[]));
    let secret = extract(HPKE, &*shared, "secret", &[]);
    let key = expand::<32>(HPKE, &secret, "key", &schedule)?;
    let nonce = expand::<12>(HPKE, &secret, "base_nonce", &schedule)?;
    let payload = Payload { msg: &sealed[SEALED_KEY_HEAD..], aad: aad.as_bytes() };
    Aes256Gcm::new((&*key).into())
        .decrypt(Nonce::from_slice(&*nonce), payload)
        .map(Zeroizing::new)
        .map_err(|_| Error::Decrypt)
}

/// XEdDSA with both sides `0x04`-prefixed.
fn verify(signer: &[u8], signature: &[u8], message: &[u8]) -> Result<(), Error> {
    match (signer, signature) {
        ([4, key @ ..], [4, signature @ ..]) => {
            public(key)?.verify(message, signature).map_err(|_| Error::Decrypt)
        }
        _ => Err(Error::Malformed),
    }
}

impl Epochs {
    /// Open a message key. `signer` is the signing key of the copy it is needed for.
    pub fn open_message_key(&self, key: &SealedKey<'_>, signer: &[u8]) -> Result<MessageKey, Error> {
        let root = self.root(key.epoch_id, key.sequence)?;
        if key.id.len() != 12 || key.roster_hash.len() != 32 {
            return Err(Error::Malformed);
        }
        let (id, roster) = (hex(key.id), hex(key.roster_hash));
        let (suffix, recipient) = match key.version {
            1 => ("", String::new()),
            2 if key.epoch_head.len() == 32 => ("_v2", format!(";recipient_epoch={}", hex(key.epoch_head))),
            2 => return Err(Error::Malformed),
            _ => return Err(Error::Unsupported),
        };
        let (auth, aad) = match key.maker {
            KeyMaker::Storage { auth_public, epoch_head } if epoch_head.len() == 32 => {
                let head = hex(epoch_head);
                (auth_public, format!(
                    "minos.hpke.mek_distribution_from_minos{suffix}:mek_id={id}{recipient};recipient_roster_hash={roster};sender_epoch={head}"
                ))
            }
            KeyMaker::Storage { .. } => return Err(Error::Malformed),
            KeyMaker::Chat { ephemeral_public, signature } => {
                let said = format!("ephemeral_auth_pubkey={};mek_id={id}", hex(ephemeral_public));
                let name = "minos.structured_signature.mek_distribution";
                verify(signer, signature, format!("{name}.ephemeral_auth:{said}").as_bytes())
                    .or_else(|_| verify(signer, signature, format!("{name}:{said}").as_bytes()))?;
                (ephemeral_public, format!(
                    "minos.hpke.mek_distribution_from_transport{suffix}:mek_id={id}{recipient};recipient_roster_hash={roster};sender_transport_pubkey={}",
                    hex(signer)
                ))
            }
        };
        let opened = open_key(mailbox_keys(root, key.sequence)?, auth, key.sealed, &aad)?;
        match (opened.first(), opened.len()) {
            (Some(1), 17) | (Some(2), 33) => Ok(MessageKey(opened)),
            _ => Err(Error::Unsupported),
        }
    }
}

/// AES-256-GCM with a key derived from a long nonce, and a commitment to that key
/// (draft-gueron-cfrg-dndkgcm).
fn open_dndk(key: &[u8; 32], aad: &[u8], sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    if sealed.len() < 24 + 16 + 32 {
        return Err(Error::Malformed);
    }
    let cipher = Aes256::new(key.into());
    let mut blocks = Zeroizing::new([[0u8; 16]; 5]);
    for (n, block) in (224u8..).zip(blocks.iter_mut()) {
        block[..15].copy_from_slice(&sealed[..15]);
        block[15] = n;
        cipher.encrypt_block(block.into());
    }
    let joined = |a: usize, b: usize| {
        let mut out = Zeroizing::new([0u8; 32]);
        for i in 0..16 {
            out[i] = blocks[0][i] ^ blocks[a][i];
            out[i + 16] = blocks[0][i] ^ blocks[b][i];
        }
        out
    };
    let (body, commitment) = sealed[24..].split_at(sealed.len() - 24 - 32);
    if !bool::from(joined(3, 4).ct_eq(commitment)) {
        return Err(Error::Decrypt);
    }
    let mut nonce = [0u8; 12];
    nonce[..9].copy_from_slice(&sealed[15..24]);
    Aes256Gcm::new((&*joined(1, 2)).into())
        .decrypt(Nonce::from_slice(&nonce), Payload { msg: body, aad })
        .map(Zeroizing::new)
        .map_err(|_| Error::Decrypt)
}

/// Open a copy, checking its signature and that sender and time inside are those outside.
pub fn open_copy(thread: &Thread<'_>, key: &MessageKey, copy: &Copy<'_>) -> Result<Opened, Error> {
    check_id(thread.owner_id)?;
    check_id(thread.id)?;
    check_id(copy.message_id)?;
    if copy.sealed.len() > MAX_COPY {
        return Err(Error::Malformed);
    }
    let said = [b"minos.unstructured_signature.message:", copy.sealed].concat();
    verify(copy.signing_public, copy.signature, &said)?;
    // One-to-one chats are named by both people, in the order of the text of their IDs.
    let name = match (thread.is_group, thread.owner_id < thread.id) {
        (true, _) => thread.id.to_owned(),
        (false, true) => format!("{}:{}", thread.owner_id, thread.id),
        (false, false) => format!("{}:{}", thread.id, thread.owner_id),
    };
    let time = match copy.metadata_version {
        1 => copy.timestamp_ms,
        2 => copy.message_id.parse::<u64>().map_err(|_| Error::Malformed)? >> 22,
        _ => return Err(Error::Unsupported),
    };
    let (id, key_id, name) = (copy.message_id, hex(copy.key_id), hex(name.as_bytes()));
    let (info, aad) = match copy.version {
        1 => (
            "minos.kdf.mek.sender_key".to_owned(),
            format!("minos.symmetric_enc.message:mek_id={key_id};message_id={id};thread_id={name};timestamp={time}"),
        ),
        2 => (
            format!("minos.kdf.mek.single_message_key:;message_id={id};thread_id={name};timestamp={time}"),
            format!(
                "minos.symmetric_enc.message_v2:mek_id={key_id};message_id={id};sender_transport_pk={};thread_id={name};timestamp={time}",
                hex(copy.signing_public)
            ),
        ),
        _ => return Err(Error::Unsupported),
    };
    let plain = if key.0[0] == 2 {
        open_dndk(&*derive::<32>(Some(&KDF_SALT), &key.0, &info)?, aad.as_bytes(), copy.sealed)?
    } else {
        let (nonce, body) = copy.sealed.split_at_checked(12).ok_or(Error::Malformed)?;
        let key = derive::<16>(Some(&KDF_SALT), &key.0, &info)?;
        Aes128Gcm::new((&*key).into())
            .decrypt(Nonce::from_slice(nonce), Payload { msg: body, aad: aad.as_bytes() })
            .map(Zeroizing::new)
            .map_err(|_| Error::Decrypt)?
    };
    let backup = parse_backup(&plain)?;
    backup.check(thread)?;
    if backup.sender_id != copy.sender_id || backup.timestamp_ms != copy.timestamp_ms {
        return Err(Error::Mismatch);
    }
    Ok(backup)
}
