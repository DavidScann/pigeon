//! Sending to an encrypted group, whole-session: every synthetic member opens
//! the stanza with `messenger-signal` alone, as its own client would.

use crate::{
    device::StateStore,
    fake_server::{FakeServer, MessageAck, PeerDevice},
    group::address,
    jid::Jid,
    node::Node,
    send::{NotSentReason, SendOutcome, UnconfirmedReason, participant_hash},
    send_tests::{
        PEER, WAIT, assert_changes_quietly, assert_nothing_transmitted, confirmed, iq_count, not_sent,
        online_with, own, sent_messages, us,
    },
    session_tests::{DEVICE_ID, Harness, fast_config, harness_with, registered_device},
};
use messenger_protocol::e2ee_message::{
    Content, DecodedMessage, Edit, Limits, MediaKind, MediaStub, Reaction, Revoke,
    common::{MessageKey, MessageText},
    decode_message,
    transport::decode_transport,
    wire::Reader,
};
use crate::outgoing::Disappearing;
use messenger_protocol::e2ee_message::EphemeralSetting;
use messenger_protocol::mention::Mention;
use messenger_signal::{
    SignalError,
    group::GroupSession,
    store::{IdentityStore, ProtocolAddress},
    sender_wire::{SenderKeyDistributionMessage, SenderKeyMessage},
};
use rand::rngs::OsRng;
use std::time::Duration;

pub(crate) const THREAD: &str = "900000000000009";
pub(crate) const OTHER: &str = "300000000000003";

pub(crate) fn group() -> String {
    address(THREAD)
}

/// Us, `PEER` with two devices, `OTHER` with one, and another device of ours.
pub(crate) fn group_server() -> FakeServer {
    let mut server = FakeServer::new();
    server.prekey_count = 99;
    for (user, devices) in [(PEER.to_owned(), vec![0, 3]), (OTHER.to_owned(), vec![1]), (own(), vec![2])] {
        for device in &devices {
            server.peers.push(PeerDevice::new(&user, *device));
        }
        let mut listed = devices;
        if user == own() {
            listed.push(DEVICE_ID);
        }
        server.device_lists.insert(user, listed);
    }
    server.groups.insert(group(), vec![own(), PEER.into(), OTHER.into()]);
    server
}

pub(crate) fn everyone() -> Vec<Jid> {
    vec![
        Jid::messenger(PEER, 0),
        Jid::messenger(PEER, 3),
        Jid::messenger(OTHER, 1),
        Jid::messenger(own(), 2),
        Jid::messenger(own(), DEVICE_ID),
    ]
}

/// Reads one member's distribution, then the shared message.
pub(crate) fn open_as(h: &Harness, stanza: &Node, device: &Jid) -> Result<DecodedMessage, SignalError> {
    let mut server = h.server();
    let peer = server.peers.iter_mut().find(|p| p.jid() == *device).unwrap();
    let session = GroupSession::new(group(), us());
    let copy = stanza
        .child("participants")
        .unwrap()
        .children()
        .iter()
        .find(|to| to.attr_jid("jid").as_ref() == Some(device));
    if let Some(to) = copy {
        let plaintext = peer.open(&us(), to.child("enc").unwrap());
        let layer = distribution_layer(&plaintext);
        assert_eq!(layer.0, device.user == own(), "only our own devices learn where it was sent");
        let distribution = SenderKeyDistributionMessage::deserialize(&layer.1).unwrap();
        session.process_distribution_message(&mut peer.store.sender_keys, &distribution).unwrap();
    }
    let shared = stanza.child("enc").unwrap();
    assert_eq!(shared.attr_string("type").as_deref(), Some("skmsg"));
    assert_eq!(shared.attr_string("v").as_deref(), Some("3"));
    let message = SenderKeyMessage::deserialize(shared.content_bytes().unwrap())?;
    let plaintext = session.decrypt(&mut peer.store.sender_keys, &message)?;
    Ok(decode_message(&plaintext).unwrap())
}

/// `(has a destination, distribution bytes)` of a carrier with no content.
fn distribution_layer(plaintext: &[u8]) -> (bool, Vec<u8>) {
    let limits = Limits::default();
    let layer = decode_transport(&mut Reader::new(plaintext, limits).unwrap()).unwrap();
    assert!(layer.application_payload.is_none(), "the text itself is only in the shared part");
    assert!(layer.meta.padding_len > 0);
    let destination = layer.meta.dsm.map(|dsm| dsm.destination_jid);
    if let Some(destination) = &destination {
        assert_eq!(destination.as_deref(), Some(group().as_str()));
    }
    let key = layer.meta.sender_key_distribution.unwrap();
    assert_eq!(key.group_id, Some(group()));
    (destination.is_some(), key.distribution_message)
}

pub(crate) fn addressed(stanza: &Node) -> Vec<String> {
    let mut names: Vec<_> = stanza
        .child("participants")
        .unwrap()
        .children()
        .iter()
        .map(|to| to.attr_string("jid").unwrap())
        .collect();
    names.sort();
    names
}

#[test]
fn every_member_device_and_our_other_device_open_one_shared_message() {
    let mut h = online_with(group_server());
    h.server().message_ack = MessageAck::Ok { phash: Some(participant_hash(&everyone())) };
    for text in ["first", "second"] {
        let report = h.client.send_text(&group(), text, WAIT);
        assert!(!confirmed(&report.outcome).devices_stale);
        let sent = sent_messages(&h);
        let stanza = sent.last().unwrap();
        assert_eq!(stanza.attr_string("to"), Some(group()));
        assert_eq!(stanza.attr_string("type").as_deref(), Some("text"));
        assert_eq!(stanza.attr_string("phash"), Some(participant_hash(&everyone())));
        let tags: Vec<_> = stanza.children().iter().map(|c| c.tag.as_str()).collect();
        assert_eq!(tags, ["participants", "franking", "trace", "enc"]);
        assert_eq!(addressed(stanza).len(), 4, "everyone but this device");
        for device in &everyone()[..4] {
            let got = open_as(&h, stanza, device).unwrap();
            assert_eq!(got.content.plain_text(), Some(text));
        }
    }
    assert_eq!(sent_messages(&h).len(), 2);
    assert_eq!((iq_count(&h, "w:g2"), iq_count(&h, "fbid:devices")), (1, 1), "both lists are kept");
}

#[test]
fn media_reactions_edits_and_unsends_reach_the_group_with_its_own_name() {
    let mut h = online_with(group_server());
    let key = |from_me: bool| MessageKey {
        remote_jid: None,
        from_me: Some(from_me),
        id: Some("synthetic.target".into()),
        participant: (!from_me).then(|| format!("{PEER}@msgr")),
    };
    let named = |from_me: bool| MessageKey { remote_jid: Some(group()), ..key(from_me) };

    let media = MediaStub { kind: Some(MediaKind::Image), transport_version: Some(1),
        transport_payload: vec![10, 2, 10, 0], ..Default::default() };
    confirmed(&h.client.send_media(&group(), &media, WAIT).outcome);
    let reaction = Reaction { key: key(false), emoji: "👍".into(), sender_timestamp_ms: Some(5) };
    confirmed(&h.client.send_reaction(&group(), &reaction, WAIT).outcome);
    let edit = Edit { key: key(true), new_text: MessageText::plain("new"), timestamp_ms: Some(6) };
    confirmed(&h.client.send_edit(&group(), &edit, WAIT).outcome);
    confirmed(&h.client.send_unsend(&group(), &Revoke { key: key(true) }, WAIT).outcome);
    confirmed(&h.client.send_reply(&group(), "answer", "synthetic.target", OTHER, WAIT).outcome);

    let sent = sent_messages(&h);
    assert_eq!(sent.len(), 5);
    let member = Jid::messenger(PEER, 3);
    let got: Vec<_> = sent.iter().map(|s| open_as(&h, s, &member).unwrap()).collect();
    assert_eq!(got[0].content, Content::Media(media));
    assert_eq!(got[1].content, Content::Reaction(Reaction { key: named(false), ..reaction }));
    assert_eq!(got[2].content, Content::Edit(Edit { key: named(true), ..edit }));
    assert_eq!(got[3].content, Content::Revoke(Revoke { key: named(true) }));
    assert_eq!(got[4].application.quoted.as_ref().unwrap().participant, Some(format!("{OTHER}@msgr")));

    // The kind of media is told once, on the part it describes.
    assert_eq!(sent[0].child("enc").unwrap().attr_string("mediatype").as_deref(), Some("image"));
    for to in sent[0].child("participants").unwrap().children() {
        assert_eq!(to.child("enc").unwrap().attr("mediatype"), None);
    }
    assert_changes_quietly(&sent[1], "reaction", None);
    assert_changes_quietly(&sent[2], "text", Some("1"));
    assert_changes_quietly(&sent[3], "text", Some("7"));
}

#[test]
fn someone_who_left_cannot_read_what_follows() {
    let mut h = online_with(group_server());
    confirmed(&h.client.send_text(&group(), "together", WAIT).outcome);
    let left = Jid::messenger(OTHER, 1);
    open_as(&h, &sent_messages(&h)[0], &left).unwrap();

    h.server().groups.insert(group(), vec![own(), PEER.into()]);
    let notice = Node::new("notification")
        .with_attr("type", "w:gp2")
        .with_attr("id", "n1")
        .with_attr("from", Jid::new(THREAD, "g.us"));
    h.server().push_node(&notice);
    h.pump_until(50, |h| h.server().received_tagged("ack").len() == 1);

    confirmed(&h.client.send_text(&group(), "without them", WAIT).outcome);
    let sent = sent_messages(&h);
    assert!(addressed(&sent[1]).iter().all(|name| !name.starts_with(OTHER)));
    assert!(open_as(&h, &sent[1], &left).is_err(), "the old key does not open the new message");
    let stays = Jid::messenger(PEER, 0);
    assert_eq!(open_as(&h, &sent[1], &stays).unwrap().content.plain_text(), Some("without them"));
}

#[test]
fn a_differing_phash_asks_for_members_and_devices_again() {
    let mut h = online_with(group_server());
    h.server().message_ack = MessageAck::Ok { phash: Some("2:other".into()) };
    assert!(confirmed(&h.client.send_text(&group(), "a", WAIT).outcome).devices_stale);
    assert_eq!(sent_messages(&h).len(), 1, "never repeated");
    confirmed(&h.client.send_text(&group(), "b", WAIT).outcome);
    assert_eq!((iq_count(&h, "w:g2"), iq_count(&h, "fbid:devices")), (2, 2));
}

#[test]
fn a_member_device_without_usable_keys_is_passed_over() {
    let mut server = group_server();
    server.hide_bundles.insert(Jid::messenger(PEER, 3).to_string());
    server.corrupt_bundles.insert(Jid::messenger(OTHER, 1).to_string());
    let mut h = online_with(server);
    let report = h.client.send_text(&group(), "hello", WAIT);
    confirmed(&report.outcome);
    let sent = sent_messages(&h);
    assert_eq!(addressed(&sent[0]), {
        let mut names = vec![Jid::messenger(PEER, 0).to_string(), Jid::messenger(own(), 2).to_string()];
        names.sort();
        names
    });
    assert_eq!(sent[0].attr_string("phash"), Some(participant_hash(&everyone())), "it is still a member");
    open_as(&h, &sent[0], &Jid::messenger(PEER, 0)).unwrap();

    // With nobody left to read it, nothing is sent.
    let mut server = group_server();
    for device in &everyone()[..3] {
        server.hide_bundles.insert(device.to_string());
    }
    let mut h = online_with(server);
    let report = h.client.send_text(&group(), "hello", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::BundleUnavailable);
    assert_nothing_transmitted(&h, &report);
}

#[test]
fn a_changed_identity_stops_the_whole_group_send() {
    let old = *messenger_signal::KeyPair::generate(&mut OsRng).public();
    let mut device = registered_device();
    device.stores().identities.save_identity(&ProtocolAddress::new(OTHER, 1), &old).unwrap();
    let mut h = harness_with(device, group_server(), fast_config());
    h.go_online();
    let report = h.client.send_text(&group(), "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::IdentityChanged { own_device: false });
    assert_nothing_transmitted(&h, &report);
}

#[test]
fn an_unclear_member_list_sends_nothing() {
    let refused = |change: &dyn Fn(&mut FakeServer), wait: Duration| {
        let mut server = group_server();
        change(&mut server);
        let mut h = online_with(server);
        let report = h.client.send_text(&group(), "x", wait);
        assert_nothing_transmitted(&h, &report);
        not_sent(&report.outcome)
    };
    assert_eq!(refused(&|s| s.groups.clear(), WAIT), NotSentReason::GroupLookupFailed { code: Some(403) });
    assert_eq!(
        refused(&|s| drop(s.groups.insert(group(), vec![])), WAIT),
        NotSentReason::GroupLookupFailed { code: None }
    );
    assert_eq!(refused(&|s| s.answer_groups = false, Duration::from_millis(60)), NotSentReason::GroupLookupTimedOut);
    assert_eq!(
        refused(&|s| drop(s.groups.insert(group(), vec![PEER.into(), OTHER.into()])), WAIT),
        NotSentReason::NotInGroup
    );
    assert_eq!(refused(&|s| drop(s.groups.insert(group(), vec![own()])), WAIT), NotSentReason::NoDevices);
}

#[test]
fn the_sender_key_is_stored_before_the_stanza_leaves_and_an_unanswered_send_is_not_repeated() {
    let mut h = online_with(group_server());
    {
        let probe = h.store.clone();
        let mut server = h.server();
        server.store_probe = Some(probe);
        server.message_ack = MessageAck::Silent;
    }
    let report = h.client.send_text(&group(), "x", Duration::from_millis(60));
    assert_eq!(report.outcome, SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut));
    for _ in 0..20 {
        h.pump();
    }
    assert_eq!(sent_messages(&h).len(), 1);
    let at_arrival = h.server().state_at_message[0].clone().expect("state was stored");
    assert_eq!(h.store.load().unwrap().map(|b| b.to_vec()), Some(at_arrival), "nothing was left to store");
    assert_eq!(h.client.device().sender_key_count(), 1);
}

#[test]
fn typing_and_read_marks_go_to_the_group_and_a_read_names_the_writer() {
    use crate::activity::ChatActivity;
    let mut h = online_with(group_server());
    let read = |member: Option<&str>, chat: &str| ChatActivity::Read {
        chat: chat.into(),
        member: member.map(str::to_owned),
        ids: vec!["a".into()],
    };
    // A group read must say whose message it was; a one-to-one read must not.
    for wrong in [read(None, &group()), read(Some(&own()), &group()), read(Some(OTHER), PEER), read(None, "x@g.us")] {
        assert!(!h.client.send_chat_activity(&wrong, 5));
    }
    assert!(h.client.send_chat_activity(&read(Some(OTHER), &group()), 5));
    let typing = ChatActivity::Typing { chat: group(), member: None, active: true };
    assert!(h.client.send_chat_activity(&typing, 5));
    let server = h.server();
    let receipts = server.received_tagged("receipt");
    assert_eq!(receipts.len(), 1);
    assert_eq!(receipts[0].attr_string("to"), Some(group()));
    assert_eq!(receipts[0].attr_string("participant"), Some(format!("{OTHER}@msgr")));
    assert_eq!(receipts[0].attr_string("type").as_deref(), Some("read"));
    let states = server.received_tagged("chatstate");
    assert_eq!((states.len(), states[0].attr_string("to")), (1, Some(group())));
    assert!(states[0].attr("participant").is_none());
}

#[test]
fn a_group_mention_reaches_members_with_its_span_and_never_a_one_to_one() {
    let mut h = online_with(group_server());
    let span = Mention { offset: 3, length: 4, everyone: false, id: PEER.parse().unwrap() };
    confirmed(&h.client.send_mention(&group(), "hi @Ann", &[span], None, WAIT).outcome);
    let sent = sent_messages(&h);
    let got = open_as(&h, sent.last().unwrap(), &Jid::messenger(PEER, 3)).unwrap();
    let Content::Text(text) = &got.content else { panic!("not a text") };
    assert_eq!(text.text, "hi @Ann");
    assert_eq!(text.mentioned_jids, [format!("{PEER}@msgr")]);
    assert_eq!((text.mentions[0].offset, text.mentions[0].length), (3, 4));

    // A timer is stated to the group too.
    let setting = EphemeralSetting { expiration_secs: 60, setting_timestamp: None, reset: None, kind: 0 };
    let timer = Some(Disappearing { setting, keep_ms: 60_000 });
    confirmed(&h.client.timed(timer, |c| c.send_mention(&group(), "hi @Ann", &[span], None, WAIT)).outcome);
    let sent = sent_messages(&h);
    let timed = open_as(&h, sent.last().unwrap(), &Jid::messenger(PEER, 3)).unwrap();
    assert_eq!((got.application.ephemeral, timed.application.ephemeral), (None, Some(setting)));

    // A span that no longer fits, and a chat with one person, send nothing.
    let report = h.client.send_mention(&group(), "hi", &[span], None, WAIT);
    assert_eq!(report.outcome, SendOutcome::NotSent(NotSentReason::InvalidText));
    let report = h.client.send_mention(PEER, "hi @Ann", &[span], None, WAIT);
    assert_eq!(report.outcome, SendOutcome::NotSent(NotSentReason::InvalidRecipient));
    assert_eq!(sent_messages(&h).len(), 2);
}
