//! What a group's `<notification type="w:gp2">` says changed, for the line a chat shows.
//!
//! The form follows the public whatsmeow client: the group is `from`, whoever did it is
//! `participant`, and the children are `<add>`, `<remove>`, `<promote>`, `<demote>` (each with
//! `<participant jid>`s) and `<subject subject>`. None of it has been seen on a live Messenger
//! account. Anything else, and anything unclear, says nothing: there is no line for it.
//!
//! Reading a notice only looks at it. The acknowledgement and the forgetting of recipients
//! happen in the client, whatever this returns.
//!
//! `Debug` hides every id and name.

use crate::{
    group::MAX_MEMBERS,
    jid::{DEFAULT_USER_SERVER, GROUP_SERVER, MESSENGER_SERVER},
    node::Node,
};
use std::{collections::BTreeSet, fmt};

/// Longest stanza id kept.
const MAX_ID_BYTES: usize = 128;
/// Longest group name read from a notice, before it is cut for showing.
const MAX_NAME_BYTES: usize = 4096;
/// Most children of one notice that are looked at.
const MAX_CHANGES: usize = 8;

/// One change that a notice states. The people are decimal account ids, never empty, and
/// never partly read.
#[derive(Clone, PartialEq, Eq)]
pub enum GroupEvent {
    /// Whoever did it added these others.
    Added(Vec<String>),
    /// Whoever did it came in alone, as by a link.
    Joined,
    /// Whoever did it removed these others.
    Removed(Vec<String>),
    /// Whoever did it went.
    Left,
    Renamed(String),
    /// These are now admins, or no longer.
    Admins { people: Vec<String>, made: bool },
}

#[derive(Clone, PartialEq, Eq)]
pub struct GroupNotice {
    /// The group's id, which is the chat's thread id.
    pub group: String,
    /// The stanza's id: one notice, once.
    pub id: String,
    /// Who made the change.
    pub actor: String,
    /// The stanza's `t`, Unix seconds.
    pub timestamp: u64,
    /// Each change with its place among the notice's children.
    pub changes: Vec<(usize, GroupEvent)>,
}

impl fmt::Debug for GroupNotice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GroupNotice").field("changes", &self.changes.len()).finish_non_exhaustive()
    }
}

fn decimal(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

fn person(node: &Node, attr: &str) -> Option<String> {
    let jid = node.attr_jid(attr)?;
    (matches!(jid.server.as_str(), MESSENGER_SERVER | DEFAULT_USER_SERVER) && decimal(&jid.user))
        .then_some(jid.user)
}

/// Every `<participant jid>` of `node`, or `None` when there is none, too many, or one that
/// cannot be read: a line about part of the people would mislead.
fn people(node: &Node) -> Option<Vec<String>> {
    let (mut seen, mut found) = (BTreeSet::new(), Vec::new());
    for child in node.children().iter().filter(|child| child.tag == "participant") {
        let id = person(child, "jid")?;
        if seen.insert(id.clone()) {
            if found.len() == MAX_MEMBERS {
                return None;
            }
            found.push(id);
        }
    }
    (!found.is_empty()).then_some(found)
}

fn event(child: &Node, actor: &str) -> Option<GroupEvent> {
    let themself = |people: &[String]| people.len() == 1 && people[0] == actor;
    let among = |people: &[String]| people.iter().any(|id| id == actor);
    match child.tag.as_str() {
        "add" => {
            let people = people(child)?;
            if themself(&people) { Some(GroupEvent::Joined) }
            else { (!among(&people)).then_some(GroupEvent::Added(people)) }
        }
        "remove" => {
            let people = people(child)?;
            if themself(&people) { Some(GroupEvent::Left) }
            else { (!among(&people)).then_some(GroupEvent::Removed(people)) }
        }
        "promote" | "demote" => {
            Some(GroupEvent::Admins { people: people(child)?, made: child.tag == "promote" })
        }
        "subject" => {
            let name = child.attr_string("subject")?;
            (!name.trim().is_empty() && name.len() <= MAX_NAME_BYTES).then_some(GroupEvent::Renamed(name))
        }
        _ => None,
    }
}

/// `None` for any other stanza, and for a notice without a readable group, actor, id, time or
/// change.
pub(crate) fn decode(node: &Node) -> Option<GroupNotice> {
    if node.tag != "notification" || node.attr_string("type").as_deref() != Some("w:gp2") {
        return None;
    }
    let group = node.attr_jid("from").filter(|jid| jid.server == GROUP_SERVER && decimal(&jid.user))?;
    let id = node.attr_string("id")
        .filter(|id| !id.is_empty() && id.len() <= MAX_ID_BYTES && !id.chars().any(char::is_control))?;
    let actor = person(node, "participant")?;
    // Seconds that still fit a signed count of milliseconds.
    let timestamp = node.attr_string("t")?.parse::<u64>().ok()
        .filter(|t| *t > 0 && *t <= i64::MAX as u64 / 1000)?;
    let changes: Vec<(usize, GroupEvent)> = node.children().iter().take(MAX_CHANGES).enumerate()
        .filter_map(|(at, child)| Some((at, event(child, &actor)?)))
        .collect();
    (!changes.is_empty()).then_some(GroupNotice { group: group.user, id, actor, timestamp, changes })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::jid::Jid;

    const ACTOR: &str = "300000000000003";
    const OTHER: &str = "400000000000004";
    const THIRD: &str = "500000000000005";

    fn user(id: &str) -> Jid {
        Jid::new(id, MESSENGER_SERVER)
    }

    fn list(tag: &str, ids: &[&str]) -> Node {
        Node::new(tag).with_children(
            ids.iter().map(|id| Node::new("participant").with_attr("jid", user(id))).collect(),
        )
    }

    fn stanza(children: Vec<Node>) -> Node {
        Node::new("notification")
            .with_attr("type", "w:gp2")
            .with_attr("id", "n-1")
            .with_attr("from", Jid::new("77", GROUP_SERVER))
            .with_attr("participant", user(ACTOR))
            .with_attr("t", "1700000000")
            .with_children(children)
    }

    fn events(child: Node) -> Vec<GroupEvent> {
        decode(&stanza(vec![child])).map_or_else(Vec::new, |n| n.changes.into_iter().map(|c| c.1).collect())
    }

    fn without(mut node: Node, attr: &str) -> Node {
        node.attrs.retain(|(key, _)| key != attr);
        node
    }

    #[test]
    fn each_known_change_is_read() {
        let ids = |ids: &[&str]| ids.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert!(events(list("add", &[OTHER, THIRD, OTHER])) == [GroupEvent::Added(ids(&[OTHER, THIRD]))]);
        assert!(events(list("add", &[ACTOR])) == [GroupEvent::Joined]);
        assert!(events(list("remove", &[OTHER])) == [GroupEvent::Removed(ids(&[OTHER]))]);
        assert!(events(list("remove", &[ACTOR])) == [GroupEvent::Left]);
        assert!(events(list("promote", &[OTHER])) == [GroupEvent::Admins { people: ids(&[OTHER]), made: true }]);
        assert!(events(list("demote", &[ACTOR])) == [GroupEvent::Admins { people: ids(&[ACTOR]), made: false }]);
        let renamed = Node::new("subject").with_attr("subject", "Synthetic name");
        assert!(events(renamed) == [GroupEvent::Renamed("Synthetic name".into())]);

        let found = decode(&stanza(vec![Node::new("locked"), list("add", &[OTHER])])).unwrap();
        assert_eq!((found.group.as_str(), found.id.as_str(), found.actor.as_str()), ("77", "n-1", ACTOR));
        assert_eq!((found.timestamp, found.changes.len(), found.changes[0].0), (1_700_000_000, 1, 1));
        assert!(!format!("{found:?}").contains(OTHER));
    }

    #[test]
    fn what_cannot_be_read_whole_says_nothing() {
        // Someone who did it named among others: neither "added" nor "left" is true.
        assert!(events(list("add", &[ACTOR, OTHER])).is_empty());
        assert!(events(list("remove", &[OTHER, ACTOR])).is_empty());
        for tag in ["add", "remove", "promote", "demote"] {
            assert!(events(list(tag, &[])).is_empty(), "{tag}");
            for bad in [Jid::new(OTHER, "lid"), user("someone"), user(""), Jid::new("77", GROUP_SERVER)] {
                let mut node = list(tag, &[OTHER]);
                let crate::node::Content::Children(children) = &mut node.content else { panic!() };
                children.push(Node::new("participant").with_attr("jid", bad));
                assert!(events(node).is_empty(), "{tag}");
            }
            let crowd: Vec<String> = (1..=MAX_MEMBERS + 1).map(|n| n.to_string()).collect();
            let crowd: Vec<&str> = crowd.iter().map(String::as_str).collect();
            assert!(events(list(tag, &crowd)).is_empty(), "{tag}");
        }
        for name in [String::new(), "  ".into(), "x".repeat(MAX_NAME_BYTES + 1)] {
            assert!(events(Node::new("subject").with_attr("subject", name)).is_empty());
        }
        for other in ["subject", "locked", "description", "create", "delete", "ephemeral", "participant"] {
            assert!(events(Node::new(other)).is_empty(), "{other}");
        }
    }

    #[test]
    fn only_a_whole_group_notice_is_read() {
        let good = || stanza(vec![list("add", &[OTHER])]);
        assert!(decode(&good()).is_some());
        for attr in ["type", "id", "from", "participant", "t"] {
            assert!(decode(&without(good(), attr)).is_none(), "{attr}");
        }
        let replaced = |attr: &str, value: crate::node::Value| {
            let mut node = without(good(), attr);
            node.attrs.push((attr.into(), value));
            node
        };
        for (attr, value) in [
            ("type", "devices".into()),
            ("id", "x".repeat(MAX_ID_BYTES + 1).into()),
            ("id", "a\nb".into()),
            ("from", user("77").into()),
            ("from", Jid::new("x77", GROUP_SERVER).into()),
            ("participant", Jid::new(ACTOR, "lid").into()),
            ("t", "0".into()),
            ("t", "-1".into()),
            ("t", "99999999999999999999".into()),
            ("t", "18000000000000000".into()),
        ] {
            assert!(decode(&replaced(attr, value)).is_none(), "{attr}");
        }
        let mut other = good();
        other.tag = "receipt".into();
        assert!(decode(&other).is_none());
        // A notice with very many children is only looked at so far.
        let mut many = vec![Node::new("locked"); MAX_CHANGES];
        many.push(list("add", &[OTHER]));
        assert!(decode(&stanza(many)).is_none());
    }
}
