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
use messenger_signal::{
    KeyPair,
    session,
    store::{InMemoryStore, ProtocolAddress},
    wire::CiphertextMessage,
};
use rand::rngs::OsRng;
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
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

/// A plaintext `MessageTransport` carrying `text`, as a contact device would seal it.
pub fn text_transport(text: &str) -> Vec<u8> {
    messenger_protocol::e2ee_message::encode_text_message(text, None, &mut OsRng)
        .unwrap()
        .transport
}

/// What the fake server answers to a `<message>` stanza.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MessageAck {
    /// `<ack class="message" id t [phash]/>`.
    Ok { phash: Option<String> },
    /// The same with `error="N"`.
    Error(u32),
    /// No answer at all.
    Silent,
    /// Close the socket right after recording the message.
    Close(Option<u16>),
}

/// What the fake server answers to a `w:g2` set request. Except for `Error`, the change is
/// applied to [`FakeServer::groups`], as a server does before its answer is lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChangeAnswer {
    /// The people named back; those in `failing` with `error="403"` and left as they were.
    Echo { failing: Vec<String> },
    /// A result that names nobody.
    Bare,
    Error(u32),
    /// No answer at all.
    Silent,
    /// Close the socket right after applying it.
    Close,
}

/// A synthetic device of a contact (or of our own account) with real Signal
/// keys. It publishes a prekey bundle and can open what we send it.
pub struct PeerDevice {
    pub user: String,
    pub device: u16,
    pub store: InMemoryStore,
    signed_id: u32,
    signed: KeyPair,
    one_time: (u32, KeyPair),
}

impl PeerDevice {
    pub fn new(user: &str, device: u16) -> Self {
        let mut store = InMemoryStore::new(KeyPair::generate(&mut OsRng), 4242);
        let signed = KeyPair::generate(&mut OsRng);
        let one_time = KeyPair::generate(&mut OsRng);
        use messenger_signal::store::PreKeyStore;
        store.prekeys.save_signed_pre_key(1, signed.clone()).unwrap();
        store.prekeys.save_pre_key(77, one_time.clone()).unwrap();
        Self {
            user: user.to_owned(),
            device,
            store,
            signed_id: 1,
            signed,
            one_time: (77, one_time),
        }
    }

    pub fn jid(&self) -> Jid {
        Jid::messenger(self.user.clone(), self.device)
    }

    /// The `<user>` entry of a prekey answer.
    pub fn bundle_node(&self, with_one_time: bool, corrupt_signature: bool) -> Node {
        use messenger_signal::{store::IdentityStore, x3dh::sign_signed_pre_key};
        let identity = self.store.identities.identity_key_pair().unwrap();
        let mut signature = sign_signed_pre_key(&identity, self.signed.public(), &mut OsRng);
        if corrupt_signature {
            signature[3] ^= 0x40;
        }
        let id3 = |id: u32| id.to_be_bytes()[1..].to_vec();
        let mut children = vec![
            Node::new("registration").with_bytes(4242u32.to_be_bytes().to_vec()),
            Node::new("type").with_bytes(vec![5]),
            Node::new("identity").with_bytes(identity.public().raw().to_vec()),
        ];
        if with_one_time {
            children.push(Node::new("key").with_children(vec![
                Node::new("id").with_bytes(id3(self.one_time.0)),
                Node::new("value").with_bytes(self.one_time.1.public().raw().to_vec()),
            ]));
        }
        children.push(Node::new("skey").with_children(vec![
            Node::new("id").with_bytes(id3(self.signed_id)),
            Node::new("value").with_bytes(self.signed.public().raw().to_vec()),
            Node::new("signature").with_bytes(signature),
        ]));
        Node::new("user")
            .with_attr("jid", self.jid())
            .with_children(children)
    }

    /// Decrypts an `<enc>` that came from `from`.
    pub fn open(&mut self, from: &ProtocolAddress, enc: &Node) -> Vec<u8> {
        let message = CiphertextMessage::parse(
            &enc.attr_string("type").unwrap(),
            enc.content_bytes().unwrap(),
        )
        .unwrap();
        session::decrypt(
            from,
            &message,
            &mut self.store.sessions,
            &mut self.store.identities,
            &mut self.store.prekeys,
            &mut OsRng,
        )
        .unwrap()
    }

    /// Starts a session towards `to` from an uploaded prekey set, as a
    /// contact device writing first would.
    pub fn start_session(&mut self, to: &ProtocolAddress, upload: &UploadedKeys, pick: usize) {
        use messenger_signal::{PublicKey, x3dh::PreKeyBundle};
        let (id, key) = upload.one_time[pick];
        let bundle = PreKeyBundle {
            registration_id: upload.registration_id,
            device_id: to.device_id,
            pre_key: Some((id, PublicKey::from_raw(key))),
            signed_pre_key_id: upload.signed_id,
            signed_pre_key: PublicKey::from_raw(upload.signed_public),
            signed_pre_key_signature: upload.signed_signature.clone(),
            identity_key: PublicKey::from_raw(upload.identity),
        };
        session::process_pre_key_bundle(
            to,
            &bundle,
            &mut self.store.sessions,
            &mut self.store.identities,
            &mut OsRng,
        )
        .unwrap();
    }

    pub fn seal(&mut self, to: &ProtocolAddress, plaintext: &[u8]) -> CiphertextMessage {
        session::encrypt(to, plaintext, &mut self.store.sessions, &self.store.identities).unwrap()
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
    // --- the send side ---
    /// Devices the server knows, answering key queries.
    pub peers: Vec<PeerDevice>,
    /// Device ids per user, answering device queries.
    pub device_lists: BTreeMap<String, Vec<u16>>,
    /// Members per group JID, answering group queries; an unlisted one is a 403.
    pub groups: BTreeMap<String, Vec<String>>,
    pub answer_groups: bool,
    pub change_answer: ChangeAnswer,
    /// Sent to the client just before the next prekey answer, as a notice that arrives
    /// while a send is still looking things up.
    pub notice_before_keys: Option<Node>,
    pub answer_devices: bool,
    pub devices_error: Option<u32>,
    pub answer_keys: bool,
    pub keys_error: Option<u32>,
    /// Device JIDs whose bundle is left out of key answers.
    pub hide_bundles: BTreeSet<String>,
    /// Device JIDs whose bundle carries a damaged signature.
    pub corrupt_bundles: BTreeSet<String>,
    pub omit_one_time_keys: bool,
    pub message_ack: MessageAck,
    /// The stored state's bytes at the moment each `<message>` arrived.
    pub state_at_message: Vec<Option<Vec<u8>>>,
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
            peers: Vec::new(),
            device_lists: BTreeMap::new(),
            groups: BTreeMap::new(),
            answer_groups: true,
            change_answer: ChangeAnswer::Echo { failing: Vec::new() },
            notice_before_keys: None,
            answer_devices: true,
            devices_error: None,
            answer_keys: true,
            keys_error: None,
            hide_bundles: BTreeSet::new(),
            corrupt_bundles: BTreeSet::new(),
            omit_one_time_keys: false,
            message_ack: MessageAck::Ok { phash: None },
            state_at_message: Vec::new(),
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

    fn reply_error(&mut self, request: &Node, code: u32) {
        let mut reply = Node::new("iq")
            .with_attr("type", "error")
            .with_children(vec![Node::new("error").with_attr("code", code.to_string())]);
        if let Some(id) = request.attr("id") {
            reply = reply.with_attr("id", id.clone());
        }
        self.push_node(&reply);
    }

    fn answer_devices(&mut self, node: &Node) {
        if !self.answer_devices {
            return;
        }
        if let Some(code) = self.devices_error {
            return self.reply_error(node, code);
        }
        let users: Vec<Node> = node
            .child("users")
            .unwrap()
            .children()
            .iter()
            .map(|user| {
                let jid = user.attr_jid("jid").unwrap();
                let devices = match self.device_lists.get(&jid.user) {
                    Some(ids) => Node::new("devices").with_attr("dhash", "2:x").with_children(
                        ids.iter()
                            .map(|id| Node::new("device").with_attr("id", id.to_string()))
                            .collect(),
                    ),
                    None => Node::new("error").with_attr("code", "404"),
                };
                Node::new("user")
                    .with_attr("jid", jid.to_non_device())
                    .with_children(vec![devices])
            })
            .collect();
        let list = Node::new("usync").with_children(vec![Node::new("list").with_children(users)]);
        self.reply_iq(node, vec![list]);
    }

    fn answer_group(&mut self, node: &Node) {
        assert_eq!(node.child("query").unwrap().attr_string("request").as_deref(), Some("interactive"));
        let group = node.attr_jid("to").unwrap();
        let Some(members) = self.groups.get(&group.to_string()) else {
            return self.reply_error(node, 403);
        };
        let members = members
            .iter()
            .map(|m| Node::new("participant").with_attr("jid", Jid::new(m.clone(), "msgr")))
            .collect();
        let group = Node::new("group").with_attr("id", group.user).with_children(members);
        self.reply_iq(node, vec![group]);
    }

    fn change_group(&mut self, node: &Node) {
        let action = &node.children()[0];
        let to = node.attr_jid("to").unwrap();
        let answer = self.change_answer.clone();
        if let ChangeAnswer::Error(code) = answer {
            return self.reply_error(node, code);
        }
        let failing = match &answer {
            ChangeAnswer::Echo { failing } => failing.clone(),
            _ => Vec::new(),
        };
        let people: Vec<Jid> = action.children().iter().filter_map(|c| c.attr_jid("jid")).collect();
        if let Some(members) = self.groups.get_mut(&to.to_string()) {
            for person in people.iter().filter(|p| !failing.contains(&p.user)) {
                members.retain(|m| *m != person.user);
                if action.tag == "add" {
                    members.push(person.user.clone());
                }
            }
        }
        match answer {
            ChangeAnswer::Silent => {}
            ChangeAnswer::Close => self.closed = Some(None),
            ChangeAnswer::Bare => self.reply_iq(node, vec![]),
            _ => {
                let named = people
                    .iter()
                    .map(|p| {
                        let entry = Node::new("participant").with_attr("jid", p.clone());
                        if failing.contains(&p.user) { entry.with_attr("error", "403") } else { entry }
                    })
                    .collect();
                self.reply_iq(node, vec![Node::new(action.tag.clone()).with_children(named)]);
            }
        }
    }

    fn answer_keys(&mut self, node: &Node) {
        if let Some(notice) = self.notice_before_keys.take() {
            self.push_node(&notice);
        }
        if !self.answer_keys {
            return;
        }
        if let Some(code) = self.keys_error {
            return self.reply_error(node, code);
        }
        let mut entries = Vec::new();
        for user in node.child("key").unwrap().children() {
            let jid = user.attr_jid("jid").unwrap();
            let name = jid.to_string();
            if self.hide_bundles.contains(&name) {
                continue;
            }
            match self.peers.iter().find(|p| p.jid() == jid) {
                Some(peer) => entries.push(peer.bundle_node(
                    !self.omit_one_time_keys,
                    self.corrupt_bundles.contains(&name),
                )),
                None => entries.push(
                    Node::new("user")
                        .with_attr("jid", jid)
                        .with_children(vec![Node::new("error").with_attr("code", "404")]),
                ),
            }
        }
        self.reply_iq(node, vec![Node::new("list").with_children(entries)]);
    }

    fn answer_message(&mut self, node: &Node) {
        let probe = self.store_probe.as_ref().map(|probe| {
            use crate::device::StateStore;
            probe.load().ok().flatten().map(|bytes| bytes.to_vec())
        });
        self.state_at_message.push(probe.flatten());
        let id = node.attr_string("id").unwrap_or_default();
        match self.message_ack.clone() {
            MessageAck::Ok { phash } => {
                let mut ack = Node::new("ack")
                    .with_attr("class", "message")
                    .with_attr("id", id)
                    .with_attr("t", "1700000050");
                if let Some(phash) = phash {
                    ack = ack.with_attr("phash", phash);
                }
                self.push_node(&ack);
            }
            MessageAck::Error(code) => {
                let ack = Node::new("ack")
                    .with_attr("class", "message")
                    .with_attr("id", id)
                    .with_attr("error", code.to_string());
                self.push_node(&ack);
            }
            MessageAck::Silent => {}
            MessageAck::Close(code) => self.closed = Some(code),
        }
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
                ("w:g2", "get") if self.answer_groups => self.answer_group(&node),
                ("w:g2", "set") => self.change_group(&node),
                ("fbid:devices", "get") => self.answer_devices(&node),
                ("encrypt", "get") if node.child("key").is_some() => self.answer_keys(&node),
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
        let is_message = node.tag == "message";
        self.received.push(node.clone());
        if is_message {
            self.answer_message(&node);
        }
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
