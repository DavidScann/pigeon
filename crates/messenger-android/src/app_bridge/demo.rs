//! A made-up inbox, for the pictures the build takes and for tests. Nobody in it exists.

use crate::web_connector;
use messenger_core::sqlite::inbox::{
    AdminUpdate, ContactName, GroupRead, InboxChange, InboxMessage, InboxStore, MentionSpan, MessageCard, MessageKind, MessageMentions, ParticipantChange, PinUpdate,
    PollChange, PollUpdate, Receipt, ReplyLink, SetPlace, ThreadFolder, ThreadMeta,
};
use messenger_core::sqlite::StorageError;
use std::path::Path;

const MINUTE: u64 = 60_000;

/// id, name, kind, encrypted, unread, members besides the account.
type Chat = (&'static str, &'static str, i64, bool, u32, &'static [&'static str]);
/// id, chat, sender (empty for the account), text, minutes ago, kind.
type Line = (&'static str, &'static str, &'static str, &'static str, u64, MessageKind);

const PEOPLE: &[(&str, &str)] = &[("7", "Maya Chen"), ("8", "Noah Kim"), ("9", "Alex Rivera"), ("10", "Jordan Lee"),
    ("11", "Oliver Park"), ("12", "Sofia Martins"), ("13", "Sam Okafor"), ("14", "Priya Nair")];

const CHATS: &[Chat] = &[
    ("101", "Maya Chen", 15, true, 1, &["7"]),
    ("102", "Weekend plans", 2, false, 0, &["8", "9", "12"]),
    ("103", "Alex Rivera", 1, false, 0, &["9"]),
    ("104", "Jordan Lee", 15, true, 2, &["10"]),
    ("105", "Sofia Martins", 1, false, 0, &["12"]),
    ("106", "Oliver Park", 1, false, 0, &["11"]),
    ("107", "Sam Okafor", 1, false, 1, &["13"]),
    ("108", "Priya Nair", 1, false, 0, &["14"]),
];

const LINES: &[Line] = &[
    ("m1", "101", "7", "Are we still on for coffee tomorrow?", 94, MessageKind::Text),
    ("m2", "101", "", "Yes! The place by the river?", 91, MessageKind::Text),
    ("m3", "101", "7", "That one. They finally fixed the oven, so there are croissants again 🥐", 90, MessageKind::Text),
    ("m4", "101", "7", "", 60, MessageKind::Image),
    ("m5", "101", "7", "", 59, MessageKind::Image),
    ("m6", "101", "7", "", 58, MessageKind::Image),
    ("m7", "101", "", "", 40, MessageKind::Voice),
    ("m8", "101", "", "Then I'm coming early.", 12, MessageKind::Text),
    ("m9", "101", "7", "Perfect. See you at 10 ☕", 3, MessageKind::Text),
    ("g1", "102", "8", "Who's in for Saturday? I can drive.", 300, MessageKind::Text),
    ("g2", "102", "12", "Me! https://example.com/trails", 290, MessageKind::Text),
    ("g3", "102", "", "Count me in", 280, MessageKind::Text),
    ("g5", "102", "9", "I'll bring the snacks @Noah Kim", 60, MessageKind::Text),
    ("g6", "102", "", "Hero.", 58, MessageKind::Text),
    ("a1", "103", "", "You were right about that album", 190, MessageKind::Text),
    ("a2", "103", "9", "Right? I knew you'd like it 🎶", 189, MessageKind::Text),
    ("a3", "103", "9", "", 188, MessageKind::Image),
    ("a4", "103", "", "Is that the cover?", 187, MessageKind::Text),
    ("a5", "103", "", "", 186, MessageKind::Sticker),
    ("a6", "103", "9", "That's the one, all right.", 185, MessageKind::Text),
    ("j1", "104", "10", "", 405, MessageKind::Video),
    ("j2", "104", "10", "That sunset was incredible.", 400, MessageKind::Text),
    ("s1", "105", "", "👍", 1500, MessageKind::Text),
    ("o1", "106", "11", "Anytime! Let's do it again soon.", 2900, MessageKind::Text),
    ("r1", "107", "13", "Hi! We met at the climbing gym.", 600, MessageKind::Text),
    ("p1", "108", "14", "Thanks for the notes!", 9000, MessageKind::Text),
];

pub(super) fn fill(inbox: &Path, me: &str, long_history: bool) -> Result<(), &'static str> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|_| "clock")?.as_millis() as u64;
    let mut store = InboxStore::open(inbox, me).map_err(|_| "store")?;
    let threads: Vec<ThreadMeta> = CHATS.iter().map(|(id, name, kind, encrypted, unread, _)| ThreadMeta {
        thread_id: (*id).into(), name: Some((*name).into()), kind: *kind, encrypted: *encrypted,
        last_activity_ms: now - MINUTE * LINES.iter().filter(|l| l.1 == *id).map(|l| l.4).min().unwrap_or(0),
        unread_count: Some(*unread), has_messages: false,
    }).collect();
    let message = |l: &Line| InboxMessage { id: l.0.into(), thread_id: l.1.into(), sender_id: if l.2.is_empty() { me } else { l.2 }.into(),
        body: l.3.into(), timestamp_ms: now - l.4 * MINUTE };
    let (texts, files): (Vec<_>, Vec<_>) = LINES.iter().partition(|l| l.5 == MessageKind::Text);
    let mut texts: Vec<_> = texts.into_iter().map(message).collect();
    if long_history {
        // Exercise both sides of the iOS 60-row boundary without changing the inbox head.
        texts.extend((1..=300).map(|i| InboxMessage {
            id: format!("saved-{i}"),
            thread_id: "106".into(),
            sender_id: if i % 2 == 0 { "11" } else { me }.into(),
            body: format!("{} {i}", if i < 60 { "Recent entry" } else { "Older entry" }),
            timestamp_ms: now - (2900 + i) * MINUTE,
        }));
    }
    web_connector::persist(&mut store, me, &threads, &texts, &mut 0).map_err(|_| "store")?;
    let mut changes: Vec<_> = files.into_iter().map(|l| InboxChange::Attachment { message: message(l), kind: l.5 }).collect();
    changes.extend([("m9", "", "❤️"), ("m4", "", "😮"), ("g5", "8", "❤️"), ("g5", "", "❤️"), ("g5", "12", "😆"), ("a1", "9", "👍")]
        .map(|(id, who, emoji)| InboxChange::Reaction { message_id: id.into(), sender_id: if who.is_empty() { me } else { who }.into(),
            emoji: emoji.into(), timestamp_ms: now }));
    changes.push(InboxChange::Edit { message_id: "m3".into(), sender_id: "7".into(), edited_at_ms: now,
        text: "That one. They finally fixed the oven, so there are croissants again 🥐".into() });
    rest(&mut store, me, now, &changes).map_err(|_| "store")
}

fn rest(store: &mut InboxStore, me: &str, now: u64, changes: &[InboxChange]) -> Result<(), StorageError> {
    store.apply_changes(me, changes)?;
    let mut contacts: Vec<_> = PEOPLE.iter().map(|(id, name)| ContactName { contact_id: (*id).into(), name: Some((*name).into()) }).collect();
    contacts.push(ContactName { contact_id: me.into(), name: Some("Robin Hale".into()) });
    store.upsert_contacts(me, &contacts)?;
    let members: Vec<_> = CHATS.iter().flat_map(|chat| chat.5.iter().copied().chain([me])
        .map(|person| ParticipantChange::Add { thread_id: chat.0.into(), contact_id: person.into() })).collect();
    store.apply_participants(me, &members)?;
    store.apply_admins(me, &[me, "8"].map(|person| AdminUpdate::Set { thread_id: "102".into(), contact_id: person.into(), admin: true }))?;
    store.set_thread_folders(me, &[("107".into(), ThreadFolder::Requests), ("108".into(), ThreadFolder::Archived)])?;
    store.mark_sets(me, &[("m5", 0), ("m6", 1)].map(|(id, index)| SetPlace { thread_id: "101".into(), message_id: id.into(), set_id: "PAIR".into(), index }))?;
    store.link_replies(me, &[("101", "m8", "m3"), ("102", "g6", "g5"), ("103", "a4", "a3"), ("103", "a6", "a5")]
        .map(|(chat, id, target)| ReplyLink { thread_id: chat.into(), message_id: id.into(), target_id: target.into() }))?;
    let event = |chat: &str, id: &str, who: &str, body: &str, ago: u64| InboxMessage { id: id.into(), thread_id: chat.into(), sender_id: who.into(),
        body: body.into(), timestamp_ms: now - ago * MINUTE };
    store.store_events(me, &[event("102", "e1", "8", "Noah named the group Weekend plans.", 305), event("102", "g4", "12", "Sofia created a poll: Which trail?", 120),
        event("103", "call:1", "9", "Missed audio call", 184), event("103", "call:2", me, "Video call · 43 sec", 183)])?;
    let poll = |change| PollUpdate { poll_id: 9, thread_id: Some("102".into()), message_id: Some("g4".into()), creation: Some(true),
        at_ms: now - 120 * MINUTE, change };
    let vote = |option_id, who: &str| poll(PollChange::Vote { option_id, voter_id: who.into(), removed: false });
    store.store_polls(me, &[
        poll(PollChange::Card { question: "Which trail?".into(), options: vec![(1, "Ridge loop".into()), (2, "Lake path".into())], declared: true }),
        poll(PollChange::Option { option_id: 1, text: "Ridge loop".into(), sort_key: Some(1) }),
        poll(PollChange::Option { option_id: 2, text: "Lake path".into(), sort_key: Some(2) }),
        vote(1, "8"), vote(1, me), vote(2, "12"),
    ])?;
    store.store_card(me, "102", "g2", &MessageCard { shared: false, title: "Trails near the lake".into(), subtitle: "Maps, distances and conditions".into(),
        url: "https://example.com/trails".into(), host: "example.com".into(), picture: String::new(), sealed: false, count: 1 })?;
    store.store_mentions(me, &[MessageMentions { thread_id: "102".into(), message_id: "g5".into(),
        spans: vec![MentionSpan { offset: 22, length: 9, target: "8".into() }] }])?;
    store.store_pins(me, &[PinUpdate::Set { thread_id: "102".into(), message_id: "g1".into(), pinned_at: 1 }])?;
    store.note_group_reads(me, &["8", "9"].map(|who| GroupRead { thread: "102".into(), contact: who.into(), through_ms: now as i64 }))?;
    store.note_seen(me, Receipt::Plain { thread: "103", contact: "9", through_ms: now as i64 })?;
    Ok(())
}
