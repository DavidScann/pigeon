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
    let store = MemoryStateStore::new();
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
        let key = messenger_signal::store::PreKeyStore::get_pre_key(&stored, *id)
            .unwrap()
            .unwrap();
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
