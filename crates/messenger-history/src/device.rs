//! The virtual device: keys the server stores sealed under the recovery code.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use messenger_signal::PrivateKey;
use zeroize::Zeroizing;

use crate::code::RecoveryKey;
use crate::envelope;
use crate::epoch::{self, Epochs};
use crate::Error;

/// Largest sealed secret accepted (implementation choice).
const MAX_SECRET: usize = 8 << 10;

/// The virtual device's `encrypted_secret_values`, already decoded from their outer base64.
pub struct EncryptedSecrets<'a> {
    pub epoch_anon_id: &'a [u8],
    pub epoch_root_key: &'a [u8],
    pub epoch_storage_private_key: &'a [u8],
    pub mailbox_root_key: &'a [u8],
    pub ocmf_client_state: &'a [u8],
}

/// The opened virtual device. Its secrets are wiped on drop.
pub struct VirtualDevice {
    sequence: u64,
    root: Zeroizing<[u8; 32]>,
    storage: PrivateKey,
    mailbox_root_key: Zeroizing<Vec<u8>>,
    ocmf_client_state: Zeroizing<Vec<u8>>,
}

impl VirtualDevice {
    pub fn open(key: &RecoveryKey, secrets: &EncryptedSecrets<'_>) -> Result<Self, Error> {
        let secret = |name: &str, sealed: &[u8]| open_secret(key, name, sealed);
        let sequence = epoch::parse_sequence(&secret("epoch_anon_id", secrets.epoch_anon_id)?)?;
        let root = key_bytes(&secret("epoch_root_key", secrets.epoch_root_key)?)?;
        let storage = key_bytes(&secret("epoch_storage_private_key", secrets.epoch_storage_private_key)?)?;
        Ok(Self {
            sequence,
            root,
            storage: PrivateKey::from_raw(*storage),
            // Their inner form is not published; they are kept as they come for later steps.
            mailbox_root_key: secret("mailbox_root_key", secrets.mailbox_root_key)?,
            ocmf_client_state: secret("ocmf_client_state", secrets.ocmf_client_state)?,
        })
    }

    /// The number of the epoch this virtual device's secrets name.
    pub fn epoch_sequence(&self) -> u64 {
        self.sequence
    }

    pub fn mailbox_root_key(&self) -> &[u8] {
        &self.mailbox_root_key
    }

    pub fn ocmf_client_state(&self) -> &[u8] {
        &self.ocmf_client_state
    }

    /// Start the epoch chain at that epoch. `epoch_id` is the server's name for it, and
    /// `root_fingerprint` is checked when the server gave one.
    pub fn epochs(&self, epoch_id: &str, root_fingerprint: Option<&str>) -> Result<Epochs, Error> {
        Epochs::new(epoch_id, self.sequence, &self.root, root_fingerprint)
    }

    pub(crate) fn storage_key(&self) -> &PrivateKey {
        &self.storage
    }
}

fn open_secret(key: &RecoveryKey, name: &str, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    if sealed.len() > MAX_SECRET {
        return Err(Error::Malformed);
    }
    let aad = format!("virtual_device:{name}");
    let text = match envelope::open(key.blob_key(), aad.as_bytes(), sealed) {
        // Some stored secrets use one shared context instead.
        Err(Error::Decrypt) => envelope::open(key.blob_key(), b"secret_values_metadata", sealed),
        other => other,
    }?;
    decode_base64(&text)
}

/// Secrets are sealed as base64 text.
pub(crate) fn decode_base64(text: &[u8]) -> Result<Zeroizing<Vec<u8>>, Error> {
    STANDARD.decode(text).map(Zeroizing::new).map_err(|_| Error::Malformed)
}

pub(crate) fn key_bytes(bytes: &[u8]) -> Result<Zeroizing<[u8; 32]>, Error> {
    let mut key = Zeroizing::new([0; 32]);
    if bytes.len() != key.len() {
        return Err(Error::Malformed);
    }
    key.copy_from_slice(bytes);
    Ok(key)
}
