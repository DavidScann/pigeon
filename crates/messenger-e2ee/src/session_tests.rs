//! Whole-session tests: the real client against an in-process fake server
//! over the real wire format.

use crate::{
    client::{Client, ClientConfig, ClientError},
    connection::{CloseReason, ConnectionConfig},
    device::{DeviceState, IcdcRecord, MemoryStateStore},
    diagnostics::{ErrorKind, Phase},
    events::{ClientClose, ClientEvent},
    failure::{Action, ConnectFailure},
    fake_server::{FakeServer, FakeSocket},
    node::Node,
    payload::ClientPayload,
    prekeys::Activity,
};
use messenger_signal::KeyPair;
use rand::rngs::OsRng;
use std::time::Duration;

pub const ACCOUNT: u64 = 100_000_000_000_001;
pub const DEVICE_ID: u16 = 9;
pub const CAT: &str = "synthetic-cat-token";

pub fn registered_device() -> DeviceState {
    let mut device = DeviceState::generate(ACCOUNT, &mut OsRng);
    device.mark_registered(
        DEVICE_ID,
        IcdcRecord {
            seq: 1,
            timestamp: 1,
            devices: vec![*device.identity_public().raw()],
        },
    );
    device
}

pub struct Harness {
    pub client: Client<FakeSocket>,
    pub socket: FakeSocket,
    pub store: MemoryStateStore,
    pub events: Vec<ClientEvent>,
}

pub fn fast_config() -> ClientConfig {
    ClientConfig {
        poll_interval: Duration::from_millis(5),
        ..ClientConfig::default()
    }
}

pub fn harness_with(
    device: DeviceState,
    server: FakeServer,
    config: ClientConfig,
) -> Harness {
    harness_with_store(device, server, config, MemoryStateStore::new())
}

/// Like [`harness_with`] over an existing store: a reconnect after a restart.
pub fn harness_with_store(
    device: DeviceState,
    server: FakeServer,
    config: ClientConfig,
    store: MemoryStateStore,
) -> Harness {
    let root = server.root_public();
    let socket = FakeSocket::new(server);
    let client = Client::connect_with_root(
        device,
        Box::new(store.clone()),
        CAT,
        socket.clone(),
        config,
        root,
    )
    .unwrap();
    Harness {
        client,
        socket,
        store,
        events: Vec::new(),
    }
}

pub fn harness() -> Harness {
    harness_with(registered_device(), FakeServer::new(), fast_config())
}

impl Harness {
    pub fn pump(&mut self) -> Vec<ClientEvent> {
        let events = self.client.pump(Duration::from_millis(5));
        self.events.extend(events.iter().cloned());
        events
    }

    /// Pumps until `done` holds or `max` iterations pass.
    pub fn pump_until(&mut self, max: usize, done: impl Fn(&Harness) -> bool) {
        for _ in 0..max {
            if done(self) {
                return;
            }
            self.pump();
        }
        assert!(done(self), "condition not reached; events: {:?}", self.events);
    }

    pub fn go_online(&mut self) {
        self.pump_until(200, |h| h.client.is_online());
    }

    pub fn server(&self) -> std::cell::RefMut<'_, FakeServer> {
        self.socket.server.borrow_mut()
    }

    pub fn closed(&self) -> Option<&ClientEvent> {
        self.events
            .iter()
            .find(|e| matches!(e, ClientEvent::Closed { .. }))
    }
}

fn phases(events: &[ClientEvent]) -> Vec<Phase> {
    events
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Phase(p) => Some(*p),
            _ => None,
        })
        .collect()
}

#[test]
fn handshake_success_prekey_upload_and_presence_then_ready() {
    let mut h = harness();
    h.go_online();
    assert_eq!(
        phases(&h.events),
        [
            Phase::Handshaking,
            Phase::Authenticating,
            Phase::SettingUp,
            Phase::Online
        ]
    );
    assert!(h.events.contains(&ClientEvent::PrekeysUploaded { count: 812 }));
    assert_eq!(h.events.last(), Some(&ClientEvent::Ready));

    let server = h.server();
    // The Noise payload carried exactly the registered identity and the CAT.
    assert_eq!(
        server.client_payload,
        ClientPayload::new(ACCOUNT, u32::from(DEVICE_ID), CAT.as_bytes().to_vec(), {
            crate::client::ClientConfig::default().user_agent
        })
        .encode()
    );
    // Setup order: count, upload, presence.
    let order: Vec<String> = server
        .received
        .iter()
        .map(|n| n.attr_string("xmlns").unwrap())
        .collect();
    assert_eq!(order, ["encrypt", "encrypt", "passive"]);
    assert_eq!(server.uploads.len(), 1);
    assert_eq!(server.uploads[0].one_time.len(), 812);
    assert_eq!(server.uploads[0].identity, *h.client.device().identity_public().raw());
    assert_eq!(server.uploads[0].signed_id, 1);
    assert_eq!(server.uploads[0].registration_id, h.client.device().registration_id());
    // The published signed prekey verifies under the published identity.
    let identity = messenger_signal::PublicKey::from_raw(server.uploads[0].identity);
    identity
        .verify(
            &messenger_signal::PublicKey::from_raw(server.uploads[0].signed_public).serialize(),
            &server.uploads[0].signed_signature,
        )
        .unwrap();
    assert!(server.received[2].child("passive").is_some(), "passive by default");
    drop(server);

    // The upload cursor was persisted.
    let stored = h.store.load_state().unwrap().unwrap();
    assert_eq!(stored.uploaded_up_to(), 812);
    assert_eq!(h.client.diagnostics().prekeys_uploaded, 812);
    assert_eq!(h.client.diagnostics().phase(), Phase::Online);
}

#[test]
fn nothing_is_uploaded_when_the_server_has_enough_prekeys() {
    let mut server = FakeServer::new();
    server.prekey_count = 5;
    let mut h = harness_with(registered_device(), server, fast_config());
    h.go_online();
    assert!(h.server().uploads.is_empty());
    assert_eq!(h.client.device().uploaded_up_to(), 0);
    assert!(!h.events.iter().any(|e| matches!(e, ClientEvent::PrekeysUploaded { .. })));
}

#[test]
fn a_later_low_count_tops_up_fifty_new_keys_and_stores_them_first() {
    let mut device = registered_device();
    device.mark_prekeys_uploaded(812);
    let mut server = FakeServer::new();
    server.prekey_count = 4;
    let mut h = harness_with(device, server, fast_config());
    h.go_online();
    let uploads = h.server().uploads.clone();
    assert_eq!(uploads.len(), 1);
    let ids: Vec<u32> = uploads[0].one_time.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids.len(), 50);
    assert_eq!((ids[0], ids[49]), (813, 862));
    let stored = h.store.load_state().unwrap().unwrap();
    assert_eq!(stored.uploaded_up_to(), 862);
    // Every uploaded public key has its private half in storage.
    for (id, public) in &uploads[0].one_time {
        let key = stored.one_time_prekey(*id).unwrap();
        assert_eq!(key.public().raw(), public);
    }
}

#[test]
fn active_mode_announces_active() {
    let mut server = FakeServer::new();
    server.prekey_count = 99;
    let config = ClientConfig {
        activity: Activity::Active,
        ..fast_config()
    };
    let mut h = harness_with(registered_device(), server, config);
    h.go_online();
    let server = h.server();
    let presence = server.received_iqs("passive");
    assert_eq!(presence.len(), 1);
    assert!(presence[0].child("active").is_some());
}

#[test]
fn a_failed_upload_is_reported_but_the_client_still_goes_online() {
    let mut server = FakeServer::new();
    server.upload_error = Some(406);
    let mut h = harness_with(registered_device(), server, fast_config());
    h.go_online();
    assert!(h.events.contains(&ClientEvent::PrekeyUploadFailed { code: Some(406) }));
    assert_eq!(h.client.device().uploaded_up_to(), 0, "nothing marked uploaded");
    let last = h.client.diagnostics().last_error.unwrap();
    assert_eq!((last.kind, last.detail), (ErrorKind::PrekeyUpload, Some(406)));
    assert!(h.events.contains(&ClientEvent::Ready));
}

#[test]
fn keepalives_go_out_and_a_silent_server_ends_the_connection() {
    let config = ClientConfig {
        connection: ConnectionConfig {
            keepalive_interval: Duration::from_millis(20),
            keepalive_timeout: Duration::from_millis(15),
            keepalive_max_fail: Duration::from_millis(60),
            ..ConnectionConfig::default()
        },
        ..fast_config()
    };
    let mut server = FakeServer::new();
    server.prekey_count = 99;
    let mut h = harness_with(registered_device(), server, config);
    h.go_online();
    h.pump_until(400, |h| h.server().received_iqs("w:p").len() >= 2);
    // Answered pings produce no event at all.
    assert!(!h.events.iter().any(|e| matches!(e, ClientEvent::KeepAliveTimeout { .. })));
    h.server().answer_keepalive = false;
    h.pump_until(600, |h| h.closed().is_some());
    assert!(h.events.iter().any(|e| matches!(e, ClientEvent::KeepAliveTimeout { .. })));
    match h.closed().unwrap() {
        ClientEvent::Closed { reason, action, code } => {
            assert_eq!(
                *reason,
                ClientClose::Connection(CloseReason::KeepAliveFailed)
            );
            assert_eq!(*action, Action::Reconnect);
            assert_eq!(code.kind, ErrorKind::KeepAlive);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(h.client.phase(), Phase::Closed);
}

#[test]
fn a_chain_under_the_wrong_root_is_rejected_and_nothing_is_sent() {
    // Client trusts a different root than the one that signed the chain.
    let server = FakeServer::new();
    let socket = FakeSocket::new(server);
    let store = MemoryStateStore::new();
    let other_root = *KeyPair::generate(&mut OsRng).public().raw();
    let mut client = Client::connect_with_root(
        registered_device(),
        Box::new(store),
        CAT,
        socket.clone(),
        fast_config(),
        other_root,
    )
    .unwrap();
    let mut events = Vec::new();
    for _ in 0..50 {
        events.extend(client.pump(Duration::from_millis(5)));
        if client.phase() == Phase::Closed {
            break;
        }
    }
    let closed = events
        .iter()
        .find_map(|e| match e {
            ClientEvent::Closed { code, action, .. } => Some((*code, *action)),
            _ => None,
        })
        .expect("closed");
    assert_eq!(closed.0.kind, ErrorKind::Certificate);
    assert_eq!(closed.1, Action::Stop);
    assert!(socket.server.borrow().client_payload.is_empty(), "no payload leaked");
}

#[test]
fn the_production_client_pins_the_real_root_and_refuses_a_test_chain() {
    let socket = FakeSocket::new(FakeServer::new());
    let mut client = Client::connect(
        registered_device(),
        Box::new(MemoryStateStore::new()),
        CAT,
        socket.clone(),
        fast_config(),
    )
    .unwrap();
    for _ in 0..50 {
        client.pump(Duration::from_millis(5));
        if client.phase() == Phase::Closed {
            break;
        }
    }
    assert_eq!(client.phase(), Phase::Closed);
    assert_eq!(client.diagnostics().last_error.unwrap().kind, ErrorKind::Certificate);
    assert!(socket.server.borrow().client_payload.is_empty());
}

#[test]
fn a_connect_failure_names_what_to_do_next() {
    let mut server = FakeServer::new();
    server.auth_reply = Some(Node::new("failure").with_attr("reason", "413"));
    let mut h = harness_with(registered_device(), server, fast_config());
    h.pump_until(200, |h| h.closed().is_some());
    match h.closed().unwrap() {
        ClientEvent::Closed { reason, action, code } => {
            assert_eq!(
                *reason,
                ClientClose::Connection(CloseReason::ConnectFailure(ConnectFailure::CatExpired))
            );
            assert_eq!(*action, Action::RefreshCatThenReconnect);
            assert_eq!((code.kind, code.detail), (ErrorKind::ConnectFailure, Some(413)));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_server_that_hangs_up_asks_for_a_reconnect() {
    let mut h = harness();
    h.go_online();
    h.server().close(Some(1006));
    h.pump_until(50, |h| h.closed().is_some());
    match h.closed().unwrap() {
        ClientEvent::Closed { action, code, .. } => {
            assert_eq!(*action, Action::Reconnect);
            assert_eq!((code.kind, code.detail), (ErrorKind::Transport, Some(1006)));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unanswered_setup_query_times_out() {
    let mut server = FakeServer::new();
    server.answer_count = false;
    let config = ClientConfig {
        setup_timeout: Duration::from_millis(40),
        ..fast_config()
    };
    let mut h = harness_with(registered_device(), server, config);
    h.pump_until(400, |h| h.closed().is_some());
    match h.closed().unwrap() {
        ClientEvent::Closed { reason, action, .. } => {
            assert_eq!(*reason, ClientClose::SetupTimeout);
            assert_eq!(*action, Action::Reconnect);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_device_that_is_not_registered_cannot_connect() {
    let fresh = DeviceState::generate(ACCOUNT, &mut OsRng);
    let result = Client::connect(
        fresh,
        Box::new(MemoryStateStore::new()),
        CAT,
        FakeSocket::new(FakeServer::new()),
        fast_config(),
    );
    assert!(matches!(result, Err(ClientError::NotRegistered)));
    // An attempted-but-unanswered registration is not usable either.
    let mut attempted = DeviceState::generate(ACCOUNT, &mut OsRng);
    attempted.mark_attempted(5);
    assert!(matches!(
        Client::connect(
            attempted,
            Box::new(MemoryStateStore::new()),
            CAT,
            FakeSocket::new(FakeServer::new()),
            fast_config(),
        ),
        Err(ClientError::NotRegistered)
    ));
}

#[test]
fn a_storage_failure_during_setup_closes_before_anything_is_uploaded() {
    let mut server = FakeServer::new();
    server.prekey_count = 0;
    let mut h = harness_with(registered_device(), server, fast_config());
    h.store.fail_saves(true);
    h.pump_until(200, |h| h.closed().is_some());
    assert!(h.events.contains(&ClientEvent::StorageFailed));
    assert!(h.server().uploads.is_empty(), "no keys were published");
    match h.closed().unwrap() {
        ClientEvent::Closed { reason, .. } => assert_eq!(*reason, ClientClose::Storage),
        other => panic!("{other:?}"),
    }
}

#[test]
fn diagnostics_and_debug_carry_no_secrets() {
    let mut h = harness();
    h.go_online();
    let shown = format!("{:?} {:?}", h.client, h.client.diagnostics());
    assert!(!shown.contains(CAT));
    assert!(!shown.contains(&ACCOUNT.to_string()));
}

// --- receiving ------------------------------------------------------------

pub(crate) mod receiving {
    use super::*;
    use crate::{
        diagnostics::ErrorKind,
        events::{DecryptFailureKind, IncomingMessage, OfflineStage},
        fake_server::UploadedKeys,
        jid::Jid,
        node::Node,
    };
    use messenger_protocol::e2ee_message::{
        Content, encode_text_message,
        wire::Writer,
    };
    use messenger_signal::{
        PublicKey, group::GroupSession, session,
        store::{InMemoryStore, ProtocolAddress},
        wire::CiphertextMessage,
        x3dh::PreKeyBundle,
    };

    pub const CONTACT: &str = "200000000000002";
    pub const GROUP: &str = "123456789";

    /// A simulated contact device with its own Signal stores.
    pub struct Contact {
        pub user: String,
        pub device: u16,
        pub stores: InMemoryStore,
    }

    pub fn contact(user: &str, device: u16) -> Contact {
        Contact {
            user: user.to_owned(),
            device,
            stores: InMemoryStore::new(KeyPair::generate(&mut OsRng), 4242),
        }
    }

    pub fn us() -> ProtocolAddress {
        ProtocolAddress::new(ACCOUNT.to_string(), u32::from(DEVICE_ID))
    }

    impl Contact {
        pub fn address(&self) -> ProtocolAddress {
            ProtocolAddress::new(self.user.clone(), u32::from(self.device))
        }

        pub fn jid(&self) -> Jid {
            Jid::messenger(self.user.clone(), self.device)
        }

        /// X3DH against the keys we uploaded, using one-time key `pick`.
        pub fn start_session(&mut self, upload: &UploadedKeys, pick: usize) {
            let (id, key) = upload.one_time[pick];
            let bundle = PreKeyBundle {
                registration_id: upload.registration_id,
                device_id: u32::from(DEVICE_ID),
                pre_key: Some((id, PublicKey::from_raw(key))),
                signed_pre_key_id: upload.signed_id,
                signed_pre_key: PublicKey::from_raw(upload.signed_public),
                signed_pre_key_signature: upload.signed_signature.clone(),
                identity_key: PublicKey::from_raw(upload.identity),
            };
            session::process_pre_key_bundle(
                &us(),
                &bundle,
                &mut self.stores.sessions,
                &mut self.stores.identities,
                &mut OsRng,
            )
            .unwrap();
        }

        pub fn seal(&mut self, plaintext: &[u8]) -> CiphertextMessage {
            session::encrypt(&us(), plaintext, &mut self.stores.sessions, &self.stores.identities)
                .unwrap()
        }

        pub fn group(&self, group: &str) -> GroupSession {
            GroupSession::new(format!("{group}@g.us"), self.address())
        }
    }

    pub fn text_plaintext(text: &str) -> Vec<u8> {
        encode_text_message(text, None, &mut OsRng).unwrap().transport
    }

    /// A transport with a sender-key distribution, and optionally an
    /// application payload.
    pub fn transport_with_skdm(app: Option<&[u8]>, group: &str, skdm: &[u8]) -> Vec<u8> {
        let mut skdm_msg = Writer::new();
        skdm_msg.string(1, &format!("{group}@g.us")).bytes(2, skdm);
        let mut ancillary = Writer::new();
        ancillary.message(2, &skdm_msg);
        let mut protocol = Writer::new();
        protocol.message(2, &ancillary);
        let mut transport = Writer::new();
        if let Some(app) = app {
            let mut sub = Writer::new();
            sub.bytes(1, app).int32(2, 2);
            let mut payload = Writer::new();
            payload.message(1, &sub);
            transport.message(1, &payload);
        }
        transport.message(2, &protocol);
        transport.finish()
    }

    pub fn application_of(text: &str) -> Vec<u8> {
        let key = [7u8; 32];
        messenger_protocol::e2ee_message::encode_text_application(text, &key, None).unwrap()
    }

    pub fn enc(kind: &str, bytes: Vec<u8>) -> Node {
        Node::new("enc")
            .with_attr("v", "3")
            .with_attr("type", kind)
            .with_bytes(bytes)
    }

    pub fn enc_of(message: &CiphertextMessage) -> Node {
        enc(message.enc_type(), message.serialize())
    }

    pub fn stanza(id: &str, from: Jid, encs: Vec<Node>) -> Node {
        Node::new("message")
            .with_attr("id", id)
            .with_attr("from", from)
            .with_attr("t", "1700000001")
            .with_children(encs)
    }

    pub fn messages(h: &Harness) -> Vec<&IncomingMessage> {
        h.events
            .iter()
            .filter_map(|e| match e {
                ClientEvent::Message(m) => Some(&**m),
                _ => None,
            })
            .collect()
    }

    pub fn failures(h: &Harness) -> Vec<DecryptFailureKind> {
        h.events
            .iter()
            .filter_map(|e| match e {
                ClientEvent::DecryptFailed(f) => Some(f.kind),
                _ => None,
            })
            .collect()
    }

    /// Online harness with one upload recorded; returns it and the upload.
    pub fn online() -> (Harness, UploadedKeys) {
        let mut h = harness();
        h.go_online();
        let upload = h.server().uploads[0].clone();
        (h, upload)
    }

    pub fn answers(h: &Harness) -> usize {
        let server = h.server();
        server.received_tagged("receipt").len() + server.received_tagged("ack").len()
    }

    pub fn deliver(h: &mut Harness, node: Node) {
        let before = answers(h);
        h.server().push_node(&node);
        h.pump_until(200, |h| answers(h) > before || h.closed().is_some());
    }

    #[test]
    fn a_pkmsg_from_a_contact_decodes_to_text_and_is_receipted_after_the_state_is_stored() {
        let (mut h, upload) = online();
        h.server().store_probe = Some(h.store.clone());
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let cipher = bob.seal(&text_plaintext("hello there"));
        assert_eq!(cipher.enc_type(), "pkmsg");
        deliver(&mut h, stanza("M1", bob.jid(), vec![enc_of(&cipher)]));

        let got = messages(&h);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].content.plain_text(), Some("hello there"));
        assert_eq!(got[0].chat, Jid::new(CONTACT, "msgr"));
        assert_eq!(got[0].thread_key.as_deref(), Some(CONTACT));
        assert_eq!(got[0].sender, bob.jid());
        assert_eq!(got[0].message_id, "M1");
        assert_eq!(got[0].timestamp, Some(1_700_000_001));
        assert!(!got[0].from_me && !got[0].is_group);

        // A delivery receipt went to the sender; passive => type=inactive.
        let server = h.server();
        let receipts = server.received_tagged("receipt");
        assert_eq!(receipts.len(), 1);
        assert_eq!(receipts[0].attr_string("id").as_deref(), Some("M1"));
        assert_eq!(receipts[0].attr_string("to"), Some(bob.jid().to_string()));
        assert_eq!(receipts[0].attr_string("type").as_deref(), Some("inactive"));
        // The session was already on disk when the receipt arrived.
        assert_eq!(server.sessions_at_answer, [1]);
        drop(server);

        // State: session stored, the one-time prekey consumed, id remembered.
        let stored = h.store.load_state().unwrap().unwrap();
        assert_eq!(stored.session_count(), 1);
        assert!(stored.one_time_prekey(upload.one_time[0].0).is_none());
        assert!(stored.has_seen("M1"));
        assert_eq!(h.client.diagnostics().messages_delivered, 1);
        assert_eq!(h.client.diagnostics().receipts_sent, 1);
    }

    #[test]
    fn active_mode_sends_a_plain_delivery_receipt() {
        let mut server = FakeServer::new();
        server.prekey_count = 0;
        let config = ClientConfig {
            activity: Activity::Active,
            ..fast_config()
        };
        let mut h = harness_with(registered_device(), server, config);
        h.go_online();
        let upload = h.server().uploads[0].clone();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 1);
        let cipher = bob.seal(&text_plaintext("x"));
        deliver(&mut h, stanza("A1", bob.jid(), vec![enc_of(&cipher)]));
        let server = h.server();
        let receipt = server.received_tagged("receipt")[0];
        assert_eq!(receipt.attr("type"), None);
    }

    #[test]
    fn a_second_message_on_the_session_and_a_redelivery_are_handled() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let first = bob.seal(&text_plaintext("one"));
        let second = bob.seal(&text_plaintext("two"));
        deliver(&mut h, stanza("M1", bob.jid(), vec![enc_of(&first)]));
        deliver(&mut h, stanza("M2", bob.jid(), vec![enc_of(&second)]));
        // Redelivery of M1 (the server never saw our receipt): no event, a
        // receipt again.
        deliver(&mut h, stanza("M1", bob.jid(), vec![enc_of(&first)]));
        let texts: Vec<_> = messages(&h)
            .iter()
            .map(|m| m.content.plain_text().unwrap().to_owned())
            .collect();
        assert_eq!(texts, ["one", "two"]);
        assert!(failures(&h).is_empty());
        assert_eq!(h.client.diagnostics().duplicates, 1);
        assert_eq!(h.server().received_tagged("receipt").len(), 3);
    }

    #[test]
    fn a_message_is_told_again_until_the_owner_says_it_is_saved() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let first = bob.seal(&text_plaintext("one"));
        let second = bob.seal(&text_plaintext("two"));
        deliver(&mut h, stanza("M1", bob.jid(), vec![enc_of(&first)]));
        let told = |device: &DeviceState| -> Vec<String> {
            let kept = DeviceState::from_bytes(&device.to_bytes()).unwrap();
            crate::receive::unsaved_events(&kept).iter().map(|event| match event {
                ClientEvent::Message(m) => format!("{} {}", m.message_id, m.content.plain_text().unwrap()),
                other => panic!("{other:?}"),
            }).collect()
        };
        assert_eq!(told(h.client.device()), ["M1 one"]);
        let original = messages(&h)[0].clone();
        assert_eq!(crate::receive::unsaved_events(h.client.device()), [ClientEvent::Message(Box::new(original))]);
        h.client.saved();
        deliver(&mut h, stanza("M2", bob.jid(), vec![enc_of(&second)]));
        assert_eq!(told(h.client.device()), ["M2 two"]);
        h.client.saved();
        assert!(told(h.client.device()).is_empty());
    }

    #[test]
    fn a_replayed_ciphertext_under_a_new_id_is_a_typed_failure_and_not_asked_for_again() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let cipher = bob.seal(&text_plaintext("once"));
        deliver(&mut h, stanza("M1", bob.jid(), vec![enc_of(&cipher)]));
        deliver(&mut h, stanza("M2", bob.jid(), vec![enc_of(&cipher)]));
        assert_eq!(messages(&h).len(), 1);
        assert_eq!(failures(&h), [DecryptFailureKind::Duplicate]);
        let server = h.server();
        assert!(server.received_tagged("ack").is_empty());
        let receipts = server.received_tagged("receipt");
        assert_eq!(receipts.len(), 2);
        assert_eq!(receipts[1].attr_string("id").as_deref(), Some("M2"));
        assert_eq!(receipts[1].attr_string("type").as_deref(), Some("inactive"));
    }

    #[test]
    fn a_corrupted_prekey_message_fails_without_consuming_the_prekey() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let cipher = bob.seal(&text_plaintext("secret words"));
        let mut damaged = cipher.serialize();
        let last = damaged.len() - 9; // inside the inner ciphertext/MAC area
        damaged[last] ^= 0x55;
        deliver(&mut h, stanza("BAD", bob.jid(), vec![enc("pkmsg", damaged)]));
        assert_eq!(messages(&h).len(), 0);
        assert_eq!(failures(&h).len(), 1);
        assert!(matches!(
            failures(&h)[0],
            DecryptFailureKind::BadAuthentication | DecryptFailureKind::MalformedCiphertext
        ));
        assert_eq!(h.client.device().session_count(), 0);
        assert!(h.client.device().one_time_prekey(upload.one_time[0].0).is_some());
        // The genuine message still works afterwards.
        deliver(&mut h, stanza("GOOD", bob.jid(), vec![enc_of(&cipher)]));
        assert_eq!(messages(&h)[0].content.plain_text(), Some("secret words"));
    }

    #[test]
    fn malformed_and_unreadable_stanzas_are_typed_failures_never_panics() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        let cipher_less = |id: &str| stanza(id, bob.jid(), vec![]);
        // No id: reported, nothing to answer.
        let before = h.server().received.len();
        h.server().push_node(
            &Node::new("message")
                .with_attr("from", bob.jid())
                .with_children(vec![enc("msg", vec![1])]),
        );
        h.pump_until(100, |h| failures(h).len() == 1);
        assert_eq!(failures(&h), [DecryptFailureKind::MalformedStanza]);
        assert_eq!(h.server().received.len(), before, "no reply without an id");

        // No <enc> at all.
        deliver(&mut h, cipher_less("E1"));
        // <unavailable> and no <enc>.
        let unavailable = Node::new("message")
            .with_attr("id", "E2")
            .with_attr("from", bob.jid())
            .with_children(vec![Node::new("unavailable")]);
        deliver(&mut h, unavailable);
        // Unknown enc type, wrong version, garbage ciphertext, no session.
        deliver(&mut h, stanza("E3", bob.jid(), vec![enc("zzz", vec![1, 2, 3])]));
        let mut v2 = enc("msg", vec![1, 2, 3]);
        v2.attrs.retain(|(k, _)| k != "v");
        v2 = v2.with_attr("v", "2");
        deliver(&mut h, stanza("E4", bob.jid(), vec![v2]));
        deliver(&mut h, stanza("E5", bob.jid(), vec![enc("pkmsg", vec![0x33, 1, 2])]));
        bob.start_session(&upload, 0);
        // A well-formed `msg`-type body from a sender we have no session with
        // (we never processed Bob's prekey message).
        let stray = bob.seal(&text_plaintext("x"));
        let CiphertextMessage::PreKey(pk) = &stray else { panic!() };
        deliver(
            &mut h,
            stanza("E6", bob.jid(), vec![enc("msg", pk.message.serialized().to_vec())]),
        );
        // An enc node with no body.
        deliver(
            &mut h,
            stanza("E7", bob.jid(), vec![Node::new("enc").with_attr("v", "3").with_attr("type", "msg")]),
        );
        assert_eq!(
            failures(&h),
            [
                DecryptFailureKind::MalformedStanza,
                DecryptFailureKind::MalformedStanza,
                DecryptFailureKind::Unavailable,
                DecryptFailureKind::UnsupportedEnc,
                DecryptFailureKind::UnsupportedEnc,
                DecryptFailureKind::MalformedCiphertext,
                DecryptFailureKind::NoSession,
                DecryptFailureKind::MalformedCiphertext,
            ]
        );
        assert_eq!(h.server().received_tagged("ack").len(), 7);
        // Only what a new copy could repair is asked for: E5, E6 and E7.
        let field = |node: &Node, key: &str| node.attr_string(key);
        let retried: Vec<_> = h.server().received_tagged("receipt").iter()
            .map(|r| (field(r, "id").unwrap(), field(r, "type").unwrap())).collect();
        assert_eq!(retried, ["E5", "E6", "E7"].map(|id| (id.to_owned(), "retry".to_owned())));
        let errors: Vec<_> = h.server().received_tagged("ack").iter().map(|a| field(a, "error")).collect();
        let nack = Some("487".to_owned());
        assert_eq!(errors, [nack.clone(), None, nack.clone(), nack, None, None, None]);
        assert!(h.client.is_online(), "bad input never closes the connection");
        assert_eq!(h.client.diagnostics().decrypt_failures, 8);
        let last = h.client.diagnostics().last_error.unwrap();
        assert_eq!(last.kind, ErrorKind::Decrypt);
    }

    #[test]
    fn a_message_from_our_own_other_device_maps_to_the_recipients_chat() {
        let (mut h, upload) = online();
        let mut phone = contact(&ACCOUNT.to_string(), 2);
        phone.start_session(&upload, 0);
        let plain = encode_text_message("note to chat", Some(&format!("{CONTACT}@msgr")), &mut OsRng)
            .unwrap()
            .transport;
        let cipher = phone.seal(&plain);
        let node = stanza("S1", phone.jid(), vec![enc_of(&cipher)])
            .with_attr("recipient", Jid::new(CONTACT, "msgr"));
        deliver(&mut h, node);
        let got = messages(&h);
        assert!(got[0].from_me);
        assert_eq!(got[0].chat, Jid::new(CONTACT, "msgr"));
        assert_eq!(got[0].thread_key.as_deref(), Some(CONTACT));
        let server = h.server();
        assert_eq!(
            server.received_tagged("receipt")[0].attr_string("type").as_deref(),
            Some("sender")
        );
    }

    #[test]
    fn a_copy_from_our_other_device_destined_to_our_own_user_is_the_chat_with_ourselves() {
        let own = ACCOUNT.to_string();
        for recipient in [None, Some(Jid::new(&own, "msgr"))] {
            let (mut h, upload) = online();
            let mut phone = contact(&own, 2);
            phone.start_session(&upload, 0);
            let plain = encode_text_message("note to self", Some(&format!("{own}@msgr")), &mut OsRng).unwrap().transport;
            let mut node = stanza("S2", phone.jid(), vec![enc_of(&phone.seal(&plain))]);
            if let Some(recipient) = recipient { node = node.with_attr("recipient", recipient); }
            deliver(&mut h, node);
            let got = messages(&h);
            assert_eq!(got.len(), 1);
            assert!(got[0].from_me && !got[0].is_group);
            assert_eq!(got[0].chat, Jid::new(&own, "msgr"));
            assert_eq!(got[0].thread_key.as_deref(), Some(own.as_str()));
            assert_eq!(got[0].content.plain_text(), Some("note to self"));
            assert!(failures(&h).is_empty());
        }
    }

    #[test]
    fn a_copy_destined_to_a_contact_stays_in_that_contacts_chat_even_with_a_stray_destination() {
        let (mut h, upload) = online();
        let mut phone = contact(&ACCOUNT.to_string(), 2);
        phone.start_session(&upload, 0);
        let plain = encode_text_message("hi", Some(&format!("{CONTACT}@msgr")), &mut OsRng).unwrap().transport;
        let node = stanza("S3", phone.jid(), vec![enc_of(&phone.seal(&plain))]).with_attr("recipient", Jid::new(CONTACT, "msgr"));
        deliver(&mut h, node);
        assert_eq!(messages(&h)[0].thread_key.as_deref(), Some(CONTACT));
    }

    #[test]
    fn group_messages_decrypt_after_a_sender_key_distribution() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let group = bob.group(GROUP);
        let skdm = group
            .create_distribution_message(&mut bob.stores.sender_keys, &mut OsRng)
            .unwrap()
            .serialize();

        // 1. The distribution arrives alone inside a pairwise message.
        let carrier = bob.seal(&transport_with_skdm(None, GROUP, &skdm));
        deliver(&mut h, stanza("D1", bob.jid(), vec![enc_of(&carrier)]));
        assert!(messages(&h).is_empty() && failures(&h).is_empty());
        assert_eq!(h.client.device().sender_key_count(), 1);
        assert_eq!(h.server().received_tagged("receipt").len(), 1);

        // 2. Group messages from that sender now decrypt.
        let group_stanza = |id: &str, text: &str, bob: &mut Contact| {
            let sealed = group
                .encrypt(&mut bob.stores.sender_keys, &text_plaintext(text), &mut OsRng)
                .unwrap();
            Node::new("message")
                .with_attr("id", id)
                .with_attr("from", Jid::new(GROUP, "g.us"))
                .with_attr("participant", bob.jid())
                .with_attr("t", "1700000009")
                .with_children(vec![enc("skmsg", sealed.serialized().to_vec())])
        };
        let node = group_stanza("G1", "hello group", &mut bob);
        deliver(&mut h, node);
        let got = messages(&h);
        assert_eq!(got.len(), 1);
        assert!(got[0].is_group && !got[0].from_me);
        assert_eq!(got[0].chat, Jid::new(GROUP, "g.us"));
        assert_eq!(got[0].thread_key.as_deref(), Some(GROUP));
        assert_eq!(got[0].sender, bob.jid());
        assert_eq!(got[0].content.plain_text(), Some("hello group"));

        // 3. State survives a restart.
        let reloaded = h.store.load_state().unwrap().unwrap();
        assert_eq!(reloaded.sender_key_count(), 1);
    }

    #[test]
    fn a_stanza_with_both_the_distribution_and_the_group_message_reads_both() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let group = bob.group(GROUP);
        let skdm = group
            .create_distribution_message(&mut bob.stores.sender_keys, &mut OsRng)
            .unwrap()
            .serialize();
        let carrier = bob.seal(&transport_with_skdm(Some(&application_of("with key")), GROUP, &skdm));
        let sealed = group
            .encrypt(&mut bob.stores.sender_keys, &text_plaintext("group text"), &mut OsRng)
            .unwrap();
        // skmsg listed first on purpose.
        let node = Node::new("message")
            .with_attr("id", "B1")
            .with_attr("from", Jid::new(GROUP, "g.us"))
            .with_attr("participant", bob.jid())
            .with_children(vec![enc("skmsg", sealed.serialized().to_vec()), enc_of(&carrier)]);
        deliver(&mut h, node);
        let mut texts: Vec<_> = messages(&h)
            .iter()
            .map(|m| m.content.plain_text().unwrap().to_owned())
            .collect();
        texts.sort();
        assert_eq!(texts, ["group text", "with key"]);
        assert!(failures(&h).is_empty());
        assert_eq!(h.server().received_tagged("receipt").len(), 1, "one receipt per stanza");
    }

    #[test]
    fn a_group_message_without_a_known_chain_is_a_typed_failure() {
        let (mut h, _upload) = online();
        let bob = contact(CONTACT, 3);
        let group = bob.group(GROUP);
        let mut other_store = InMemoryStore::new(KeyPair::generate(&mut OsRng), 1);
        group
            .create_distribution_message(&mut other_store.sender_keys, &mut OsRng)
            .unwrap();
        let sealed = group
            .encrypt(&mut other_store.sender_keys, &text_plaintext("lost"), &mut OsRng)
            .unwrap();
        let node = Node::new("message")
            .with_attr("id", "G9")
            .with_attr("from", Jid::new(GROUP, "g.us"))
            .with_attr("participant", bob.jid())
            .with_children(vec![enc("skmsg", sealed.serialized().to_vec())]);
        deliver(&mut h, node);
        assert_eq!(failures(&h), [DecryptFailureKind::NoSenderKey]);
        assert_eq!(h.server().received_tagged("ack").len(), 1);
        // A group stanza without a participant is malformed.
        let node = Node::new("message")
            .with_attr("id", "G10")
            .with_attr("from", Jid::new(GROUP, "g.us"))
            .with_children(vec![enc("skmsg", vec![1])]);
        h.server().push_node(&node);
        h.pump_until(100, |h| failures(h).len() == 2);
        assert_eq!(failures(&h)[1], DecryptFailureKind::MalformedStanza);
    }

    #[test]
    fn receipts_notifications_and_calls_are_acknowledged() {
        let (mut h, _) = online();
        let peer = Jid::messenger(CONTACT, 3);
        let stanzas = [
            Node::new("receipt").with_attr("id", "R1").with_attr("from", peer.clone()).with_attr("type", "read"),
            Node::new("notification").with_attr("id", "N1").with_attr("from", Jid::server_only("msgr"))
                .with_attr("type", "encrypt"),
            Node::new("call").with_attr("id", "C1").with_attr("from", peer.clone()),
            // No id: nothing to name in an ack, so nothing is sent.
            Node::new("notification").with_attr("from", Jid::server_only("msgr")),
        ];
        for stanza in &stanzas { h.server().push_node(stanza); }
        h.pump_until(100, |h| h.server().received_tagged("ack").len() == 3);
        let server = h.server();
        let acks = server.received_tagged("ack");
        assert_eq!(acks.len(), 3);
        let field = |ack: &Node, key: &str| ack.attr_string(key);
        assert_eq!(field(acks[0], "id").as_deref(), Some("R1"));
        assert_eq!(field(acks[0], "class").as_deref(), Some("receipt"));
        assert_eq!(field(acks[0], "to"), Some(peer.to_string()));
        assert_eq!(field(acks[0], "type").as_deref(), Some("read"));
        assert_eq!(field(acks[1], "class").as_deref(), Some("notification"));
        assert_eq!(field(acks[1], "type").as_deref(), Some("encrypt"));
        assert_eq!(field(acks[2], "class").as_deref(), Some("call"));
        assert_eq!(field(acks[2], "type"), None);
        // Acknowledging is not a receipt: nothing was read or delivered.
        assert_eq!(server.received_tagged("receipt").len(), 0);
    }

    #[test]
    fn undecodable_plaintext_is_a_typed_failure() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        // Valid Signal message, plaintext that is not a message transport.
        let cipher = bob.seal(&[0xff, 0xff, 0xff]);
        deliver(&mut h, stanza("U1", bob.jid(), vec![enc_of(&cipher)]));
        assert_eq!(failures(&h), [DecryptFailureKind::UndecodablePlaintext]);
        assert_eq!(h.server().received_tagged("ack").len(), 1);
        // The ratchet moved, so that state is stored even though we nacked.
        assert_eq!(h.store.load_state().unwrap().unwrap().session_count(), 1);
    }

    #[test]
    fn non_text_content_is_passed_through_typed() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        // A transport whose application payload is an armadillo sub-protocol.
        let mut inner = Writer::new();
        inner.bytes(1, b"xma").int32(2, 1);
        let mut sp = Writer::new();
        sp.message(7, &inner);
        let mut p = Writer::new();
        p.message(4, &sp);
        let mut app = Writer::new();
        app.message(1, &p);
        let mut sub = Writer::new();
        sub.bytes(1, app.as_slice()).int32(2, 2);
        let mut payload = Writer::new();
        payload.message(1, &sub);
        let mut top = Writer::new();
        top.message(1, &payload);
        let cipher = bob.seal(&top.finish());
        deliver(&mut h, stanza("X1", bob.jid(), vec![enc_of(&cipher)]));
        assert_eq!(messages(&h)[0].content, Content::Unsupported("armadillo"));
    }

    #[test]
    fn offline_backlog_markers_become_events() {
        let (mut h, _) = online();
        h.server().push_node(&Node::new("ib").with_children(vec![
            Node::new("offline_preview").with_attr("count", "12"),
        ]));
        h.server().push_node(&Node::new("ib").with_children(vec![
            Node::new("offline").with_attr("count", "12"),
        ]));
        h.pump_until(100, |h| {
            h.events.iter().any(|e| matches!(e, ClientEvent::Offline(OfflineStage::Complete { .. })))
        });
        assert!(h.events.contains(&ClientEvent::Offline(OfflineStage::Preview { count: Some(12) })));
        assert!(h.events.contains(&ClientEvent::Offline(OfflineStage::Complete { count: Some(12) })));
    }

    #[test]
    fn a_backlog_is_stored_a_few_times_and_answered_only_then() {
        let (mut h, upload) = online();
        h.server().store_probe = Some(h.store.clone());
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let before = h.store.save_count();
        for n in 0..200 {
            let cipher = bob.seal(&text_plaintext(&format!("text {n}")));
            h.server().push_node(&stanza(&format!("B{n}"), bob.jid(), vec![enc_of(&cipher)]));
        }
        h.pump_until(200, |h| h.server().received_tagged("receipt").len() == 200);
        assert_eq!(h.store.save_count() - before, 4, "64 at a time");
        let texts: Vec<_> = messages(&h).iter().map(|m| m.content.plain_text().unwrap().to_owned()).collect();
        assert_eq!(texts, (0..200).map(|n| format!("text {n}")).collect::<Vec<_>>());
        // The session was stored before the first answer left.
        assert_eq!(h.server().sessions_at_answer, [1; 200]);
        assert!(h.store.load_state().unwrap().unwrap().has_seen("B199"));
    }

    #[test]
    fn a_backlog_that_could_not_be_stored_is_neither_told_nor_answered() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        for n in 0..3 {
            let cipher = bob.seal(&text_plaintext("keep me"));
            h.server().push_node(&stanza(&format!("L{n}"), bob.jid(), vec![enc_of(&cipher)]));
        }
        h.store.fail_saves(true);
        h.pump_until(100, |h| h.closed().is_some());
        assert!(messages(&h).is_empty());
        assert_eq!(h.server().received_tagged("receipt").len(), 0);
    }

    #[test]
    fn a_message_that_was_answered_is_told_though_a_later_one_could_not_be_stored() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        for (id, text, fails) in [("K0", "stored", false), ("K1", "not stored", true)] {
            let cipher = bob.seal(&text_plaintext(text));
            h.server().push_node(&stanza(id, bob.jid(), vec![enc_of(&cipher)]));
            h.store.fail_saves(fails);
            // As while an answer is waited for: nothing is taken in between.
            for _ in 0..5 {
                h.client.step(Duration::from_millis(1));
            }
        }
        h.pump_until(100, |h| h.closed().is_some());
        let texts: Vec<_> = messages(&h).iter().map(|m| m.content.plain_text().unwrap().to_owned()).collect();
        assert_eq!(texts, ["stored"]);
        assert_eq!(h.server().received_tagged("receipt").len(), 1);
    }

    #[test]
    fn what_came_just_before_the_connection_ended_is_stored_and_told() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        for n in 0..3 {
            let cipher = bob.seal(&text_plaintext("last words"));
            h.server().push_node(&stanza(&format!("E{n}"), bob.jid(), vec![enc_of(&cipher)]));
        }
        h.server().closed = Some(None);
        h.pump_until(100, |h| h.closed().is_some());
        assert_eq!(messages(&h).len(), 3);
        assert!(h.store.load_state().unwrap().unwrap().has_seen("E2"));
    }

    #[test]
    fn a_storage_failure_while_receiving_sends_no_receipt_and_closes() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let cipher = bob.seal(&text_plaintext("keep me"));
        h.store.fail_saves(true);
        h.server().push_node(&stanza("F1", bob.jid(), vec![enc_of(&cipher)]));
        h.pump_until(100, |h| h.closed().is_some());
        assert!(h.events.contains(&ClientEvent::StorageFailed));
        assert_eq!(h.server().received_tagged("receipt").len(), 0);
        assert_eq!(h.client.phase(), Phase::Closed);
    }

    #[test]
    fn nothing_printed_for_events_diagnostics_or_failures_contains_content() {
        let (mut h, upload) = online();
        let mut bob = contact(CONTACT, 3);
        bob.start_session(&upload, 0);
        let cipher = bob.seal(&text_plaintext("the-secret-sentence"));
        deliver(&mut h, stanza("P1", bob.jid(), vec![enc_of(&cipher)]));
        deliver(&mut h, stanza("P2", bob.jid(), vec![enc_of(&cipher)]));
        let shown = format!("{:?} {:?} {:?}", h.events, h.client, h.client.diagnostics());
        assert!(!shown.contains("the-secret-sentence"), "{shown}");
        assert!(!shown.contains(CONTACT));
        assert!(!shown.contains("P1"));
        assert!(h.events.iter().any(|e| matches!(e, ClientEvent::DecryptFailed(_))));
    }
}

// --- sign-out ---------------------------------------------------------------

mod sign_out {
    use super::*;
    use crate::client::discard_device_state;

    #[test]
    fn removes_the_device_erases_the_state_and_closes() {
        let mut h = harness();
        h.go_online();
        assert!(!h.store.is_empty());
        let identity = *h.client.device().identity_public().raw();
        h.client.sign_out(Duration::from_secs(2)).unwrap();

        let request = h.server().received_iqs("fbid:devices")[0].clone();
        assert_eq!(request.attr_string("type").as_deref(), Some("set"));
        let remove = request.child("remove").unwrap();
        assert_eq!(remove.attr_string("id"), Some(DEVICE_ID.to_string()));
        assert_eq!(remove.child("identity").unwrap().content_bytes().unwrap(), identity);

        assert!(h.store.is_empty(), "stored state erased");
        assert_eq!(h.client.phase(), Phase::Closed);
        let events = h.client.pump(Duration::from_millis(1));
        assert!(events.iter().any(|e| matches!(
            e,
            ClientEvent::Closed { reason: ClientClose::SignedOut, action: Action::StopLoggedOut, .. }
        )));
        // The in-memory secrets were replaced.
        assert_ne!(*h.client.device().identity_public().raw(), identity);
        assert_eq!(h.client.device().wa_device_id(), None);
        // A closed client cannot sign out again.
        assert_eq!(
            h.client.sign_out(Duration::from_millis(10)),
            Err(ClientError::NotOnline)
        );
    }

    #[test]
    fn a_refusal_keeps_the_device_and_the_connection() {
        let mut h = harness();
        h.go_online();
        h.server().answer_remove = Some(false);
        assert_eq!(
            h.client.sign_out(Duration::from_secs(2)),
            Err(ClientError::SignOutRefused { code: Some(403) })
        );
        assert!(!h.store.is_empty());
        assert!(h.client.is_online());
        assert_eq!(h.client.device().wa_device_id(), Some(DEVICE_ID));
    }

    #[test]
    fn no_answer_is_a_timeout_that_erases_nothing() {
        let mut h = harness();
        h.go_online();
        h.server().answer_remove = None;
        assert_eq!(
            h.client.sign_out(Duration::from_millis(60)),
            Err(ClientError::SignOutTimedOut)
        );
        assert!(!h.store.is_empty());
        assert!(h.client.is_online());
    }

    #[test]
    fn it_needs_an_online_client() {
        let mut h = harness();
        assert_eq!(
            h.client.sign_out(Duration::from_millis(10)),
            Err(ClientError::NotOnline)
        );
        assert!(h.server().received_iqs("fbid:devices").is_empty());
    }

    #[test]
    fn an_erase_failure_is_reported_after_the_device_is_gone() {
        let mut h = harness();
        h.go_online();
        h.store.fail_clear(true);
        let result = h.client.sign_out(Duration::from_secs(2));
        assert!(matches!(result, Err(ClientError::Storage(_))));
        assert_eq!(h.client.phase(), Phase::Closed);
        assert_eq!(h.client.device().wa_device_id(), None);
    }

    #[test]
    fn a_connection_lost_while_waiting_is_reported() {
        let mut h = harness();
        h.go_online();
        h.server().answer_remove = None;
        h.server().close(Some(1006));
        let result = h.client.sign_out(Duration::from_secs(2));
        assert!(matches!(
            result,
            Err(ClientError::Closed) | Err(ClientError::Send(_))
        ));
        assert!(!h.store.is_empty());
    }

    #[test]
    fn discarding_state_for_an_evicted_device_erases_the_store() {
        let mut store = MemoryStateStore::new();
        crate::device::persist(&registered_device(), &mut store).unwrap();
        discard_device_state(&mut store).unwrap();
        assert!(store.is_empty());
    }
}
