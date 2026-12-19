//! An in-process stand-in for the E2EE server, for offline session tests.
//!
//! It speaks the real wire format end to end: framing, the Noise responder
//! (from `handshake::testing`), encrypted binary nodes. Its certificate
//! chain is signed with real XEdDSA under a root key the test controls, and
//! it answers the setup IQs the way the notes describe. Everything the
//! client sends after the handshake is recorded.

use crate::{
    frame::{FrameDecoder, FrameEncoder, connection_header},
    handshake::testing::TestResponder,
    jid::{DEFAULT_USER_SERVER, Jid},
    node::{self, Limits, Node},
    noise::{KeyPair as NoiseKeyPair, TransportCipher},
    tokens::DICT_VERSION,
    verifier::testing::signed_chain,
};
use messenger_protocol::connector::{Transport, TransportError};
use messenger_signal::KeyPair;
use rand::rngs::OsRng;
use std::{
    cell::RefCell,
    collections::VecDeque,
    rc::Rc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// What a prekey-upload IQ carried.
#[derive(Debug, Clone)]
pub struct UploadedKeys {
    pub registration_id: u32,
    pub identity: [u8; 32],
    pub one_time: Vec<(u32, [u8; 32])>,
    pub signed_id: u32,
    pub signed_public: [u8; 32],
    pub signed_signature: Vec<u8>,
}

fn id3(bytes: &[u8]) -> u32 {
    assert_eq!(bytes.len(), 3);
    u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]])
}

fn bytes_of(node: &Node, tag: &str) -> Vec<u8> {
    node.child(tag)
        .unwrap_or_else(|| panic!("<{tag}> missing"))
        .content_bytes()
        .unwrap()
        .to_vec()
}

pub fn parse_upload(iq: &Node) -> UploadedKeys {
    let skey = iq.child("skey").unwrap();
    UploadedKeys {
        registration_id: u32::from_be_bytes(bytes_of(iq, "registration").try_into().unwrap()),
        identity: bytes_of(iq, "identity").try_into().unwrap(),
        one_time: iq
            .child("list")
            .unwrap()
            .children()
            .iter()
            .map(|key| {
                (
                    id3(&bytes_of(key, "id")),
                    bytes_of(key, "value").try_into().unwrap(),
                )
            })
            .collect(),
        signed_id: id3(&bytes_of(skey, "id")),
        signed_public: bytes_of(skey, "value").try_into().unwrap(),
        signed_signature: bytes_of(skey, "signature"),
    }
}

pub struct FakeServer {
    /// The root key that signs the chain; pass its public half to the client.
    pub root: KeyPair,
    responder: Option<TestResponder>,
    transport: Option<TransportCipher>,
    decoder: FrameDecoder,
    header_seen: bool,
    stage: Stage,
    outbox: VecDeque<Vec<u8>>,
    /// Every node the client sent after the handshake, in order.
    pub received: Vec<Node>,
    pub client_payload: Vec<u8>,
    /// Number of one-time prekeys the server claims to hold.
    pub prekey_count: u32,
    /// Sent instead of `<success>` when set.
    pub auth_reply: Option<Node>,
    pub answer_keepalive: bool,
    pub answer_count: bool,
    pub answer_remove: Option<bool>,
    /// When set, the number of sessions in this store's persisted state is
    /// recorded each time a receipt or ack arrives: it proves the state was
    /// stored before the answer was sent.
    pub store_probe: Option<crate::device::MemoryStateStore>,
    pub sessions_at_answer: Vec<usize>,
    /// Answer prekey uploads with an error carrying this code.
    pub upload_error: Option<u32>,
    pub uploads: Vec<UploadedKeys>,
    /// `Some(code)` once the server has closed the socket.
    pub closed: Option<Option<u16>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    AwaitHello,
    AwaitFinish,
    Open,
}

impl FakeServer {
    pub fn new() -> Self {
        let root = KeyPair::generate(&mut OsRng);
        let intermediate = KeyPair::generate(&mut OsRng);
        Self::with_keys(root, &intermediate)
    }

    /// A server whose chain is signed by `chain_signer` but which the client
    /// may be told to trust under a different root.
    pub fn with_keys(root: KeyPair, intermediate: &KeyPair) -> Self {
        let header = connection_header(DICT_VERSION);
        let statik = NoiseKeyPair::from_secret([4; 32]);
        let chain = signed_chain(&root, intermediate, statik.public(), unix_now());
        let responder = TestResponder::with_chain(
            &header,
            NoiseKeyPair::from_secret([3; 32]),
            statik,
            chain,
        );
        Self {
            root,
            responder: Some(responder),
            transport: None,
            decoder: FrameDecoder::default(),
            header_seen: false,
            stage: Stage::AwaitHello,
            outbox: VecDeque::new(),
            received: Vec::new(),
            client_payload: Vec::new(),
            prekey_count: 0,
            auth_reply: None,
            answer_keepalive: true,
            answer_count: true,
            answer_remove: Some(true),
            upload_error: None,
            store_probe: None,
            sessions_at_answer: Vec::new(),
            uploads: Vec::new(),
            closed: None,
        }
    }

    pub fn root_public(&self) -> [u8; 32] {
        *self.root.public().raw()
    }

    fn raw_frame(payload: &[u8]) -> Vec<u8> {
        FrameEncoder::new([0; 4]).encode(payload).unwrap()[4..].to_vec()
    }

    /// Queues one node for the client, encrypted and framed.
    pub fn push_node(&mut self, node: &Node) {
        let stanza = node::encode(node).unwrap();
        let ciphertext = self.transport.as_mut().unwrap().encrypt(&stanza).unwrap();
        self.outbox.push_back(Self::raw_frame(&ciphertext));
    }

    fn reply_iq(&mut self, request: &Node, children: Vec<Node>) {
        let mut reply = Node::new("iq")
            .with_attr("type", "result")
            .with_attr("from", Jid::server_only(DEFAULT_USER_SERVER));
        if let Some(id) = request.attr("id") {
            reply = reply.with_attr("id", id.clone());
        }
        if !children.is_empty() {
            reply = reply.with_children(children);
        }
        self.push_node(&reply);
    }

    fn on_node(&mut self, node: Node) {
        let xmlns = node.attr_string("xmlns").unwrap_or_default();
        let kind = node.attr_string("type").unwrap_or_default();
        if node.tag == "iq" {
            match (xmlns.as_str(), kind.as_str()) {
                ("encrypt", "get") if node.child("count").is_some() => {
                    if self.answer_count {
                        let count = Node::new("count")
                            .with_attr("value", self.prekey_count.to_string());
                        self.reply_iq(&node, vec![count]);
                    }
                }
                ("encrypt", "set") => {
                    let upload = parse_upload(&node);
                    if let Some(code) = self.upload_error {
                        let mut reply = Node::new("iq").with_attr("type", "error").with_children(
                            vec![Node::new("error").with_attr("code", code.to_string())],
                        );
                        if let Some(id) = node.attr("id") {
                            reply = reply.with_attr("id", id.clone());
                        }
                        self.push_node(&reply);
                    } else {
                        self.prekey_count += upload.one_time.len() as u32;
                        self.uploads.push(upload);
                        self.reply_iq(&node, vec![]);
                    }
                }
                ("passive", "set") => self.reply_iq(&node, vec![]),
                ("w:p", "get") if self.answer_keepalive => self.reply_iq(&node, vec![]),
                ("fbid:devices", "set") => match self.answer_remove {
                    Some(true) => self.reply_iq(&node, vec![]),
                    Some(false) => {
                        let mut reply = Node::new("iq")
                            .with_attr("type", "error")
                            .with_children(vec![Node::new("error").with_attr("code", "403")]);
                        if let Some(id) = node.attr("id") {
                            reply = reply.with_attr("id", id.clone());
                        }
                        self.push_node(&reply);
                    }
                    None => {}
                },
                _ => {}
            }
        }
        if matches!(node.tag.as_str(), "receipt" | "ack")
            && let Some(probe) = &self.store_probe
        {
            let sessions = probe
                .load_state()
                .ok()
                .flatten()
                .map_or(0, |state| state.session_count());
            self.sessions_at_answer.push(sessions);
        }
        self.received.push(node);
    }

    /// Takes one websocket message from the client.
    pub fn handle_client_message(&mut self, mut wire: &[u8]) {
        if !self.header_seen {
            assert_eq!(&wire[..4], &connection_header(DICT_VERSION));
            self.header_seen = true;
            wire = &wire[4..];
        }
        self.decoder.push(wire).unwrap();
        while let Some(frame) = self.decoder.next_frame().unwrap() {
            match self.stage {
                Stage::AwaitHello => {
                    let hello = self
                        .responder
                        .as_mut()
                        .unwrap()
                        .handle_client_hello(&frame)
                        .unwrap();
                    self.outbox.push_back(Self::raw_frame(&hello));
                    self.stage = Stage::AwaitFinish;
                }
                Stage::AwaitFinish => {
                    let done = self
                        .responder
                        .take()
                        .unwrap()
                        .handle_client_finish(&frame)
                        .unwrap();
                    self.client_payload = done.client_payload;
                    self.transport = Some(done.transport);
                    self.stage = Stage::Open;
                    let reply = self
                        .auth_reply
                        .take()
                        .unwrap_or_else(|| Node::new("success").with_attr("t", "1700000000"));
                    self.push_node(&reply);
                }
                Stage::Open => {
                    let plain = self.transport.as_mut().unwrap().decrypt(&frame).unwrap();
                    let node = node::decode(&plain, &Limits::default()).unwrap();
                    self.on_node(node);
                }
            }
        }
    }

    pub fn received_tagged(&self, tag: &str) -> Vec<&Node> {
        self.received.iter().filter(|n| n.tag == tag).collect()
    }

    pub fn received_iqs(&self, xmlns: &str) -> Vec<&Node> {
        self.received
            .iter()
            .filter(|n| n.tag == "iq" && n.attr_string("xmlns").as_deref() == Some(xmlns))
            .collect()
    }

    pub fn close(&mut self, code: Option<u16>) {
        self.closed = Some(code);
    }
}

/// The client's side of the in-process socket.
#[derive(Clone)]
pub struct FakeSocket {
    pub server: Rc<RefCell<FakeServer>>,
    pub sent: Rc<RefCell<u32>>,
}

impl FakeSocket {
    pub fn new(server: FakeServer) -> Self {
        Self {
            server: Rc::new(RefCell::new(server)),
            sent: Rc::new(RefCell::new(0)),
        }
    }
}

impl Transport for FakeSocket {
    fn send(&mut self, message: Vec<u8>) -> Result<(), TransportError> {
        let mut server = self.server.borrow_mut();
        if let Some(code) = server.closed {
            return Err(TransportError::Closed { code });
        }
        *self.sent.borrow_mut() += 1;
        server.handle_client_message(&message);
        Ok(())
    }

    fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, TransportError> {
        let mut server = self.server.borrow_mut();
        if let Some(wire) = server.outbox.pop_front() {
            return Ok(Some(wire));
        }
        if let Some(code) = server.closed {
            return Err(TransportError::Closed { code });
        }
        drop(server);
        std::thread::sleep(timeout.min(Duration::from_millis(2)));
        Ok(None)
    }

    fn close(&mut self) {}
}
