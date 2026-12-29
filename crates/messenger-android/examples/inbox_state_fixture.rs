//! Synthetic, offline fixture for the Java/JNI test of edited, unsent, attachment and reacted messages.

use messenger_core::sqlite::inbox::{AdminUpdate, ChatTimer, ContactName, FactUpdate, GroupRead, HotEmoji, InboxBatch, InboxMessage, InboxStore, MentionSpan, MessageCard, MessageKind, MessageMentions, MessageTimer, ParticipantChange, PinUpdate, PlainCard, PollChange, PollUpdate, Readable, Receipt, ReplyLink, StoredContact, StoredPlace, StoredPoll, ThreadFolder, ThreadMeta, ReplyExtra};
use std::error::Error;

const ACCOUNT: &str = "7";
const THREAD: &str = "state-thread";

fn pin(thread: &str, id: &str, at: i64) -> PinUpdate {
    PinUpdate::Set { thread_id: thread.into(), message_id: id.into(), pinned_at: at }
}

fn message(id: &str, sender: &str, body: &str, at: u64) -> InboxMessage {
    InboxMessage { id: id.into(), thread_id: THREAD.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: at }
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os().nth(1).ok_or("database path is required")?;
    let mut store = InboxStore::open(path.as_ref(), ACCOUNT)?;
    let mut ours = message("g1", ACCOUNT, "synthetic plan", 100);
    ours.thread_id = "group".into();
    let batch = InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: None,
        next_checkpoint: "state-1".into(),
        messages: vec![
            message("m1", "8", "synthetic apples", 1000),
            message("m2", "9", "synthetic secret", 2000),
            message("m5", "8", "synthetic plain", 5000),
            ours,
        ],
    };
    store.apply_batch(&batch)?;
    store.insert_attachment(ACCOUNT, &message("m3", "8", "synthetic caption", 3000), MessageKind::Image)?;
    store.insert_attachment(ACCOUNT, &message("m4", "9", "", 4000), MessageKind::Voice)?;
    store.link_replies(ACCOUNT,&[
        ReplyLink {thread_id:THREAD.into(), message_id:"m5".into(), target_id:"m1".into()},
        ReplyLink {thread_id:THREAD.into(), message_id:"m4".into(), target_id:"m2".into()},
    ])?;
    store.apply_edit(ACCOUNT, "m1", "8", "synthetic oranges", 6000)?;
    store.apply_unsend(ACCOUNT, "m2", "9")?;
    for (who, emoji, at) in [("9", "❤️", 7000), ("10", "❤️", 7001), (ACCOUNT, "😂", 7002)] {
        store.apply_reaction(ACCOUNT, "m3", who, emoji, at)?;
    }
    store.upsert_contacts(ACCOUNT, &[
        ContactName { contact_id: "9".into(), name: Some("Morgan".into()) },
        ContactName { contact_id: "10".into(), name: Some("Sam".into()) },
    ])?;
    // For the Blocked list and the account's own link in Settings.
    store.apply_block_flags(ACCOUNT, &[("10".into(), true)])?;
    store.apply_usernames(ACCOUNT, &[(ACCOUNT.into(), Some("sample.person".into()))])?;
    // Hidden with the message it belongs to.
    store.apply_reaction(ACCOUNT, "m2", "8", "👍", 7003)?;
    store.upsert_contacts(ACCOUNT, &[ContactName { contact_id: "8".into(), name: Some("Ada".into()) }])?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: THREAD.into(), name: Some("Team".into()), kind: 15, encrypted: true,
        last_activity_ms: 3000, unread_count: Some(2), has_messages: false,
    }])?;
    let mut photo = message("p1", ACCOUNT, "synthetic lake", 4000);
    photo.thread_id = "other".into();
    store.insert_attachment(ACCOUNT, &photo, MessageKind::Image)?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: "other".into(), name: None, kind: 1, encrypted: false,
        last_activity_ms: 4000, unread_count: Some(0), has_messages: false,
    }])?;
    let add = |id:&str| ParticipantChange::Add {thread_id:"other".into(),contact_id:id.into()};
    store.apply_participants(ACCOUNT,&[add(ACCOUNT),add("8")])?;
    // One pin whose message is saved and, pinned later, one whose message is not.
    store.store_pins(ACCOUNT, &[pin("other", "p1", 8000), pin("other", "not-saved", 9000)])?;
    let private = |id:&str| ParticipantChange::Add {thread_id:THREAD.into(),contact_id:id.into()};
    store.apply_participants(ACCOUNT,&[private(ACCOUNT),private("8")])?;
    if std::env::args().nth(2).as_deref()==Some("--stickers") {
        store.prepare_stickers(ACCOUNT)?;
        for i in 0..6 {
            let mut source=message(&format!("sample-sticker-{i}"),ACCOUNT,"",100+i);
            if i<3 {source.thread_id="other".into();}
            store.insert_attachment(ACCOUNT,&source,MessageKind::Sticker)?;
        }
        store.apply_unsend(ACCOUNT,"sample-sticker-5",ACCOUNT)?;
        add_scrolling(&mut store)?;
        add_shared(&mut store)?;
        add_events(&mut store)?;
        add_vanishing(&mut store)?;
        add_cards(&mut store)?;
        add_sharp(&mut store)?;
        add_conversation_look(&mut store)?;
        add_people(&mut store)?;
        add_unshown(&mut store)?;
        add_readable(&mut store)?;
        add_sounds(&mut store)?;
        add_photo_runs(&mut store)?;
        add_held(&mut store)?;
    }
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: "group".into(), name: Some("Group".into()), kind: 16, encrypted: true,
        last_activity_ms: 100, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id:&str| ParticipantChange::Add {thread_id:"group".into(),contact_id:id.into()};
    store.apply_participants(ACCOUNT,&[join(ACCOUNT),join("9"),join("10"),join("11")])?;
    let read = |id:&str,at| GroupRead {thread:"group".into(),contact:id.into(),through_ms:at};
    store.note_group_reads(ACCOUNT,&[read("9",100),read("10",101)])?;
    store.note_seen(ACCOUNT,Receipt::Plain {thread:"other",contact:"8",through_ms:4000})?;
    Ok(())
}

/// An unread encrypted chat of messages known only by their type, for the lines they leave and for the
/// unread list. The activity has someone typing now and then in "look", and the group of event lines is marked unread.
fn add_unshown(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "32";
    const START: u64 = 1_766_400_000_000;
    store.upsert_contacts(ACCOUNT, &[ContactName { contact_id: CHAT.into(), name: Some("Taylor".into()) }])?;
    let lines = [MessageKind::Location, MessageKind::ViewOnce, MessageKind::Poll];
    for (at, kind) in lines.into_iter().enumerate() {
        let message = InboxMessage { id: format!("unshown-{at}"), thread_id: CHAT.into(), sender_id: CHAT.into(),
            body: String::new(), timestamp_ms: START + at as u64 };
        store.insert_attachment(ACCOUNT, &message, kind)?;
    }
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: None, kind: 15, encrypted: true,
        last_activity_ms: START + 2, unread_count: Some(3), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[join(ACCOUNT), join(CHAT)])?;
    store.set_unread_mark(ACCOUNT, "700", true)?;
    Ok(())
}

/// An encrypted chat of what is shown from what arrived: a place with and without a name, one with
/// typed words, a live location, a poll, a message edited twice, a contact card, a line with a street address
/// and a group shared with the other person, for their page. All made up.
fn add_readable(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "33";
    const START: u64 = 1_766_200_000_000;
    store.upsert_contacts(ACCOUNT, &[ContactName { contact_id: CHAT.into(), name: Some("Jamie".into()) }])?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: None, kind: 15, encrypted: true,
        last_activity_ms: START, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[join(ACCOUNT), join(CHAT)])?;
    let row = |id: &str, body: &str, n: u64| InboxMessage {
        id: id.into(), thread_id: CHAT.into(), sender_id: CHAT.into(), body: body.into(), timestamp_ms: START + n * 60_000,
    };
    let place = |name: &str, address: &str, live| StoredPlace {
        latitude_e7: 515_007_000, longitude_e7: -1_246_000, name: name.into(), address: address.into(), live,
    };
    let places = [
        ("place-named", "", place("Sample Park North Entrance Beside The Old Boathouse",
            "1 Example Road, Sample Town, A Long Address That Wraps", false)),
        ("place-bare", "", place("", "", false)),
        ("place-words", "synthetic meet me by the gate", place("Sample Cafe", "2 Example Road", false)),
        ("place-live", "", place("", "", true)),
    ];
    for (n, (id, body, shared)) in places.iter().enumerate() {
        let kind = if shared.live { MessageKind::LiveLocation } else { MessageKind::Location };
        store.insert_attachment(ACCOUNT, &row(id, body, n as u64), kind)?;
        store.store_readable(ACCOUNT, CHAT, id, CHAT, Readable::Place(shared))?;
    }
    store.insert_attachment(ACCOUNT, &row("poll-words", "", 4), MessageKind::Poll)?;
    let poll = StoredPoll {
        question: "Which day suits everyone for the synthetic picnic?".into(),
        options: vec!["Friday".into(), "Saturday afternoon, if the weather in this example holds".into(), "Sunday".into()],
    };
    store.store_readable(ACCOUNT, CHAT, "poll-words", CHAT, Readable::Poll(&poll))?;
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: store.checkpoint()?,
        next_checkpoint: "readable-1".into(),
        messages: vec![row("edited-twice", "synthetic see you at five", 5)],
    })?;
    store.apply_edit(ACCOUNT, "edited-twice", CHAT, "synthetic see you at six", START + 6 * 60_000)?;
    store.apply_edit(ACCOUNT, "edited-twice", CHAT, "synthetic see you at half past six", START + 7 * 60_000)?;
    store.insert_attachment(ACCOUNT, &row("contact-card", "", 8), MessageKind::Contact)?;
    let contact = StoredContact {
        name: "Sample Person".into(),
        details: vec![(false, "+1 555 0100".into()), (true, "sample@example.com".into())],
    };
    store.store_readable(ACCOUNT, CHAT, "contact-card", CHAT, Readable::Contact(&contact))?;
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: store.checkpoint()?,
        next_checkpoint: "readable-2".into(),
        messages: vec![row("street", "synthetic come to 1600 Amphitheatre Parkway, Mountain View, CA 94043", 9)],
    })?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: "shared".into(), name: Some("Synthetic weekend".into()), kind: 16, encrypted: true,
        last_activity_ms: START, unread_count: Some(0), has_messages: false,
    }])?;
    let member = |id: &str| ParticipantChange::Add { thread_id: "shared".into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[member(ACCOUNT), member(CHAT), member("31")])?;
    Ok(())
}

/// Two one-to-one chats titled by the other person, for New message's suggestions. One of them is with
/// someone whose picture the activity serves.
fn add_people(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    store.upsert_contacts(ACCOUNT, &[ContactName { contact_id: "31".into(), name: Some("Alex".into()) }])?;
    for (chat, person, at) in [("31", "31", 2600), ("21", "21", 2500)] {
        store.upsert_threads(ACCOUNT, &[ThreadMeta {
            thread_id: chat.into(), name: None, kind: 1, encrypted: false,
            last_activity_ms: at, unread_count: Some(0), has_messages: false,
        }])?;
        let join = |id: &str| ParticipantChange::Add { thread_id: chat.into(), contact_id: id.into() };
        store.apply_participants(ACCOUNT, &[join(ACCOUNT), join(person)])?;
    }
    Ok(())
}

/// The newest chat, for looking at rows: an encrypted group of several people, two with a picture (the
/// activity serves them for contacts 21 and 22) and the rest without, with runs, replies, reactions and unsent
/// messages. It ends with one of our messages in each state: read by more people than a row names, read by
/// one, delivered and only sent.
fn add_conversation_look(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "look";
    const START: u64 = 1_766_500_000_000;
    let row = |id: &str, sender: &str, body: &str, minute: u64| InboxMessage {
        id: id.into(), thread_id: CHAT.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: START + minute * 60_000,
    };
    let messages = vec![
        row("k1", "21", "synthetic first of a run", 0),
        row("k2", "21", "synthetic second of a run, long enough to wrap onto another line on a narrow screen", 1),
        row("k3", "21", "synthetic last of a run", 2),
        row("k4", "22", "synthetic from someone with another picture", 3),
        row("k5", "23", "synthetic from someone with no picture", 4),
        row("k6", ACCOUNT, "synthetic message of mine", 5),
        row("k7", ACCOUNT, "synthetic answer to myself", 6),
        row("k8", "21", "synthetic answer to you", 7),
        row("k9", "22", "synthetic answer to another person", 8),
        row("k10", "23", "synthetic unsent by them", 9),
        row("k11", ACCOUNT, "synthetic unsent by me", 10),
        row("k12", "22", "synthetic answer to an unsent message", 11),
        row("k13", "21", "synthetic answer to a message that is not here", 12),
        row("k14", "23", "synthetic answer to themself", 13),
        row("k15", "23", "synthetic many reactions", 14),
        row("k16", ACCOUNT, "synthetic mine, seen by several", 15),
        row("k17", ACCOUNT, "synthetic mine, seen by one", 16),
        row("k18", ACCOUNT, "synthetic mine, delivered", 17),
        row("k19", ACCOUNT, "synthetic mine, sent", 18),
    ];
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: store.checkpoint()?,
        next_checkpoint: "look-1".into(),
        messages,
    })?;
    store.upsert_contacts(ACCOUNT, &[
        ContactName { contact_id: "21".into(), name: Some("Robin".into()) },
        ContactName { contact_id: "22".into(), name: Some("Jules".into()) },
        ContactName { contact_id: "23".into(), name: Some("Kim".into()) },
        ContactName { contact_id: "24".into(), name: Some("Noor".into()) },
        ContactName { contact_id: "25".into(), name: Some("Pat".into()) },
    ])?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: Some("Look check".into()), kind: 16, encrypted: true,
        last_activity_ms: START + 18 * 60_000, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT,
        &[join(ACCOUNT), join("21"), join("22"), join("23"), join("24"), join("25")])?;
    let read = |who: &str, minute: u64| GroupRead {
        thread: CHAT.into(), contact: who.into(), through_ms: (START + minute * 60_000) as i64,
    };
    store.note_group_reads(ACCOUNT, &[read("21", 15), read("22", 15), read("24", 15), read("25", 15), read("23", 16)])?;
    store.note_delivered(ACCOUNT, Some(CHAT), "21", &["k18".into()])?;
    let reply = |from: &str, to: &str| ReplyLink { thread_id: CHAT.into(), message_id: from.into(), target_id: to.into() };
    store.link_replies(ACCOUNT, &[reply("k7", "k6"), reply("k8", "k6"), reply("k9", "k2"), reply("k12", "k10"),
        reply("k13", "k-absent"), reply("k14", "k5")])?;
    store.apply_unsend(ACCOUNT, "k10", "23")?;
    store.apply_unsend(ACCOUNT, "k11", ACCOUNT)?;
    let reactions = [("21", "👍"), ("22", "❤️"), ("23", "😂"), (ACCOUNT, "😮"), ("24", "😢"), ("25", "😡"), ("26", "👍")];
    for (at, (who, emoji)) in reactions.into_iter().enumerate() {
        store.apply_reaction(ACCOUNT, "k15", who, emoji, START + 900_000 + at as u64)?;
    }
    store.apply_reaction(ACCOUNT, "k6", "21", "❤️", START + 901_000)?;
    Ok(())
}

/// Pictures sent together, for the grid they share: runs of two, three, five (the third a video) and twelve,
/// with words between them. The activity makes up their files from the number at the end of each ID.
fn add_photo_runs(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "photo-runs";
    const START: u64 = 1_766_460_000_000;
    let row = |id: String, sender: &str, body: &str, at: u64| InboxMessage {
        id, thread_id: CHAT.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: at,
    };
    let runs = [("8", 2u64), (ACCOUNT, 3), ("8", 5), (ACCOUNT, 12)];
    let mut words = vec![row("runs-words-0".into(), "8", "synthetic pictures follow", START)];
    for (run, (sender, count)) in runs.into_iter().enumerate() {
        let at = START + (run as u64 * 10 + 5) * 60_000;
        for n in 1..=count {
            let kind = if count == 5 && n == 3 { MessageKind::Video } else { MessageKind::Image };
            store.insert_attachment(ACCOUNT, &row(format!("runs-{count}-{n}"), sender, "", at + n * 1000), kind)?;
        }
        words.push(row(format!("runs-words-{}", run + 1), if sender == ACCOUNT { "8" } else { ACCOUNT },
            "synthetic words between", at + 5 * 60_000));
    }
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: store.checkpoint()?,
        next_checkpoint: "photo-runs-1".into(),
        messages: words,
    })?;
    store.apply_reaction(ACCOUNT, "runs-5-2", "8", "❤️", START + 40 * 60_000)?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: Some("Photo runs".into()), kind: 15, encrypted: true,
        last_activity_ms: START + 40 * 60_000, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[join(ACCOUNT), join("8")])?;
    Ok(())
}

/// A chat of things that happen in place: two voice messages, a GIF sent as a picture, one sent as a video
/// and phone numbers from the range kept for fiction. The activity makes up their files.
fn add_sounds(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "sounds";
    const START: u64 = 1_766_450_000_000;
    let row = |id: &str, sender: &str, body: &str, minute: u64| InboxMessage {
        id: id.into(), thread_id: CHAT.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: START + minute * 60_000,
    };
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: store.checkpoint()?,
        next_checkpoint: "sounds-1".into(),
        messages: vec![row("s1", "8", "synthetic call 555-0100 or +1 202 555 0143", 0)],
    })?;
    store.insert_attachment(ACCOUNT, &row("s2", "8", "", 1), MessageKind::Voice)?;
    store.insert_attachment(ACCOUNT, &row("s3", ACCOUNT, "", 2), MessageKind::Voice)?;
    store.insert_attachment(ACCOUNT, &row("s4", "8", "", 3), MessageKind::Image)?;
    store.insert_attachment(ACCOUNT, &row("s5", "8", "", 4), MessageKind::Video)?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: Some("Sounds and motion".into()), kind: 15, encrypted: true,
        last_activity_ms: START + 4 * 60_000, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[join(ACCOUNT), join("8")])?;
    Ok(())
}

/// A plain chat named "Held emoji" with the same thumbs-up held to sizes 1, 2 and 3, once at the usual size, and some words.
fn add_held(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "held";
    const START: u64 = 1_766_400_000_000;
    let row = |id: &str, body: &str, minute: u64| InboxMessage {
        id: id.into(), thread_id: CHAT.into(), sender_id: "8".into(), body: body.into(), timestamp_ms: START + minute * 60_000,
    };
    let expected = store.checkpoint()?;
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: expected,
        next_checkpoint: "held-1".into(),
        messages: vec![row("h0", "👍", 0), row("h1", "👍", 1), row("h2", "👍", 2), row("h3", "👍", 3), row("hw", "words", 4)],
    })?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: Some("Held emoji".into()), kind: 1, encrypted: false,
        last_activity_ms: START + 240_000, unread_count: Some(0), has_messages: false,
    }])?;
    let held = |id: &str, size| HotEmoji { thread_id: CHAT.into(), message_id: id.into(), size };
    store.store_hot_emoji(ACCOUNT, &[held("h1", 1), held("h2", 2), held("h3", 3)])?;
    // The words were sent on from elsewhere, and answer a story that is not a message here.
    store.mark_forwarded(ACCOUNT, &[(CHAT.into(), "hw".into())])?;
    store.store_quotes(ACCOUNT, &[ReplyExtra {
        thread_id: CHAT.into(), message_id: "hw".into(), target_id: "story".into(), sender_id: "8".into(),
        excerpt: "synthetic story".into(), line: "Replied to a synthetic story".into(),
    }])?;
    Ok(())
}

/// A plain group with event lines around its messages, the newest thing being an event, and one nickname.
fn add_events(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "700";
    const START: u64 = 1_766_300_000_000;
    let row = |id: &str, sender: &str, body: &str, minute: u64| InboxMessage {
        id: id.into(), thread_id: CHAT.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: START + minute * 60_000,
    };
    let messages = vec![row("e2", "9", "synthetic hello", 1), row("e3", "8", "@Captain synthetic answer", 2)];
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: Some("shared-1".into()),
        next_checkpoint: "events-1".into(),
        messages,
    })?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: Some("Group events".into()), kind: 2, encrypted: false,
        last_activity_ms: START + 120_000, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[join(ACCOUNT), join("8"), join("9"),
        ParticipantChange::Nickname { thread_id: CHAT.into(), contact_id: "9".into(), name: Some("Captain".into()) }])?;
    // The account and one other run the group, so that admin changes are offered on its member screen.
    let admin = |id: &str| AdminUpdate::Set { thread_id: CHAT.into(), contact_id: id.into(), admin: true };
    store.apply_admins(ACCOUNT, &[admin(ACCOUNT), admin("8")])?;
    store.apply_chat_facts(ACCOUNT, &[
        FactUpdate::Invite { thread_id: CHAT.into(), link: Some("https://example.org/j/Synthetic123/".into()) },
        FactUpdate::Approval { thread_id: CHAT.into(), on: true },
        FactUpdate::Disappearing { thread_id: CHAT.into(), on: true },
    ])?;
    store.store_mentions(ACCOUNT, &[MessageMentions { thread_id: CHAT.into(), message_id: "e3".into(),
        spans: vec![MentionSpan { offset: 0, length: 8, target: "9".into() }] }])?;
    store.store_events(ACCOUNT, &[
        row("e1", "8", "Ada created the group.", 0),
        row("e4", "8", "Ada named the group Group events and changed the theme to a synthetic color with a long name.", 3),
        row("e5", "9", "Morgan changed the emoji.", 90),
        row("e6", "8", "Ada created a poll.", 100),
        row("e7", "9", "Morgan voted for \"The pier\" in the poll.", 101),
        row("e8", "8", "Ada created a poll.", 102),
    ])?;
    // A poll on the line that announced it, with votes from the account and both others.
    let poll = |change: PollChange| PollUpdate {
        poll_id: 500, thread_id: Some(CHAT.into()), message_id: None, creation: None, at_ms: 0, change,
    };
    let announced = |change| PollUpdate { message_id: Some("e6".into()), ..poll(change) };
    let mut rows = vec![
        PollUpdate { creation: Some(true), ..announced(PollChange::Seen) },
        announced(PollChange::Card {
            question: "Where should the synthetic picnic be?".into(), options: Vec::new(), declared: true,
        }),
    ];
    for (option_id, text) in [(1, "The park"), (2, "The pier"), (3, "A long synthetic option that wraps onto a second line on a narrow screen")] {
        rows.push(poll(PollChange::Option { option_id, text: text.into(), sort_key: Some(option_id) }));
    }
    for (option_id, voter) in [(1, ACCOUNT), (1, "8"), (2, "9")] {
        rows.push(poll(PollChange::Vote { option_id, voter_id: voter.into(), removed: false }));
    }
    // The vote moved the poll to its own line.
    rows.push(PollUpdate { message_id: Some("e7".into()), creation: Some(false), ..poll(PollChange::Seen) });
    // One with more options than a card shows at once.
    let many = |change: PollChange| PollUpdate { poll_id: 501, message_id: Some("e8".into()), creation: Some(true), ..poll(change) };
    rows.push(many(PollChange::Card { question: "Which day?".into(), options: Vec::new(), declared: true }));
    for day in 1..=12 {
        rows.push(many(PollChange::Option { option_id: day, text: format!("Day {day}"), sort_key: Some(day) }));
    }
    for (option_id, voter) in [(9, ACCOUNT), (11, "8"), (11, "9")] {
        rows.push(many(PollChange::Vote { option_id, voter_id: voter.into(), removed: false }));
    }
    store.store_polls(ACCOUNT, &rows)?;
    store.store_pins(ACCOUNT, &[pin(CHAT, "e2", 8000), pin(CHAT, "e-not-saved", 9000)])?;
    // More people than one page of the reactions list holds, the account among them.
    let names: Vec<_> = (0..20)
        .map(|n| ContactName { contact_id: format!("{}", 400 + n), name: Some(format!("Synthetic person {n}")) })
        .collect();
    store.upsert_contacts(ACCOUNT, &names)?;
    for n in 0..80u64 {
        let emoji = ["👍", "❤️", "😂", "😮"][(n % 7).min(3) as usize];
        store.apply_reaction(ACCOUNT, "e2", &format!("{}", 400 + n), emoji, START + 1000 + n)?;
    }
    store.apply_reaction(ACCOUNT, "e2", ACCOUNT, "❤️", START + 2000)?;
    Ok(())
}

/// An encrypted chat with a timer. Its last two texts go a while after the chat is first on screen,
/// so the saved file does not depend on when it was built.
fn add_vanishing(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "vanishing";
    const START: u64 = 1_766_400_000_000;
    let row = |id: &str, sender: &str, body: &str, minute: u64| InboxMessage {
        id: id.into(), thread_id: CHAT.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: START + minute * 60_000,
    };
    let goes = |id: &str, seconds: u64| MessageTimer {
        message_id: id.into(), sender_id: "8".into(), deadline_ms: None, read_window_ms: Some(seconds * 1000),
    };
    store.apply_batch_expiring(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: Some("events-1".into()),
        next_checkpoint: "vanishing-1".into(),
        messages: vec![row("v1", "8", "synthetic message that stays", 0), row("v2", "8", "synthetic first to go", 1),
            row("v3", ACCOUNT, "synthetic reply that stays", 2), row("v4", "8", "synthetic last to go", 3)],
    }, &[goes("v2", 20), goes("v4", 60)], START)?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: Some("Vanishing".into()), kind: 15, encrypted: true,
        last_activity_ms: START + 180_000, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[join(ACCOUNT), join("8")])?;
    store.link_replies(ACCOUNT, &[ReplyLink { thread_id: CHAT.into(), message_id: "v3".into(), target_id: "v2".into() }])?;
    store.set_chat_timer(ACCOUNT, CHAT, ChatTimer { lifetime_secs: 86_400, after_read: false, set_ms: START }, None)?;
    Ok(())
}

/// A link with its card in a plain chat, and a shared post in an encrypted one. Neither has a preview picture.
fn add_cards(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const PLAIN: &str = "701";
    const SEALED: &str = "702";
    const START: u64 = 1_766_299_000_000;
    let row = |id: &str, chat: &str, body: &str| InboxMessage {
        id: id.into(), thread_id: chat.into(), sender_id: "8".into(), body: body.into(), timestamp_ms: START,
    };
    let chat = |id: &str, name: &str, kind: i64| ThreadMeta {
        thread_id: id.into(), name: Some(name.into()), kind, encrypted: kind == 15,
        last_activity_ms: START, unread_count: Some(0), has_messages: false,
    };
    store.upsert_threads(ACCOUNT, &[chat(PLAIN, "Link card", 1), chat(SEALED, "Shared post card", 15)])?;
    let card = |shared, title: &str, subtitle: &str, url: &str| MessageCard {
        shared, title: title.into(), subtitle: subtitle.into(), url: url.into(), host: "example.org".into(), count: 1,
        ..MessageCard::default()
    };
    let link = card(false, "Synthetic article", "A synthetic description of an example page", "https://example.org/article");
    let original = row("c1", PLAIN, "synthetic read this https://example.org/article");
    store.apply_plain_cards(ACCOUNT, &[PlainCard {
        thread: PLAIN, id: "c1", original: Some(&original), card: &link, card_only: false,
    }])?;
    let post = card(true, "Synthetic post", "Synthetic author", "https://example.org/post");
    // Chained from wherever the fixture has got to, so the order of the additions does not matter.
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: store.checkpoint()?,
        next_checkpoint: "cards-1".into(),
        messages: vec![row("c2", SEALED, "")],
    })?;
    store.store_card(ACCOUNT, SEALED, "c2", &post)?;
    Ok(())
}

/// Large photos for the viewer's zoom: a JPEG in each EXIF orientation, a PNG, a see-through PNG and a
/// WebP, then a longer video. The rows of `sharp-later` are moved here by hand while the viewer is open.
fn add_sharp(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "sharp";
    const START: u64 = 1_766_290_000_000;
    let chat = |id: &str, name: &str| ThreadMeta {
        thread_id: id.into(), name: Some(name.into()), kind: 15, encrypted: true,
        last_activity_ms: START, unread_count: Some(0), has_messages: false,
    };
    store.upsert_threads(ACCOUNT, &[chat(CHAT, "Sharp photos"), chat("sharp-later", "Later photos")])?;
    let rows = [("1", 1), ("2", 2), ("3", 3), ("4", 4), ("5", 5), ("6", 6), ("7", 7), ("8", 8), ("png", 9), ("clear", 10),
        ("webp", 11), ("video", 12), ("later-photo", 13), ("later-video", 14)];
    for (name, n) in rows {
        let kind = if name.ends_with("video") { MessageKind::Video } else { MessageKind::Image };
        store.insert_attachment(ACCOUNT, &InboxMessage {
            id: format!("sharp-{name}"), thread_id: if n > 12 { "sharp-later" } else { CHAT }.into(), sender_id: "8".into(),
            body: String::new(), timestamp_ms: START + n * 60_000,
        }, kind)?;
    }
    for thread in [CHAT, "sharp-later"] {
        let join = |id: &str| ParticipantChange::Add { thread_id: thread.into(), contact_id: id.into() };
        store.apply_participants(ACCOUNT, &[join(ACCOUNT), join("8")])?;
    }
    Ok(())
}

/// An encrypted chat with more photos than one gallery page, videos, files and links. One photo was unsent.
fn add_shared(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    const CHAT: &str = "shared-media";
    const START: u64 = 1_766_000_000_000;
    let item = |id: String, body: &str, n: u64| InboxMessage {
        id, thread_id: CHAT.into(), sender_id: "8".into(), body: body.into(), timestamp_ms: START + n * 3_600_000,
    };
    for n in 0..72u64 {
        let kind = if n % 9 == 4 { MessageKind::Video } else { MessageKind::Image };
        store.insert_attachment(ACCOUNT, &item(format!("shared-picture-{n}"), "", n), kind)?;
    }
    store.apply_unsend(ACCOUNT, "shared-picture-71", "8")?;
    store.insert_attachment(ACCOUNT, &item("shared-document".into(), "Synthetic notes.txt", 80), MessageKind::Document)?;
    store.insert_attachment(ACCOUNT, &item("shared-voice".into(), "", 81), MessageKind::Voice)?;
    store.insert_attachment(ACCOUNT, &item("shared-captioned".into(), "synthetic page https://example.org/guide", 82),
        MessageKind::Image)?;
    store.apply_batch(&InboxBatch {
        account: ACCOUNT.into(),
        expected_checkpoint: Some("long-11".into()),
        next_checkpoint: "shared-1".into(),
        messages: vec![item("shared-links".into(), "synthetic sites example.com/first and https://example.net/second", 83)],
    })?;
    store.upsert_threads(ACCOUNT, &[ThreadMeta {
        thread_id: CHAT.into(), name: Some("Shared media".into()), kind: 15, encrypted: true,
        last_activity_ms: START + 83 * 3_600_000, unread_count: Some(0), has_messages: false,
    }])?;
    let join = |id: &str| ParticipantChange::Add { thread_id: CHAT.into(), contact_id: id.into() };
    store.apply_participants(ACCOUNT, &[join(ACCOUNT), join("8")])?;
    Ok(())
}

/// A chat of many pages, more chats than one page holds, and one chat for each folder.
fn add_scrolling(store: &mut InboxStore) -> Result<(), Box<dyn Error>> {
    let meta = |id: &str, name: &str, at: u64| ThreadMeta {
        thread_id: id.into(), name: Some(name.into()), kind: 1, encrypted: false,
        last_activity_ms: at, unread_count: Some(0), has_messages: false,
    };
    let mut threads = vec![meta("long", "Long", 3500), meta("asks", "Asks", 90), meta("junk", "Junk", 80), meta("kept", "Kept", 70)];
    let mut checkpoint = "state-1".to_owned();
    for page in 0..12u64 {
        let next = format!("long-{page}");
        let mut messages: Vec<_> = (page * 100..page * 100 + 100)
            .map(|n| InboxMessage {
                id: format!("long-{n}"), thread_id: "long".into(),
                sender_id: if n % 3 == 0 { ACCOUNT } else { "8" }.into(),
                body: if n == 1195 { "synthetic link https://example.com/page".into() }
                    else { format!("synthetic line {n}{}", " and more".repeat((n % 5) as usize * 3)) },
                timestamp_ms: 1000 + n,
            })
            .collect();
        if page == 0 {
            for id in ["asks", "junk", "kept"] {
                messages.push(InboxMessage { id: format!("{id}-1"), thread_id: id.into(), sender_id: "9".into(), body: "synthetic hello".into(), timestamp_ms: 60 });
            }
            for n in 0..120 {
                let id = format!("chat-{n}");
                threads.push(meta(&id, &format!("Chat {n}"), 50));
                messages.push(InboxMessage { id: format!("{id}-1"), thread_id: id, sender_id: "10".into(), body: "synthetic".into(), timestamp_ms: 50 });
            }
        }
        store.apply_batch(&InboxBatch { account: ACCOUNT.into(), expected_checkpoint: Some(checkpoint), next_checkpoint: next.clone(), messages })?;
        checkpoint = next;
    }
    store.upsert_threads(ACCOUNT, &threads)?;
    // A quote and a pin of messages many pages up, for a jump to one that is not loaded.
    store.link_replies(ACCOUNT, &[ReplyLink { thread_id: "long".into(), message_id: "long-1198".into(), target_id: "long-3".into() }])?;
    store.store_pins(ACCOUNT, &[pin("long", "long-5", 8000)])?;
    store.set_thread_folders(ACCOUNT, &[
        ("asks".into(), ThreadFolder::Requests), ("junk".into(), ThreadFolder::Spam), ("kept".into(), ThreadFolder::Archived),
    ])?;
    Ok(())
}
