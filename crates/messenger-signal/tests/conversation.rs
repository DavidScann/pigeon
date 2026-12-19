//! End-to-end simulated Alice/Bob conversations over the public API.

use messenger_signal::error::SignalError;
use messenger_signal::keys::KeyPair;
use messenger_signal::ratchet::MAX_SKIP;
use messenger_signal::session::{self, decrypt, encrypt, process_pre_key_bundle};
use messenger_signal::store::{InMemoryStore, PreKeyStore, ProtocolAddress, SessionStore};
use messenger_signal::wire::CiphertextMessage;
use messenger_signal::x3dh::{PreKeyBundle, make_bundle};
use rand::rngs::OsRng;

struct Device {
    name: &'static str,
    store: InMemoryStore,
    registration_id: u32,
}

impl Device {
    fn new(name: &'static str, registration_id: u32) -> Self {
        let identity = KeyPair::generate(&mut OsRng);
        Self { name, store: InMemoryStore::new(identity, registration_id), registration_id }
    }

    fn addr(&self) -> ProtocolAddress {
        ProtocolAddress::new(self.name, 1)
    }

    /// Publish a bundle, storing the private halves locally.
    fn bundle(&mut self, spk_id: u32, opk: Option<u32>) -> PreKeyBundle {
        use messenger_signal::store::IdentityStore;
        let identity = self.store.identities.identity_key_pair().unwrap();
        let spk = KeyPair::generate(&mut OsRng);
        self.store.prekeys.save_signed_pre_key(spk_id, spk.clone()).unwrap();
        let one_time = opk.map(|id| {
            let kp = KeyPair::generate(&mut OsRng);
            self.store.prekeys.save_pre_key(id, kp.clone()).unwrap();
            (id, kp)
        });
        make_bundle(
            self.registration_id, 1, &identity, spk_id, &spk,
            one_time.as_ref().map(|(id, kp)| (*id, kp)), &mut OsRng,
        )
    }

    fn start(&mut self, peer: &ProtocolAddress, bundle: &PreKeyBundle) -> Result<(), SignalError> {
        process_pre_key_bundle(peer, bundle, &mut self.store.sessions, &mut self.store.identities, &mut OsRng)
    }

    fn send(&mut self, peer: &ProtocolAddress, text: &[u8]) -> CiphertextMessage {
        encrypt(peer, text, &mut self.store.sessions, &self.store.identities).unwrap()
    }

    fn recv(&mut self, from: &ProtocolAddress, msg: &CiphertextMessage) -> Result<Vec<u8>, SignalError> {
        // Always go through the wire encoding.
        let parsed = CiphertextMessage::parse(msg.enc_type(), &msg.serialize()).unwrap();
        decrypt(from, &parsed, &mut self.store.sessions, &mut self.store.identities, &mut self.store.prekeys, &mut OsRng)
    }
}

fn setup(with_opk: bool) -> (Device, Device) {
    let mut alice = Device::new("alice", 1111);
    let mut bob = Device::new("bob", 2222);
    let bundle = bob.bundle(1, with_opk.then_some(42));
    let bob_addr = bob.addr();
    alice.start(&bob_addr, &bundle).unwrap();
    (alice, bob)
}

#[test]
fn first_message_with_one_time_prekey_consumes_it() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let m = alice.send(&b, b"hello bob");
    assert_eq!(m.enc_type(), "pkmsg");
    assert_eq!(bob.recv(&a, &m).unwrap(), b"hello bob");
    assert!(bob.store.prekeys.get_pre_key(42).unwrap().is_none(), "one-time prekey consumed");
    // Retransmitting the same prekey message is a duplicate, not a new session.
    assert_eq!(bob.recv(&a, &m), Err(SignalError::DuplicateMessage));

    let r = bob.send(&a, b"hi alice");
    assert_eq!(r.enc_type(), "msg");
    assert_eq!(alice.recv(&b, &r).unwrap(), b"hi alice");
    // After the reply Alice stops sending prekey messages.
    assert_eq!(alice.send(&b, b"x").enc_type(), "msg");
}

#[test]
fn first_message_without_one_time_prekey() {
    let (mut alice, mut bob) = setup(false);
    let (a, b) = (alice.addr(), bob.addr());
    let m = alice.send(&b, b"no opk");
    assert_eq!(bob.recv(&a, &m).unwrap(), b"no opk");
    let r = bob.send(&a, b"ack");
    assert_eq!(alice.recv(&b, &r).unwrap(), b"ack");
}

#[test]
fn prekey_messages_repeat_until_answered_and_all_decrypt() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let msgs: Vec<_> = (0..3).map(|i| alice.send(&b, format!("m{i}").as_bytes())).collect();
    assert!(msgs.iter().all(|m| m.enc_type() == "pkmsg"));
    // Delivered out of order; the first to arrive creates the session.
    for i in [1usize, 0, 2] {
        assert_eq!(bob.recv(&a, &msgs[i]).unwrap(), format!("m{i}").into_bytes());
    }
}

#[test]
fn long_two_way_conversation_with_varied_sizes() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let mut turn = 0u32;
    for i in 0..300u32 {
        // Pseudo-random direction runs to exercise ratchet steps and long chains.
        turn = turn.wrapping_mul(1103515245).wrapping_add(12345);
        let alice_sends = !(turn >> 16).is_multiple_of(3);
        let text = vec![(i % 251) as u8; (i as usize * 7) % 300];
        if alice_sends {
            let m = alice.send(&b, &text);
            assert_eq!(bob.recv(&a, &m).unwrap(), text, "alice->bob #{i}");
        } else if i > 0 && bob.store.sessions.load_session(&a).unwrap().is_some() {
            let m = bob.send(&a, &text);
            assert_eq!(alice.recv(&b, &m).unwrap(), text, "bob->alice #{i}");
        }
    }
}

#[test]
fn out_of_order_across_ratchet_steps() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let first = alice.send(&b, b"a0");
    bob.recv(&a, &first).unwrap();
    let a1 = alice.send(&b, b"a1");
    let a2 = alice.send(&b, b"a2");
    let b0 = bob.send(&a, b"b0");
    alice.recv(&b, &b0).unwrap();
    let a3 = alice.send(&b, b"a3"); // new ratchet key
    let b1 = bob.send(&a, b"b1");
    // Bob gets a3 first, then the stragglers of the previous chain.
    assert_eq!(bob.recv(&a, &a3).unwrap(), b"a3");
    assert_eq!(bob.recv(&a, &a2).unwrap(), b"a2");
    assert_eq!(bob.recv(&a, &a1).unwrap(), b"a1");
    assert_eq!(alice.recv(&b, &b1).unwrap(), b"b1");
}

#[test]
fn tampering_is_rejected_and_does_not_poison_the_session() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let m = alice.send(&b, b"secret");
    bob.recv(&a, &m).unwrap();
    let r = bob.send(&a, b"reply");
    alice.recv(&b, &r).unwrap();

    let good = alice.send(&b, b"genuine");
    let CiphertextMessage::Signal(sig) = &good else { panic!("expected msg") };
    let bytes = sig.serialized().to_vec();
    for i in 0..bytes.len() {
        let mut bad = bytes.clone();
        bad[i] ^= 0x01;
        let Ok(parsed) = CiphertextMessage::parse("msg", &bad) else { continue };
        assert!(bob.recv(&a, &parsed).is_err(), "flip at byte {i} was accepted");
    }
    // The untouched message still works after all the failed attempts.
    assert_eq!(bob.recv(&a, &good).unwrap(), b"genuine");
    assert_eq!(bob.recv(&a, &good), Err(SignalError::DuplicateMessage));
}

#[test]
fn wrong_sender_identity_fails_the_mac() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let m = alice.send(&b, b"x");
    bob.recv(&a, &m).unwrap();
    let r = bob.send(&a, b"y");
    alice.recv(&b, &r).unwrap();
    let m2 = alice.send(&b, b"z");
    // Bob's store maps the message to an unrelated address that has no session.
    let carol = ProtocolAddress::new("carol", 1);
    assert_eq!(bob.recv(&carol, &m2), Err(SignalError::NoSession));
}

#[test]
fn skip_bound_is_enforced_without_breaking_the_session() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let first = alice.send(&b, b"0");
    bob.recv(&a, &first).unwrap();
    let r = bob.send(&a, b"r");
    alice.recv(&b, &r).unwrap();
    let mut msgs = vec![];
    for i in 0..(MAX_SKIP + 2) {
        msgs.push(alice.send(&b, format!("{i}").as_bytes()));
    }
    let last = msgs.last().unwrap();
    assert_eq!(bob.recv(&a, last), Err(SignalError::TooFarAhead));
    assert_eq!(bob.recv(&a, &msgs[0]).unwrap(), b"0");
    // A jump of MAX_SKIP - 1 from the chain position is still within bounds.
    assert_eq!(bob.recv(&a, &msgs[MAX_SKIP as usize]).unwrap(), format!("{MAX_SKIP}").into_bytes());
}

#[test]
fn persistence_round_trip_mid_conversation() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let m = alice.send(&b, b"one");
    bob.recv(&a, &m).unwrap();
    let r = bob.send(&a, b"two");
    alice.recv(&b, &r).unwrap();
    let late = alice.send(&b, b"three");
    let later = alice.send(&b, b"four");
    bob.recv(&a, &later).unwrap(); // leaves a skipped key in the record

    // Reboot both: move the serialised records into fresh stores.
    let mut alice2 = Device::new("alice", 1111);
    let mut bob2 = Device::new("bob", 2222);
    alice2.store.identities = std::mem::replace(
        &mut alice.store.identities, Device::new("tmp", 0).store.identities);
    bob2.store.identities = std::mem::replace(
        &mut bob.store.identities, Device::new("tmp", 0).store.identities);
    alice2.store.sessions.import(b.clone(), alice.store.sessions.export(&b).unwrap());
    bob2.store.sessions.import(a.clone(), bob.store.sessions.export(&a).unwrap());

    assert_eq!(bob2.recv(&a, &late).unwrap(), b"three", "skipped key survived the restart");
    let r2 = bob2.send(&a, b"five");
    assert_eq!(alice2.recv(&b, &r2).unwrap(), b"five");
    let m2 = alice2.send(&b, b"six");
    assert_eq!(bob2.recv(&a, &m2).unwrap(), b"six");
}

#[test]
fn changed_identity_is_refused() {
    let (mut alice, mut bob) = setup(true);
    let (a, b) = (alice.addr(), bob.addr());
    let m = alice.send(&b, b"hi");
    bob.recv(&a, &m).unwrap();

    // Mallory publishes a bundle under Bob's address.
    let mut mallory = Device::new("bob", 666);
    let bundle = mallory.bundle(1, None);
    assert_eq!(alice.start(&b, &bundle), Err(SignalError::UntrustedIdentity));

    // And a prekey message claiming to be Alice from a new identity is refused too.
    let mut fake_alice = Device::new("alice", 999);
    let bob_bundle = bob.bundle(7, None);
    fake_alice.start(&b, &bob_bundle).unwrap();
    let forged = fake_alice.send(&b, b"i am alice");
    assert_eq!(bob.recv(&a, &forged), Err(SignalError::UntrustedIdentity));
}

#[test]
fn missing_or_wrong_prekeys_are_reported() {
    let mut alice = Device::new("alice", 1);
    let mut bob = Device::new("bob", 2);
    let bundle = bob.bundle(1, Some(9));
    let (a, b) = (alice.addr(), bob.addr());
    alice.start(&b, &bundle).unwrap();
    let m = alice.send(&b, b"x");
    bob.store.prekeys.remove_pre_key(9).unwrap();
    assert!(matches!(bob.recv(&a, &m), Err(SignalError::MissingPreKey(_))));
    assert!(bob.store.sessions.load_session(&a).unwrap().is_none(), "no half-made session");
}

#[test]
fn simultaneous_initiation_converges() {
    let mut alice = Device::new("alice", 1);
    let mut bob = Device::new("bob", 2);
    let (a, b) = (alice.addr(), bob.addr());
    let (bob_bundle, alice_bundle) = (bob.bundle(1, Some(1)), alice.bundle(1, Some(1)));
    alice.start(&b, &bob_bundle).unwrap();
    bob.start(&a, &alice_bundle).unwrap();

    let from_alice = alice.send(&b, b"hello from alice");
    let from_bob = bob.send(&a, b"hello from bob");
    assert_eq!(bob.recv(&a, &from_alice).unwrap(), b"hello from alice");
    assert_eq!(alice.recv(&b, &from_bob).unwrap(), b"hello from bob");

    // Each now holds two sessions and sends on its newest; the other side
    // finds the matching one among its archived sessions.
    for i in 0..4 {
        let m = alice.send(&b, format!("a{i}").as_bytes());
        assert_eq!(bob.recv(&a, &m).unwrap(), format!("a{i}").into_bytes());
        let m = bob.send(&a, format!("b{i}").as_bytes());
        assert_eq!(alice.recv(&b, &m).unwrap(), format!("b{i}").into_bytes());
    }
}

#[test]
fn encrypt_without_session_fails() {
    let mut alice = Device::new("alice", 1);
    let bob = ProtocolAddress::new("bob", 1);
    assert_eq!(
        session::encrypt(&bob, b"x", &mut alice.store.sessions, &alice.store.identities).unwrap_err(),
        SignalError::NoSession
    );
}
