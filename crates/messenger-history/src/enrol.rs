//! Joining the owner's secure storage as one more device, and what this phone keeps of it.
//!
//! The server answers message queries only for a device that joined. Joining is a lasting
//! change to the account, so [`Enrolment`] is prepared here, kept by the caller, and then
//! sent once; sending the same one again is how an unknown outcome is settled.
//!
//! The request's fields and the steps that fill them come from reading the public client
//! [mautrix/meta](https://github.com/mautrix/meta) (AGPL-3.0) at `c63fafc7`. None of its text
//! is copied, but this file was written with that source at hand.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use curve25519_dalek::scalar::Scalar;
use messenger_signal::kdf::{hkdf_sha256, hmac_sha256};
use messenger_signal::{IdentityKeyPair, KeyPair, PrivateKey};
use rand::{CryptoRng, RngCore};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use crate::code::RecoveryKey;
use crate::device::{VirtualDevice, key_bytes};
use crate::epoch::{Epochs, NewerEpoch, name_key};
use crate::{Error, check_id};

/// What a joined device needs to ask for messages and to open them.
pub struct Member {
    /// Empty until the server named it.
    pub device_id: String,
    pub backup_id: String,
    pub(crate) storage: PrivateKey,
    pub(crate) mailbox_root_key: Zeroizing<Vec<u8>>,
    pub(crate) ocmf_client_state: Zeroizing<Vec<u8>>,
    pub epochs: Epochs,
}

/// A device ready to join.
pub struct Enrolment {
    pub member: Member,
    /// `device_info` of the request. Public values only.
    pub device_info: Value,
}

fn b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn sign<R: RngCore + CryptoRng>(key: &PrivateKey, tag: u8, message: &[u8], rng: &mut R) -> String {
    let signature = messenger_signal::xeddsa::sign(key, &[&[tag], message].concat(), rng);
    b64(&[&[0xff, 3], &signature[..]].concat())
}

/// The next state of the storage's oblivious function and the token that tells the server.
fn evolve<R: RngCore + CryptoRng>(state: &[u8], rng: &mut R) -> Result<(Zeroizing<Vec<u8>>, String), Error> {
    let current = Option::<Scalar>::from(Scalar::from_canonical_bytes(*key_bytes(state)?))
        .filter(|scalar| *scalar != Scalar::ZERO)
        .ok_or(Error::Malformed)?;
    let mut wide = Zeroizing::new([0u8; 64]);
    rng.fill_bytes(&mut *wide);
    let factor = Scalar::from_bytes_mod_order_wide(&wide);
    if factor == Scalar::ZERO {
        return Err(Error::Malformed);
    }
    Ok((Zeroizing::new((current * factor).to_bytes().to_vec()), b64(factor.invert().as_bytes())))
}

impl Enrolment {
    /// Prepare a new device from the opened virtual device. `epochs` must reach the newest
    /// epoch. `identity` is this phone's identity in encrypted chats, which vouches for the
    /// new device.
    pub fn prepare<R: RngCore + CryptoRng>(
        key: &RecoveryKey,
        device: &VirtualDevice,
        epochs: Epochs,
        backup_id: &str,
        registration_id: &str,
        trace_id: &str,
        identity: &IdentityKeyPair,
        rng: &mut R,
    ) -> Result<Self, Error> {
        check_id(backup_id)?;
        if registration_id.is_empty() || registration_id.len() > 256 {
            return Err(Error::Malformed);
        }
        let (epoch_id, sequence, root) = epochs.newest().ok_or(Error::UnknownEpoch)?;
        let (ocmf_client_state, token) = evolve(device.ocmf_client_state(), rng)?;
        let (own, storage, auth) = (KeyPair::generate(rng), KeyPair::generate(rng), KeyPair::generate(rng));
        let public = [&[0xff, 1], &own.public().raw()[..]].concat();
        let proof = hmac_sha256(&*name_key(root, "epoch_devices", sequence)?, &[&public]);
        let mut fingerprint = [0u8; 18];
        hkdf_sha256(None, root, b"meb/debug/fingerprint/MEBEpochRootKey", &mut fingerprint)
            .map_err(|_| Error::Malformed)?;
        let identity_public = identity.public().raw();
        let device_info = json!({
            "backup_id": backup_id,
            "base_epoch_id": epoch_id,
            "device_epoch_hmac": b64(&proof),
            "device_public_key": b64(&public),
            "device_registration_id": registration_id,
            "epoch_storage_pubkey": b64(storage.public().raw()),
            "epoch_storage_pubkey_sig": sign(own.private(), 0x30, storage.public().raw(), rng),
            "epoch_auth_pubkey": b64(auth.public().raw()),
            "epoch_auth_pubkey_sig": sign(own.private(), 0x31, auth.public().raw(), rng),
            "epoch_root_key_fingerprint": b64(&fingerprint),
            "ocmf_rotation_token": token,
            "virtual_device_id": b64(key.virtual_device_id()),
            "armadillo_public_key": b64(identity_public),
            "armadillo_key_signature": sign(own.private(), 0x33, identity_public, rng),
            "labyrinth_key_signature": b64(&messenger_signal::xeddsa::sign(identity.private(), &public, rng)),
            "occam_only_eligible": true,
            "trace_id": trace_id,
        });
        let member = Member {
            device_id: String::new(),
            backup_id: backup_id.to_owned(),
            storage: PrivateKey::from_raw(*storage.private().raw()),
            mailbox_root_key: Zeroizing::new(device.mailbox_root_key().to_vec()),
            ocmf_client_state,
            epochs,
        };
        Ok(Self { member, device_info })
    }

    /// For keeping, encrypted, before the request is sent.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let mut value = self.member.to_value();
        value["device_info"] = self.device_info.clone();
        Zeroizing::new(value.to_string().into_bytes())
    }

    /// `None` when the bytes are of a device that has already joined.
    pub fn from_bytes(bytes: &[u8]) -> Result<Option<Self>, Error> {
        let value: Value = serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?;
        let Some(device_info) = value.get("device_info").filter(|info| info.is_object()) else { return Ok(None) };
        Ok(Some(Self { member: Member::from_value(&value)?, device_info: device_info.clone() }))
    }
}

impl Member {
    /// Add an epoch that opened after this device joined.
    pub fn add_newer(&mut self, step: &NewerEpoch<'_>) -> Result<(), Error> {
        self.epochs.add_newer_with(&self.storage, step)
    }

    pub(crate) fn storage_public(&self) -> [u8; 32] {
        *self.storage.public_key().raw()
    }

    fn to_value(&self) -> Value {
        json!({
            "device_id": self.device_id,
            "backup_id": self.backup_id,
            "storage": b64(self.storage.raw()),
            "mailbox_root_key": b64(&self.mailbox_root_key),
            "ocmf_client_state": b64(&self.ocmf_client_state),
            "epochs": self.epochs.parts()
                .map(|(id, sequence, root)| json!([id, sequence, b64(root)]))
                .collect::<Vec<_>>(),
        })
    }

    fn from_value(value: &Value) -> Result<Self, Error> {
        let text = |name: &str| value[name].as_str().ok_or(Error::Malformed);
        let bytes = |text: &str| STANDARD.decode(text).map(Zeroizing::new).map_err(|_| Error::Malformed);
        let epochs = value["epochs"].as_array().ok_or(Error::Malformed)?.iter().map(|epoch| {
            let id = epoch[0].as_str().ok_or(Error::Malformed)?;
            let root = key_bytes(&bytes(epoch[2].as_str().ok_or(Error::Malformed)?)?)?;
            Ok((id.to_owned(), epoch[1].as_u64().ok_or(Error::Malformed)?, root))
        });
        Ok(Self {
            device_id: text("device_id")?.to_owned(),
            backup_id: text("backup_id")?.to_owned(),
            storage: PrivateKey::from_raw(*key_bytes(&bytes(text("storage")?)?)?),
            mailbox_root_key: bytes(text("mailbox_root_key")?)?,
            ocmf_client_state: bytes(text("ocmf_client_state")?)?,
            epochs: Epochs::from_parts(epochs.collect::<Result<_, Error>>()?)?,
        })
    }

    /// For keeping, encrypted.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(self.to_value().to_string().into_bytes())
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        Self::from_value(&serde_json::from_slice(bytes).map_err(|_| Error::Malformed)?)
    }
}
