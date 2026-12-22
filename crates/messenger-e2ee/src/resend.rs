//! Repairing messages a device could not decrypt, in both directions.
//!
//! - We could not read an incoming message: a `<receipt type="retry">` asks the
//!   sending device to seal it again ([`Attempts`], [`retry_receipt`]).
//! - A device could not read ours: it sends that receipt, and we seal the same
//!   message, under the same id, for that one device ([`Client::on_retry_request`]).
//!
//! The second is not a second send. It keeps the id, so a device that already
//! has the message drops the copy, and it happens only on a request from a
//! device the message was addressed to. In a group it also needs a member list
//! that has not changed since our last message there, and the device in every
//! message from that one on. The server relays these requests and
//! could forge one, so the device must be one we sealed for, and its keys must
//! match the identity we already know.
//!
//! The shapes follow the public whatsmeow client. They have not been seen on a
//! live Messenger account.

use crate::{
    client::Client,
    device::{DeviceState, address_of},
    jid::{GROUP_SERVER, Jid, MESSENGER_SERVER},
    node::Node,
    prekeys::{id_bytes, KEY_TYPE_DJB},
    send::{ContentAttrs, parse_bundle},
};
use base64::{Engine, engine::general_purpose::STANDARD};
use messenger_protocol::{
    connector::Transport,
    e2ee_message::{encode::{encode_group_copy_transport, random_padding_len}, encode_transport},
};
use messenger_signal::{group::GroupSession, session};
use rand::{CryptoRng, RngCore, rngs::OsRng};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use zeroize::Zeroizing;

/// Requests per message and device, both asked and answered.
const MAX_ATTEMPTS: u32 = 4;
/// Messages whose attempts are counted at a time.
const TRACKED: usize = 256;
/// Sent messages kept for a later request.
const KEPT_MESSAGES: usize = 64;
/// Bytes of encoded content kept in all. The state is rewritten whole on every
/// change, so this stays small; attachments are only references and fit.
const KEPT_BYTES: usize = 64 * 1024;

/// How often each message was asked for, for the life of a connection.
#[derive(Debug, Default)]
pub(crate) struct Attempts(VecDeque<(String, u32)>);

impl Attempts {
    /// The number of the next attempt, or `None` once there were enough.
    /// `carried` is the count the other side put on its last copy.
    pub(crate) fn next(&mut self, device: &Jid, id: &str, carried: u32) -> Option<u32> {
        let key = format!("{device}\u{1f}{id}");
        let at = self.0.iter().position(|(known, _)| *known == key);
        let before = at.map_or(0, |at| self.0[at].1).max(carried);
        if before >= MAX_ATTEMPTS {
            return None;
        }
        match at {
            Some(at) => self.0[at].1 = before + 1,
            None => {
                if self.0.len() == TRACKED {
                    self.0.pop_front();
                }
                self.0.push_back((key, before + 1));
            }
        }
        Some(before + 1)
    }
}

/// The empty `ADVSignedDeviceIdentity` of a Messenger device, which no phone
/// vouches for: `details` (1) empty, the account key (2) and both signatures
/// (3, 4) zero.
fn device_identity() -> Vec<u8> {
    let mut out = vec![0x0a, 0];
    for (tag, len) in [(0x12, 32), (0x1a, 64), (0x22, 64)] {
        out.extend([tag, len]);
        out.resize(out.len() + usize::from(len), 0);
    }
    out
}

/// Asks the device that sent `node` to seal message `id` again. With
/// `with_keys` it also hands over a fresh one-time prekey, so that device can
/// start a new session; the device state then changed and must be stored first.
pub(crate) fn retry_receipt<R: RngCore + CryptoRng>(
    device: &mut DeviceState,
    node: &Node,
    id: &str,
    count: u32,
    with_keys: bool,
    rng: &mut R,
) -> Node {
    let mut receipt = Node::new("receipt").with_attr("id", id).with_attr("type", "retry");
    for (from, to) in [("from", "to"), ("participant", "participant"), ("recipient", "recipient")] {
        if let Some(value) = node.attr(from) {
            receipt = receipt.with_attr(to, value.clone());
        }
    }
    if node.attr_string("category").as_deref() == Some("peer") {
        receipt = receipt.with_attr("category", "peer");
    }
    let mut retry = Node::new("retry")
        .with_attr("count", count.to_string())
        .with_attr("id", id)
        .with_attr("v", "1");
    if let Some(sent) = node.attr("t") {
        retry = retry.with_attr("t", sent.clone());
    }
    let mut children =
        vec![retry, Node::new("registration").with_bytes(device.registration_id().to_be_bytes().to_vec())];
    if with_keys && let Some((key_id, key)) = device.retry_prekey(rng) {
        let signed = device.signed_prekey();
        children.push(Node::new("keys").with_children(vec![
            Node::new("type").with_bytes(vec![KEY_TYPE_DJB]),
            Node::new("identity").with_bytes(device.identity_public().raw().to_vec()),
            Node::new("key").with_children(vec![
                Node::new("id").with_bytes(id_bytes(key_id)),
                Node::new("value").with_bytes(key.raw().to_vec()),
            ]),
            Node::new("skey").with_children(vec![
                Node::new("id").with_bytes(id_bytes(signed.id)),
                Node::new("value").with_bytes(signed.key.public().raw().to_vec()),
                Node::new("signature").with_bytes(signed.signature.clone()),
            ]),
            Node::new("device-identity").with_bytes(device_identity()),
        ]));
    }
    receipt.with_children(children)
}

/// One message we sent, as much as sealing it again takes. No `Debug`: it
/// holds the message.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SentMessage {
    id: String,
    chat: String,
    /// Who it was sealed for, one to one. For a group the device state keeps that,
    /// by the number below, so this stays empty there.
    devices: Vec<String>,
    /// A group message's number; see `DeviceState::may_resend_group`.
    #[serde(default)]
    group_message: u64,
    kind: String,
    media: Option<String>,
    edit: Option<String>,
    hide: bool,
    /// Base64: JSON would spell bytes out as numbers.
    application: String,
    franking_tag: String,
    /// When the message disappears. After it, the copy is dropped and never sealed again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_ms: Option<u64>,
}

impl SentMessage {
    pub(crate) fn new(
        id: &str,
        chat: &Jid,
        targets: &[Jid],
        attrs: ContentAttrs,
        application: &[u8],
        franking_tag: &[u8; 32],
    ) -> Self {
        let in_group = chat.server == GROUP_SERVER;
        Self {
            id: id.to_owned(),
            chat: chat.to_string(),
            devices: if in_group { Vec::new() } else { targets.iter().map(ToString::to_string).collect() },
            kind: attrs.kind.to_owned(),
            media: attrs.media.map(str::to_owned),
            edit: attrs.edit.map(str::to_owned),
            hide: attrs.hide,
            application: STANDARD.encode(application),
            franking_tag: STANDARD.encode(franking_tag),
            expires_ms: None,
            group_message: 0,
        }
    }

    pub(crate) fn numbered(mut self, group_message: u64) -> Self {
        self.group_message = group_message;
        self
    }

    pub(crate) fn expiring(mut self, at_ms: Option<u64>) -> Self {
        self.expires_ms = at_ms;
        self
    }

    fn expired(&self, now_ms: u64) -> bool {
        self.expires_ms.is_some_and(|at| at <= now_ms)
    }
}

/// The last messages we sent.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct SentMessages(VecDeque<SentMessage>);

impl SentMessages {
    pub(crate) fn keep(&mut self, message: SentMessage) {
        if message.application.len() > KEPT_BYTES {
            return;
        }
        self.0.push_back(message);
        let mut bytes: usize = self.0.iter().map(|m| m.application.len()).sum();
        while self.0.len() > KEPT_MESSAGES || bytes > KEPT_BYTES {
            let Some(old) = self.0.pop_front() else { break };
            bytes -= old.application.len();
        }
    }

    pub(crate) fn forget(&mut self, chat: &str, id: &str) {
        self.0.retain(|m| m.id != id || m.chat != chat);
    }

    pub(crate) fn expire_by(&mut self, chat: &str, id: &str, at_ms: u64) -> bool {
        let Some(message) = self.0.iter_mut().find(|m| m.id == id && m.chat == chat) else { return false };
        let sooner = message.expires_ms.is_none_or(|at| at_ms < at);
        if sooner {
            message.expires_ms = Some(at_ms);
        }
        sooner
    }

    pub(crate) fn forget_expired(&mut self, now_ms: u64) -> bool {
        let before = self.0.len();
        self.0.retain(|m| !m.expired(now_ms));
        self.0.len() != before
    }

    fn find(&self, chat: &str, id: &str) -> Option<&SentMessage> {
        self.0.iter().find(|m| m.id == id && m.chat == chat)
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }
}

impl<T: Transport> Client<T> {
    /// Whether another device may be given a message again. Off until the owner
    /// turns it on; follow the account's "allow sending" choice.
    pub fn set_resending(&mut self, allowed: bool) {
        self.resending = allowed;
    }

    /// Answers a `<receipt type="retry">`. A request we do not trust or cannot
    /// serve is dropped; the caller acknowledges the receipt either way.
    /// `false` when the state could not be stored and the client is closing.
    pub(crate) fn on_retry_request(&mut self, node: &Node) -> bool {
        if !self.resending {
            return true;
        }
        let Some(stanza) = self.seal_again(node) else { return true };
        // The ratchet moved: durable before the copy can leave.
        if self.persist().is_err() {
            self.storage_failed();
            return false;
        }
        if self.send(&stanza).is_ok() {
            self.diag.resends += 1;
        }
        true
    }

    fn seal_again(&mut self, node: &Node) -> Option<Node> {
        let retry = node.child("retry")?;
        let id = retry.attr_string("id").or_else(|| node.attr_string("id"))?;
        let count: u32 = retry.attr_string("count")?.parse().ok()?;
        let from = node.attr_jid("from")?;
        let own_user = self.device.account_id().to_string();
        let in_group = from.server == GROUP_SERVER;
        let (chat, requester) = if in_group {
            (from.to_non_device(), node.attr_jid("participant")?)
        } else if from.user == own_user {
            (node.attr_jid("recipient")?.to_non_device(), from.clone())
        } else {
            (from.to_non_device(), from.clone())
        };
        if requester.server != MESSENGER_SERVER || Some(&requester) == self.device.own_jid().as_ref() {
            return None;
        }
        let (chat, name) = (chat.to_string(), requester.to_string());
        let sent = self.device.sent_messages().find(&chat, &id)?.clone();
        // Checked here too: the deadline can pass between two sweeps of the kept copies.
        if sent.expired(crate::outgoing::unix_millis()) {
            return None;
        }
        let addressed = if in_group {
            self.device.may_resend_group(&chat, &name, sent.group_message)
        } else {
            sent.devices.contains(&name)
        };
        if !addressed {
            return None;
        }
        // Counted here and not by `count`, which the requester chooses.
        self.answered.next(&requester, &id, 0)?;

        let address = address_of(&requester);
        if let Some(keys) = node.child("keys") {
            let mut entry = vec![node.child("registration")?.clone()];
            entry.extend_from_slice(keys.children());
            let bundle = parse_bundle(&Node::new("user").with_children(entry), requester.device).ok()?;
            let mut stores = self.device.stores();
            // Refuses an identity other than the one we know.
            session::process_pre_key_bundle(
                &address, &bundle, &mut stores.sessions, &mut stores.identities, &mut OsRng,
            ).ok()?;
        } else if !self.device.has_session(&address) {
            return None;
        }

        let application = Zeroizing::new(STANDARD.decode(&sent.application).ok()?);
        let padding = random_padding_len(&mut OsRng);
        let plaintext = Zeroizing::new(if in_group {
            // Whatever it was missing, the pairwise copy also brings our key,
            // so the next group message opens again.
            let sender = GroupSession::new(chat.clone(), address_of(&self.device.own_jid()?));
            let key = sender.create_distribution_message(&mut self.device.stores().sender_keys, &mut OsRng).ok()?;
            encode_group_copy_transport(&chat, &Zeroizing::new(key.serialize()), &application, padding)
        } else {
            encode_transport(&application, padding, (requester.user == own_user).then_some(chat.as_str()))
        }.ok()?);
        let mut stores = self.device.stores();
        let sealed = session::encrypt(&address, &plaintext, &mut stores.sessions, &stores.identities).ok()?;

        let mut enc = Node::new("enc")
            .with_attr("v", "3")
            .with_attr("type", sealed.enc_type())
            .with_attr("count", count.to_string());
        if let Some(media) = sent.media {
            enc = enc.with_attr("mediatype", media);
        }
        if sent.hide {
            enc = enc.with_attr("decrypt-fail", "hide");
        }
        let mut stanza = Node::new("message")
            .with_attr("to", from)
            .with_attr("type", sent.kind)
            .with_attr("id", id);
        for (key, value) in [("t", retry.attr("t")), ("participant", node.attr("participant")), ("recipient", node.attr("recipient"))] {
            if let Some(value) = value {
                stanza = stanza.with_attr(key, value.clone());
            }
        }
        if !in_group {
            stanza = stanza.with_attr("device_fanout", "false");
        }
        if let Some(edit) = sent.edit {
            stanza = stanza.with_attr("edit", edit);
        }
        Some(stanza.with_children(vec![
            enc.with_bytes(sealed.serialize()),
            Node::new("franking").with_children(vec![
                Node::new("franking_tag").with_bytes(STANDARD.decode(sent.franking_tag).ok()?),
            ]),
        ]))
    }
}
