//! Who is in an encrypted group. The server's list decides which devices get
//! our sender key, so anything unclear in the answer means no send.
//!
//! The query (`w:g2`, `interactive`) and the changes (`w:g2` set) follow the public
//! whatsmeow client. Neither has been seen on a live Messenger account.

use crate::{
    jid::{DEFAULT_USER_SERVER, GROUP_SERVER, Jid, MESSENGER_SERVER},
    node::Node,
    prekeys::{IqOutcome, iq_outcome},
};
use std::collections::BTreeSet;

/// Most members one send may address.
pub const MAX_MEMBERS: usize = 1024;

/// How a group is named to the send calls: `<thread id>@g.us`.
pub fn address(thread: &str) -> String {
    Jid::new(thread, GROUP_SERVER).to_string()
}

fn decimal(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

/// The chat a send call names: a decimal account id, or [`address`] of a group.
pub(crate) fn chat(name: &str) -> Option<Jid> {
    match name.split_once('@') {
        None => decimal(name).then(|| Jid::new(name, MESSENGER_SERVER)),
        Some((id, GROUP_SERVER)) => decimal(id).then(|| Jid::new(id, GROUP_SERVER)),
        Some(_) => None,
    }
}

/// `<iq xmlns="w:g2" type="get" to=<group>><query request="interactive"/></iq>`
pub(crate) fn members_query(id: &str, group: &Jid) -> Node {
    Node::new("iq")
        .with_attr("id", id)
        .with_attr("xmlns", "w:g2")
        .with_attr("type", "get")
        .with_attr("to", group.clone())
        .with_children(vec![Node::new("query").with_attr("request", "interactive")])
}

/// A change to who is in a group. No promote or demote: nothing is known about what the
/// chat shows for them.
#[derive(Clone, PartialEq, Eq)]
pub enum GroupChange {
    Add(Vec<String>),
    Remove(String),
    /// The account itself leaves.
    Leave,
}

/// How a [`GroupChange`] ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupChanged {
    Done,
    /// The answer names a failure for some of the people added, not all.
    Partial,
    Refused,
    /// The request left and nothing says whether it took effect. Never repeated.
    Unconfirmed,
    /// Nothing was transmitted.
    NotSent,
}

impl GroupChange {
    fn action(&self) -> &'static str {
        match self {
            Self::Add(_) => "add",
            Self::Remove(_) => "remove",
            Self::Leave => "leave",
        }
    }

    fn people(&self) -> &[String] {
        match self {
            Self::Add(ids) => ids,
            Self::Remove(id) => std::slice::from_ref(id),
            Self::Leave => &[],
        }
    }

    /// Whether every person named is someone else we can address.
    pub(crate) fn valid(&self, own_user: &str) -> bool {
        let people = self.people();
        matches!(self, Self::Leave)
            || !people.is_empty()
                && people.len() <= MAX_MEMBERS
                && people.iter().all(|id| decimal(id) && id != own_user)
    }
}

/// `<iq xmlns="w:g2" type="set">`: `<add>` or `<remove>` of `<participant jid>`s sent to the
/// group, or `<leave><group id/></leave>` sent to `g.us`.
pub(crate) fn change_request(id: &str, group: &Jid, change: &GroupChange) -> Node {
    let (to, children) = match change {
        GroupChange::Leave => (
            Jid::server_only(GROUP_SERVER),
            vec![Node::new("group").with_attr("id", group.clone())],
        ),
        _ => (
            group.clone(),
            change
                .people()
                .iter()
                .map(|person| {
                    Node::new("participant")
                        .with_attr("jid", Jid::new(person.clone(), MESSENGER_SERVER))
                })
                .collect(),
        ),
    };
    Node::new("iq")
        .with_attr("id", id)
        .with_attr("xmlns", "w:g2")
        .with_attr("type", "set")
        .with_attr("to", to)
        .with_children(vec![Node::new(change.action()).with_children(children)])
}

/// What the answer to [`change_request`] says. A person it names with an `error` was not
/// added or removed; one it does not name at all is not confirmed.
pub(crate) fn read_change_answer(reply: &Node, change: &GroupChange) -> GroupChanged {
    match iq_outcome(reply) {
        Some(IqOutcome::Result) => {}
        Some(IqOutcome::Error { .. }) => return GroupChanged::Refused,
        None => return GroupChanged::Unconfirmed,
    }
    let answer = reply.child(change.action());
    if matches!(change, GroupChange::Leave) {
        let refused = answer
            .and_then(|node| node.child("group"))
            .is_some_and(|group| group.attr("error").is_some() || group.child("error").is_some());
        return if refused { GroupChanged::Refused } else { GroupChanged::Done };
    }
    let (mut done, mut failed) = (0, 0);
    for person in change.people() {
        let named = answer.into_iter().flat_map(Node::children).find(|node| {
            node.tag == "participant"
                && node.attr_jid("jid").is_some_and(|jid| {
                    jid.user == *person
                        && matches!(jid.server.as_str(), MESSENGER_SERVER | DEFAULT_USER_SERVER)
                })
        });
        match named {
            Some(node) if node.attr("error").is_some() => failed += 1,
            Some(_) => done += 1,
            None => {}
        }
    }
    let asked = change.people().len();
    if done == asked {
        GroupChanged::Done
    } else if failed == asked {
        GroupChanged::Refused
    } else if failed > 0 {
        GroupChanged::Partial
    } else {
        GroupChanged::Unconfirmed
    }
}

/// The account ids in the answer, sorted. `None` when the answer is about
/// another group, is empty or too large, or lists anyone we cannot address:
/// leaving someone out silently would be worse than not sending.
pub(crate) fn parse_members(reply: &Node, group: &Jid) -> Option<Vec<String>> {
    let node = reply.child("group")?;
    if let Some(id) = node.attr_string("id")
        && id.split('@').next() != Some(group.user.as_str())
    {
        return None;
    }
    let mut members = BTreeSet::new();
    for child in node.children().iter().filter(|c| c.tag == "participant") {
        let jid = child.attr_jid("jid")?;
        if !matches!(jid.server.as_str(), MESSENGER_SERVER | DEFAULT_USER_SERVER) || !decimal(&jid.user) {
            return None;
        }
        members.insert(jid.user);
    }
    (!members.is_empty() && members.len() <= MAX_MEMBERS).then(|| members.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(id: &str, members: &[Jid]) -> Node {
        let list = members.iter().map(|m| Node::new("participant").with_attr("jid", m.clone())).collect();
        Node::new("iq").with_children(vec![Node::new("group").with_attr("id", id).with_children(list)])
    }

    #[test]
    fn chats_are_named_by_account_or_group_and_nothing_else() {
        assert_eq!(chat("42"), Some(Jid::new("42", MESSENGER_SERVER)));
        assert_eq!(chat(&address("77")), Some(Jid::new("77", GROUP_SERVER)));
        for bad in ["", "abc", "@g.us", "7x@g.us", "42@msgr", "42:3@g.us", "7@g.us@g.us", "123456789012345678901"] {
            assert_eq!(chat(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_member_list_is_whole_or_refused() {
        let group = Jid::new("77", GROUP_SERVER);
        let person = |id: &str| Jid::new(id, MESSENGER_SERVER);
        let read = |id: &str, members: &[Jid]| parse_members(&answer(id, members), &group);
        assert_eq!(read("77", &[person("9"), person("8"), person("9")]), Some(vec!["8".into(), "9".into()]));
        assert_eq!(read("77@g.us", &[person("8")]), Some(vec!["8".into()]));
        assert_eq!(read("78", &[person("8")]), None, "another group");
        assert_eq!(read("77", &[]), None);
        assert_eq!(read("77", &[person("8"), Jid::new("9", "lid")]), None, "someone we cannot address");
        assert_eq!(read("77", &[person("8"), person("nobody")]), None);
        let many: Vec<_> = (1..=MAX_MEMBERS + 1).map(|n| person(&n.to_string())).collect();
        assert_eq!(read("77", &many), None);
        assert_eq!(parse_members(&Node::new("iq"), &group), None);
    }
}
