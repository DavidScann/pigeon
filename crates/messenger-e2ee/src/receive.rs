//! Turning a `<message>` stanza into events and replies.
//!
//! Pure with respect to I/O: it reads the stanza, updates the
//! [`DeviceState`], and returns what to tell the owner and what to send
//! back. The client persists the state *before* sending the replies, so a
//! crash can only make the server redeliver, never lose a ratchet step.
//!
//! Per `<enc>` (research notes §3.2):
//!
//! - `pkmsg` / `msg`: a Signal message from the sender's device. A sender-key
//!   distribution inside the plaintext is installed for its group.
//! - `skmsg`: a sender-key message, decrypted with the chain of
//!   `(group JID, sender device)`. Pairwise `<enc>`s are handled first, so a
//!   distribution that rides in the same stanza is in place.
//!
//! Replies (notes §3.2, §7): a `<receipt>` after a successful decrypt (type
//! `sender` for our own devices' messages, `inactive` while passive, none
//! when active). When nothing could be read and a newly sealed copy may help,
//! a retry receipt and a plain `<ack class="message">`; otherwise the ack
//! carries `error=…`. Nothing here logs, and no error carries message bytes.

use crate::{
    device::{DeviceState, Unsaved, address_of},
    events::{ClientEvent, DecryptFailed, DecryptFailureKind, IncomingMessage},
    jid::{DEFAULT_USER_SERVER, GROUP_SERVER, Jid, MESSENGER_SERVER},
    node::Node,
    prekeys::Activity,
    resend::{Attempts, retry_receipt},
};
use messenger_protocol::e2ee_message::{
    DecodedMessage, decode_message,
    transport::decode_transport,
    wire::{Limits, Reader},
};
use messenger_signal::{
    SignalError,
    group::GroupSession,
    session,
    sender_wire::{SenderKeyDistributionMessage, SenderKeyMessage},
    store::ProtocolAddress,
    wire::CiphertextMessage,
};
use rand::{CryptoRng, RngCore};
use zeroize::Zeroizing;

/// The `error` attribute of the nack for an unreadable message. The notes
/// do not give the number the server expects; 487 is the code the reference
/// uses for stanzas it cannot handle. Unverified.
pub const NACK_ERROR: &str = "487";

/// What processing one stanza produced.
#[derive(Debug, Default)]
pub struct Processed {
    pub events: Vec<ClientEvent>,
    pub replies: Vec<Node>,
    /// The device state changed and must be stored before replying.
    pub dirty: bool,
    pub duplicate: bool,
}

/// The thread key for a chat JID: its user part, for the servers the notes
/// map (§5). `None` for anything else.
pub fn thread_key(chat: &Jid) -> Option<String> {
    let mapped = matches!(
        chat.server.as_str(),
        MESSENGER_SERVER | DEFAULT_USER_SERVER | GROUP_SERVER
    );
    (mapped && !chat.user.is_empty()).then(|| chat.user.clone())
}

fn map_signal(error: &SignalError) -> DecryptFailureKind {
    use DecryptFailureKind as K;
    match error {
        SignalError::InvalidKey(_)
        | SignalError::InvalidMessage(_)
        | SignalError::UnsupportedVersion(_) => K::MalformedCiphertext,
        SignalError::InvalidMac | SignalError::InvalidSignature => K::BadAuthentication,
        SignalError::DuplicateMessage => K::Duplicate,
        SignalError::TooFarAhead => K::TooFarAhead,
        SignalError::NoSession => K::NoSession,
        SignalError::NoSenderKey => K::NoSenderKey,
        SignalError::UntrustedIdentity => K::UntrustedIdentity,
        SignalError::MissingPreKey(_) => K::MissingPreKey,
        SignalError::DecryptionFailed => K::BadAuthentication,
        SignalError::Serialization(_) | SignalError::InvalidState(_) => K::Other,
    }
}

/// Where a message came from and which chat it belongs to.
pub(crate) struct Route {
    chat: Jid,
    sender: Jid,
    from_me: bool,
    is_group: bool,
}

fn route(node: &Node, own_user: &str) -> Option<Route> {
    let from = node.attr_jid("from")?;
    if from.server == GROUP_SERVER {
        let sender = node.attr_jid("participant")?;
        Some(Route {
            from_me: sender.user == own_user,
            chat: from.to_non_device(),
            sender,
            is_group: true,
        })
    } else if from.user == own_user {
        // Another of our own devices: the chat is the recipient. A chat with ourselves has no
        // other recipient, so a stanza that names none belongs to it.
        let chat = node
            .attr_jid("recipient")
            .map_or_else(|| Jid::new(own_user, MESSENGER_SERVER), |jid| jid.to_non_device());
        Some(Route {
            chat,
            sender: from,
            from_me: true,
            is_group: false,
        })
    } else {
        Some(Route {
            chat: from.to_non_device(),
            sender: from,
            from_me: false,
            is_group: false,
        })
    }
}

/// The chat a decoded message belongs to. A copy from our own other device carries the chat it
/// was sent to; when that is our own user, it is the chat with ourselves, whatever the stanza
/// said. Nothing else is taken from it.
pub(crate) fn chat_of(route: &Route, decoded: &DecodedMessage, own_user: &str) -> Jid {
    let to_self = route.from_me
        && !route.is_group
        && decoded
            .transport
            .dsm
            .as_ref()
            .and_then(|dsm| dsm.destination_jid.as_deref())
            .and_then(|text| Jid::parse(text).ok())
            .is_some_and(|jid| jid.user == own_user && jid.server == MESSENGER_SERVER);
    if to_self { Jid::new(own_user, MESSENGER_SERVER) } else { route.chat.clone() }
}

/// The group id as the group JID's canonical string, so a distribution's
/// `groupID` and a stanza's `from` meet in the same store slot.
fn group_key(raw: &str) -> String {
    Jid::parse(raw).map_or_else(|_| raw.to_owned(), |jid| jid.to_non_device().to_string())
}

/// What an `<enc>` yielded.
enum Decrypted {
    /// A message to show.
    Message(Box<DecodedMessage>, Zeroizing<Vec<u8>>),
    /// Decrypted, but nothing to show (a bare sender-key distribution).
    Silent,
}

struct EncOutcome {
    result: Result<Decrypted, DecryptFailureKind>,
    /// Signal state changed, whatever happened afterwards.
    state_changed: bool,
}

fn decode_plaintext(
    device: &mut DeviceState,
    plaintext: &[u8],
    sender: &ProtocolAddress,
) -> Result<Decrypted, DecryptFailureKind> {
    use DecryptFailureKind as K;
    let limits = Limits::default();
    let mut reader = Reader::new(plaintext, limits).map_err(|_| K::UndecodablePlaintext)?;
    let layer = decode_transport(&mut reader).map_err(|_| K::UndecodablePlaintext)?;
    if let Some(distribution) = &layer.meta.sender_key_distribution {
        if let (Some(group), Ok(message)) = (
            distribution.group_id.as_deref(),
            SenderKeyDistributionMessage::deserialize(&distribution.distribution_message),
        ) {
            let session = GroupSession::new(group_key(group), sender.clone());
            session
                .process_distribution_message(&mut device.stores().sender_keys, &message)
                .map_err(|e| map_signal(&e))?;
        } else {
            return Err(K::UndecodablePlaintext);
        }
    }
    if layer.application_payload.is_none() {
        return Ok(Decrypted::Silent);
    }
    decode_message(plaintext)
        .map(|decoded| Decrypted::Message(Box::new(decoded), Zeroizing::new(plaintext.to_vec())))
        .map_err(|_| K::UndecodablePlaintext)
}

fn decrypt_enc<R: RngCore + CryptoRng>(
    device: &mut DeviceState,
    enc: &Node,
    route: &Route,
    rng: &mut R,
) -> EncOutcome {
    use DecryptFailureKind as K;
    let fail = |kind| EncOutcome {
        result: Err(kind),
        state_changed: false,
    };
    if enc.attr_string("v").is_some_and(|v| v != "3") {
        return fail(K::UnsupportedEnc);
    }
    let Some(bytes) = enc.content_bytes() else {
        return fail(K::MalformedCiphertext);
    };
    let kind = enc.attr_string("type").unwrap_or_default();
    let address = address_of(&route.sender);
    let plaintext = match kind.as_str() {
        "pkmsg" | "msg" => {
            let message = match CiphertextMessage::parse(&kind, bytes) {
                Ok(message) => message,
                Err(error) => return fail(map_signal(&error)),
            };
            let mut stores = device.stores();
            match session::decrypt(
                &address,
                &message,
                &mut stores.sessions,
                &mut stores.identities,
                &mut stores.prekeys,
                rng,
            ) {
                Ok(plaintext) => plaintext,
                Err(error) => return fail(map_signal(&error)),
            }
        }
        "skmsg" => {
            let message = match SenderKeyMessage::deserialize(bytes) {
                Ok(message) => message,
                Err(error) => return fail(map_signal(&error)),
            };
            let group = GroupSession::new(group_key(&route.chat.to_string()), address.clone());
            match group.decrypt(&mut device.stores().sender_keys, &message) {
                Ok(plaintext) => plaintext,
                Err(error) => return fail(map_signal(&error)),
            }
        }
        _ => return fail(K::UnsupportedEnc),
    };
    // The Signal layer accepted the message, so its state moved on.
    EncOutcome {
        result: decode_plaintext(device, &plaintext, &address),
        state_changed: true,
    }
}

fn receipt(node: &Node, id: &str, route: &Route, activity: Activity) -> Node {
    let mut reply = Node::new("receipt").with_attr("id", id);
    if let Some(to) = node.attr("from") {
        reply = reply.with_attr("to", to.clone());
    }
    if let Some(participant) = node.attr("participant") {
        reply = reply.with_attr("participant", participant.clone());
    }
    if route.from_me {
        reply = reply.with_attr("type", "sender");
    } else if activity == Activity::Passive {
        reply = reply.with_attr("type", "inactive");
    }
    reply
}

/// Forward lifecycle changes only. The caller's account id rides in the event so the owner can
/// attach the alert to a conversation; it is never stored here. Offer payloads are never kept.
pub(crate) fn call_signal(node: &Node, own: u64) -> Option<crate::events::ClientEvent> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    if node.tag != "call" || node.children().len() != 1 { return None; }
    let action = &node.children()[0];
    let offer = match action.tag.as_str() {
        "offer" | "offer_notice" => true,
        "terminate" | "accept" | "reject" => false,
        _ => return None,
    };
    if offer && node.attr_jid("from")?.user == own.to_string() { return None; }
    let id = action.attr_string("call-id").filter(|v| !v.is_empty() && v.len() <= 256)?;
    let mut hasher = DefaultHasher::new();
    id.hash(&mut hasher);
    Some(crate::events::ClientEvent::Call {
        token: hasher.finish(), offer,
        video: action.child("video").is_some() || action.attr_string("media").as_deref() == Some("video"),
        timestamp: node.attr_string("t").and_then(|s| s.parse().ok()).unwrap_or(0),
        caller: node.attr_jid("from").and_then(|jid| jid.user.parse().ok()).unwrap_or(0),
        answered: !offer && (matches!(action.tag.as_str(), "accept" | "reject") || action.attr_string("reason")
            .is_some_and(|reason| { let r = reason.to_ascii_lowercase(); r.contains("accept") || r.contains("reject") })),
    })
}

/// The `<ack>` the server expects for a `<receipt>`, `<notification>` or `<call>` it delivered.
/// A stanza left unacknowledged is held open, and after about five minutes the server ends the
/// stream with `<stream:error><ack …/></stream:error>`. `None` for other tags or a stanza with
/// no id.
pub(crate) fn stanza_ack(node: &Node) -> Option<Node> {
    if !matches!(node.tag.as_str(), "receipt" | "notification" | "call") {
        return None;
    }
    let id = node.attr("id")?.clone();
    let mut reply = Node::new("ack")
        .with_attr("id", id)
        .with_attr("class", node.tag.clone());
    for (from, to) in [("from", "to"), ("participant", "participant"), ("type", "type")] {
        if let Some(value) = node.attr(from) {
            reply = reply.with_attr(to, value.clone());
        }
    }
    Some(reply)
}

/// Accepts delivery without having read the message.
fn ack(node: &Node, id: &str) -> Node {
    let mut reply = Node::new("ack")
        .with_attr("id", id)
        .with_attr("class", "message");
    if let Some(to) = node.attr("from") {
        reply = reply.with_attr("to", to.clone());
    }
    if let Some(participant) = node.attr("participant") {
        reply = reply.with_attr("participant", participant.clone());
    }
    reply
}

fn nack(node: &Node, id: &str) -> Node {
    ack(node, id).with_attr("error", NACK_ERROR)
}

/// Whether the sender sealing the message again could make it readable. An
/// identity we do not trust stays untrusted, and content we cannot decode
/// would be the same content.
fn repairable(kind: DecryptFailureKind) -> bool {
    use DecryptFailureKind as K;
    match kind {
        K::MalformedCiphertext | K::NoSession | K::NoSenderKey | K::MissingPreKey
        | K::BadAuthentication | K::TooFarAhead | K::Other => true,
        K::MalformedStanza | K::Unavailable | K::UnsupportedEnc | K::UntrustedIdentity
        | K::Duplicate | K::UndecodablePlaintext => false,
    }
}

fn failed(
    kind: DecryptFailureKind,
    id: Option<&str>,
    chat: Option<&Jid>,
) -> ClientEvent {
    ClientEvent::DecryptFailed(DecryptFailed {
        kind,
        message_id: id.map(str::to_owned),
        chat: chat.cloned(),
    })
}

fn message_event(route: &Route, decoded: DecodedMessage, id: &str, timestamp: Option<u64>, own_user: &str) -> ClientEvent {
    let chat = chat_of(route, &decoded, own_user);
    ClientEvent::Message(Box::new(IncomingMessage {
        thread_key: thread_key(&chat),
        chat,
        sender: route.sender.clone(),
        message_id: id.to_owned(),
        timestamp,
        from_me: route.from_me,
        is_group: route.is_group,
        forwarded: decoded.application.is_forwarded == Some(true),
        set: decoded.application.photo_set(),
        reply_to: decoded.application.quoted.and_then(|q| q.stanza_id),
        ephemeral: decoded.application.ephemeral,
        content: decoded.content,
    }))
}

/// What was opened before and never said to be saved, to be told again.
pub(crate) fn unsaved_events(device: &DeviceState) -> Vec<ClientEvent> {
    let own_user = device.account_id().to_string();
    device
        .unsaved()
        .filter_map(|kept| {
            let route = Route {
                chat: Jid::parse(&kept.chat).ok()?,
                sender: Jid::parse(&kept.sender).ok()?,
                from_me: kept.from_me,
                is_group: kept.is_group,
            };
            let decoded = decode_message(&kept.plaintext).ok()?;
            Some(message_event(&route, decoded, &kept.id, kept.timestamp, &own_user))
        })
        .collect()
}

/// Processes one `<message>` stanza.
pub(crate) fn process_message<R: RngCore + CryptoRng>(
    device: &mut DeviceState,
    node: &Node,
    activity: Activity,
    asked: &mut Attempts,
    rng: &mut R,
) -> Processed {
    use DecryptFailureKind as K;
    let mut out = Processed::default();
    let id = node.attr_string("id").filter(|id| !id.is_empty());
    let own_user = device.account_id().to_string();
    let (Some(id), Some(route)) = (id.as_deref(), route(node, &own_user)) else {
        // Without an id and a sender there is nothing to answer.
        out.events.push(failed(K::MalformedStanza, id.as_deref(), None));
        return out;
    };

    if device.has_seen(id) {
        out.duplicate = true;
        out.replies.push(receipt(node, id, &route, activity));
        return out;
    }

    let mut encs: Vec<&Node> = node.children().iter().filter(|c| c.tag == "enc").collect();
    if encs.is_empty() {
        // The server saying it has no copy is not an error of ours.
        let (kind, reply) = if node.child("unavailable").is_some() {
            (K::Unavailable, ack(node, id))
        } else {
            (K::MalformedStanza, nack(node, id))
        };
        out.events.push(failed(kind, Some(id), Some(&route.chat)));
        out.replies.push(reply);
        return out;
    }
    // Pairwise first: a distribution may ride in the same stanza.
    encs.sort_by_key(|enc| enc.attr_string("type").as_deref() == Some("skmsg"));

    let carried = match encs[..] {
        [enc] => enc.attr_string("count").and_then(|c| c.parse().ok()).unwrap_or(0),
        _ => 0,
    };
    let pairwise = encs.iter().any(|enc| enc.attr_string("type").as_deref() != Some("skmsg"));
    let mut shown = false;
    let mut first_failure = None;
    for enc in encs {
        let outcome = decrypt_enc(device, enc, &route, rng);
        out.dirty |= outcome.state_changed;
        match outcome.result {
            Ok(Decrypted::Message(decoded, plaintext)) => {
                shown = true;
                let timestamp = node.attr_string("t").and_then(|t| t.parse().ok());
                device.keep_unsaved(Unsaved {
                    chat: route.chat.to_string(),
                    sender: route.sender.to_string(),
                    from_me: route.from_me,
                    is_group: route.is_group,
                    id: id.to_owned(),
                    timestamp,
                    plaintext: plaintext.to_vec(),
                });
                out.events.push(message_event(&route, *decoded, id, timestamp, &own_user));
            }
            Ok(Decrypted::Silent) => {}
            // An old copy says nothing about the rest of the stanza.
            Err(K::Duplicate) if first_failure.is_some() => {}
            Err(kind) => first_failure = first_failure.filter(|f| *f != K::Duplicate).or(Some(kind)),
        }
    }
    if let Some(kind) = first_failure {
        out.events.push(failed(kind, Some(id), Some(&route.chat)));
    }
    // A distribution that opened next to a message that did not is no reason to
    // call the message read.
    match first_failure.filter(|kind| !shown && *kind != K::Duplicate) {
        None => {
            device.remember_message(id);
            out.dirty = true;
            out.replies.push(receipt(node, id, &route, activity));
        }
        Some(kind) if repairable(kind) => {
            if let Some(count) = asked.next(&route.sender, id, carried) {
                // The first request goes without keys unless there is plainly
                // nothing to seal with: often only our group key is behind.
                let keys = count > 1 || kind == K::NoSession || (kind == K::NoSenderKey && !pairwise);
                out.replies.push(retry_receipt(device, node, id, count, keys, rng));
                out.dirty |= keys;
            }
            out.replies.push(ack(node, id));
        }
        Some(_) => out.replies.push(nack(node, id)),
    }
    out
}

#[test]
fn incoming_offer_is_distinct_from_answer_or_own_echo() {
    let call = |sender: &str, action: &str| Node::new("call")
        .with_attr("from", crate::jid::Jid::messenger(sender, 1)).with_attr("t","123")
        .with_children(vec![Node::new(action).with_attr("call-id","test").with_children(vec![Node::new("video")])]);
    use crate::events::ClientEvent;
    assert!(matches!(call_signal(&call("2","offer"),1),Some(ClientEvent::Call {offer:true,video:true,timestamp:123,..})));
    assert!(call_signal(&call("1","offer"),1).is_none());
    assert!(matches!(call_signal(&call("2","accept"),1),Some(ClientEvent::Call {offer:false,..})));
    assert!(call_signal(&call("2","transport"),1).is_none());
    assert!(matches!(call_signal(&call("2","offer"),1),Some(ClientEvent::Call {caller:2,answered:false,..})));
    assert!(matches!(call_signal(&call("2","reject"),1),Some(ClientEvent::Call {answered:true,..})));
    assert!(matches!(call_signal(&call("2","terminate"),1),Some(ClientEvent::Call {offer:false,answered:false,..})));
    let elsewhere = Node::new("call").with_attr("from", crate::jid::Jid::messenger("2", 1))
        .with_children(vec![Node::new("terminate").with_attr("call-id","x").with_attr("reason","accepted_elsewhere")]);
    assert!(matches!(call_signal(&elsewhere,1),Some(ClientEvent::Call {answered:true,..})));
}
