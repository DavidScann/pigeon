use super::super::catalog::{self, tests::Server};
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};
use messenger_protocol::e2ee_message::{
    Edit, Reaction, Revoke, common::{MessageKey, MessageText}, encode_edit_application, encode_reaction_application,
    encode_revoke_application, encode_text_application, wire::Writer,
};
use serde_json::{Value, json};

const ACCOUNT: &str = "100000000000001";
const FRIEND: &str = "100000000000002";
const CHAT: &str = "555000";

struct Fixture {
    shared: Arc<Shared>,
    server: Server,
    keys: EncryptedFileStore,
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn kept(joined: bool) -> Value {
    let key = STANDARD.encode([5; 32]);
    let mut value = json!({ "device_id": if joined { "77" } else { "" }, "backup_id": "9", "storage": key,
        "mailbox_root_key": key, "ocmf_client_state": key, "epochs": [["1", 0, key]] });
    if !joined {
        value["device_info"] = json!({ "trace_id": "trace" });
    }
    value
}

impl Fixture {
    fn new(kept: Option<Value>) -> Self {
        let dir = std::env::temp_dir().join(format!("restore-{}-{}", std::process::id(), rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let keys = EncryptedFileStore::new(&dir, ACCOUNT, &[3; 32]).unwrap();
        let shared = Arc::new(Shared::new(true));
        shared.inbox.set((dir.join("inbox.sqlite"), ACCOUNT.into())).unwrap();
        let _ = shared.restore_ids.set(Ids { session: Zeroizing::new("session".into()), app: "app".into() });
        let server = Server::default();
        let asked = server.clone();
        let shared_reads = catalog::tests::session();
        let _ = shared.reads.set(catalog::Reads::new(shared_reads, Box::new(move |request| asked.post(request))));
        shared.e2ee.set_chat_store(keys.clone());
        if let Some(kept) = kept {
            keys.history_device().write(kept.to_string().as_bytes()).unwrap();
        }
        keys.history_compared(COMPARED, CHAT).write(b"1").unwrap();
        shared.load_restore();
        let fixture = Self { shared, server, keys, dir };
        let mut store = fixture.store();
        store.upsert_threads(ACCOUNT, &[ThreadMeta { thread_id: CHAT.into(), name: None, kind: 15, encrypted: true,
            last_activity_ms: 9_000_000, unread_count: None, has_messages: false }]).unwrap();
        let add = |contact: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: contact.into() };
        store.apply_participants(ACCOUNT, &[add(ACCOUNT), add(FRIEND)]).unwrap();
        fixture
    }

    fn store(&self) -> InboxStore {
        InboxStore::open(&self.dir.join("inbox.sqlite"), ACCOUNT).unwrap()
    }

    fn stage(&self) -> i32 {
        self.shared.restore_state()[0].parse().unwrap()
    }

    /// Wait for a step or a page that runs on a thread of its own.
    fn settled(&self) -> i32 {
        for _ in 0..500 {
            if self.stage() != Stage::Working as i32 && self.shared.sealed_state(CHAT).0 != Older::Loading {
                return self.stage();
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("still working");
    }

    fn page(&self) -> Older {
        assert_eq!(self.shared.ask_sealed(CHAT, 0, Instant::now()).0, Older::Loading);
        self.settled();
        self.shared.sealed_state(CHAT).0
    }

    /// The variables of the last request.
    fn asked(&self) -> Value {
        let body = self.server.asked().pop().unwrap();
        let text = body.split('&').find_map(|field| field.strip_prefix("variables=")).unwrap().to_owned();
        let mut bytes = text.bytes();
        let mut plain = Vec::new();
        while let Some(byte) = bytes.next() {
            plain.push(match byte {
                b'%' => u8::from_str_radix(&String::from_utf8(vec![bytes.next().unwrap(), bytes.next().unwrap()]).unwrap(), 16).unwrap(),
                b'+' => b' ',
                other => other,
            });
        }
        serde_json::from_slice(&plain).unwrap()
    }
}

fn record(id: &str, sender: &str, time: u64, application: &[u8]) -> Value {
    let mut metadata = Writer::new();
    metadata.string(1, sender).string(2, id).uint64(3, time);
    let mut out = Writer::new();
    out.message(1, &metadata).bytes(2, application);
    json!({ "otid": id, "protobuf_stanzas": { "top_level_protobuf_unencrypted": {
        "protobuf_timestamp_ms": time.to_string(), "unencrypted_protobuf": STANDARD.encode(out.finish()) } } })
}

fn words(text: &str) -> Vec<u8> {
    encode_text_application(text, &[1; 32], None).unwrap()
}

fn answer(records: Vec<Value>, more: Option<u64>) -> Value {
    json!({ "viewer": { "encrypted_backup": { "mailbox": { "messages_from_selected_threads": [{
        "backup_id": "9", "encrypted_messages": records,
        "message_range_info": { "has_more_before": more.is_some(), "next_message_timestamp_ms_before": more.map(|m| m.to_string()) },
    }] } } } })
}

#[test]
fn a_chat_fills_from_the_storage_and_keeps_what_it_has() {
    let fixture = Fixture::new(Some(kept(true)));
    assert_eq!(fixture.stage(), Stage::Joined as i32);
    let now = Instant::now();
    assert_eq!(fixture.shared.ask_sealed(CHAT, i64::MAX, now).0, Older::Stored);
    assert!(fixture.server.asked().is_empty(), "looking asks for nothing");
    let live = InboxMessage { id: "30".into(), thread_id: CHAT.into(), sender_id: FRIEND.into(), body: "live".into(), timestamp_ms: 8_000 };
    persist_expiring(&mut fixture.store(), ACCOUNT, &[], &[live], (&[], 0), &mut 0, "test").unwrap();

    fixture.server.answer(answer(vec![
        record("30", FRIEND, 8_400, &words("the same one")),
        record("20", FRIEND, 7_300, &words("hello")),
        record("10", ACCOUNT, 6_300, &words("hi")),
        record("5", "3", 6_200, &words("a stranger")),
    ], Some(6_000)));
    assert_eq!(fixture.page(), Older::Loaded);
    let payload: Value = serde_json::from_str(fixture.asked()["restore_payload_strings"][0].as_str().unwrap()).unwrap();
    assert_eq!(payload["success"]["reference_timestamp"], "9000");
    assert_eq!(payload["restore_context"]["act_thread_id"], FRIEND);
    let rows = |fixture: &Fixture| fixture.store().history_page(ACCOUNT, CHAT, None, 50).unwrap().messages.into_iter()
        .map(|row| (row.id, row.body, row.timestamp_ms)).collect::<Vec<_>>();
    let mut got = rows(&fixture);
    got.sort();
    assert_eq!(got, [("10".into(), "hi".into(), 6_000), ("20".into(), "hello".into(), 7_000), ("30".into(), "live".into(), 8_000)]);
    let store = fixture.store();
    assert!(store.unread_marks(ACCOUNT).unwrap().is_empty());
    assert_eq!(store.thread_meta(CHAT).unwrap().unwrap().last_activity_ms, 9_000_000);

    // The next page starts where the server said, and the last one ends the chat.
    fixture.server.answer(answer(vec![record("1", FRIEND, 1_000, &words("first"))], None));
    assert_eq!(fixture.page(), Older::Complete);
    let payload: Value = serde_json::from_str(fixture.asked()["restore_payload_strings"][0].as_str().unwrap()).unwrap();
    assert_eq!(payload["success"]["reference_timestamp"], "6001", "so that the one at 6000 comes with it");
    assert_eq!(rows(&fixture).len(), 4);
    assert_eq!(fixture.shared.ask_sealed(CHAT, 0, now).0, Older::Complete);
    assert_eq!(fixture.server.asked().len(), 2);
}

#[test]
fn what_an_earlier_version_left_out_comes_back_once() {
    let fixture = Fixture::new(Some(kept(true)));
    fixture.keys.history_compared(COMPARED, CHAT).erase().unwrap();
    let saved = |id: &str, at: u64| InboxMessage { id: id.into(), thread_id: CHAT.into(), sender_id: FRIEND.into(), body: "saved".into(), timestamp_ms: at };
    persist_expiring(&mut fixture.store(), ACCOUNT, &[], &[saved("50", 50_000), saved("30", 30_000)], (&[], 0), &mut 0, "test").unwrap();
    let pages = || {
        fixture.server.answer(answer(vec![record("50", FRIEND, 50_000, &words("x")), record("45", FRIEND, 45_000, &words("left out"))], Some(40_000)));
        fixture.server.answer(answer(vec![record("35", FRIEND, 35_000, &words("left out")), record("30", FRIEND, 30_000, &words("x"))], Some(30_000)));
    };
    let reference = || {
        let payload: Value = serde_json::from_str(fixture.asked()["restore_payload_strings"][0].as_str().unwrap()).unwrap();
        payload["success"]["reference_timestamp"].as_str().unwrap().parse::<u64>().unwrap()
    };
    // Stopped halfway, it starts over.
    fixture.server.answer(answer(vec![record("50", FRIEND, 50_000, &words("x"))], Some(40_000)));
    assert_eq!(fixture.page(), Older::Failed);
    lock(&fixture.shared.restore).chats.clear();
    pages();
    assert_eq!(fixture.page(), Older::Loaded);
    assert_eq!(fixture.server.asked().len(), 4);
    assert_eq!(reference(), 40_001);
    let ids = fixture.store().history_page(ACCOUNT, CHAT, None, 50).unwrap().messages.into_iter().map(|row| row.id).collect::<HashSet<_>>();
    assert_eq!(ids, ["50", "45", "35", "30"].map(String::from).into());
    // In a later session it goes on from the oldest.
    lock(&fixture.shared.restore).chats.clear();
    fixture.server.answer(answer(vec![], None));
    assert_eq!(fixture.page(), Older::Complete);
    assert_eq!(reference(), 31_000);
}

#[test]
fn opening_a_chat_compares_what_it_has_once_and_reads_nothing_older() {
    let fixture = Fixture::new(Some(kept(true)));
    let file = fixture.keys.history_compared(COMPARED, CHAT);
    file.erase().unwrap();
    let saved = |id: &str, at: u64| InboxMessage { id: id.into(), thread_id: CHAT.into(), sender_id: FRIEND.into(), body: "saved".into(), timestamp_ms: at };
    persist_expiring(&mut fixture.store(), ACCOUNT, &[], &[saved("50", 50_000), saved("30", 30_000)], (&[], 0), &mut 0, "test").unwrap();
    let open = || {
        assert_eq!(fixture.shared.ask_sealed(CHAT, i64::MAX, Instant::now()).0, Older::Stored);
        fixture.settled();
    };
    // An earlier session stopped above 48.
    file.write(b"48000").unwrap();
    fixture.server.answer(answer(vec![record("40", FRIEND, 40_000, &words("skipped"))], Some(30_000)));
    open();
    let payload: Value = serde_json::from_str(fixture.asked()["restore_payload_strings"][0].as_str().unwrap()).unwrap();
    assert_eq!(payload["success"]["reference_timestamp"], "48000");
    assert_eq!(fixture.store().history_page(ACCOUNT, CHAT, None, 50).unwrap().messages.len(), 3);
    assert_eq!(fixture.shared.sealed_state(CHAT).0, Older::Loaded);
    // Neither now nor in a later session is it asked again.
    open();
    lock(&fixture.shared.restore).chats.clear();
    open();
    assert_eq!(fixture.server.asked().len(), 1);
}

#[test]
fn a_restored_message_has_its_reactions_edits_and_unsends() {
    let fixture = Fixture::new(Some(kept(true)));
    let key = |id: &str| MessageKey { id: Some(id.into()), ..MessageKey::default() };
    let react = |id: &str| encode_reaction_application(&Reaction { key: key(id), emoji: "👍".into(), sender_timestamp_ms: Some(7_500) }, &[1; 32]).unwrap();
    let edit = encode_edit_application(&Edit { key: key("20"), new_text: MessageText::plain("better"), timestamp_ms: Some(7_600) }, &[1; 32]).unwrap();
    let unsend = encode_revoke_application(&Revoke { key: key("10") }, &[1; 32]).unwrap();
    // Changes come sealed only, so the parts are given as opened ones.
    let part = |id: &str, sender: &str, time: u64, application: &[u8]| {
        let (application, content) = messenger_protocol::e2ee_message::decode_application_content(application).unwrap();
        Part { sender_id: sender.into(), message_id: id.into(), timestamp_ms: time, application, content }
    };
    let page = vec![
        Restored { message: part("20", FRIEND, 7_000, &words("helo")), attachments: vec![], changes: vec![
            part("21", ACCOUNT, 7_500, &react("20")), part("22", FRIEND, 7_600, &edit),
            part("23", ACCOUNT, 7_700, &react("another")) ] },
        Restored { message: part("10", ACCOUNT, 6_000, &words("oops")), attachments: vec![],
            changes: vec![part("11", ACCOUNT, 6_500, &unsend)] },
    ];
    let mut store = fixture.store();
    assert_eq!(fixture.shared.save_restored(&mut store, ACCOUNT, CHAT, false, page), Ok(2));
    let detail = store.message_detail("20").unwrap();
    assert!(detail.edited && !detail.unsent);
    assert_eq!(detail.reactions.len(), 1);
    assert_eq!(store.message("20").unwrap().unwrap().body, "better");
    assert!(store.message_detail("10").unwrap().unsent);
}

#[test]
fn what_was_to_disappear_stays_gone_and_so_does_what_was_removed_here() {
    let fixture = Fixture::new(Some(kept(true)));
    let part = |id: &str, secs: u32| {
        let (mut application, content) = messenger_protocol::e2ee_message::decode_application_content(&words("x")).unwrap();
        application.ephemeral = Some(messenger_protocol::e2ee_message::application::EphemeralSetting { expiration_secs: secs, ..Default::default() });
        Restored { message: Part { sender_id: FRIEND.into(), message_id: id.into(), timestamp_ms: 7_000, application, content },
            changes: vec![], attachments: vec![] }
    };
    let mut store = fixture.store();
    assert_eq!(fixture.shared.save_restored(&mut store, ACCOUNT, CHAT, false, vec![part("1", 60), part("2", 0)]), Ok(1));
    assert!(store.message("1").unwrap().is_none());
    drop(store);
    assert!(removals::remove_from_device(Some(&fixture.shared), &fixture.dir.join("inbox.sqlite"), ACCOUNT, CHAT, "2"));
    let mut store = fixture.store();
    assert_eq!(fixture.shared.save_restored(&mut store, ACCOUNT, CHAT, false, vec![part("2", 0)]), Ok(0));
    assert!(store.message("2").unwrap().is_none());
}

#[test]
fn a_failed_page_can_be_asked_again_and_a_storage_that_is_gone_is_forgotten() {
    let fixture = Fixture::new(Some(kept(true)));
    assert_eq!(fixture.page(), Older::Failed);
    assert_eq!(fixture.shared.ask_sealed(CHAT, 0, Instant::now()).0, Older::Failed);
    assert_eq!(fixture.server.asked().len(), 1);
    let mut gone = answer(vec![], None);
    gone.pointer_mut("/viewer/encrypted_backup/mailbox/messages_from_selected_threads/0").unwrap()["should_delete_mailbox"] = json!(true);
    fixture.server.answer(gone);
    assert_eq!(fixture.shared.ask_sealed(CHAT, 0, Instant::now() + COOL_DOWN).0, Older::Loading);
    assert_eq!(fixture.settled(), Stage::Failed as i32);
    assert_eq!(fixture.shared.sealed_state(CHAT).0, Older::Unavailable);
    assert!(matches!(fixture.keys.history_device().read(), Ok(None)));
}

#[test]
fn nothing_is_asked_for_before_the_phone_has_joined() {
    let fixture = Fixture::new(None);
    assert_eq!(fixture.shared.ask_sealed(CHAT, 0, Instant::now()).0, Older::Unavailable);
    // No PIN before the storage was looked up.
    assert!(!fixture.shared.start_restore(Job::Pin(Zeroizing::new(b"123456".to_vec()))));
    assert!(!fixture.shared.start_restore(Job::Settle));
    assert!(fixture.server.asked().is_empty());
    fixture.server.answer(json!({ "xfb_backup": null }));
    assert!(fixture.shared.start_restore(Job::Look));
    assert_eq!(fixture.settled(), Stage::NoBackup as i32);
    lock(&fixture.shared.restore).stage = Stage::Ready;
    for pin in [&b"12345"[..], b"1234567", b"12345a", b""] {
        assert!(!fixture.shared.start_restore(Job::Pin(Zeroizing::new(pin.to_vec()))));
    }
    // The refused PIN is not sent twice.
    lock(&fixture.shared.restore).refused = Some(Zeroizing::new(b"123456".to_vec()));
    assert!(!fixture.shared.start_restore(Job::Pin(Zeroizing::new(b"123456".to_vec()))));
    assert_eq!(fixture.server.asked().len(), 1);
    // Without this phone's own chat keys no try is spent.
    assert!(fixture.shared.start_restore(Job::Pin(Zeroizing::new(b"123457".to_vec()))));
    assert_eq!(fixture.settled(), Stage::Failed as i32);
    assert_eq!(fixture.server.asked().len(), 1);
}

#[test]
fn a_lost_answer_to_joining_is_settled_with_the_same_request() {
    let fixture = Fixture::new(Some(kept(false)));
    assert_eq!(fixture.stage(), Stage::Unsettled as i32);
    // Looking or a PIN would start a second device.
    assert!(!fixture.shared.start_restore(Job::Look));
    assert!(fixture.shared.start_restore(Job::Settle));
    assert_eq!(fixture.settled(), Stage::Unsettled as i32);
    fixture.server.answer(json!({ "xfb_eb_add_device": { "device_id": "77" } }));
    assert!(fixture.shared.start_restore(Job::Settle));
    assert_eq!(fixture.settled(), Stage::Joined as i32);
    let variables = |body: &str| body.split('&').find(|field| field.starts_with("variables=")).unwrap().to_owned();
    let asked = fixture.server.asked();
    assert_eq!(variables(&asked[0]), variables(&asked[1]));
    // Kept as a device that joined.
    lock(&fixture.shared.restore).stage = Stage::Unknown;
    fixture.shared.load_restore();
    assert_eq!(fixture.stage(), Stage::Joined as i32);

    let refused = Fixture::new(Some(kept(false)));
    refused.server.answer(json!({ "xfb_eb_add_device": { "code": "NO" } }));
    assert!(refused.shared.start_restore(Job::Settle));
    assert_eq!(refused.settled(), Stage::Failed as i32);
    assert!(matches!(refused.keys.history_device().read(), Ok(None)));
}

#[test]
fn a_trace_is_a_random_uuid() {
    let (one, two) = (trace_id(), trace_id());
    assert_ne!(one, two);
    assert_eq!(one.split('-').map(str::len).collect::<Vec<_>>(), [8, 4, 4, 4, 12]);
    assert_eq!(one.as_bytes()[14], b'4');
}

#[test]
fn a_file_whose_address_ran_out_gets_a_new_one() {
    let fixture = Fixture::new(Some(kept(true)));
    let wrap = |parts: Writer| {
        let mut out = Writer::new();
        out.message(1, &parts);
        out
    };
    let descriptor = |path: &str| {
        let (mut file, mut info, mut both) = (Writer::new(), Writer::new(), Writer::new());
        file.bytes(1, &[1; 32]).bytes(2, &[2; 32]).bytes(3, &[3; 32]).string(4, path);
        info.string(4, "object");
        both.message(1, &file).message(2, &info);
        wrap(wrap(both)).finish()
    };
    let live = InboxMessage { id: "30".into(), thread_id: CHAT.into(), sender_id: FRIEND.into(), body: String::new(), timestamp_ms: 8_000 };
    persist_expiring(&mut fixture.store(), ACCOUNT, &[], &[live], (&[], 0), &mut 0, "test").unwrap();
    let renewed = |path: Value| json!({ "viewer": { "messenger_default_encrypted_backup": { "mailbox": {
        "batch_resigned_attachment_cdn_url": [{ "instance_key": "object", "path": path }] } } } });
    fixture.server.answer(renewed(json!("/v/new.enc?oh=2")));
    let (_, fresh) = fixture.shared.renew_file("30", &descriptor("/v/old.enc"), false, 403).unwrap();
    assert_eq!(*fresh, descriptor("/v/new.enc?oh=2"));
    let asked: Value = serde_json::from_str(fixture.asked()["request"][0]["payload"].as_str().unwrap()).unwrap();
    assert_eq!((&asked["thread_id"], &asked["raw_identifiers"]["otid"]), (&json!(FRIEND), &json!("30")));

    // One the storage does not have is not asked for again.
    fixture.server.answer(renewed(Value::Null));
    for _ in 0..2 {
        assert!(fixture.shared.renew_file("30", &descriptor("/v/old.enc"), false, 403).is_none());
    }
    assert_eq!(fixture.server.asked().len(), 2);
    let alone = Fixture::new(None);
    assert!(alone.shared.renew_file("30", &descriptor("/v/old.enc"), false, 403).is_none());
    assert!(alone.server.asked().is_empty(), "a phone that has not joined asks for nothing");
}
