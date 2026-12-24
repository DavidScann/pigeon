//! Sending a text message into a one-to-one chat (research notes §4).
//!
//! This module holds the pure parts: message ids, the device and prekey
//! queries and their answers, the franking tag, the participant hash, the
//! outgoing stanza, and the outcome types. [`Client::send_text`] ties them
//! together.
//!
//! # At most once
//!
//! One call of [`Client::send_text`] is one request: it takes one id and puts
//! the `<message>` stanza on the wire at most once. Nothing here repeats it on
//! its own: not after a timeout, not after an error ack, not after the socket
//! closed (a closed client is dead; the next connection is a new client that
//! knows nothing of the old request). Only a recipient device that reports it
//! could not decrypt the message is given its own copy again, under the same id
//! (`resend`). The outcome says what is known:
//!
//! - [`SendOutcome::NotSent`]: failed before the stanza was queued. Nothing
//!   was transmitted (lookups are separate `<iq>`s, never the message).
//! - [`SendOutcome::Confirmed`]: the server acknowledged the id without error.
//! - [`SendOutcome::Rejected`]: the server acknowledged it with an error.
//! - [`SendOutcome::Unconfirmed`]: the stanza was handed to the transport and
//!   no answer came (timeout or the socket closed). It may or may not have
//!   been delivered; whoever asked must not assume either.

use crate::{jid::Jid, node::Node, prekeys};
use base64::{Engine, engine::general_purpose::STANDARD_NO_PAD};
use messenger_protocol::e2ee_message::encode::FRANKING_KEY_LEN;
use messenger_signal::{PublicKey, kdf::hmac_sha256, x3dh::PreKeyBundle};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// The low byte of every message id the Messenger apps produce.
const OTID_TAIL: u64 = 42;
/// Users per `fbid:devices` query (notes §4.3).
pub const DEVICE_QUERY_BATCH: usize = 15;
/// Length of `<trace><request_id>`: a UUID's bytes.
pub const REQUEST_ID_LEN: usize = 16;
/// Ten bits of counter sit in the message id.
pub const OTID_COUNTER_MASK: u64 = 0x3ff;

/// The decimal message id `(unix_ms << 22) | (counter << 12) | 42` (notes §4.1).
pub fn otid(unix_ms: u64, counter: u32) -> u64 {
    (unix_ms << 22) | ((u64::from(counter) & OTID_COUNTER_MASK) << 12) | OTID_TAIL
}

/// Why nothing was transmitted. Every variant means the `<message>` stanza
/// never left this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotSentReason {
    /// The client is not online.
    NotOnline,
    /// The recipient is not a decimal account id.
    InvalidRecipient,
    /// The text is empty or too long for the encoder.
    InvalidText,
    /// The device-list query was answered with an error.
    DeviceLookupFailed { code: Option<u32> },
    /// The device-list query got no answer in time.
    DeviceLookupTimedOut,
    /// The recipient has no devices to send to.
    NoDevices,
    /// The chat with ourselves, and no other device of ours to deliver to.
    NoOtherDevice,
    /// The server had no usable prekey bundle for a device, or the prekey
    /// query was answered with an error.
    BundleUnavailable,
    /// The prekey query got no answer in time.
    BundleTimedOut,
    /// A bundle's signature or keys did not verify.
    BadBundle,
    /// A device presents an identity different from the one we stored for
    /// it. Nothing is replaced and nothing is sent.
    IdentityChanged { own_device: bool },
    /// Signal encryption for a device failed.
    EncryptFailed,
    /// The device state could not be stored; it is not safe to send.
    Storage,
    /// The connection closed before the message was queued.
    ConnectionClosed,
    /// The machine refused to queue the stanza.
    TransmitFailed,
    /// The group's member list could not be read, or was unusable.
    GroupLookupFailed { code: Option<u32> },
    /// The member-list query got no answer in time.
    GroupLookupTimedOut,
    /// The server's member list does not include this account.
    NotInGroup,
}

impl NotSentReason {
    /// A stable short name for status output.
    pub const fn name(self) -> &'static str {
        match self {
            Self::NotOnline => "not_online",
            Self::InvalidRecipient => "invalid_recipient",
            Self::InvalidText => "invalid_text",
            Self::DeviceLookupFailed { .. } => "device_lookup_failed",
            Self::DeviceLookupTimedOut => "device_lookup_timed_out",
            Self::NoDevices => "no_devices",
            Self::BundleUnavailable => "bundle_unavailable",
            Self::BundleTimedOut => "bundle_timed_out",
            Self::BadBundle => "bad_bundle",
            Self::IdentityChanged { .. } => "identity_changed",
            Self::EncryptFailed => "encrypt_failed",
            Self::Storage => "storage",
            Self::ConnectionClosed => "connection_closed",
            Self::TransmitFailed => "transmit_failed",
            Self::GroupLookupFailed { .. } => "group_lookup_failed",
            Self::GroupLookupTimedOut => "group_lookup_timed_out",
            Self::NotInGroup => "not_in_group",
            Self::NoOtherDevice => "no_other_device",
        }
    }

    /// A stable small number for status output and logs.
    pub const fn code(self) -> u32 {
        match self {
            Self::NotOnline => 1,
            Self::InvalidRecipient => 2,
            Self::InvalidText => 3,
            Self::DeviceLookupFailed { .. } => 4,
            Self::DeviceLookupTimedOut => 5,
            Self::NoDevices => 6,
            Self::BundleUnavailable => 7,
            Self::BundleTimedOut => 8,
            Self::BadBundle => 9,
            Self::IdentityChanged { .. } => 10,
            Self::EncryptFailed => 11,
            Self::Storage => 12,
            Self::ConnectionClosed => 13,
            Self::TransmitFailed => 14,
            Self::GroupLookupFailed { .. } => 15,
            Self::GroupLookupTimedOut => 16,
            Self::NotInGroup => 17,
            Self::NoOtherDevice => 18,
        }
    }
}

/// Why a transmitted message has no verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnconfirmedReason {
    /// The connection closed after the stanza was queued.
    ConnectionClosed,
    /// No ack arrived within the timeout.
    TimedOut,
}

/// What a confirming ack carried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmation {
    /// The ack's `t` (Unix seconds), if present.
    pub server_time: Option<u64>,
    /// The ack's `server_id`, if present.
    pub server_id: Option<String>,
    /// The ack's `phash` differed from ours: our device list was stale. The
    /// cache was dropped so the next send looks devices up again. The
    /// message is not resent.
    pub devices_stale: bool,
}

/// How one send request ended. See the module documentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendOutcome {
    Confirmed(Confirmation),
    /// The ack carried `error`; the number when it was numeric.
    Rejected { code: Option<u32> },
    Unconfirmed(UnconfirmedReason),
    NotSent(NotSentReason),
}

impl UnconfirmedReason {
    pub const fn name(self) -> &'static str {
        match self {
            Self::ConnectionClosed => "connection_closed",
            Self::TimedOut => "timed_out",
        }
    }
}

impl SendOutcome {
    /// Whether the stanza was handed to the transport.
    pub fn was_transmitted(&self) -> bool {
        !matches!(self, Self::NotSent(_))
    }
}

/// The result of one send request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SendReport {
    /// The decimal id the request took (also when nothing was sent).
    pub message_id: String,
    pub outcome: SendOutcome,
}

// --- queries and answers -----------------------------------------------------

/// `<iq xmlns="fbid:devices" type="get" to="s.whatsapp.net"><users><user jid=…/>…</users></iq>`
pub fn devices_query(id: &str, users: &[Jid]) -> Node {
    prekeys::iq(id, "fbid:devices", "get").with_children(vec![Node::new("users").with_children(
        users
            .iter()
            .map(|user| Node::new("user").with_attr("jid", user.to_non_device()))
            .collect(),
    )])
}

/// One user's entry in a device-list answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserDevices {
    pub user: String,
    /// Device ids, sorted and unique; `Err` carries the entry's error code.
    pub devices: Result<Vec<u16>, Option<u32>>,
}

fn collect<'a>(node: &'a Node, tag: &str, out: &mut Vec<&'a Node>) {
    for child in node.children() {
        if child.tag == tag {
            out.push(child);
        }
        collect(child, tag, out);
    }
}

fn error_code(node: &Node) -> Option<u32> {
    node.child("error")
        .and_then(|e| e.attr_string("code"))
        .and_then(|c| c.parse().ok())
}

/// The users of a device-list answer. The users may sit directly under the
/// `<iq>` or under wrappers (`<usync><list>`…); each one's `<device id=N/>`
/// nodes may sit under a `<devices>` or `<device-list>` node. The notes give
/// only "per-user `<devices dhash=…>` with `<device id=N/>` children", so the
/// search is by tag at any depth.
pub fn parse_devices_reply(node: &Node) -> Vec<UserDevices> {
    let mut users = Vec::new();
    collect(node, "user", &mut users);
    users
        .into_iter()
        .filter_map(|entry| {
            let jid = entry.attr_jid("jid")?;
            let devices = if entry.child("error").is_some() {
                Err(error_code(entry))
            } else {
                let mut nodes = Vec::new();
                collect(entry, "device", &mut nodes);
                let ids: BTreeSet<u16> = nodes
                    .iter()
                    .filter_map(|d| d.attr_string("id")?.parse().ok())
                    .collect();
                Ok(ids.into_iter().collect())
            };
            Some(UserDevices {
                user: jid.user,
                devices,
            })
        })
        .collect()
}

/// `<iq xmlns="encrypt" type="get"><key><user jid=… reason="identity"/>…</key></iq>`
pub fn keys_query(id: &str, devices: &[Jid]) -> Node {
    prekeys::iq(id, "encrypt", "get").with_children(vec![Node::new("key").with_children(
        devices
            .iter()
            .map(|device| {
                Node::new("user")
                    .with_attr("jid", device.clone())
                    .with_attr("reason", "identity")
            })
            .collect(),
    )])
}

/// Why one device's bundle could not be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleError {
    /// The entry carried an `<error>`.
    Server(Option<u32>),
    /// A field is missing or has the wrong length.
    Malformed,
}

fn field<'a>(node: &'a Node, tag: &str, len: usize) -> Option<&'a [u8]> {
    node.child(tag)?.content_bytes().filter(|b| b.len() == len)
}

fn id3(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([0, bytes[0], bytes[1], bytes[2]])
}

pub(crate) fn parse_bundle(entry: &Node, device: u16) -> Result<PreKeyBundle, BundleError> {
    if entry.child("error").is_some() {
        return Err(BundleError::Server(error_code(entry)));
    }
    let raw32 = |bytes: &[u8]| -> [u8; 32] { bytes.try_into().expect("length checked") };
    let registration = field(entry, "registration", 4).ok_or(BundleError::Malformed)?;
    let identity = field(entry, "identity", 32).ok_or(BundleError::Malformed)?;
    let skey = entry.child("skey").ok_or(BundleError::Malformed)?;
    let signed_id = field(skey, "id", 3).ok_or(BundleError::Malformed)?;
    let signed = field(skey, "value", 32).ok_or(BundleError::Malformed)?;
    let signature = field(skey, "signature", 64).ok_or(BundleError::Malformed)?;
    let pre_key = match entry.child("key") {
        Some(key) => {
            let id = field(key, "id", 3).ok_or(BundleError::Malformed)?;
            let value = field(key, "value", 32).ok_or(BundleError::Malformed)?;
            Some((id3(id), PublicKey::from_raw(raw32(value))))
        }
        None => None,
    };
    Ok(PreKeyBundle {
        registration_id: u32::from_be_bytes(registration.try_into().expect("length checked")),
        device_id: u32::from(device),
        pre_key,
        signed_pre_key_id: id3(signed_id),
        signed_pre_key: PublicKey::from_raw(raw32(signed)),
        signed_pre_key_signature: signature.to_vec(),
        identity_key: PublicKey::from_raw(raw32(identity)),
    })
}

/// The bundles of a prekey answer, by device. The entries are `<user jid=…>`
/// nodes, directly under the `<iq>` or under a `<list>`; the notes do not name
/// the wrapper.
pub fn parse_keys_reply(node: &Node) -> Vec<(Jid, Result<PreKeyBundle, BundleError>)> {
    let mut users = Vec::new();
    collect(node, "user", &mut users);
    users
        .into_iter()
        .filter_map(|entry| {
            let jid = entry.attr_jid("jid")?;
            let bundle = parse_bundle(entry, jid.device);
            Some((jid, bundle))
        })
        .collect()
}

/// A content-free outline of a prekey answer, for diagnosing a send that stopped at the key
/// fetch: element names, `type`/`code` attribute values, byte lengths, and device numbers by
/// role (`peer`, `own`, `other`). No key bytes and no account ids.
pub fn keys_reply_outline(reply: &Node, asked: &[Jid], own_user: &str) -> Vec<String> {
    let role = |jid: &Jid| {
        let who = if jid.user == own_user {
            "own"
        } else if asked.iter().any(|a| a.user == jid.user) {
            "peer"
        } else {
            "other"
        };
        format!("{who}:{}@{}", jid.device, jid.server)
    };
    let roles = |jids: &mut dyn Iterator<Item = String>| jids.collect::<Vec<_>>().join(",");
    let iq_type = reply.attr_string("type").unwrap_or_default();
    let error = reply
        .child("error")
        .map(|e| format!(" error {}", e.attr_string("code").unwrap_or_default()))
        .unwrap_or_default();
    let mut users = Vec::new();
    collect(reply, "user", &mut users);
    let mut lines = vec![
        format!("keys: iq {iq_type}{error}; asked {}", roles(&mut asked.iter().map(role))),
        format!(
            "keys: answered {}",
            roles(&mut users.iter().map(|u| u.attr_jid("jid").map_or_else(|| "no-jid".to_owned(), |j| role(&j))))
        ),
    ];
    let mut outlines: Vec<(String, usize)> = Vec::new();
    for user in &users {
        let shape = outline(user, 0);
        match outlines.iter_mut().find(|(seen, _)| *seen == shape) {
            Some(entry) => entry.1 += 1,
            None => outlines.push((shape, 1)),
        }
    }
    lines.extend(outlines.into_iter().map(|(shape, n)| format!("keys: {n}x {shape}")));
    if users.is_empty() {
        lines.push(format!("keys: {}", outline(reply, 0)));
    }
    lines
}

fn outline(node: &Node, depth: usize) -> String {
    let mut out = node.tag.clone();
    let attrs: Vec<String> = node
        .attrs
        .iter()
        .map(|(key, value)| match (key.as_str(), value) {
            ("type" | "code", crate::node::Value::Str(text)) => format!("{key}={text}"),
            _ => key.clone(),
        })
        .collect();
    if !attrs.is_empty() {
        out.push_str(&format!("[{}]", attrs.join(" ")));
    }
    if let Some(bytes) = node.content_bytes() {
        out.push_str(&format!("#{}", bytes.len()));
    }
    let children = node.children();
    if !children.is_empty() {
        if depth >= 4 {
            out.push_str("{…}");
        } else {
            let inner: Vec<String> = children.iter().map(|c| outline(c, depth + 1)).collect();
            out.push_str(&format!("{{{}}}", inner.join(",")));
        }
    }
    out
}

// --- the message --------------------------------------------------------------

/// HMAC-SHA256 of the serialized `MessageApplication` under the franking key.
pub fn franking_tag(key: &[u8; FRANKING_KEY_LEN], application: &[u8]) -> [u8; 32] {
    hmac_sha256(key, &[application])
}

/// The participant hash `2:` + base64 of the first 6 bytes of SHA-256 over the
/// sorted device addresses, each written out in full as
/// `<user>.<agent>:<device>@<server>` even when agent and device are 0. A group
/// stanza carries it; for one other person only the ack's copy is compared.
pub fn participant_hash(devices: &[Jid]) -> String {
    let mut names: Vec<String> = devices
        .iter()
        .map(|jid| format!("{}.{}:{}@{}", jid.user, jid.agent, jid.device, jid.server))
        .collect();
    names.sort();
    let mut hasher = Sha256::new();
    for name in &names {
        hasher.update(name.as_bytes());
    }
    format!("2:{}", STANDARD_NO_PAD.encode(&hasher.finalize()[..6]))
}

/// One device's ciphertext.
pub struct DeviceCiphertext {
    pub device: Jid,
    /// `pkmsg` or `msg`.
    pub enc_type: &'static str,
    pub bytes: Vec<u8>,
}

/// What the stanza says in clear about its content.
///
/// The values follow the public whatsmeow client. A change to an earlier
/// message is not a stanza type of its own: it stays `text` and names itself in
/// `edit`. `hide` asks a recipient who cannot decrypt it to show nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ContentAttrs {
    pub(crate) kind: &'static str,
    pub(crate) media: Option<&'static str>,
    pub(crate) edit: Option<&'static str>,
    pub(crate) hide: bool,
}

impl ContentAttrs {
    pub(crate) const TEXT: Self = Self { kind: "text", media: None, edit: None, hide: false };
    pub(crate) const REACTION: Self = Self { kind: "reaction", media: None, edit: None, hide: true };
    /// `edit="1"`: the sender edits their own message.
    pub(crate) const EDIT: Self = Self { kind: "text", media: None, edit: Some("1"), hide: true };
    /// `edit="7"`: the sender takes their own message back.
    pub(crate) const REVOKE: Self = Self { kind: "text", media: None, edit: Some("7"), hide: true };

    pub(crate) const fn media(label: Option<&'static str>) -> Self {
        match label {
            Some(_) => Self { kind: "media", media: label, edit: None, hide: false },
            None => Self::TEXT,
        }
    }
}

/// The part of a group message every member shares.
pub(crate) struct GroupCiphertext {
    pub phash: String,
    /// A serialized Signal sender-key message.
    pub bytes: Vec<u8>,
}

/// The outgoing stanza (notes §4.6). For a group, `ciphertexts` hold each
/// device's sender-key distribution and the message itself follows once.
pub(crate) fn content_stanza(
    id: &str,
    chat: &Jid,
    ciphertexts: &[DeviceCiphertext],
    franking_tag: &[u8; 32],
    request_id: &[u8; REQUEST_ID_LEN],
    attrs: ContentAttrs,
    group: Option<&GroupCiphertext>,
) -> Node {
    let sealed = |kind: &'static str, media: Option<&'static str>, bytes: &[u8]| {
        let mut enc = Node::new("enc").with_attr("v", "3").with_attr("type", kind);
        if let Some(media) = media {
            enc = enc.with_attr("mediatype", media);
        }
        enc.with_bytes(bytes.to_vec())
    };
    // In a group the media type sits on the shared message, not on the distributions.
    let copy_media = if group.is_none() { attrs.media } else { None };
    let participants = ciphertexts
        .iter()
        .map(|c| {
            let mut enc = sealed(c.enc_type, copy_media, &c.bytes);
            if attrs.hide {
                enc = enc.with_attr("decrypt-fail", "hide");
            }
            Node::new("to").with_attr("jid", c.device.clone()).with_children(vec![enc])
        })
        .collect();
    let mut children = vec![Node::new("participants").with_children(participants)];
    if attrs.hide {
        children.push(Node::new("meta").with_attr("decrypt-fail", "hide"));
    }
    children.push(
        Node::new("franking")
            .with_children(vec![Node::new("franking_tag").with_bytes(franking_tag.to_vec())]),
    );
    children.push(
        Node::new("trace")
            .with_children(vec![Node::new("request_id").with_bytes(request_id.to_vec())]),
    );
    let mut stanza = Node::new("message")
        .with_attr("id", id)
        .with_attr("type", attrs.kind)
        .with_attr("to", chat.clone());
    if let Some(edit) = attrs.edit {
        stanza = stanza.with_attr("edit", edit);
    }
    if let Some(group) = group {
        stanza = stanza.with_attr("phash", group.phash.clone());
        children.push(sealed("skmsg", attrs.media, &group.bytes));
    }
    stanza.with_children(children)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{self, Limits};

    #[test]
    fn otid_layout_matches_the_notes() {
        let id = otid(1_800_000_000_123, 5);
        assert_eq!(id >> 22, 1_800_000_000_123);
        assert_eq!((id >> 12) & 0x3ff, 5);
        assert_eq!(id & 0xfff, 42);
        // The counter is ten bits; it never leaks into the timestamp.
        assert_eq!(otid(1, 1024 + 3), otid(1, 3));
        assert!(otid(1_800_000_000_123, 1023) < u64::MAX >> 1);
    }

    #[test]
    fn the_devices_query_has_the_documented_shape_and_round_trips_the_codec() {
        let query = devices_query("q1", &[Jid::messenger("100", 3), Jid::new("200", "msgr")]);
        assert_eq!(query.attr_string("xmlns").as_deref(), Some("fbid:devices"));
        assert_eq!(query.attr_string("type").as_deref(), Some("get"));
        assert_eq!(query.attr_string("to").as_deref(), Some("s.whatsapp.net"));
        let users = query.child("users").unwrap().children();
        assert_eq!(users.len(), 2);
        assert_eq!(users[0].attr_string("jid").as_deref(), Some("100@msgr"), "device part dropped");
        let decoded = node::decode(&node::encode(&query).unwrap(), &Limits::default()).unwrap();
        assert_eq!(decoded, query);
    }

    #[test]
    fn devices_answers_parse_at_any_nesting_and_report_errors() {
        let device = |id: &str| Node::new("device").with_attr("id", id);
        let flat = Node::new("iq").with_attr("type", "result").with_children(vec![
            Node::new("user").with_attr("jid", Jid::new("100", "msgr")).with_children(vec![
                Node::new("devices").with_attr("dhash", "x").with_children(vec![
                    device("0"),
                    device("7"),
                    device("7"),
                ]),
            ]),
            Node::new("user")
                .with_attr("jid", Jid::new("200", "msgr"))
                .with_children(vec![Node::new("error").with_attr("code", "404")]),
        ]);
        let parsed = parse_devices_reply(&flat);
        assert_eq!(parsed[0], UserDevices { user: "100".into(), devices: Ok(vec![0, 7]) });
        assert_eq!(parsed[1], UserDevices { user: "200".into(), devices: Err(Some(404)) });
        let nested = Node::new("iq").with_children(vec![Node::new("usync").with_children(vec![
            Node::new("list").with_children(vec![
                Node::new("user").with_attr("jid", Jid::new("100", "msgr")).with_children(vec![
                    Node::new("devices").with_children(vec![Node::new("device-list").with_children(vec![device("2")])]),
                ]),
            ]),
        ])]);
        assert_eq!(parse_devices_reply(&nested)[0].devices, Ok(vec![2]));
    }

    #[test]
    fn the_keys_query_asks_for_identity_bundles_of_each_device() {
        let query = keys_query("k", &[Jid::messenger("100", 3), Jid::new("100", "msgr")]);
        assert_eq!(query.attr_string("xmlns").as_deref(), Some("encrypt"));
        let users = query.child("key").unwrap().children();
        assert_eq!(users[0].attr_string("jid").as_deref(), Some("100:3@msgr"));
        assert_eq!(users[0].attr_string("reason").as_deref(), Some("identity"));
        assert_eq!(users[1].attr_string("jid").as_deref(), Some("100@msgr"));
    }

    fn bundle_entry(device: u16, with_key: bool) -> Node {
        let bytes = |tag: &str, b: Vec<u8>| Node::new(tag).with_bytes(b);
        let mut children = vec![
            bytes("registration", vec![0, 0, 1, 2]),
            bytes("identity", vec![9; 32]),
            Node::new("skey").with_children(vec![
                bytes("id", vec![0, 0, 1]),
                bytes("value", vec![8; 32]),
                bytes("signature", vec![7; 64]),
            ]),
        ];
        if with_key {
            children.push(Node::new("key").with_children(vec![
                bytes("id", vec![0, 1, 0]),
                bytes("value", vec![6; 32]),
            ]));
        }
        Node::new("user")
            .with_attr("jid", Jid::messenger("100", device))
            .with_children(children)
    }

    #[test]
    fn bundles_parse_with_and_without_a_one_time_key_and_reject_bad_lengths() {
        let reply = Node::new("iq").with_children(vec![Node::new("list").with_children(vec![
            bundle_entry(3, true),
            bundle_entry(4, false),
        ])]);
        let parsed = parse_keys_reply(&reply);
        let first = parsed[0].1.as_ref().unwrap();
        assert_eq!(parsed[0].0, Jid::messenger("100", 3));
        assert_eq!((first.registration_id, first.device_id), (0x0102, 3));
        assert_eq!(first.pre_key.as_ref().map(|(id, _)| *id), Some(256));
        assert_eq!(first.signed_pre_key_id, 1);
        assert!(parsed[1].1.as_ref().unwrap().pre_key.is_none());

        let mut short = bundle_entry(5, true);
        if let crate::node::Content::Children(children) = &mut short.content {
            children[1] = Node::new("identity").with_bytes(vec![1; 31]);
        }
        let failed = Node::new("user")
            .with_attr("jid", Jid::messenger("100", 6))
            .with_children(vec![Node::new("error").with_attr("code", "401")]);
        let parsed = parse_keys_reply(&Node::new("iq").with_children(vec![short, failed]));
        assert_eq!(parsed[0].1, Err(BundleError::Malformed));
        assert_eq!(parsed[1].1, Err(BundleError::Server(Some(401))));
    }

    #[test]
    fn the_keys_outline_names_shapes_and_roles_but_no_bytes_or_ids() {
        // `bundle_entry` answers for user "100", so that is the peer here.
        let peer = Jid::messenger("100", 3);
        let reply = Node::new("iq").with_attr("type", "result").with_children(vec![Node::new("list")
            .with_children(vec![bundle_entry(3, true)])]);
        let lines = keys_reply_outline(&reply, &[peer, Jid::messenger("100000000000001", 2)], "100000000000001");
        let joined = lines.join("\n");
        assert!(joined.contains("iq result; asked peer:3@msgr,own:2@msgr"), "{joined}");
        assert!(joined.contains("answered peer:3@msgr"), "{joined}");
        assert!(joined.contains("identity#32"), "{joined}");
        assert!(!joined.contains("100000000000001") && !joined.contains("\\x09"), "{joined}");
        // A stranger in the answer is named only as such.
        let stranger = Node::new("iq").with_attr("type", "result").with_children(vec![bundle_entry(3, false)]);
        let other = keys_reply_outline(&stranger, &[Jid::messenger("100000000000002", 3)], "100000000000001").join("\n");
        assert!(other.contains("answered other:3@msgr") && !other.contains("100000000000002"), "{other}");
    }

    #[test]
    fn franking_tag_is_hmac_sha256_over_the_application_bytes() {
        // RFC 4231 test case 2.
        let mut key = [0u8; FRANKING_KEY_LEN];
        key[..4].copy_from_slice(b"Jefe");
        let tag = hmac_sha256(&key[..4], &[b"what do ya want for nothing?"]);
        assert_eq!(
            tag.iter().map(|b| format!("{b:02x}")).collect::<String>(),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // A different application gives a different tag; the tag is keyed.
        assert_ne!(franking_tag(&key, b"a"), franking_tag(&key, b"b"));
        assert_ne!(franking_tag(&key, b"a"), franking_tag(&[1; 32], b"a"));
    }

    #[test]
    fn the_participant_hash_ignores_order_and_tracks_membership() {
        let a = Jid::messenger("1", 0);
        let b = Jid::messenger("2", 3);
        assert_eq!(participant_hash(&[a.clone(), b.clone()]), participant_hash(&[b.clone(), a.clone()]));
        assert_ne!(participant_hash(std::slice::from_ref(&a)), participant_hash(&[a, b]));
        assert!(participant_hash(&[]).starts_with("2:"));
    }

    #[test]
    fn the_participant_hash_covers_full_addresses_in_order() {
        // SHA-256 of "1.0:0@msgr2.0:3@msgr", first six bytes, computed apart from this code.
        assert_eq!(participant_hash(&[Jid::messenger("2", 3), Jid::messenger("1", 0)]), "2:CRWTLeX4");
    }

    #[test]
    fn the_stanza_has_the_documented_shape() {
        let ciphertexts = vec![
            DeviceCiphertext { device: Jid::messenger("200", 3), enc_type: "pkmsg", bytes: vec![1, 2] },
            DeviceCiphertext { device: Jid::messenger("100", 2), enc_type: "msg", bytes: vec![3] },
        ];
        let stanza = content_stanza(
            "123", &Jid::new("200", "msgr"), &ciphertexts, &[5; 32], &[6; 16], ContentAttrs::TEXT, None,
        );
        assert!(stanza.child("meta").is_none() && stanza.child("enc").is_none());
        assert_eq!((stanza.attr("edit"), stanza.attr("phash")), (None, None));
        assert_eq!(stanza.attr_string("id").as_deref(), Some("123"));
        assert_eq!(stanza.attr_string("type").as_deref(), Some("text"));
        assert_eq!(stanza.attr_string("to").as_deref(), Some("200@msgr"));
        let to = stanza.child("participants").unwrap().children();
        assert_eq!(to[0].attr_string("jid").as_deref(), Some("200:3@msgr"));
        let enc = to[0].child("enc").unwrap();
        assert_eq!(enc.attr_string("v").as_deref(), Some("3"));
        assert_eq!(enc.attr_string("type").as_deref(), Some("pkmsg"));
        assert_eq!(enc.content_bytes(), Some(&[1u8, 2][..]));
        assert_eq!(to[1].child("enc").unwrap().attr_string("type").as_deref(), Some("msg"));
        let tag = stanza.child("franking").unwrap().child("franking_tag").unwrap();
        assert_eq!(tag.content_bytes(), Some(&[5u8; 32][..]));
        let request = stanza.child("trace").unwrap().child("request_id").unwrap();
        assert_eq!(request.content_bytes(), Some(&[6u8; 16][..]));
        let decoded = node::decode(&node::encode(&stanza).unwrap(), &Limits::default()).unwrap();
        assert_eq!(decoded, stanza);
    }

    #[test]
    fn not_sent_codes_are_distinct_and_stable() {
        let all = [
            NotSentReason::NotOnline,
            NotSentReason::InvalidRecipient,
            NotSentReason::InvalidText,
            NotSentReason::DeviceLookupFailed { code: None },
            NotSentReason::DeviceLookupTimedOut,
            NotSentReason::NoDevices,
            NotSentReason::BundleUnavailable,
            NotSentReason::BundleTimedOut,
            NotSentReason::BadBundle,
            NotSentReason::IdentityChanged { own_device: false },
            NotSentReason::EncryptFailed,
            NotSentReason::Storage,
            NotSentReason::ConnectionClosed,
            NotSentReason::TransmitFailed,
            NotSentReason::GroupLookupFailed { code: None },
            NotSentReason::GroupLookupTimedOut,
            NotSentReason::NotInGroup,
            NotSentReason::NoOtherDevice,
        ];
        let codes: Vec<u32> = all.iter().map(|r| r.code()).collect();
        assert_eq!(codes, (1..=18).collect::<Vec<u32>>());
        let names: std::collections::BTreeSet<_> = all.iter().map(|r| r.name()).collect();
        assert_eq!(names.len(), all.len(), "names are distinct too");
    }
}
