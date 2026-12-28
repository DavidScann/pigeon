use super::super::tests::{Fixture, page};
use super::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, PinUpdate};

const AT: i64 = 1_764_943_857_991;

fn id(ms: i64) -> String {
    let mut bytes = vec![0x80; 13];
    bytes.extend(((ms as u64) << 16).to_be_bytes());
    format!("mid.${}x", URL_SAFE_NO_PAD.encode(bytes))
}

fn pinned(times: &[i64]) -> Fixture {
    let mut f = Fixture::new();
    let pins: Vec<_> = times
        .iter()
        .map(|ms| PinUpdate::Set { thread_id: "42".into(), message_id: id(*ms), pinned_at: *ms })
        .collect();
    f.db.store_pins("7", &pins).unwrap();
    f
}

fn save(f: &mut Fixture, ms: i64) {
    let message = InboxMessage {
        id: id(ms),
        thread_id: "42".into(),
        sender_id: "8".into(),
        body: "sample".into(),
        timestamp_ms: ms as u64,
    };
    f.db.apply_batch(&InboxBatch {
        account: "7".into(),
        expected_checkpoint: f.db.checkpoint().unwrap(),
        next_checkpoint: ms.to_string(),
        messages: vec![message],
    })
    .unwrap();
}

fn loading(f: &Fixture) -> bool {
    f.shared.pins_loading("42")
}

#[test]
fn missing_pins_are_asked_for_one_page_at_a_time_around_their_own_time() {
    let mut f = pinned(&[AT, AT + 1_000, AT + 90_000_000]);
    assert!(!loading(&f));
    assert!(f.shared.ask_pins("42"));
    f.drain();
    f.drain();
    let late = AT + 90_000_000;
    assert_eq!(f.gateway.messages, [(42, late + MARGIN_MS, id(late))]);
    save(&mut f, late);
    f.receive(&[page(late - 50, late, true)]);
    f.drain();
    assert_eq!(f.gateway.messages[1..], [(42, AT + 1_000 + MARGIN_MS, id(AT + 1_000))]);
    // Both others are on this page, so the last is not asked for.
    save(&mut f, AT);
    save(&mut f, AT + 1_000);
    f.receive(&[page(AT, AT + 1_000, true)]);
    f.drain();
    assert_eq!(f.gateway.messages.len(), 2);
    assert!(!loading(&f));
    // Nothing is missing now.
    f.shared.ask_pins("42");
    f.drain();
    assert_eq!(f.gateway.messages.len(), 2);
}

#[test]
fn a_sender_whose_clock_was_ahead_is_looked_for_a_few_pages_back() {
    let mut f = pinned(&[AT]);
    f.shared.ask_pins("42");
    f.drain();
    for back in 1..=3 {
        assert!(loading(&f));
        f.receive(&[page(AT - back * 100, AT - back * 100 + 50, true)]);
        f.drain();
    }
    let asked: Vec<_> = f.gateway.messages.iter().map(|(_, ms, _)| *ms).collect();
    assert_eq!(asked, [AT + MARGIN_MS, AT - 100, AT - 200]);
    assert!(!loading(&f));
}

#[test]
fn a_pins_page_is_never_taken_for_the_older_history_of_the_chat() {
    let mut f = pinned(&[AT, AT - 90_000_000]);
    let newest = AT + 9_000_000_000;
    f.receive(&[page(newest, newest + 100, true)]);
    // The reader scrolls first: the pin waits.
    f.ask(newest);
    f.drain();
    f.shared.ask_pins("42");
    f.drain();
    assert_eq!(f.gateway.messages.len(), 1);
    f.receive(&[page(newest - 100, newest - 1, true)]);
    f.drain();
    assert_eq!(f.gateway.messages.len(), 2);
    // Now the pin is first: the reader waits, and the pin's page leaves the hole known.
    f.ask(newest - 100);
    f.drain();
    assert_eq!((f.gateway.messages.len(), f.state()), (2, Older::Loading));
    save(&mut f, AT);
    f.receive(&[page(AT - 50, AT, true)]);
    f.drain();
    // The reader goes before the next pin.
    assert_eq!(f.gateway.messages[2..], [(42, newest - 100, format!("mid.{}", newest - 100))]);
    f.receive(&[page(newest - 200, newest - 101, true)]);
    f.drain();
    assert_eq!(f.gateway.messages[3..], [(42, AT - 90_000_000 + MARGIN_MS, id(AT - 90_000_000))]);
}

#[test]
fn a_pin_that_cannot_be_had_ends_the_wait() {
    for end in ["refusal", "silence", "offline", "unreadable ID"] {
        let mut f = pinned(&[AT]);
        if end == "unreadable ID" {
            let odd = PinUpdate::Set { thread_id: "42".into(), message_id: "mid.odd".into(), pinned_at: 1 };
            f.db.store_pins("7", &[PinUpdate::Clear { thread_id: "42".into() }, odd]).unwrap();
        }
        f.shared.ask_pins("42");
        f.drain();
        match end {
            "refusal" => f.shared.history_answered(1, false),
            "silence" => {
                f.shared.history_answered(1, true);
                assert!(loading(&f));
                f.now += MAX_ANSWER_WAIT;
                f.drain();
            }
            "offline" => f.shared.finish_history(),
            _ => assert!(f.gateway.messages.is_empty()),
        }
        assert!(!loading(&f), "{end}");
    }
    // Neither an encrypted chat's ID nor a session that is not running asks for anything.
    let f = pinned(&[AT]);
    f.shared.set_phase(Phase::Syncing);
    assert!(!f.shared.ask_pins("42"));
}

#[test]
fn a_message_looked_up_goes_first_and_says_what_became_of_it() {
    let mut f = pinned(&[AT]);
    let (first, second) = (AT - 5_000_000, AT - 9_000_000);
    f.shared.ask_pins("42");
    assert!(f.shared.ask_message("42", &id(first)));
    // Another result was tapped before the first was asked for.
    assert!(f.shared.ask_message("42", &id(second)));
    assert_eq!((f.shared.message_found(&id(first)), f.shared.message_found(&id(second))), (Some(false), None));
    f.drain();
    assert_eq!(f.gateway.messages, [(42, second + MARGIN_MS, id(second))]);
    assert_eq!(f.shared.message_found(&id(second)), None);
    save(&mut f, second);
    f.receive(&[page(second - 50, second, true)]);
    f.drain();
    assert_eq!(f.shared.message_found(&id(second)), Some(true));
    assert_eq!(f.gateway.messages[1].1, AT + MARGIN_MS, "then the pin");

    // One that is here already needs no request, and one that never comes ends the wait.
    f.receive(&[page(AT - 50, AT, false)]);
    f.shared.ask_message("42", &id(second));
    f.drain();
    assert_eq!((f.gateway.messages.len(), f.shared.message_found(&id(second))), (2, Some(true)));
    f.shared.ask_message("42", &id(first));
    f.drain();
    f.now += MAX_ANSWER_WAIT;
    f.drain();
    assert_eq!(f.shared.message_found(&id(first)), Some(false));
    assert!(!f.shared.ask_message("42", "odd"));
}

#[test]
fn a_file_is_looked_up_until_its_link_is_here() {
    let mut f = Fixture::new();
    save(&mut f, AT);
    f.shared.ask_file(42, &id(AT));
    f.drain();
    assert_eq!(f.gateway.messages, [(42, AT + MARGIN_MS, id(AT))]);
    assert!(f.shared.file_coming(&id(AT)) && !loading(&f));
    let link = crate::web_connector::attachments::Link {
        url: "https://example.fbcdn.net/synthetic".into(),
        kind: Some(2),
        ..Default::default()
    };
    lock(&f.shared.pictures).attachments.remember(("42".into(), id(AT)), link);
    f.receive(&[page(AT - 50, AT, true)]);
    f.drain();
    assert!(!f.shared.file_coming(&id(AT)));
    f.shared.ask_file(42, &id(AT));
    f.drain();
    assert_eq!(f.gateway.messages.len(), 1);
}

#[test]
fn an_opened_chat_looks_for_each_of_its_newest_pins_once() {
    let many: Vec<_> = (0..12).map(|day| AT + day * 90_000_000).collect();
    let mut f = pinned(&many);
    f.shared.ask_new_pins("42");
    f.drain();
    let mut asked = 0;
    while loading(&f) {
        asked += 1;
        f.shared.history_answered(asked, false);
        f.shared.ask_new_pins("42");
        f.drain();
    }
    assert_eq!(f.gateway.messages.len(), MAX_OPENED);
    assert_eq!(f.gateway.messages[0].1, many[11] + MARGIN_MS, "the latest pinned goes first");
    // Opening the chat again asks for nothing, and opening the list asks for all of them.
    f.shared.ask_new_pins("42");
    f.drain();
    assert!(!loading(&f));
    f.shared.ask_pins("42");
    f.drain();
    assert_eq!((f.gateway.messages.len(), loading(&f)), (MAX_OPENED + 1, true));
}
