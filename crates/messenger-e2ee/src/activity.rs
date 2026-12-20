//! One-to-one typing and read receipts. Shapes follow the public whatsmeow
//! presence and receipt descriptions, with no group or global presence updates.
//! Callers must check the account's sharing preference and message ownership.

use crate::{
    client::Client,
    events::ClientEvent,
    jid::{Jid, MESSENGER_SERVER},
    node::Node,
};
use messenger_protocol::connector::Transport;
use std::fmt;

pub const MAX_READ_IDS: usize = 50;

#[derive(Clone, PartialEq, Eq)]
pub enum ChatActivity {
    Typing { peer: String, active: bool },
    Read { peer: String, ids: Vec<String> },
}

impl fmt::Debug for ChatActivity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Typing { active, .. } => f.debug_tuple("Typing").field(active).finish(),
            Self::Read { ids, .. } => f.debug_struct("Read").field("count", &ids.len()).finish(),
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

pub(crate) fn incoming(node: &Node, account: u64) -> Option<ClientEvent> {
    let from = node.attr_jid("from")?;
    if from.server != MESSENGER_SERVER
        || !valid_peer(&from.user, account)
        || node.attr("participant").is_some()
    {
        return None;
    }
    let peer = from.user;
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
            ChatActivity::Typing { peer, active }
        }
        "receipt" if node.attr_string("type").as_deref() == Some("read") => {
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
            ChatActivity::Read { peer, ids }
        }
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
        let peer = match activity {
            ChatActivity::Typing { peer, .. } | ChatActivity::Read { peer, .. } => peer,
        };
        if !valid_peer(peer, self.device().account_id()) {
            return false;
        }
        let to = Jid::new(peer, MESSENGER_SERVER);
        let stanza = match activity {
            ChatActivity::Typing { active, .. } => Node::new("chatstate")
                .with_attr("to", to)
                .with_children(vec![Node::new(if *active {
                    "composing"
                } else {
                    "paused"
                })]),
            ChatActivity::Read { ids, .. } => {
                if seconds == 0
                    || ids.is_empty()
                    || ids.len() > MAX_READ_IDS
                    || !ids.iter().all(|id| valid_id(id))
                {
                    return false;
                }
                let mut receipt = Node::new("receipt")
                    .with_attr("to", to)
                    .with_attr("type", "read")
                    .with_attr("id", ids[0].as_str())
                    .with_attr("t", seconds.to_string());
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
                    peer: "123".into(),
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
        assert!(incoming(&receipt, 456).is_none());
        assert!(incoming(&receipt.clone().with_attr("type", "read-self"), 456).is_none());
        let event = incoming(&receipt.with_attr("type", "read"), 456).unwrap();
        assert_eq!(
            event,
            ClientEvent::ChatActivity(ChatActivity::Read {
                peer: "123".into(),
                ids: vec!["synthetic-id".into(), "another".into()]
            })
        );
        assert!(!format!("{event:?}").contains("synthetic-id"));
    }
}
