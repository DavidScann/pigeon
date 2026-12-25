//! Against values another implementation made: logins of the reference PIN library with its
//! own server side, and copies, an enrolment and a vault answer of the public client. All
//! people, keys and messages in them are made up.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use curve25519_dalek::scalar::Scalar;
use messenger_signal::PublicKey;
use messenger_signal::kdf::hmac_sha256;
use messenger_signal::secret::hex_decode;
use rand::SeedableRng;
use rand::rngs::StdRng;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::*;

fn pins() -> Vec<Value> {
    serde_json::from_str(include_str!("vectors_pin.json")).unwrap()
}

fn history() -> Value {
    serde_json::from_str(include_str!("vectors_history.json")).unwrap()
}

fn h(value: &Value) -> Vec<u8> {
    hex_decode(value.as_str().unwrap()).unwrap()
}

fn b(value: &Value) -> Vec<u8> {
    STANDARD.decode(value.as_str().unwrap()).unwrap()
}

fn login(vector: &Value, pin: &str) -> PinLogin {
    let scalar = |name: &str| Scalar::from_canonical_bytes(h(&vector[name]).try_into().unwrap()).unwrap();
    PinLogin::with(pin.as_bytes(), scalar("blind"), h(&vector["nonce"]).try_into().unwrap(), scalar("ephemeral")).unwrap()
}

#[test]
fn a_login_is_the_reference_librarys_to_the_byte() {
    for vector in pins() {
        let login = login(&vector, vector["pin"].as_str().unwrap());
        assert_eq!(login.first_message(), h(&vector["l1"]));
        let keys = login.finish(&h(&vector["l2"])).unwrap();
        assert_eq!(keys.message.to_vec(), h(&vector["l3"]));
        assert_eq!(keys.session.to_vec(), h(&vector["session"]));
        assert_eq!(keys.export.to_vec(), h(&vector["export"]));
    }
}

#[test]
fn a_wrong_pin_is_told_apart_from_a_bad_answer() {
    let vector = &pins()[1];
    let (pin, answer) = (vector["pin"].as_str().unwrap(), h(&vector["l2"]));
    // Another PIN with this answer: the envelope does not open.
    assert_eq!(login(vector, "123457").finish(&answer).err(), Some(Error::WrongPin));
    // The server's proof, its ephemeral key's nonce, and its extra information.
    for at in [answer.len() - 1, 200, 260] {
        let mut bad = answer.clone();
        bad[at] ^= 1;
        assert_eq!(login(vector, pin).finish(&bad).err(), Some(Error::Decrypt), "{at}");
    }
    for bad in [&answer[..answer.len() - 1], &answer[..100], &[]] {
        assert_eq!(login(vector, pin).finish(bad).err(), Some(Error::Malformed));
    }
    let mut reflected = answer.clone();
    reflected[..32].copy_from_slice(&h(&vector["l1"])[..32]);
    assert_eq!(login(vector, pin).finish(&reflected).err(), Some(Error::Malformed));
    let mut identity = answer;
    identity[32..64].fill(0);
    assert_eq!(login(vector, pin).finish(&identity).err(), Some(Error::Malformed));
    assert!(PinLogin::begin(b"", &mut StdRng::seed_from_u64(1)).is_err());
}

#[test]
fn the_vaults_answer_opens_to_the_recovery_code() {
    let vectors = history();
    let vault = &vectors["vault"];
    let key = |name: &str| Zeroizing::new(<[u8; 64]>::try_from(h(&vault[name])).unwrap());
    let mut keys = PinKeys { message: [0; 64], session: key("session"), export: key("export") };
    let payload = h(&vault["payload"]);
    assert_eq!(*recovery_code(&payload, &keys).unwrap(), vectors["code"].as_str().unwrap().as_bytes());
    keys.export[0] ^= 1;
    assert_eq!(recovery_code(&payload, &keys).err(), Some(Error::Decrypt));
    assert_eq!(recovery_code(&payload[1..], &keys).is_err(), true);
}

#[test]
fn only_messengers_roots_vouch() {
    assert!(!vouched_for(&[1; 32], &[0; 384]));
    assert!(!vouched_for(&[1; 32], &[]));
    // RFC 8032 has no vector with this prefix; a key pair of our own shows the 0x02.
    use ring::signature::{Ed25519KeyPair, KeyPair};
    let pair = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
    let signature = pair.sign(b"\x02answer");
    assert!(answer_is_signed(pair.public_key().as_ref(), b"answer", signature.as_ref()));
    assert!(!answer_is_signed(pair.public_key().as_ref(), b"another", signature.as_ref()));
}

fn epochs(vectors: &Value) -> Epochs {
    let root = Zeroizing::new(<[u8; 32]>::try_from(h(&vectors["epoch_root"])).unwrap());
    Epochs::from_parts(vec![(vectors["epoch_id"].as_str().unwrap().into(), 12, root)]).unwrap()
}

/// The parts of one copy, decoded, so that a test can change them.
struct Parts {
    fields: Vec<Vec<u8>>,
    storage: bool,
    versions: [u64; 3],
    time: u64,
    id: String,
    sender: String,
}

impl Parts {
    fn new(copy: &Value) -> Self {
        let (keys, message) = (&copy["key"]["keys"], &copy["message"]);
        let maker = &keys["mek_creator_info"];
        let storage = maker["transport_keys"].is_null();
        let (a, c) = if storage {
            (&maker["minos_keys"]["sender_auth_pk"], &maker["minos_keys"]["sender_epoch_head"])
        } else {
            (&maker["transport_keys"]["ephm_hpke_pk"], &maker["transport_keys"]["ephm_signature"])
        };
        let info = &keys["mek_info"];
        Self {
            fields: [
                &info["mek_id"], &info["roster_hash"], &info["encrypted_mek"],
                &keys["recipient_info"]["epoch_head"], a, c, &message["encrypted_protobuf"],
                &message["transport_sender_signing_pk"], &message["transport_sender_message_signature"],
            ].map(b).to_vec(),
            storage,
            versions: [
                info["mek_encryption_version"].as_u64().unwrap(),
                message["message_encryption_version"].as_u64().unwrap(),
                message["message_metadata_version"].as_u64().unwrap(),
            ],
            time: message["protobuf_timestamp"].as_str().unwrap().parse().unwrap(),
            id: copy["id"].as_str().unwrap().into(),
            sender: message["actor_token"].as_str().unwrap().into(),
        }
    }

    fn open(&self, vectors: &Value) -> Result<Opened, Error> {
        let f = &self.fields;
        let maker = if self.storage {
            KeyMaker::Storage { auth_public: &f[4], epoch_head: &f[5] }
        } else {
            KeyMaker::Chat { ephemeral_public: &f[4], signature: &f[5] }
        };
        let key = epochs(vectors).open_message_key(
            &SealedKey {
                id: &f[0], roster_hash: &f[1], sealed: &f[2], version: self.versions[0],
                epoch_id: vectors["epoch_id"].as_str().unwrap(), sequence: 12, epoch_head: &f[3], maker,
            },
            &f[7],
        )?;
        let thread = Thread {
            owner_id: vectors["owner"].as_str().unwrap(),
            id: vectors["friend"].as_str().unwrap(),
            is_group: false,
        };
        open_copy(&thread, &key, &Copy {
            sender_id: &self.sender, message_id: &self.id, key_id: &f[0], sealed: &f[6],
            timestamp_ms: self.time, signing_public: &f[7], signature: &f[8],
            version: self.versions[1], metadata_version: self.versions[2],
        })
    }
}

#[test]
fn every_kind_of_copy_opens_and_nothing_altered_does() {
    let vectors = history();
    let copies = vectors["copies"].as_array().unwrap();
    assert_eq!(copies.len(), 5);
    for copy in copies {
        let opened = Parts::new(copy).open(&vectors).unwrap();
        assert_eq!(opened.sender_id, vectors["friend"].as_str().unwrap());
        assert_eq!(opened.message_id, copy["id"].as_str().unwrap());
        let body = format!("body of {}", copy["kind"].as_str().unwrap());
        assert_eq!(opened.application.unwrap().as_slice(), body.as_bytes());

        for field in 0..9 {
            // Version 1 does not authenticate the recipient's epoch.
            if field == 3 && Parts::new(copy).versions[0] == 1 {
                continue;
            }
            let length = Parts::new(copy).fields[field].len();
            for at in [0, length / 2, length - 1] {
                let mut parts = Parts::new(copy);
                parts.fields[field][at] ^= 1;
                assert!(parts.open(&vectors).is_err(), "{} {field} {at}", copy["kind"]);
            }
        }
        let mut other = Parts::new(copy);
        other.time += 1;
        assert!(other.open(&vectors).is_err());
        let mut other = Parts::new(copy);
        other.sender = vectors["owner"].as_str().unwrap().into();
        assert_eq!(other.open(&vectors).err(), Some(Error::Mismatch));
    }
}

#[test]
fn an_enrolment_carries_what_the_server_checks() {
    let vectors = history();
    let owner = vectors["owner"].as_str().unwrap();
    let key = RecoveryKey::derive(vectors["code"].as_str().unwrap(), owner).unwrap();
    assert_eq!(key.virtual_device_id().to_vec(), h(&vectors["virtual_device_id"]));
    let secret = |name: &str| b(&vectors["secrets"][name]);
    let (anon, root, storage, mailbox, ocmf) = (
        secret("encrypted_epoch_anon_id"), secret("encrypted_epoch_root_key"),
        secret("encrypted_epoch_storage_private_key"), secret("encrypted_mailbox_root_key_blob"),
        secret("encrypted_ocmf_client_state"),
    );
    let device = VirtualDevice::open(&key, &EncryptedSecrets {
        epoch_anon_id: &anon, epoch_root_key: &root, epoch_storage_private_key: &storage,
        mailbox_root_key: &mailbox, ocmf_client_state: &ocmf,
    }).unwrap();
    assert_eq!(device.ocmf_client_state(), h(&vectors["ocmf_before"]));

    let mut rng = StdRng::seed_from_u64(5);
    let identity = messenger_signal::IdentityKeyPair::generate(&mut rng);
    let ours = Enrolment::prepare(&key, &device, device.epochs("700001", None).unwrap(), "2", "session", "trace", &identity, &mut rng).unwrap();

    // The same checks pass for the public client's enrolment and for ours.
    let root: [u8; 32] = h(&vectors["epoch_root"]).try_into().unwrap();
    let theirs = (&vectors["enrolment"], h(&vectors["ocmf_after"]));
    let names = |value: &Value| value.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(theirs.0), names(&ours.device_info));
    for (info, after) in [theirs, (&ours.device_info, ours.member.ocmf_client_state.to_vec())] {
        let public = b(&info["device_public_key"]);
        let own = PublicKey::from_raw(public[2..].try_into().unwrap());
        assert_eq!(public[..2], [0xff, 1]);
        let proof = hmac_sha256(&*epoch::name_key(&root, "epoch_devices", 12).unwrap(), &[&public]);
        assert_eq!(b(&info["device_epoch_hmac"]), proof);
        for (tag, value, signature) in [
            (0x30, "epoch_storage_pubkey", "epoch_storage_pubkey_sig"),
            (0x31, "epoch_auth_pubkey", "epoch_auth_pubkey_sig"),
            (0x33, "armadillo_public_key", "armadillo_key_signature"),
        ] {
            let signature = b(&info[signature]);
            assert_eq!(signature[..2], [0xff, 3]);
            own.verify(&[&[tag], &b(&info[value])[..]].concat(), &signature[2..]).unwrap();
        }
        PublicKey::from_raw(b(&info["armadillo_public_key"]).try_into().unwrap())
            .verify(&public, &b(&info["labyrinth_key_signature"])).unwrap();
        assert_eq!(info["epoch_root_key_fingerprint"].as_str().unwrap(), epoch::fingerprint(&root, "MEBEpochRootKey").unwrap());
        assert_eq!(b(&info["virtual_device_id"]), h(&vectors["virtual_device_id"]));
        assert_eq!((info["base_epoch_id"].as_str(), info["backup_id"].as_str()), (Some("700001"), Some("2")));
        assert_eq!(info["occam_only_eligible"], true);
        // The token undoes the change of state.
        let scalar = |bytes: &[u8]| Scalar::from_canonical_bytes(bytes.try_into().unwrap()).unwrap();
        assert_eq!(scalar(&after) * scalar(&b(&info["ocmf_rotation_token"])), scalar(&h(&vectors["ocmf_before"])));
    }

    // Kept and read back, before and after the server answered.
    let kept = Enrolment::from_bytes(&ours.to_bytes()).unwrap().unwrap();
    assert_eq!(kept.device_info, ours.device_info);
    let mut member = kept.member;
    member.device_id = "77".into();
    let bytes = member.to_bytes();
    assert!(Enrolment::from_bytes(&bytes).unwrap().is_none());
    let member = Member::from_bytes(&bytes).unwrap();
    assert_eq!((member.device_id.as_str(), member.epochs.newest_sequence()), ("77", 12));
    assert_eq!(member.epochs.root("700001", 12), Ok(&root));
    assert!(Member::from_bytes(b"{}").is_err());
}
