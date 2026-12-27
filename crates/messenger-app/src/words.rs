//! What a message is called where its content does not stand for itself: in the list of chats, in a quote, in a notice.
//! The wording is Messenger's where it is known.

use crate::data::Kind;

/// For a person whose name is not saved.
pub const NAMELESS: &str = "Facebook user";
/// A chat without a message.
pub const EMPTY: &str = "No messages yet";
/// One person who writes, where it is clear who.
pub const TYPING: &str = "Typing…";
/// In place of a message taken back by someone whose name is not known.
pub const UNSENT: &str = "Message unsent";
/// Above this the list stops counting. Implementation choice; Messenger was seen to state 83.
const MOST_NEW: i64 = 99;

impl Kind {
    /// The line that stands for an attachment, or nothing for text. A message of which only the type is known says where
    /// it can be seen.
    pub fn label(self) -> Option<&'static str> {
        Some(match self {
            Self::Text | Self::Event => return None,
            Self::Image => "📷 Photo",
            Self::Video => "🎥 Video",
            Self::Gif => "GIF",
            Self::Voice => "🎤 Voice message",
            Self::Audio => "🎵 Audio",
            Self::Document => "📄 File",
            Self::Sticker => "Sticker",
            Self::Other => "📎 Attachment",
            Self::Once => "Sent a view-once photo or video. Open Messenger to see it.",
            Self::Location => "Shared a location. Open Messenger to see it.",
            Self::LiveLocation => "Shared a live location. Open Messenger to see it.",
            Self::Contact => "Shared contact details. Open Messenger to see them.",
            Self::Poll => "Created a poll. Open Messenger to see it.",
            Self::Invite => "Sent a group invite. Open Messenger to see it.",
            Self::Camera => "Sent a photo or video. Open Messenger to see it.",
            Self::Bumped => "Bumped a message.",
            Self::OncePhoto => "▶\u{fe0e} View photo",
            Self::OnceVideo => "▶\u{fe0e} View video",
            Self::ViewedPhoto => "View once photo, viewed",
            Self::ViewedVideo => "View once video, viewed",
        })
    }

    /// The line for one whose content is saved and shown here.
    pub fn shown_label(self) -> Option<&'static str> {
        Some(match self {
            Self::Location => "Shared a location.",
            Self::LiveLocation => "Shared a live location.",
            Self::Poll => "Created a poll.",
            Self::Contact => "Shared contact details.",
            _ => return None,
        })
    }

    /// Only a line about what came: nothing in it to copy, send on or open.
    pub fn unshown(self) -> bool {
        !matches!(self, Self::Text | Self::Event | Self::Image | Self::Video | Self::Gif | Self::Voice | Self::Audio | Self::Document | Self::Sticker | Self::Other)
    }

    /// What someone did by sending it, without a caption. Nothing where the label says it better. `who` is "You", a name,
    /// or nothing where the chat's own title already says it.
    pub fn sent(self, who: Option<&str>) -> Option<String> {
        let thing = match self {
            Self::Image | Self::OncePhoto | Self::ViewedPhoto => "a photo",
            Self::Video | Self::OnceVideo | Self::ViewedVideo => "a video",
            Self::Gif => "a GIF",
            Self::Voice => "a voice message",
            Self::Document => "a file",
            Self::Sticker => "a sticker",
            Self::Other => "an attachment",
            Self::Location => "a location",
            Self::LiveLocation => "a live location",
            Self::Bumped => return Some(who.map_or_else(|| "Bumped a message.".into(), |who| format!("{who} bumped a message."))),
            _ => return None,
        };
        Some(who.map_or_else(|| format!("Sent {thing}."), |who| format!("{who} sent {thing}.")))
    }

    fn reacted_to(self) -> &'static str {
        match self {
            Self::Image => "photo",
            Self::Video => "video",
            Self::Gif => "GIF",
            Self::Voice | Self::Audio => "audio",
            Self::Document => "file",
            Self::Sticker => "sticker",
            _ => "message",
        }
    }
}

/// A name to show for a person. An account number is never one; the demo's IDs are words, and are.
pub fn person<'a>(name: &'a str, id: &'a str) -> &'a str {
    match bare(name) { "" if id.bytes().all(|sign| sign.is_ascii_digit()) => NAMELESS, "" => id, name => name }
}

/// "Reacted 😆 to your photo".
pub fn reacted(emoji: &str, kind: Kind) -> String { format!("Reacted {emoji} to your {}", kind.reacted_to()) }

/// In place of a message taken back. Never names anyone by number.
pub fn unsent(name: &str, own: bool) -> String {
    match bare(name) { _ if own => "You unsent a message".into(), "" => UNSENT.into(), name => format!("{name} unsent a message") }
}

/// What the open chat says while being written to, where more than one can.
pub fn typing(names: &[String]) -> String {
    match names {
        [] => TYPING.into(),
        [one] => format!("{} is typing…", if bare(one).is_empty() { "Someone" } else { bare(one) }),
        [one, other] if !bare(one).is_empty() && !bare(other).is_empty() => format!("{} and {} are typing…", bare(one), bare(other)),
        many => format!("{} people are typing…", many.len()),
    }
}

/// The text of a message that was not taken back: its words, or what it is and its words.
///
/// `here` where its content is saved and shown here. `card` is what its link is called.
pub fn display(kind: Kind, body: &str, here: bool, card: Option<&str>) -> String {
    match kind.shown_label().filter(|_| here).or(kind.label()) {
        None => if body.is_empty() { card.unwrap_or_default() } else { body }.into(),
        Some(label) if body.is_empty() => label.into(),
        Some(label) => format!("{label}\n{body}"),
    }
}

/// A notice's words for a message, whose text the core gave.
pub fn notice(kind: Kind, body: &str) -> String {
    match kind.label() {
        Some(label) if body.is_empty() => label.into(),
        // Of a kind known only by a line, the text already is that line, or the typed words.
        Some(label) if !kind.unshown() => format!("{label} · {body}"),
        _ => body.into(),
    }
}

/// The newest message of a chat, as the core lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Newest<'a> {
    /// The chat's name.
    pub title: &'a str,
    /// There is a message at all.
    pub any: bool,
    /// Who wrote it, or nothing where nobody knows.
    pub sender: &'a str,
    pub own: bool,
    pub kind: Kind,
    pub body: &'a str,
    /// Its content is saved and shown here.
    pub here: bool,
    /// What its link is called, and whether it is that alone.
    pub card: Option<&'a str>,
    pub card_only: bool,
    pub edited: bool,
    pub unsent: bool,
    /// How many there are to read, or less than two not to say so.
    pub unread: i64,
    /// Someone reacted to a message of ours since: the emoji, who, and to what.
    pub reaction: Option<(&'a str, &'a str, Kind)>,
}

/// The line under a chat's name. Only the saved message can supply it.
pub fn preview(newest: &Newest) -> String {
    let Newest { title, own, kind, .. } = *newest;
    if !newest.any { return EMPTY.into(); }
    if newest.unread > 1 && !own { return if newest.unread > MOST_NEW { format!("{MOST_NEW}+ new messages") } else { format!("{} new messages", newest.unread) }; }
    if let Some((emoji, who, kind)) = newest.reaction {
        let (who, words) = (bare(who), reacted(emoji, kind));
        return if who.is_empty() || who == title { words } else { format!("{who} r{}", &words[1..]) };
    }
    if newest.unsent { return unsent(newest.sender, own); }
    let text = one_line(&display(kind, newest.body, newest.here, newest.card));
    if text.is_empty() { return "Message".into(); }
    let name = bare(newest.sender);
    let edited = if newest.edited { " · Edited" } else { "" };
    if newest.card_only || bare(newest.body).is_empty() {
        let who = if own { Some("You") } else { Some(name).filter(|name| !name.is_empty()) };
        // There is no "Sent a file." in the reference.
        let known = who.is_some() || kind != Kind::Document;
        if let Some(sent) = if newest.card_only { Kind::Other } else { kind }.sent(who).filter(|_| known) { return format!("{sent}{edited}"); }
    }
    if own { format!("You: {text}{edited}") } else if name.is_empty() || name == title { format!("{text}{edited}") } else { format!("{name}: {text}{edited}") }
}

/// Without the spaces and control signs around it.
fn bare(text: &str) -> &str { text.trim_matches(|sign| sign <= ' ') }

fn one_line(text: &str) -> String {
    let mut line = String::with_capacity(text.len());
    for sign in text.chars() { if !sign.is_whitespace() || sign == '\u{85}' { line.push(sign); } else if !line.ends_with(' ') { line.push(' '); } }
    bare(&line).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(newest: Newest) -> String { preview(&Newest { title: "Team", any: true, sender: "Ada", ..newest }) }

    #[test]
    fn the_list_says_who_sent_what() {
        let of = |kind| Newest { kind, ..Newest::default() };
        let own = |newest| Newest { own: true, ..newest };
        for (kind, thing) in [(Kind::Image, "a photo"), (Kind::Gif, "a GIF"), (Kind::Document, "a file"), (Kind::Location, "a location"), (Kind::Other, "an attachment")] {
            assert_eq!((line(of(kind)), line(own(of(kind)))), (format!("Ada sent {thing}."), format!("You sent {thing}.")));
        }
        assert_eq!(line(of(Kind::Audio)), "Ada: 🎵 Audio");
        assert_eq!(line(Newest { here: true, ..of(Kind::Poll) }), "Ada: Created a poll.");
        assert_eq!(line(Newest { body: "Day 1", ..own(of(Kind::Image)) }), "You: 📷 Photo Day 1");
        assert_eq!(line(Newest { card: Some("A post"), card_only: true, ..Newest::default() }), "Ada sent an attachment.");
        let nobody = |kind| preview(&Newest { title: "Ada", any: true, kind, ..Newest::default() });
        assert_eq!((nobody(Kind::Sticker), nobody(Kind::Document)), ("Sent a sticker.".into(), "📄 File".into()));
        assert_eq!(preview(&Newest::default()), EMPTY);
    }

    #[test]
    fn the_list_gives_words_on_one_line() {
        let said = Newest { body: "Dinner\n   tonight?", edited: true, unread: 1, ..Newest::default() };
        assert_eq!(line(said.clone()), "Ada: Dinner tonight? · Edited");
        assert_eq!(preview(&Newest { title: "Ada", sender: "Ada", any: true, ..said.clone() }), "Dinner tonight? · Edited");
        assert_eq!([2, 99, 100].map(|unread| line(Newest { unread, ..said.clone() })), ["2 new messages", "99 new messages", "99+ new messages"]);
        assert_eq!(line(Newest { unread: 5, own: true, ..said.clone() }), "You: Dinner tonight? · Edited", "what is ours is read");
        assert_eq!((line(Newest { unsent: true, ..said.clone() }), line(Newest { unsent: true, own: true, ..said })), ("Ada unsent a message".into(), "You unsent a message".into()));
        assert_eq!(line(Newest { body: " \n", ..Newest::default() }), "Message");
    }

    #[test]
    fn a_reaction_is_the_newest_thing() {
        let of = |who| line(Newest { reaction: Some(("😆", who, Kind::Image)), own: true, ..Newest::default() });
        assert_eq!((of("Bo"), of("Team"), of(" ")), ("Bo reacted 😆 to your photo".into(), "Reacted 😆 to your photo".into(), "Reacted 😆 to your photo".into()));
    }

    #[test]
    fn people_are_named() {
        assert_eq!((person(" Ada ", "24"), person(" ", "24"), person("", "maya")), ("Ada", NAMELESS, "maya"));
        let typing = |names: &[&str]| super::typing(&names.iter().map(|name| (*name).to_owned()).collect::<Vec<_>>());
        assert_eq!([typing(&[]), typing(&["Ada"]), typing(&[""]), typing(&["Ada", "Bo"]), typing(&["Ada", ""]), typing(&["a", "b", "c"])],
            ["Typing…", "Ada is typing…", "Someone is typing…", "Ada and Bo are typing…", "2 people are typing…", "3 people are typing…"]);
        assert_eq!((unsent("", false), unsent("Ada", false)), (UNSENT.into(), "Ada unsent a message".into()));
    }

    #[test]
    fn a_notice_has_the_words_and_what_they_came_with() {
        assert_eq!((notice(Kind::Image, "sample"), notice(Kind::Image, ""), notice(Kind::Text, "sample")), ("📷 Photo · sample".into(), "📷 Photo".into(), "sample".into()));
        assert_eq!(notice(Kind::Location, "Shared a location."), "Shared a location.");
        assert_eq!(display(Kind::Text, "", false, Some("A post")), "A post");
    }
}
