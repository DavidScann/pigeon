//! Everything one companion device must remember, and how it is persisted.
//!
//! [`DeviceState`] holds the keys generated for registration, the server-side
//! device id, the Signal sessions and sender keys, and a short list of
//! processed message ids. It implements the `messenger-signal` store traits
//! directly, so the decrypt path works on it without adapters.
//!
//! Persistence is the caller's job through [`StateStore`]: it hands over and
//! takes back opaque bytes (the Android app encrypts them with a
//! Keystore-held key). The serialised form contains every secret in clear
//! text, so [`DeviceState::to_bytes`] returns a zeroising buffer and `Debug`
//! prints only counts.
//!
//! Secrets live in `messenger-signal`'s `Secret`/`PrivateKey` types, which
//! zeroise on drop and redact `Debug`.

use messenger_signal::{
    IdentityKeyPair, KeyPair, PrivateKey, PublicKey, Result as SignalResult, SignalError,
    sender_key::SenderKeyRecord,
    store::{
        IdentityStore, PreKeyStore, ProtocolAddress, SenderKeyStore, SessionRecord, SessionStore,
    },
    x3dh,
};
use rand::{CryptoRng, RngCore};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    sync::{Arc, Mutex},
};
use zeroize::{Zeroize, Zeroizing};

use crate::{jid::Jid, resend::{SentMessage, SentMessages}};

/// Bumped when the serialised layout changes incompatibly.
pub const STATE_VERSION: u32 = 1;
/// The signed prekey is always id 1 (the first registration's value).
pub const SIGNED_PREKEY_ID: u32 = 1;
/// One-time prekeys generated for the first upload.
pub const INITIAL_PREKEYS: u32 = 812;
/// One-time prekeys generated per later top-up.
pub const TOP_UP_PREKEYS: u32 = 50;
/// How often one login may try to renew the device.
const MAX_RENEWALS: u8 = 3;
/// One-time prekey ids are three bytes on the wire.
pub const MAX_PREKEY_ID: u32 = 0x00FF_FFFF;
/// Processed message ids remembered for de-duplication.
pub const SEEN_MESSAGES_LIMIT: usize = 4096;
/// Opened messages kept until the owner has saved them: a backlog arrives one message at a time.
const UNSAVED_LIMIT: usize = 512;
/// Unused prekeys kept that were handed out in retry receipts.
const RETRY_PREKEYS_LIMIT: usize = 100;

/// Where registration stands. The `Attempted` marker is written to storage
/// *before* the register request leaves the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RegistrationStatus {
    NotRegistered,
    /// A register request was (about to be) sent and no answer was recorded.
    Attempted {
        since_unix: i64,
    },
    Registered,
}

/// The signed prekey and the signature published with it.
#[derive(Clone, Serialize, Deserialize)]
pub struct SignedPreKeyRecord {
    pub id: u32,
    pub key: KeyPair,
    /// 64-byte XEdDSA signature by the identity key over `0x05 ‖ public`.
    pub signature: Vec<u8>,
}

/// The identity list last published for the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IcdcRecord {
    pub seq: u64,
    pub timestamp: i64,
    pub devices: Vec<[u8; 32]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    /// The bytes are not a state this version understands.
    Corrupt,
    /// The state was written by a newer, incompatible version.
    UnsupportedVersion(u32),
    /// The state belongs to a different account.
    WrongAccount,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Corrupt => f.write_str("stored device state is unreadable"),
            Self::UnsupportedVersion(v) => write!(f, "stored device state has version {v}"),
            Self::WrongAccount => f.write_str("stored device state belongs to another account"),
        }
    }
}

impl std::error::Error for StateError {}

/// One companion device's persistent state.
#[derive(Clone, Serialize, Deserialize)]
pub struct DeviceState {
    version: u32,
    account_id: u64,
    facebook_uuid: String,
    status: RegistrationStatus,
    identity: IdentityKeyPair,
    registration_id: u32,
    signed_prekey: SignedPreKeyRecord,
    one_time_prekeys: BTreeMap<u32, KeyPair>,
    next_prekey_id: u32,
    /// Highest one-time prekey id sent to the server so far (0 = none).
    uploaded_up_to: u32,
    noise_key: PrivateKey,
    wa_device_id: Option<u16>,
    icdc: Option<IcdcRecord>,
    sessions: BTreeMap<String, SessionRecord>,
    sender_keys: BTreeMap<String, SenderKeyRecord>,
    /// Per group, the devices that were given our current sender key.
    #[serde(default)]
    sender_key_holders: BTreeMap<String, BTreeSet<String>>,
    /// Groups whose members may have changed since our last message there. The next message
    /// takes a new sender key, and until then nobody is given an old message again.
    #[serde(default)]
    group_changed: BTreeSet<String>,
    /// Per group, the devices our latest message was sealed for, each with the number of the
    /// first message of its unbroken run. It may be given again only what it was sent in that run.
    #[serde(default)]
    group_audience: BTreeMap<String, BTreeMap<String, u64>>,
    /// Numbers our group messages.
    #[serde(default)]
    group_messages: u64,
    identities: BTreeMap<String, PublicKey>,
    seen_messages: VecDeque<String>,
    /// Decrypted messages the owner has not said are saved. The server never sends them again once their
    /// receipt is out, so they are kept with the ratchet step that opened them.
    #[serde(default)]
    unsaved: VecDeque<Unsaved>,
    /// One-time prekeys given to single devices in retry receipts, oldest first.
    /// They must never be uploaded as well.
    #[serde(default)]
    retry_prekeys: VecDeque<u32>,
    #[serde(default)]
    sent_messages: SentMessages,
    /// The time of the login this device was registered under.
    #[serde(default)]
    login: Option<i64>,
    /// The newest login that tried to renew the device, and how often it did.
    #[serde(default)]
    renewal: Option<(i64, u8)>,
}

impl fmt::Debug for DeviceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceState")
            .field("status", &self.status)
            .field("has_device_id", &self.wa_device_id.is_some())
            .field("one_time_prekeys", &self.one_time_prekeys.len())
            .field("sessions", &self.sessions.len())
            .field("sender_keys", &self.sender_keys.len())
            .finish_non_exhaustive()
    }
}

fn random_array<const N: usize, R: RngCore>(rng: &mut R) -> [u8; N] {
    let mut bytes = [0u8; N];
    rng.fill_bytes(&mut bytes);
    bytes
}

/// A random version-4 UUID in `8-4-4-4-12` lower-case hex.
fn random_uuid<R: RngCore>(rng: &mut R) -> String {
    let mut b: [u8; 16] = random_array(rng);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The Signal address of a stanza JID's device.
pub fn address_of(jid: &Jid) -> ProtocolAddress {
    ProtocolAddress::new(jid.user.clone(), u32::from(jid.device))
}

fn sender_key_slot(group_id: &str, sender: &ProtocolAddress) -> String {
    format!("{group_id}\u{1f}{sender}")
}

impl DeviceState {
    /// Generates the keys for a new device of account `account_id`: identity,
    /// registration id, signed prekey, [`INITIAL_PREKEYS`] one-time prekeys,
    /// the Noise static key and the registration UUID.
    pub fn generate<R: RngCore + CryptoRng>(account_id: u64, rng: &mut R) -> Self {
        let identity = KeyPair::generate(rng);
        let signed = KeyPair::generate(rng);
        let signature = x3dh::sign_signed_pre_key(&identity, signed.public(), rng);
        let mut raw_noise: [u8; 32] = random_array(rng);
        let noise_key = PrivateKey::from_raw(raw_noise);
        raw_noise.zeroize();
        let mut state = Self {
            version: STATE_VERSION,
            account_id,
            facebook_uuid: random_uuid(rng),
            status: RegistrationStatus::NotRegistered,
            identity,
            registration_id: rng.next_u32(),
            signed_prekey: SignedPreKeyRecord {
                id: SIGNED_PREKEY_ID,
                key: signed,
                signature,
            },
            one_time_prekeys: BTreeMap::new(),
            next_prekey_id: 1,
            uploaded_up_to: 0,
            noise_key,
            wa_device_id: None,
            icdc: None,
            sessions: BTreeMap::new(),
            sender_keys: BTreeMap::new(),
            sender_key_holders: BTreeMap::new(),
            group_changed: BTreeSet::new(),
            group_audience: BTreeMap::new(),
            group_messages: 0,
            identities: BTreeMap::new(),
            seen_messages: VecDeque::new(),
            unsaved: VecDeque::new(),
            retry_prekeys: VecDeque::new(),
            sent_messages: SentMessages::default(),
            login: None,
            renewal: None,
        };
        state.generate_prekeys(INITIAL_PREKEYS, rng);
        state
    }

    /// Serialises the state. The bytes hold every secret in clear text.
    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        Zeroizing::new(serde_json::to_vec(self).expect("device state serialises"))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, StateError> {
        let state: Self = serde_json::from_slice(bytes).map_err(|_| StateError::Corrupt)?;
        if state.version != STATE_VERSION {
            return Err(StateError::UnsupportedVersion(state.version));
        }
        Ok(state)
    }

    pub fn account_id(&self) -> u64 {
        self.account_id
    }

    /// The UUID sent as `device_id` during registration.
    pub fn facebook_uuid(&self) -> &str {
        &self.facebook_uuid
    }

    pub fn status(&self) -> RegistrationStatus {
        self.status
    }

    pub fn wa_device_id(&self) -> Option<u16> {
        self.wa_device_id
    }

    /// The device's own address, once registered.
    pub fn own_jid(&self) -> Option<Jid> {
        self.wa_device_id
            .map(|device| Jid::messenger(self.account_id.to_string(), device))
    }

    /// For joining the account's secure storage, where it vouches for the new device.
    pub fn identity(&self) -> &IdentityKeyPair {
        &self.identity
    }

    pub fn identity_public(&self) -> &PublicKey {
        self.identity.public()
    }

    pub fn registration_id(&self) -> u32 {
        self.registration_id
    }

    pub fn signed_prekey(&self) -> &SignedPreKeyRecord {
        &self.signed_prekey
    }

    pub fn icdc(&self) -> Option<&IcdcRecord> {
        self.icdc.as_ref()
    }

    /// The Noise static key as the handshake wants it.
    pub fn noise_key_pair(&self) -> crate::noise::KeyPair {
        crate::noise::KeyPair::from_secret(*self.noise_key.raw())
    }

    pub fn one_time_prekey_count(&self) -> usize {
        self.one_time_prekeys.len()
    }

    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    pub fn sender_key_count(&self) -> usize {
        self.sender_keys.len()
    }

    /// Whether some device that can read `group` with our current sender key is
    /// no longer in `members`: that key must not seal another message.
    pub(crate) fn sender_key_outlived(&self, group: &str, members: &BTreeSet<String>) -> bool {
        self.sender_key_holders.get(group).is_some_and(|holders| !holders.is_subset(members))
    }

    /// Whether some account that holds our current sender key for `group` is not in `members`.
    pub(crate) fn sender_key_holder_gone(&self, group: &str, members: &[String]) -> bool {
        self.sender_key_holders.get(group).is_some_and(|holders| {
            !holders.iter().all(|holder| {
                Jid::parse(holder).is_ok_and(|jid| members.contains(&jid.user))
            })
        })
    }

    /// Notes that the members of `group` may have changed. True when that is new to the state,
    /// which then needs storing. A group we never sent to has nothing to take back.
    pub(crate) fn mark_group_changed(&mut self, group: &str) -> bool {
        self.sender_key_holders.contains_key(group) && self.group_changed.insert(group.to_owned())
    }

    pub(crate) fn is_group_changed(&self, group: &str) -> bool {
        self.group_changed.contains(group)
    }

    /// Notes a group message sealed for `devices` and returns its number; `fresh` when our
    /// sender key was just replaced.
    pub(crate) fn note_group_message(&mut self, group: &str, devices: &[String], fresh: bool) -> u64 {
        let holders = self.sender_key_holders.entry(group.to_owned()).or_default();
        if fresh {
            holders.clear();
        }
        holders.extend(devices.iter().cloned());
        self.group_changed.remove(group);
        self.group_messages += 1;
        let number = self.group_messages;
        let audience = self.group_audience.entry(group.to_owned()).or_default();
        audience.retain(|device, _| devices.contains(device));
        for device in devices {
            audience.entry(device.clone()).or_insert(number);
        }
        number
    }

    /// Whether `device` may be given group message `number` once more. Not while the members
    /// may have changed, and not if the device was left out of that message or any since.
    pub(crate) fn may_resend_group(&self, group: &str, device: &str, number: u64) -> bool {
        !self.group_changed.contains(group)
            && self
                .group_audience
                .get(group)
                .and_then(|audience| audience.get(device))
                .is_some_and(|since| *since <= number)
    }

    /// Signs `message` with the identity key.
    pub fn sign<R: RngCore + CryptoRng>(&self, message: &[u8], rng: &mut R) -> [u8; 64] {
        self.identity.sign(message, rng)
    }

    // --- registration status transitions -------------------------------

    pub(crate) fn mark_attempted(&mut self, now_unix: i64) {
        self.status = RegistrationStatus::Attempted {
            since_unix: now_unix,
        };
    }

    /// The server definitively refused: back to "not registered", keys kept.
    pub(crate) fn clear_attempt(&mut self) {
        self.status = RegistrationStatus::NotRegistered;
    }

    /// Notes the login the device is registered under.
    pub(crate) fn set_login(&mut self, login: Option<i64>) {
        self.login = login;
    }

    /// Whether the login at `login` came after the one this device was registered under. Others
    /// refuse calls with such a device, so the official apps register again at each login.
    /// False once that login has tried often enough.
    pub fn outlived_by(&self, login: i64) -> bool {
        let since = self.login.or(self.icdc.as_ref().map(|icdc| icdc.timestamp));
        self.status == RegistrationStatus::Registered
            && since.is_some_and(|since| login > since)
            && !matches!(self.renewal, Some((at, tries)) if at == login && tries >= MAX_RENEWALS)
    }

    /// Counts one try to renew the device for the login at `login`. Store it before trying.
    pub fn count_renewal(&mut self, login: i64) {
        let tries = self.renewal.filter(|(at, _)| *at == login).map_or(0, |(_, tries)| tries);
        self.renewal = Some((login, tries.saturating_add(1)));
    }

    /// The same device, ready to be registered again. It keeps the identity its contacts know and
    /// what it remembers of messages. Its UUID is new: for a known one the server gives the old
    /// device number back, and others then go on refusing calls (seen live). What was tied to the old device number starts over: the
    /// sessions, our own sender keys and the one-time prekeys, whose ids are not used twice.
    pub fn renewed<R: RngCore + CryptoRng>(&self, rng: &mut R) -> Self {
        let mut next = self.clone();
        if let Some(own) = self.own_jid() {
            let own = sender_key_slot("", &address_of(&own));
            next.sender_keys.retain(|slot, _| !slot.ends_with(&own));
        }
        let mut raw_noise: [u8; 32] = random_array(rng);
        next.noise_key = PrivateKey::from_raw(raw_noise);
        raw_noise.zeroize();
        next.facebook_uuid = random_uuid(rng);
        next.status = RegistrationStatus::NotRegistered;
        next.wa_device_id = None;
        next.icdc = None;
        next.sessions.clear();
        next.sender_key_holders.clear();
        next.group_changed.clear();
        next.group_audience.clear();
        next.retry_prekeys.clear();
        next.one_time_prekeys.clear();
        next.uploaded_up_to = next.next_prekey_id - 1;
        next.generate_prekeys(INITIAL_PREKEYS, rng);
        next
    }

    pub(crate) fn mark_registered(&mut self, wa_device_id: u16, icdc: IcdcRecord) {
        self.wa_device_id = Some(wa_device_id);
        self.icdc = Some(icdc);
        self.status = RegistrationStatus::Registered;
    }

    // --- one-time prekeys ------------------------------------------------

    /// Generates `count` more one-time prekeys. Returns how many were made
    /// (fewer if the id space runs out).
    pub fn generate_prekeys<R: RngCore + CryptoRng>(&mut self, count: u32, rng: &mut R) -> u32 {
        let mut made = 0;
        while made < count && self.next_prekey_id <= MAX_PREKEY_ID {
            self.one_time_prekeys
                .insert(self.next_prekey_id, KeyPair::generate(rng));
            self.next_prekey_id += 1;
            made += 1;
        }
        made
    }

    /// Prekeys not yet sent to the server, in id order, at most `limit`.
    pub fn pending_prekeys(&self, limit: usize) -> Vec<(u32, &KeyPair)> {
        self.one_time_prekeys
            .range(self.uploaded_up_to.saturating_add(1)..)
            .filter(|(id, _)| !self.retry_prekeys.contains(id))
            .take(limit)
            .map(|(id, key)| (*id, key))
            .collect()
    }

    /// A new prekey for one device that has to start over with us. The oldest
    /// of these is dropped once too many wait, so failures cannot pile keys up.
    pub(crate) fn retry_prekey<R: RngCore + CryptoRng>(&mut self, rng: &mut R) -> Option<(u32, PublicKey)> {
        let id = self.next_prekey_id;
        if self.generate_prekeys(1, rng) == 0 {
            return None;
        }
        self.retry_prekeys.push_back(id);
        if self.retry_prekeys.len() > RETRY_PREKEYS_LIMIT
            && let Some(old) = self.retry_prekeys.pop_front()
        {
            self.one_time_prekeys.remove(&old);
        }
        self.one_time_prekeys.get(&id).map(|key| (id, *key.public()))
    }

    // --- sent messages -----------------------------------------------------

    pub(crate) fn sent_messages(&self) -> &SentMessages {
        &self.sent_messages
    }

    pub(crate) fn keep_sent(&mut self, message: SentMessage) {
        self.sent_messages.keep(message);
    }

    pub(crate) fn forget_sent(&mut self, chat: &str, id: &str) {
        self.sent_messages.forget(chat, id);
    }

    /// Makes one kept message go no later than `at_ms`. True when that changed something.
    pub(crate) fn expire_sent_by(&mut self, chat: &str, id: &str, at_ms: u64) -> bool {
        self.sent_messages.expire_by(chat, id, at_ms)
    }

    /// Drops the sent messages that have disappeared by `now_ms`. True when some did, and the
    /// state must then be stored again.
    pub fn forget_expired_sent(&mut self, now_ms: u64) -> bool {
        self.sent_messages.forget_expired(now_ms)
    }

    pub fn mark_prekeys_uploaded(&mut self, up_to: u32) {
        self.uploaded_up_to = self.uploaded_up_to.max(up_to);
    }

    /// Whether the server has none of the one-time prekeys held here.
    pub(crate) fn none_uploaded(&self) -> bool {
        self.one_time_prekeys.first_key_value().is_none_or(|(id, _)| *id > self.uploaded_up_to)
    }

    pub fn uploaded_up_to(&self) -> u32 {
        self.uploaded_up_to
    }

    // --- de-duplication ----------------------------------------------------

    pub fn has_seen(&self, message_id: &str) -> bool {
        self.seen_messages.iter().any(|id| id == message_id)
    }

    pub fn remember_message(&mut self, message_id: &str) {
        if self.has_seen(message_id) {
            return;
        }
        self.seen_messages.push_back(message_id.to_owned());
        while self.seen_messages.len() > SEEN_MESSAGES_LIMIT {
            self.seen_messages.pop_front();
        }
    }

    // --- opened, not yet saved by the owner --------------------------------

    pub(crate) fn keep_unsaved(&mut self, message: Unsaved) {
        self.unsaved.push_back(message);
        while self.unsaved.len() > UNSAVED_LIMIT {
            self.unsaved.pop_front();
        }
    }

    pub(crate) fn unsaved(&self) -> impl Iterator<Item = &Unsaved> {
        self.unsaved.iter()
    }

    pub(crate) fn forget_unsaved(&mut self) {
        self.unsaved.clear();
    }
}

/// A message that was opened, as its stanza gave it.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Unsaved {
    pub(crate) chat: String,
    pub(crate) sender: String,
    pub(crate) from_me: bool,
    pub(crate) is_group: bool,
    pub(crate) id: String,
    pub(crate) timestamp: Option<u64>,
    pub(crate) plaintext: Vec<u8>,
}

impl Drop for Unsaved {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.plaintext);
    }
}

/// The Signal stores of a [`DeviceState`], as disjoint mutable views.
///
/// `session::decrypt` needs the session, identity and prekey stores at once;
/// borrowing them as views of separate fields lets one `DeviceState` back
/// all of them.
pub struct Stores<'a> {
    pub sessions: SessionsMut<'a>,
    pub identities: IdentitiesMut<'a>,
    pub prekeys: PreKeysMut<'a>,
    pub sender_keys: SenderKeysMut<'a>,
}

pub struct SessionsMut<'a>(&'a mut BTreeMap<String, SessionRecord>);
pub struct SenderKeysMut<'a>(&'a mut BTreeMap<String, SenderKeyRecord>);

pub struct IdentitiesMut<'a> {
    own: &'a IdentityKeyPair,
    registration_id: u32,
    known: &'a mut BTreeMap<String, PublicKey>,
}

pub struct PreKeysMut<'a> {
    one_time: &'a mut BTreeMap<u32, KeyPair>,
    signed: &'a SignedPreKeyRecord,
}

impl DeviceState {
    /// The Signal store views.
    pub fn stores(&mut self) -> Stores<'_> {
        Stores {
            sessions: SessionsMut(&mut self.sessions),
            identities: IdentitiesMut {
                own: &self.identity,
                registration_id: self.registration_id,
                known: &mut self.identities,
            },
            prekeys: PreKeysMut {
                one_time: &mut self.one_time_prekeys,
                signed: &self.signed_prekey,
            },
            sender_keys: SenderKeysMut(&mut self.sender_keys),
        }
    }

    /// Whether a usable session with `address` exists.
    pub fn has_session(&self, address: &ProtocolAddress) -> bool {
        self.sessions
            .get(&address.to_string())
            .is_some_and(|record| record.current.is_some())
    }

    /// A remembered remote identity key.
    pub fn remote_identity(&self, address: &ProtocolAddress) -> Option<PublicKey> {
        self.identities.get(&address.to_string()).copied()
    }

    /// The raw public identity key of every remembered device of `user`, by device id.
    pub fn remote_identities(&self, user: &str) -> Vec<(u32, [u8; 32])> {
        let mut found: Vec<(u32, [u8; 32])> = self
            .identities
            .iter()
            .filter_map(|(address, key)| {
                let (name, device) = address.rsplit_once('.')?;
                (name == user).then_some((device.parse().ok()?, *key.raw()))
            })
            .collect();
        found.sort_by_key(|(device, _)| *device);
        found
    }

    /// A one-time prekey that has not been consumed.
    pub fn one_time_prekey(&self, id: u32) -> Option<&KeyPair> {
        self.one_time_prekeys.get(&id)
    }
}

impl IdentityStore for IdentitiesMut<'_> {
    fn identity_key_pair(&self) -> SignalResult<IdentityKeyPair> {
        Ok(self.own.clone())
    }

    fn local_registration_id(&self) -> SignalResult<u32> {
        Ok(self.registration_id)
    }

    fn save_identity(&mut self, address: &ProtocolAddress, key: &PublicKey) -> SignalResult<bool> {
        let previous = self.known.insert(address.to_string(), *key);
        Ok(previous.is_some_and(|old| old != *key))
    }

    fn get_identity(&self, address: &ProtocolAddress) -> SignalResult<Option<PublicKey>> {
        Ok(self.known.get(&address.to_string()).copied())
    }
}

impl PreKeyStore for PreKeysMut<'_> {
    fn get_pre_key(&self, id: u32) -> SignalResult<Option<KeyPair>> {
        Ok(self.one_time.get(&id).cloned())
    }

    fn save_pre_key(&mut self, id: u32, key: KeyPair) -> SignalResult<()> {
        self.one_time.insert(id, key);
        Ok(())
    }

    fn remove_pre_key(&mut self, id: u32) -> SignalResult<()> {
        self.one_time.remove(&id);
        Ok(())
    }

    fn get_signed_pre_key(&self, id: u32) -> SignalResult<Option<KeyPair>> {
        Ok((id == self.signed.id).then(|| self.signed.key.clone()))
    }

    fn save_signed_pre_key(&mut self, _id: u32, _key: KeyPair) -> SignalResult<()> {
        // The signed prekey is published once at registration; replacing it
        // here would orphan the server's copy.
        Err(SignalError::InvalidState("signed prekey is fixed"))
    }
}

impl SessionStore for SessionsMut<'_> {
    fn load_session(&self, address: &ProtocolAddress) -> SignalResult<Option<SessionRecord>> {
        Ok(self.0.get(&address.to_string()).cloned())
    }

    fn store_session(
        &mut self,
        address: &ProtocolAddress,
        record: &SessionRecord,
    ) -> SignalResult<()> {
        self.0.insert(address.to_string(), record.clone());
        Ok(())
    }
}

impl SenderKeyStore for SenderKeysMut<'_> {
    fn load_sender_key(
        &self,
        group_id: &str,
        sender: &ProtocolAddress,
    ) -> SignalResult<Option<SenderKeyRecord>> {
        Ok(self.0.get(&sender_key_slot(group_id, sender)).cloned())
    }

    fn store_sender_key(
        &mut self,
        group_id: &str,
        sender: &ProtocolAddress,
        record: &SenderKeyRecord,
    ) -> SignalResult<()> {
        self.0
            .insert(sender_key_slot(group_id, sender), record.clone());
        Ok(())
    }
}

/// A failure to read or write the caller's storage. Carries no secrets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    pub reason: String,
}

impl StoreError {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "device state storage failed: {}", self.reason)
    }
}

impl std::error::Error for StoreError {}

/// The caller's persistence: opaque bytes in, opaque bytes out. A real
/// implementation must encrypt at rest (Android: a Keystore-held key) and
/// make `save` atomic and durable before it returns.
pub trait StateStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError>;
    fn save(&mut self, bytes: &[u8]) -> Result<(), StoreError>;
    /// Erases the stored state and its secrets (sign-out, or a device the
    /// server no longer knows).
    fn clear(&mut self) -> Result<(), StoreError>;
}

#[derive(Default)]
struct MemoryInner {
    bytes: Option<Zeroizing<Vec<u8>>>,
    saves: usize,
    fail_saves: bool,
    fail_clear: bool,
}

/// An in-memory [`StateStore`]. Clones share one buffer, so a test can keep
/// a handle, drop the client (a "crash") and reload from the same bytes.
#[derive(Clone, Default)]
pub struct MemoryStateStore {
    inner: Arc<Mutex<MemoryInner>>,
}

impl MemoryStateStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of successful saves so far.
    pub fn save_count(&self) -> usize {
        self.inner.lock().expect("store lock").saves
    }

    /// Makes every later `save` fail, as a full disk would.
    pub fn fail_saves(&self, fail: bool) {
        self.inner.lock().expect("store lock").fail_saves = fail;
    }

    /// Makes every later `clear` fail.
    pub fn fail_clear(&self, fail: bool) {
        self.inner.lock().expect("store lock").fail_clear = fail;
    }

    /// Whether any state is stored.
    pub fn is_empty(&self) -> bool {
        self.inner.lock().expect("store lock").bytes.is_none()
    }

    /// Loads the stored state, if any.
    pub fn load_state(&self) -> Result<Option<DeviceState>, StateError> {
        let bytes = self.inner.lock().expect("store lock").bytes.clone();
        bytes.map(|b| DeviceState::from_bytes(&b)).transpose()
    }
}

impl fmt::Debug for MemoryStateStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let inner = self.inner.lock().expect("store lock");
        f.debug_struct("MemoryStateStore")
            .field("saves", &inner.saves)
            .field("stored_bytes", &inner.bytes.as_ref().map(|b| b.len()))
            .finish()
    }
}

impl StateStore for MemoryStateStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
        Ok(self.inner.lock().expect("store lock").bytes.clone())
    }

    fn save(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        let mut inner = self.inner.lock().expect("store lock");
        if inner.fail_saves {
            return Err(StoreError::new("simulated write failure"));
        }
        inner.bytes = Some(Zeroizing::new(bytes.to_vec()));
        inner.saves += 1;
        Ok(())
    }

    fn clear(&mut self) -> Result<(), StoreError> {
        let mut inner = self.inner.lock().expect("store lock");
        if inner.fail_clear {
            return Err(StoreError::new("simulated erase failure"));
        }
        inner.bytes = None;
        Ok(())
    }
}

/// Serialises `state` and hands it to `store`.
pub fn persist(state: &DeviceState, store: &mut dyn StateStore) -> Result<(), StoreError> {
    store.save(&state.to_bytes())
}

/// Loads the stored state for `account_id`, or `None` for a fresh install.
pub fn load_state(
    store: &dyn StateStore,
    account_id: u64,
) -> Result<Option<DeviceState>, LoadError> {
    let Some(bytes) = store.load().map_err(LoadError::Store)? else {
        return Ok(None);
    };
    let state = DeviceState::from_bytes(&bytes).map_err(LoadError::State)?;
    if state.account_id != account_id {
        return Err(LoadError::State(StateError::WrongAccount));
    }
    Ok(Some(state))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    Store(StoreError),
    State(StateError),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Store(error) => error.fmt(f),
            Self::State(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LoadError {}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_signal::{
        session,
        store::InMemoryStore,
        x3dh::make_bundle,
    };
    use rand::rngs::OsRng;

    fn fresh() -> DeviceState {
        DeviceState::generate(100_000_000_000_001, &mut OsRng)
    }

    #[test]
    fn generation_follows_the_registration_notes() {
        let state = fresh();
        assert_eq!(state.status(), RegistrationStatus::NotRegistered);
        assert_eq!(state.wa_device_id(), None);
        assert_eq!(state.one_time_prekey_count(), INITIAL_PREKEYS as usize);
        assert_eq!(state.signed_prekey().id, 1);
        assert_eq!(state.signed_prekey().signature.len(), 64);
        // The signature covers the 33-byte `0x05 ‖ pub` form.
        state
            .identity_public()
            .verify(
                &state.signed_prekey().key.public().serialize(),
                &state.signed_prekey().signature,
            )
            .unwrap();
        let uuid = state.facebook_uuid();
        assert_eq!(uuid.len(), 36);
        assert_eq!(&uuid[14..15], "4");
        assert_ne!(fresh().facebook_uuid(), uuid);
    }

    #[test]
    fn round_trips_through_bytes_with_every_store() {
        let mut state = fresh();
        let alice = ProtocolAddress::new("42", 3);
        let own_public = *state.identity_public();
        {
            let mut stores = state.stores();
            stores.identities.save_identity(&alice, &own_public).unwrap();
            stores
                .sessions
                .store_session(&alice, &SessionRecord::default())
                .unwrap();
            stores
                .sender_keys
                .store_sender_key("grp@g.us", &alice, &SenderKeyRecord::new())
                .unwrap();
        }
        state.remember_message("m1");
        state.mark_prekeys_uploaded(812);
        state.mark_registered(
            7,
            IcdcRecord {
                seq: 3,
                timestamp: 1_800_000_000,
                devices: vec![[9; 32]],
            },
        );
        let back = DeviceState::from_bytes(&state.to_bytes()).unwrap();
        assert_eq!(back.status(), RegistrationStatus::Registered);
        assert_eq!(back.wa_device_id(), Some(7));
        assert_eq!(back.own_jid().unwrap().to_string(), "100000000000001:7@msgr");
        assert_eq!(back.identity_public(), state.identity_public());
        assert_eq!(back.registration_id(), state.registration_id());
        assert_eq!(back.noise_key_pair().public(), state.noise_key_pair().public());
        assert_eq!(back.one_time_prekey_count(), state.one_time_prekey_count());
        assert_eq!(back.uploaded_up_to(), 812);
        assert!(back.has_seen("m1"));
        assert_eq!(back.session_count(), 1);
        assert_eq!(back.sender_key_count(), 1);
        assert_eq!(back.icdc().unwrap().seq, 3);
        assert!(back.remote_identity(&alice).is_some());
    }

    fn registered(at: i64) -> DeviceState {
        let mut state = fresh();
        state.mark_prekeys_uploaded(INITIAL_PREKEYS);
        state.mark_registered(7, IcdcRecord { seq: 0, timestamp: at, devices: Vec::new() });
        state
    }

    #[test]
    fn a_device_is_outlived_by_a_newer_login_for_a_few_tries() {
        assert!(!fresh().outlived_by(2_000));
        // Registered before logins were noted: the time of registration stands in.
        let mut state = registered(1_000);
        assert!(!state.outlived_by(900) && state.outlived_by(1_001));
        // A clock that runs behind does not matter once the login is known.
        state.set_login(Some(1_500));
        assert!(!state.outlived_by(1_500) && state.outlived_by(1_501));
        for _ in 0..MAX_RENEWALS {
            assert!(state.outlived_by(2_000));
            state.count_renewal(2_000);
        }
        let mut back = DeviceState::from_bytes(&state.to_bytes()).unwrap();
        assert!(!back.outlived_by(2_000) && back.outlived_by(3_000));
        back.count_renewal(3_000);
        assert!(back.outlived_by(3_000));
    }

    #[test]
    fn a_state_from_before_logins_were_noted_still_loads() {
        let mut json: serde_json::Value = serde_json::from_slice(&registered(1_000).to_bytes()).unwrap();
        for field in ["login", "renewal"] {
            json.as_object_mut().unwrap().remove(field).unwrap();
        }
        assert!(DeviceState::from_bytes(json.to_string().as_bytes()).unwrap().outlived_by(1_001));
    }

    #[test]
    fn a_renewed_device_keeps_its_identity_and_starts_the_rest_over() {
        let mut old = registered(1_000);
        let (alice, own) = (ProtocolAddress::new("42", 3), address_of(&old.own_jid().unwrap()));
        let key = *old.identity_public();
        {
            let mut stores = old.stores();
            stores.identities.save_identity(&alice, &key).unwrap();
            stores.sessions.store_session(&alice, &SessionRecord::default()).unwrap();
            for sender in [&alice, &own] {
                stores.sender_keys.store_sender_key("grp@g.us", sender, &SenderKeyRecord::new()).unwrap();
            }
        }
        old.note_group_message("grp@g.us", &["42:3@msgr".to_owned()], true);
        old.retry_prekey(&mut OsRng);
        old.remember_message("m1");
        let mut new = old.renewed(&mut OsRng);
        assert_eq!((new.status(), new.wa_device_id()), (RegistrationStatus::NotRegistered, None));
        assert_eq!(new.identity_public(), old.identity_public());
        assert_eq!(new.registration_id(), old.registration_id());
        assert_ne!(new.facebook_uuid(), old.facebook_uuid());
        assert_eq!(new.signed_prekey().signature, old.signed_prekey().signature);
        assert_ne!(new.noise_key_pair().public(), old.noise_key_pair().public());
        assert!(new.has_seen("m1") && new.remote_identity(&alice).is_some());
        assert_eq!((new.session_count(), new.sender_key_count()), (0, 1));
        assert!(!new.may_resend_group("grp@g.us", "42:3@msgr", 1));
        // All its one-time prekeys are new, and none is at the server.
        assert!(new.none_uploaded());
        let ids: Vec<u32> = new.pending_prekeys(usize::MAX).iter().map(|(id, _)| *id).collect();
        assert_eq!(ids.len(), INITIAL_PREKEYS as usize);
        assert!(ids.iter().all(|id| old.one_time_prekey(*id).is_none()));
        new.mark_prekeys_uploaded(*ids.last().unwrap());
        assert!(!new.none_uploaded());
    }

    #[test]
    fn corrupt_and_foreign_state_is_refused() {
        assert_eq!(DeviceState::from_bytes(b"{").unwrap_err(), StateError::Corrupt);
        let mut value: serde_json::Value = serde_json::from_slice(&fresh().to_bytes()).unwrap();
        value["version"] = 99.into();
        assert_eq!(
            DeviceState::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap_err(),
            StateError::UnsupportedVersion(99)
        );
        let mut store = MemoryStateStore::new();
        persist(&fresh(), &mut store).unwrap();
        assert!(load_state(&store, 100_000_000_000_001).unwrap().is_some());
        assert_eq!(
            load_state(&store, 5).unwrap_err(),
            LoadError::State(StateError::WrongAccount)
        );
        assert!(load_state(&MemoryStateStore::new(), 5).unwrap().is_none());
    }

    #[test]
    fn debug_and_serialised_secrets_stay_out_of_logs() {
        let state = fresh();
        let shown = format!("{state:?}");
        assert!(!shown.contains(&state.facebook_uuid().to_string()));
        let public_hex: String = state
            .identity_public()
            .raw()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert!(!shown.contains(&public_hex) && !shown.contains("identity"), "{shown}");
        let store = MemoryStateStore::new();
        assert!(!format!("{store:?}").contains('['));
    }

    #[test]
    fn pending_prekeys_track_the_upload_cursor_and_top_up() {
        let mut state = fresh();
        let first: Vec<u32> = state.pending_prekeys(3).iter().map(|(id, _)| *id).collect();
        assert_eq!(first, [1, 2, 3]);
        state.mark_prekeys_uploaded(812);
        assert!(state.pending_prekeys(10).is_empty());
        assert_eq!(state.generate_prekeys(TOP_UP_PREKEYS, &mut OsRng), 50);
        let next: Vec<u32> = state.pending_prekeys(2).iter().map(|(id, _)| *id).collect();
        assert_eq!(next, [813, 814]);
        // The cursor never moves backwards.
        state.mark_prekeys_uploaded(5);
        assert_eq!(state.uploaded_up_to(), 812);
    }

    #[test]
    fn the_seen_list_is_bounded_and_deduplicated() {
        let mut state = fresh();
        state.remember_message("a");
        state.remember_message("a");
        for n in 0..SEEN_MESSAGES_LIMIT + 10 {
            state.remember_message(&format!("m{n}"));
        }
        assert!(!state.has_seen("a"));
        assert!(state.has_seen(&format!("m{}", SEEN_MESSAGES_LIMIT + 9)));
    }

    #[test]
    fn the_store_views_back_a_prekey_session() {
        // A contact starts a session from a bundle made of our stored keys;
        // our DeviceState alone must decrypt it and consume the prekey.
        let mut ours = fresh();
        let mut contact = InMemoryStore::new(KeyPair::generate(&mut OsRng), 77);
        let one_time = ours.one_time_prekeys.get(&5).unwrap().clone();
        let bundle = make_bundle(
            ours.registration_id(),
            1,
            &ours.identity.clone(),
            SIGNED_PREKEY_ID,
            &ours.signed_prekey().key.clone(),
            Some((5, &one_time)),
            &mut OsRng,
        );
        let us = ProtocolAddress::new("100000000000001", 1);
        session::process_pre_key_bundle(
            &us,
            &bundle,
            &mut contact.sessions,
            &mut contact.identities,
            &mut OsRng,
        )
        .unwrap();
        let cipher =
            session::encrypt(&us, b"hello", &mut contact.sessions, &contact.identities).unwrap();
        let from = ProtocolAddress::new("9", 2);
        let mut stores = ours.stores();
        let plain = session::decrypt(
            &from,
            &cipher,
            &mut stores.sessions,
            &mut stores.identities,
            &mut stores.prekeys,
            &mut OsRng,
        )
        .unwrap();
        assert_eq!(plain, b"hello");
        assert!(stores.prekeys.get_pre_key(5).unwrap().is_none());
        assert!(stores.sessions.load_session(&from).unwrap().is_some());
        assert!(stores.identities.get_identity(&from).unwrap().is_some());
        assert!(ours.one_time_prekey(5).is_none());
        assert_eq!(ours.session_count(), 1);
    }
}
