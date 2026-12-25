//! The chain of epoch root keys, walked one step at a time in either direction.
//!
//! The chain is contiguous: each step attaches to its oldest or newest epoch, changes the
//! number by exactly one and names an epoch not yet in it. So there are no cycles and no
//! recursion, and at most [`MAX_EPOCHS`] steps.

use std::collections::VecDeque;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use messenger_signal::PrivateKey;
use messenger_signal::kdf::hkdf_sha256;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::device::{VirtualDevice, decode_base64, key_bytes};
use crate::envelope;
use crate::{Error, check_id};

/// Most epochs held (implementation choice).
pub const MAX_EPOCHS: usize = 1024;
/// Epoch numbers are decimal strings of at most this many characters.
const MAX_DIGITS: usize = 11;

const ROOT_KEY: &str = "MEBEpochRootKey";
const PRE_SHARED_KEY: &str = "MEBCryptoPreSharedKey";

struct Epoch {
    id: String,
    sequence: u64,
    /// Boxed so that growing the list does not leave copies of the key behind.
    root: Box<Zeroizing<[u8; 32]>>,
}

/// The known epochs, oldest first. Keys are wiped on drop.
pub struct Epochs {
    chain: VecDeque<Epoch>,
}

/// What the newest of two neighbouring epochs holds about the older one (`epoch_data_v2`).
pub struct OlderEpoch<'a> {
    /// The oldest epoch known so far, whose data this is.
    pub from_epoch_id: &'a str,
    /// The epoch before it.
    pub epoch_id: &'a str,
    pub encrypted_anon_id: &'a [u8],
    pub encrypted_root_key: &'a [u8],
    pub from_root_fingerprint: Option<&'a str>,
    pub root_fingerprint: Option<&'a str>,
}

/// A forward edge: the entropy that, with the current root, gives the next one.
pub struct NewerEpoch<'a> {
    /// The newest epoch known so far.
    pub from_epoch_id: &'a str,
    pub epoch_id: &'a str,
    pub sequence: u64,
    /// The sending device's 32-byte epoch storage authentication key, without any prefix.
    pub sender_auth_public: &'a [u8; 32],
    pub encrypted_entropy: &'a [u8],
    pub psk_fingerprint: Option<&'a str>,
    pub from_root_fingerprint: Option<&'a str>,
    pub root_fingerprint: Option<&'a str>,
}

impl Epochs {
    pub(crate) fn new(id: &str, sequence: u64, root: &[u8; 32], fingerprint: Option<&str>) -> Result<Self, Error> {
        check_id(id)?;
        check_fingerprint(root, ROOT_KEY, fingerprint)?;
        let first = Epoch { id: id.to_owned(), sequence, root: Box::new(Zeroizing::new(*root)) };
        Ok(Self { chain: VecDeque::from([first]) })
    }

    pub fn oldest_sequence(&self) -> u64 {
        self.chain.front().map_or(0, |epoch| epoch.sequence)
    }

    pub fn newest_sequence(&self) -> u64 {
        self.chain.back().map_or(0, |epoch| epoch.sequence)
    }

    /// Add the epoch before the oldest one.
    pub fn add_older(&mut self, step: &OlderEpoch<'_>) -> Result<(), Error> {
        let from = self.chain.front().ok_or(Error::UnknownEpoch)?;
        self.check_step(from, step.from_epoch_id, step.epoch_id)?;
        check_fingerprint(&from.root, ROOT_KEY, step.from_root_fingerprint)?;
        let expected = from.sequence.checked_sub(1).ok_or(Error::Mismatch)?;

        let key = name_key(&from.root, "epoch_data_storage", from.sequence)?;
        let open = |sealed: &[u8]| {
            let text = envelope::open(&key, b"epoch_data_metadata", sealed)?;
            decode_base64(&text)
        };
        let sequence = parse_sequence(&open(step.encrypted_anon_id)?)?;
        if sequence != expected {
            return Err(Error::Mismatch);
        }
        let root = key_bytes(&open(step.encrypted_root_key)?)?;
        check_fingerprint(&root, ROOT_KEY, step.root_fingerprint)?;
        self.chain.push_front(Epoch { id: step.epoch_id.to_owned(), sequence, root: Box::new(root) });
        Ok(())
    }

    /// Add the epoch before the oldest one from an edge that states its number openly.
    pub fn add_older_edge(
        &mut self,
        from_epoch_id: &str,
        epoch_id: &str,
        sequence: u64,
        encrypted_root_key: &[u8],
        root_fingerprint: &str,
    ) -> Result<(), Error> {
        let from = self.chain.front().ok_or(Error::UnknownEpoch)?;
        self.check_step(from, from_epoch_id, epoch_id)?;
        if from.sequence.checked_sub(1) != Some(sequence) {
            return Err(Error::Mismatch);
        }
        let key = name_key(&from.root, "epoch_data_storage", from.sequence)?;
        let root = key_bytes(&decode_base64(&envelope::open(&key, b"epoch_data_metadata", encrypted_root_key)?)?)?;
        check_fingerprint(&root, ROOT_KEY, Some(root_fingerprint))?;
        self.chain.push_front(Epoch { id: epoch_id.to_owned(), sequence, root: Box::new(root) });
        Ok(())
    }

    /// Whether this epoch is known.
    pub fn knows(&self, id: &str) -> bool {
        self.chain.iter().any(|epoch| epoch.id == id)
    }

    /// The server's names of the known epochs, oldest first.
    pub fn ids(&self) -> impl Iterator<Item = &str> {
        self.chain.iter().map(|epoch| epoch.id.as_str())
    }

    pub(crate) fn newest(&self) -> Option<(&str, u64, &[u8; 32])> {
        self.chain.back().map(|epoch| (epoch.id.as_str(), epoch.sequence, &**epoch.root))
    }

    /// For keeping: every epoch's name, number and root, oldest first.
    pub(crate) fn parts(&self) -> impl Iterator<Item = (&str, u64, &[u8; 32])> {
        self.chain.iter().map(|epoch| (epoch.id.as_str(), epoch.sequence, &**epoch.root))
    }

    /// From what [`Self::parts`] gave.
    pub(crate) fn from_parts(parts: Vec<(String, u64, Zeroizing<[u8; 32]>)>) -> Result<Self, Error> {
        let mut chain: VecDeque<Epoch> = VecDeque::new();
        for (id, sequence, root) in parts {
            check_id(&id)?;
            if chain.back().is_some_and(|last| last.sequence.checked_add(1) != Some(sequence)) {
                return Err(Error::Mismatch);
            }
            chain.push_back(Epoch { id, sequence, root: Box::new(root) });
        }
        if chain.is_empty() || chain.len() > MAX_EPOCHS { Err(Error::Malformed) } else { Ok(Self { chain }) }
    }

    /// Add the epoch after the newest one, with the virtual device's storage key.
    pub fn add_newer(&mut self, device: &VirtualDevice, step: &NewerEpoch<'_>) -> Result<(), Error> {
        self.add_newer_with(device.storage_key(), step)
    }

    pub(crate) fn add_newer_with(&mut self, storage: &PrivateKey, step: &NewerEpoch<'_>) -> Result<(), Error> {
        let from = self.chain.back().ok_or(Error::UnknownEpoch)?;
        self.check_step(from, step.from_epoch_id, step.epoch_id)?;
        check_fingerprint(&from.root, ROOT_KEY, step.from_root_fingerprint)?;
        if from.sequence.checked_add(1) != Some(step.sequence) || step.sequence.to_string().len() > MAX_DIGITS {
            return Err(Error::Mismatch);
        }

        let info = format!("epoch_chaining_{}_{}", from.sequence, from.id);
        let mut chaining = Zeroizing::new([0u8; 64]);
        hkdf_sha256(None, &**from.root, info.as_bytes(), &mut *chaining).map_err(|_| Error::Malformed)?;
        let (chaining_key, psk) = chaining.split_at(32);
        let psk = key_bytes(psk)?;
        check_fingerprint(&psk, PRE_SHARED_KEY, step.psk_fingerprint)?;

        let aad = format!("epoch__{}", step.sequence);
        let entropy = envelope::open_entropy(
            storage,
            step.sender_auth_public,
            &psk,
            aad.as_bytes(),
            step.encrypted_entropy,
        )?;
        let mut root = Zeroizing::new([0u8; 32]);
        hkdf_sha256(Some(chaining_key), &*entropy, b"epoch_root_key", &mut *root).map_err(|_| Error::Malformed)?;
        check_fingerprint(&root, ROOT_KEY, step.root_fingerprint)?;
        self.chain.push_back(Epoch { id: step.epoch_id.to_owned(), sequence: step.sequence, root: Box::new(root) });
        Ok(())
    }

    fn check_step(&self, from: &Epoch, from_id: &str, id: &str) -> Result<(), Error> {
        check_id(id)?;
        if from.id != from_id || self.chain.iter().any(|epoch| epoch.id == id) {
            return Err(Error::Mismatch);
        }
        if self.chain.len() >= MAX_EPOCHS {
            return Err(Error::Malformed);
        }
        Ok(())
    }

    /// The root of the epoch a record names, which must carry the number the record gives.
    pub(crate) fn root(&self, id: &str, sequence: u64) -> Result<&[u8; 32], Error> {
        let epoch = self.chain.iter().find(|epoch| epoch.id == id).ok_or(Error::UnknownEpoch)?;
        if epoch.sequence != sequence {
            return Err(Error::Mismatch);
        }
        Ok(&epoch.root)
    }
}

/// An epoch number as the protocol writes it: decimal, no leading zero.
pub(crate) fn parse_sequence(text: &[u8]) -> Result<u64, Error> {
    let plain = !text.is_empty()
        && text.len() <= MAX_DIGITS
        && text.iter().all(u8::is_ascii_digit)
        && (text.len() == 1 || text[0] != b'0');
    if !plain {
        return Err(Error::Malformed);
    }
    Ok(text.iter().fold(0, |sum, digit| sum * 10 + u64::from(digit - b'0')))
}

/// `HKDF(root, none, label ‖ "_" ‖ base64(number))`.
pub(crate) fn name_key(root: &[u8; 32], label: &str, sequence: u64) -> Result<Zeroizing<[u8; 32]>, Error> {
    let info = format!("{label}_{}", STANDARD.encode(sequence.to_string()));
    let mut key = Zeroizing::new([0; 32]);
    hkdf_sha256(None, root, info.as_bytes(), &mut *key).map_err(|_| Error::Malformed)?;
    Ok(key)
}

pub(crate) fn fingerprint(key: &[u8; 32], name: &str) -> Result<String, Error> {
    let mut short = [0u8; 18];
    let info = format!("meb/debug/fingerprint/{name}");
    hkdf_sha256(None, key, info.as_bytes(), &mut short).map_err(|_| Error::Malformed)?;
    Ok(STANDARD.encode(short))
}

pub(crate) fn check_fingerprint(key: &[u8; 32], name: &str, expected: Option<&str>) -> Result<(), Error> {
    let Some(expected) = expected else { return Ok(()) };
    let actual = fingerprint(key, name)?;
    if bool::from(actual.as_bytes().ct_eq(expected.as_bytes())) { Ok(()) } else { Err(Error::Mismatch) }
}
