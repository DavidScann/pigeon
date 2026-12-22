//! The `encrypt` IQs: prekey count query and prekey upload, plus the
//! presence IQ that follows (research notes §2.4).

use crate::{
    device::DeviceState,
    jid::{DEFAULT_USER_SERVER, Jid},
    node::Node,
};
use messenger_signal::KeyPair;

/// Upload more prekeys when the server holds fewer than this.
pub const MIN_SERVER_PREKEYS: u32 = 5;
/// The Djb key-type byte.
pub(crate) const KEY_TYPE_DJB: u8 = 0x05;

pub(crate) fn iq(id: &str, xmlns: &str, kind: &str) -> Node {
    Node::new("iq")
        .with_attr("id", id)
        .with_attr("xmlns", xmlns)
        .with_attr("type", kind)
        .with_attr("to", Jid::server_only(DEFAULT_USER_SERVER))
}

/// `<iq xmlns="encrypt" type="get"><count/></iq>`
pub fn count_query(id: &str) -> Node {
    iq(id, "encrypt", "get").with_children(vec![Node::new("count")])
}

/// The server's prekey count from the answer to [`count_query`].
pub fn parse_count_reply(node: &Node) -> Option<u32> {
    if node.attr_string("type").as_deref() != Some("result") {
        return None;
    }
    node.child("count")?.attr_string("value")?.parse().ok()
}

/// How an IQ was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IqOutcome {
    Result,
    Error { code: Option<u32> },
}

/// `Some` for an `<iq type="result|error">`.
pub fn iq_outcome(node: &Node) -> Option<IqOutcome> {
    match node.attr_string("type")?.as_str() {
        "result" => Some(IqOutcome::Result),
        "error" => Some(IqOutcome::Error {
            code: node
                .child("error")
                .and_then(|e| e.attr_string("code"))
                .and_then(|c| c.parse().ok()),
        }),
        _ => None,
    }
}

/// Prekey ids and the signed-prekey id are three bytes on the wire.
pub(crate) fn id_bytes(id: u32) -> Vec<u8> {
    id.to_be_bytes()[1..].to_vec()
}

/// The upload IQ: registration id, key type, identity, the one-time keys,
/// and the signed prekey with its signature.
pub fn upload_request(id: &str, device: &DeviceState, keys: &[(u32, &KeyPair)]) -> Node {
    let list: Vec<Node> = keys
        .iter()
        .map(|(key_id, key)| {
            Node::new("key").with_children(vec![
                Node::new("id").with_bytes(id_bytes(*key_id)),
                Node::new("value").with_bytes(key.public().raw().to_vec()),
            ])
        })
        .collect();
    let signed = device.signed_prekey();
    iq(id, "encrypt", "set").with_children(vec![
        Node::new("registration").with_bytes(device.registration_id().to_be_bytes().to_vec()),
        Node::new("type").with_bytes(vec![KEY_TYPE_DJB]),
        Node::new("identity").with_bytes(device.identity_public().raw().to_vec()),
        Node::new("list").with_children(list),
        Node::new("skey").with_children(vec![
            Node::new("id").with_bytes(id_bytes(signed.id)),
            Node::new("value").with_bytes(signed.key.public().raw().to_vec()),
            Node::new("signature").with_bytes(signed.signature.clone()),
        ]),
    ])
}

/// The IQ that removes this device from the account (research notes §7):
/// `<iq xmlns="fbid:devices" type="set"><remove id=N><identity>…</identity></remove></iq>`.
/// Whether `<identity>` takes the raw 32-byte key is unverified.
pub fn remove_device_request(id: &str, device_id: u16, identity: &[u8; 32]) -> Node {
    iq(id, "fbid:devices", "set").with_children(vec![
        Node::new("remove")
            .with_attr("id", device_id.to_string())
            .with_children(vec![Node::new("identity").with_bytes(identity.to_vec())]),
    ])
}

/// How the device presents itself after connecting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Activity {
    /// `<passive/>`. The default: whether `<active/>` silences the phone's
    /// push notifications is unverified (notes §7), so do not risk it.
    #[default]
    Passive,
    /// `<active/>`, as whatsmeow does after connecting.
    Active,
}

/// `<iq xmlns="passive" type="set"><passive/>|<active/></iq>`
pub fn presence_request(id: &str, activity: Activity) -> Node {
    let child = match activity {
        Activity::Passive => "passive",
        Activity::Active => "active",
    };
    iq(id, "passive", "set").with_children(vec![Node::new(child)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{self, Limits};
    use rand::rngs::OsRng;

    #[test]
    fn count_reply_and_iq_outcomes_parse() {
        let reply = Node::new("iq")
            .with_attr("type", "result")
            .with_children(vec![Node::new("count").with_attr("value", "3")]);
        assert_eq!(parse_count_reply(&reply), Some(3));
        assert_eq!(iq_outcome(&reply), Some(IqOutcome::Result));
        let error = Node::new("iq")
            .with_attr("type", "error")
            .with_children(vec![Node::new("error").with_attr("code", "406")]);
        assert_eq!(parse_count_reply(&error), None);
        assert_eq!(iq_outcome(&error), Some(IqOutcome::Error { code: Some(406) }));
        assert_eq!(iq_outcome(&Node::new("iq").with_attr("type", "get")), None);
    }

    #[test]
    fn upload_round_trips_the_codec_and_carries_the_documented_fields() {
        let device = DeviceState::generate(1, &mut OsRng);
        let pending = device.pending_prekeys(3);
        let node = upload_request("u1", &device, &pending);
        let decoded = node::decode(&node::encode(&node).unwrap(), &Limits::default()).unwrap();
        assert_eq!(decoded, node);
        assert_eq!(decoded.attr_string("xmlns").as_deref(), Some("encrypt"));
        assert_eq!(decoded.attr_string("type").as_deref(), Some("set"));
        let bytes = |tag: &str| decoded.child(tag).unwrap().content_bytes().unwrap().to_vec();
        assert_eq!(bytes("registration"), device.registration_id().to_be_bytes());
        assert_eq!(bytes("type"), [5]);
        assert_eq!(bytes("identity"), device.identity_public().raw());
        let list = decoded.child("list").unwrap();
        assert_eq!(list.children().len(), 3);
        let first = &list.children()[0];
        assert_eq!(first.child("id").unwrap().content_bytes().unwrap(), [0, 0, 1]);
        assert_eq!(first.child("value").unwrap().content_bytes().unwrap().len(), 32);
        let skey = decoded.child("skey").unwrap();
        assert_eq!(skey.child("id").unwrap().content_bytes().unwrap(), [0, 0, 1]);
        assert_eq!(skey.child("signature").unwrap().content_bytes().unwrap().len(), 64);
    }

    #[test]
    fn presence_defaults_to_passive() {
        assert_eq!(Activity::default(), Activity::Passive);
        let passive = presence_request("p", Activity::Passive);
        assert!(passive.child("passive").is_some() && passive.child("active").is_none());
        assert!(presence_request("p", Activity::Active).child("active").is_some());
    }
}
