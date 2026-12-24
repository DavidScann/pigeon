//! Pinned messages of encrypted chats. Synthetic IDs and a pretend server: nothing is sent.

use super::*;
use crate::web_connector::catalog::Reads;
use messenger_core::sqlite::inbox::MessageTimer;
use messenger_protocol::{
    connector::HttpResponse,
    lightspeed::SealedPin,
    web_session::{GraphqlSession, WebHost, WebSessionCookies, parse_bootstrap_page},
};
use serde_json::{Value as Json, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

fn session() -> GraphqlSession {
    let account = "100000000000001";
    let cookies = WebSessionCookies::from_cookie_header(&format!(
        "c_user={account}; xs=synthetic-xs; datr=synthetic-datr"
    ))
    .unwrap();
    let define = |name: &str, config: Json| json!([name, [], config, 7]);
    let script = json!({"require": [["ScheduledServerJS", "handle", null, [{"__bbox": {"define": [
        define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
        define("LSD", json!({"token": "synthetic-lsd"})),
        define("CurrentUserInitialData", json!({"USER_ID": account, "ACCOUNT_ID": account, "APP_ID": "1000000000000099"})),
        define("DGWWebConfig", json!({"appId": "1000000000000098"})),
        define("MqttWebDeviceID", json!({"clientID": "synthetic-client"})),
        define("LSPlatformMessengerSyncParams", json!({"mailbox": "{}", "contact": "{}", "e2ee": "{}"})),
    ]}}]]]});
    let html = format!("<script type=\"application/json\">{script}</script>");
    let page = parse_bootstrap_page(html.as_bytes(), &cookies).unwrap();
    GraphqlSession::new(WebHost::Facebook, &cookies, &page).unwrap()
}

/// Answers from a queue, none meaning the request got no answer, and keeps each request's form.
#[derive(Clone, Default)]
struct Server {
    answers: Arc<Mutex<VecDeque<(u16, String)>>>,
    asked: Arc<Mutex<Vec<String>>>,
}

impl Server {
    fn answer(&self, status: u16, body: &str) {
        lock(&self.answers).push_back((status, body.to_owned()));
    }

    fn done(&self, pinned: bool) {
        let field = if pinned { "messenger_pin_message_v2" } else { "xfb_messenger_unpin_message_v2" };
        self.answer(200, &json!({"data": {field: {"client_mutation_id": null}}}).to_string());
    }

    fn asked(&self) -> Vec<String> {
        lock(&self.asked).clone()
    }
}

/// The plain fixture with the sealed one-to-one, a message in each encrypted chat and a session.
fn fixture() -> (Fixture, Server) {
    let mut f = with_sealed_one();
    save(&mut f, SEALED_ONE, "7001");
    save(&mut f, SECRET, "7002");
    let server = Server::default();
    let asked = server.clone();
    let _ = f.shared.reads.set(Reads::new(
        session(),
        Box::new(move |request| {
            lock(&asked.asked).push(String::from_utf8(request.body().to_vec()).unwrap());
            let (status, body) = lock(&asked.answers).pop_front()?;
            Some(HttpResponse {
                status,
                headers: Vec::new(),
                final_url: request.url().into(),
                body: body.into_bytes(),
            })
        }),
    ));
    (f, server)
}

/// The socket thread's turn, then the asking thread's, here on this one.
fn run(f: &mut Fixture) {
    f.dispatch(0);
    if let Some((id, pin)) = f.shared.take_sealed_pin() {
        f.shared.ask_sealed_pin(id, &pin);
    }
}

fn offered(f: &Fixture, thread: i64, id: &str) -> bool {
    let (path, account) = f.shared.inbox.get().unwrap();
    sealed_pin_offered(path, account, &thread.to_string(), id)
}

fn row(thread_key: i64, id: &str, pinned: bool) -> Record {
    Record::SealedPin(SealedPin {
        thread_key,
        message_id: id.into(),
        pinned_at: 9,
        pinned,
    })
}

#[test]
fn an_encrypted_chats_pin_is_one_change_and_only_its_answer_saves_it() {
    for (chat, id) in [(SEALED_ONE, "7001"), (SECRET, "7002")] {
        let (mut f, server) = fixture();
        let errors = r#"for (;;);{"errors":[{"message":"secret words"}],"data":null}"#;
        let null = r#"{"data":{"messenger_pin_message_v2":null}}"#;
        for (answer, state) in [
            (Some((200, errors)), "failed"),
            (Some((200, null)), "failed"),
            (Some((500, "")), "unknown"),
            (Some((200, "<html>")), "unknown"),
            (None, "unknown"),
        ] {
            if let Some((status, body)) = answer {
                server.answer(status, body);
            }
            let before = server.asked().len();
            let request = f.queue(chat, pin(id, true)).unwrap();
            run(&mut f);
            assert_eq!(f.state(request), state, "{answer:?}");
            assert!(!listed(&f, chat, id), "{answer:?}");
            f.dispatch(100);
            run(&mut f);
            assert_eq!(server.asked().len(), before + 1, "asked once, never again");
        }
        for pinned in [true, false] {
            server.done(pinned);
            let changes = lock(&f.shared.status).changes;
            let request = f.queue(chat, pin(id, pinned)).unwrap();
            assert_eq!(listed(&f, chat, id), !pinned, "nothing is kept on the request alone");
            run(&mut f);
            assert_eq!(f.state(request), "done");
            assert_eq!(listed(&f, chat, id), pinned);
            assert_eq!(lock(&f.shared.status).changes, changes + 1, "the chat is drawn again");
        }
        let asked = server.asked();
        let [pinned, unpinned] = &asked[asked.len() - 2..] else { panic!() };
        assert!(pinned.contains("doc_id=30188355697418640"), "{pinned}");
        assert!(unpinned.contains("doc_id=29797989069860162"), "{unpinned}");
        let variables = format!(
            "variables=%7B%22input%22%3A%7B%22message_id%22%3A%22{id}%22%2C%22thread_id%22%3A%22{chat}%22%7D%7D"
        );
        assert!(pinned.contains(&variables), "{pinned}");
        assert!(f.gateway.sent.is_empty(), "no task for an encrypted pin");
    }
}

#[test]
fn an_encrypted_pin_is_offered_only_where_it_may_be_asked() {
    let (mut f, server) = fixture();
    for (chat, id) in [(SEALED_ONE, "7001"), (SECRET, "7002")] {
        assert!(offered(&f, chat, id));
    }
    // Not another chat's, one that is not here (a failed send is never saved), or a plain ID.
    save(&mut f, SEALED_ONE, "mid.$old");
    save(&mut f, GROUP, "7100");
    for (chat, id) in [
        (SECRET, "7001"),
        (SEALED_ONE, "7999"),
        (SEALED_ONE, "mid.$old"),
        (GROUP, "7100"),
        (999, "7001"),
    ] {
        assert!(!offered(&f, chat, id), "{chat} {id}");
    }
    for (chat, id) in [(SECRET, "7001"), (SEALED_ONE, "7999"), (SEALED_ONE, "mid.$old")] {
        assert_eq!(f.queue(chat, pin(id, true)), None);
    }
    // Unsent, set to disappear.
    save(&mut f, SEALED_ONE, "7003");
    f.store.apply_unsend(OWN, "7003", "8").unwrap();
    f.store
        .apply_batch_expiring(
            &InboxBatch {
                account: OWN.into(),
                expected_checkpoint: f.store.checkpoint().unwrap(),
                next_checkpoint: "timed".into(),
                messages: vec![InboxMessage {
                    id: "7004".into(),
                    thread_id: SEALED_ONE.to_string(),
                    sender_id: "8".into(),
                    body: "sample".into(),
                    timestamp_ms: 5,
                }],
            },
            &[MessageTimer {
                message_id: "7004".into(),
                sender_id: "8".into(),
                deadline_ms: Some(5_000_000_000_000),
                read_window_ms: None,
            }],
            1,
        )
        .unwrap();
    for id in ["7003", "7004"] {
        assert!(!offered(&f, SEALED_ONE, id), "{id}");
        assert_eq!(f.queue(SEALED_ONE, pin(id, true)), None, "{id}");
    }
    // Held in requests or spam, or blocked.
    for folder in [ThreadFolder::Requests, ThreadFolder::Spam] {
        f.store
            .set_thread_folders(OWN, &[(SEALED_ONE.to_string(), folder)])
            .unwrap();
        assert!(!offered(&f, SEALED_ONE, "7001"), "{folder:?}");
        assert_eq!(f.queue(SEALED_ONE, pin("7001", true)), None, "{folder:?}");
    }
    f.store
        .set_thread_folders(OWN, &[(SEALED_ONE.to_string(), ThreadFolder::Inbox)])
        .unwrap();
    assert!(offered(&f, SEALED_ONE, "7001"));
    block_contact(&mut f, "8");
    assert!(!offered(&f, SEALED_ONE, "7001"));
    assert_eq!(f.queue(SEALED_ONE, pin("7001", true)), None);
    assert!(server.asked().is_empty());
}

#[test]
fn allow_sending_and_the_chat_are_checked_again_before_an_encrypted_pin_leaves() {
    let (mut f, server) = fixture();
    f.shared.set_sending_allowed(false);
    assert_eq!(f.queue(SEALED_ONE, pin("7001", true)), None);
    f.shared.set_sending_allowed(true);
    // Switched off while queued.
    let request = f.queue(SEALED_ONE, pin("7001", true)).unwrap();
    f.shared.set_sending_allowed(false);
    run(&mut f);
    assert_eq!(f.state(request), "failed");
    f.shared.set_sending_allowed(true);
    // Switched off between the socket thread and the asking thread.
    let request = f.queue(SEALED_ONE, pin("7001", true)).unwrap();
    f.dispatch(0);
    let (id, ask) = f.shared.take_sealed_pin().unwrap();
    assert!(f.shared.take_sealed_pin().is_none(), "handed over once");
    f.shared.set_sending_allowed(false);
    f.shared.ask_sealed_pin(id, &ask);
    assert_eq!(f.state(request), "failed");
    f.shared.set_sending_allowed(true);
    // Taken back while queued.
    let request = f.queue(SEALED_ONE, pin("7001", true)).unwrap();
    f.store.apply_unsend(OWN, "7001", "8").unwrap();
    run(&mut f);
    assert_eq!(f.state(request), "failed");
    assert!(server.asked().is_empty());
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn without_a_session_to_ask_nothing_is_queued() {
    let mut f = with_sealed_one();
    save(&mut f, SEALED_ONE, "7001");
    assert_eq!(f.queue(SEALED_ONE, pin("7001", true)), None);
}

#[test]
fn a_slow_answer_ends_unknown_and_still_saves_what_the_server_did() {
    let (mut f, server) = fixture();
    server.done(true);
    let request = f.queue(SEALED_ONE, pin("7001", true)).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "sent");
    let (id, ask) = f.shared.take_sealed_pin().unwrap();
    f.dispatch(46);
    assert_eq!(f.state(request), "unknown");
    f.shared.ask_sealed_pin(id, &ask);
    assert_eq!(f.state(request), "unknown");
    assert!(listed(&f, SEALED_ONE, "7001"));
}

#[test]
fn rows_of_an_encrypted_chat_keep_its_list_whoever_pinned() {
    let (mut f, server) = fixture();
    // As synced: a pin of a message not saved yet, one of ours, and an unpin.
    let rows = [row(SEALED_ONE, "7001", true), row(SEALED_ONE, "7500", true)];
    assert_eq!(apply_pins(&mut f.store, OWN, &rows), Ok(1));
    assert!(listed(&f, SEALED_ONE, "7001") && listed(&f, SEALED_ONE, "7500"));
    assert_eq!(apply_pins(&mut f.store, OWN, &[Record::PinsCleared { thread_key: SEALED_ONE }]), Ok(0));
    assert_eq!(apply_pins(&mut f.store, OWN, &[row(SEALED_ONE, "7500", false)]), Ok(1));
    assert!(listed(&f, SEALED_ONE, "7001") && !listed(&f, SEALED_ONE, "7500"));
    assert_eq!(apply_pins(&mut f.store, OWN, &[row(SEALED_ONE, "7001", false)]), Ok(1));

    // A row read while the request is out settles it and wins over the answer.
    server.done(true);
    let request = f.queue(SEALED_ONE, pin("7001", true)).unwrap();
    f.dispatch(0);
    let (id, ask) = f.shared.take_sealed_pin().unwrap();
    f.observe(&[Record::PinsCleared { thread_key: SEALED_ONE }, row(SECRET, "7001", true)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[row(SEALED_ONE, "7001", false)]);
    assert_eq!(f.state(request), "sent", "the row says it is not pinned");
    f.shared.ask_sealed_pin(id, &ask);
    assert_eq!(f.state(request), "done");
    assert!(!listed(&f, SEALED_ONE, "7001"));

    let request = f.queue(SEALED_ONE, pin("7001", true)).unwrap();
    f.dispatch(0);
    f.observe(&[row(SEALED_ONE, "7001", true)]);
    assert_eq!(f.state(request), "done");
}
