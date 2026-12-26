use super::super::tests::{Fixture, page};
use super::*;
use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage};
use messenger_protocol::lightspeed::{MessageRange, MessageRangeLimit};

fn after(min: i64, max: i64, more: bool) -> Record {
    let Record::MessageRange(range) = page(min, max, true) else { unreachable!() };
    Record::MessageRange(MessageRange { has_more_after: more, ..range })
}

fn save(f: &mut Fixture, times: &[i64]) {
    let messages = times
        .iter()
        .map(|&at| InboxMessage {
            id: format!("mid.{at}"),
            thread_id: "42".into(),
            sender_id: "8".into(),
            body: "words".into(),
            timestamp_ms: at as u64,
        })
        .collect();
    f.db.apply_batch(&InboxBatch {
        account: "7".into(),
        expected_checkpoint: f.db.checkpoint().unwrap(),
        next_checkpoint: format!("{times:?}"),
        messages,
    })
    .unwrap();
}

fn ask(f: &mut Fixture, top: i64, at: i64, bottom: i64) {
    f.shared.ask_around("42", top, at, bottom, f.now);
    f.drain();
}

fn state(f: &Fixture) -> (Older, i64, i64) {
    f.shared.around_state("42")
}

#[test]
fn a_place_far_back_grows_both_ways_until_nothing_is_missing() {
    let mut f = Fixture::new();
    save(&mut f, &[200, 900]);
    f.receive(&[page(900, 900, true)]);
    // Alone at first: what follows is asked for before what precedes.
    ask(&mut f, 200, 200, 200);
    assert_eq!(f.gateway.after, [(42, 200, "mid.200".to_owned())]);
    assert_eq!(state(&f), (Older::Loading, 200, 200));
    save(&mut f, &[250, 300]);
    f.receive(&[after(200, 300, true)]);
    assert_eq!(state(&f), (Older::Loaded, 200, 300));
    // The screen does not reach the later end now, but the earlier one.
    ask(&mut f, 200, 200, 250);
    assert_eq!(f.gateway.messages, [(42, 200, "mid.200".to_owned())]);
    f.receive(&[page(100, 199, true)]);
    assert_eq!(state(&f), (Older::Loaded, 100, 300));
    ask(&mut f, 150, 200, 250);
    assert_eq!((state(&f), f.gateway.messages.len()), ((Older::Stored, 100, 300), 1));
    // Up to the newest stretch and down to the first message.
    ask(&mut f, 150, 200, 300);
    assert_eq!(f.gateway.after.last().unwrap(), &(42, 300, "mid.300".to_owned()));
    f.receive(&[after(300, 950, true)]);
    assert_eq!(state(&f), (Older::Loaded, 100, 0));
    ask(&mut f, 100, 200, 900);
    f.receive(&[Record::MessageRangeLimit(MessageRangeLimit { thread_key: 42, timestamp_ms: 100, flags: (false, false) })]);
    assert_eq!(state(&f), (Older::Loaded, 0, 0));
    ask(&mut f, 100, 200, 900);
    assert_eq!((state(&f).0, f.gateway.messages.len(), f.gateway.after.len()), (Older::Stored, 2, 2));
}

#[test]
fn the_last_page_meets_the_newest_stretch() {
    let mut f = Fixture::new();
    save(&mut f, &[200, 900]);
    // The newest stretch was never described: it is not mistaken for the place further back.
    ask(&mut f, 0, 200, 200);
    f.receive(&[after(200, 400, false)]);
    assert_eq!(state(&f), (Older::Loaded, 200, 0));
    assert_eq!(
        f.db.older_history("7", "42", 200).unwrap(),
        OlderHistory::Before { timestamp_ms: 200, id: "mid.200".into() }
    );
}

#[test]
fn only_its_own_answer_counts_and_a_refusal_waits() {
    let mut f = Fixture::new();
    save(&mut f, &[200, 900]);
    f.receive(&[page(900, 900, true)]);
    ask(&mut f, 300, 200, 200);
    // A new message, and the older history of the chat asked for meanwhile, stay apart.
    f.receive(&[page(990, 990, true)]);
    assert_eq!(state(&f).0, Older::Loading);
    f.ask(900);
    f.drain();
    assert!(f.gateway.messages.is_empty(), "one request for a chat at a time");
    f.shared.history_answered(1, false);
    assert_eq!(state(&f).0, Older::Failed);
    f.drain();
    assert_eq!(f.gateway.messages.len(), 1);
    ask(&mut f, 300, 200, 200);
    assert_eq!((state(&f).0, f.gateway.after.len()), (Older::Failed, 1));
    f.receive(&[page(700, 900, true)]);
    f.now += COOL_DOWN * 2;
    ask(&mut f, 300, 200, 200);
    assert_eq!(f.gateway.after.len(), 2);
    // The server repeats itself: asking again would, too.
    f.receive(&[after(200, 200, true)]);
    assert_eq!(state(&f).0, Older::Failed);
    f.now += COOL_DOWN * 2;
    ask(&mut f, 300, 200, 200);
    f.now += MAX_WAIT;
    f.drain();
    assert_eq!(state(&f).0, Older::Failed, "no answer");
    assert_eq!(f.shared.around_state("43").0, Older::Unavailable);
}
