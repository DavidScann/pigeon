//! Test-only sealer and tests. It writes what a client of the stated design would write, with
//! every label spelled out here again rather than taken from the code under test. A round trip
//! through it shows that the two agree with each other, not that either agrees with Messenger.

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use messenger_protocol::e2ee_message::common::{MessageKey, MessageText};
use messenger_protocol::e2ee_message::wire::Writer;
use messenger_protocol::e2ee_message::{
    Content, Edit, Reaction, Revoke, encode_edit_application, encode_reaction_application,
    encode_revoke_application, encode_text_application,
};
use messenger_signal::kdf::hkdf_sha256;
use messenger_signal::{KeyPair, PublicKey};
use rand::rngs::StdRng;
use rand::{Rng, RngCore, SeedableRng};

use crate::envelope::{self, hchacha20};
use crate::*;

const OWNER: &str = "100000000000001";
const FRIEND: &str = "100000000000002";
const CODE: &str = "20ACDEFHJKLMNPQRSTUVWXYZ0123456789ACDEFH";

fn rng() -> StdRng {
    StdRng::seed_from_u64(0x4d45_5353)
}

fn random<const N: usize>(rng: &mut StdRng) -> [u8; N] {
    let mut bytes = [0; N];
    rng.fill_bytes(&mut bytes);
    bytes
}

fn b64(bytes: impl AsRef<[u8]>) -> String {
    STANDARD.encode(bytes)
}

fn derive<const N: usize>(salt: Option<&[u8]>, ikm: &[u8], info: &str) -> [u8; N] {
    let mut out = [0; N];
    hkdf_sha256(salt, ikm, info.as_bytes(), &mut out).unwrap();
    out
}

fn gcm(key: &[u8; 32], nonce: &[u8], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    Aes256Gcm::new(key.into()).encrypt(Nonce::from_slice(nonce), Payload { msg: plain, aad }).unwrap()
}

/// PADMÉ with the paper's floor of ten bytes.
fn padded_len(len: usize) -> usize {
    if len <= 10 {
        return 10;
    }
    let exponent = len.ilog2();
    let bits = exponent.ilog2() + 1;
    let mask = (1usize << (exponent - bits)) - 1;
    (len + mask) & !mask
}

/// `nonce(28) ‖ AES-GCM` over exactly `plain`.
fn seal_raw(rng: &mut StdRng, key: &[u8; 32], aad: &[u8], plain: &[u8]) -> Vec<u8> {
    let nonce = random::<28>(rng);
    let subkey = hchacha20(key, nonce[..16].try_into().unwrap());
    [&nonce[..], &gcm(&subkey, &nonce[16..], aad, plain)].concat()
}

fn seal(rng: &mut StdRng, key: &[u8; 32], aad: &str, data: &[u8]) -> Vec<u8> {
    let mut plain = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    plain.extend_from_slice(data);
    plain.resize(4 + padded_len(data.len()), 0);
    seal_raw(rng, key, aad.as_bytes(), &plain)
}

#[derive(Clone, Copy, PartialEq)]
enum Reading {
    Paper,
    PublicClient,
}

fn seal_public(
    rng: &mut StdRng,
    recipient: &PublicKey,
    sender: &KeyPair,
    psk: &[u8; 32],
    aad: &str,
    plain: &[u8],
    reading: Reading,
) -> Vec<u8> {
    let ephemeral = KeyPair::generate(rng);
    let secrets = [
        *sender.agree(recipient).unwrap().expose(),
        *ephemeral.agree(recipient).unwrap().expose(),
    ]
    .concat();
    let info = [&[1][..], sender.public().raw(), recipient.raw(), ephemeral.public().raw(), aad.as_bytes()].concat();
    let mut key = [0; 32];
    hkdf_sha256(Some(psk), &secrets, &info, &mut key).unwrap();
    let authenticated = if reading == Reading::Paper { aad.as_bytes() } else { &info };
    [&[1][..], ephemeral.public().raw(), &gcm(&key, &[0; 12], authenticated, plain)].concat()
}

struct Secrets {
    anon_id: Vec<u8>,
    root: Vec<u8>,
    storage: Vec<u8>,
    mailbox: Vec<u8>,
    ocmf: Vec<u8>,
}

impl Secrets {
    fn borrowed(&self) -> EncryptedSecrets<'_> {
        EncryptedSecrets {
            epoch_anon_id: &self.anon_id,
            epoch_root_key: &self.root,
            epoch_storage_private_key: &self.storage,
            mailbox_root_key: &self.mailbox,
            ocmf_client_state: &self.ocmf,
        }
    }
}

struct Backward {
    from: String,
    to: String,
    anon_id: Vec<u8>,
    root: Vec<u8>,
    from_print: String,
    print: String,
}

impl Backward {
    fn step(&self) -> OlderEpoch<'_> {
        OlderEpoch {
            from_epoch_id: &self.from,
            epoch_id: &self.to,
            encrypted_anon_id: &self.anon_id,
            encrypted_root_key: &self.root,
            from_root_fingerprint: Some(&self.from_print),
            root_fingerprint: Some(&self.print),
        }
    }
}

struct Forward {
    from: String,
    to: String,
    sequence: u64,
    sender: [u8; 32],
    entropy: Vec<u8>,
    psk_print: String,
    from_print: String,
    print: String,
}

impl Forward {
    fn step(&self) -> NewerEpoch<'_> {
        NewerEpoch {
            from_epoch_id: &self.from,
            epoch_id: &self.to,
            sequence: self.sequence,
            sender_auth_public: &self.sender,
            encrypted_entropy: &self.entropy,
            psk_fingerprint: Some(&self.psk_print),
            from_root_fingerprint: Some(&self.from_print),
            root_fingerprint: Some(&self.print),
        }
    }
}

/// An account's epochs `0..count`, with a virtual device made at epoch `at`.
struct Account {
    rng: StdRng,
    roots: Vec<[u8; 32]>,
    at: usize,
    key: RecoveryKey,
    secrets: Secrets,
    older: Vec<Backward>,
    newer: Vec<Forward>,
}

fn id(n: usize) -> String {
    format!("epoch-{n}")
}

fn root_print(root: &[u8; 32]) -> String {
    b64(derive::<18>(None, root, "meb/debug/fingerprint/MEBEpochRootKey"))
}

impl Account {
    fn new(count: usize, at: usize, reading: Reading) -> Self {
        let mut rng = rng();
        let storage = KeyPair::generate(&mut rng);
        let mut roots = vec![random::<32>(&mut rng)];
        let mut newer = Vec::new();
        for n in 1..count {
            let previous = roots[n - 1];
            let chaining: [u8; 64] = derive(None, &previous, &format!("epoch_chaining_{}_{}", n - 1, id(n - 1)));
            let psk: [u8; 32] = chaining[32..].try_into().unwrap();
            let entropy = random::<32>(&mut rng);
            let root: [u8; 32] = derive(Some(&chaining[..32]), &entropy, "epoch_root_key");
            if n > at {
                let sender = KeyPair::generate(&mut rng);
                let aad = format!("epoch__{n}");
                newer.push(Forward {
                    from: id(n - 1),
                    to: id(n),
                    sequence: n as u64,
                    sender: *sender.public().raw(),
                    entropy: seal_public(&mut rng, storage.public(), &sender, &psk, &aad, &entropy, reading),
                    psk_print: b64(derive::<18>(None, &psk, "meb/debug/fingerprint/MEBCryptoPreSharedKey")),
                    from_print: root_print(&previous),
                    print: root_print(&root),
                });
            }
            roots.push(root);
        }
        let older = (0..at)
            .rev()
            .map(|n| {
                let from = roots[n + 1];
                let key: [u8; 32] = derive(None, &from, &format!("epoch_data_storage_{}", b64((n + 1).to_string())));
                Backward {
                    from: id(n + 1),
                    to: id(n),
                    anon_id: seal(&mut rng, &key, "epoch_data_metadata", b64(n.to_string()).as_bytes()),
                    root: seal(&mut rng, &key, "epoch_data_metadata", b64(roots[n]).as_bytes()),
                    from_print: root_print(&from),
                    print: root_print(&roots[n]),
                }
            })
            .collect();

        let key = RecoveryKey::derive(CODE, OWNER).unwrap();
        let mut secret = |name: &str, value: &[u8]| {
            seal(&mut rng, key.blob_key(), &format!("virtual_device:{name}"), b64(value).as_bytes())
        };
        let secrets = Secrets {
            anon_id: secret("epoch_anon_id", at.to_string().as_bytes()),
            root: secret("epoch_root_key", &roots[at]),
            storage: secret("epoch_storage_private_key", storage.private().raw()),
            mailbox: secret("mailbox_root_key", &[7; 32]),
            ocmf: secret("ocmf_client_state", &[9; 32]),
        };
        Self { rng, roots, at, key, secrets, older, newer }
    }

    fn device(&self) -> VirtualDevice {
        VirtualDevice::open(&self.key, &self.secrets.borrowed()).unwrap()
    }

    fn start(&self) -> Epochs {
        self.device().epochs(&id(self.at), Some(&root_print(&self.roots[self.at]))).unwrap()
    }

    fn walked(&self) -> Epochs {
        let (device, mut epochs) = (self.device(), self.start());
        for link in &self.older {
            epochs.add_older(&link.step()).unwrap();
        }
        for link in &self.newer {
            epochs.add_newer(&device, &link.step()).unwrap();
        }
        epochs
    }
}

/// A `BackupMessage`: metadata 1 {sender 1, message ID 2, time 3}, application 2.
fn backup(sender: &str, message_id: &str, time: u64, application: &[u8]) -> Vec<u8> {
    let mut metadata = Writer::new();
    metadata.string(1, sender).string(2, message_id).uint64(3, time);
    let mut out = Writer::new();
    out.message(1, &metadata).bytes(2, application);
    out.finish()
}

fn text(body: &str) -> Vec<u8> {
    encode_text_application(body, &[1; 32], None).unwrap()
}

fn target() -> MessageKey {
    MessageKey { id: Some("mid.parent".into()), ..MessageKey::default() }
}

fn reaction(emoji: &str) -> Vec<u8> {
    let value = Reaction { key: target(), emoji: emoji.into(), sender_timestamp_ms: None };
    encode_reaction_application(&value, &[1; 32]).unwrap()
}

fn edit(body: &str) -> Vec<u8> {
    let value = Edit { key: target(), new_text: MessageText::plain(body), timestamp_ms: None };
    encode_edit_application(&value, &[1; 32]).unwrap()
}

fn revoke() -> Vec<u8> {
    encode_revoke_application(&Revoke { key: target() }, &[1; 32]).unwrap()
}

/// A sealed stanza and what its record says.
#[derive(Clone)]
struct Sealed {
    epoch: usize,
    time: u64,
    version: EncryptionVersion,
    ciphertext: Vec<u8>,
    id: String,
}

impl Sealed {
    fn stanza(&self) -> Stanza<'_> {
        Stanza {
            epoch_id: &self.id,
            sequence: self.epoch as u64,
            version: self.version,
            timestamp_ms: self.time,
            ciphertext: &self.ciphertext,
        }
    }
}

fn message_key_of(root: &[u8; 32], epoch: usize, version: EncryptionVersion, thread: &str) -> [u8; 32] {
    let base = format!("message_key_in_epoch_{epoch}");
    match version {
        EncryptionVersion::V0 => derive(Some(thread.as_bytes()), root, &base),
        EncryptionVersion::V2 => derive(Some(thread.as_bytes()), root, &format!("{base}_cipher_version_2")),
        EncryptionVersion::V3 => derive(None, root, &format!("{base}_cipher_version_3_thread_{thread}")),
        EncryptionVersion::V4 => derive(None, root, &format!("{base}_cipher_version_4_thread_{thread}")),
    }
}

fn store(account: &mut Account, epoch: usize, version: EncryptionVersion, time: u64, plain: &[u8]) -> Sealed {
    let key = message_key_of(&account.roots[epoch], epoch, version, FRIEND);
    let ciphertext = seal(&mut account.rng, &key, &format!("message_thread_{FRIEND}"), plain);
    Sealed { epoch, time, version, ciphertext, id: id(epoch) }
}

fn from(account: &mut Account, sender: &str, time: u64, application: &[u8]) -> Sealed {
    store(account, 1, EncryptionVersion::V3, time, &backup(sender, &format!("mid.{time}"), time, application))
}

const CHAT: Thread<'static> = Thread { owner_id: OWNER, id: FRIEND, is_group: false };

fn read(epochs: &Epochs, message: &Sealed, supplements: &[Sealed]) -> Result<Message, Error> {
    let supplements: Vec<_> = supplements.iter().map(Sealed::stanza).collect();
    open_record(epochs, &CHAT, &Record { message: message.stanza(), supplements: &supplements })
}

fn plain(message: &Message) -> &str {
    message.content.as_ref().unwrap().plain_text().unwrap()
}

/// Every shorter prefix and every single changed bit.
fn damaged(bytes: &[u8]) -> impl Iterator<Item = Vec<u8>> + '_ {
    let cut = (0..bytes.len()).map(|n| bytes[..n].to_vec());
    let flipped = (0..bytes.len() * 8).map(|bit| {
        let mut copy = bytes.to_vec();
        copy[bit / 8] ^= 1 << (bit % 8);
        copy
    });
    cut.chain(flipped)
}

fn h(text: &str) -> Vec<u8> {
    messenger_signal::secret::hex_decode(text).unwrap()
}

// draft-irtf-cfrg-xchacha-03, section 2.2.1.
#[test]
fn hchacha20_published_vector() {
    let key: [u8; 32] = std::array::from_fn(|i| i as u8);
    let input: [u8; 16] = h("000000090000004a0000000031415927").try_into().unwrap();
    assert_eq!(
        hchacha20(&key, &input).to_vec(),
        h("82413b4227b27bfed30e42508a877d73a0f9e4d58a74a853c12ec41326d3ecdc")
    );
}

// McGrew and Viega, "The Galois/Counter Mode of Operation (GCM)", appendix B, test case 16
// (AES-256 with associated data), as submitted to NIST.
#[test]
fn aes_256_gcm_published_vector() {
    let key: [u8; 32] = h("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308").try_into().unwrap();
    let plain = h("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
    let aad = h("feedfacedeadbeeffeedfacedeadbeefabaddad2");
    let sealed = gcm(&key, &h("cafebabefacedbaddecaf888"), &aad, &plain);
    assert_eq!(
        sealed,
        h("522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f66276fc6ece0f4e1768cddf8853bb2d551b")
    );
}

// The check value in R27, section 4: the sender-backup salt. Nothing here uses it yet.
#[test]
fn known_value_from_the_facts_report() {
    use sha2::Digest;
    let salt = sha2::Sha256::digest(b"minos encrypted backup protocol\n");
    assert_eq!(salt[..4], [0x62, 0xb9, 0x88, 0x19]);
}

// The paper's own example of an encoded epoch number: 3 is "Mw==".
#[test]
fn name_keys_and_fingerprints_use_the_stated_labels() {
    let root = [3; 32];
    assert_eq!(
        *epoch::name_key(&root, "epoch_devices", 3).unwrap(),
        derive::<32>(None, &root, "epoch_devices_Mw==")
    );
    assert_eq!(epoch::fingerprint(&root, "MEBEpochRootKey").unwrap(), root_print(&root));
    assert_eq!(root_print(&root).len(), 24);
}

#[test]
fn envelopes_of_random_sizes_round_trip() {
    let mut rng = rng();
    for _ in 0..300 {
        let size = rng.gen_range(0..5000);
        let mut data = vec![0; size];
        rng.fill_bytes(&mut data);
        let key = random(&mut rng);
        let sealed = seal(&mut rng, &key, "context", &data);
        assert_eq!(*envelope::open(&key, b"context", &sealed).unwrap(), data, "{size}");
    }
}

#[test]
fn a_damaged_or_misplaced_envelope_does_not_open() {
    let mut rng = rng();
    let key = random(&mut rng);
    let sealed = seal(&mut rng, &key, "context", b"some stored bytes");
    for bad in damaged(&sealed) {
        assert!(envelope::open(&key, b"context", &bad).is_err());
    }
    assert_eq!(envelope::open(&key, b"other", &sealed).err(), Some(Error::Decrypt));
    assert_eq!(envelope::open(&[0; 32], b"context", &sealed).err(), Some(Error::Decrypt));
    assert_eq!(envelope::open(&key, b"context", &sealed[..43]).err(), Some(Error::Malformed));
    let long = vec![0; envelope::MAX_ENVELOPE + 1];
    assert_eq!(envelope::open(&key, b"context", &long).err(), Some(Error::Malformed));
    // Authentic, but the stated length runs past the end or is missing.
    for inner in [&[0, 0, 0, 2, 1][..], &[0xff, 0xff, 0xff, 0xff], &[0, 0]] {
        let sealed = seal_raw(&mut rng, &key, b"context", inner);
        assert_eq!(envelope::open(&key, b"context", &sealed).err(), Some(Error::Malformed), "{inner:?}");
    }
}

#[test]
fn the_entropy_envelope_opens_under_either_reading_and_no_other() {
    let mut rng = rng();
    let (storage, sender) = (KeyPair::generate(&mut rng), KeyPair::generate(&mut rng));
    let (psk, entropy) = (random(&mut rng), random::<32>(&mut rng));
    let open = |psk: &[u8; 32], sender: &[u8; 32], aad: &str, sealed: &[u8]| {
        envelope::open_entropy(storage.private(), sender, psk, aad.as_bytes(), sealed).map(|e| *e)
    };
    for reading in [Reading::Paper, Reading::PublicClient] {
        let sealed = seal_public(&mut rng, storage.public(), &sender, &psk, "epoch__4", &entropy, reading);
        let public = sender.public().raw();
        assert_eq!(open(&psk, public, "epoch__4", &sealed), Ok(entropy));
        for bad in damaged(&sealed) {
            assert!(open(&psk, public, "epoch__4", &bad).is_err());
        }
        assert_eq!(open(&[0; 32], public, "epoch__4", &sealed), Err(Error::Decrypt));
        assert_eq!(open(&psk, public, "epoch__5", &sealed), Err(Error::Decrypt));
        assert_eq!(open(&psk, storage.public().raw(), "epoch__4", &sealed), Err(Error::Decrypt));
        assert_eq!(open(&psk, &[0; 32], "epoch__4", &sealed), Err(Error::Decrypt), "low-order point");
    }
    let short = seal_public(&mut rng, storage.public(), &sender, &psk, "a", &[0; 31], Reading::Paper);
    assert_eq!(open(&psk, sender.public().raw(), "a", &short), Err(Error::Malformed));
}

#[test]
fn the_virtual_device_opens_only_its_own_secrets() {
    let account = Account::new(3, 2, Reading::Paper);
    let device = account.device();
    assert_eq!(device.epoch_sequence(), 2);
    assert_eq!((device.mailbox_root_key(), device.ocmf_client_state()), (&[7; 32][..], &[9; 32][..]));

    let open = |secrets: EncryptedSecrets<'_>| VirtualDevice::open(&account.key, &secrets).err();
    let base = &account.secrets;
    for good in [&base.anon_id, &base.root, &base.storage, &base.mailbox, &base.ocmf] {
        for bad in damaged(good) {
            let mut secrets = base.borrowed();
            if std::ptr::eq(good, &base.anon_id) {
                secrets.epoch_anon_id = &bad;
            } else if std::ptr::eq(good, &base.root) {
                secrets.epoch_root_key = &bad;
            } else if std::ptr::eq(good, &base.storage) {
                secrets.epoch_storage_private_key = &bad;
            } else if std::ptr::eq(good, &base.mailbox) {
                secrets.mailbox_root_key = &bad;
            } else {
                secrets.ocmf_client_state = &bad;
            }
            assert!(open(secrets).is_some());
        }
    }
    // The name of a secret is authenticated: one cannot stand in for another.
    let mut swapped = base.borrowed();
    swapped.epoch_root_key = &base.storage;
    assert_eq!(open(swapped), Some(Error::Decrypt));

    let wrong = RecoveryKey::derive(CODE, FRIEND).unwrap();
    assert_eq!(VirtualDevice::open(&wrong, &base.borrowed()).err(), Some(Error::Decrypt));
    assert_eq!(device.epochs(&id(2), Some("AAAA")).err(), Some(Error::Mismatch));
    assert_eq!(device.epochs("", None).err(), Some(Error::Malformed));
    assert_eq!(device.epochs(&"x".repeat(65), None).err(), Some(Error::Malformed));
}

#[test]
fn virtual_device_secrets_may_share_one_context_and_must_have_the_right_form() {
    let mut account = Account::new(1, 0, Reading::Paper);
    let key = *account.key.blob_key();
    let mut shared = |value: &[u8]| seal(&mut account.rng, &key, "secret_values_metadata", value);
    let (anon_id, storage) = (shared(b64("5").as_bytes()), shared(b64([1; 32]).as_bytes()));
    let short = shared(b64([1; 31]).as_bytes());
    let raw = shared(&[1; 32]);
    let padded = shared(b64("05").as_bytes());
    let mut secrets = account.secrets.borrowed();
    secrets.epoch_anon_id = &anon_id;
    secrets.epoch_root_key = &storage;
    assert_eq!(VirtualDevice::open(&account.key, &secrets).unwrap().epoch_sequence(), 5);
    for (bad, field) in [(&short, "root"), (&raw, "root"), (&padded, "anon")] {
        let mut secrets = account.secrets.borrowed();
        if field == "root" { secrets.epoch_root_key = bad } else { secrets.epoch_anon_id = bad }
        assert_eq!(VirtualDevice::open(&account.key, &secrets).err(), Some(Error::Malformed));
    }
}

#[test]
fn the_chain_walks_both_ways_to_every_epoch() {
    for reading in [Reading::Paper, Reading::PublicClient] {
        let account = Account::new(9, 4, reading);
        let epochs = account.walked();
        assert_eq!((epochs.oldest_sequence(), epochs.newest_sequence()), (0, 8));
        for (n, root) in account.roots.iter().enumerate() {
            assert_eq!(epochs.root(&id(n), n as u64), Ok(root));
        }
        assert_eq!(epochs.root(&id(3), 4), Err(Error::Mismatch));
        assert_eq!(epochs.root("epoch-9", 9), Err(Error::UnknownEpoch));
    }
}

#[test]
fn a_step_must_attach_move_by_one_and_name_a_new_epoch() {
    let account = Account::new(5, 2, Reading::Paper);
    let device = account.device();
    let (older, newer) = (&account.older, &account.newer);

    let mut epochs = account.start();
    // Not attached to the end of the chain.
    assert_eq!(epochs.add_older(&older[1].step()), Err(Error::Mismatch));
    assert_eq!(epochs.add_newer(&device, &newer[1].step()), Err(Error::Mismatch));
    // Numbers that do not move by one.
    for sequence in [2, 4, 0, u64::MAX] {
        let step = NewerEpoch { sequence, ..newer[0].step() };
        assert_eq!(epochs.add_newer(&device, &step), Err(Error::Mismatch), "{sequence}");
    }
    // An epoch already in the chain.
    let step = OlderEpoch { epoch_id: &older[0].from, ..older[0].step() };
    assert_eq!(epochs.add_older(&step), Err(Error::Mismatch));
    // Authentic older data that skips an epoch.
    let skipped = OlderEpoch {
        encrypted_anon_id: &older[1].anon_id,
        encrypted_root_key: &older[1].root,
        ..older[0].step()
    };
    assert_eq!(epochs.add_older(&skipped), Err(Error::Decrypt));
    assert_eq!((epochs.oldest_sequence(), epochs.newest_sequence()), (2, 2), "nothing was added");

    let mut epochs = account.walked();
    assert_eq!(epochs.add_older(&older[1].step()), Err(Error::Mismatch));
    let beyond = OlderEpoch { from_epoch_id: "epoch-0", epoch_id: "epoch-x", ..older[1].step() };
    let beyond = OlderEpoch { from_root_fingerprint: None, ..beyond };
    assert_eq!(epochs.add_older(&beyond), Err(Error::Mismatch), "nothing is older than epoch 0");
}

#[test]
fn older_data_stating_the_wrong_number_is_refused() {
    let account = Account::new(3, 2, Reading::Paper);
    let mut rng = rng();
    let key: [u8; 32] = derive(None, &account.roots[2], &format!("epoch_data_storage_{}", b64("2")));
    let root = seal(&mut rng, &key, "epoch_data_metadata", b64(account.roots[1]).as_bytes());
    for claimed in ["0", "2", "3"] {
        let anon_id = seal(&mut rng, &key, "epoch_data_metadata", b64(claimed).as_bytes());
        let step = OlderEpoch {
            encrypted_anon_id: &anon_id,
            encrypted_root_key: &root,
            root_fingerprint: None,
            ..account.older[0].step()
        };
        assert_eq!(account.start().add_older(&step), Err(Error::Mismatch), "{claimed}");
    }
}

#[test]
fn every_given_fingerprint_is_checked() {
    let account = Account::new(3, 1, Reading::Paper);
    let device = account.device();
    let wrong = root_print(&[0; 32]);
    let wrong = Some(wrong.as_str());
    let older = &account.older[0];
    for step in [
        OlderEpoch { from_root_fingerprint: wrong, ..older.step() },
        OlderEpoch { root_fingerprint: wrong, ..older.step() },
        OlderEpoch { root_fingerprint: Some(""), ..older.step() },
    ] {
        assert_eq!(account.start().add_older(&step), Err(Error::Mismatch));
    }
    let newer = &account.newer[0];
    for step in [
        NewerEpoch { psk_fingerprint: wrong, ..newer.step() },
        NewerEpoch { from_root_fingerprint: wrong, ..newer.step() },
        NewerEpoch { root_fingerprint: wrong, ..newer.step() },
    ] {
        assert_eq!(account.start().add_newer(&device, &step), Err(Error::Mismatch));
    }
    // Without them the steps still work.
    let step = NewerEpoch { psk_fingerprint: None, from_root_fingerprint: None, root_fingerprint: None, ..newer.step() };
    assert_eq!(account.start().add_newer(&device, &step), Ok(()));
}

#[test]
fn damaged_epoch_data_adds_nothing() {
    let account = Account::new(3, 1, Reading::PublicClient);
    let device = account.device();
    let mut epochs = account.start();
    let older = &account.older[0];
    for bad in damaged(&older.anon_id) {
        assert!(epochs.add_older(&OlderEpoch { encrypted_anon_id: &bad, ..older.step() }).is_err());
    }
    for bad in damaged(&older.root) {
        assert!(epochs.add_older(&OlderEpoch { encrypted_root_key: &bad, ..older.step() }).is_err());
    }
    let newer = &account.newer[0];
    for bad in damaged(&newer.entropy) {
        assert!(epochs.add_newer(&device, &NewerEpoch { encrypted_entropy: &bad, ..newer.step() }).is_err());
    }
    assert_eq!((epochs.oldest_sequence(), epochs.newest_sequence()), (1, 1));
}

#[test]
fn the_chain_is_bounded() {
    let account = Account::new(MAX_EPOCHS + 2, MAX_EPOCHS + 1, Reading::Paper);
    let mut epochs = account.start();
    for link in &account.older[..MAX_EPOCHS - 1] {
        epochs.add_older(&link.step()).unwrap();
    }
    assert_eq!(epochs.add_older(&account.older[MAX_EPOCHS - 1].step()), Err(Error::Malformed));
}

#[test]
fn epoch_numbers_are_plain_decimals() {
    assert_eq!(epoch::parse_sequence(b"0"), Ok(0));
    assert_eq!(epoch::parse_sequence(b"99999999999"), Ok(99_999_999_999));
    for bad in ["", "00", "07", "-1", "+1", " 1", "1 ", "0x1", "100000000000"] {
        assert_eq!(epoch::parse_sequence(bad.as_bytes()), Err(Error::Malformed), "{bad:?}");
    }
}

#[test]
fn every_version_opens_and_reads_only_as_itself() {
    use EncryptionVersion::{V0, V2, V3, V4};
    let mut account = Account::new(3, 1, Reading::Paper);
    let epochs = account.walked();
    for version in [V0, V2, V3, V4] {
        let sealed = store(&mut account, 2, version, 50, &backup(FRIEND, "mid.parent", 50, &text("hello")));
        let message = read(&epochs, &sealed, &[]).unwrap();
        assert_eq!((plain(&message), message.sender_id.as_str()), ("hello", FRIEND));
        assert_eq!((message.message_id.as_str(), message.timestamp_ms), ("mid.parent", 50));
        for other in [V0, V2, V3, V4] {
            let changed = Sealed { version: other, ..sealed.clone() };
            assert_eq!(read(&epochs, &changed, &[]).is_ok(), other == version);
        }
    }
    assert_eq!(EncryptionVersion::from_name(""), Ok(V0));
    assert_eq!(EncryptionVersion::from_name("UNKNOWN"), Ok(V0));
    assert_eq!(EncryptionVersion::from_name("ENCRYPTION_KDF_WITH_VERSION"), Ok(V2));
    assert_eq!(EncryptionVersion::from_name("ENCRYPTION_KDF_WITH_NULL_SALT"), Ok(V3));
    assert_eq!(EncryptionVersion::from_name("ENCRYPTION_KDF_WITH_NULL_SALT_DF_CANARY"), Ok(V4));
    assert_eq!(EncryptionVersion::from_name("anything else"), Err(Error::Unsupported));
}

#[test]
fn a_record_must_fit_its_chat_and_epoch_and_goes_by_its_own_time() {
    let mut account = Account::new(3, 1, Reading::Paper);
    let epochs = account.walked();
    let sealed = from(&mut account, OWNER, 50, &text("mine"));
    let record = |thread: &Thread<'_>, sealed: &Sealed| {
        open_record(&epochs, thread, &Record { message: sealed.stanza(), supplements: &[] }).map(|_| ())
    };
    assert_eq!(record(&CHAT, &sealed), Ok(()));
    // Moved to another chat or another epoch.
    assert_eq!(record(&Thread { id: "100000000000003", ..CHAT }, &sealed), Err(Error::Decrypt));
    assert_eq!(record(&CHAT, &Sealed { epoch: 2, id: id(2), ..sealed.clone() }), Err(Error::Decrypt));
    assert_eq!(record(&CHAT, &Sealed { epoch: 2, ..sealed.clone() }), Err(Error::Mismatch));
    let later = Sealed { time: 51, ..sealed.clone() };
    let later = open_record(&epochs, &CHAT, &Record { message: later.stanza(), supplements: &[] }).unwrap();
    assert_eq!(later.timestamp_ms, 51);
    assert_eq!(record(&CHAT, &Sealed { id: "gone".into(), ..sealed.clone() }), Err(Error::UnknownEpoch));
    // A third person cannot write in a one-to-one chat, but can in a group.
    let stranger = from(&mut account, "100000000000009", 60, &text("who"));
    assert_eq!(record(&CHAT, &stranger), Err(Error::Stranger));
    assert_eq!(record(&Thread { is_group: true, ..CHAT }, &stranger), Ok(()));
}

#[test]
fn reactions_edits_and_unsends_apply_as_stated() {
    let mut account = Account::new(3, 1, Reading::Paper);
    let epochs = account.walked();
    let parent = from(&mut account, FRIEND, 10, &text("first"));

    // Listed out of order: the time decides.
    let supplements = [
        from(&mut account, OWNER, 30, &reaction("b")),
        from(&mut account, FRIEND, 40, &edit("third")),
        from(&mut account, OWNER, 20, &reaction("a")),
        from(&mut account, FRIEND, 21, &edit("second")),
        from(&mut account, FRIEND, 25, &reaction("c")),
        from(&mut account, FRIEND, 35, &reaction("")),
        // Not from the sender of the message.
        from(&mut account, OWNER, 50, &edit("forged")),
        from(&mut account, OWNER, 51, &revoke()),
    ];
    let message = read(&epochs, &parent, &supplements).unwrap();
    assert_eq!(plain(&message), "third");
    assert!(message.edited);
    let shown: Vec<_> = message.reactions.iter().map(|r| (r.sender_id.as_str(), r.emoji.as_str())).collect();
    assert_eq!(shown, [(OWNER, "b")]);
    assert_eq!(message.refused, 2);

    let supplements = [
        from(&mut account, OWNER, 30, &reaction("b")),
        from(&mut account, FRIEND, 31, &revoke()),
        from(&mut account, FRIEND, 40, &edit("late")),
    ];
    let message = read(&epochs, &parent, &supplements).unwrap();
    assert_eq!((message.content, message.edited, message.reactions.len(), message.refused), (None, false, 0, 0));
}

#[test]
fn a_bad_supplement_is_counted_and_does_not_cost_the_message() {
    let mut account = Account::new(3, 1, Reading::Paper);
    let epochs = account.walked();
    let parent = from(&mut account, FRIEND, 10, &text("kept"));
    let good = from(&mut account, OWNER, 20, &reaction("a"));
    for bad in damaged(&good.ciphertext) {
        let bad = Sealed { ciphertext: bad, ..good.clone() };
        let message = read(&epochs, &parent, &[bad]).unwrap();
        assert_eq!((plain(&message), message.reactions.len(), message.refused), ("kept", 0, 1));
    }
    let stranger = from(&mut account, "100000000000009", 21, &reaction("a"));
    assert_eq!(read(&epochs, &parent, &[stranger]).unwrap().refused, 1);
    let unknown = Sealed { id: "later".into(), ..good.clone() };
    assert_eq!(read(&epochs, &parent, &[unknown]).err(), Some(Error::UnknownEpoch));
    let many = vec![good; MAX_SUPPLEMENTS + 1];
    assert_eq!(read(&epochs, &parent, &many).err(), Some(Error::Malformed));
    assert_eq!(read(&epochs, &parent, &many[..MAX_SUPPLEMENTS]).unwrap().reactions.len(), 1);
}

#[test]
fn a_damaged_message_does_not_open() {
    let mut account = Account::new(2, 1, Reading::Paper);
    let epochs = account.walked();
    let good = from(&mut account, FRIEND, 10, &text("hello"));
    for bad in damaged(&good.ciphertext) {
        assert!(read(&epochs, &Sealed { ciphertext: bad, ..good.clone() }, &[]).is_err());
    }
}

#[test]
fn malformed_backup_messages_are_errors() {
    let mut account = Account::new(2, 1, Reading::Paper);
    let epochs = account.walked();
    let mut open = |plain: &[u8]| {
        let sealed = store(&mut account, 1, EncryptionVersion::V3, 10, plain);
        read(&epochs, &sealed, &[])
    };
    let good = backup(FRIEND, "mid", 10, &text("x"));
    assert!(open(&good).is_ok());
    for cut in 0..good.len() {
        assert!(open(&good[..cut]).is_err(), "{cut}");
    }
    // Repeated metadata or payload, and repeated metadata fields.
    let mut twice = good.clone();
    twice.extend_from_slice(&good);
    assert_eq!(open(&twice).err(), Some(Error::Malformed));
    let mut two_payloads = Writer::new();
    two_payloads.bytes(5, b"event");
    assert_eq!(open(&[good.clone(), two_payloads.finish()].concat()).err(), Some(Error::Malformed));
    let with_metadata = |fill: &dyn Fn(&mut Writer)| {
        let mut metadata = Writer::new();
        fill(&mut metadata);
        let mut out = Writer::new();
        out.message(1, &metadata).bytes(2, &text("x"));
        out.finish()
    };
    for fill in [
        &(|m: &mut Writer| { m.string(1, FRIEND).string(1, FRIEND).string(2, "mid").uint64(3, 10); }) as &dyn Fn(&mut Writer),
        &|m| { m.string(2, "mid").uint64(3, 10); },
        &|m| { m.string(1, FRIEND).uint64(3, 10); },
        &|m| { m.string(1, FRIEND).string(2, "mid"); },
        &|m| { m.string(1, "").string(2, "mid").uint64(3, 10); },
        &|m| { m.string(1, FRIEND).string(2, &"m".repeat(257)).uint64(3, 10); },
        &|m| { m.string(1, FRIEND).string(2, "mid").uint64(3, u64::MAX); },
    ] {
        assert_eq!(open(&with_metadata(fill)).err(), Some(Error::Malformed));
    }
    // An application payload that does not parse, and an event, which is not read.
    assert_eq!(open(&backup(FRIEND, "mid", 10, &[0x0a, 0x7f])).err(), Some(Error::Malformed));
    let mut metadata = Writer::new();
    metadata.string(1, FRIEND).string(2, "mid").uint64(3, 10);
    let mut event = Writer::new();
    event.message(1, &metadata).bytes(5, b"event");
    assert_eq!(open(&event.finish()).unwrap().content, Some(Content::Unsupported("backup")));
}

#[test]
fn texts_of_random_sizes_survive_every_version() {
    use EncryptionVersion::{V0, V2, V3, V4};
    let mut account = Account::new(4, 2, Reading::PublicClient);
    let epochs = account.walked();
    let mut rng = rng();
    for _ in 0..200 {
        let body = "é".repeat(rng.gen_range(1..2000));
        let (epoch, version) = (rng.gen_range(0..4), [V0, V2, V3, V4][rng.gen_range(0..4)]);
        let sealed = store(&mut account, epoch, version, 7, &backup(OWNER, "m", 7, &text(&body)));
        assert_eq!(plain(&read(&epochs, &sealed, &[]).unwrap()), body);
    }
}

#[test]
fn random_bytes_are_refused_without_panicking() {
    let account = Account::new(2, 1, Reading::Paper);
    let (device, mut epochs, mut rng) = (account.device(), account.walked(), rng());
    for _ in 0..500 {
        let mut noise = vec![0; rng.gen_range(0..200)];
        rng.fill_bytes(&mut noise);
        let sealed = Sealed { epoch: 1, time: 1, version: EncryptionVersion::V3, ciphertext: noise.clone(), id: id(1) };
        assert!(read(&epochs, &sealed, &[]).is_err());
        assert!(epochs.supplement_key_name(&id(1), 1, &noise).is_err());
        let step = NewerEpoch { from_epoch_id: &id(1), epoch_id: "next", sequence: 2, encrypted_entropy: &noise,
            sender_auth_public: &[9; 32], psk_fingerprint: None, from_root_fingerprint: None, root_fingerprint: None };
        assert!(epochs.add_newer(&device, &step).is_err());
        let mut secrets = account.secrets.borrowed();
        secrets.epoch_root_key = &noise;
        assert!(VirtualDevice::open(&account.key, &secrets).is_err());
    }
}

#[test]
fn a_supplement_key_name_opens() {
    let mut account = Account::new(2, 1, Reading::Paper);
    let epochs = account.walked();
    let key: [u8; 32] =
        derive(Some(&[0; 10]), &account.roots[1], "kdf_info:mailbox_root_key_v2>supplemental_enc_key");
    let sealed = seal(&mut account.rng, &key, "supplemental_enc_aad", b"reaction:someone");
    assert_eq!(*epochs.supplement_key_name(&id(1), 1, &sealed).unwrap(), b"reaction:someone");
    for bad in damaged(&sealed) {
        assert!(epochs.supplement_key_name(&id(1), 1, &bad).is_err());
    }
}

#[test]
fn debug_output_shows_no_content_or_identifiers() {
    let mut account = Account::new(2, 1, Reading::Paper);
    let epochs = account.walked();
    let parent = from(&mut account, FRIEND, 10, &text("private words"));
    let shown = format!("{:?}", read(&epochs, &parent, &[]).unwrap());
    assert!(!shown.contains("private") && !shown.contains(FRIEND) && !shown.contains("mid"), "{shown}");
}

mod restoring;
