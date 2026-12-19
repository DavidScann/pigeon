//! Group messaging with sender keys.
//!
//! A [`GroupSession`] names one `(group id, sender address)` pair. For our own
//! address it creates the sender key, hands out distribution messages and
//! encrypts; for another member's address it processes that member's
//! distribution messages and decrypts their group messages.
//!
//! Distribution messages carry a chain key and must travel over an
//! authenticated 1:1 session (see [`crate::session`]). Every operation that can
//! fail is atomic: stored state changes only after the signature and the
//! padding check out, so forged or replayed messages cannot desynchronise a chain.

use rand::{CryptoRng, RngCore};

use crate::error::{Result, SignalError};
use crate::sender_key::{SenderKeyRecord, SenderKeyState};
use crate::sender_wire::{SenderKeyDistributionMessage, SenderKeyMessage};
use crate::store::{ProtocolAddress, SenderKeyStore};

/// The sender-key conversation of one sender in one group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupSession {
    group_id: String,
    sender: ProtocolAddress,
}

impl GroupSession {
    /// Session for `sender`'s chain in `group_id`.
    pub fn new(group_id: impl Into<String>, sender: ProtocolAddress) -> Self {
        Self { group_id: group_id.into(), sender }
    }

    /// Group identifier.
    pub fn group_id(&self) -> &str {
        &self.group_id
    }

    /// Whose chain this session covers.
    pub fn sender(&self) -> &ProtocolAddress {
        &self.sender
    }

    fn load(&self, store: &dyn SenderKeyStore) -> Result<SenderKeyRecord> {
        Ok(store.load_sender_key(&self.group_id, &self.sender)?.unwrap_or_default())
    }

    /// Our own sender key: create it on first use, then describe its current
    /// position. Later calls return the same chain at its *current* iteration,
    /// so a new member cannot read messages sent before it joined.
    pub fn create_distribution_message<R: RngCore + CryptoRng>(
        &self,
        store: &mut dyn SenderKeyStore,
        rng: &mut R,
    ) -> Result<SenderKeyDistributionMessage> {
        let mut record = self.load(store)?;
        if !record.current().is_some_and(SenderKeyState::can_sign) {
            record.push_current(SenderKeyState::generate(rng));
            store.store_sender_key(&self.group_id, &self.sender, &record)?;
        }
        let state = record.current().ok_or(SignalError::InvalidState("sender key record empty"))?;
        Ok(SenderKeyDistributionMessage::new(state.key_id(), state.chain().clone(), *state.signing_public()))
    }

    /// Replace our sender key with a fresh chain (for example after a member
    /// left). Older chains are kept so late messages still decrypt.
    pub fn rotate_sender_key<R: RngCore + CryptoRng>(
        &self,
        store: &mut dyn SenderKeyStore,
        rng: &mut R,
    ) -> Result<SenderKeyDistributionMessage> {
        let mut record = self.load(store)?;
        record.push_current(SenderKeyState::generate(rng));
        store.store_sender_key(&self.group_id, &self.sender, &record)?;
        self.create_distribution_message(store, rng)
    }

    /// Install the chain a member distributed to us.
    ///
    /// A repeated distribution of a chain we already hold at the same or a later
    /// iteration is ignored, so replaying an old one cannot roll the chain back.
    pub fn process_distribution_message(&self, store: &mut dyn SenderKeyStore, msg: &SenderKeyDistributionMessage) -> Result<()> {
        let mut record = self.load(store)?;
        if let Some(existing) = record.state(msg.key_id()) {
            let same_chain = existing.signing_public() == msg.signing_public();
            if existing.can_sign() || (same_chain && existing.iteration() >= msg.iteration()) {
                return Ok(());
            }
        }
        record.push_current(SenderKeyState::from_distribution(msg.key_id(), msg.chain().clone(), *msg.signing_public()));
        store.store_sender_key(&self.group_id, &self.sender, &record)
    }

    /// Encrypt and sign `plaintext` with our chain (requires
    /// [`GroupSession::create_distribution_message`] to have run).
    pub fn encrypt<R: RngCore + CryptoRng>(
        &self,
        store: &mut dyn SenderKeyStore,
        plaintext: &[u8],
        rng: &mut R,
    ) -> Result<SenderKeyMessage> {
        let mut record = self.load(store)?;
        let key_id = match record.current() {
            Some(s) if s.can_sign() => s.key_id(),
            _ => return Err(SignalError::NoSenderKey),
        };
        let state = record.state_mut(key_id).ok_or(SignalError::NoSenderKey)?;
        let message_key = state.next_sending_key()?;
        let ciphertext = message_key.encrypt(plaintext)?;
        let body = SenderKeyMessage::signing_input(key_id, message_key.iteration(), &ciphertext);
        let signature = state.sign(&body, rng)?;
        let msg = SenderKeyMessage::from_signed_parts(key_id, message_key.iteration(), ciphertext, &signature);
        store.store_sender_key(&self.group_id, &self.sender, &record)?;
        Ok(msg)
    }

    /// Verify and decrypt a message from this session's sender.
    ///
    /// The signature is checked before the chain is touched, and the chain only
    /// advances when decryption succeeds.
    pub fn decrypt(&self, store: &mut dyn SenderKeyStore, msg: &SenderKeyMessage) -> Result<Vec<u8>> {
        let mut record = self.load(store)?;
        let state = record.state(msg.key_id()).ok_or(SignalError::NoSenderKey)?;
        msg.verify_signature(state.signing_public())?;
        let mut working = state.clone();
        let message_key = working.message_key_for(msg.iteration())?;
        let plaintext = message_key.decrypt(msg.ciphertext())?;
        *record.state_mut(msg.key_id()).ok_or(SignalError::NoSenderKey)? = working;
        store.store_sender_key(&self.group_id, &self.sender, &record)?;
        Ok(plaintext)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sender_key::{MAX_FUTURE_ITERATIONS, MAX_STATES};
    use crate::store::InMemorySenderKeyStore;
    use rand::rngs::OsRng;

    const GROUP: &str = "120363000000000000@g.us";

    struct Member {
        addr: ProtocolAddress,
        store: InMemorySenderKeyStore,
    }

    impl Member {
        fn new(name: &str) -> Self {
            Self { addr: ProtocolAddress::new(name, 1), store: InMemorySenderKeyStore::default() }
        }
        fn own(&self) -> GroupSession {
            GroupSession::new(GROUP, self.addr.clone())
        }
        fn skdm(&mut self) -> SenderKeyDistributionMessage {
            let s = self.own();
            s.create_distribution_message(&mut self.store, &mut OsRng).unwrap()
        }
        fn send(&mut self, text: &str) -> SenderKeyMessage {
            let s = self.own();
            s.encrypt(&mut self.store, text.as_bytes(), &mut OsRng).unwrap()
        }
        fn learn(&mut self, from: &Member, skdm: &SenderKeyDistributionMessage) {
            GroupSession::new(GROUP, from.addr.clone()).process_distribution_message(&mut self.store, skdm).unwrap();
        }
        fn read(&mut self, from: &Member, msg: &SenderKeyMessage) -> Result<Vec<u8>> {
            GroupSession::new(GROUP, from.addr.clone()).decrypt(&mut self.store, msg)
        }
    }

    /// `n` members, everyone knows everyone's chain.
    fn group(n: usize) -> Vec<Member> {
        let mut m: Vec<Member> = (0..n).map(|i| Member::new(&format!("10{i}"))).collect();
        let skdms: Vec<_> = m.iter_mut().map(Member::skdm).collect();
        for i in 0..n {
            for j in 0..n {
                if i != j {
                    let from = Member { addr: m[j].addr.clone(), store: InMemorySenderKeyStore::default() };
                    m[i].learn(&from, &skdms[j]);
                }
            }
        }
        m
    }

    fn pair() -> (Member, Member) {
        let mut v = group(2);
        let b = v.pop().unwrap();
        (v.pop().unwrap(), b)
    }

    #[test]
    fn multi_member_group_everyone_reads_everyone() {
        let mut m = group(4);
        for sender in 0..4 {
            let msg = m[sender].send(&format!("hello from {sender}"));
            let from = Member { addr: m[sender].addr.clone(), store: InMemorySenderKeyStore::default() };
            for reader in (0..4).filter(|r| *r != sender) {
                assert_eq!(m[reader].read(&from, &msg).unwrap(), format!("hello from {sender}").as_bytes());
            }
        }
    }

    #[test]
    fn many_messages_in_order() {
        let (mut a, mut b) = pair();
        for i in 0..50 {
            let msg = a.send(&format!("m{i}"));
            assert_eq!(msg.iteration(), i);
            assert_eq!(b.read(&a, &msg).unwrap(), format!("m{i}").as_bytes());
        }
    }

    #[test]
    fn out_of_order_and_skipped_iterations_within_bounds() {
        let (mut a, mut b) = pair();
        let msgs: Vec<_> = (0..10).map(|i| a.send(&format!("m{i}"))).collect();
        for i in [9usize, 3, 0, 5, 1, 8, 2, 7, 4, 6] {
            assert_eq!(b.read(&a, &msgs[i]).unwrap(), format!("m{i}").as_bytes());
        }
        // each is consumed exactly once
        assert_eq!(b.read(&a, &msgs[4]), Err(SignalError::DuplicateMessage));
        // a message skipped forever does not block the chain
        let later: Vec<_> = (0..5).map(|i| a.send(&format!("n{i}"))).collect();
        assert_eq!(b.read(&a, &later[4]).unwrap(), b"n4");
    }

    #[test]
    fn jump_beyond_bounds_is_rejected_without_desync() {
        let (mut a, mut b) = pair();
        let first = a.send("first");
        for _ in 0..MAX_FUTURE_ITERATIONS {
            a.send("skipped");
        }
        let far = a.send("far"); // iteration MAX_FUTURE_ITERATIONS + 1
        assert_eq!(b.read(&a, &far), Err(SignalError::TooFarAhead));
        assert_eq!(b.read(&a, &first).unwrap(), b"first");
        // after the chain moved on, the same jump is within range of the next message
        assert_eq!(b.read(&a, &far).unwrap(), b"far");
    }

    #[test]
    fn tampering_with_any_byte_is_rejected_and_harmless() {
        let (mut a, mut b) = pair();
        let msg = a.send("secret");
        let bytes = msg.serialized().to_vec();
        for i in 0..bytes.len() {
            let mut t = bytes.clone();
            t[i] ^= 0x80;
            let res = SenderKeyMessage::deserialize(&t).and_then(|m| b.read(&a, &m));
            assert!(res.is_err(), "flip at {i} accepted");
        }
        assert_eq!(b.read(&a, &msg).unwrap(), b"secret", "forgeries did not desync the chain");
    }

    #[test]
    fn signature_by_another_key_is_rejected() {
        let mut m = group(3);
        // member 2 signs a message but claims member 0's chain id
        let forged = {
            let mut rec = m[2].store.load_sender_key(GROUP, &m[2].addr).unwrap().unwrap();
            let id0 = m[1]
                .store
                .load_sender_key(GROUP, &m[0].addr)
                .unwrap()
                .unwrap()
                .current()
                .unwrap()
                .key_id();
            let own = rec.current().unwrap().clone();
            let st = rec.state_mut(own.key_id()).unwrap();
            let key = st.next_sending_key().unwrap();
            let ct = key.encrypt(b"forged").unwrap();
            let body = SenderKeyMessage::signing_input(id0, key.iteration(), &ct);
            let sig = st.sign(&body, &mut OsRng).unwrap();
            SenderKeyMessage::from_signed_parts(id0, key.iteration(), ct, &sig)
        };
        let zero = Member { addr: m[0].addr.clone(), store: InMemorySenderKeyStore::default() };
        assert_eq!(m[1].read(&zero, &forged), Err(SignalError::InvalidSignature));
    }

    #[test]
    fn wrong_group_or_wrong_sender_cannot_decrypt() {
        let mut m = group(3);
        let msg = m[0].send("for group");
        let zero = Member { addr: m[0].addr.clone(), store: InMemorySenderKeyStore::default() };
        let one = Member { addr: m[1].addr.clone(), store: InMemorySenderKeyStore::default() };
        // wrong group
        let other = GroupSession::new("other@g.us", zero.addr.clone());
        assert_eq!(other.decrypt(&mut m[2].store, &msg), Err(SignalError::NoSenderKey));
        // wrong sender: member 1's chain exists but has another key id
        assert_eq!(m[2].read(&one, &msg), Err(SignalError::NoSenderKey));
        // unknown sender
        let stranger = Member::new("999");
        assert_eq!(m[2].read(&stranger, &msg), Err(SignalError::NoSenderKey));
        // the right pairing still works afterwards
        assert_eq!(m[2].read(&zero, &msg).unwrap(), b"for group");
    }

    #[test]
    fn cannot_send_without_own_sender_key_or_on_a_remote_chain() {
        let (a, mut b) = pair();
        let s = GroupSession::new("fresh@g.us", b.addr.clone());
        assert_eq!(s.encrypt(&mut b.store, b"x", &mut OsRng), Err(SignalError::NoSenderKey));
        // member b holds a's chain receive-only
        let remote = GroupSession::new(GROUP, a.addr.clone());
        assert_eq!(remote.encrypt(&mut b.store, b"x", &mut OsRng), Err(SignalError::NoSenderKey));
    }

    #[test]
    fn valid_signature_with_bad_ciphertext_does_not_advance_the_chain() {
        let (mut a, mut b) = pair();
        let good = a.send("real");
        // Craft a correctly signed message for the same iteration with a ciphertext
        // that is not a whole number of AES blocks.
        let crafted = {
            let mut rec = a.store.load_sender_key(GROUP, &a.addr).unwrap().unwrap();
            let id = rec.current().unwrap().key_id();
            let mut st = rec.state_mut(id).unwrap().clone();
            let body = SenderKeyMessage::signing_input(id, good.iteration(), &[1, 2, 3, 4, 5]);
            let sig = st.sign(&body, &mut OsRng).unwrap();
            let _ = st.next_sending_key();
            SenderKeyMessage::from_signed_parts(id, good.iteration(), vec![1, 2, 3, 4, 5], &sig)
        };
        assert_eq!(b.read(&a, &crafted), Err(SignalError::DecryptionFailed));
        assert_eq!(b.read(&a, &good).unwrap(), b"real");
    }

    #[test]
    fn replayed_distribution_does_not_roll_back_the_chain() {
        let (mut a, mut b) = pair();
        let old_skdm = a.skdm(); // iteration 0
        let m0 = a.send("zero");
        let m1 = a.send("one");
        assert_eq!(b.read(&a, &m0).unwrap(), b"zero");
        b.learn(&a, &old_skdm); // replay: ignored
        assert_eq!(b.read(&a, &m0), Err(SignalError::DuplicateMessage), "no replay of consumed keys");
        assert_eq!(b.read(&a, &m1).unwrap(), b"one");
        // a distribution made later (iteration 2) is a no-op for a receiver already there
        let later = a.skdm();
        assert_eq!(later.iteration(), 2);
        b.learn(&a, &later);
        let m2 = a.send("two");
        assert_eq!(b.read(&a, &m2).unwrap(), b"two");
    }

    #[test]
    fn late_joiner_starts_at_the_current_iteration() {
        let (mut a, _b) = pair();
        let early = a.send("before join");
        let mut c = Member::new("200");
        let skdm = a.skdm();
        assert_eq!(skdm.iteration(), 1);
        c.learn(&a, &skdm);
        assert_eq!(c.read(&a, &early), Err(SignalError::DuplicateMessage));
        let next = a.send("after join");
        assert_eq!(c.read(&a, &next).unwrap(), b"after join");
    }

    #[test]
    fn rotation_keeps_late_messages_from_the_old_chain_readable() {
        let (mut a, mut b) = pair();
        let old = a.send("old chain");
        let s = a.own();
        let new_skdm = s.rotate_sender_key(&mut a.store, &mut OsRng).unwrap();
        b.learn(&a, &new_skdm);
        let new = a.send("new chain");
        assert_ne!(old.key_id(), new.key_id());
        assert_eq!(b.read(&a, &new).unwrap(), b"new chain");
        assert_eq!(b.read(&a, &old).unwrap(), b"old chain");
        // the sender still reports the rotated chain
        assert_eq!(a.skdm().key_id(), new_skdm.key_id());
    }

    #[test]
    fn old_chains_are_bounded() {
        let (mut a, mut b) = pair();
        let first = a.send("first");
        let s = a.own();
        for _ in 0..MAX_STATES {
            let skdm = s.rotate_sender_key(&mut a.store, &mut OsRng).unwrap();
            b.learn(&a, &skdm);
        }
        assert_eq!(b.read(&a, &first), Err(SignalError::NoSenderKey));
    }

    #[test]
    fn persistence_round_trip_mid_conversation() {
        let (mut a, mut b) = pair();
        let m0 = a.send("zero");
        let m2 = {
            let _m1 = a.send("one");
            a.send("two")
        };
        assert_eq!(b.read(&a, &m2).unwrap(), b"two"); // leaves iterations 0 and 1 skipped
        // Persist both sides and restore into brand new stores.
        let mut a2 = Member::new("100");
        a2.store.import(GROUP, a.addr.clone(), a.store.export(GROUP, &a.addr).unwrap());
        let mut b2 = Member { addr: b.addr.clone(), store: InMemorySenderKeyStore::default() };
        b2.store.import(GROUP, a.addr.clone(), b.store.export(GROUP, &a.addr).unwrap());
        // restored sender continues its chain; restored receiver still holds the skipped key
        let m3 = a2.send("three");
        assert_eq!(m3.iteration(), 3);
        assert_eq!(b2.read(&a, &m3).unwrap(), b"three");
        assert_eq!(b2.read(&a, &m0).unwrap(), b"zero");
        assert_eq!(b2.read(&a, &m0), Err(SignalError::DuplicateMessage));
        // the secrets are in the export, so it is not plain-text-free, but it is not empty
        assert!(!b.store.export(GROUP, &a.addr).unwrap().is_empty());
    }

    #[test]
    fn corrupt_persisted_state_is_an_error() {
        let (a, mut b) = pair();
        b.store.import(GROUP, a.addr.clone(), b"{not json".to_vec());
        let s = GroupSession::new(GROUP, a.addr.clone());
        let skdm = SenderKeyDistributionMessage::new(
            1,
            crate::sender_key::SenderChainKey::new([0; 32], 0),
            *crate::keys::KeyPair::generate(&mut OsRng).public(),
        );
        assert!(matches!(s.process_distribution_message(&mut b.store, &skdm), Err(SignalError::Serialization(_))));
    }

    #[test]
    fn full_wire_round_trip_through_bytes() {
        let mut a = Member::new("100");
        let mut b = Member::new("101");
        let skdm_bytes = a.skdm().serialize();
        b.learn(&a, &SenderKeyDistributionMessage::deserialize(&skdm_bytes).unwrap());
        let wire = a.send("over the wire").serialized().to_vec();
        let msg = SenderKeyMessage::deserialize(&wire).unwrap();
        assert_eq!(b.read(&a, &msg).unwrap(), b"over the wire");
    }
}
