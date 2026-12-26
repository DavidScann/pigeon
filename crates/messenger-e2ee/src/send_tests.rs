//! Sending a text message, whole-session: the real client against the fake
//! server, with synthetic devices that open what we send with
//! `messenger-signal` alone.

use crate::{
    device::MemoryStateStore,
    diagnostics::{ErrorKind, Phase},
    events::ClientEvent,
    fake_server::{FakeServer, MessageAck, PeerDevice},
    jid::Jid,
    node::Node,
    send::{
        Confirmation, NotSentReason, SendOutcome, UnconfirmedReason, franking_tag,
        participant_hash,
    },
    session_tests::{
        ACCOUNT, DEVICE_ID, Harness, fast_config, harness_with, harness_with_store,
        registered_device,
    },
};
use messenger_protocol::e2ee_message::{
    Content, DecodedMessage, EphemeralSetting, SyncAction, common::MessageKey, decode_message, encode_text_application, encode_timer_application,
    encode_transport,
};
use messenger_signal::store::ProtocolAddress;
use rand::rngs::OsRng;
use std::time::Duration;

pub(crate) const PEER: &str = "200000000000002";
pub(crate) const WAIT: Duration = Duration::from_millis(400);

pub(crate) fn us() -> ProtocolAddress {
    ProtocolAddress::new(ACCOUNT.to_string(), u32::from(DEVICE_ID))
}

pub(crate) fn own() -> String {
    ACCOUNT.to_string()
}

/// A server that knows `peer_devices` of the contact and `own_extra` other
/// devices of our account, and holds enough prekeys that we upload nothing.
pub(crate) fn server_with(peer_devices: &[u16], own_extra: &[u16]) -> FakeServer {
    let mut server = FakeServer::new();
    server.prekey_count = 99;
    for device in peer_devices {
        server.peers.push(PeerDevice::new(PEER, *device));
    }
    for device in own_extra {
        server.peers.push(PeerDevice::new(&own(), *device));
    }
    server.device_lists.insert(PEER.to_owned(), peer_devices.to_vec());
    let mut mine = vec![DEVICE_ID];
    mine.extend_from_slice(own_extra);
    server.device_lists.insert(own(), mine);
    server
}

pub(crate) fn online_with(server: FakeServer) -> Harness {
    let mut h = harness_with(registered_device(), server, fast_config());
    h.go_online();
    h
}

pub(crate) fn sent_messages(h: &Harness) -> Vec<Node> {
    h.server().received_tagged("message").into_iter().cloned().collect()
}

pub(crate) fn iq_count(h: &Harness, xmlns: &str) -> usize {
    h.server().received_iqs(xmlns).len()
}

/// What one device got out of a `<message>` stanza.
struct Opened {
    device: Jid,
    enc_type: String,
    plaintext: Vec<u8>,
    decoded: DecodedMessage,
}

fn open_all(h: &Harness, stanza: &Node) -> Vec<Opened> {
    let mut server = h.server();
    stanza
        .child("participants")
        .unwrap()
        .children()
        .iter()
        .map(|to| {
            let device = to.attr_jid("jid").unwrap();
            let enc = to.child("enc").unwrap();
            let peer = server
                .peers
                .iter_mut()
                .find(|p| p.jid() == device)
                .unwrap_or_else(|| panic!("no synthetic device for {device}"));
            let plaintext = peer.open(&us(), enc);
            let decoded = decode_message(&plaintext).unwrap();
            Opened {
                device,
                enc_type: enc.attr_string("type").unwrap(),
                plaintext,
                decoded,
            }
        })
        .collect()
}

pub(crate) fn confirmed(outcome: &SendOutcome) -> &Confirmation {
    match outcome {
        SendOutcome::Confirmed(c) => c,
        other => panic!("expected Confirmed, got {other:?}"),
    }
}

pub(crate) fn not_sent(outcome: &SendOutcome) -> NotSentReason {
    match outcome {
        SendOutcome::NotSent(reason) => *reason,
        other => panic!("expected NotSent, got {other:?}"),
    }
}

// --- the round trip -------------------------------------------------------------

#[test]
fn a_first_text_reaches_every_peer_device_and_our_other_device_correctly_framed() {
    let mut h = online_with(server_with(&[0, 3], &[2]));
    h.server().store_probe = Some(h.store.clone());
    let report = h.client.send_text(PEER, "hello there", WAIT);
    let ack = confirmed(&report.outcome);
    assert_eq!(ack.server_time, Some(1_700_000_050));
    assert!(!ack.devices_stale);

    // Exactly one message stanza, with the documented shape.
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 1);
    let stanza = &sent[0];
    assert_eq!(stanza.attr_string("id").as_deref(), Some(report.message_id.as_str()));
    let id: u64 = report.message_id.parse().unwrap();
    assert_eq!(id & 0xfff, 42, "OTID tail");
    assert_eq!(stanza.attr_string("type").as_deref(), Some("text"));
    assert_eq!(stanza.attr_string("to"), Some(format!("{PEER}@msgr")));
    let request_id = stanza.child("trace").unwrap().child("request_id").unwrap();
    assert_eq!(request_id.content_bytes().unwrap().len(), 16);

    // Targets: both peer devices and our *other* device, never this device.
    let opened = open_all(&h, stanza);
    let mut targets: Vec<String> = opened.iter().map(|o| o.device.to_string()).collect();
    targets.sort();
    let mut expected = [format!("{PEER}:3@msgr"), format!("{PEER}@msgr"), format!("{ACCOUNT}:2@msgr")];
    expected.sort();
    assert_eq!(targets, expected);
    assert!(opened.iter().all(|o| o.device != Jid::messenger(own(), DEVICE_ID)));
    // No session existed: all pre-key messages.
    assert!(opened.iter().all(|o| o.enc_type == "pkmsg"));

    let mut keys = Vec::new();
    for o in &opened {
        assert_eq!(o.decoded.content.plain_text(), Some("hello there"));
        // Padding: n bytes of value n, 1..=15.
        let n = o.decoded.transport.padding_len;
        assert!((1..=15).contains(&n));
        assert!(o.plaintext.windows(n).any(|w| w.iter().all(|b| usize::from(*b) == n)));
        // DSM only for our own device, naming the peer's chat.
        let dsm = o.decoded.transport.dsm.as_ref();
        if o.device.user == own() {
            assert_eq!(dsm.unwrap().destination_jid, Some(format!("{PEER}@msgr")));
        } else {
            assert!(dsm.is_none(), "peer devices get no DSM");
        }
        keys.push(o.decoded.application.franking_key.clone().unwrap());
    }
    // One application message, one franking key, one tag over its bytes.
    assert!(keys.iter().all(|k| *k == keys[0]));
    let key: [u8; 32] = keys[0].clone().try_into().unwrap();
    let application = encode_text_application("hello there", &key, None).unwrap();
    let tag = stanza.child("franking").unwrap().child("franking_tag").unwrap();
    assert_eq!(tag.content_bytes().unwrap(), franking_tag(&key, &application));

    // Persisted before it left: what the server saw stored at arrival is the
    // final state, with all three sessions in it.
    let at_arrival = h.server().state_at_message[0].clone().expect("state was stored");
    assert_eq!(at_arrival, h.client.device().to_bytes().to_vec());
    assert_eq!(h.store.load_state().unwrap().unwrap().session_count(), 3);
    assert_eq!(h.client.diagnostics().sends_transmitted, 1);
    assert_eq!(h.client.diagnostics().sends_confirmed, 1);

    // One lookup of devices (both users at once), one prekey query.
    assert_eq!(iq_count(&h, "fbid:devices"), 1);
    assert_eq!(iq_count(&h, "encrypt"), 2, "the connect-time count query, then one key query");
}

#[test]
fn a_device_with_a_session_gets_msg_and_a_new_device_gets_pkmsg() {
    // Device 3 writes to us first, so we hold a session with it. Device 4 is new.
    let mut server = server_with(&[3, 4], &[]);
    server.prekey_count = 0; // upload prekeys so device 3 can start a session
    let mut h = harness_with(registered_device(), server, fast_config());
    h.go_online();
    let upload = h.server().uploads[0].clone();
    let hello = {
        let mut server = h.server();
        let peer = &mut server.peers[0];
        peer.start_session(&us(), &upload, 0);
        let plaintext = crate::fake_server::text_transport("hi from 3");
        let sealed = peer.seal(&us(), &plaintext);
        Node::new("message")
            .with_attr("id", "IN1")
            .with_attr("from", peer.jid())
            .with_attr("t", "1700000001")
            .with_children(vec![
                Node::new("enc")
                    .with_attr("v", "3")
                    .with_attr("type", sealed.enc_type())
                    .with_bytes(sealed.serialize()),
            ])
    };
    h.server().push_node(&hello);
    h.pump_until(200, |h| !h.server().received_tagged("receipt").is_empty());

    let report = h.client.send_text(PEER, "reply", WAIT);
    confirmed(&report.outcome);
    let opened = open_all(&h, &sent_messages(&h)[0]);
    let kind = |device: u16| {
        opened
            .iter()
            .find(|o| o.device == Jid::messenger(PEER, device))
            .unwrap()
            .enc_type
            .clone()
    };
    assert_eq!(kind(3), "msg", "an established session sends plain Signal messages");
    assert_eq!(kind(4), "pkmsg", "a new device gets a pre-key message");
    // Only the device we had no session with was asked for a bundle.
    let queries = h.server().received_iqs("encrypt").len();
    assert_eq!(queries, 2 /* count + upload at connect */ + 1);
    let last = h.server().received_iqs("encrypt").last().unwrap().child("key").unwrap().clone();
    assert_eq!(last.children().len(), 1);
    assert_eq!(last.children()[0].attr_jid("jid"), Some(Jid::messenger(PEER, 4)));
}

#[test]
fn later_sends_reuse_the_session_and_the_cached_devices() {
    let mut h = online_with(server_with(&[0], &[]));
    let first = h.client.send_text(PEER, "one", WAIT);
    let second = h.client.send_text(PEER, "two", WAIT);
    confirmed(&first.outcome);
    confirmed(&second.outcome);
    assert_ne!(first.message_id, second.message_id);
    assert!(first.message_id.parse::<u64>().unwrap() < second.message_id.parse::<u64>().unwrap());
    assert_eq!(iq_count(&h, "fbid:devices"), 1, "devices are cached");
    assert_eq!(iq_count(&h, "encrypt"), 2, "count at connect, then one bundle fetch for the one new device");
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 2);
    // The peer opens both in order (the session keeps sending pkmsg until it
    // answers, which is fine for a pre-key message on the same base key).
    for (stanza, text) in sent.iter().zip(["one", "two"]) {
        let opened = open_all(&h, stanza);
        assert_eq!(opened[0].decoded.content.plain_text(), Some(text));
    }
}

#[test]
fn padding_varies_and_stays_in_range_over_many_sends() {
    let mut h = online_with(server_with(&[0], &[]));
    let mut lengths = std::collections::BTreeSet::new();
    for n in 0..40 {
        let report = h.client.send_text(PEER, &format!("m{n}"), WAIT);
        confirmed(&report.outcome);
    }
    for stanza in sent_messages(&h) {
        for o in open_all(&h, &stanza) {
            lengths.insert(o.decoded.transport.padding_len);
        }
    }
    assert!(lengths.iter().all(|n| (1..=15).contains(n)));
    assert!(lengths.len() >= 5, "padding was not constant: {lengths:?}");
}

#[test]
fn a_prekey_bundle_without_a_one_time_key_still_starts_a_session() {
    let mut server = server_with(&[0], &[]);
    server.omit_one_time_keys = true;
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "no otk", WAIT);
    confirmed(&report.outcome);
    let opened = open_all(&h, &sent_messages(&h)[0]);
    assert_eq!(opened[0].decoded.content.plain_text(), Some("no otk"));
}

#[test]
fn text_is_unicode_safe_end_to_end() {
    let mut h = online_with(server_with(&[0], &[2]));
    let text = "héllo wörld 👍\nsecond line";
    confirmed(&h.client.send_text(PEER, text, WAIT).outcome);
    for o in open_all(&h, &sent_messages(&h)[0]) {
        assert_eq!(o.decoded.content.plain_text(), Some(text));
    }
}

#[test]
fn messages_arriving_while_a_send_waits_are_processed_normally() {
    let mut h = online_with(server_with(&[0], &[]));
    h.server().message_ack = MessageAck::Silent;
    // An unreadable stanza arrives during the wait; the client nacks it and
    // the wait carries on to its own timeout.
    h.server().push_node(&Node::new("message").with_attr("id", "X").with_attr("from", Jid::messenger(PEER, 0)));
    let report = h.client.send_text(PEER, "x", Duration::from_millis(60));
    assert_eq!(report.outcome, SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut));
    assert_eq!(h.server().received_tagged("ack").len(), 1, "the stray stanza was answered");
    let events = h.pump();
    assert!(events.iter().any(|e| matches!(e, ClientEvent::DecryptFailed(_))));
}

// --- at most once -----------------------------------------------------------------

#[test]
fn a_server_error_is_rejected_and_nothing_is_ever_resent() {
    let mut server = server_with(&[0], &[]);
    server.message_ack = MessageAck::Error(479);
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "refused", WAIT);
    assert_eq!(report.outcome, SendOutcome::Rejected { code: Some(479) });
    for _ in 0..40 {
        h.pump();
    }
    assert_eq!(sent_messages(&h).len(), 1, "no automatic retry");
    assert_eq!(h.client.diagnostics().sends_rejected, 1);
    // The device list is looked up afresh next time, since it may be why.
    h.server().message_ack = MessageAck::Ok { phash: None };
    confirmed(&h.client.send_text(PEER, "next", WAIT).outcome);
    assert_eq!(iq_count(&h, "fbid:devices"), 2);
    assert_eq!(sent_messages(&h).len(), 2, "the second is a new request with its own id");
}

#[test]
fn a_timeout_is_unconfirmed_and_nothing_is_ever_resent() {
    let mut server = server_with(&[0], &[]);
    server.message_ack = MessageAck::Silent;
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "maybe", Duration::from_millis(80));
    assert_eq!(report.outcome, SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut));
    assert!(report.outcome.was_transmitted());
    for _ in 0..60 {
        h.pump();
    }
    assert_eq!(sent_messages(&h).len(), 1, "no resend after the timeout");
    // A late ack changes nothing and is ignored quietly.
    let id = report.message_id.clone();
    h.server().push_node(
        &Node::new("ack").with_attr("class", "message").with_attr("id", id),
    );
    for _ in 0..10 {
        h.pump();
    }
    assert!(h.client.is_online());
    assert_eq!(sent_messages(&h).len(), 1);
    assert_eq!(h.client.diagnostics().sends_unconfirmed, 1);
    assert_eq!(h.client.diagnostics().sends_transmitted, 1);
}

#[test]
fn a_socket_closed_after_transmission_is_unconfirmed_and_a_reconnect_sends_nothing_again() {
    let mut server = server_with(&[0], &[]);
    server.message_ack = MessageAck::Close(Some(1006));
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "once", WAIT);
    assert_eq!(report.outcome, SendOutcome::Unconfirmed(UnconfirmedReason::ConnectionClosed));
    assert_eq!(sent_messages(&h).len(), 1);
    assert_eq!(h.client.phase(), Phase::Closed);

    // Reconnect: a new client from the stored state against a new server.
    // It knows nothing of the old request and transmits no message.
    let store: MemoryStateStore = h.store.clone();
    let device = store.load_state().unwrap().unwrap();
    let mut again = harness_with_store(device, server_with(&[0], &[]), fast_config(), store);
    again.go_online();
    for _ in 0..60 {
        again.pump();
    }
    assert!(sent_messages(&again).is_empty(), "nothing resent on reconnect");
    assert_eq!(sent_messages(&h).len(), 1, "and the first connection still saw exactly one");
}

#[test]
fn a_connection_that_fails_while_the_stanza_leaves_is_unconfirmed_not_not_sent() {
    // The device list and the session are ready, so the only thing left to do is to
    // transmit; the socket then refuses. Whether the bytes left is unknowable.
    let mut h = online_with(server_with(&[0], &[]));
    confirmed(&h.client.send_text(PEER, "warm", WAIT).outcome);
    h.server().close(Some(1006));
    let report = h.client.send_text(PEER, "unknowable", WAIT);
    assert_eq!(report.outcome, SendOutcome::Unconfirmed(UnconfirmedReason::ConnectionClosed));
    assert_eq!(h.client.diagnostics().sends_transmitted, 2);
    assert_eq!(sent_messages(&h).len(), 1, "the fake saw only the first");
    // A closed client sends nothing, whatever it is asked.
    let after = h.client.send_text(PEER, "later", WAIT);
    assert_eq!(not_sent(&after.outcome), NotSentReason::NotOnline);
    assert_eq!(h.client.diagnostics().sends_transmitted, 2);
}

pub(crate) fn assert_nothing_transmitted(h: &Harness, report: &crate::send::SendReport) {
    assert!(!report.outcome.was_transmitted());
    assert!(sent_messages(h).is_empty(), "a NotSent request put no message on the wire");
    assert_eq!(h.client.diagnostics().sends_transmitted, 0);
    assert_eq!(h.client.diagnostics().sends_not_sent, 1);
    let last = h.client.diagnostics().last_error.unwrap();
    assert_eq!(last.kind, ErrorKind::Send);
    assert_eq!(last.detail, Some(not_sent(&report.outcome).code()));
}

#[test]
fn not_sent_when_the_contact_has_no_devices() {
    let mut server = server_with(&[], &[]);
    server.device_lists.insert(PEER.to_owned(), Vec::new());
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::NoDevices);
    assert_nothing_transmitted(&h, &report);
}

#[test]
fn not_sent_when_the_device_lookup_fails_or_times_out() {
    let mut server = server_with(&[0], &[]);
    server.devices_error = Some(500);
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::DeviceLookupFailed { code: Some(500) });
    assert_nothing_transmitted(&h, &report);

    let mut server = server_with(&[0], &[]);
    server.answer_devices = false;
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", Duration::from_millis(60));
    assert_eq!(not_sent(&report.outcome), NotSentReason::DeviceLookupTimedOut);
    assert_nothing_transmitted(&h, &report);

    // A user the server does not know.
    let mut server = server_with(&[0], &[]);
    server.device_lists.remove(PEER);
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::DeviceLookupFailed { code: Some(404) });
    assert_nothing_transmitted(&h, &report);
}

#[test]
fn not_sent_when_no_bundle_can_be_had() {
    // Left out of the answer.
    let mut server = server_with(&[0, 3], &[]);
    server.hide_bundles.insert(Jid::messenger(PEER, 3).to_string());
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::BundleUnavailable);
    assert_nothing_transmitted(&h, &report);

    // Answered with an error for the whole query.
    let mut server = server_with(&[0], &[]);
    server.keys_error = Some(406);
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::BundleUnavailable);
    assert_nothing_transmitted(&h, &report);

    // Never answered.
    let mut server = server_with(&[0], &[]);
    server.answer_keys = false;
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", Duration::from_millis(60));
    assert_eq!(not_sent(&report.outcome), NotSentReason::BundleTimedOut);
    assert_nothing_transmitted(&h, &report);

    // A device the server has no keys for (an error entry).
    let mut server = server_with(&[0], &[]);
    server.peers.clear();
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::BundleUnavailable);
    assert_nothing_transmitted(&h, &report);
}

#[test]
fn not_sent_when_a_bundle_signature_does_not_verify() {
    let mut server = server_with(&[0], &[]);
    server.corrupt_bundles.insert(Jid::messenger(PEER, 0).to_string());
    let mut h = online_with(server);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::BadBundle);
    assert_nothing_transmitted(&h, &report);
    assert_eq!(h.client.device().session_count(), 0, "no session from a bad bundle");
}

#[test]
fn an_identity_that_differs_from_the_stored_one_is_an_error_and_is_not_replaced() {
    let mut server = server_with(&[0, 3], &[]);
    // We trusted another key for device 3 earlier.
    let old = *messenger_signal::KeyPair::generate(&mut OsRng).public();
    let mut device = registered_device();
    {
        use messenger_signal::store::IdentityStore;
        device
            .stores()
            .identities
            .save_identity(&ProtocolAddress::new(PEER, 3), &old)
            .unwrap();
    }
    server.prekey_count = 99;
    let mut h = harness_with(device, server, fast_config());
    h.go_online();
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(
        not_sent(&report.outcome),
        NotSentReason::IdentityChanged { own_device: false }
    );
    assert_nothing_transmitted(&h, &report);
    // The stored identity is still the old one, and no session was made for it.
    let address = ProtocolAddress::new(PEER, 3);
    assert_eq!(h.client.device().remote_identity(&address), Some(old));
    assert!(!h.client.device().has_session(&address));
    // Asking again gives the same answer: nothing was silently accepted.
    let again = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(
        not_sent(&again.outcome),
        NotSentReason::IdentityChanged { own_device: false }
    );
    assert!(sent_messages(&h).is_empty());
    assert_eq!(h.client.diagnostics().sends_transmitted, 0);
}

#[test]
fn a_changed_identity_on_our_own_other_device_is_reported_as_such() {
    let server = server_with(&[0], &[2]);
    let old = *messenger_signal::KeyPair::generate(&mut OsRng).public();
    let mut device = registered_device();
    {
        use messenger_signal::store::IdentityStore;
        device
            .stores()
            .identities
            .save_identity(&ProtocolAddress::new(own(), 2), &old)
            .unwrap();
    }
    let mut h = harness_with(device, server, fast_config());
    h.go_online();
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::IdentityChanged { own_device: true });
    assert!(sent_messages(&h).is_empty());
}

#[test]
fn not_sent_for_invalid_requests_and_an_offline_client() {
    let mut h = online_with(server_with(&[0], &[]));
    for peer in ["", "abc", "12 3"] {
        let report = h.client.send_text(peer, "x", WAIT);
        assert_eq!(not_sent(&report.outcome), NotSentReason::InvalidRecipient, "{peer:?}");
    }
    for text in ["", &"x".repeat(70_000)] {
        let report = h.client.send_text(PEER, text, WAIT);
        assert_eq!(not_sent(&report.outcome), NotSentReason::InvalidText);
    }
    assert!(sent_messages(&h).is_empty());
    assert_eq!(iq_count(&h, "fbid:devices"), 0, "nothing was even looked up");
    assert_eq!(h.client.diagnostics().sends_transmitted, 0);

    // Not online yet.
    let mut early = harness_with(registered_device(), server_with(&[0], &[]), fast_config());
    let report = early.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::NotOnline);
    assert!(sent_messages(&early).is_empty());
}

#[test]
fn not_sent_when_the_state_cannot_be_stored_and_the_client_stops() {
    let mut h = online_with(server_with(&[0], &[]));
    h.store.fail_saves(true);
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::Storage);
    assert!(sent_messages(&h).is_empty());
    assert_eq!(h.client.diagnostics().sends_transmitted, 0);
    assert_eq!(h.client.diagnostics().last_error.unwrap().kind, ErrorKind::Storage);
    assert_eq!(h.client.phase(), Phase::Closed, "a client that cannot store stops");
    assert!(h.pump().contains(&ClientEvent::StorageFailed));
}

#[test]
fn not_sent_when_the_connection_closes_during_a_lookup() {
    let mut server = server_with(&[0], &[]);
    server.answer_devices = false;
    let mut h = online_with(server);
    h.server().close(Some(1006));
    let report = h.client.send_text(PEER, "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::ConnectionClosed);
    assert!(sent_messages(&h).is_empty());
    assert_eq!(h.client.diagnostics().sends_transmitted, 0);
}

// --- device-list freshness ------------------------------------------------------------

#[test]
fn a_phash_that_differs_marks_the_devices_stale_but_does_not_resend() {
    let mut h = online_with(server_with(&[0], &[]));
    h.server().message_ack = MessageAck::Ok { phash: Some("2:other".to_owned()) };
    let report = h.client.send_text(PEER, "a", WAIT);
    assert!(confirmed(&report.outcome).devices_stale);
    for _ in 0..30 {
        h.pump();
    }
    assert_eq!(sent_messages(&h).len(), 1);
    // The next send looks the devices up again.
    h.server().message_ack = MessageAck::Ok { phash: None };
    confirmed(&h.client.send_text(PEER, "b", WAIT).outcome);
    assert_eq!(iq_count(&h, "fbid:devices"), 2);
}

#[test]
fn a_matching_phash_keeps_the_cache() {
    let mut h = online_with(server_with(&[0, 3], &[2]));
    let everyone = [
        Jid::messenger(PEER, 0),
        Jid::messenger(PEER, 3),
        Jid::messenger(own(), 2),
        Jid::messenger(own(), DEVICE_ID),
    ];
    h.server().message_ack = MessageAck::Ok { phash: Some(participant_hash(&everyone)) };
    let report = h.client.send_text(PEER, "a", WAIT);
    assert!(!confirmed(&report.outcome).devices_stale);
    confirmed(&h.client.send_text(PEER, "b", WAIT).outcome);
    assert_eq!(iq_count(&h, "fbid:devices"), 1);
}

// --- hygiene -----------------------------------------------------------------------------

#[test]
fn nothing_printed_for_a_send_contains_the_text_or_the_contact() {
    let mut h = online_with(server_with(&[0], &[]));
    let report = h.client.send_text(PEER, "the-secret-sentence", WAIT);
    let shown = format!("{report:?} {:?} {:?}", h.client.diagnostics(), h.client);
    assert!(!shown.contains("the-secret-sentence"), "{shown}");
    assert!(!shown.contains(PEER), "{shown}");
}

#[test]
fn attachment_is_sent_once_to_the_peer_and_own_other_device() {
    use messenger_protocol::e2ee_message::{Content,MediaKind,MediaStub};
    let mut h = online_with(server_with(&[2], &[3]));
    let media = MediaStub {kind:Some(MediaKind::Sticker),transport_version:Some(1),
        transport_payload:vec![10,2,10,0], ..Default::default()};
    assert!(matches!(h.client.send_media(PEER,&media,WAIT).outcome, SendOutcome::Confirmed(_)));
    let sent=sent_messages(&h);
    assert_eq!(sent.len(),1);
    assert_eq!(sent[0].attr_string("type").as_deref(),Some("media"));
    let copies = open_all(&h,&sent[0]);
    assert_eq!(copies.len(),2);
    for copy in copies { assert_eq!(copy.decoded.content,Content::Media(media.clone())); }
}

/// A change to an earlier message must not show up as an undecryptable new one.
pub(crate) fn assert_changes_quietly(stanza: &Node, kind: &str, edit: Option<&str>) {
    assert_eq!(stanza.attr_string("type").as_deref(), Some(kind));
    assert_eq!(stanza.attr_string("edit").as_deref(), edit);
    assert_eq!(stanza.child("meta").unwrap().attr_string("decrypt-fail").as_deref(), Some("hide"));
    for to in stanza.child("participants").unwrap().children() {
        assert_eq!(to.child("enc").unwrap().attr_string("decrypt-fail").as_deref(), Some("hide"));
    }
}

#[test]
fn a_voice_note_is_labelled_as_one() {
    use messenger_protocol::e2ee_message::{MediaKind, MediaStub};
    for (voice_note, label) in [(Some(true), "ptt"), (Some(false), "audio"), (None, "audio")] {
        let mut h = online_with(server_with(&[2], &[]));
        let media = MediaStub { kind: Some(MediaKind::Audio), voice_note, transport_version: Some(1),
            transport_payload: vec![10, 2, 10, 0], ..Default::default() };
        confirmed(&h.client.send_media(PEER, &media, WAIT).outcome);
        let sent = sent_messages(&h);
        let enc = sent[0].child("participants").unwrap().children()[0].child("enc").unwrap().clone();
        assert_eq!(enc.attr_string("mediatype").as_deref(), Some(label));
    }
}

/// Official Messenger leaves out a card that is called "text" (seen 2026-12-26).
#[test]
fn a_card_is_labelled_as_messenger_labels_its_own() {
    use messenger_protocol::e2ee_message::{Point, Share};
    let mut h = online_with(server_with(&[2], &[3]));
    let card = Share { title: Some("Title".into()), actions: vec![(Some("https://example.org/a".into()), None)],
        ..Share::default() };
    confirmed(&h.client.send_linked(PEER, &card, None, WAIT).outcome);
    confirmed(&h.client.send_location(PEER, Point::new(1.0, 2.0).unwrap(), WAIT).outcome);
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 2);
    for stanza in sent {
        assert_eq!(stanza.attr_string("type").as_deref(), Some("media"));
        for to in stanza.child("participants").unwrap().children() {
            assert_eq!(to.child("enc").unwrap().attr_string("mediatype").as_deref(), Some("document"));
        }
    }
}

fn synthetic_reaction(emoji: &str) -> messenger_protocol::e2ee_message::Reaction {
    use messenger_protocol::e2ee_message::{Reaction, common::MessageKey};
    Reaction {
        key: MessageKey { remote_jid: Some(format!("{PEER}@msgr")), from_me: Some(false),
            id: Some("synthetic.target".into()), participant: None },
        emoji: emoji.into(),
        sender_timestamp_ms: Some(1_700_000_000_000),
    }
}

#[test]
fn a_reaction_is_sent_once_typed_and_opened_by_the_peer_and_own_other_device() {
    use messenger_protocol::e2ee_message::Content;
    let mut h = online_with(server_with(&[2], &[3]));
    let reaction = synthetic_reaction("👍");
    assert!(matches!(h.client.send_reaction(PEER, &reaction, WAIT).outcome, SendOutcome::Confirmed(_)));
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 1, "one stanza, never repeated");
    assert_changes_quietly(&sent[0], "reaction", None);
    let copies = open_all(&h, &sent[0]);
    assert_eq!(copies.len(), 2);
    for copy in copies { assert_eq!(copy.decoded.content, Content::Reaction(reaction.clone())); }
}

#[test]
fn removing_a_reaction_sends_an_empty_emoji() {
    use messenger_protocol::e2ee_message::Content;
    let mut h = online_with(server_with(&[2], &[]));
    assert!(matches!(h.client.send_reaction(PEER, &synthetic_reaction(""), WAIT).outcome, SendOutcome::Confirmed(_)));
    let sent = sent_messages(&h);
    let copies = open_all(&h, &sent[0]);
    let Content::Reaction(got) = &copies[0].decoded.content else { panic!("not a reaction") };
    assert_eq!(got.emoji, "");
}

#[test]
fn a_reaction_without_a_target_is_not_sent() {
    let mut h = online_with(server_with(&[2], &[]));
    let mut reaction = synthetic_reaction("👍");
    reaction.key.id = None;
    let report = h.client.send_reaction(PEER, &reaction, WAIT);
    assert!(matches!(report.outcome, SendOutcome::NotSent(NotSentReason::InvalidText)), "{:?}", report.outcome);
    assert!(sent_messages(&h).is_empty());
}

fn synthetic_edit(text: &str) -> messenger_protocol::e2ee_message::Edit {
    use messenger_protocol::e2ee_message::{Edit, common::{MessageKey, MessageText}};
    Edit {
        key: MessageKey { remote_jid: Some(format!("{PEER}@msgr")), from_me: Some(true),
            id: Some("synthetic.target".into()), participant: None },
        new_text: MessageText::plain(text),
        timestamp_ms: Some(1_700_000_000_000),
    }
}

fn synthetic_revoke() -> messenger_protocol::e2ee_message::Revoke {
    use messenger_protocol::e2ee_message::{Revoke, common::MessageKey};
    Revoke {
        key: MessageKey { remote_jid: Some(format!("{PEER}@msgr")), from_me: Some(true),
            id: Some("synthetic.target".into()), participant: None },
    }
}

#[test]
fn an_edit_is_sent_once_typed_and_opened_by_the_peer_and_own_other_device() {
    use messenger_protocol::e2ee_message::Content;
    let mut h = online_with(server_with(&[2], &[3]));
    let edit = synthetic_edit("corrected");
    assert!(matches!(h.client.send_edit(PEER, &edit, WAIT).outcome, SendOutcome::Confirmed(_)));
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 1, "one stanza, never repeated");
    assert_changes_quietly(&sent[0], "text", Some("1"));
    let copies = open_all(&h, &sent[0]);
    assert_eq!(copies.len(), 2);
    for copy in copies { assert_eq!(copy.decoded.content, Content::Edit(edit.clone())); }
}

#[test]
fn an_unsend_is_sent_once_typed_and_opened_by_the_peer_and_own_other_device() {
    use messenger_protocol::e2ee_message::Content;
    let mut h = online_with(server_with(&[2], &[3]));
    let revoke = synthetic_revoke();
    assert!(matches!(h.client.send_unsend(PEER, &revoke, WAIT).outcome, SendOutcome::Confirmed(_)));
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 1, "one stanza, never repeated");
    assert_changes_quietly(&sent[0], "text", Some("7"));
    let copies = open_all(&h, &sent[0]);
    assert_eq!(copies.len(), 2);
    for copy in copies { assert_eq!(copy.decoded.content, Content::Revoke(revoke.clone())); }
}

#[test]
fn an_edit_without_a_target_is_not_sent() {
    let mut h = online_with(server_with(&[2], &[]));
    let mut edit = synthetic_edit("x");
    edit.key.id = None;
    let report = h.client.send_edit(PEER, &edit, WAIT);
    assert!(matches!(report.outcome, SendOutcome::NotSent(NotSentReason::InvalidText)), "{:?}", report.outcome);
    assert!(sent_messages(&h).is_empty());
}

#[test]
fn an_unsend_without_a_target_is_not_sent() {
    let mut h = online_with(server_with(&[2], &[]));
    let mut revoke = synthetic_revoke();
    revoke.key.id = None;
    let report = h.client.send_unsend(PEER, &revoke, WAIT);
    assert!(matches!(report.outcome, SendOutcome::NotSent(NotSentReason::InvalidText)), "{:?}", report.outcome);
    assert!(sent_messages(&h).is_empty());
}

#[test]
fn quoted_replies_reach_peer_and_other_devices_once_with_the_original_author() {
    for from_me in [false,true] {
        let mut h = online_with(server_with(&[2], &[3]));
        let sender = if from_me { own() } else { PEER.into() };
        confirmed(&h.client.send_reply(PEER,"reply","synthetic-target",&sender,WAIT).outcome);
        let sent = sent_messages(&h);
        assert_eq!(sent.len(),1);
        assert_eq!(sent[0].attr_string("type").as_deref(),Some("text"));
        let copies = open_all(&h,&sent[0]);
        assert_eq!(copies.len(),2);
        for copy in copies {
            let quoted = copy.decoded.application.quoted.unwrap();
            assert_eq!(quoted.stanza_id.as_deref(),Some("synthetic-target"));
            assert_eq!(quoted.participant,Some(format!("{sender}@msgr")));
            assert_eq!(copy.decoded.content.plain_text(),Some("reply"));
            let key = copy.decoded.application.franking_key.unwrap().try_into().unwrap();
            let app = messenger_protocol::e2ee_message::encode_reply_application("reply","synthetic-target",&sender,&key, None).unwrap();
            let tag = sent[0].child("franking").unwrap().child("franking_tag").unwrap();
            assert_eq!(tag.content_bytes().unwrap(),franking_tag(&key,&app));
        }
    }
}

#[test]
fn invalid_quote_is_refused_before_lookup() {
    let mut h = online_with(server_with(&[2],&[]));
    let report = h.client.send_reply(PEER,"reply","",PEER,WAIT);
    assert_eq!(not_sent(&report.outcome),NotSentReason::InvalidText);
    // Nobody else can have written in this chat.
    let report = h.client.send_reply(PEER,"reply","target","300000000000003",WAIT);
    assert_eq!(not_sent(&report.outcome),NotSentReason::InvalidRecipient);
    assert_eq!(iq_count(&h,"fbid:devices"),0);
    assert!(sent_messages(&h).is_empty());
}

#[test]
fn chat_activity_sends_only_the_requested_stanza_to_the_bare_peer() {
    use crate::activity::ChatActivity;
    let mut h = online_with(server_with(&[2],&[]));
    let read = |peer:&str,ids:Vec<String>| ChatActivity::Read {chat:peer.into(),member:None,ids};
    assert!(!h.client.send_chat_activity(&read(PEER,vec![]),123));
    assert!(!h.client.send_chat_activity(&read(&own(),vec!["id".into()]),123));
    assert!(h.client.send_chat_activity(&read(PEER,vec!["a".into(),"b".into()]),123));
    for active in [true,false] {
        assert!(h.client.send_chat_activity(&ChatActivity::Typing {chat:PEER.into(),member:None,active},124));
    }
    let server = h.server();
    let read = server.received_tagged("receipt");
    assert_eq!(read.len(),1);
    assert_eq!(read[0].attr_string("id").as_deref(),Some("a"));
    assert_eq!(read[0].attr_string("t").as_deref(),Some("123"));
    assert_eq!(read[0].attr_string("type").as_deref(),Some("read"));
    assert_eq!(read[0].attr_string("to"),Some(format!("{PEER}@msgr")));
    assert_eq!(read[0].child("list").unwrap().child("item").unwrap().attr_string("id").as_deref(),Some("b"));
    let typing = server.received_tagged("chatstate");
    assert_eq!(typing.len(),2);
    assert!(typing[0].child("composing").is_some() && typing[1].child("paused").is_some());
    assert_eq!(typing[0].attr_string("to"),Some(format!("{PEER}@msgr")));
    assert!(server.received_tagged("message").is_empty());
}

#[test]
fn a_timer_is_stated_on_content_only_and_only_for_the_send_it_was_given_to() {
    use crate::outgoing::Disappearing;
    use messenger_protocol::e2ee_message::{EphemeralSetting, MediaKind, MediaStub};
    let setting = EphemeralSetting { expiration_secs: 30, setting_timestamp: Some(1_700_000_000), reset: None, kind: 2 };
    let timer = Some(Disappearing { setting, keep_ms: 30_000 });
    let media = MediaStub { kind: Some(MediaKind::Sticker), transport_version: Some(1), transport_payload: vec![10, 2, 10, 0],
        ..Default::default() };
    let mut h = online_with(server_with(&[2], &[3]));
    // What each copy of the latest message states.
    let stated = |h: &Harness| -> Vec<Option<EphemeralSetting>> {
        let sent = sent_messages(h);
        open_all(h, sent.last().unwrap()).into_iter().map(|copy| copy.decoded.application.ephemeral).collect()
    };
    let both = |setting: Option<EphemeralSetting>| vec![setting; 2];

    confirmed(&h.client.timed(timer, |c| c.send_text(PEER, "timed", WAIT)).outcome);
    assert_eq!(stated(&h), both(Some(setting)));
    confirmed(&h.client.timed(timer, |c| c.send_reply(PEER, "timed", "synthetic-target", PEER, WAIT)).outcome);
    assert_eq!(stated(&h), both(Some(setting)));
    confirmed(&h.client.timed(timer, |c| c.send_media(PEER, &media, WAIT)).outcome);
    assert_eq!(stated(&h), both(Some(setting)));
    confirmed(&h.client.timed(timer, |c| c.send_reaction(PEER, &synthetic_reaction("👍"), WAIT)).outcome);
    assert_eq!(stated(&h), both(None), "reaction");
    confirmed(&h.client.timed(timer, |c| c.send_edit(PEER, &synthetic_edit("changed"), WAIT)).outcome);
    assert_eq!(stated(&h), both(None), "edit");
    confirmed(&h.client.timed(timer, |c| c.send_unsend(PEER, &synthetic_revoke(), WAIT)).outcome);
    assert_eq!(stated(&h), both(None), "unsend");
    confirmed(&h.client.send_text(PEER, "plain", WAIT).outcome);
    assert_eq!(stated(&h), both(None), "the next send");
}

#[test]
fn only_the_next_file_quotes_and_only_someone_of_the_chat() {
    use messenger_protocol::e2ee_message::{MediaKind, MediaStub};
    let media = MediaStub { kind: Some(MediaKind::Sticker), transport_version: Some(1), transport_payload: vec![10, 2, 10, 0],
        ..Default::default() };
    let mut h = online_with(server_with(&[2], &[3]));
    let quoted = |h: &Harness| -> Vec<Option<String>> {
        let sent = sent_messages(h);
        open_all(h, sent.last().unwrap()).into_iter()
            .map(|copy| copy.decoded.application.quoted.and_then(|quoted| quoted.stanza_id)).collect()
    };
    h.client.quote_next(Some(("m1".into(), PEER.into())));
    confirmed(&h.client.send_media(PEER, &media, WAIT).outcome);
    assert_eq!(quoted(&h), [Some("m1".to_owned()), Some("m1".to_owned())]);
    confirmed(&h.client.send_media(PEER, &media, WAIT).outcome);
    assert_eq!(quoted(&h), [None, None]);
    h.client.quote_next(Some(("m1".into(), "999".into())));
    assert_eq!(h.client.send_media(PEER, &media, WAIT).outcome, SendOutcome::NotSent(NotSentReason::InvalidRecipient));
}

#[test]
fn only_the_next_text_or_file_says_it_was_forwarded() {
    let mut h = online_with(server_with(&[2], &[3]));
    let marks = |h: &Harness| -> Vec<Option<bool>> {
        let sent = sent_messages(h);
        open_all(h, sent.last().unwrap()).into_iter().map(|copy| copy.decoded.application.is_forwarded).collect()
    };
    h.client.mark_next_forwarded(true);
    confirmed(&h.client.send_text(PEER, "passed on", WAIT).outcome);
    assert_eq!(marks(&h), [Some(true); 2]);
    confirmed(&h.client.send_text(PEER, "my own", WAIT).outcome);
    assert_eq!(marks(&h), [None; 2]);
    // Used up by whatever goes next, even what cannot carry it.
    h.client.mark_next_forwarded(true);
    confirmed(&h.client.send_reaction(PEER, &synthetic_reaction("👍"), WAIT).outcome);
    confirmed(&h.client.send_text(PEER, "my own", WAIT).outcome);
    assert_eq!(marks(&h), [None; 2]);
}

// --- the chat with ourselves ----------------------------------------------------

#[test]
fn a_message_to_ourselves_goes_to_our_other_devices_only_as_a_device_sent_copy() {
    let mut h = online_with(server_with(&[0, 3], &[2, 4]));
    h.server().store_probe = Some(h.store.clone());
    let report = h.client.send_text(&own(), "note to self", WAIT);
    confirmed(&report.outcome);
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].attr_string("to"), Some(format!("{ACCOUNT}@msgr")));
    let opened = open_all(&h, &sent[0]);
    let mut targets: Vec<String> = opened.iter().map(|o| o.device.to_string()).collect();
    targets.sort();
    let mut expected = [format!("{ACCOUNT}:2@msgr"), format!("{ACCOUNT}:4@msgr")];
    expected.sort();
    assert_eq!(targets, expected, "our own other devices, never another user or this device");
    for o in &opened {
        assert_eq!(o.decoded.content.plain_text(), Some("note to self"));
        assert_eq!(o.decoded.transport.dsm.as_ref().unwrap().destination_jid, Some(format!("{ACCOUNT}@msgr")));
    }
}

#[test]
fn a_message_to_ourselves_with_no_other_device_is_refused_before_anything_leaves() {
    let mut h = online_with(server_with(&[0], &[]));
    let report = h.client.send_text(&own(), "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::NoOtherDevice);
    assert_nothing_transmitted(&h, &report);
}

// --- the disappearing setting ---------------------------------------------------

#[test]
fn a_timer_change_is_one_text_stanza_of_metadata_alone_to_every_device() {
    let mut h = online_with(server_with(&[2], &[3]));
    for seconds in [86_400, 0] {
        confirmed(&h.client.send_timer(PEER, seconds, WAIT).outcome);
        let sent = sent_messages(&h);
        let stanza = sent.last().unwrap();
        assert_eq!(stanza.attr_string("type").as_deref(), Some("text"));
        assert_eq!(stanza.attr_string("edit"), None);
        assert!(stanza.child("meta").is_none(), "nothing asks a recipient to hide it");
        let opened = open_all(&h, stanza);
        assert_eq!(opened.len(), 2);
        for copy in &opened {
            let decoded = &copy.decoded;
            assert_eq!(decoded.content, Content::Unsupported("empty"), "no payload");
            assert_eq!(decoded.application.ephemeral,
                Some(EphemeralSetting { expiration_secs: seconds, setting_timestamp: None, reset: Some(false), kind: 0 }));
            assert_eq!(decoded.transport.dsm.is_some(), copy.device.user == own());
        }
        // The exact bytes, franking key aside.
        let key: [u8; 32] = opened[0].decoded.application.franking_key.clone().unwrap().try_into().unwrap();
        let application = encode_timer_application(seconds, &key).unwrap();
        for copy in &opened {
            let dsm = (copy.device.user == own()).then(|| format!("{PEER}@msgr"));
            let padding = copy.decoded.transport.padding_len;
            assert_eq!(copy.plaintext, encode_transport(&application, padding, dsm.as_deref()).unwrap());
        }
    }
    assert_eq!(sent_messages(&h).len(), 2);
}

#[test]
fn a_timer_change_in_the_chat_with_ourselves_goes_to_our_other_devices_only() {
    let mut h = online_with(server_with(&[0, 3], &[2, 4]));
    confirmed(&h.client.send_timer(&own(), 86_400, WAIT).outcome);
    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 1);
    let opened = open_all(&h, &sent[0]);
    assert_eq!(opened.len(), 2);
    for copy in &opened {
        assert_eq!(copy.device.user, own());
        assert_eq!(copy.decoded.transport.dsm.as_ref().unwrap().destination_jid, Some(format!("{ACCOUNT}@msgr")));
    }
    let mut alone = online_with(server_with(&[0], &[]));
    let report = alone.client.send_timer(&own(), 86_400, WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::NoOtherDevice);
    assert_nothing_transmitted(&alone, &report);
}

#[test]
fn a_timer_change_is_refused_for_a_group_or_a_length_past_ninety_days() {
    let group = crate::group::address("2234567890123456");
    for (peer, seconds, reason) in [(group.as_str(), 86_400, NotSentReason::InvalidRecipient),
        (PEER, 90 * 86_400 + 1, NotSentReason::InvalidText)] {
        let mut h = online_with(server_with(&[2], &[3]));
        let report = h.client.send_timer(peer, seconds, WAIT);
        assert_eq!(not_sent(&report.outcome), reason);
        assert_nothing_transmitted(&h, &report);
        assert_eq!(iq_count(&h, "fbid:devices"), 0);
    }
}

// --- deletions for our own other devices ----------------------------------------

/// A deletion naming each kind of chat: a person, a group and ourselves.
fn deletions() -> Vec<SyncAction> {
    let mut actions = Vec::new();
    for chat in [format!("{PEER}@msgr"), crate::group::address("2234567890123456"), format!("{ACCOUNT}@msgr")] {
        actions.push(SyncAction::DeleteChat { chat_id: chat.clone(), last_message_timestamp: 1_700_000_001 });
        actions.push(SyncAction::DeleteMessage(MessageKey { remote_jid: Some(chat), from_me: Some(false),
            id: Some("4242".into()), participant: None }));
    }
    actions
}

/// Every address a stanza hands a copy to, or names as one.
fn recipients(node: &Node) -> Vec<Jid> {
    let mut found: Vec<Jid> = ["to", "recipient", "participant", "jid"].iter()
        .filter_map(|key| node.attr_jid(key)).collect();
    found.extend(node.children().iter().flat_map(recipients));
    found
}

#[test]
fn a_deletion_is_addressed_and_sealed_to_devices_of_our_own_account_and_nobody_else() {
    let mut h = online_with(server_with(&[0, 3], &[2, 4]));
    for action in deletions() {
        confirmed(&h.client.send_sync(&action, WAIT).outcome);
        let stanza = sent_messages(&h).pop().unwrap();
        assert_eq!(stanza.attr_string("type").as_deref(), Some("text"));
        assert_eq!(stanza.attr_string("to"), Some(format!("{ACCOUNT}@msgr")));
        let all = recipients(&stanza);
        assert_eq!(all.len(), 3, "the chat with ourselves and two devices");
        assert!(all.iter().all(|jid| jid.user == own() && jid.server == "msgr"), "{all:?}");
        let opened = open_all(&h, &stanza);
        let mut devices: Vec<u16> = opened.iter().map(|copy| copy.device.device).collect();
        devices.sort_unstable();
        assert_eq!(devices, [2, 4], "our other devices, not this one");
        for copy in &opened {
            assert_eq!(copy.decoded.content, Content::Sync(vec![action.clone()]));
            assert_eq!(copy.decoded.transport.dsm.as_ref().unwrap().destination_jid, Some(format!("{ACCOUNT}@msgr")));
        }
    }
    assert_eq!(sent_messages(&h).len(), deletions().len(), "one stanza each, none again");
    assert_eq!(iq_count(&h, "fbid:devices"), 1, "only our own devices were ever looked up");
}

#[test]
fn a_deletion_with_no_other_device_is_refused_before_anything_leaves() {
    let mut h = online_with(server_with(&[2], &[]));
    let report = h.client.send_sync(&deletions()[0], WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::NoOtherDevice);
    assert_nothing_transmitted(&h, &report);
    assert_eq!(h.client.other_devices(), Some(false));
}

#[test]
fn whether_we_have_another_device_is_known_only_after_a_lookup() {
    for (extra, other) in [(&[2u16][..], true), (&[][..], false)] {
        let mut h = online_with(server_with(&[5], extra));
        assert_eq!(h.client.other_devices(), None);
        assert_eq!(h.client.look_up_other_devices(WAIT), Some(other));
        assert_eq!(h.client.look_up_other_devices(WAIT), Some(other));
        assert_eq!(iq_count(&h, "fbid:devices"), 1);
        assert!(sent_messages(&h).is_empty(), "a lookup only reads");
    }
}

#[test]
fn a_chat_looked_up_when_opened_sends_without_asking_again() {
    let mut h = online_with(server_with(&[2], &[3]));
    assert!(h.client.look_up_recipients(PEER, WAIT));
    let asked = iq_count(&h, "fbid:devices");
    assert_eq!(asked, 1);
    assert!(sent_messages(&h).is_empty(), "looking up sends no message");
    assert!(h.client.look_up_recipients(PEER, WAIT));
    confirmed(&h.client.send_text(PEER, "hello", WAIT).outcome);
    assert_eq!(iq_count(&h, "fbid:devices"), asked);
    assert_eq!(open_all(&h, &sent_messages(&h)[0]).len(), 2);
}

#[test]
fn a_message_tried_again_keeps_its_id_and_the_next_gets_its_own() {
    let mut h = online_with(server_with(&[2], &[3]));
    for _ in 0..2 {
        h.client.name_next(Some(77));
        assert_eq!(h.client.send_text(PEER, "again", WAIT).message_id, "77");
    }
    assert_ne!(h.client.send_text(PEER, "another", WAIT).message_id, "77");
}
