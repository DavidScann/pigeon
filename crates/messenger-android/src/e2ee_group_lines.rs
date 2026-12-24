//! The lines an encrypted group shows for what its notices say changed, and the line any
//! encrypted chat shows for a screenshot.
//!
//! The words are the reference app's where it has them; lists, counts and "someone" for a person
//! without a stored name are our own. A line is saved with the chat's events (`inbox_events`),
//! apart from messages, so it is never a last message, unread or notified. Lines name people and
//! chats: nothing here logs or formats them outside the line itself.

use messenger_core::sqlite::{StorageError, inbox::{InboxMessage, InboxStore, ThreadPeer}};
use messenger_e2ee::group_notice::{GroupEvent, GroupNotice};
use messenger_protocol::link_card::clean;

/// Most names one line states. The rest are counted.
const MAX_NAMED: usize = 4;
const MAX_NAME_CHARS: usize = 200;

/// A person as a line may name them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Who {
    You,
    Named(String),
    Unnamed,
}

fn list(mut parts: Vec<String>) -> String {
    match parts.pop() {
        None => String::new(),
        Some(last) if parts.is_empty() => last,
        Some(last) => format!("{} and {last}", parts.join(", ")),
    }
}

/// The people other than the account, as one list, and how many that is.
fn others(people: &[Who]) -> (String, usize) {
    let all = people.iter().filter(|who| **who != Who::You).count();
    let mut parts: Vec<String> = people.iter()
        .filter_map(|who| match who {
            Who::Named(name) => Some(name.clone()),
            _ => None,
        })
        .take(MAX_NAMED)
        .collect();
    let rest = all - parts.len();
    if rest > 0 {
        parts.push(match (parts.is_empty(), rest) {
            (_, 1) => "someone".to_owned(),
            (true, n) => format!("{n} people"),
            (false, n) => format!("{n} others"),
        });
    }
    (list(parts), all)
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// The line for one change. `people` are the ones it names, if it names any.
pub(crate) fn line(change: &GroupEvent, actor: &Who, people: &[Who]) -> String {
    let you = people.contains(&Who::You);
    let (rest, count) = others(people);
    // "you", or "you and …", for a line someone else is the subject of.
    let targets = if !you { rest.clone() }
        else if count == 0 { "you".to_owned() }
        else { format!("you and {rest}") };
    let were = if you || count > 1 { "were" } else { "was" };
    let subject = match actor {
        Who::You => Some("You"),
        Who::Named(name) => Some(name.as_str()),
        Who::Unnamed => None,
    };
    let unknown_one = !you && count == 1 && matches!(people, [Who::Unnamed]);
    match change {
        GroupEvent::Added(_) | GroupEvent::Removed(_) => {
            let (verb, past, way) = if matches!(change, GroupEvent::Added(_)) {
                ("added", "added", "to")
            } else {
                ("removed", "removed", "from")
            };
            match subject {
                Some(who) => format!("{who} {verb} {targets} {way} the group."),
                None if unknown_one => format!("A user was {past} {way} the group."),
                None => format!("{} {were} {past} {way} the group.", capital(&targets)),
            }
        }
        GroupEvent::Joined => match actor {
            Who::You => "You joined the chat".to_owned(),
            Who::Named(name) => format!("{name} joined the chat"),
            Who::Unnamed => "A participant joined the chat".to_owned(),
        },
        GroupEvent::Left => match actor {
            Who::Unnamed => "A user left the group.".to_owned(),
            _ => format!("{} left the group.", subject.unwrap_or_default()),
        },
        GroupEvent::Renamed(name) => {
            let name = clean(name, MAX_NAME_CHARS);
            match subject {
                Some(who) => format!("{who} named the group {name}."),
                None => format!("The group name was set to {name}."),
            }
        }
        GroupEvent::Admins { made, .. } => {
            // Someone who did it to themself: the list is only them.
            let itself = people.len() == 1 && people[0] == *actor && *actor != Who::Unnamed;
            let targets = match actor {
                Who::You if itself => "yourself".to_owned(),
                _ if itself => "themself".to_owned(),
                _ => targets,
            };
            let role = if people.len() > 1 { "as group admins" } else { "as a group admin" };
            match subject {
                Some(who) => format!("{who} {} {targets} {role}.", if *made { "added" } else { "removed" }),
                None => {
                    let plural = you || count > 1;
                    let be = if plural { "are" } else { "is" };
                    let admin = if count + usize::from(you) > 1 { "group admins" } else { "a group admin" };
                    if *made {
                        format!("{} {be} now {admin}.", capital(&targets))
                    } else {
                        format!("{} {be} no longer {admin}.", capital(&targets))
                    }
                }
            }
        }
    }
}

/// A screenshot or screen recording of one chat, as its message stated it.
pub(crate) struct Capture {
    pub(crate) thread: String,
    pub(crate) id: String,
    pub(crate) sender: String,
    pub(crate) timestamp_ms: u64,
    pub(crate) recording: bool,
}

fn capture_line(actor: &Who, recording: bool) -> String {
    match (actor, recording) {
        (Who::You, false) => "You took a screenshot.".to_owned(),
        (Who::Named(name), false) => format!("{name} took a screenshot."),
        (Who::Unnamed, false) => "A screenshot was taken.".to_owned(),
        (Who::You, true) => "You recorded the screen.".to_owned(),
        (Who::Named(name), true) => format!("{name} recorded the screen."),
        (Who::Unnamed, true) => "Facebook user recorded the screen.".to_owned(),
    }
}

/// Saves each screenshot's line, once. Returns how many rows were added or changed.
pub(crate) fn save_captures(store: &mut InboxStore, account: &str, captures: &[Capture]) -> Result<usize, StorageError> {
    let rows: Vec<InboxMessage> = captures.iter()
        .map(|capture| InboxMessage {
            id: capture.id.clone(),
            thread_id: capture.thread.clone(),
            sender_id: capture.sender.clone(),
            body: capture_line(&who(store, account, &capture.sender), capture.recording),
            timestamp_ms: capture.timestamp_ms,
        })
        .collect();
    store.store_events(account, &rows)
}

/// The account ids a change names.
fn named(change: &GroupEvent) -> &[String] {
    match change {
        GroupEvent::Added(people) | GroupEvent::Removed(people) | GroupEvent::Admins { people, .. } => people,
        GroupEvent::Joined | GroupEvent::Left | GroupEvent::Renamed(_) => &[],
    }
}

fn who(store: &InboxStore, account: &str, id: &str) -> Who {
    if id == account {
        return Who::You;
    }
    match store.contact_name(id) {
        Ok(Some(name)) if !clean(&name, MAX_NAME_CHARS).is_empty() => Who::Named(clean(&name, MAX_NAME_CHARS)),
        _ => Who::Unnamed,
    }
}

/// The event rows of one notice.
fn rows(store: &InboxStore, account: &str, notice: &GroupNotice) -> Vec<InboxMessage> {
    let actor = who(store, account, &notice.actor);
    notice.changes.iter()
        .map(|(at, change)| {
            let people: Vec<Who> = named(change).iter()
                .map(|id| if *id == notice.actor { actor.clone() } else { who(store, account, id) })
                .collect();
            InboxMessage {
                // Never a message's id, and the same for a notice delivered again.
                id: format!("gp2:{}:{}:{at}", notice.group, notice.id),
                thread_id: notice.group.clone(),
                sender_id: notice.actor.clone(),
                body: line(change, &actor, &people),
                timestamp_ms: notice.timestamp.saturating_mul(1000),
            }
        })
        .collect()
}

/// Saves each notice's lines, once. A chat that is not encrypted gets its lines from the web
/// session and none here. Returns how many rows were added or changed; a notice that cannot be
/// stored costs only its own lines.
pub(crate) fn save(store: &mut InboxStore, account: &str, notices: &[GroupNotice]) -> Result<usize, StorageError> {
    let (mut changed, mut failed) = (0, None);
    for notice in notices {
        let route = store.thread_route(account, &notice.group);
        if route.is_ok_and(|route| route.peer == ThreadPeer::NotEncrypted) {
            continue;
        }
        let rows = rows(store, account, notice);
        match store.store_events(account, &rows) {
            Ok(stored) => changed += stored,
            Err(error) => failed = Some(error),
        }
    }
    failed.map_or(Ok(changed), Err)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named_(name: &str) -> Who {
        Who::Named(name.to_owned())
    }

    fn ids(n: usize) -> Vec<String> {
        (0..n).map(|i| (i + 1).to_string()).collect()
    }

    #[test]
    fn each_change_is_said_in_plain_words() {
        let (you, ann, ben, cat) = (Who::You, named_("Ann"), named_("Ben"), named_("Cat"));
        let added = GroupEvent::Added(ids(1));
        let removed = GroupEvent::Removed(ids(1));
        let made = GroupEvent::Admins { people: ids(1), made: true };
        let unmade = GroupEvent::Admins { people: ids(1), made: false };
        let renamed = GroupEvent::Renamed(" Trip\u{202e}\n plans ".into());
        let unnamed = Who::Unnamed;
        let cases: Vec<(&GroupEvent, &Who, Vec<Who>, &str)> = vec![
            (&added, &you, vec![ben.clone()], "You added Ben to the group."),
            (&added, &you, vec![ben.clone(), cat.clone()], "You added Ben and Cat to the group."),
            (&added, &ann, vec![you.clone()], "Ann added you to the group."),
            (&added, &ann, vec![ben.clone(), you.clone()], "Ann added you and Ben to the group."),
            (&added, &ann, vec![ben.clone(), cat.clone(), named_("Dee")], "Ann added Ben, Cat and Dee to the group."),
            (&added, &unnamed, vec![you.clone()], "You were added to the group."),
            (&added, &unnamed, vec![you.clone(), ben.clone()], "You and Ben were added to the group."),
            (&added, &unnamed, vec![ben.clone()], "Ben was added to the group."),
            (&added, &unnamed, vec![ben.clone(), cat.clone()], "Ben and Cat were added to the group."),
            (&added, &unnamed, vec![unnamed.clone()], "A user was added to the group."),
            (&added, &ann, vec![unnamed.clone()], "Ann added someone to the group."),
            (&added, &ann, vec![ben.clone(), unnamed.clone()], "Ann added Ben and someone to the group."),
            (&added, &ann, vec![unnamed.clone(), unnamed.clone()], "Ann added 2 people to the group."),
            (&removed, &you, vec![ben.clone()], "You removed Ben from the group."),
            (&removed, &ann, vec![you.clone()], "Ann removed you from the group."),
            (&removed, &ann, vec![ben.clone()], "Ann removed Ben from the group."),
            (&removed, &unnamed, vec![you.clone()], "You were removed from the group."),
            (&removed, &unnamed, vec![unnamed.clone()], "A user was removed from the group."),
            (&GroupEvent::Left, &you, vec![], "You left the group."),
            (&GroupEvent::Left, &ann, vec![], "Ann left the group."),
            (&GroupEvent::Left, &unnamed, vec![], "A user left the group."),
            (&GroupEvent::Joined, &you, vec![], "You joined the chat"),
            (&GroupEvent::Joined, &ann, vec![], "Ann joined the chat"),
            (&GroupEvent::Joined, &unnamed, vec![], "A participant joined the chat"),
            (&renamed, &you, vec![], "You named the group Trip plans."),
            (&renamed, &ann, vec![], "Ann named the group Trip plans."),
            (&renamed, &unnamed, vec![], "The group name was set to Trip plans."),
            (&made, &you, vec![ben.clone()], "You added Ben as a group admin."),
            (&made, &you, vec![you.clone()], "You added yourself as a group admin."),
            (&made, &ann, vec![you.clone()], "Ann added you as a group admin."),
            (&made, &ann, vec![ann.clone()], "Ann added themself as a group admin."),
            (&made, &ann, vec![ben.clone(), cat.clone()], "Ann added Ben and Cat as group admins."),
            (&made, &unnamed, vec![you.clone()], "You are now a group admin."),
            (&made, &unnamed, vec![ben.clone()], "Ben is now a group admin."),
            (&unmade, &you, vec![ben.clone()], "You removed Ben as a group admin."),
            (&unmade, &ann, vec![you.clone()], "Ann removed you as a group admin."),
            (&unmade, &unnamed, vec![ben.clone()], "Ben is no longer a group admin."),
            (&unmade, &unnamed, vec![you.clone()], "You are no longer a group admin."),
        ];
        for (change, actor, people, expected) in cases {
            assert_eq!(line(change, actor, &people), expected);
        }
    }

    #[test]
    fn a_screenshot_is_said_in_the_reference_words() {
        let ann = named_("Ann");
        let cases = [(Who::You, false, "You took a screenshot."), (ann.clone(), false, "Ann took a screenshot."),
            (Who::Unnamed, false, "A screenshot was taken."), (Who::You, true, "You recorded the screen."),
            (ann, true, "Ann recorded the screen."), (Who::Unnamed, true, "Facebook user recorded the screen.")];
        for (actor, recording, expected) in cases {
            assert_eq!(capture_line(&actor, recording), expected);
        }
    }

    #[test]
    fn a_long_list_is_counted_past_four_names() {
        let people: Vec<Who> = ["A", "B", "C", "D", "E", "F"].into_iter().map(named_).collect();
        let added = GroupEvent::Added(ids(6));
        assert_eq!(line(&added, &Who::You, &people), "You added A, B, C, D and 2 others to the group.");
        let name = line(&GroupEvent::Renamed("x".repeat(500)), &Who::You, &[]);
        assert!(name.chars().count() < MAX_NAME_CHARS + 30);
    }
}
