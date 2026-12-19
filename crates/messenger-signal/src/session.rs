//! High-level session operations: start a session from a bundle, encrypt, decrypt.
//!
//! Failed decryptions never change stored state: every attempt runs on a clone
//! of the session and is committed only after the MAC and padding check out.

use rand::{CryptoRng, RngCore};

use crate::error::{Result, SignalError};
use crate::keys::KeyPair;
use crate::ratchet::{PendingPreKey, SessionState};
use crate::store::{IdentityStore, PreKeyStore, ProtocolAddress, SessionRecord, SessionStore};
use crate::wire::{CiphertextMessage, PreKeySignalMessage, SignalMessage};
use crate::x3dh::{self, PreKeyBundle};

/// Start (or restart) a session as initiator from `bundle`.
///
/// Verifies the signed-prekey signature, applies trust-on-first-use to the
/// bundle's identity key, and archives any existing session. The next
/// [`encrypt`] produces a `PreKeySignalMessage`.
pub fn process_pre_key_bundle<R: RngCore + CryptoRng>(
    address: &ProtocolAddress,
    bundle: &PreKeyBundle,
    sessions: &mut dyn SessionStore,
    identities: &mut dyn IdentityStore,
    rng: &mut R,
) -> Result<()> {
    if !identities.is_trusted_identity(address, &bundle.identity_key)? {
        return Err(SignalError::UntrustedIdentity);
    }
    let our_identity = identities.identity_key_pair()?;
    let base = KeyPair::generate(rng);
    let keys = x3dh::agree_initiator(&our_identity, &base, bundle)?;
    let state = SessionState::new_initiator(
        keys,
        *our_identity.public(),
        bundle.identity_key,
        identities.local_registration_id()?,
        bundle.registration_id,
        bundle.signed_pre_key,
        *base.public(),
        PendingPreKey {
            pre_key_id: bundle.pre_key.map(|(id, _)| id),
            signed_pre_key_id: bundle.signed_pre_key_id,
            base_key: *base.public(),
        },
        rng,
    )?;
    let mut record = sessions.load_session(address)?.unwrap_or_default();
    record.promote(state);
    identities.save_identity(address, &bundle.identity_key)?;
    sessions.store_session(address, &record)
}

/// Encrypt `plaintext` for `address` with the current session.
pub fn encrypt(
    address: &ProtocolAddress,
    plaintext: &[u8],
    sessions: &mut dyn SessionStore,
    identities: &dyn IdentityStore,
) -> Result<CiphertextMessage> {
    let mut record = sessions.load_session(address)?.ok_or(SignalError::NoSession)?;
    let state = record.current.as_mut().ok_or(SignalError::NoSession)?;
    if !identities.is_trusted_identity(address, &state.remote_identity)? {
        return Err(SignalError::UntrustedIdentity);
    }
    let send = state.next_send_keys()?;
    let ciphertext = send.keys.encrypt(plaintext)?;
    let message = SignalMessage::new(
        send.keys.mac_key.expose(),
        send.ratchet_key,
        send.counter,
        send.previous_counter,
        ciphertext,
        &state.local_identity,
        &state.remote_identity,
    );
    let out = match &state.pending_pre_key {
        Some(p) => CiphertextMessage::PreKey(PreKeySignalMessage {
            registration_id: state.local_registration_id,
            pre_key_id: p.pre_key_id,
            signed_pre_key_id: p.signed_pre_key_id,
            base_key: p.base_key,
            identity_key: state.local_identity,
            message,
        }),
        None => CiphertextMessage::Signal(message),
    };
    sessions.store_session(address, &record)?;
    Ok(out)
}

/// Decrypt one message on `state`, which must be a scratch clone.
fn decrypt_on<R: RngCore + CryptoRng>(state: &mut SessionState, msg: &SignalMessage, rng: &mut R) -> Result<Vec<u8>> {
    let keys = state.receive_keys(msg.ratchet_key(), msg.counter(), rng)?;
    msg.verify_mac(keys.mac_key.expose(), &state.remote_identity, &state.local_identity)?;
    let plaintext = keys.decrypt(msg.ciphertext())?;
    state.pending_pre_key = None; // the peer has answered: stop sending prekey messages
    Ok(plaintext)
}

/// Try the current session, then archived ones; a success on an archived
/// session promotes it. Stored state changes only on success.
fn decrypt_with_record<R: RngCore + CryptoRng>(
    record: &mut SessionRecord,
    msg: &SignalMessage,
    rng: &mut R,
) -> Result<Vec<u8>> {
    let mut first_err = None;
    if let Some(cur) = &record.current {
        let mut scratch = cur.clone();
        match decrypt_on(&mut scratch, msg, rng) {
            Ok(pt) => {
                record.current = Some(scratch);
                return Ok(pt);
            }
            Err(e) => first_err = Some(e),
        }
    }
    for i in 0..record.previous.len() {
        let mut scratch = record.previous[i].clone();
        if let Ok(pt) = decrypt_on(&mut scratch, msg, rng) {
            record.previous.remove(i);
            record.promote(scratch);
            return Ok(pt);
        }
    }
    Err(first_err.unwrap_or(SignalError::NoSession))
}

/// Decrypt a `<enc type="msg">` message from `address`.
pub fn decrypt_signal_message<R: RngCore + CryptoRng>(
    address: &ProtocolAddress,
    msg: &SignalMessage,
    sessions: &mut dyn SessionStore,
    rng: &mut R,
) -> Result<Vec<u8>> {
    let mut record = sessions.load_session(address)?.ok_or(SignalError::NoSession)?;
    let pt = decrypt_with_record(&mut record, msg, rng)?;
    sessions.store_session(address, &record)?;
    Ok(pt)
}

/// Decrypt a `<enc type="pkmsg">` message from `address`, creating the session
/// as responder unless one from the same base key already exists.
pub fn decrypt_pre_key_message<R: RngCore + CryptoRng>(
    address: &ProtocolAddress,
    msg: &PreKeySignalMessage,
    sessions: &mut dyn SessionStore,
    identities: &mut dyn IdentityStore,
    prekeys: &mut dyn PreKeyStore,
    rng: &mut R,
) -> Result<Vec<u8>> {
    if !identities.is_trusted_identity(address, &msg.identity_key)? {
        return Err(SignalError::UntrustedIdentity);
    }
    let mut record = sessions.load_session(address)?.unwrap_or_default();

    if record.has_base_key(&msg.base_key) {
        // Retransmitted prekey message: the session exists already.
        let pt = decrypt_with_record(&mut record, &msg.message, rng)?;
        sessions.store_session(address, &record)?;
        return Ok(pt);
    }

    let our_identity = identities.identity_key_pair()?;
    let signed = prekeys
        .get_signed_pre_key(msg.signed_pre_key_id)?
        .ok_or(SignalError::MissingPreKey("signed prekey"))?;
    let one_time = match msg.pre_key_id {
        Some(id) => Some(prekeys.get_pre_key(id)?.ok_or(SignalError::MissingPreKey("one-time prekey"))?),
        None => None,
    };
    let keys = x3dh::agree_responder(&our_identity, &signed, one_time.as_ref(), &msg.identity_key, &msg.base_key)?;
    let mut state = SessionState::new_responder(
        keys,
        *our_identity.public(),
        msg.identity_key,
        identities.local_registration_id()?,
        msg.registration_id,
        signed,
        msg.base_key,
    );
    let pt = decrypt_on(&mut state, &msg.message, rng)?;

    record.promote(state);
    sessions.store_session(address, &record)?;
    identities.save_identity(address, &msg.identity_key)?;
    if let Some(id) = msg.pre_key_id {
        prekeys.remove_pre_key(id)?;
    }
    Ok(pt)
}

/// Decrypt either kind of message.
pub fn decrypt<R: RngCore + CryptoRng>(
    address: &ProtocolAddress,
    message: &CiphertextMessage,
    sessions: &mut dyn SessionStore,
    identities: &mut dyn IdentityStore,
    prekeys: &mut dyn PreKeyStore,
    rng: &mut R,
) -> Result<Vec<u8>> {
    match message {
        CiphertextMessage::Signal(m) => decrypt_signal_message(address, m, sessions, rng),
        CiphertextMessage::PreKey(m) => decrypt_pre_key_message(address, m, sessions, identities, prekeys, rng),
    }
}
