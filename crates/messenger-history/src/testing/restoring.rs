//! The whole restore against a made-up server, which keeps what it was asked.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use messenger_protocol::e2ee_message::Content;
use ring::signature::{Ed25519KeyPair, KeyPair as _};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::*;
use super::text;
use crate::pin::PinLogin;
use crate::restore::*;

const APP: &str = "app";

/// Answers in order, each to the request of that name, and what was asked.
struct Server {
    answers: std::vec::IntoIter<(&'static str, Option<Value>)>,
    asked: Vec<(String, Value)>,
}

impl Server {
    fn new(answers: Vec<(&'static str, Option<Value>)>) -> Self {
        Self { answers: answers.into_iter(), asked: Vec::new() }
    }

    fn post(&mut self, ask: &Ask) -> Option<Value> {
        let (name, answer) = self.answers.next().expect("a request too many");
        assert_eq!(ask.name, name);
        self.asked.push((ask.name.into(), serde_json::from_str(&ask.variables).unwrap()));
        answer
    }

    fn done(mut self) -> Vec<(String, Value)> {
        assert!(self.answers.next().is_none(), "a request too few");
        self.asked
    }
}

fn run<T>(answers: Vec<(&'static str, Option<Value>)>, work: impl FnOnce(&mut Post<'_>) -> T) -> (T, Vec<(String, Value)>) {
    let mut server = Server::new(answers);
    let out = work(&mut |ask| server.post(ask));
    (out, server.done())
}

const FIND: &str = "useMWEncryptedBackupsFetchBackupIdsV2Query";
const INIT: &str = "VestaServerGraphQLLoginProviderInitQuery";
const BEGIN: &str = "VestaServerGraphQLLoginProviderBeginLoginMutation";
const FINISH: &str = "VestaServerGraphQLLoginProviderFinishLoginMutation";
const DEVICE: &str = "EBAddDeviceGraphQLEBFetchVirtualDeviceInfoQuery";
const ADD: &str = "EBAddDeviceMutation";
const PAGE: &str = "EBMessageRangeQueryForThreadsQuery";

fn found() -> Value {
    json!({ "xfb_backup": { "id": "backup", "encryption_management_delegator_id": null, "virtual_devices": [
        { "device_type": "HSM", "client_generated_id": "old" },
        { "device_type": "KEYCHAIN", "client_generated_id": "no" },
        { "device_type": "HSM", "client_generated_id": "pin" },
    ] } })
}

#[test]
fn the_backup_and_its_vault_are_looked_up_without_spending_anything() {
    let (backup, _) = run(vec![(FIND, Some(found()))], |post| find_backup(post).ok().unwrap());
    assert!(backup.has_pin());
    for (answer, trouble) in [
        (None, Trouble::NoAnswer),
        (Some(json!({ "xfb_backup": null })), Trouble::NoBackup),
        (Some(json!({ "xfb_backup": { "id": "" } })), Trouble::NoBackup),
        (Some(json!({})), Trouble::Shape(FIND)),
    ] {
        assert_eq!(run(vec![(FIND, answer)], |post| find_backup(post).err()).0, Some(trouble));
    }

    let key = URL_SAFE_NO_PAD.encode([1; 32]);
    let init = |registered: bool| json!({ "fbid_based_auth_layer_vesta_login_init": {
        "is_registered": registered, "attempts_remaining": 10,
        "base64url_encoded_island_rsa_pub": key, "base64url_encoded_island_rsa_pub_signature": key,
        "base64url_encoded_island_ed25519_pub": key, "base64url_encoded_island_ed25519_pub_signature": key,
    } });
    let (trouble, asked) = run(vec![(INIT, Some(init(true)))], |post| open_vault(post, &backup).err());
    // A vault nobody vouches for is never given a login.
    assert_eq!(trouble, Some(Trouble::Crypto(INIT, Error::Decrypt)));
    assert_eq!(asked[0].1["request"], json!({ "fbid": "pin", "product_use_case": "MSGR_ENC_BACKUP", "vesta_client_api_version": 6 }));
    assert_eq!(run(vec![(INIT, Some(init(false)))], |post| open_vault(post, &backup).err()).0, Some(Trouble::NoPin));
}

/// A login whose right answer is known, and its vault.
struct Login {
    vector: Value,
    signer: Ed25519KeyPair,
}

impl Login {
    fn new() -> Self {
        let vectors: Vec<Value> = serde_json::from_str(include_str!("../vectors_pin.json")).unwrap();
        Self { vector: vectors[1].clone(), signer: Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap() }
    }

    fn vault(&self, tries: Option<u64>) -> Vault {
        Vault { id: "pin".into(), signing_key: self.signer.public_key().as_ref().to_vec(), tries }
    }

    fn login(&self, pin: Option<&str>) -> PinLogin {
        let scalar = |name: &str| {
            let bytes: [u8; 32] = h(self.vector[name].as_str().unwrap()).try_into().unwrap();
            curve25519_dalek::scalar::Scalar::from_canonical_bytes(bytes).unwrap()
        };
        let pin = pin.unwrap_or_else(|| self.vector["pin"].as_str().unwrap());
        let nonce = h(self.vector["nonce"].as_str().unwrap()).try_into().unwrap();
        PinLogin::with(pin.as_bytes(), scalar("blind"), nonce, scalar("ephemeral")).unwrap()
    }

    fn begun(&self) -> Value {
        let second = h(self.vector["l2"].as_str().unwrap());
        let signature = self.signer.sign(&[&[2], &second[..]].concat());
        json!({ "fbid_based_auth_layer_vesta_begin_login": {
            "base64url_encoded_opaque_l2": URL_SAFE_NO_PAD.encode(&second),
            "base64url_encoded_opaque_l2_sig": URL_SAFE_NO_PAD.encode(signature),
        } })
    }

    fn finished(&self) -> Value {
        use aes_gcm::aead::{Aead, KeyInit};
        let seal = |key: &str, plain: &[u8]| {
            let key = h(self.vector[key].as_str().unwrap());
            let sealed = aes_gcm::Aes128Gcm::new_from_slice(&key[..16]).unwrap()
                .encrypt(aes_gcm::Nonce::from_slice(&[3; 12]), plain).unwrap();
            let mut out = Writer::new();
            out.bytes(1, &sealed).bytes(2, &[3; 12]);
            out.finish()
        };
        json!({ "fbid_based_auth_layer_vesta_finish_login_v2": {
            "__typename": "XFBVestaLogin", "login_success": true,
            "base64url_encoded_login_payload": URL_SAFE_NO_PAD.encode(seal("session", &seal("export", CODE.as_bytes()))),
        } })
    }
}

#[test]
fn a_right_pin_gives_the_code() {
    let login = Login::new();
    let answers = vec![(BEGIN, Some(login.begun())), (FINISH, Some(login.finished()))];
    let (code, asked) = run(answers, |post| code_with(post, login.vault(Some(10)), login.login(None)));
    assert_eq!(code.unwrap().as_slice(), CODE.as_bytes());
    let (begin, finish) = (&asked[0].1["input"], &asked[1].1["input"]);
    let bytes = |value: &Value| URL_SAFE_NO_PAD.decode(value.as_str().unwrap()).unwrap();
    assert_eq!(bytes(&begin["base64url_encoded_opaque_l1"]), h(login.vector["l1"].as_str().unwrap()));
    assert_eq!(bytes(&finish["base64url_encoded_opaque_l3"]), h(login.vector["l3"].as_str().unwrap()));
    assert!(finish["base64url_encoded_opaque_l1"].is_null());
    assert_eq!((&begin["fbid"], &begin["vesta_client_protocol_version"]), (&json!("pin"), &json!(1)));
}

#[test]
fn a_login_is_started_once_at_most_and_never_with_few_tries() {
    let login = Login::new();
    for tries in [None, Some(0), Some(1), Some(TRIES_KEPT)] {
        let (code, _) = run(vec![], |post| code_with(post, login.vault(tries), login.login(None)));
        assert_eq!(code.err(), Some(Trouble::FewTries(tries)));
    }
    // A wrong PIN ends here: the vault gets no second request.
    let (code, _) = run(vec![(BEGIN, Some(login.begun()))], |post| code_with(post, login.vault(Some(8)), login.login(Some("123457"))));
    assert_eq!(code.err(), Some(Trouble::WrongPin(Some(7))));
    let (code, _) = run(vec![(BEGIN, None)], |post| code_with(post, login.vault(Some(8)), login.login(None)));
    assert_eq!(code.err(), Some(Trouble::NoAnswer));
    // An answer from someone else.
    let mut forged = login.begun();
    forged["fbid_based_auth_layer_vesta_begin_login"]["base64url_encoded_opaque_l2_sig"] = json!(URL_SAFE_NO_PAD.encode([0; 64]));
    let (code, _) = run(vec![(BEGIN, Some(forged))], |post| code_with(post, login.vault(Some(8)), login.login(None)));
    assert_eq!(code.err(), Some(Trouble::Crypto(BEGIN, Error::Decrypt)));
    for finish in [json!({ "__typename": "XFBVestaError", "login_success": true }), json!({ "login_success": false })] {
        let finish = json!({ "fbid_based_auth_layer_vesta_finish_login_v2": finish });
        let answers = vec![(BEGIN, Some(login.begun())), (FINISH, Some(finish))];
        let (code, _) = run(answers, |post| code_with(post, login.vault(Some(8)), login.login(None)));
        assert_eq!(code.err(), Some(Trouble::Refused));
    }
}

/// What the server holds of an account's virtual device and epochs.
fn device_info(account: &Account) -> Value {
    let count = account.roots.len();
    let sync: Vec<Value> = (0..count).map(|n| {
        let newer = account.newer.iter().find(|link| link.to == id(n));
        let older = account.older.iter().find(|link| link.from == id(n));
        json!({
            "epoch_id": id(n), "epoch_anon_id": n.to_string(),
            "next_epoch_id": (n + 1 < count).then(|| id(n + 1)),
            "prev_epoch_id": n.checked_sub(1).map(id),
            "epoch_auth_public_key": newer.map(|link| b64(link.sender)),
            "encrypted_epoch_key": newer.map(|link| b64(&link.entropy)),
            "epoch_data_v2": older.map(|link| json!({ "epoch_anon_id": b64(&link.anon_id), "epoch_root_key": b64(&link.root) })),
        })
    }).collect();
    let secrets = &account.secrets;
    json!({ "fetch_virtual_device_info_for_device_addition_v2": { "ok": true, "error": null, "data": {
        "encrypted_secret_values": {
            "encrypted_epoch_anon_id": b64(&secrets.anon_id),
            "encrypted_epoch_root_key": b64(&secrets.root),
            "encrypted_epoch_storage_private_key": b64(&secrets.storage),
            "encrypted_mailbox_root_key_blob": b64(&secrets.mailbox),
            "encrypted_ocmf_client_state": b64(&secrets.ocmf),
        },
        "epoch_id": id(account.at), "last_epoch_id": id(count - 1), "sync_epochs": sync,
    } } })
}

fn backup_found() -> Backup {
    run(vec![(FIND, Some(found()))], |post| find_backup(post).ok().unwrap()).0
}

fn enrolment(account: &mut Account) -> Enrolment {
    let info = device_info(account);
    let ((key, device, epochs), asked) = run(vec![(DEVICE, Some(info))], |post| {
        open_backup(post, &backup_found(), OWNER, CODE.as_bytes()).ok().unwrap()
    });
    assert_eq!(asked[0].1["request_uuid"], OWNER);
    assert_eq!((epochs.oldest_sequence(), epochs.newest_sequence()), (0, account.roots.len() as u64 - 1));
    let identity = messenger_signal::IdentityKeyPair::generate(&mut account.rng);
    Enrolment::prepare(&key, &device, epochs, "backup", "session", "trace", &identity, &mut account.rng).unwrap()
}

#[test]
fn the_storage_opens_to_every_epoch_or_says_why_not() {
    for (count, at) in [(1, 0), (4, 0), (4, 2), (4, 3)] {
        enrolment(&mut Account::new(count, at, Reading::PublicClient));
    }
    let account = Account::new(4, 2, Reading::PublicClient);
    let open = |answer: Value| run(vec![(DEVICE, Some(answer))], |post| open_backup(post, &backup_found(), OWNER, CODE.as_bytes()).err()).0;
    let field = "fetch_virtual_device_info_for_device_addition_v2";
    let mut refused = device_info(&account);
    refused[field]["ok"] = json!(false);
    assert_eq!(open(refused), Some(Trouble::Refused));
    let mut looping = device_info(&account);
    looping[field]["data"]["sync_epochs"][2]["next_epoch_id"] = json!(id(1));
    assert!(matches!(open(looping), Some(Trouble::Crypto(DEVICE, _))));
    let mut cut = device_info(&account);
    cut[field]["data"]["sync_epochs"][3]["epoch_id"] = json!("other");
    assert_eq!(open(cut), Some(Trouble::Crypto(DEVICE, Error::UnknownEpoch)));
    let mut bare = device_info(&account);
    bare[field]["data"]["encrypted_secret_values"]["encrypted_epoch_root_key"] = Value::Null;
    assert_eq!(open(bare), Some(Trouble::Shape(DEVICE)));
}

#[test]
fn joining_sends_exactly_what_was_kept() {
    let mut account = Account::new(3, 1, Reading::PublicClient);
    let made = enrolment(&mut account);
    let kept = Enrolment::from_bytes(&made.to_bytes()).unwrap().unwrap();
    let (trouble, first) = run(vec![(ADD, None)], |post| join(post, made).err());
    assert_eq!(trouble, Some(Trouble::NoAnswer));
    let answer = json!({ "xfb_eb_add_device": { "device_id": "77", "code": null } });
    let (member, second) = run(vec![(ADD, Some(answer))], |post| join(post, kept).ok().unwrap());
    assert_eq!(first, second);
    assert_eq!(member.device_id, "77");
    assert_eq!(first[0].1["input"]["request_uuid"], "trace");

    for (answer, trouble) in [
        (json!({ "xfb_eb_add_device": { "code": "NO", "message": "m" } }), Trouble::Refused),
        (json!({ "xfb_eb_add_device": null }), Trouble::NoAnswer),
        (json!({ "xfb_eb_add_device": {} }), Trouble::Shape(ADD)),
    ] {
        let made = enrolment(&mut account);
        assert_eq!(run(vec![(ADD, Some(answer))], |post| join(post, made).err()).0, Some(trouble));
    }
}

fn member(account: &mut Account) -> Member {
    let made = enrolment(account);
    let answer = json!({ "xfb_eb_add_device": { "device_id": "77" } });
    run(vec![(ADD, Some(answer))], |post| join(post, made).ok().unwrap()).0
}

fn sealed(stanza: &Sealed) -> Value {
    json!({
        "epoch_id": stanza.id, "epoch_anon_id": stanza.epoch.to_string(),
        "encryption_version": "ENCRYPTION_KDF_WITH_NULL_SALT",
        "protobuf_timestamp_ms": stanza.time.to_string(),
        "encrypted_protobuf_stanza": b64(&stanza.ciphertext),
    })
}

fn answer(messages: Vec<Value>, more: Option<u64>) -> Value {
    json!({ "viewer": { "encrypted_backup": { "mailbox": { "messages_from_selected_threads": [{
        "backup_id": "backup", "encrypted_messages": messages, "exception_string": null,
        "thread_not_found": false, "should_delete_mailbox": false,
        "message_range_info": { "has_more_before": more.is_some(), "has_more_after": false,
            "next_message_timestamp_ms_before": more.map(|time| time.to_string()) },
        "epoch_derivation_set": { "epoch_edges": [] }, "minos_decryption_keys": [],
    }] } } } })
}

/// A chat whose ID is a number, as the request needs.
fn number_chat() -> bool {
    FRIEND.parse::<u64>().is_ok()
}

fn words(content: &Content) -> &str {
    content.plain_text().unwrap()
}

fn ask_page(member: &mut Member, answer: Option<Value>) -> (Result<Page, Trouble>, Value) {
    let (page, asked) = run(vec![(PAGE, answer)], |post| page(post, member, APP, &CHAT, 1_000_000, 50));
    (page, asked[0].1.clone())
}

#[test]
fn a_page_gives_its_messages_with_what_was_done_to_them() {
    assert!(number_chat());
    let mut account = Account::new(3, 1, Reading::PublicClient);
    let mut member = member(&mut account);
    let first = from(&mut account, FRIEND, 500, &text("hello"));
    let (late, early) = (from(&mut account, OWNER, 700, &reaction("b")), from(&mut account, OWNER, 600, &reaction("a")));
    let mut broken = sealed(&from(&mut account, FRIEND, 510, &text("x")));
    broken["encrypted_protobuf_stanza"] = json!(b64([0; 60]));
    let mut distant = sealed(&from(&mut account, FRIEND, 520, &text("x")));
    distant["epoch_id"] = json!("elsewhere");
    let mut strange = sealed(&from(&mut account, FRIEND, 530, &text("x")));
    strange["encryption_version"] = json!("NEW");
    let open = from(&mut account, OWNER, 540, &text("x"));
    let records = vec![
        json!({ "otid": "1", "protobuf_stanzas": { "top_level_protobuf": sealed(&first),
            "supplemental_protobufs": [sealed(&late), sealed(&early), broken.clone(), null] },
            "attachment_data": [{ "attachment_object_id": "9", "attachment_cdn_url": "https://example.test/a" }, {}] }),
        json!({ "otid": "2", "protobuf_stanzas": { "top_level_protobuf": broken } }),
        json!({ "otid": "3", "protobuf_stanzas": { "top_level_protobuf": distant } }),
        json!({ "otid": "4", "protobuf_stanzas": { "top_level_protobuf": strange } }),
        json!({ "otid": "5", "echo_document": { "echo_document_string": "" } }),
        json!({ "otid": "6", "protobuf_stanzas": { "top_level_protobuf": sealed(&open), "message_tags": ["EB_VISIBILITY_METADATA"] } }),
        json!({ "otid": "7", "protobuf_stanzas": { "top_level_protobuf_unencrypted": {
            "protobuf_timestamp_ms": "550", "unencrypted_protobuf": b64(backup(OWNER, "mid.550", 550, &text("open"))) } } }),
        // One form that does not open beside one that does.
        json!({ "otid": "8", "protobuf_stanzas": { "top_level_protobuf_v2": {}, "top_level_protobuf": sealed(&open) } }),
        Value::Null,
    ];
    let (page, asked) = ask_page(&mut member, Some(answer(records, Some(500))));
    let page = page.ok().unwrap();
    assert_eq!(page.before_ms, Some(501), "the message at 500 is on the next page");
    assert!(!page.learned);
    assert_eq!(page.unread, Unread {
        echo: 1, epoch: 1, unsupported: 1, failed: 1, changes: 1, empty: 1, why: Some(("own", Error::Decrypt)),
    });
    assert_eq!(page.messages.len(), 3);
    let one = &page.messages[0];
    assert_eq!((words(&one.message.content), one.message.timestamp_ms, one.message.sender_id.as_str()), ("hello", 500, FRIEND));
    assert_eq!(one.changes.iter().map(|change| change.timestamp_ms).collect::<Vec<_>>(), [600, 700]);
    assert_eq!(one.attachments, [("9".to_owned(), "https://example.test/a".to_owned())]);
    assert_eq!(words(&page.messages[1].message.content), "open");

    assert_eq!((&asked["app_id"], &asked["restore_type"]), (&json!(APP), &json!("RANGE_QUERY_RESTORE")));
    let payload: Value = serde_json::from_str(asked["restore_payload_strings"][0].as_str().unwrap()).unwrap();
    let (context, wanted) = (&payload["success"]["device_context"], &payload["success"]);
    assert_eq!((&context["device_id"], &context["locally_available_epochs"]), (&json!("77"), &json!([id(0), id(1), id(2)])));
    assert_eq!((&wanted["direction"], &wanted["reference_timestamp"]), (&json!(1), &json!("1000000")));
    assert_eq!(wanted["server_thread_key"], json!(FRIEND.parse::<u64>().unwrap()));
    assert_eq!(payload["restore_context"]["act_thread_id"], FRIEND);
}

#[test]
fn a_page_says_when_the_storage_is_gone_or_the_answer_makes_no_sense() {
    let mut account = Account::new(2, 1, Reading::PublicClient);
    let mut member = member(&mut account);
    let range = "/viewer/encrypted_backup/mailbox/messages_from_selected_threads/0";
    let shape = Trouble::Shape(PAGE);
    for (field, value, trouble) in [
        ("should_delete_mailbox", json!(true), Trouble::Gone),
        ("backup_id", json!("another"), Trouble::Gone),
        ("thread_not_found", json!(true), Trouble::ThreadUnknown),
        ("exception_string", json!("no"), Trouble::Refused),
        ("message_range_info", Value::Null, shape),
        // More, but from the same place or later: this would never end.
        ("message_range_info", json!({ "has_more_before": true, "next_message_timestamp_ms_before": "1000000" }), shape),
        ("message_range_info", json!({ "has_more_before": true, "next_message_timestamp_ms_before": "999999" }), shape),
        ("message_range_info", json!({ "has_more_before": true }), shape),
    ] {
        let mut answer = answer(vec![], None);
        answer.pointer_mut(range).unwrap()[field] = value;
        assert_eq!(ask_page(&mut member, Some(answer)).0.err(), Some(trouble), "{field}");
    }
    assert_eq!(ask_page(&mut member, None).0.err(), Some(Trouble::NoAnswer));
    let end = ask_page(&mut member, Some(answer(vec![], None))).0.ok().unwrap();
    assert_eq!((end.before_ms, end.messages.len()), (None, 0));
}

#[test]
fn a_page_brings_epochs_the_phone_does_not_know() {
    let mut account = Account::new(4, 3, Reading::PublicClient);
    // The phone starts with the newest epoch only.
    let mut info = device_info(&account);
    info["fetch_virtual_device_info_for_device_addition_v2"]["data"]["sync_epochs"][3]["prev_epoch_id"] = Value::Null;
    let ((key, device, epochs), _) = run(vec![(DEVICE, Some(info))], |post| {
        open_backup(post, &backup_found(), OWNER, CODE.as_bytes()).ok().unwrap()
    });
    let identity = messenger_signal::IdentityKeyPair::generate(&mut account.rng);
    let made = Enrolment::prepare(&key, &device, epochs, "backup", "s", "t", &identity, &mut account.rng).unwrap();
    let joined = json!({ "xfb_eb_add_device": { "device_id": "77" } });
    let (mut member, _) = run(vec![(ADD, Some(joined))], |post| join(post, made).ok().unwrap());

    // The next epoch, sealed to this phone's own storage key.
    let sender = KeyPair::generate(&mut account.rng);
    let chaining: [u8; 64] = derive(None, &account.roots[3], &format!("epoch_chaining_3_{}", id(3)));
    let psk: [u8; 32] = chaining[32..].try_into().unwrap();
    let storage = messenger_signal::PublicKey::from_raw(member.storage_public());
    let entropy = seal_public(&mut account.rng, &storage, &sender, &psk, "epoch__4", &[8; 32], Reading::PublicClient);
    let root: [u8; 32] = derive(Some(&chaining[..32]), &[8; 32], "epoch_root_key");
    let forward = |storage: &[u8]| json!({
        "from_epoch": { "epoch_id": id(3), "epoch_anon_id": b64("3") }, "to_epoch": { "epoch_id": id(4), "epoch_anon_id": b64("4") },
        "from_epoch_fingerprint": root_print(&account.roots[3]), "to_epoch_fingerprint": root_print(&root),
        "forward_edge": { "auth_public_key": b64(sender.public().raw()), "encrypted_entropy": b64(&entropy),
            "epoch_storage_public_key": b64(storage),
            "psk_fingerprint": b64(derive::<18>(None, &psk, "meb/debug/fingerprint/MEBCryptoPreSharedKey")) },
    });
    let mut edges: Vec<Value> = account.older.iter().enumerate().map(|(n, link)| json!({
        "from_epoch": { "epoch_id": link.from }, "to_epoch": { "epoch_id": link.to, "epoch_anon_id": b64((2 - n).to_string()) },
        "from_epoch_fingerprint": link.from_print, "to_epoch_fingerprint": link.print, "backward_edge": b64(&link.root),
    })).collect();
    edges.push(forward(&[1; 32]));
    edges.push(forward(&member.storage_public()));
    edges.reverse();
    let old = from(&mut account, FRIEND, 500, &text("old"));
    let mut answer = answer(vec![json!({ "protobuf_stanzas": { "top_level_protobuf": sealed(&old) } })], None);
    answer.pointer_mut("/viewer/encrypted_backup/mailbox/messages_from_selected_threads/0").unwrap()["epoch_derivation_set"] = json!({ "epoch_edges": edges });
    let page = ask_page(&mut member, Some(answer.clone())).0.ok().unwrap();
    assert!(page.learned);
    assert_eq!((page.messages.len(), page.unread), (1, Unread::default()));
    assert_eq!((member.epochs.oldest_sequence(), member.epochs.newest_sequence()), (0, 4));
    // Brought again, they are no news.
    assert!(!ask_page(&mut member, Some(answer)).0.ok().unwrap().learned);
    let kept = Member::from_bytes(&member.to_bytes()).unwrap();
    assert_eq!(kept.epochs.newest_sequence(), 4);
}

#[test]
fn a_sender_written_copy_opens_with_the_keys_of_its_page() {
    let vectors: Value = serde_json::from_str(include_str!("../vectors_history.json")).unwrap();
    let (owner, friend) = (vectors["owner"].as_str().unwrap(), vectors["friend"].as_str().unwrap());
    let root = Zeroizing::new(<[u8; 32]>::try_from(h(vectors["epoch_root"].as_str().unwrap())).unwrap());
    let epochs = Epochs::from_parts(vec![(vectors["epoch_id"].as_str().unwrap().into(), 12, root)]).unwrap();
    let thread = Thread { owner_id: owner, id: friend, is_group: false };
    let copies = vectors["copies"].as_array().unwrap();
    // One page can hold copies under several keys.
    let keys = json!(copies.iter().map(|copy| {
        let mut key = copy["key"].clone();
        key["id"] = copy["kind"].clone();
        key
    }).collect::<Vec<_>>());
    let messages: Vec<Value> = copies.iter().map(|copy| {
        let mut message = copy["message"].clone();
        message["mek_fbid"] = copy["kind"].clone();
        message
    }).collect();
    let mut reader = Reader::new(&epochs, &thread, &keys);
    for (copy, message) in copies.iter().zip(&messages).chain(copies.iter().zip(&messages)) {
        let opened = reader.copy(message, copy["id"].as_str().unwrap()).unwrap();
        let body = format!("body of {}", copy["kind"].as_str().unwrap());
        assert_eq!(opened.application.unwrap().as_slice(), body.as_bytes());
    }
    let mut swapped = messages[0].clone();
    swapped["mek_fbid"] = copies[1]["kind"].clone();
    let mut own = messages[0].clone();
    own["server_origin_content_type"] = json!(1);
    let id = copies[0]["id"].as_str().unwrap();
    let none = json!([]);
    assert!(Reader::new(&epochs, &thread, &keys).copy(&swapped, id).is_err());
    assert_eq!(Reader::new(&epochs, &thread, &keys).copy(&own, id).err(), Some(Error::Unsupported));
    assert_eq!(Reader::new(&epochs, &thread, &none).copy(&messages[0], id).err(), Some(Error::Malformed));
}
