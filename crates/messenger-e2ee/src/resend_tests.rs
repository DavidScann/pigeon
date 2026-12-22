//! Messages a device could not decrypt, whole-session, in both directions.

use crate::{
    device::StateStore,
    events::DecryptFailureKind,
    fake_server::{FakeServer, MessageAck, PeerDevice, UploadedKeys, parse_upload},
    group::address,
    jid::Jid,
    node::{self, Node},
    send_tests::{PEER, WAIT, confirmed, online_with, own, sent_messages, server_with, us},
    session_tests::{
        DEVICE_ID, Harness, fast_config, harness_with_store,
        receiving::{
            CONTACT, Contact, GROUP, contact, deliver, enc, enc_of, failures, messages, online, stanza,
            text_plaintext, transport_with_skdm,
        },
    },
};
use crate::outgoing::Disappearing;
use std::time::Duration;
use messenger_protocol::e2ee_message::{
    DecodedMessage, EphemeralSetting, Limits, Revoke, common::MessageKey, decode_message, transport::decode_transport, wire::Reader,
};
use rand::rngs::OsRng;

fn retries(h: &Harness) -> Vec<Node> {
    h.server()
        .received_tagged("receipt")
        .into_iter()
        .filter(|r| r.attr_string("type").as_deref() == Some("retry"))
        .cloned()
        .collect()
}

fn count_of(receipt: &Node) -> String {
    receipt.child("retry").unwrap().attr_string("count").unwrap()
}

/// The keys of a retry receipt in the shape of an upload, so a contact can use them.
fn handed_over(receipt: &Node) -> UploadedKeys {
    let keys = receipt.child("keys").unwrap();
    parse_upload(&Node::new("iq").with_children(vec![
        receipt.child("registration").unwrap().clone(),
        keys.child("identity").unwrap().clone(),
        keys.child("skey").unwrap().clone(),
        Node::new("list").with_children(vec![keys.child("key").unwrap().clone()]),
    ]))
}

// --- what we could not read ---------------------------------------------------

#[test]
fn a_message_we_have_no_session_for_is_asked_for_again_and_then_read() {
    let (mut h, upload) = online();
    h.server().store_probe = Some(h.store.clone());
    let mut bob = contact(CONTACT, 3);
    bob.start_session(&upload, 0);
    // The contact thinks we know the session; we never saw it begin.
    let messenger_signal::wire::CiphertextMessage::PreKey(first) = bob.seal(&text_plaintext("lost")) else { panic!() };
    let body = first.message.serialized().to_vec();
    deliver(&mut h, stanza("M1", bob.jid(), vec![enc("msg", body)]));
    assert_eq!(failures(&h), [DecryptFailureKind::NoSession]);
    h.pump_until(50, |h| h.server().received_tagged("ack").len() == 1);

    let asked = retries(&h);
    assert_eq!(asked.len(), 1);
    let receipt = &asked[0];
    assert_eq!(receipt.attr_string("id").as_deref(), Some("M1"));
    assert_eq!(receipt.attr_string("to"), Some(bob.jid().to_string()));
    let retry = receipt.child("retry").unwrap();
    for (key, value) in [("count", "1"), ("id", "M1"), ("t", "1700000001"), ("v", "1")] {
        assert_eq!(retry.attr_string(key).as_deref(), Some(value), "{key}");
    }
    let identity = receipt.child("keys").unwrap().child("device-identity").unwrap();
    assert_eq!(identity.content_bytes().unwrap().len(), 2 + 34 + 66 + 66);
    assert_eq!(node::decode(&node::encode(receipt).unwrap(), &node::Limits::default()).unwrap(), *receipt);
    {
        let server = h.server();
        assert_eq!(server.received_tagged("ack")[0].attr_string("error"), None, "accepted, not refused");
    }

    // The prekey was durable before it was given away, and is for this device only.
    let keys = handed_over(receipt);
    let stored = h.store.load_state().unwrap().unwrap();
    assert!(stored.one_time_prekey(keys.one_time[0].0).is_some());
    assert!(!upload.one_time.iter().any(|(id, _)| *id == keys.one_time[0].0));
    assert!(stored.pending_prekeys(10).is_empty(), "never uploaded as well");
    assert!(!stored.has_seen("M1"));

    // The contact starts over with those keys and sends the same id again.
    bob.start_session(&keys, 0);
    let again = enc_of(&bob.seal(&text_plaintext("lost"))).with_attr("count", "1");
    deliver(&mut h, stanza("M1", bob.jid(), vec![again.clone()]));
    let got = messages(&h);
    assert_eq!(got.len(), 1);
    assert_eq!((got[0].message_id.as_str(), got[0].content.plain_text()), ("M1", Some("lost")));
    assert!(h.client.device().one_time_prekey(keys.one_time[0].0).is_none(), "used once");
    // A further copy is a plain duplicate.
    deliver(&mut h, stanza("M1", bob.jid(), vec![again]));
    assert_eq!(messages(&h).len(), 1);
    assert_eq!(retries(&h).len(), 1);
    assert_eq!(h.client.diagnostics().retries_asked, 1);
}

#[test]
fn asking_stops_and_an_earlier_count_is_carried_on() {
    let (mut h, _) = online();
    let bob = contact(CONTACT, 3);
    let broken = |id: &str| stanza(id, bob.jid(), vec![enc("pkmsg", vec![0x33, 1, 2])]);
    for _ in 0..6 {
        let acks = h.server().received_tagged("ack").len();
        h.server().push_node(&broken("M1"));
        h.pump_until(100, |h| h.server().received_tagged("ack").len() == acks + 1);
    }
    let asked = retries(&h);
    assert_eq!(asked.iter().map(count_of).collect::<Vec<_>>(), ["1", "2", "3", "4"]);
    assert!(asked[0].child("keys").is_none(), "a damaged message alone does not reset the session");
    assert!(asked[1..].iter().all(|r| r.child("keys").is_some()));
    assert!(h.server().received_tagged("ack").iter().all(|a| a.attr("error").is_none()));

    // After a restart the copy itself says how often it was asked for.
    let carried = |id: &str, count: &str| {
        stanza(id, bob.jid(), vec![enc("pkmsg", vec![0x33, 1, 2]).with_attr("count", count)])
    };
    deliver(&mut h, carried("M2", "2"));
    assert_eq!(count_of(retries(&h).last().unwrap()), "3");
    deliver(&mut h, carried("M3", "4"));
    assert_eq!(retries(&h).len(), 5, "enough");
}

#[test]
fn a_group_message_that_stays_closed_is_not_called_read_because_its_key_message_opened() {
    let (mut h, upload) = online();
    let mut bob = contact(CONTACT, 3);
    bob.start_session(&upload, 0);
    let group = bob.group(GROUP);
    let distribution = |bob: &mut Contact| {
        group.create_distribution_message(&mut bob.stores.sender_keys, &mut OsRng).unwrap().serialize()
    };
    let from_group = |id: &str, bob: &Contact, encs: Vec<Node>| {
        stanza(id, Jid::new(GROUP, "g.us"), encs).with_attr("participant", bob.jid())
    };
    let key = distribution(&mut bob);
    let carrier = bob.seal(&transport_with_skdm(None, GROUP, &key));
    let mut sealed = group
        .encrypt(&mut bob.stores.sender_keys, &text_plaintext("closed"), &mut OsRng)
        .unwrap()
        .serialized()
        .to_vec();
    let last = sealed.len() - 1;
    sealed[last] ^= 1;
    deliver(&mut h, from_group("G1", &bob, vec![enc_of(&carrier), enc("skmsg", sealed)]));
    assert!(messages(&h).is_empty());
    assert_eq!(failures(&h), [DecryptFailureKind::BadAuthentication]);
    let asked = retries(&h);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].attr_string("to").as_deref(), Some("123456789@g.us"));
    assert_eq!(asked[0].attr_string("participant"), Some(bob.jid().to_string()));
    assert!(!h.client.device().has_seen("G1"));

    // The answer is one pairwise copy with the key beside the text.
    let key = distribution(&mut bob);
    let application = messenger_protocol::e2ee_message::encode_text_application("closed", &[7; 32], None).unwrap();
    let copy = bob.seal(&transport_with_skdm(Some(&application), GROUP, &key));
    deliver(&mut h, from_group("G1", &bob, vec![enc_of(&copy)]));
    assert_eq!(messages(&h)[0].content.plain_text(), Some("closed"));
    assert!(messages(&h)[0].is_group);
}

#[test]
fn a_storage_failure_hands_out_no_key() {
    let (mut h, _) = online();
    let bob = contact(CONTACT, 3);
    let mut stranger = contact(CONTACT, 4);
    // Any well-formed `msg` from a device without a session.
    let upload = h.server().uploads[0].clone();
    stranger.start_session(&upload, 0);
    let messenger_signal::wire::CiphertextMessage::PreKey(first) = stranger.seal(b"x") else { panic!() };
    h.store.fail_saves(true);
    h.server().push_node(&stanza("M1", bob.jid(), vec![enc("msg", first.message.serialized().to_vec())]));
    h.pump_until(100, |h| h.closed().is_some());
    assert!(retries(&h).is_empty());
}

#[test]
fn handed_out_prekeys_are_bounded() {
    let mut device = crate::session_tests::registered_device();
    device.mark_prekeys_uploaded(crate::device::INITIAL_PREKEYS);
    let before = device.one_time_prekey_count();
    let first = device.retry_prekey(&mut OsRng).unwrap().0;
    for _ in 0..150 {
        device.retry_prekey(&mut OsRng).unwrap();
    }
    assert_eq!(device.one_time_prekey_count(), before + 100);
    assert!(device.one_time_prekey(first).is_none());
    assert!(device.pending_prekeys(10).is_empty());
    // A later batch is uploaded without them.
    device.generate_prekeys(2, &mut OsRng);
    assert_eq!(device.pending_prekeys(10).len(), 2);
}

// --- what others could not read -------------------------------------------------

/// A retry receipt from `peer` about message `id`, with its keys when `keys`.
pub(crate) fn request(peer: &PeerDevice, id: &str, count: u32, keys: bool) -> Node {
    let bundle = peer.bundle_node(true, false);
    let (registration, rest): (Vec<_>, Vec<_>) =
        bundle.children().iter().cloned().partition(|c| c.tag == "registration");
    let mut children = vec![
        Node::new("retry")
            .with_attr("count", count.to_string())
            .with_attr("id", id)
            .with_attr("t", "1700000001")
            .with_attr("v", "1"),
    ];
    children.extend(registration);
    if keys {
        children.push(Node::new("keys").with_children(rest));
    }
    Node::new("receipt")
        .with_attr("id", id)
        .with_attr("type", "retry")
        .with_attr("from", peer.jid())
        .with_children(children)
}

/// Pushes `request` and waits for its acknowledgement; returns the copy, if one was sent.
pub(crate) fn ask(h: &mut Harness, request: &Node) -> Option<Node> {
    let (sent, acks) = (sent_messages(h).len(), h.server().received_tagged("ack").len());
    h.server().push_node(request);
    h.pump_until(100, |h| h.server().received_tagged("ack").len() == acks + 1);
    let all = sent_messages(h);
    assert!(all.len() <= sent + 1);
    all.get(sent).cloned()
}

fn peer(h: &Harness, jid: &Jid) -> usize {
    h.server().peers.iter().position(|p| p.jid() == *jid).unwrap()
}

pub(crate) fn request_from(h: &Harness, jid: &Jid, id: &str, count: u32, keys: bool) -> Node {
    let at = peer(h, jid);
    request(&h.server().peers[at], id, count, keys)
}

pub(crate) fn open(h: &Harness, jid: &Jid, copy: &Node) -> (Vec<u8>, DecodedMessage) {
    let at = peer(h, jid);
    let plaintext = h.server().peers[at].open(&us(), copy.child("enc").unwrap());
    let decoded = decode_message(&plaintext).unwrap();
    (plaintext, decoded)
}

/// Online with resending on, and one text sent to a contact with two devices
/// while our account has another one.
fn sent_one() -> (Harness, String) {
    let mut h = online_with(server_with(&[0, 3], &[2]));
    h.client.set_resending(true);
    let report = h.client.send_text(PEER, "say again", WAIT);
    confirmed(&report.outcome);
    (h, report.message_id)
}

#[test]
fn a_device_that_could_not_read_our_message_gets_the_same_one_again() {
    let (mut h, id) = sent_one();
    let device = Jid::messenger(PEER, 3);
    let original = sent_messages(&h)[0].clone();
    let copy = { let r = request_from(&h, &device, &id, 1, true); ask(&mut h, &r) }.expect("a copy");
    for (key, value) in [
        ("id", id.clone()),
        ("to", device.to_string()),
        ("type", "text".into()),
        ("t", "1700000001".into()),
        ("device_fanout", "false".into()),
    ] {
        assert_eq!(copy.attr_string(key), Some(value), "{key}");
    }
    assert!(copy.child("participants").is_none(), "for this device alone");
    let enc = copy.child("enc").unwrap();
    assert_eq!(enc.attr_string("type").as_deref(), Some("pkmsg"), "a new session from its keys");
    assert_eq!(enc.attr_string("count").as_deref(), Some("1"));
    assert_eq!(copy.child("franking"), original.child("franking"), "the same message");
    assert_eq!(open(&h, &device, &copy).1.content.plain_text(), Some("say again"));

    // Our own other device also learns which chat it was sent to.
    let mine = Jid::messenger(own(), 2);
    let r = request_from(&h, &mine, &id, 1, true).with_attr("recipient", Jid::new(PEER, "msgr"));
    let copy = ask(&mut h, &r).expect("a copy");
    assert_eq!(copy.attr_string("recipient"), Some(format!("{PEER}@msgr")));
    let (plaintext, decoded) = open(&h, &mine, &copy);
    assert_eq!(decoded.content.plain_text(), Some("say again"));
    let layer = decode_transport(&mut Reader::new(&plaintext, Limits::default()).unwrap()).unwrap();
    assert_eq!(layer.meta.dsm.unwrap().destination_jid, Some(format!("{PEER}@msgr")));
    assert_eq!(h.client.diagnostics().resends, 2);
    assert_eq!(h.client.diagnostics().sends_transmitted, 1, "still one send");
}

#[test]
fn a_request_after_a_restart_is_still_answered() {
    let (h, id) = sent_one();
    let state = h.store.load_state().unwrap().unwrap();
    let store = h.store.clone();
    // The same devices are still there; only our process is new.
    let mut server = FakeServer::new();
    server.prekey_count = 99;
    server.peers = std::mem::take(&mut h.server().peers);
    let mut h = harness_with_store(state, server, fast_config(), store);
    h.go_online();
    h.client.set_resending(true);
    let device = Jid::messenger(PEER, 0);
    let r = request_from(&h, &device, &id, 1, true);
    let copy = ask(&mut h, &r).expect("a copy");
    assert_eq!(open(&h, &device, &copy).1.content.plain_text(), Some("say again"));
}

#[test]
fn only_a_device_the_message_was_for_and_whose_identity_we_know_gets_a_copy() {
    let (mut h, id) = sent_one();
    let known = Jid::messenger(PEER, 3);
    let refused = |h: &mut Harness, r: Node, why: &str| assert!(ask(h, &r).is_none(), "{why}");

    // A device added after the send, and a stranger: a forged request must not
    // turn into a readable copy.
    for (user, device) in [(PEER, 8), ("300000000000003", 0)] {
        let forged = request(&PeerDevice::new(user, device), &id, 1, true);
        refused(&mut h, forged, "not addressed");
    }
    // The right device with another identity.
    refused(&mut h, request(&PeerDevice::new(PEER, 3), &id, 1, true), "identity");
    let r = request_from(&h, &known, "1234567890", 1, true);
    refused(&mut h, r, "unknown message");
    // The stranger claims to ask from the contact's chat.
    let r = request(&PeerDevice::new("300000000000003", 0), &id, 1, true).with_attr("recipient", Jid::new(PEER, "msgr"));
    refused(&mut h, r, "someone else's chat");
    // Without the parts that name it.
    let bare = Node::new("receipt").with_attr("id", id.as_str()).with_attr("type", "retry").with_attr("from", known.clone());
    refused(&mut h, bare, "no retry element");
    assert_eq!(h.client.diagnostics().resends, 0);
    assert!(h.client.is_online());
}

#[test]
fn copies_are_limited_and_need_sending_to_be_on() {
    let (mut h, id) = sent_one();
    let device = Jid::messenger(PEER, 3);
    h.client.set_resending(false);
    let r = request_from(&h, &device, &id, 1, true);
    assert!(ask(&mut h, &r).is_none(), "sending is off");
    h.client.set_resending(true);
    // The count is the requester's claim; ours decides.
    let given = (0..7).filter(|_| ask(&mut h, &r).is_some()).count();
    assert_eq!(given, 4);
    // Without keys the existing session is used.
    let other = Jid::messenger(PEER, 0);
    let r = request_from(&h, &other, &id, 1, false);
    let copy = ask(&mut h, &r).expect("a copy");
    assert_eq!(open(&h, &other, &copy).1.content.plain_text(), Some("say again"));
}

#[test]
fn a_message_taken_back_or_refused_is_never_given_out_again() {
    let (mut h, id) = sent_one();
    let device = Jid::messenger(PEER, 3);
    let revoke = Revoke { key: MessageKey { id: Some(id.clone()), from_me: Some(true), ..MessageKey::default() } };
    confirmed(&h.client.send_unsend(PEER, &revoke, WAIT).outcome);
    let r = request_from(&h, &device, &id, 1, true);
    assert!(ask(&mut h, &r).is_none());
    assert!(h.store.load_state().unwrap().unwrap().sent_messages().len() == 1, "only the unsend is kept");
    // The unsend itself can be asked for, and says what it is.
    let unsend = sent_messages(&h).last().unwrap().attr_string("id").unwrap();
    let r = request_from(&h, &device, &unsend, 1, true);
    let copy = ask(&mut h, &r).expect("a copy");
    assert_eq!(copy.attr_string("edit").as_deref(), Some("7"));
    assert_eq!(copy.child("enc").unwrap().attr_string("decrypt-fail").as_deref(), Some("hide"));

    h.server().message_ack = MessageAck::Error(463);
    let refused = h.client.send_text(PEER, "refused", WAIT).message_id;
    let r = request_from(&h, &device, &refused, 1, true);
    assert!(ask(&mut h, &r).is_none());
}

#[test]
fn a_storage_failure_gives_out_no_copy() {
    let (mut h, id) = sent_one();
    let r = request_from(&h, &Jid::messenger(PEER, 3), &id, 1, true);
    h.store.fail_saves(true);
    h.server().push_node(&r);
    h.pump_until(100, |h| h.closed().is_some());
    assert_eq!(sent_messages(&h).len(), 1);
}

#[test]
fn a_group_member_gets_the_message_with_our_key_but_someone_who_left_does_not() {
    let group = address("900000000000009");
    const OTHER: &str = "300000000000003";
    let mut server = server_with(&[3], &[]);
    server.peers.push(PeerDevice::new(OTHER, 1));
    server.device_lists.insert(OTHER.into(), vec![1]);
    server.groups.insert(group.clone(), vec![own(), PEER.into(), OTHER.into()]);
    let mut h = online_with(server);
    h.client.set_resending(true);
    let id = h.client.send_text(&group, "to everyone", WAIT).message_id;
    let in_group = |h: &Harness, jid: &Jid, id: &str| {
        let mut r = request_from(h, jid, id, 1, true);
        r.attrs.retain(|(key, _)| key != "from");
        r.with_attr("from", Jid::parse(&group).unwrap()).with_attr("participant", jid.clone())
    };
    let (member, leaver) = (Jid::messenger(PEER, 3), Jid::messenger(OTHER, 1));
    let r = in_group(&h, &member, &id);
    let copy = ask(&mut h, &r).expect("a copy");
    assert_eq!(copy.attr_string("to").as_deref(), Some(group.as_str()));
    assert_eq!(copy.attr_string("participant"), Some(member.to_string()));
    assert_eq!(copy.attr("device_fanout"), None);
    let (plaintext, decoded) = open(&h, &member, &copy);
    assert_eq!(decoded.content.plain_text(), Some("to everyone"));
    let layer = decode_transport(&mut Reader::new(&plaintext, Limits::default()).unwrap()).unwrap();
    let key = layer.meta.sender_key_distribution.unwrap();
    assert_eq!(key.group_id.as_deref(), Some(group.as_str()));
    assert!(!key.distribution_message.is_empty());

    // Someone leaves; the next message replaces our key and closes the old way in.
    h.server().groups.insert(group.clone(), vec![own(), PEER.into()]);
    h.server().push_node(&Node::new("notification").with_attr("id", "N1").with_attr("type", "w:gp2")
        .with_attr("from", Jid::parse(&group).unwrap()));
    h.pump_until(50, |h| h.server().received_tagged("ack").len() == 2);
    let later = h.client.send_text(&group, "without them", WAIT).message_id;
    for id in [&id, &later] {
        let r = in_group(&h, &leaver, id);
        assert!(ask(&mut h, &r).is_none());
    }
}

#[test]
fn kept_messages_are_bounded_and_old_state_still_loads() {
    let mut h = online_with(server_with(&[3], &[]));
    let long = "x".repeat(9_000);
    for _ in 0..12 {
        h.client.send_text(PEER, &long, WAIT);
    }
    let kept = h.client.device().sent_messages().len();
    assert!((1..8).contains(&kept), "{kept}");
    for _ in 0..70 {
        h.client.send_text(PEER, "x", WAIT);
    }
    assert_eq!(h.client.device().sent_messages().len(), 64);

    // A state from before these fields existed.
    let bytes = h.store.load().unwrap().unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for field in ["sent_messages", "retry_prekeys"] {
        assert!(value.as_object_mut().unwrap().remove(field).is_some());
    }
    let old = crate::device::DeviceState::from_bytes(&serde_json::to_vec(&value).unwrap()).unwrap();
    assert_eq!(old.sent_messages().len(), 0);
    assert_eq!(old.wa_device_id(), Some(DEVICE_ID));
}

#[test]
fn nothing_printed_for_a_kept_message_contains_it() {
    let (h, _) = sent_one();
    let shown = format!("{:?} {:?}", h.client, h.client.device());
    assert!(!shown.contains("say again") && !shown.contains(PEER), "{shown}");
}

// --- disappearing messages ------------------------------------------------------

/// Longer than the fake server's fixed clock lies in the past.
const AGES: u64 = 1_000_000_000_000;

fn timer(keep_ms: u64) -> Disappearing {
    let setting = EphemeralSetting { expiration_secs: 86_400, setting_timestamp: Some(1_700_000_000), reset: None, kind: 3 };
    Disappearing { setting, keep_ms }
}

fn sent_timed(keep_ms: u64, ack: Option<MessageAck>, wait: Duration) -> (Harness, String) {
    let mut h = online_with(server_with(&[0, 3], &[2]));
    h.client.set_resending(true);
    if let Some(ack) = ack {
        h.server().message_ack = ack;
    }
    let report = h.client.timed(Some(timer(keep_ms)), |client| client.send_text(PEER, "say again", wait));
    (h, report.message_id)
}

fn kept(h: &Harness) -> (usize, usize) {
    let stored = h.store.load_state().unwrap().unwrap();
    (h.client.device().sent_messages().len(), stored.sent_messages().len())
}

#[test]
fn a_copy_sent_again_before_the_deadline_states_the_same_setting() {
    let (mut h, id) = sent_timed(AGES, None, WAIT);
    assert_eq!(kept(&h), (1, 1));
    let device = Jid::messenger(PEER, 3);
    let copy = { let r = request_from(&h, &device, &id, 1, true); ask(&mut h, &r) }.expect("a copy");
    assert_eq!(open(&h, &device, &copy).1.application.ephemeral, Some(timer(0).setting));
}

#[test]
fn a_kept_copy_goes_when_the_server_time_says_the_message_has() {
    // Sent a moment ago by our clock, but the server's time is long past the minute it lasts.
    let (mut h, id) = sent_timed(60_000, None, WAIT);
    h.client.pump(Duration::from_millis(1));
    assert_eq!(kept(&h), (0, 0));
    let device = Jid::messenger(PEER, 3);
    let request = request_from(&h, &device, &id, 1, true);
    assert_eq!(ask(&mut h, &request), None);
}

#[test]
fn a_message_of_unknown_outcome_is_never_sealed_again_after_its_deadline() {
    let (mut h, id) = sent_timed(1_000, Some(MessageAck::Silent), Duration::from_millis(20));
    assert_eq!(kept(&h), (1, 1), "still within its time");
    let request = request_from(&h, &Jid::messenger(PEER, 3), &id, 1, true);
    std::thread::sleep(Duration::from_millis(1_100));
    // Refused even before anything swept it, then swept and stored.
    let sent = sent_messages(&h).len();
    assert!(h.client.on_retry_request(&request));
    assert_eq!((sent_messages(&h).len(), h.client.diagnostics().resends), (sent, 0));
    h.client.pump(Duration::from_millis(1));
    assert_eq!(kept(&h), (0, 0));
}

#[test]
fn a_copy_without_a_timer_is_stored_as_before() {
    let (h, _) = sent_one();
    let state = h.store.load_state().unwrap().unwrap().to_bytes();
    assert_eq!(kept(&h), (1, 1));
    assert!(!state.windows(10).any(|w| w == b"expires_ms"));
}
