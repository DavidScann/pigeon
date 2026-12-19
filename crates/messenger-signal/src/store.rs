//! Storage traits for identities, prekeys and sessions, plus in-memory implementations.
//!
//! The in-memory session store keeps *serialised* records, so every load and
//! store exercises the persistence format.

use std::collections::HashMap;
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::{Result, SignalError};
use crate::keys::{IdentityKeyPair, KeyPair, PublicKey};
use crate::ratchet::SessionState;
use crate::sender_key::SenderKeyRecord;

/// Archived sessions kept per address.
pub const MAX_ARCHIVED_SESSIONS: usize = 40;

/// A remote device: account name (Messenger user id) plus device id.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProtocolAddress {
    /// Account name.
    pub name: String,
    /// Device id.
    pub device_id: u32,
}

impl ProtocolAddress {
    /// Build an address.
    pub fn new(name: impl Into<String>, device_id: u32) -> Self {
        Self { name: name.into(), device_id }
    }
}

impl fmt::Display for ProtocolAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.name, self.device_id)
    }
}

/// The active session plus older ones kept for late or crossed messages.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SessionRecord {
    /// Session used for new outgoing messages.
    pub current: Option<SessionState>,
    /// Archived sessions, most recent first.
    pub previous: Vec<SessionState>,
}

impl SessionRecord {
    /// Make `state` current, archiving the old current session.
    pub fn promote(&mut self, state: SessionState) {
        if let Some(old) = self.current.take() {
            self.previous.insert(0, old);
            self.previous.truncate(MAX_ARCHIVED_SESSIONS);
        }
        self.current = Some(state);
    }

    /// Does any stored session come from this X3DH base key?
    pub fn has_base_key(&self, base_key: &PublicKey) -> bool {
        self.current.iter().chain(self.previous.iter()).any(|s| s.base_key == *base_key)
    }

    /// Serialise (JSON, contains secrets).
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        serde_json::to_vec(self).map_err(|e| SignalError::Serialization(e.to_string()))
    }

    /// Restore from [`SessionRecord::to_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        serde_json::from_slice(bytes).map_err(|e| SignalError::Serialization(e.to_string()))
    }
}

/// Our identity and trust decisions about others.
pub trait IdentityStore {
    /// Our identity key pair.
    fn identity_key_pair(&self) -> Result<IdentityKeyPair>;
    /// Our registration id.
    fn local_registration_id(&self) -> Result<u32>;
    /// Remember `key` for `address`; returns true if it replaced a different key.
    fn save_identity(&mut self, address: &ProtocolAddress, key: &PublicKey) -> Result<bool>;
    /// The stored identity for `address`.
    fn get_identity(&self, address: &ProtocolAddress) -> Result<Option<PublicKey>>;
    /// Trust on first use: unknown addresses are trusted, known ones only with the same key.
    fn is_trusted_identity(&self, address: &ProtocolAddress, key: &PublicKey) -> Result<bool> {
        Ok(self.get_identity(address)?.is_none_or(|stored| stored == *key))
    }
}

/// One-time and signed prekeys.
pub trait PreKeyStore {
    /// Load a one-time prekey.
    fn get_pre_key(&self, id: u32) -> Result<Option<KeyPair>>;
    /// Save a one-time prekey.
    fn save_pre_key(&mut self, id: u32, key: KeyPair) -> Result<()>;
    /// Delete a one-time prekey (after use).
    fn remove_pre_key(&mut self, id: u32) -> Result<()>;
    /// Load a signed prekey.
    fn get_signed_pre_key(&self, id: u32) -> Result<Option<KeyPair>>;
    /// Save a signed prekey.
    fn save_signed_pre_key(&mut self, id: u32, key: KeyPair) -> Result<()>;
}

/// Per-device session records.
pub trait SessionStore {
    /// Load the record for `address`.
    fn load_session(&self, address: &ProtocolAddress) -> Result<Option<SessionRecord>>;
    /// Store the record for `address`.
    fn store_session(&mut self, address: &ProtocolAddress, record: &SessionRecord) -> Result<()>;
}

/// Sender-key records, one per `(group id, sender address)`.
pub trait SenderKeyStore {
    /// Load the record for `sender` in `group_id`.
    fn load_sender_key(&self, group_id: &str, sender: &ProtocolAddress) -> Result<Option<SenderKeyRecord>>;
    /// Store the record for `sender` in `group_id`.
    fn store_sender_key(&mut self, group_id: &str, sender: &ProtocolAddress, record: &SenderKeyRecord) -> Result<()>;
}

/// In-memory [`IdentityStore`].
pub struct InMemoryIdentityStore {
    pair: IdentityKeyPair,
    registration_id: u32,
    known: HashMap<ProtocolAddress, PublicKey>,
}

impl InMemoryIdentityStore {
    /// New store for our own identity.
    pub fn new(pair: IdentityKeyPair, registration_id: u32) -> Self {
        Self { pair, registration_id, known: HashMap::new() }
    }
}

impl IdentityStore for InMemoryIdentityStore {
    fn identity_key_pair(&self) -> Result<IdentityKeyPair> {
        Ok(self.pair.clone())
    }
    fn local_registration_id(&self) -> Result<u32> {
        Ok(self.registration_id)
    }
    fn save_identity(&mut self, address: &ProtocolAddress, key: &PublicKey) -> Result<bool> {
        Ok(self.known.insert(address.clone(), *key).is_some_and(|old| old != *key))
    }
    fn get_identity(&self, address: &ProtocolAddress) -> Result<Option<PublicKey>> {
        Ok(self.known.get(address).copied())
    }
}

/// In-memory [`PreKeyStore`].
#[derive(Default)]
pub struct InMemoryPreKeyStore {
    pre_keys: HashMap<u32, KeyPair>,
    signed: HashMap<u32, KeyPair>,
}

impl PreKeyStore for InMemoryPreKeyStore {
    fn get_pre_key(&self, id: u32) -> Result<Option<KeyPair>> {
        Ok(self.pre_keys.get(&id).cloned())
    }
    fn save_pre_key(&mut self, id: u32, key: KeyPair) -> Result<()> {
        self.pre_keys.insert(id, key);
        Ok(())
    }
    fn remove_pre_key(&mut self, id: u32) -> Result<()> {
        self.pre_keys.remove(&id);
        Ok(())
    }
    fn get_signed_pre_key(&self, id: u32) -> Result<Option<KeyPair>> {
        Ok(self.signed.get(&id).cloned())
    }
    fn save_signed_pre_key(&mut self, id: u32, key: KeyPair) -> Result<()> {
        self.signed.insert(id, key);
        Ok(())
    }
}

/// In-memory [`SessionStore`] holding serialised records.
#[derive(Default)]
pub struct InMemorySessionStore {
    records: HashMap<ProtocolAddress, Vec<u8>>,
}

impl SessionStore for InMemorySessionStore {
    fn load_session(&self, address: &ProtocolAddress) -> Result<Option<SessionRecord>> {
        self.records.get(address).map(|b| SessionRecord::from_bytes(b)).transpose()
    }
    fn store_session(&mut self, address: &ProtocolAddress, record: &SessionRecord) -> Result<()> {
        self.records.insert(address.clone(), record.to_bytes()?);
        Ok(())
    }
}

impl InMemorySessionStore {
    /// Raw serialised record, for persistence tests and export.
    pub fn export(&self, address: &ProtocolAddress) -> Option<Vec<u8>> {
        self.records.get(address).cloned()
    }
    /// Import a serialised record.
    pub fn import(&mut self, address: ProtocolAddress, bytes: Vec<u8>) {
        self.records.insert(address, bytes);
    }
}

/// In-memory [`SenderKeyStore`] holding serialised records.
#[derive(Default)]
pub struct InMemorySenderKeyStore {
    records: HashMap<(String, ProtocolAddress), Vec<u8>>,
}

impl SenderKeyStore for InMemorySenderKeyStore {
    fn load_sender_key(&self, group_id: &str, sender: &ProtocolAddress) -> Result<Option<SenderKeyRecord>> {
        self.records
            .get(&(group_id.to_owned(), sender.clone()))
            .map(|b| SenderKeyRecord::from_bytes(b))
            .transpose()
    }
    fn store_sender_key(&mut self, group_id: &str, sender: &ProtocolAddress, record: &SenderKeyRecord) -> Result<()> {
        self.records.insert((group_id.to_owned(), sender.clone()), record.to_bytes()?);
        Ok(())
    }
}

impl InMemorySenderKeyStore {
    /// Raw serialised record, for persistence tests and export.
    pub fn export(&self, group_id: &str, sender: &ProtocolAddress) -> Option<Vec<u8>> {
        self.records.get(&(group_id.to_owned(), sender.clone())).cloned()
    }
    /// Import a serialised record.
    pub fn import(&mut self, group_id: &str, sender: ProtocolAddress, bytes: Vec<u8>) {
        self.records.insert((group_id.to_owned(), sender), bytes);
    }
    /// Number of stored records.
    pub fn len(&self) -> usize {
        self.records.len()
    }
    /// Is the store empty?
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
}

/// The stores for one local device.
pub struct InMemoryStore {
    /// Sessions.
    pub sessions: InMemorySessionStore,
    /// Identities.
    pub identities: InMemoryIdentityStore,
    /// Prekeys.
    pub prekeys: InMemoryPreKeyStore,
    /// Group sender keys.
    pub sender_keys: InMemorySenderKeyStore,
}

impl InMemoryStore {
    /// Fresh stores for a device with this identity and registration id.
    pub fn new(identity: IdentityKeyPair, registration_id: u32) -> Self {
        Self {
            sessions: InMemorySessionStore::default(),
            identities: InMemoryIdentityStore::new(identity, registration_id),
            prekeys: InMemoryPreKeyStore::default(),
            sender_keys: InMemorySenderKeyStore::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::rngs::OsRng;

    #[test]
    fn identity_tofu_and_change_detection() {
        let mut s = InMemoryIdentityStore::new(KeyPair::generate(&mut OsRng), 1);
        let addr = ProtocolAddress::new("100", 1);
        let (k1, k2) = (*KeyPair::generate(&mut OsRng).public(), *KeyPair::generate(&mut OsRng).public());
        assert!(s.is_trusted_identity(&addr, &k1).unwrap());
        assert!(!s.save_identity(&addr, &k1).unwrap());
        assert!(s.is_trusted_identity(&addr, &k1).unwrap());
        assert!(!s.is_trusted_identity(&addr, &k2).unwrap());
        assert!(s.save_identity(&addr, &k2).unwrap(), "reports the change");
        assert!(s.is_trusted_identity(&addr, &k2).unwrap());
    }

    #[test]
    fn prekey_store_basics() {
        let mut s = InMemoryPreKeyStore::default();
        let kp = KeyPair::generate(&mut OsRng);
        s.save_pre_key(5, kp.clone()).unwrap();
        assert_eq!(s.get_pre_key(5).unwrap(), Some(kp.clone()));
        s.remove_pre_key(5).unwrap();
        assert_eq!(s.get_pre_key(5).unwrap(), None);
        s.save_signed_pre_key(1, kp.clone()).unwrap();
        assert_eq!(s.get_signed_pre_key(1).unwrap(), Some(kp));
    }

    #[test]
    fn address_display_and_empty_session() {
        assert_eq!(ProtocolAddress::new("123", 4).to_string(), "123.4");
        let s = InMemorySessionStore::default();
        assert!(s.load_session(&ProtocolAddress::new("x", 1)).unwrap().is_none());
        let r = SessionRecord::default();
        assert!(SessionRecord::from_bytes(&r.to_bytes().unwrap()).unwrap().current.is_none());
    }

    #[test]
    fn sender_key_store_is_keyed_by_group_and_sender() {
        use crate::sender_key::SenderKeyState;
        let mut s = InMemorySenderKeyStore::default();
        let (a, b) = (ProtocolAddress::new("1", 1), ProtocolAddress::new("2", 1));
        assert!(s.load_sender_key("g1", &a).unwrap().is_none());
        let mut rec = SenderKeyRecord::new();
        rec.push_current(SenderKeyState::generate(&mut OsRng));
        let id = rec.current().unwrap().key_id();
        s.store_sender_key("g1", &a, &rec).unwrap();
        assert_eq!(s.load_sender_key("g1", &a).unwrap().unwrap().current().unwrap().key_id(), id);
        assert!(s.load_sender_key("g2", &a).unwrap().is_none(), "other group");
        assert!(s.load_sender_key("g1", &b).unwrap().is_none(), "other sender");
        assert!(s.load_sender_key("g1", &ProtocolAddress::new("1", 2)).unwrap().is_none(), "other device");
        // export / import
        let bytes = s.export("g1", &a).unwrap();
        let mut t = InMemorySenderKeyStore::default();
        assert!(t.is_empty());
        t.import("g1", a.clone(), bytes);
        assert_eq!(t.len(), 1);
        assert!(t.load_sender_key("g1", &a).unwrap().is_some());
    }
}
