//! Typing, delivery and read receipts. Shapes follow the public whatsmeow presence and
//! receipt descriptions, with no global presence updates. In a group the stanza
//! goes to the group and `participant` names the person it is about.
//! Callers must check the account's sharing preference and message ownership.

use crate::{
    client::Client,
    events::ClientEvent,
    group,
    jid::{GROUP_SERVER, Jid, MESSENGER_SERVER},
    node::Node,
};
use messenger_protocol::connector::Transport;
use std::fmt;

pub const MAX_READ_IDS: usize = 50;

#[derive(Clone, PartialEq, Eq)]
pub enum ChatActivity {
    /// `chat` is an account id or a [`group::address`]. `member` says who types
    /// in a group; it is `None` one to one and when we are the one typing.
    Typing { chat: String, member: Option<String>, active: bool },
    /// Received: the other person, or `member` of a group, read our `ids`. Sent: we
    /// read `ids`, which in a group were all written by `member`.
    Read { chat: String, member: Option<String>, ids: Vec<String> },
    /// Received only: a device of the other person, or of `member` of a group, has our `ids`.
    Delivered { chat: String, member: Option<String>, ids: Vec<String> },
}

impl fmt::Debug for ChatActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Typing { active, .. } => f.debug_tuple("Typing").field(active).finish(),
            Self::Read { ids, .. } => f.debug_struct("Read").field("count", &ids.len()).finish(),
            Self::Delivered { ids, .. } => f.debug_struct("Delivered").field("count", &ids.len()).finish(),
        }
    }
}

fn valid_peer(id: &str, account: u64) -> bool {
    id.len() <= 20
        && id
            .parse::<u64>()
            .is_ok_and(|n| n != 0 && n != account && n.to_string() == id)
}

fn valid_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= 512 && !id.chars().any(char::is_control)
}

/// The messages a receipt names: its own `id`, then a bounded `<list>`.
fn receipt_ids(node: &Node) -> Option<Vec<String>> {
    let mut ids = vec![node.attr_string("id").filter(|id| valid_id(id))?];
    if let Some(list) = node.child("list") {
        for item in list.children().iter().take(MAX_READ_IDS - 1) {
            if item.tag == "item"
                && let Some(id) = item.attr_string("id").filter(|id| valid_id(id))
            {
                ids.push(id);
            }
        }
    }
    Some(ids)
}

pub(crate) fn incoming(node: &Node, account: u64) -> Option<ClientEvent> {
    let from = node.attr_jid("from")?;
    let (chat, member) = if from.server == GROUP_SERVER {
        let member = node.attr_jid("participant")?;
        if member.server != MESSENGER_SERVER || !valid_peer(&member.user, account) {
            return None;
        }
        (group::address(&from.user), Some(member.user))
    } else if from.server == MESSENGER_SERVER
        && valid_peer(&from.user, account)
        && node.attr("participant").is_none()
    {
        (from.user, None)
    } else {
        return None;
    };
    group::chat(&chat)?;
    let activity = match node.tag.as_str() {
        "chatstate" => {
            let [state] = node.children() else {
                return None;
            };
            let active = match state.tag.as_str() {
                "composing" => true,
                "paused" => false,
                _ => return None,
            };
            ChatActivity::Typing { chat, member, active }
        }
        "receipt" if node.attr_string("type").as_deref() == Some("read") => {
            ChatActivity::Read { chat, member, ids: receipt_ids(node)? }
        }
        // No type at all is delivery. Every other type, known or not, says something else.
        "receipt" if node.attr("type").is_none() => ChatActivity::Delivered { chat, member, ids: receipt_ids(node)? },
        _ => return None,
    };
    Some(ClientEvent::ChatActivity(activity))
}

impl<T: Transport> Client<T> {
    /// Best effort. There is no queue for a later connection.
    pub fn send_chat_activity(&mut self, activity: &ChatActivity, seconds: u64) -> bool {
        if !self.is_online() {
            return false;
        }
        let account = self.device().account_id();
        let (ChatActivity::Typing { chat, .. } | ChatActivity::Read { chat, .. } | ChatActivity::Delivered { chat, .. }) = activity;
        let Some(to) = group::chat(chat) else { return false };
        let in_group = to.server == GROUP_SERVER;
        if !in_group && !valid_peer(chat, account) {
            return false;
        }
        let stanza = match activity {
            ChatActivity::Delivered { .. } => return false,
            ChatActivity::Typing { active, .. } => Node::new("chatstate")
                .with_attr("to", to)
                .with_children(vec![Node::new(if *active {
                    "composing"
                } else {
                    "paused"
                })]),
            ChatActivity::Read { ids, member, .. } => {
                if seconds == 0
                    || ids.is_empty()
                    || ids.len() > MAX_READ_IDS
                    || !ids.iter().all(|id| valid_id(id))
                    || member.is_some() != in_group
                    || member.as_ref().is_some_and(|m| !valid_peer(m, account))
                {
                    return false;
                }
                let mut receipt = Node::new("receipt")
                    .with_attr("to", to)
                    .with_attr("type", "read")
                    .with_attr("id", ids[0].as_str())
                    .with_attr("t", seconds.to_string());
                if let Some(member) = member {
                    receipt = receipt.with_attr("participant", Jid::new(member.as_str(), MESSENGER_SERVER));
                }
                if ids.len() > 1 {
                    let rest = ids[1..]
                        .iter()
                        .map(|id| Node::new("item").with_attr("id", id.as_str()))
                        .collect();
                    receipt = receipt.with_children(vec![Node::new("list").with_children(rest)]);
                }
                receipt
            }
        };
        if self.send(&stanza).is_err() {
            return false;
        }
        self.settle();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_valid_peer_activity_is_emitted_and_debug_is_redacted() {
        let state = |peer: Jid, kind: &str| {
            Node::new("chatstate")
                .with_attr("from", peer)
                .with_children(vec![Node::new(kind)])
        };
        for peer in [
            Jid::new("123", "g.us"),
            Jid::messenger("456", 1),
            Jid::messenger("fake", 3),
        ] {
            assert!(incoming(&state(peer, "composing"), 456).is_none());
        }
        let peer = Jid::messenger("123", 3);
        for (kind, active) in [("composing", true), ("paused", false)] {
            let event = incoming(&state(peer.clone(), kind), 456).unwrap();
            assert_eq!(
                event,
                ClientEvent::ChatActivity(ChatActivity::Typing {
                    chat: "123".into(),
                    member: None,
                    active
                })
            );
            assert!(!format!("{event:?}").contains("123"));
        }
        assert!(incoming(&state(peer.clone(), "unknown"), 456).is_none());
        let receipt = Node::new("receipt")
            .with_attr("from", peer)
            .with_attr("id", "synthetic-id")
            .with_children(vec![
                Node::new("list").with_children(vec![Node::new("item").with_attr("id", "another")]),
            ]);
        assert!(incoming(&receipt.clone().with_attr("type", "read-self"), 456).is_none());
        let event = incoming(&receipt.with_attr("type", "read"), 456).unwrap();
        assert_eq!(
            event,
            ClientEvent::ChatActivity(ChatActivity::Read {
                chat: "123".into(),
                member: None,
                ids: vec!["synthetic-id".into(), "another".into()]
            })
        );
        assert!(!format!("{event:?}").contains("synthetic-id"));
    }

    #[test]
    fn a_receipt_with_no_type_from_another_person_is_delivery() {
        let receipt = |from: Jid| Node::new("receipt").with_attr("from", from).with_attr("id", "synthetic-1")
            .with_children(vec![Node::new("list").with_children(
                (0..80).map(|n| Node::new("item").with_attr("id", format!("synthetic-more-{n}"))).collect())]);
        let delivered = |node: &Node| match incoming(node, 456) {
            Some(ClientEvent::ChatActivity(ChatActivity::Delivered { chat, member, ids })) => Some((chat, member, ids)),
            _ => None,
        };
        let (chat, member, ids) = delivered(&receipt(Jid::messenger("123", 3))).unwrap();
        assert_eq!((chat.as_str(), member), ("123", None));
        assert_eq!((ids.len(), ids[0].as_str(), ids[1].as_str()), (MAX_READ_IDS, "synthetic-1", "synthetic-more-0"));
        let group = receipt(Jid::new("77", "g.us")).with_attr("participant", Jid::messenger("123", 3));
        let (chat, member, _) = delivered(&group).unwrap();
        assert_eq!((chat.as_str(), member.as_deref()), ("77@g.us", Some("123")));
        // Our own other devices, alone or in a group, and a group receipt that names nobody.
        for own in [receipt(Jid::messenger("456", 1)), receipt(Jid::new("77", "g.us")),
            receipt(Jid::new("77", "g.us")).with_attr("participant", Jid::messenger("456", 1))] {
            assert_eq!(incoming(&own, 456), None);
        }
        // Every other type says something else.
        for kind in ["sender", "retry", "inactive", "played", "server-error", "read-self", ""] {
            assert!(delivered(&receipt(Jid::messenger("123", 3)).with_attr("type", kind)).is_none(), "{kind}");
        }
        assert!(delivered(&Node::new("receipt").with_attr("from", Jid::messenger("123", 3))).is_none(), "no ID");
        let event = incoming(&receipt(Jid::messenger("123", 3)), 456).unwrap();
        assert!(!format!("{event:?}").contains("synthetic"));
    }

    #[test]
    fn a_group_names_who_types_and_who_read() {
        let state = |participant: Option<Jid>| {
            let node = Node::new("chatstate")
                .with_attr("from", Jid::new("77", "g.us"))
                .with_children(vec![Node::new("composing")]);
            match participant {
                Some(jid) => node.with_attr("participant", jid),
                None => node,
            }
        };
        let typing = incoming(&state(Some(Jid::messenger("123", 3))), 456).unwrap();
        assert_eq!(
            typing,
            ClientEvent::ChatActivity(ChatActivity::Typing {
                chat: "77@g.us".into(),
                member: Some("123".into()),
                active: true
            })
        );
        assert!(!format!("{typing:?}").contains("77") && !format!("{typing:?}").contains("123"));
        // Nobody named, ourselves on another device, or an address we do not know.
        for who in [None, Some(Jid::messenger("456", 1)), Some(Jid::new("123", "lid"))] {
            assert!(incoming(&state(who), 456).is_none());
        }
        let read = Node::new("receipt")
            .with_attr("from", Jid::new("77", "g.us"))
            .with_attr("participant", Jid::messenger("123", 3))
            .with_attr("type", "read")
            .with_attr("id", "synthetic-id");
        assert_eq!(
            incoming(&read, 456),
            Some(ClientEvent::ChatActivity(ChatActivity::Read {
                chat: "77@g.us".into(),
                member: Some("123".into()),
                ids: vec!["synthetic-id".into()]
            }))
        );
    }
}
