//! Offline tests: a scripted HTTP fake and a scripted websocket fake. Server
//! frames come from the gateway module's own encoder and carry synthetic
//! LightSpeed payloads with invented IDs and text.

use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};

use reqwest::header::HeaderMap;
use serde_json::{Value, json};

use super::*;
use crate::{
    gateway::{
        frame::{DataFrame, Frame, FramePayload, StreamId, decode_frames, encode_frames},
        request::RequestType,
        media::MediaGroup,
    },
    lightspeed::Record,
    web_session::{BootstrapError, CheckpointKind, WebHost, WebSessionCookies},
};

const ACCOUNT: &str = "100000000000001";
const OTHER_ACCOUNT: &str = "100000000000002";
const THREAD: i64 = 100_000_000_000_010;
const ENCRYPTED_THREAD: i64 = 100_000_000_000_020;
const SERVER_MESSAGE_ID: &str = "mid.$synthetic-confirmed";

fn cookies() -> WebSessionCookies {
    WebSessionCookies::from_cookie_header(&format!(
        "c_user={ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
    ))
    .unwrap()
}

// ---- synthetic bootstrap page -------------------------------------------

fn define(name: &str, config: Value) -> Value {
    json!([name, [], config, 1])
}

/// Meta's page prefetches the first sync block; its sync starts hold the
/// cursors that databases 1 and 95 resume from.
fn page_sync_starts() -> Vec<Value> {
    let start = |database: i64, current: &str, next: &str, channel: i64| {
        call(
            "executeFirstBlockForSyncTransaction",
            vec![
                int(database),
                int(42),
                json!(current),
                json!(next),
                int(0),
                json!(false),
                int(0),
                json!(false),
                int(channel),
            ],
        )
    };
    vec![
        start(1, "page-cursor-1a", "page-cursor-1b", 1),
        start(95, "page-cursor-95a", "page-cursor-95b", 2),
    ]
}

fn page_html(account: &str) -> Vec<u8> {
    page_html_with_calls(account, page_sync_starts())
}

fn page_html_with_calls(account: &str, calls: Vec<Value>) -> Vec<u8> {
    let defines = vec![
        define("DTSGInitialData", json!({"token": "synthetic-dtsg"})),
        define("LSD", json!({"token": "synthetic-lsd"})),
        define(
            "CurrentUserInitialData",
            json!({"USER_ID": account, "ACCOUNT_ID": account, "APP_ID": "1000000000000099", "NAME": "Synthetic Person"}),
        ),
        define(
            "DGWWebConfig",
            json!({"appId": "1000000000000098", "appVersion": "0", "dgwVersion": "2", "endpoint": "", "fbId": "0", "authType": ""}),
        ),
        define(
            "MqttWebDeviceID",
            json!({"clientID": "00000000-0000-4000-8000-00000000c1d0"}),
        ),
        define(
            "LSPlatformMessengerSyncParams",
            json!({
                "mailbox": r#"{"locale":"en_US","synthetic":"mailbox"}"#,
                "contact": r#"{"locale":"en_US","synthetic":"contact"}"#,
                "e2ee": r#"{"locale":"en_US","synthetic":"e2ee"}"#,
            }),
        ),
        define(
            "SprinkleConfig",
            json!({"param_name": "jazoest", "should_randomize": false, "version": 2}),
        ),
    ];
    let preloader = "adp_LSPlatformGraphQLLightspeedRequestQueryRelayPreloader_synthetic1";
    let dependencies: Vec<Value> = names(&calls)
        .into_iter()
        .map(|name| json!({"name": name, "value": {"__dr": "X"}}))
        .collect();
    let mut step = vec![json!(1)];
    step.extend(calls);
    let ls_payload = json!({"name": null, "step": step}).to_string();
    let prefetched = json!(["RelayPrefetchedStreamCache", "next", [], [preloader, {"__bbox": {
        "complete": true,
        "result": {"data": {"viewer": {"lightspeed_web_request": {
            "payload": ls_payload,
            "dependencies": dependencies,
            "experiments": null,
            "target": "synthetic-target",
        }}}, "extensions": {"is_final": true}},
    }}]]);
    let request = json!({"database": 1, "epoch_id": 0, "last_applied_cursor": null, "version": 7000000000000001i64});
    let init = json!(["CometPlatformRootClient@synthetic", "init", [], [null, null, null, null, [{
        "actorID": account,
        "preloaderID": preloader,
        "queryID": "1",
        "variables": {"deviceId": "d", "requestId": 0, "requestPayload": request.to_string(), "requestType": 1},
    }]]]);
    let data = json!({"require": [["ScheduledServerJS", "handle", null, [
        {"__bbox": {"require": [prefetched, init], "define": defines}},
    ]]]});
    let eqmc = json!({"u": format!("/ajax/qm/?__a=1&__user={account}&__comet_req=15&jazoest=25123"),
        "e": "e", "s": "0:0", "w": 0, "f": "synthetic-dtsg", "l": null});
    format!(
        "<!DOCTYPE html><html><head>\
         <script type=\"application/json\" id=\"__eqmc\">{eqmc}</script>\n\
         <script type=\"application/json\" data-sjs>{data}</script>\n</head><body></body></html>"
    )
    .into_bytes()
}

// ---- fake HTTP ----------------------------------------------------------

#[derive(Default)]
struct FakeHttp {
    responses: RefCell<VecDeque<Result<HttpResponse, HttpError>>>,
    requested: RefCell<Vec<String>>,
}

impl FakeHttp {
    fn with(responses: Vec<HttpResponse>) -> Self {
        Self {
            responses: RefCell::new(responses.into_iter().map(Ok).collect()),
            requested: RefCell::default(),
        }
    }
}

impl Http for FakeHttp {
    fn get(&self, url: &str, headers: &HeaderMap) -> Result<HttpResponse, HttpError> {
        assert!(headers.contains_key("cookie"));
        self.requested.borrow_mut().push(url.to_owned());
        self.responses
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(HttpError::Other))
    }
}

fn response(status: u16, url: &str, headers: &[(&str, &str)], body: Vec<u8>) -> HttpResponse {
    HttpResponse {
        status,
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        final_url: url.to_owned(),
        body,
    }
}

const MESSAGES_URL: &str = "https://www.facebook.com/messages/";

fn fetch(responses: Vec<HttpResponse>) -> Result<Bootstrap, ConnectorError> {
    fetch_bootstrap(&FakeHttp::with(responses), &cookies(), WebHost::Facebook)
}

// ---- fake websocket -----------------------------------------------------

enum Step {
    Message(Vec<u8>),
    Close(Option<u16>),
}

#[derive(Default)]
struct Wire {
    sent: Vec<Vec<u8>>,
    incoming: VecDeque<Step>,
    closed: bool,
}

#[derive(Clone, Default)]
struct FakeTransport(Rc<RefCell<Wire>>);

impl FakeTransport {
    fn push(&self, frames: &[Frame]) {
        let bytes = encode_frames(frames).unwrap();
        self.0.borrow_mut().incoming.push_back(Step::Message(bytes));
    }
    fn push_raw(&self, bytes: &[u8]) {
        self.0
            .borrow_mut()
            .incoming
            .push_back(Step::Message(bytes.to_vec()));
    }
    fn close_with(&self, code: Option<u16>) {
        self.0.borrow_mut().incoming.push_back(Step::Close(code));
    }
    /// Frames the client has sent since the last call.
    fn take_sent(&self) -> Vec<Frame> {
        std::mem::take(&mut self.0.borrow_mut().sent)
            .iter()
            .flat_map(|message| decode_frames(message).unwrap())
            .collect()
    }
}

impl Transport for FakeTransport {
    fn send(&mut self, message: Vec<u8>) -> Result<(), TransportError> {
        self.0.borrow_mut().sent.push(message);
        Ok(())
    }
    fn recv(&mut self, _timeout: Duration) -> Result<Option<Vec<u8>>, TransportError> {
        match self.0.borrow_mut().incoming.pop_front() {
            Some(Step::Message(bytes)) => Ok(Some(bytes)),
            Some(Step::Close(code)) => Err(TransportError::Closed { code }),
            None => Ok(None),
        }
    }
    fn close(&mut self) {
        self.0.borrow_mut().closed = true;
    }
}

// ---- synthetic LightSpeed payloads --------------------------------------

fn int(value: i64) -> Value {
    json!([19, value.to_string()])
}

fn call(name: &str, args: Vec<Value>) -> Value {
    let mut step = vec![json!(5), json!(name)];
    step.extend(args);
    Value::Array(step)
}

fn row(len: usize, fields: &[(usize, Value)]) -> Vec<Value> {
    let mut args = vec![json!([9]); len];
    for (index, value) in fields {
        args[*index] = value.clone();
    }
    args
}

fn thread_call(key: i64, thread_type: i64, name: &str) -> Value {
    call(
        "deleteThenInsertThread",
        row(
            90,
            &[
                (0, int(1_700_000_000_500)),
                (1, int(1_700_000_000_000)),
                (2, json!("synthetic snippet")),
                (3, json!(name)),
                (7, int(key)),
                (9, int(thread_type)),
                (10, json!("inbox")),
                (89, int(1)),
            ],
        ),
    )
}

fn message_call(thread: i64, id: &str, text: &str) -> Value {
    call(
        "upsertMessage",
        row(
            82,
            &[
                (0, json!(text)),
                (3, int(thread)),
                (5, int(1_700_000_000_100)),
                (8, json!(id)),
                (9, json!("7000000000000000009")),
                (10, int(200_000_000_000_002)),
                (12, json!(false)),
                (17, json!(false)),
            ],
        ),
    )
}

fn names(calls: &[Value]) -> Vec<String> {
    calls
        .iter()
        .map(|call| call[1].as_str().unwrap().to_owned())
        .collect()
}

/// The gateway's response envelope around a step tree of `calls`.
fn envelope(request_id: Option<u16>, calls: Vec<Value>) -> Vec<u8> {
    let sp = names(&calls);
    let mut step = vec![json!(1)];
    step.extend(calls);
    let payload = json!({"name": null, "step": step}).to_string();
    json!({"request_id": request_id, "payload": payload, "sp": sp, "target": 3})
        .to_string()
        .into_bytes()
}

fn establish_ok(stream: StreamId) -> Frame {
    Frame::EstablishStream {
        stream,
        parameters: FramePayload::from(&br#"{"code":200}"#[..]),
    }
}

fn data(stream: StreamId, ack_id: u16, requires_ack: bool, payload: &[u8]) -> Frame {
    Frame::Data(DataFrame {
        stream,
        ack_id,
        requires_ack,
        content_type: None,
        payload: FramePayload::from(payload),
    })
}

// ---- harness ------------------------------------------------------------

struct Harness {
    connector: Connector,
    wire: FakeTransport,
    base: Instant,
}

fn harness() -> Harness {
    harness_with_page(page_html(ACCOUNT))
}

fn harness_with_page(page: Vec<u8>) -> Harness {
    let bootstrap = fetch(vec![response(200, MESSAGES_URL, &[], page)]).unwrap();
    let mut connector = Connector::new(&cookies(), &bootstrap);
    let base = Instant::now();
    let wire = FakeTransport::default();
    connector.connect(wire.clone());
    Harness {
        connector,
        wire,
        base,
    }
}

impl Harness {
    fn poll(&mut self, secs: u64) -> Vec<ConnectorEvent> {
        self.connector.poll(
            self.base + Duration::from_secs(secs),
            Duration::from_millis(1),
        )
    }
}

/// The request envelope inside a client data frame.
fn request_json(frame: &Frame) -> Value {
    let Frame::Data(data) = frame else {
        panic!("not a data frame: {frame:?}")
    };
    serde_json::from_slice(data.payload.as_bytes()).unwrap()
}

// ---- bootstrap ----------------------------------------------------------

#[test]
fn bootstrap_success_exposes_gateway_config() {
    let http = FakeHttp::with(vec![response(200, MESSAGES_URL, &[], page_html(ACCOUNT))]);
    let bootstrap = fetch_bootstrap(&http, &cookies(), WebHost::Facebook).unwrap();
    assert_eq!(http.requested.borrow().as_slice(), [MESSAGES_URL]);
    assert_eq!(bootstrap.page.gateway().app_id(), "1000000000000098");
    assert!(bootstrap.page_bytes > 100);
    let debug = format!("{bootstrap:?}");
    assert!(!debug.contains("synthetic-dtsg") && !debug.contains("synthetic-lsd"));
}

#[test]
fn bootstrap_follows_a_same_site_redirect() {
    let http = FakeHttp::with(vec![
        response(
            302,
            MESSAGES_URL,
            &[("location", "/messages/t/100000000000010/")],
            Vec::new(),
        ),
        response(
            200,
            "https://www.facebook.com/messages/t/100000000000010/",
            &[],
            page_html(ACCOUNT),
        ),
    ]);
    fetch_bootstrap(&http, &cookies(), WebHost::Facebook).unwrap();
    assert_eq!(http.requested.borrow().len(), 2);
}

#[test]
fn bootstrap_logged_out_by_redirect_and_by_page() {
    let redirected = fetch(vec![response(
        302,
        MESSAGES_URL,
        &[("location", "https://www.facebook.com/login.php?next=x")],
        Vec::new(),
    )]);
    assert!(matches!(redirected, Err(ConnectorError::LoggedOut)));
    let signed_out_page = fetch(vec![response(
        200,
        MESSAGES_URL,
        &[],
        br#"<script>{"USER_ID":"0"}</script>"#.to_vec(),
    )]);
    assert!(matches!(signed_out_page, Err(ConnectorError::LoggedOut)));
}

#[test]
fn bootstrap_checkpoint_is_distinct_from_logged_out() {
    let result = fetch(vec![response(
        302,
        MESSAGES_URL,
        &[(
            "location",
            "https://www.facebook.com/checkpoint/1501092823525282/",
        )],
        Vec::new(),
    )]);
    assert!(matches!(
        result,
        Err(ConnectorError::Checkpoint(CheckpointKind::Checkpoint))
    ));
}

#[test]
fn bootstrap_account_mismatch() {
    let result = fetch(vec![response(
        200,
        MESSAGES_URL,
        &[],
        page_html(OTHER_ACCOUNT),
    )]);
    assert!(matches!(result, Err(ConnectorError::AccountMismatch)));
}

#[test]
fn bootstrap_http_failure_and_oversize_are_errors() {
    let http = FakeHttp::default();
    assert!(matches!(
        fetch_bootstrap(&http, &cookies(), WebHost::Facebook),
        Err(ConnectorError::Http(_))
    ));
    let big = fetch(vec![response(
        200,
        MESSAGES_URL,
        &[],
        vec![b' '; 8 * 1024 * 1024 + 1],
    )]);
    assert!(matches!(
        big,
        Err(ConnectorError::Bootstrap(BootstrapError::InputTooLarge))
    ));
}

// ---- connect ------------------------------------------------------------

#[test]
fn connect_request_carries_gateway_query_and_cookie_headers() {
    let h = harness();
    let request = h.connector.connect_request().unwrap();
    let url = request.url();
    assert!(url.starts_with("wss://gateway.facebook.com/ws/lightspeed?"));
    for part in [
        "x-dgw-appid=1000000000000098",
        "x-dgw-authtype=1%3A0",
        "x-dgw-uuid=100000000000001",
        "x-dgw-deviceid=00000000-0000-4000-8000-00000000c1d0",
    ] {
        assert!(url.contains(part), "missing {part}");
    }
    let ws = build_websocket_request(&request).unwrap();
    assert_eq!(ws.uri().path(), "/ws/lightspeed");
    assert!(
        ws.headers()["cookie"]
            .to_str()
            .unwrap()
            .contains("c_user=100000000000001")
    );
    assert!(ws.headers()["cookie"].is_sensitive());
    assert_eq!(ws.headers()["origin"], "https://www.facebook.com");
    assert!(ws.headers().contains_key("sec-websocket-key"));
    assert!(!format!("{request:?}").contains("synthetic-xs"));
    assert!(!format!("{:?}", h.connector).contains("synthetic-xs"));
}

#[test]
fn operations_before_connect_are_refused() {
    let bootstrap = fetch(vec![response(200, MESSAGES_URL, &[], page_html(ACCOUNT))]).unwrap();
    let mut connector = Connector::new(&cookies(), &bootstrap);
    assert_eq!(
        connector.request_initial_sync(),
        Err(ConnectorError::NotConnected)
    );
    assert_eq!(
        connector.send_text(1, "x"),
        Err(ConnectorError::NotConnected)
    );
    assert!(connector.poll(Instant::now(), Duration::ZERO).is_empty());
}

// ---- sync and correlation -----------------------------------------------

#[test]
fn initial_sync_opens_a_persistent_stream_per_database() {
    let mut h = harness();
    h.connector.request_initial_sync().unwrap();
    let frames = h.wire.take_sent();
    let establishes = frames
        .iter()
        .filter(|f| matches!(f, Frame::EstablishStream { .. }))
        .count();
    assert_eq!(establishes, 3);
    let requests: Vec<Value> = frames
        .iter()
        .filter(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .collect();
    assert_eq!(requests.len(), 3);
    let kinds: Vec<i64> = requests
        .iter()
        .map(|r| r["type"].as_i64().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            RequestType::SyncWithCursor.code(),
            RequestType::SyncWithParams.code(),
            RequestType::SyncWithCursor.code()
        ]
    );
    let ids: Vec<i64> = requests
        .iter()
        .map(|r| r["request_id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [1, 2, 3]);
    assert_eq!(requests[0]["app_id"], "1000000000000098");
    // Databases 1 and 95 resume from the cursors the page prefetched.
    let cursors: Vec<Value> = requests
        .iter()
        .map(|r| {
            let inner: Value = serde_json::from_str(r["payload"].as_str().unwrap()).unwrap();
            inner["last_applied_cursor"].clone()
        })
        .collect();
    assert_eq!(cursors[0], "page-cursor-1b");
    assert_eq!(cursors[2], "page-cursor-95b");
}

#[test]
fn page_records_arrive_on_the_first_poll_without_sync_starts() {
    let mut calls = page_sync_starts();
    calls.push(thread_call(THREAD, 2, "Synthetic group"));
    let mut h = harness_with_page(page_html_with_calls(ACCOUNT, calls));
    h.connector.request_initial_sync().unwrap();
    h.wire.take_sent();
    let events = h.poll(1);
    let records: Vec<&Record> = events
        .iter()
        .flat_map(|event| match event {
            ConnectorEvent::Records { records, .. } => records.iter().collect(),
            _ => Vec::new(),
        })
        .collect();
    assert_eq!(records.len(), 1);
    assert!(matches!(records[0], Record::Thread(thread) if thread.thread_key == THREAD));
    assert!(h.poll(2).is_empty(), "page records are delivered once");
}

#[test]
fn missing_page_cursors_start_fresh_streams_on_their_own_channels() {
    let mut h = harness_with_page(page_html_with_calls(
        ACCOUNT,
        vec![thread_call(THREAD, 2, "Synthetic group")],
    ));
    h.connector.request_initial_sync().unwrap();
    let frames = h.wire.take_sent();
    let establishes = frames
        .iter()
        .filter(|f| matches!(f, Frame::EstablishStream { .. }))
        .count();
    assert_eq!(establishes, 3);
    let requests: Vec<_> = frames.iter().filter(|f| matches!(f, Frame::Data(_)))
        .map(request_json).collect();
    assert_eq!(requests.len(), 3);
    for (request, (database, channel)) in requests.iter().zip([(1, "mailbox"), (2, "contact"), (95, "contact")]) {
        assert_eq!(request["type"], RequestType::SyncWithParams.code());
        let payload: Value = serde_json::from_str(request["payload"].as_str().unwrap()).unwrap();
        assert_eq!(payload["database"], database);
        assert!(payload["last_applied_cursor"].is_null());
        let params: Value = serde_json::from_str(payload["sync_params"].as_str().unwrap()).unwrap();
        assert_eq!(params["synthetic"], channel);
    }
    assert!(!h.poll(1).iter().any(|e| matches!(e, ConnectorEvent::Error { .. })));
}

#[test]
fn sync_push_decodes_records_acks_and_skips_encrypted_content() {
    let mut h = harness();
    h.connector.request_initial_sync().unwrap();
    h.wire.take_sent();
    let s = StreamId(0);
    let push = envelope(
        None,
        vec![
            thread_call(THREAD, 2, "Synthetic group"),
            thread_call(ENCRYPTED_THREAD, 15, "Synthetic secret"),
            message_call(THREAD, "mid.$plain", "plain text"),
            message_call(ENCRYPTED_THREAD, "mid.$secret", "hidden text"),
            call("clearPinnedMessages", row(1, &[(0, int(THREAD))])),
            call("clearPinnedMessages", row(1, &[(0, int(ENCRYPTED_THREAD))])),
            call("setPinnedMessage", row(3, &[(0, int(THREAD)), (1, json!("mid.$plain")), (2, int(1))])),
            call(
                "setPinnedMessage",
                row(3, &[(0, int(ENCRYPTED_THREAD)), (1, json!("mid.$secret")), (2, int(1))]),
            ),
            call(
                "setOrUnsetPinnedMessage",
                row(4, &[(0, json!("7000000000000000001")), (1, int(1)), (2, int(1)), (3, int(ENCRYPTED_THREAD))]),
            ),
        ],
    );
    h.wire.push(&[establish_ok(s), data(s, 5, true, &push)]);
    let events = h.poll(1);
    let ConnectorEvent::Records {
        records,
        encrypted_threads_skipped,
    } = &events[0]
    else {
        panic!("{events:?}")
    };
    assert_eq!(*encrypted_threads_skipped, 1);
    let messages: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::Message(m) => Some(m.message_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(messages, ["mid.$plain"]);
    // Pin rows of an encrypted chat are dropped like its messages.
    let pins: Vec<_> = records
        .iter()
        .filter_map(|r| match r {
            Record::PinsCleared { thread_key } => Some(*thread_key),
            Record::MessagePinned(pin) => Some(pin.thread_key),
            _ => None,
        })
        .collect();
    assert_eq!(pins, [THREAD, THREAD]);
    // An encrypted chat's own pin row names no content and is kept.
    assert!(records.iter().any(|r| matches!(r, Record::SealedPin(pin) if pin.thread_key == ENCRYPTED_THREAD)));
    assert_eq!(
        records
            .iter()
            .filter(|r| matches!(r, Record::Thread(_)))
            .count(),
        2
    );
    assert!(!format!("{events:?}").contains("plain text"));
    // The push asked for an ack; the connector sends it after handling.
    assert!(h.wire.take_sent().contains(&Frame::Ack {
        stream: s,
        ack_id: 5
    }));
}

#[test]
fn sync_follows_cursors_then_reports_synced() {
    let mut h = harness();
    h.connector.request_initial_sync().unwrap();
    h.wire.take_sent();
    let s = StreamId(0);
    let start = |current: Value, next: &str| {
        call(
            "executeFirstBlockForSyncTransaction",
            row(
                11,
                &[
                    (0, int(1)),
                    (1, int(9)),
                    (2, current),
                    (3, json!(next)),
                    (4, int(0)),
                    (5, json!(false)),
                    (6, int(0)),
                    (7, json!(false)),
                    (8, int(1)),
                ],
            ),
        )
    };
    h.wire.push(&[
        establish_ok(s),
        data(s, 0, false, &envelope(None, vec![start(json!("c0"), "c1")])),
    ]);
    let events = h.poll(1);
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::Synced { .. })),
        "{events:?}"
    );
    let follow_up = h.wire.take_sent();
    let query = follow_up
        .iter()
        .find(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .expect("a follow-up sync request");
    let payload: Value = serde_json::from_str(query["payload"].as_str().unwrap()).unwrap();
    assert_eq!(payload["database"], 1);
    assert_eq!(payload["last_applied_cursor"], "c1");
    h.wire.push(&[data(
        s,
        1,
        false,
        &envelope(None, vec![start(json!("c1"), "dummy_cursor")]),
    )]);
    let events = h.poll(2);
    assert!(events.iter().any(
        |e| matches!(e, ConnectorEvent::Synced { database: 1, cursor } if cursor.as_deref() == Some("c1"))
    ), "{events:?}");
}

#[test]
fn sequence_notices_refresh_the_live_stream_without_repeating_startup() {
    let mut h = harness();
    h.connector.request_initial_sync().unwrap();
    h.wire.take_sent();
    let stream = StreamId(0);
    let start = |current: &str, next: &str| {
        call("executeFirstBlockForSyncTransactionV4", vec![
            int(1), int(42), json!(current), json!(next), int(1), int(2),
            json!(false), int(0), json!(false), int(1), int(0),
        ])
    };
    let notice = |sequence| envelope(None, vec![
        start("c1", "c2"),
        call("disableSyncForSyncGroup", vec![int(95)]),
        call("upsertSequenceId", vec![int(sequence), json!([9]), int(1)]),
    ]);
    h.wire.push(&[
        establish_ok(stream),
        data(stream, 0, false, &envelope(Some(1), vec![start("c0", "dummy_cursor")])),
        data(stream, 1, true, &notice(10)),
        data(stream, 2, true, &notice(11)),
    ]);
    let synced = |events: &[ConnectorEvent]| events.iter()
        .filter(|e| matches!(e, ConnectorEvent::Synced { database: 1, .. })).count();
    assert_eq!(synced(&h.poll(1)), 1);
    let requests = |h: &Harness| h.wire.take_sent().iter().filter_map(|f| match f {
        Frame::Data(d) if d.stream == stream => Some(request_json(f)),
        Frame::EstablishStream { .. } => panic!("replaced the mailbox subscription"),
        _ => None,
    }).collect::<Vec<_>>();
    let sent = requests(&h);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], RequestType::SyncWithParams.code());
    let snapshot = envelope(Some(4), vec![
        start("", "fresh"), message_call(THREAD, "mid.$new", "group message"),
    ]);
    h.wire.push(&[data(stream, 3, true, &snapshot)]);
    let events = h.poll(2);
    assert_eq!(synced(&events), 0);
    assert!(events.iter().any(|e| matches!(e, ConnectorEvent::Records { records, .. }
        if records.iter().any(|r| matches!(r, Record::Message(m) if m.message_id == "mid.$new")))));
    let sent = requests(&h);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["type"], RequestType::SyncWithCursor.code());
    h.wire.push(&[
        data(stream, 4, true, &envelope(Some(5), vec![start("fresh", "dummy_cursor")])),
        data(stream, 5, true, &notice(11)),
    ]);
    assert_eq!(synced(&h.poll(4)), 0);
    assert!(requests(&h).is_empty());
    h.wire.push(&[data(stream, 6, true, &notice(12))]);
    h.poll(5);
    assert_eq!(requests(&h).len(), 1);
}

#[test]
fn responses_correlate_with_their_requests() {
    let mut h = harness();
    let first = h
        .connector
        .send_text(THREAD, "first synthetic text")
        .unwrap();
    let second = h
        .connector
        .send_text(THREAD, "second synthetic text")
        .unwrap();
    assert_ne!(first, second);
    let frames = h.wire.take_sent();
    let requests: Vec<Value> = frames
        .iter()
        .filter(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .collect();
    assert_eq!(requests[0]["request_id"], 1);
    assert_eq!(requests[1]["request_id"], 2);
    assert_eq!(requests[0]["type"], RequestType::Tasks.code());
    // Answer the second request first.
    let confirm = |otid: i64| {
        call(
            "replaceOptimsiticMessage",
            vec![json!(otid.to_string()), json!(SERVER_MESSAGE_ID)],
        )
    };
    let (s0, s1) = (StreamId(0), StreamId(1));
    h.wire.push(&[
        establish_ok(s1),
        Frame::Ack {
            stream: s1,
            ack_id: 0,
        },
        data(s1, 0, false, &envelope(Some(2), vec![confirm(second)])),
    ]);
    let events = h.poll(1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::SendConfirmed { otid, .. } if *otid == second))
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::SendConfirmed { otid, .. } if *otid == first))
    );
    // A response whose request id belongs to the other stream is rejected.
    h.wire.push(&[
        establish_ok(s0),
        Frame::Ack {
            stream: s0,
            ack_id: 0,
        },
        data(s0, 0, false, &envelope(Some(2), vec![confirm(first)])),
    ]);
    let events = h.poll(2);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::Error { .. }))
    );
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::SendConfirmed { .. }))
    );
}

// ---- send ---------------------------------------------------------------

#[test]
fn send_text_is_confirmed_by_the_optimistic_replacement() {
    let mut h = harness();
    let otid = h.connector.send_text(THREAD, "Hello \"world\"").unwrap();
    let frames = h.wire.take_sent();
    let request = frames
        .iter()
        .find(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .unwrap();
    let batch: Value = serde_json::from_str(request["payload"].as_str().unwrap()).unwrap();
    let task = &batch["tasks"][0];
    assert_eq!(task["label"], "46");
    let task_payload: Value = serde_json::from_str(task["payload"].as_str().unwrap()).unwrap();
    assert_eq!(task_payload["otid"], otid.to_string());
    assert_eq!(task_payload["thread_id"], THREAD);
    assert_eq!(task_payload["text"], "Hello \"world\"");
    let s = StreamId(0);
    let reply = envelope(
        Some(1),
        vec![
            call(
                "replaceOptimsiticMessage",
                vec![json!(otid.to_string()), json!(SERVER_MESSAGE_ID)],
            ),
            call(
                "mailboxTaskCompletionApiOnTaskCompletion",
                vec![int(0), json!(true)],
            ),
        ],
    );
    h.wire.push(&[
        establish_ok(s),
        Frame::Ack {
            stream: s,
            ack_id: 0,
        },
        data(s, 0, false, &reply),
    ]);
    let events = h.poll(1);
    assert!(events.iter().any(|e| matches!(
        e,
        ConnectorEvent::SendConfirmed { otid: o, message_id } if *o == otid && message_id == SERVER_MESSAGE_ID
    )), "{events:?}");
}

#[test]
fn send_failure_from_the_server_and_from_the_stream() {
    let mut h = harness();
    let rejected = h.connector.send_text(THREAD, "will be rejected").unwrap();
    let dropped = h.connector.send_text(THREAD, "will time out").unwrap();
    h.wire.take_sent();
    let s0 = StreamId(0);
    let reply = envelope(
        Some(1),
        vec![call(
            "markOptimisticMessageFailed",
            vec![json!(rejected.to_string()), json!("blocked")],
        )],
    );
    h.wire.push(&[
        establish_ok(s0),
        Frame::Ack {
            stream: s0,
            ack_id: 0,
        },
        data(s0, 0, false, &reply),
    ]);
    let events = h.poll(1);
    assert!(
        events.iter().any(|e| matches!(
            e,
            ConnectorEvent::SendFailed { otid, reason, rejected: true } if *otid == rejected && reason == "blocked"
        )),
        "{events:?}"
    );
    // The second stream never answers: the machine fails it after 5 s.
    let events = h.poll(6);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::SendFailed { otid, rejected: false, .. } if *otid == dropped)),
        "{events:?}"
    );
}

#[test]
fn mark_read_sends_a_read_task() {
    let mut h = harness();
    h.connector.mark_read(THREAD).unwrap();
    let frames = h.wire.take_sent();
    let request = frames
        .iter()
        .find(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .unwrap();
    let batch: Value = serde_json::from_str(request["payload"].as_str().unwrap()).unwrap();
    assert_eq!(batch["tasks"][0]["label"], "21");
}

// ---- keepalive and close ------------------------------------------------

#[test]
fn keepalive_ping_pong_and_timeout() {
    let mut h = harness();
    assert!(h.poll(1).is_empty());
    assert!(h.wire.take_sent().is_empty());
    assert!(h.poll(11).is_empty());
    assert_eq!(h.wire.take_sent(), [Frame::Ping]);
    h.wire.push(&[Frame::Pong]);
    assert!(h.poll(12).is_empty());
    // The pong reset the dead-connection clock, so 35 s is still alive.
    assert!(h.poll(35).is_empty());
    h.wire.take_sent();
    // No traffic for 30 s after that pong.
    let events = h.poll(12 + 31);
    assert!(
        events.contains(&ConnectorEvent::Disconnected { permanent: false }),
        "{events:?}"
    );
    assert!(h.wire.0.borrow().closed);
    assert!(!h.connector.is_connected());
    assert!(h.poll(100).is_empty());
}

#[test]
fn server_ping_is_answered_with_pong() {
    let mut h = harness();
    h.wire.push(&[Frame::Ping]);
    assert!(h.poll(1).is_empty());
    assert_eq!(h.wire.take_sent(), [Frame::Pong]);
}

#[test]
fn close_4003_is_permanent_and_other_closes_retry() {
    let mut h = harness();
    h.wire.close_with(Some(4003));
    assert_eq!(
        h.poll(1),
        [ConnectorEvent::Disconnected { permanent: true }]
    );
    for code in [Some(4002), Some(1006), None] {
        let mut h = harness();
        h.wire.close_with(code);
        assert_eq!(
            h.poll(1),
            [ConnectorEvent::Disconnected { permanent: false }],
            "{code:?}"
        );
    }
}

#[test]
fn deauth_frame_is_permanent() {
    let mut h = harness();
    h.wire.push(&[Frame::Deauth]);
    assert_eq!(
        h.poll(1),
        [ConnectorEvent::Disconnected { permanent: true }]
    );
}

#[test]
fn close_fails_pending_sends() {
    let mut h = harness();
    let otid = h.connector.send_text(THREAD, "in flight").unwrap();
    h.wire.close_with(Some(4002));
    let events = h.poll(1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::SendFailed { otid: o, .. } if *o == otid)),
        "{events:?}"
    );
    assert!(events.contains(&ConnectorEvent::Disconnected { permanent: false }));
}

// ---- malformed input ----------------------------------------------------

#[test]
fn malformed_frames_and_payloads_yield_error_events() {
    let mut h = harness();
    h.connector.request_initial_sync().unwrap();
    h.wire.take_sent();
    let s = StreamId(0);
    // Truncated frame header, empty message, and garbage.
    h.wire.push_raw(&[0x0D, 0x00]);
    h.wire.push_raw(&[]);
    h.wire.push_raw(&[0xFF, 0xFE, 0xFD]);
    let events = h.poll(1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e, ConnectorEvent::Error { .. })),
        "{events:?}"
    );
    assert!(h.connector.is_connected());
    // Valid framing around bad envelopes and bad step trees.
    let bad_payloads: [&[u8]; 4] = [
        b"not json",
        br#"{"payload":"not a step tree","sp":[]}"#,
        br#"{"payload":"{\"name\":null,\"step\":[1,[5,\"undeclaredProc\"]]}","sp":[]}"#,
        br#"{"payload":"{\"name\":null,\"step\":[1,[5,\"deleteThenInsertThread\"]]}","sp":["deleteThenInsertThread"]}"#,
    ];
    h.wire.push(&[establish_ok(s)]);
    for (index, payload) in bad_payloads.iter().enumerate() {
        h.wire.push(&[data(s, index as u16, false, payload)]);
    }
    let events = h.poll(2);
    let errors = events
        .iter()
        .filter(|e| matches!(e, ConnectorEvent::Error { .. }))
        .count();
    assert_eq!(errors, bad_payloads.len(), "{events:?}");
    assert!(h.connector.is_connected());
}

fn answer(wire: &FakeTransport, stream: StreamId, request: Option<u16>, calls: Vec<Value>) {
    wire.push(&[
        establish_ok(stream),
        Frame::Ack { stream, ack_id: 0 },
        data(stream, 0, false, &envelope(request, calls)),
    ]);
}

#[test]
fn reaction_completion_requires_the_correct_stream_request_and_task() {
    let complete = |id, ok| {
        call(
            "mailboxTaskCompletionApiOnTaskCompletion",
            vec![int(id), json!(ok)],
        )
    };
    let replace = |who| {
        call(
            "replaceOptimisticReaction",
            vec![int(THREAD), int(who), json!(SERVER_MESSAGE_ID)],
        )
    };
    let actor = ACCOUNT.parse::<i64>().unwrap();
    use ReactionOutcome::*;
    for (req, calls, expected) in [
        (Some(1), vec![complete(0, true)], Confirmed),
        (Some(1), vec![replace(actor)], Confirmed),
        (Some(1), vec![replace(actor + 1)], Unconfirmed),
        (Some(1), vec![complete(0, false)], Rejected),
        (
            Some(1),
            vec![
                complete(0, true),
                call("issueNewError", vec![int(0), int(1), json!(""), json!("")]),
            ],
            Rejected,
        ),
        (Some(2), vec![complete(0, true)], Unconfirmed),
        (None, vec![complete(0, true)], Unconfirmed),
        (Some(1), vec![complete(1, true)], Unconfirmed),
        (Some(1), vec![call("removeTask", vec![int(0)])], Unconfirmed),
    ] {
        let mut h = harness();
        let (first, stamp) = h
            .connector
            .send_reaction(THREAD, SERVER_MESSAGE_ID, "👍")
            .unwrap();
        assert!(stamp > 0);
        let (second, _) = h
            .connector
            .send_reaction(THREAD, SERVER_MESSAGE_ID, "")
            .unwrap();
        assert_ne!(first, second);
        let frames = h.wire.take_sent();
        let requests: Vec<Value> = frames
            .iter()
            .filter(|f| matches!(f, Frame::Data(_)))
            .map(request_json)
            .collect();
        for (i, req) in requests.iter().enumerate() {
            let batch: Value = serde_json::from_str(req["payload"].as_str().unwrap()).unwrap();
            let task = &batch["tasks"][0];
            let payload: Value = serde_json::from_str(task["payload"].as_str().unwrap()).unwrap();
            assert_eq!(payload["actor_id"], actor);
            assert_eq!(payload["reaction"], ["👍", ""][i]);
            assert_eq!(task["task_id"], i);
        }
        answer(&h.wire, StreamId(1), Some(2), vec![complete(1, true)]);
        answer(&h.wire, StreamId(0), req, calls);
        let results: Vec<_> = h
            .poll(1)
            .into_iter()
            .filter_map(|e| match e {
                ConnectorEvent::ReactionResult { task_id, outcome } => Some((task_id, outcome)),
                _ => None,
            })
            .collect();
        assert_eq!(results, [(second, Confirmed), (first, expected)]);
    }
}

#[test]
fn reaction_timeout_is_uncertain_and_never_retried() {
    let mut h = harness();
    let (task_id, _) = h
        .connector
        .send_reaction(THREAD, SERVER_MESSAGE_ID, "👍")
        .unwrap();
    h.wire.take_sent();
    assert!(h.poll(6).contains(&ConnectorEvent::ReactionResult {
        task_id,
        outcome: ReactionOutcome::Unconfirmed
    }));
    assert!(
        !h.wire
            .take_sent()
            .iter()
            .any(|f| matches!(f, Frame::Data(_)))
    );
}

#[test]
fn media_and_reply_use_message_confirmation_and_refuse_cutovers() {
    let mut h = harness();
    let media = h.connector.send_captioned_attachment(THREAD, i64::MAX, "test 🎿", None).unwrap();
    let reply = h
        .connector
        .send_reply(THREAD, SERVER_MESSAGE_ID, "reply")
        .unwrap();
    assert_ne!(media, reply);
    let frames = h.wire.take_sent();
    let tasks: Vec<Value> = frames
        .iter()
        .filter(|f| matches!(f, Frame::Data(_)))
        .map(|frame| {
            let req = request_json(frame);
            let batch: Value = serde_json::from_str(req["payload"].as_str().unwrap()).unwrap();
            serde_json::from_str(batch["tasks"][0]["payload"].as_str().unwrap()).unwrap()
        })
        .collect();
    assert_eq!(tasks[0]["attachment_fbids"], json!([i64::MAX]));
    assert_eq!(tasks[0]["text"], "test 🎿");
    assert_eq!(
        tasks[1]["reply_metadata"]["reply_source_id"],
        SERVER_MESSAGE_ID
    );
    answer(
        &h.wire,
        StreamId(0),
        Some(1),
        vec![
            call(
                "replaceOptimsiticMessage",
                vec![json!(media.to_string()), json!(SERVER_MESSAGE_ID)],
            ),
            call("moveThreadToE2EECutoverFolder", vec![int(THREAD)]),
            call(
                "deleteReaction",
                vec![int(THREAD), json!(SERVER_MESSAGE_ID), int(123)],
            ),
            call(
                "updateTypingIndicator",
                vec![int(THREAD), int(123), json!(true)],
            ),
        ],
    );
    let events = h.poll(1);
    assert!(
        events
            .iter()
            .any(|e| matches!(e,ConnectorEvent::SendConfirmed { otid, .. } if *otid == media))
    );
    assert!(!events.iter().any(|e|matches!(e,ConnectorEvent::Records { records, .. } if records.iter().any(|r| matches!(r,Record::Reaction(_) | Record::Typing(_))))));
    h.wire.take_sent();
    assert!(h.connector.send_attachment(THREAD, 1).is_err());
    assert!(
        h.connector
            .send_reaction(THREAD, SERVER_MESSAGE_ID, "")
            .is_err()
    );
    assert!(h.connector.send_text(THREAD, "plain").is_err());
    assert!(h.connector.mark_read(THREAD).is_err());
    assert!(h.wire.take_sent().is_empty());
}

#[test]
fn plain_upload_is_account_bound_one_shot_and_same_origin() {
    use crate::web_session::upload::{PlainUploads, UploadError, UploadRequest};
    use std::cell::Cell;
    use zeroize::Zeroizing;

    struct UploadHttp(Cell<u32>);
    impl Http for UploadHttp {
        fn get(&self, _: &str, _: &HeaderMap) -> Result<HttpResponse, HttpError> {
            panic!("unexpected GET")
        }
        fn post_upload(&self, mut request: UploadRequest) -> Result<HttpResponse, HttpError> {
            let count = self.0.get() + 1;
            self.0.set(count);
            let url = reqwest::Url::parse(&request.url).unwrap();
            assert_eq!(
                url.origin().ascii_serialization(),
                WebHost::Facebook.origin()
            );
            assert_eq!(url.path(), "/ajax/mercury/upload.php");
            let fields: std::collections::HashMap<_, _> = url.query_pairs().collect();
            assert_eq!(fields["__req"], count.to_string());
            assert_eq!(fields["__user"], ACCOUNT);
            assert_eq!(fields["fb_dtsg"], "synthetic-dtsg");
            assert_eq!(fields["lsd"], "synthetic-lsd");
            assert_eq!(fields["jazoest"], "25123");
            assert_eq!(request.headers["sec-fetch-site"], "same-origin");
            assert_eq!(request.headers["origin"], WebHost::Facebook.origin());
            assert_eq!(
                request.headers["referer"],
                format!("{MESSAGES_URL}t/{THREAD}/")
            );
            assert!(request.headers["cookie"].is_sensitive());
            assert!(request.headers["x-fb-lsd"].is_sensitive());
            assert!(!format!("{request:?}").contains("synthetic"));
            let boundary = request.headers["content-type"]
                .to_str()
                .unwrap()
                .strip_prefix("multipart/form-data; boundary=")
                .unwrap();
            assert!(boundary.len() >= 32);
            let bytes = request.body.buffer().unwrap();
            let expected = format!(
                "--{boundary}\r\nContent-Disposition: form-data; name=\"voice_clip\"\r\n\r\ntrue\r\n--{boundary}\r\nContent-Disposition: form-data; name=\"farr\"; filename=\"sample.ogg\"\r\nContent-Type: audio/ogg; codecs=opus\r\n\r\na\0b\r\n--{boundary}--\r\n"
            );
            assert_eq!(bytes, expected.as_bytes());
            if count == 4 {
                return Err(HttpError::Timeout);
            }
            let body = br#"{"payload":{"metadata":[{"audio_id":"56"}]}}"#.to_vec();
            Ok(response(
                if count == 2 { 302 } else { 200 },
                if count == 3 {
                    "https://example.invalid/"
                } else {
                    &request.url
                },
                &[],
                body,
            ))
        }
    }

    let bootstrap = fetch(vec![response(200, MESSAGES_URL, &[], page_html(ACCOUNT))]).unwrap();
    let other = WebSessionCookies::from_cookie_header(&format!(
        "c_user={OTHER_ACCOUNT}; xs=synthetic-xs; datr=synthetic-datr"
    ))
    .unwrap();
    assert_eq!(
        PlainUploads::new(bootstrap.host, &other, &bootstrap.page).unwrap_err(),
        UploadError::AccountMismatch
    );
    let uploads = PlainUploads::new(bootstrap.host, &cookies(), &bootstrap.page).unwrap();
    let http = UploadHttp(Cell::new(0));
    let send = |key| {
        uploads.upload(
            &http,
            key,
            "sample.ogg",
            "audio/ogg; codecs=opus",
            true,
            Zeroizing::new(b"a\0b".to_vec()),
        )
    };
    assert_eq!(send(0), Err(UploadError::InvalidRequest));
    assert_eq!(send(THREAD), Ok(56));
    assert_eq!(send(THREAD), Err(UploadError::InvalidResponse));
    assert_eq!(send(THREAD), Err(UploadError::InvalidResponse));
    assert_eq!(send(THREAD), Err(UploadError::Http(HttpError::Timeout)));
    assert_eq!(http.0.get(), 4);

    // From a reader: the same request and body, only as long as stated. A fresh uploader, since
    // the mock counts its requests from one.
    let fresh = PlainUploads::new(bootstrap.host, &cookies(), &bootstrap.page).unwrap();
    let from_reader = UploadHttp(Cell::new(0));
    let source = std::io::Cursor::new(b"a\0b and more".to_vec());
    assert_eq!(
        fresh.upload_from(&from_reader, THREAD, "sample.ogg", "audio/ogg; codecs=opus", true, source, 3),
        Ok(56)
    );
    for length in [0, crate::web_session::upload::MAX_UPLOAD_FILE + 1] {
        let source = std::io::empty();
        assert_eq!(
            fresh.upload_from(&from_reader, THREAD, "a.bin", "text/plain", false, source, length),
            Err(UploadError::InvalidRequest)
        );
    }
    assert_eq!(from_reader.0.get(), 1);
}

#[test]
fn typing_uses_stateless_requests_and_visible_read_uses_exact_timestamp() {
    let mut h = harness();
    for (group, active) in [(true, true), (false, false)] {
        h.connector.send_typing(THREAD, group, active).unwrap();
        let frames = h.wire.take_sent();
        let req = request_json(frames.iter().find(|f| matches!(f, Frame::Data(_))).unwrap());
        assert_eq!(req["type"], 4);
        let outer: Value = serde_json::from_str(req["payload"].as_str().unwrap()).unwrap();
        assert_eq!(outer["label"], "3");
        assert!(outer.get("tasks").is_none() && outer["version"].is_string());
        let inner: Value = serde_json::from_str(outer["payload"].as_str().unwrap()).unwrap();
        assert_eq!(
            inner,
            json!({"thread_key":THREAD,"is_group_thread":i64::from(group),"is_typing":i64::from(active),
            "attribution":0,"sync_group":1,"thread_type":if group {2} else {1}})
        );
    }
    h.connector.mark_read_through(THREAD, 12345).unwrap();
    let frames = h.wire.take_sent();
    let req = request_json(frames.iter().find(|f| matches!(f, Frame::Data(_))).unwrap());
    let outer: Value = serde_json::from_str(req["payload"].as_str().unwrap()).unwrap();
    let inner: Value =
        serde_json::from_str(outer["tasks"][0]["payload"].as_str().unwrap()).unwrap();
    assert_eq!(inner["last_read_watermark_ts"], 12345);
}

#[test]
fn message_changes_use_distinct_queues_and_a_success_flag_alone_cannot_confirm_an_edit() {
    let mut h = harness();
    let edit = h
        .connector
        .modify_message(THREAD, SERVER_MESSAGE_ID, Some("corrected"))
        .unwrap();
    let unsend = h
        .connector
        .modify_message(THREAD, SERVER_MESSAGE_ID, None)
        .unwrap();
    let frames = h.wire.take_sent();
    let messages: Vec<_> = frames
        .iter()
        .filter(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .collect();
    assert_eq!(messages.len(), 2);
    for (i, (label, queue, expected)) in [
        (
            "742",
            "edit_message",
            json!({"message_id":SERVER_MESSAGE_ID,"text":"corrected"}),
        ),
        (
            "33",
            "unsend_message",
            json!({"message_id":SERVER_MESSAGE_ID}),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let batch: Value = serde_json::from_str(messages[i]["payload"].as_str().unwrap()).unwrap();
        let task = &batch["tasks"][0];
        assert_eq!(task["label"], label);
        assert_eq!(task["queue_name"], queue);
        assert_eq!(
            serde_json::from_str::<Value>(task["payload"].as_str().unwrap()).unwrap(),
            expected
        );
    }
    let complete = |id, ok| {
        call(
            "mailboxTaskCompletionApiOnTaskCompletion",
            vec![int(id), json!(ok)],
        )
    };
    answer(&h.wire, StreamId(0), Some(1), vec![complete(edit, true)]);
    answer(&h.wire, StreamId(1), Some(2), vec![complete(unsend, false)]);
    let events = h.poll(1);
    assert!(events.contains(&ConnectorEvent::ModificationFailed {
        task_id: unsend,
        rejected: true
    }));
    assert!(!events.iter().any(|e| matches!(
        e,
        ConnectorEvent::SendConfirmed { .. } | ConnectorEvent::ReactionResult { .. }
    )));
    assert!(
        h.connector
            .modify_message(THREAD, SERVER_MESSAGE_ID, Some(" "))
            .is_err()
    );
    assert!(h.connector.modify_message(THREAD, "", None).is_err());
}

#[test]
fn removing_a_message_is_one_task_and_only_a_completed_task_confirms_the_answer() {
    let completion = |id, ok| {
        call(
            "mailboxTaskCompletionApiOnTaskCompletion",
            vec![int(id), json!(ok)],
        )
    };
    let mut h = harness();
    let mut tasks = Vec::new();
    for _ in 0..4 {
        tasks.push(
            h.connector
                .remove_message(THREAD, SERVER_MESSAGE_ID)
                .unwrap(),
        );
    }
    let frames = h.wire.take_sent();
    let sent: Vec<_> = frames
        .iter()
        .filter(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .collect();
    assert_eq!(sent.len(), 4);
    let batch: Value = serde_json::from_str(sent[0]["payload"].as_str().unwrap()).unwrap();
    let task = &batch["tasks"][0];
    assert_eq!(task["label"], "155");
    assert_eq!(task["queue_name"], "155");
    assert_eq!(
        serde_json::from_str::<Value>(task["payload"].as_str().unwrap()).unwrap(),
        json!({"thread_key":THREAD,"message_id":SERVER_MESSAGE_ID})
    );
    // Completed, refused, a readable answer that says neither, and another request's ID.
    answer(&h.wire, StreamId(0), Some(1), vec![completion(tasks[0], true)]);
    answer(&h.wire, StreamId(1), Some(2), vec![completion(tasks[1], false)]);
    answer(&h.wire, StreamId(2), Some(3), vec![completion(tasks[0], true)]);
    answer(&h.wire, StreamId(3), Some(1), vec![completion(tasks[3], true)]);
    let events = h.poll(1);
    let outcomes: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            ConnectorEvent::RemovalResult { task_id, outcome } => Some((*task_id, *outcome)),
            _ => None,
        })
        .collect();
    assert_eq!(
        outcomes,
        [
            (tasks[0], ChatOutcome::Confirmed),
            (tasks[1], ChatOutcome::Rejected),
            (tasks[2], ChatOutcome::Answered),
            (tasks[3], ChatOutcome::Unanswered),
        ]
    );
    // A lost connection leaves the outcome unknown, and nothing is sent again.
    let lost = h
        .connector
        .remove_message(THREAD, SERVER_MESSAGE_ID)
        .unwrap();
    h.wire.take_sent();
    let events = h.poll(120);
    assert!(events.contains(&ConnectorEvent::RemovalResult {
        task_id: lost,
        outcome: ChatOutcome::Unanswered
    }));
    assert!(
        !h.wire
            .take_sent()
            .iter()
            .any(|f| matches!(f, Frame::Data(_)))
    );
    assert!(h.connector.remove_message(THREAD, "").is_err());
    assert!(h.connector.remove_message(0, SERVER_MESSAGE_ID).is_err());
}

#[test]
fn pin_and_unpin_are_one_task_each_answered_by_its_completion() {
    let mut h = harness();
    let tasks: Vec<i64> = [true, false]
        .into_iter()
        .map(|pinned| h.connector.pin_message(THREAD, SERVER_MESSAGE_ID, pinned).unwrap())
        .collect();
    let frames = h.wire.take_sent();
    let sent: Vec<Value> =
        frames.iter().filter(|f| matches!(f, Frame::Data(_))).map(request_json).collect();
    assert_eq!(sent.len(), 2);
    for (request, state) in sent.iter().zip([1, 0]) {
        let batch: Value = serde_json::from_str(request["payload"].as_str().unwrap()).unwrap();
        let task = &batch["tasks"][0];
        assert_eq!(task["label"], "751");
        assert_eq!(task["queue_name"], "set_pinned_message_search");
        assert_eq!(
            serde_json::from_str::<Value>(task["payload"].as_str().unwrap()).unwrap(),
            json!({"thread_key":THREAD,"message_id":SERVER_MESSAGE_ID,"pinned_message_state":state})
        );
    }
    let completion = |id: i64, ok: bool| {
        call("mailboxTaskCompletionApiOnTaskCompletion", vec![int(id), json!(ok)])
    };
    answer(&h.wire, StreamId(0), Some(1), vec![completion(tasks[0], true)]);
    answer(&h.wire, StreamId(1), Some(2), vec![completion(tasks[1], false)]);
    let outcomes: Vec<_> = h
        .poll(1)
        .into_iter()
        .filter_map(|e| match e {
            ConnectorEvent::ManageResult { task_id, outcome, .. } => Some((task_id, outcome)),
            _ => None,
        })
        .collect();
    assert_eq!(outcomes, [(tasks[0], ChatOutcome::Confirmed), (tasks[1], ChatOutcome::Rejected)]);
    assert!(!h.wire.take_sent().iter().any(|f| matches!(f, Frame::Data(_))));
    assert!(h.connector.pin_message(THREAD, "", true).is_err());
    assert!(h.connector.pin_message(0, SERVER_MESSAGE_ID, true).is_err());
}

#[test]
fn a_chat_pin_is_one_task_sent_once_and_takes_an_encrypted_chat() {
    let mut h = harness();
    let pinned = h.connector.set_chat_pinned(THREAD, Some(1_700_000_000_000), false).unwrap();
    let unpinned = h.connector.set_chat_pinned(THREAD + 1, None, true).unwrap();
    let frames = h.wire.take_sent();
    let sent: Vec<Value> =
        frames.iter().filter(|f| matches!(f, Frame::Data(_))).map(request_json).collect();
    assert_eq!(sent.len(), 2);
    for (request, (thread, at)) in sent.iter().zip([(THREAD, Some(1_700_000_000_000i64)), (THREAD + 1, None)]) {
        let batch: Value = serde_json::from_str(request["payload"].as_str().unwrap()).unwrap();
        assert_eq!(batch["tasks"].as_array().unwrap().len(), 1);
        let task = &batch["tasks"][0];
        assert_eq!((task["label"].as_str(), task["queue_name"].as_str()), (Some("158"), Some("pin_thread")));
        let payload: Value = serde_json::from_str(task["payload"].as_str().unwrap()).unwrap();
        assert_eq!(payload["thread_key"], thread);
        assert_eq!(payload["pinned_timestamp"].as_i64(), at);
        assert!(payload["offline_threading_id"].as_str().unwrap().parse::<i64>().unwrap() > 0);
        assert_eq!(payload.as_object().unwrap().len(), 2 + usize::from(at.is_some()));
    }
    // A refusal is told; silence stays silence. Neither is sent again.
    let completion = call("mailboxTaskCompletionApiOnTaskCompletion", vec![int(pinned), json!(false)]);
    answer(&h.wire, StreamId(0), Some(1), vec![completion]);
    let events = h.poll(1);
    assert!(events.contains(&ConnectorEvent::ManageResult {
        task_id: pinned, outcome: ChatOutcome::Rejected, created: None }));
    h.wire.take_sent();
    let events = h.poll(120);
    assert!(events.contains(&ConnectorEvent::ManageResult {
        task_id: unpinned, outcome: ChatOutcome::Unanswered, created: None }));
    assert!(!h.wire.take_sent().iter().any(|f| matches!(f, Frame::Data(_))));
    assert!(h.connector.set_chat_pinned(0, None, false).is_err());
    assert!(h.connector.set_chat_pinned(-1, Some(1), true).is_err());
}

#[test]
fn a_presence_question_is_one_task_and_its_loss_is_no_error() {
    let mut h = harness();
    let answered = h.connector.request_presence(&[PERSON, PERSON + 1]).unwrap();
    let refused = h.connector.request_presence(&[PERSON]).unwrap();
    let silent = h.connector.request_presence(&[PERSON]).unwrap();
    let frames = h.wire.take_sent();
    let sent: Vec<Value> =
        frames.iter().filter(|f| matches!(f, Frame::Data(_))).map(request_json).collect();
    assert_eq!(sent.len(), 3);
    let batch: Value = serde_json::from_str(sent[0]["payload"].as_str().unwrap()).unwrap();
    assert_eq!(batch["tasks"].as_array().unwrap().len(), 1);
    let task = &batch["tasks"][0];
    assert_eq!((task["label"].as_str(), task["queue_name"].as_str()),
        (Some("184"), Some("ls_presence_on_demand_fetch")));
    assert_eq!(serde_json::from_str::<Value>(task["payload"].as_str().unwrap()).unwrap(),
        json!({"contact_ids": [PERSON, PERSON + 1]}));
    let presence = call("deleteThenInsertContactPresence",
        vec![int(PERSON), int(2), int(1), int(2), json!([9]), json!([9])]);
    answer(&h.wire, StreamId(0), Some(1), vec![presence]);
    let completion = call("mailboxTaskCompletionApiOnTaskCompletion", vec![int(refused), json!(false)]);
    answer(&h.wire, StreamId(1), Some(2), vec![completion]);
    let events = h.poll(1);
    assert!(events.contains(&ConnectorEvent::PresenceAnswered { task_id: answered, answered: true }), "{events:?}");
    assert!(events.contains(&ConnectorEvent::PresenceAnswered { task_id: refused, answered: false }));
    // The rows themselves come through like any others.
    assert!(events.iter().any(|event| matches!(event, ConnectorEvent::Records { records, .. }
        if !crate::lightspeed::presence_rows(records).is_empty())));
    h.wire.take_sent();
    let events = h.poll(120);
    assert!(events.contains(&ConnectorEvent::PresenceAnswered { task_id: silent, answered: false }), "{events:?}");
    assert!(!events.iter().any(|event| matches!(event, ConnectorEvent::Error { .. }
        | ConnectorEvent::SendFailed { .. } | ConnectorEvent::ManageResult { .. })), "{events:?}");
    assert!(!h.wire.take_sent().iter().any(|f| matches!(f, Frame::Data(_))), "never asked again by itself");
    assert!(h.connector.request_presence(&[]).is_err());
}

#[test]
fn a_chat_that_cut_over_to_encryption_takes_no_removal_task() {
    let mut h = harness();
    let pending = h
        .connector
        .remove_message(THREAD, SERVER_MESSAGE_ID)
        .unwrap();
    h.wire.take_sent();
    answer(
        &h.wire,
        StreamId(0),
        Some(1),
        vec![
            call("moveThreadToE2EECutoverFolder", vec![int(THREAD)]),
            call(
                "mailboxTaskCompletionApiOnTaskCompletion",
                vec![int(pending), json!(true)],
            ),
        ],
    );
    h.poll(1);
    h.wire.take_sent();
    assert!(
        h.connector
            .remove_message(THREAD, SERVER_MESSAGE_ID)
            .is_err()
    );
    assert!(h.wire.take_sent().is_empty());
}

// ---- person search and chat creation ------------------------------------

const PERSON: i64 = 100_000_000_000_030;

fn search_row(user: i64, name: &str) -> Value {
    call(
        "insertSearchResult",
        row(
            35,
            &[
                (0, json!("syn")),
                (1, json!(user.to_string())),
                (4, int(15)),
                (5, json!(name)),
                (18, json!(true)),
                (23, int(user)),
                (28, json!(true)),
            ],
        ),
    )
}

/// The only task of the next data frame the client sent.
fn sent_task(h: &Harness) -> Value {
    let request = h
        .wire
        .take_sent()
        .iter()
        .find(|f| matches!(f, Frame::Data(_)))
        .map(request_json)
        .unwrap();
    let batch: Value = serde_json::from_str(request["payload"].as_str().unwrap()).unwrap();
    assert_eq!(batch["tasks"].as_array().unwrap().len(), 1);
    batch["tasks"][0].clone()
}

fn task_answer(h: &mut Harness, stream: u16, request_id: u16, calls: Vec<Value>) -> Vec<ConnectorEvent> {
    let s = StreamId(stream);
    h.wire.push(&[
        establish_ok(s),
        Frame::Ack {
            stream: s,
            ack_id: 0,
        },
        data(s, 0, false, &envelope(Some(request_id), calls)),
    ]);
    h.poll(1)
}

#[test]
fn a_search_returns_people_and_keeps_their_rows_out_of_the_records() {
    let mut h = harness();
    let task_id = h.connector.search_people("syn").unwrap();
    let task = sent_task(&h);
    assert_eq!(task["label"], "30");
    assert!(
        task["queue_name"]
            .as_str()
            .unwrap()
            .starts_with(r#"["search_primary","#)
    );
    let events = task_answer(
        &mut h,
        0,
        1,
        vec![
            search_row(PERSON, "Synthetic One"),
            call("insertSearchResult", vec![]),
        ],
    );
    let found = events
        .iter()
        .find_map(|e| match e {
            ConnectorEvent::PeopleFound {
                task_id: id,
                people: Some(people),
            } if *id == task_id => Some(people),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{events:?}"));
    assert_eq!(found.len(), 1);
    assert_eq!((found[0].user_id, found[0].default_e2ee), (PERSON, true));
    assert!(!format!("{events:?}").contains("Synthetic"));
    for event in &events {
        if let ConnectorEvent::Records { records, .. } = event {
            assert!(!format!("{records:?}").contains("insertSearchResult"));
        }
    }
}

#[test]
fn an_unanswered_search_fails() {
    let mut h = harness();
    let task_id = h.connector.search_people("syn").unwrap();
    h.wire.take_sent();
    // The stream never answers: the machine fails it after 5 s.
    let events = h.poll(6);
    assert!(events.contains(&ConnectorEvent::PeopleFound {
        task_id,
        people: None
    }));
    assert!(h.connector.search_people("  ").is_err());
}

#[test]
fn create_chat_outcomes() {
    let completion = |task: i64, success: bool| {
        call(
            "mailboxTaskCompletionApiOnTaskCompletion",
            vec![int(task), json!(success)],
        )
    };
    let cases: [(Vec<Value>, ChatOutcome, Vec<i64>); 4] = [
        (vec![completion(0, true)], ChatOutcome::Confirmed, vec![]),
        (vec![completion(0, false)], ChatOutcome::Rejected, vec![]),
        (
            vec![call("removeTask", vec![int(0)])],
            ChatOutcome::Answered,
            vec![],
        ),
        (
            vec![call(
                "issueNewTask",
                vec![json!("q"), int(777), json!("{}")],
            )],
            ChatOutcome::Answered,
            vec![777],
        ),
    ];
    for (calls, outcome, followups) in cases {
        let mut h = harness();
        let task_id = h.connector.create_thread(PERSON).unwrap();
        assert_eq!(sent_task(&h)["label"], "209");
        let events = task_answer(&mut h, 0, 1, calls);
        assert!(
            events.contains(&ConnectorEvent::ChatRequest {
                task_id,
                outcome,
                followups
            }),
            "{events:?}"
        );
    }
    // The chat's own row is also success, and a wrong request ID is not.
    let mut h = harness();
    let task_id = h.connector.create_encrypted_thread(PERSON).unwrap();
    let task = sent_task(&h);
    assert_eq!(task["label"], "388");
    let payload: Value = serde_json::from_str(task["payload"].as_str().unwrap()).unwrap();
    assert_eq!(payload["wa_jid"], PERSON);
    assert_eq!(payload["offline_thread_key"].to_string(), task["queue_name"].as_str().unwrap());
    let events = task_answer(&mut h, 0, 1, vec![thread_call(PERSON, 15, "Synthetic One")]);
    assert!(events.contains(&ConnectorEvent::ChatRequest {
        task_id,
        outcome: ChatOutcome::Confirmed,
        followups: vec![]
    }));
    let mut h = harness();
    let task_id = h.connector.create_thread(PERSON).unwrap();
    h.wire.take_sent();
    let events = task_answer(&mut h, 0, 9, vec![completion(0, true)]);
    assert!(events.contains(&ConnectorEvent::ChatRequest {
        task_id,
        outcome: ChatOutcome::Unanswered,
        followups: vec![]
    }));
}

// ---- older history -------------------------------------------------------

fn payload_of(task: &Value) -> Value {
    serde_json::from_str(task["payload"].as_str().unwrap()).unwrap()
}

#[test]
fn older_messages_are_asked_for_once_and_answered_with_records() {
    let mut h = harness();
    let task_id = h
        .connector
        .fetch_older_messages(THREAD, 1_700_000_000_500, SERVER_MESSAGE_ID)
        .unwrap();
    let task = sent_task(&h);
    assert_eq!(task["label"], "228");
    assert_eq!(task["queue_name"], format!("mrq.{THREAD}"));
    assert_eq!(
        payload_of(&task),
        json!({"thread_key": THREAD, "direction": 0,
            "reference_timestamp_ms": 1_700_000_000_500_i64,
            "reference_message_id": SERVER_MESSAGE_ID, "sync_group": 1, "cursor": ""})
    );
    let events = task_answer(
        &mut h,
        0,
        1,
        vec![call(
            "updateExistingMessageRange",
            vec![int(THREAD), int(1_700_000_000_500), json!(true), json!(false)],
        )],
    );
    let limit = |e: &ConnectorEvent| {
        matches!(e, ConnectorEvent::Records { records, .. }
            if matches!(records[..], [Record::MessageRangeLimit(_)]))
    };
    let records = events.iter().position(limit).unwrap();
    let answer = events
        .iter()
        .position(|e| {
            *e == ConnectorEvent::HistoryAnswered {
                task_id,
                accepted: true,
            }
        })
        .unwrap();
    assert!(records < answer);
}

#[test]
fn a_refused_or_lost_history_request_is_reported() {
    let mut h = harness();
    let task_id = h
        .connector
        .fetch_older_messages(THREAD, 5, SERVER_MESSAGE_ID)
        .unwrap();
    h.wire.take_sent();
    let events = task_answer(
        &mut h,
        0,
        1,
        vec![call(
            "mailboxTaskCompletionApiOnTaskCompletion",
            vec![int(task_id), json!(false)],
        )],
    );
    let refused = |task_id| ConnectorEvent::HistoryAnswered {
        task_id,
        accepted: false,
    };
    assert!(events.contains(&refused(task_id)));

    let mut h = harness();
    let task_id = h.connector.fetch_older_threads(1, 0, THREAD, 5).unwrap();
    h.wire.take_sent();
    assert!(h.poll(6).contains(&refused(task_id)));
}

#[test]
fn older_threads_continue_from_the_loaded_range() {
    let mut h = harness();
    h.connector
        .fetch_older_threads(95, -1, THREAD, 1_700_000_000_000)
        .unwrap();
    let task = sent_task(&h);
    assert_eq!((&task["label"], &task["queue_name"]), (&json!("145"), &json!("trq")));
    let payload = payload_of(&task);
    assert_eq!(payload["parent_thread_key"], -1);
    assert_eq!(payload["reference_thread_key"], THREAD);
    assert_eq!(payload["reference_activity_timestamp"], 1_700_000_000_000_i64);
    assert_eq!((&payload["sync_group"], &payload["is_after"]), (&json!(95), &json!(0)));
}

#[test]
fn history_is_not_asked_for_without_a_reference_or_a_plain_chat() {
    let mut h = harness();
    assert!(h.connector.fetch_older_messages(THREAD, 5, "").is_err());
    assert!(h.connector.fetch_older_messages(THREAD, 0, "m").is_err());
    assert!(h.connector.fetch_older_messages(-3, 5, "m").is_err());
    assert!(h.wire.take_sent().iter().all(|f| !matches!(f, Frame::Data(_))));
}

#[test]
fn connector_manage_requests_send_one_task_and_report_the_answer() {
    const GROUP: i64 = 300_000_000_000_001;
    type Send = fn(&mut Connector) -> Result<i64, ConnectorError>;
    let sends: [(&str, Send); 6] = [
        ("32", |c| c.rename_thread(GROUP, "Synthetic", false)),
        ("23", |c| c.add_participants(GROUP, &[PERSON])),
        ("140", |c| c.remove_participant(GROUP, PERSON)),
        ("146", |c| c.delete_thread(GROUP)),
        ("144", |c| c.mute_thread(GROUP, -1)),
        ("427", |c| c.reset_thread_invite_link(GROUP)),
    ];
    let completion = |success: bool| {
        call(
            "mailboxTaskCompletionApiOnTaskCompletion",
            vec![int(0), json!(success)],
        )
    };
    for (label, send) in sends {
        for (calls, outcome) in [
            (vec![completion(true)], ChatOutcome::Confirmed),
            (vec![completion(false)], ChatOutcome::Rejected),
            (
                vec![call("removeTask", vec![int(0)])],
                ChatOutcome::Dequeued,
            ),
        ] {
            let mut h = harness();
            let task_id = send(&mut h.connector).unwrap();
            assert_eq!(sent_task(&h)["label"], label);
            let events = task_answer(&mut h, 0, 1, calls);
            assert!(
                events.contains(&ConnectorEvent::ManageResult {
                    task_id,
                    outcome,
                    created: None
                }),
                "{label} {events:?}"
            );
        }
        // An answer for another request says nothing about this one.
        let mut h = harness();
        let task_id = send(&mut h.connector).unwrap();
        h.wire.take_sent();
        let events = task_answer(&mut h, 0, 9, vec![completion(true)]);
        assert!(events.contains(&ConnectorEvent::ManageResult {
            task_id,
            outcome: ChatOutcome::Unanswered,
            created: None
        }));
    }
}

#[test]
fn connector_manage_requests_refuse_encrypted_threads_and_bad_input() {
    const GROUP: i64 = 300_000_000_000_001;
    let mut h = harness();
    h.connector.create_thread(PERSON).unwrap();
    task_answer(
        &mut h,
        0,
        1,
        vec![thread_call(GROUP, 16, "Synthetic encrypted")],
    );
    h.wire.take_sent();
    assert!(h.connector.rename_thread(GROUP, "x", false).is_err());
    assert!(h.connector.set_thread_image(GROUP, 7, false).is_err());
    assert!(h.connector.add_participants(GROUP, &[PERSON]).is_err());
    assert!(h.connector.remove_participant(GROUP, PERSON).is_err());
    assert!(h.connector.delete_thread(GROUP).is_err());
    assert!(h.connector.mute_thread(GROUP, 0).is_err());
    assert!(h.connector.reset_thread_invite_link(GROUP).is_err());
    assert!(h.connector.reset_thread_invite_link(0).is_err());
    assert!(h.connector.rename_thread(1, " ", false).is_err());
    assert!(h.connector.create_group(&[PERSON]).is_err());
    assert!(h.wire.take_sent().is_empty());
    // A caller that knows the chat is encrypted may only rename it and set its photo.
    assert!(h.connector.rename_thread(0, "x", true).is_err());
    assert!(h.connector.rename_thread(GROUP, " ", true).is_err());
    assert!(h.connector.set_nickname(GROUP, PERSON, "x", false).is_err());
    assert!(h.connector.set_quick_emoji(GROUP, "x", false).is_err());
    assert!(h.connector.set_thread_theme(GROUP, 1, false).is_err());
    assert!(h.connector.pin_message(GROUP, "mid.synthetic", true).is_err());
    assert!(h.wire.take_sent().is_empty());
    h.connector.rename_thread(GROUP, "Synthetic", true).unwrap();
    assert_eq!(sent_task(&h)["label"], "32");
    h.wire.take_sent();
    h.connector.set_thread_image(GROUP, 7, true).unwrap();
    assert_eq!(sent_task(&h)["label"], "37");
    h.wire.take_sent();
    // The settings and archive go the same way, but a card never does.
    assert!(h.connector.share_contact(GROUP, PERSON).is_err());
    assert!(h.connector.archive_thread(GROUP, false).is_err());
    assert!(h.wire.take_sent().is_empty());
    let mut sent = |label: &str, task: &dyn Fn(&mut Connector)| {
        task(&mut h.connector);
        assert_eq!(sent_task(&h)["label"], label);
        h.wire.take_sent();
    };
    sent("44", &|c| drop(c.set_nickname(GROUP, PERSON, "x", true).unwrap()));
    sent("100003", &|c| drop(c.set_quick_emoji(GROUP, "\u{1f44d}", true).unwrap()));
    sent("43", &|c| drop(c.set_thread_theme(GROUP, 1, true).unwrap()));
    sent("146", &|c| drop(c.archive_thread(GROUP, true).unwrap()));
    sent("242", &|c| drop(c.unarchive_thread(GROUP, true).unwrap()));
}

#[test]
fn connector_create_group_reports_the_real_thread_key() {
    let mut h = harness();
    let (task_id, temporary) = h.connector.create_group(&[PERSON, PERSON + 1]).unwrap();
    let task = sent_task(&h);
    assert_eq!(task["label"], "130");
    assert_eq!(task["queue_name"], temporary.to_string());
    let payload: Value = serde_json::from_str(task["payload"].as_str().unwrap()).unwrap();
    assert_eq!(payload["send_payload"]["thread_id"], temporary);
    assert_ne!(payload["send_payload"]["otid"], temporary.to_string());
    let events = task_answer(
        &mut h,
        0,
        1,
        vec![call(
            "replaceOptimisticThread",
            vec![int(temporary), int(555)],
        )],
    );
    assert!(
        events.contains(&ConnectorEvent::ManageResult {
            task_id,
            outcome: ChatOutcome::Confirmed,
            created: Some(555)
        }),
        "{events:?}"
    );
    assert!(!format!("{events:?}").contains("555"));
}

fn block_row(contact: i64, action: i64, success: bool) -> Value {
    call(
        "resetUserBlockStatus",
        vec![int(contact), int(action), json!(success)],
    )
}

fn manage_result(events: &[ConnectorEvent], task_id: i64, outcome: ChatOutcome) -> bool {
    events.contains(&ConnectorEvent::ManageResult {
        task_id,
        outcome,
        created: None,
    })
}

#[test]
fn connector_accept_uses_the_encrypted_sync_group_for_encrypted_threads() {
    const GROUP: i64 = 300_000_000_000_001;
    for (caller, group) in [(false, 1), (true, 95)] {
        let mut h = harness();
        let task_id = h.connector.accept_request(GROUP, caller).unwrap();
        let task = sent_task(&h);
        assert_eq!(task["label"], "66");
        assert_eq!(task["queue_name"], "message_request");
        let payload = payload_of(&task);
        assert_eq!(payload["thread_key"], GROUP);
        assert_eq!(payload["sync_group"], group);
        assert!(payload["ig_folder"].is_null());
        let events = task_answer(
            &mut h,
            0,
            1,
            vec![call(
                "mailboxTaskCompletionApiOnTaskCompletion",
                vec![int(0), json!(true)],
            )],
        );
        assert!(manage_result(&events, task_id, ChatOutcome::Confirmed));
    }
    // A thread this connection saw as encrypted is accepted as one.
    let mut h = harness();
    h.connector.create_thread(PERSON).unwrap();
    task_answer(
        &mut h,
        0,
        1,
        vec![thread_call(GROUP, 16, "Synthetic encrypted")],
    );
    h.wire.take_sent();
    h.connector.accept_request(GROUP, false).unwrap();
    assert_eq!(payload_of(&sent_task(&h))["sync_group"], 95);
}

#[test]
fn connector_block_is_confirmed_only_by_a_successful_row_for_that_contact() {
    let completion = call(
        "mailboxTaskCompletionApiOnTaskCompletion",
        vec![int(0), json!(true)],
    );
    for (block, action) in [(true, 1), (false, 0)] {
        for (calls, outcome) in [
            (
                vec![block_row(PERSON, action, true)],
                ChatOutcome::Confirmed,
            ),
            (
                vec![block_row(PERSON, action, false)],
                ChatOutcome::Rejected,
            ),
            (vec![completion.clone()], ChatOutcome::Answered),
            (
                vec![block_row(PERSON + 1, action, true)],
                ChatOutcome::Answered,
            ),
            (
                vec![block_row(PERSON, 1 - action, true)],
                ChatOutcome::Answered,
            ),
            (
                vec![call(
                    "mailboxTaskCompletionApiOnTaskCompletion",
                    vec![int(0), json!(false)],
                )],
                ChatOutcome::Rejected,
            ),
        ] {
            let mut h = harness();
            let task_id = h.connector.set_user_block(PERSON, block).unwrap();
            let task = sent_task(&h);
            assert_eq!(task["label"], "334");
            assert_eq!(task["queue_name"], "native_sync_block");
            let payload = payload_of(&task);
            assert_eq!(payload["blockee_id"], PERSON);
            assert_eq!(payload["user_block_action"], action);
            assert_eq!(payload["is_messenger_note_block"], false);
            assert_eq!(payload["request_id"].as_str().unwrap().len(), 36);
            let events = task_answer(&mut h, 0, 1, calls);
            assert!(manage_result(&events, task_id, outcome), "{events:?}");
        }
    }
}

#[test]
fn connector_restriction_is_confirmed_by_its_own_task_and_never_resent() {
    let completion = |success: bool| {
        call("mailboxTaskCompletionApiOnTaskCompletion", vec![int(0), json!(success)])
    };
    for (restrict, action) in [(true, 0), (false, 1)] {
        for (calls, outcome) in [
            (vec![completion(true)], ChatOutcome::Confirmed),
            (vec![completion(false)], ChatOutcome::Rejected),
            (vec![], ChatOutcome::Answered),
            // A block's row says nothing of a restriction.
            (vec![block_row(PERSON, action, true)], ChatOutcome::Answered),
        ] {
            let mut h = harness();
            let task_id = h.connector.set_user_restriction(PERSON, restrict).unwrap();
            let task = sent_task(&h);
            assert_eq!(task["label"], "367");
            assert_eq!(task["queue_name"], "messenger_restrict");
            let payload = payload_of(&task);
            assert_eq!(payload["restrictee_id"], PERSON);
            assert_eq!(payload["messenger_restrict_action"], action);
            assert_eq!(payload["request_id"].as_str().unwrap().len(), 36);
            assert!(payload.get("sync_group").is_none());
            h.wire.take_sent();
            let events = task_answer(&mut h, 0, 1, calls);
            assert!(manage_result(&events, task_id, outcome), "{outcome:?} {events:?}");
        }
    }
    // An answer for another request, or none, settles nothing and nothing is sent again.
    for lost in [true, false] {
        let mut h = harness();
        let task_id = h.connector.set_user_restriction(PERSON, true).unwrap();
        h.wire.take_sent();
        let events = if lost {
            h.wire.close_with(None);
            let mut events = h.poll(1);
            events.extend(h.poll(600));
            events
        } else {
            task_answer(&mut h, 0, 9, vec![completion(true)])
        };
        assert!(manage_result(&events, task_id, ChatOutcome::Unanswered));
        h.poll(600);
        assert!(h.wire.take_sent().iter().all(|f| !matches!(f, Frame::Data(_))));
    }
}

#[test]
fn connector_block_and_accept_are_unanswered_after_a_disconnect_and_never_resent() {
    for (block, lost) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut h = harness();
        let task_id = if block {
            h.connector.set_user_block(PERSON, true).unwrap()
        } else {
            h.connector.accept_request(PERSON, false).unwrap()
        };
        h.wire.take_sent();
        let events = if lost {
            h.wire.close_with(None);
            let mut events = h.poll(1);
            events.extend(h.poll(600));
            events
        } else {
            // An answer for another request says nothing about this one.
            task_answer(&mut h, 0, 9, vec![block_row(PERSON, 1, true)])
        };
        assert!(manage_result(&events, task_id, ChatOutcome::Unanswered));
        h.poll(600);
        assert!(
            h.wire
                .take_sent()
                .iter()
                .all(|f| !matches!(f, Frame::Data(_)))
        );
    }
}

fn hit_call(query: &str, thread: i64, id: &str) -> Value {
    call(
        "insertMessageSearchResult",
        row(
            13,
            &[
                (0, json!(query)),
                (1, int(0)),
                (2, int(thread)),
                (5, json!("Synthetic Sender")),
                (6, json!(id)),
                (7, int(1_700_000_000_000)),
                (8, json!("a synthetic snippet")),
            ],
        ),
    )
}

fn search_status(query: &str, thread: i64, more: bool, cursor: &str) -> Value {
    call(
        "updateMessageSearchQueryStatus",
        vec![
            json!(query),
            int(2),
            int(1),
            json!(more),
            json!(cursor),
            int(thread),
        ],
    )
}

fn found_page(
    events: &[ConnectorEvent],
    task: i64,
) -> Option<Option<crate::lightspeed::MessageSearchPage>> {
    events.iter().find_map(|event| match event {
        ConnectorEvent::MessagesFound { task_id, page } if *task_id == task => Some(page.clone()),
        _ => None,
    })
}

#[test]
fn a_message_search_sends_the_task_and_keeps_its_rows_out_of_the_records() {
    let mut h = harness();
    let task_id = h
        .connector
        .search_messages(Some(THREAD), "synthetic", None)
        .unwrap();
    let data: Vec<_> = h
        .wire
        .take_sent()
        .into_iter()
        .filter(|frame| matches!(frame, Frame::Data(_)))
        .collect();
    assert_eq!(data.len(), 1, "one request and nothing else");
    let body = request_json(&data[0]);
    let payload: Value = serde_json::from_str(body["payload"].as_str().unwrap()).unwrap();
    let tasks = payload["tasks"].as_array().unwrap();
    assert_eq!(tasks.len(), 1);
    assert_eq!(tasks[0]["label"], "107");
    assert_eq!(tasks[0]["queue_name"], "message_search");
    // Exact bytes: key order and integer types.
    assert_eq!(
        tasks[0]["payload"].as_str().unwrap(),
        format!(
            r#"{{"query":"synthetic","type":2,"thread_key":{THREAD},"next_page_cursor":null}}"#
        )
    );
    let events = task_answer(
        &mut h,
        0,
        1,
        vec![
            hit_call("synthetic", THREAD, "mid.synthetic.1"),
            hit_call("synthetic", THREAD + 1, "mid.synthetic.2"),
            hit_call("other", THREAD, "mid.synthetic.3"),
            call("insertMessageSearchResult", vec![]),
            search_status("synthetic", THREAD, true, "next-page"),
        ],
    );
    let page = found_page(&events, task_id).unwrap().unwrap();
    assert_eq!(page.hits.len(), 1);
    assert_eq!(page.hits[0].message_id, "mid.synthetic.1");
    assert_eq!(page.next_cursor.as_deref(), Some("next-page"));
    assert_eq!((page.unreadable, page.unrelated), (1, 2));
    for event in &events {
        if let ConnectorEvent::Records { records, .. } = event {
            assert!(!format!("{records:?}").contains("MessageSearch"));
        }
    }
    assert!(!format!("{events:?}").contains("synthetic"));
}

#[test]
fn the_next_page_carries_its_cursor_and_a_refusal_or_silence_has_no_page() {
    let mut h = harness();
    let task_id = h
        .connector
        .search_messages(Some(THREAD), "synthetic", Some("next-page"))
        .unwrap();
    assert_eq!(
        sent_task(&h)["payload"].as_str().unwrap(),
        format!(
            r#"{{"query":"synthetic","type":2,"thread_key":{THREAD},"next_page_cursor":"next-page"}}"#
        )
    );
    let refused = call(
        "mailboxTaskCompletionApiOnTaskCompletion",
        vec![int(task_id), json!(false)],
    );
    let events = task_answer(&mut h, 0, 1, vec![refused]);
    assert_eq!(found_page(&events, task_id), Some(None));

    let mut h = harness();
    let task_id = h
        .connector
        .search_messages(Some(THREAD), "synthetic", None)
        .unwrap();
    // The stream never answers: the machine fails it after 5 s.
    let events = h.poll(6);
    assert_eq!(found_page(&events, task_id), Some(None));
    assert!(
        h.connector
            .search_messages(Some(THREAD), "a", None)
            .is_err()
    );
}

// ---- a chat's attachments from the server --------------------------------

/// An `insertBlobAttachment` row: thread at 27, time at 31, message at 32.
fn blob_call(thread: i64, id: &str, at: i64) -> Value {
    call(
        "insertBlobAttachment",
        row(
            35,
            &[
                (0, json!("synthetic.jpg")),
                (8, json!("https://example.fbcdn.net/synthetic-preview.jpg")),
                (27, int(thread)),
                (31, int(at)),
                (32, json!(id)),
                (34, json!("5000000000000001")),
            ],
        ),
    )
}

fn media_page(
    events: &[ConnectorEvent],
    task: i64,
) -> Option<Option<crate::lightspeed::ThreadMediaPage>> {
    events.iter().find_map(|event| match event {
        ConnectorEvent::MediaFound { task_id, page } if *task_id == task => Some(page.clone()),
        _ => None,
    })
}

#[test]
fn an_attachment_answer_gives_this_chats_rows_and_no_records_at_all() {
    let mut h = harness();
    let task_id = h
        .connector
        .fetch_thread_attachments(THREAD, MediaGroup::Media, None)
        .unwrap();
    let task = sent_task(&h);
    assert_eq!((task["label"].as_str(), task["queue_name"].as_str()), (Some("105"), Some("arq")));
    assert_eq!(
        task["payload"].as_str().unwrap(),
        format!(
            r#"{{"thread_key":{THREAD},"media_group":0,"max_timestamp_ms":9999999999999,"cursor":"","sync_group":1,"last_loaded_message_id":null}}"#
        )
    );
    let events = task_answer(
        &mut h,
        0,
        1,
        vec![
            // Rows a sync would apply. None of them may leave as records.
            thread_call(THREAD, 1, "Synthetic"),
            message_call(THREAD, "mid.synthetic.message", "synthetic text"),
            blob_call(THREAD, "mid.synthetic.1", 1_700_000_000_000),
            blob_call(THREAD + 1, "mid.synthetic.2", 1_700_000_000_000),
            // A time that is not in milliseconds is no time.
            blob_call(THREAD, "mid.synthetic.3", 5),
            call("insertBlobAttachment", vec![]),
            call("syntheticRangeProcedure", vec![int(THREAD)]),
        ],
    );
    assert!(
        !events.iter().any(|e| matches!(e, ConnectorEvent::Records { .. })),
        "{events:?}"
    );
    let page = media_page(&events, task_id).unwrap().unwrap();
    assert_eq!(
        page.rows.iter().map(|r| (r.message_id.as_str(), r.timestamp_ms)).collect::<Vec<_>>(),
        [("mid.synthetic.1", Some(1_700_000_000_000)), ("mid.synthetic.3", None)]
    );
    assert_eq!((page.other_chat, page.unreadable), (1, 1));
    assert_eq!(
        page.procedures,
        [
            "deleteThenInsertThread",
            "insertBlobAttachment",
            "syntheticRangeProcedure",
            "upsertMessage"
        ]
    );
    let shown = format!("{events:?}");
    assert!(!shown.contains("synthetic") && !shown.contains("fbcdn"), "{shown}");

    // An answer in which every row can be read, so nothing but the routing keeps them out.
    let mut h = harness();
    let task_id = h
        .connector
        .fetch_thread_attachments(THREAD, MediaGroup::Media, None)
        .unwrap();
    let events = task_answer(
        &mut h,
        0,
        1,
        vec![
            thread_call(THREAD, 1, "Synthetic"),
            message_call(THREAD, "mid.synthetic.message", "synthetic text"),
            blob_call(THREAD, "mid.synthetic.1", 1_700_000_000_000),
        ],
    );
    assert!(media_page(&events, task_id).unwrap().is_some());
    assert_eq!(events.len(), 1, "{events:?}");
}

#[test]
fn an_attachment_answer_that_is_not_this_request_or_says_no_has_no_page() {
    // Another request's answer on the stream says nothing, and applies nothing.
    let mut h = harness();
    let task_id = h
        .connector
        .fetch_thread_attachments(THREAD, MediaGroup::Files, Some((1_700_000_000_000, "mid.a")))
        .unwrap();
    assert_eq!(payload_of(&sent_task(&h))["last_loaded_message_id"], "mid.a");
    let events = task_answer(&mut h, 0, 9, vec![message_call(THREAD, "mid.synthetic", "x")]);
    assert_eq!(media_page(&events, task_id), Some(None));
    assert!(!events.iter().any(|e| matches!(e, ConnectorEvent::Records { .. })));

    let mut h = harness();
    let task_id = h
        .connector
        .fetch_thread_attachments(THREAD, MediaGroup::Links, None)
        .unwrap();
    let refused = call(
        "mailboxTaskCompletionApiOnTaskCompletion",
        vec![int(task_id), json!(false)],
    );
    let events = task_answer(&mut h, 0, 1, vec![refused, blob_call(THREAD, "mid.a", 1_700_000_000_000)]);
    assert_eq!(media_page(&events, task_id), Some(None));

    let mut h = harness();
    let task_id = h
        .connector
        .fetch_thread_attachments(THREAD, MediaGroup::Media, None)
        .unwrap();
    // Never answered: it fails, once.
    let events = h.poll(6);
    assert_eq!(media_page(&events, task_id), Some(None));
}

/// The recorder sees each answer with the request it answered, and the events stay the same.
#[cfg(feature = "shape-recorder")]
#[test]
fn the_shape_of_each_answer_is_counted_under_its_request() {
    use crate::lightspeed::shape;
    let mut h = harness();
    h.connector.request_presence(&[100_000_000_000_002]).unwrap();
    h.connector.request_presence(&[100_000_000_000_002]).unwrap();
    answer(&h.wire, StreamId(0), Some(1), vec![call("shapeProbePresence", vec![int(7)])]);
    h.poll(1);
    let stream = StreamId(1);
    h.wire.push(&[establish_ok(stream), Frame::Ack { stream, ack_id: 0 }, data(stream, 0, false, b"not an answer")]);
    let events = h.poll(2);
    assert!(events.iter().any(|e| matches!(e, ConnectorEvent::Error { .. })), "{events:?}");
    let written = shape::table().render();
    assert!(written.contains("entry\tpresence\tshapeProbePresence\t1\tunknown\t1\n"), "{written}");
    assert!(written.contains("unreadable\tpresence\tenvelope\tInvalidJson\t<=128\t"), "{written}");
    assert!(!written.contains("not an answer"));
}

#[test]
fn a_message_tried_again_keeps_its_id_and_the_next_gets_its_own() {
    let mut h = harness();
    h.connector.name_next(Some(77));
    assert_eq!(h.connector.send_text(THREAD, "again").unwrap(), 77);
    assert_ne!(h.connector.send_text(THREAD, "another").unwrap(), 77);
}
