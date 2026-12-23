//! Changing who is in an encrypted group, and what the keys do afterwards: whole-session,
//! with every synthetic member reading as its own client would.

use crate::{
    events::ClientEvent,
    group::{GroupChange, GroupChanged},
    group_send_tests::{OTHER, THREAD, addressed, everyone, group, group_server, open_as},
    jid::Jid,
    node::Node,
    resend_tests::{ask, open, request_from},
    send::{NotSentReason, SendOutcome, participant_hash},
    send_tests::{PEER, WAIT, assert_nothing_transmitted, confirmed, not_sent, online_with, own, sent_messages},
    session_tests::Harness,
};
use crate::fake_server::{ChangeAnswer, MessageAck};
use messenger_signal::sender_wire::SenderKeyMessage;
use std::time::Duration;

const SHORT: Duration = Duration::from_millis(60);
const NEW: &str = "400000000000004";

fn online() -> Harness {
    let mut h = online_with(group_server());
    h.client.set_resending(true);
    h
}

fn send(h: &mut Harness, text: &str) -> String {
    let report = h.client.send_text(&group(), text, WAIT);
    confirmed(&report.outcome);
    report.message_id
}

/// Which of our sender keys sealed the latest message.
fn key_id(h: &Harness) -> u32 {
    let sent = sent_messages(h);
    let shared = sent.last().unwrap().child("enc").unwrap();
    SenderKeyMessage::deserialize(shared.content_bytes().unwrap()).unwrap().key_id()
}

fn member_queries(h: &Harness) -> usize {
    h.server().received_iqs("w:g2").iter().filter(|iq| iq.attr_string("type").as_deref() == Some("get")).count()
}

fn changes(h: &Harness) -> Vec<Node> {
    h.server()
        .received_iqs("w:g2")
        .into_iter()
        .filter(|iq| iq.attr_string("type").as_deref() == Some("set"))
        .cloned()
        .collect()
}

/// Delivers a notice from the group and waits for its acknowledgement.
fn notice(h: &mut Harness, child: &str) {
    let acks = h.server().received_tagged("ack").len();
    let node = group_notice(child);
    h.server().push_node(&node);
    h.pump_until(50, |h| h.server().received_tagged("ack").len() == acks + 1);
    assert_eq!(h.server().received_tagged("ack").len(), acks + 1);
}

fn group_notice(child: &str) -> Node {
    Node::new("notification")
        .with_attr("type", "w:gp2")
        .with_attr("id", format!("n-{child}"))
        .with_attr("from", Jid::new(THREAD, "g.us"))
        .with_children(vec![Node::new(child)])
}

/// A retry receipt from `device` about message `id` of the group. True when a copy went out.
fn asks_again(h: &mut Harness, device: &Jid, id: &str) -> bool {
    // No keys: the session our messages started is used.
    let mut request = request_from(h, device, id, 1, false);
    request.attrs.retain(|(key, _)| key != "from");
    let request = request
        .with_attr("from", Jid::parse(&group()).unwrap())
        .with_attr("participant", device.clone());
    let copy = ask(h, &request);
    if let Some(copy) = &copy {
        open(h, device, copy);
    }
    copy.is_some()
}

fn gone() -> Jid {
    Jid::messenger(OTHER, 1)
}

fn stays() -> Jid {
    Jid::messenger(PEER, 0)
}

fn remove_other() -> GroupChange {
    GroupChange::Remove(OTHER.into())
}

/// Removed people are addressed by nothing and can open nothing, with the key they held.
fn assert_shut_out(h: &Harness) {
    let sent = sent_messages(h);
    let last = sent.last().unwrap();
    assert!(addressed(last).iter().all(|name| !name.starts_with(OTHER)));
    assert!(open_as(h, last, &gone()).is_err(), "the old key does not open the new message");
    assert!(open_as(h, last, &stays()).is_ok());
}

#[test]
fn the_requests_are_the_documented_w_g2_sets() {
    let mut h = online();
    for change in [GroupChange::Add(vec![NEW.into(), PEER.into()]), remove_other(), GroupChange::Leave] {
        assert_eq!(h.client.change_group(&group(), &change, WAIT), GroupChanged::Done);
    }
    let sent = changes(&h);
    let summary: Vec<_> = sent
        .iter()
        .map(|iq| {
            let action = &iq.children()[0];
            let named: Vec<_> = action
                .children()
                .iter()
                .map(|c| format!("{}:{}", c.tag, c.attr_string("jid").or_else(|| c.attr_string("id")).unwrap()))
                .collect();
            (iq.attr_string("to").unwrap(), action.tag.clone(), named.join(","))
        })
        .collect();
    assert_eq!(summary, [
        (group(), "add".into(), format!("participant:{NEW}@msgr,participant:{PEER}@msgr")),
        (group(), "remove".into(), format!("participant:{OTHER}@msgr")),
        ("g.us".into(), "leave".into(), format!("group:{}", group())),
    ]);
}

#[test]
fn only_a_group_and_other_people_can_be_named() {
    let mut h = online();
    for (chat, change) in [
        (PEER.to_owned(), remove_other()),
        ("x@g.us".to_owned(), GroupChange::Leave),
        (group(), GroupChange::Add(Vec::new())),
        (group(), GroupChange::Add(vec![own()])),
        (group(), GroupChange::Remove(own())),
        (group(), GroupChange::Remove("nobody".into())),
    ] {
        assert_eq!(h.client.change_group(&chat, &change, WAIT), GroupChanged::NotSent);
    }
    assert!(changes(&h).is_empty());
}

#[test]
fn after_a_removal_the_list_is_read_again_and_a_new_key_goes_to_those_left() {
    let mut h = online();
    send(&mut h, "together");
    let (old_key, reads) = (key_id(&h), member_queries(&h));
    open_as(&h, &sent_messages(&h)[0], &gone()).unwrap();

    assert_eq!(h.client.change_group(&group(), &remove_other(), WAIT), GroupChanged::Done);
    send(&mut h, "without them");
    assert_eq!(member_queries(&h), reads + 1);
    assert_ne!(key_id(&h), old_key);
    assert_shut_out(&h);
    // The key is replaced once, not with every later message.
    let replaced = key_id(&h);
    send(&mut h, "and again");
    assert_eq!(key_id(&h), replaced);
}

#[test]
fn after_an_addition_the_new_person_is_read_from_the_server_and_gets_only_what_follows() {
    let mut h = online();
    h.server().groups.insert(group(), vec![own(), PEER.into()]);
    let before = send(&mut h, "before");
    assert_eq!(
        h.client.change_group(&group(), &GroupChange::Add(vec![OTHER.into()]), WAIT),
        GroupChanged::Done
    );
    send(&mut h, "welcome");
    let sent = sent_messages(&h);
    assert_eq!(open_as(&h, sent.last().unwrap(), &gone()).unwrap().content.plain_text(), Some("welcome"));
    assert!(!asks_again(&mut h, &gone(), &before), "sent before they joined");
}

#[test]
fn a_removal_nobody_answered_is_not_repeated_and_still_costs_the_key() {
    for answer in [ChangeAnswer::Silent, ChangeAnswer::Close] {
        let mut h = online();
        send(&mut h, "together");
        h.server().change_answer = answer.clone();
        assert_eq!(h.client.change_group(&group(), &remove_other(), SHORT), GroupChanged::Unconfirmed);
        for _ in 0..20 {
            h.pump();
        }
        assert_eq!(changes(&h).len(), 1, "{answer:?}");
        // Stored, so a restart keeps it too.
        let stored = h.store.load_state().unwrap().unwrap();
        assert!(stored.is_group_changed(&group()), "{answer:?}");
    }
    // Still listed by the server, so still addressed, but under a new key.
    let mut h = online();
    send(&mut h, "together");
    let old_key = key_id(&h);
    h.server().change_answer = ChangeAnswer::Silent;
    h.client.change_group(&group(), &remove_other(), SHORT);
    h.server().groups.insert(group(), vec![own(), PEER.into(), OTHER.into()]);
    send(&mut h, "next");
    assert_ne!(key_id(&h), old_key);
}

#[test]
fn a_reconnect_sends_no_change_again_and_keeps_the_new_key_due() {
    let mut h = online();
    send(&mut h, "together");
    let old_key = key_id(&h);
    h.server().change_answer = ChangeAnswer::Close;
    assert_eq!(h.client.change_group(&group(), &remove_other(), WAIT), GroupChanged::Unconfirmed);
    let device = h.store.load_state().unwrap().unwrap();
    let mut next = crate::session_tests::harness_with(device, group_server(), crate::session_tests::fast_config());
    next.go_online();
    for _ in 0..20 {
        next.pump();
    }
    assert!(changes(&next).is_empty());
    next.server().groups.insert(group(), vec![own(), PEER.into()]);
    send(&mut next, "after");
    assert_ne!(key_id(&next), old_key);
}

#[test]
fn an_answer_is_success_only_for_those_it_names_without_an_error() {
    let add = GroupChange::Add(vec![NEW.into(), OTHER.into()]);
    for (change, answer, outcome) in [
        (add.clone(), ChangeAnswer::Echo { failing: vec![NEW.into()] }, GroupChanged::Partial),
        (add.clone(), ChangeAnswer::Echo { failing: vec![NEW.into(), OTHER.into()] }, GroupChanged::Refused),
        (add.clone(), ChangeAnswer::Bare, GroupChanged::Unconfirmed),
        (add.clone(), ChangeAnswer::Error(403), GroupChanged::Refused),
        (remove_other(), ChangeAnswer::Echo { failing: vec![OTHER.into()] }, GroupChanged::Refused),
        (remove_other(), ChangeAnswer::Bare, GroupChanged::Unconfirmed),
        (GroupChange::Leave, ChangeAnswer::Error(403), GroupChanged::Refused),
        (GroupChange::Leave, ChangeAnswer::Bare, GroupChanged::Done),
    ] {
        let mut h = online();
        h.server().change_answer = answer.clone();
        assert_eq!(h.client.change_group(&group(), &change, WAIT), outcome, "{answer:?}");
    }
}

#[test]
fn a_change_is_not_sent_when_the_new_key_cannot_be_owed_durably() {
    let mut h = online();
    send(&mut h, "together");
    h.store.fail_saves(true);
    assert_eq!(h.client.change_group(&group(), &remove_other(), WAIT), GroupChanged::NotSent);
    assert!(changes(&h).is_empty());
}

#[test]
fn a_removal_others_made_costs_the_key_even_if_they_are_listed_again() {
    let mut h = online();
    send(&mut h, "together");
    let (old_key, reads) = (key_id(&h), member_queries(&h));
    // Removed and added back between two of our messages: the list looks unchanged.
    notice(&mut h, "remove");
    send(&mut h, "back");
    assert_eq!(member_queries(&h), reads + 1);
    assert_ne!(key_id(&h), old_key);
}

#[test]
fn a_change_reported_while_a_send_looks_things_up_stops_it() {
    let mut h = online();
    h.server().notice_before_keys = Some(group_notice("remove"));
    let report = h.client.send_text(&group(), "x", WAIT);
    assert_eq!(not_sent(&report.outcome), NotSentReason::GroupLookupFailed { code: None });
    assert_nothing_transmitted(&h, &report);
    send(&mut h, "x");
    assert_eq!(member_queries(&h), 2);
}

#[test]
fn someone_a_fresh_list_no_longer_names_is_owed_nothing_even_if_that_send_fails() {
    let mut h = online();
    let id = send(&mut h, "together");
    // Nothing told us; a list read for another reason no longer names them, and the send
    // that read it fails before anything is sealed.
    {
        let mut server = h.server();
        server.groups.insert(group(), vec![own(), PEER.into(), NEW.into()]);
        server.devices_error = Some(500);
    }
    h.client.forget_group(&group());
    let report = h.client.send_text(&group(), "without them", WAIT);
    assert!(matches!(report.outcome, SendOutcome::NotSent(NotSentReason::DeviceLookupFailed { .. })));
    assert!(!asks_again(&mut h, &gone(), &id));
}

#[test]
fn a_differing_phash_costs_the_key_and_stops_copies() {
    let mut h = online();
    h.server().message_ack = MessageAck::Ok { phash: Some("2:other".into()) };
    let id = send(&mut h, "a");
    let old_key = key_id(&h);
    assert!(!asks_again(&mut h, &stays(), &id));
    h.server().message_ack = MessageAck::Ok { phash: Some(participant_hash(&everyone())) };
    send(&mut h, "b");
    assert_ne!(key_id(&h), old_key);
}

#[test]
fn nobody_removed_is_given_a_message_sent_after_they_left() {
    let mut h = online();
    let while_member = send(&mut h, "together");
    assert!(asks_again(&mut h, &gone(), &while_member), "still a member");

    assert_eq!(h.client.change_group(&group(), &remove_other(), WAIT), GroupChanged::Done);
    // Before anything else is sent, nobody is given anything: who is left is not known.
    assert!(!asks_again(&mut h, &gone(), &while_member));
    let after = send(&mut h, "without them");
    assert!(!asks_again(&mut h, &gone(), &after));
    assert!(!asks_again(&mut h, &gone(), &while_member));
    assert!(asks_again(&mut h, &stays(), &while_member), "still a member all along");

    // Added back, they can be given what is sent from then on, never what was sent without them.
    assert_eq!(
        h.client.change_group(&group(), &GroupChange::Add(vec![OTHER.into()]), WAIT),
        GroupChanged::Done
    );
    let back = send(&mut h, "welcome back");
    assert!(asks_again(&mut h, &gone(), &back));
    assert!(!asks_again(&mut h, &gone(), &after));
    assert!(!asks_again(&mut h, &gone(), &while_member));
}

#[test]
fn a_message_sealed_before_a_removal_was_known_is_not_given_again() {
    let mut h = online();
    let id = send(&mut h, "sent with the old list");
    notice(&mut h, "remove");
    assert!(!asks_again(&mut h, &gone(), &id));
}

#[test]
fn a_device_passed_over_for_a_message_is_not_given_it_later() {
    let mut server = group_server();
    server.hide_bundles.insert(gone().to_string());
    let mut h = online_with(server);
    h.client.set_resending(true);
    let without = send(&mut h, "first");
    h.server().hide_bundles.clear();
    let with = send(&mut h, "second");
    assert!(asks_again(&mut h, &gone(), &with));
    assert!(!asks_again(&mut h, &gone(), &without));
}

/// A notice with an actor and a time, as a line needs them.
fn stated(id: &str, children: Vec<Node>) -> Node {
    Node::new("notification")
        .with_attr("type", "w:gp2")
        .with_attr("id", id)
        .with_attr("from", Jid::new(THREAD, "g.us"))
        .with_attr("participant", Jid::messenger(PEER, 0))
        .with_attr("t", "1700000000")
        .with_children(children)
}

fn acknowledged(h: &mut Harness, node: &Node) -> Node {
    let acks = h.server().received_tagged("ack").len();
    h.server().push_node(node);
    h.pump_until(50, |h| h.server().received_tagged("ack").len() > acks);
    let server = h.server();
    let all = server.received_tagged("ack");
    assert_eq!(all.len(), acks + 1);
    all[acks].clone()
}

/// The notice `group_notice` is read for a line only when it can be read, and is answered,
/// costs the key and forgets the members the same way either way.
#[test]
fn a_notice_is_answered_and_costs_the_key_whether_or_not_it_can_be_read() {
    let good = || Node::new("add")
        .with_children(vec![Node::new("participant").with_attr("jid", Jid::new(OTHER, "msgr"))]);
    let junk = || Node::new("add")
        .with_children(vec![Node::new("participant").with_attr("jid", "not an address")]);
    let cases = [
        ("g1", vec![good()], true),
        ("g2", vec![junk()], false),
        ("g3", vec![Node::new("unheard_of").with_bytes(vec![0xff, 0x00])], false),
        ("g4", Vec::new(), false),
    ];
    for (id, children, readable) in cases {
        let mut h = online();
        send(&mut h, "together");
        let (old_key, reads) = (key_id(&h), member_queries(&h));
        let ack = acknowledged(&mut h, &stated(id, children));
        assert_eq!(ack.attr_string("id").as_deref(), Some(id));
        assert_eq!(ack.attr_string("class").as_deref(), Some("notification"));
        assert_eq!(ack.attr_string("to"), Some(group()));
        assert_eq!(ack.attr_string("type").as_deref(), Some("w:gp2"));
        assert!(ack.attr("participant").is_some());
        let lines: Vec<_> = h.events.iter().filter_map(|event| match event {
            ClientEvent::Group(notice) => Some(notice),
            _ => None,
        }).collect();
        assert_eq!(lines.len(), usize::from(readable), "{id}");
        assert!(lines.iter().all(|notice| notice.group == THREAD && notice.actor == PEER && notice.id == id));
        send(&mut h, "after");
        assert_eq!(member_queries(&h), reads + 1, "{id}");
        assert_ne!(key_id(&h), old_key, "{id}");
    }
}
