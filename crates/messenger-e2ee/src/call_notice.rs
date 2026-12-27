//! What `<notification type="fb:call">` says of a call in an encrypted chat: that one started, or how
//! it ended.
//!
//! The form was seen on a live account on 2026-12-28. The one child is `<call_event>`: `jid` is the
//! chat, `event_actor_id` who called, `call_type` "voice" or video, `event_type` "started", "ended"
//! or "missed", `duration` the seconds since it started, ringing included, `parent_id` the notice
//! that began it.
//!
//! `Debug` hides every id.

use crate::{
    jid::{DEFAULT_USER_SERVER, GROUP_SERVER, MESSENGER_SERVER},
    node::Node,
};
use std::{fmt, hash::{DefaultHasher, Hash, Hasher}};

/// Longest stanza id kept.
const MAX_ID_BYTES: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallState {
    Started,
    Ended,
    Missed,
}

#[derive(Clone, PartialEq, Eq)]
pub struct CallNotice {
    /// The same for every notice of one call.
    pub token: u64,
    /// The stanza's id: one notice, once.
    pub id: String,
    /// The other person's account id, or the group's.
    pub chat: String,
    pub group: bool,
    pub actor: String,
    /// Whether this account called, from any device.
    pub from_me: bool,
    pub video: bool,
    pub state: CallState,
    /// How long it lasted, ringing included.
    pub seconds: u32,
    /// The stanza's `t`, Unix seconds.
    pub timestamp: u64,
}

impl fmt::Debug for CallNotice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallNotice").field("state", &self.state).field("video", &self.video).finish_non_exhaustive()
    }
}

fn decimal(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

fn plain(id: &str, longest: usize) -> bool {
    !id.is_empty() && id.len() <= longest && !id.chars().any(char::is_control)
}

/// `None` for any other stanza, and for a notice whose chat, caller, id, time or event cannot be
/// read. `own` is this account.
pub(crate) fn decode(node: &Node, own: u64) -> Option<CallNotice> {
    if node.tag != "notification" || node.attr_string("type").as_deref() != Some("fb:call") {
        return None;
    }
    let event = node.child("call_event")?;
    let id = node.attr_string("id").filter(|id| plain(id, MAX_ID_BYTES))?;
    let chat = event.attr_jid("jid").filter(|jid| decimal(&jid.user))?;
    let group = match chat.server.as_str() {
        GROUP_SERVER => true,
        MESSENGER_SERVER | DEFAULT_USER_SERVER => false,
        _ => return None,
    };
    let actor = event.attr_jid("event_actor_id").filter(|jid| jid.server != GROUP_SERVER && decimal(&jid.user))?.user;
    let state = match event.attr_string("event_type")?.as_str() {
        "started" => CallState::Started,
        "ended" => CallState::Ended,
        "missed" => CallState::Missed,
        _ => return None,
    };
    let timestamp = node.attr_string("t")?.parse::<u64>().ok()
        .filter(|t| *t > 0 && *t <= i64::MAX as u64 / 1000)?;
    let mut hasher = DefaultHasher::new();
    // A notice that began a call is named by those that follow.
    match event.attr_string("parent_id").filter(|id| plain(id, MAX_ID_BYTES)) {
        Some(parent) => parent.hash(&mut hasher),
        None => id.hash(&mut hasher),
    }
    Some(CallNotice {
        token: hasher.finish(),
        from_me: actor == own.to_string(),
        chat: chat.user, group, actor, id, state, timestamp,
        video: event.attr_string("call_type").is_some_and(|kind| kind != "voice"),
        seconds: event.attr_string("duration").and_then(|s| s.parse().ok()).unwrap_or(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jid::Jid;

    const OWN: u64 = 300_000_000_000_003;
    const OTHER: &str = "400000000000004";

    fn stanza(id: &str, actor: &str, kind: &str, parent: Option<&str>) -> Node {
        let mut event = Node::new("call_event")
            .with_attr("call_type", "voice")
            .with_attr("duration", if kind == "started" { "0" } else { "33" })
            .with_attr("event_actor_id", Jid::new(actor, MESSENGER_SERVER))
            .with_attr("event_time", "1700000000123")
            .with_attr("event_type", kind)
            .with_attr("jid", Jid::new(OTHER, MESSENGER_SERVER))
            .with_attr("server_info_data", "R0FO+x/A");
        if let Some(parent) = parent {
            event = event.with_attr("parent_id", parent);
        }
        Node::new("notification")
            .with_attr("from", Jid::new(actor, MESSENGER_SERVER))
            .with_attr("type", "fb:call")
            .with_attr("id", id)
            .with_attr("t", "1700000000")
            .with_children(vec![event])
    }

    #[test]
    fn a_call_is_told_from_its_start_to_its_end() {
        let started = decode(&stanza("7", OTHER, "started", None), OWN).unwrap();
        assert_eq!((started.state, started.from_me, started.group, started.video, started.seconds),
            (CallState::Started, false, false, false, 0));
        assert_eq!((started.chat.as_str(), started.timestamp), (OTHER, 1_700_000_000));
        let ended = decode(&stanza("8", OTHER, "missed", Some("7")), OWN).unwrap();
        assert_eq!((ended.state, ended.seconds, ended.token), (CallState::Missed, 33, started.token));
        let ours = decode(&stanza("9", &OWN.to_string(), "ended", Some("6")), OWN).unwrap();
        assert!(ours.from_me && ours.chat == OTHER && ours.token != started.token);
    }

    #[test]
    fn an_unreadable_notice_says_nothing() {
        let good = || stanza("7", OTHER, "started", None);
        for attr in ["type", "id", "t"] {
            let mut node = good();
            node.attrs.retain(|(name, _)| name != attr);
            assert!(decode(&node, OWN).is_none(), "{attr}");
        }
        for (attr, value) in [("jid", Jid::new("x", MESSENGER_SERVER)), ("jid", Jid::new(OTHER, "newsletter")),
            ("event_actor_id", Jid::new("7", GROUP_SERVER))] {
            let mut event = good().children()[0].clone();
            event.attrs.retain(|(name, _)| name != attr);
            assert!(decode(&good().with_children(vec![event.clone()]), OWN).is_none(), "no {attr}");
            assert!(decode(&good().with_children(vec![event.with_attr(attr, value)]), OWN).is_none(), "{attr}");
        }
        assert!(decode(&stanza("7", OTHER, "ringing", None), OWN).is_none());
        assert!(decode(&good().with_children(Vec::new()), OWN).is_none());
        assert!(!format!("{:?}", decode(&good(), OWN).unwrap()).contains(OTHER));
    }
}
