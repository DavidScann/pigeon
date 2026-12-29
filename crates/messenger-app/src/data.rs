//! What the core answers, as a screen needs it. The rules are those of the Android app.

use crate::{emoji, emoticons, read::Read, rights::{Folder, Offer, Standing}, words::{self, Newest}};
use serde_json::Value;
use std::collections::BTreeSet;

/// What a message is. The names are the core's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Text,
    Image, Video, Voice, Audio, Document, Sticker, Gif, Location, LiveLocation, Contact, Poll, Invite, Bumped,
    /// A photo or video to be opened once, of which nothing more is known.
    Once,
    /// One that can still be opened here.
    OncePhoto, OnceVideo,
    ViewedPhoto, ViewedVideo,
    /// Taken with the camera of Messenger itself.
    Camera,
    /// Something that happened, not something sent.
    Event,
    Other,
}

impl Kind {
    pub fn named(name: &str) -> Self {
        match name {
            "" | "Text" => Self::Text,
            "Image" => Self::Image,
            "Camera" => Self::Camera,
            "Video" => Self::Video,
            "Voice" => Self::Voice,
            "Audio" => Self::Audio,
            "Document" => Self::Document,
            "Sticker" => Self::Sticker,
            "Gif" => Self::Gif,
            "Location" => Self::Location,
            "LiveLocation" => Self::LiveLocation,
            "Contact" => Self::Contact,
            "Poll" => Self::Poll,
            "Invite" => Self::Invite,
            "Bumped" => Self::Bumped,
            "ViewOnce" => Self::Once,
            "OncePhoto" | "ReplayPhoto" => Self::OncePhoto,
            "OnceVideo" | "ReplayVideo" => Self::OnceVideo,
            "ViewedPhoto" => Self::ViewedPhoto,
            "ViewedVideo" => Self::ViewedVideo,
            _ => Self::Other,
        }
    }

    /// By the number that the core and Java know it by. One that is not known is text.
    pub fn coded(code: i64) -> Self {
        match code {
            1 => Self::Image, 2 => Self::Video, 3 => Self::Voice, 4 => Self::Audio, 5 => Self::Document, 6 => Self::Sticker, 7 => Self::Other, 8 => Self::Event,
            9 => Self::Once, 10 => Self::Location, 11 => Self::LiveLocation, 12 => Self::Contact, 13 => Self::Poll, 14 => Self::Invite, 15 => Self::Camera,
            16 => Self::Gif, 17 => Self::Bumped, 18 | 20 => Self::OncePhoto, 19 | 21 => Self::OnceVideo, 22 => Self::ViewedPhoto, 23 => Self::ViewedVideo,
            _ => Self::Text,
        }
    }

    /// To be opened once, whether or not it still can be.
    pub fn once(self) -> bool { matches!(self, Self::Once | Self::OncePhoto | Self::OnceVideo) }

    /// Shown as a picture in the chat.
    pub fn pictured(self) -> bool { matches!(self, Self::Image | Self::Video | Self::Gif | Self::Sticker) }

    /// Has a file that can be opened.
    pub fn filed(self) -> bool { self.pictured() || matches!(self, Self::Voice | Self::Audio | Self::Document) }

    /// Its name by itself, for a button or a file.
    pub fn words(self) -> &'static str {
        match self {
            Self::Text | Self::Event => "",
            Self::Image | Self::Camera => "Photo",
            Self::Video => "Video",
            Self::Voice => "Voice message",
            Self::Audio => "Audio",
            Self::Document => "File",
            Self::Sticker => "Sticker",
            Self::Gif => "GIF",
            Self::Location | Self::LiveLocation => "Location",
            Self::Contact => "Contact",
            Self::Poll => "Poll",
            Self::Invite => "Group invite",
            Self::Bumped => "Bumped a message",
            Self::Once | Self::OncePhoto | Self::OnceVideo => "View once message",
            Self::ViewedPhoto | Self::ViewedVideo => "Opened",
            Self::Other => "Attachment",
        }
    }
}

pub const NOBODY: &str = words::NAMELESS;

/// One line of the chat list.
#[derive(Clone, Debug, PartialEq)]
pub struct Chat {
    pub id: String,
    pub name: String,
    pub line: String,
    pub at: i64,
    pub encrypted: bool,
    pub group: bool,
    pub unread: bool,
    pub pinned: bool,
    pub muted: bool,
    /// The account wrote the newest message, and what became of it.
    pub own: bool,
    pub delivered: bool,
    pub seen: bool,
    /// Who read it, for the small pictures.
    pub readers: Vec<(String, String)>,
}

impl Chat {
    pub fn read(row: &Value, me: &str) -> Self {
        let kind = Kind::named(row.text("kind"));
        let own = row.text("sender") == me;
        let group = row.flag("group");
        let name = row.words("name").unwrap_or_else(|| NOBODY.into());
        let line = words::preview(&Newest {
            title: &name, any: row["sender"].is_string(), sender: row.text("sender_name"), own, kind, body: row.text("excerpt"), here: row.flag("shown"),
            card: row.flag("card").then_some("Link"), card_only: row.flag("card"), edited: row.flag("edited"), unsent: row.flag("unsent"),
            // The row is bold and has a dot; what came last says more than how many there are.
            unread: 0,
            reaction: row.row("reaction").map(|reaction| (reaction.text("emoji"), reaction.text("name"), Kind::named(reaction.text("kind")))),
        });
        let reached = row.row("reached");
        Self {
            id: row.text("id").into(),
            name,
            line,
            at: row.number("at"),
            encrypted: row.flag("encrypted"),
            group,
            unread: row.number("unread") > 0 || row.flag("marked"),
            pinned: row.flag("pinned"),
            muted: row.flag("muted"),
            own,
            delivered: reached.is_some_and(|r| r.flag("delivered")),
            seen: reached.is_some_and(|r| r.flag("seen")),
            readers: reached.map(|r| r.rows("readers").iter().map(|p| (p.text("id").into(), p.text("name").into())).collect()).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Quote {
    pub id: String,
    pub text: String,
    pub name: Option<String>,
    pub own: bool,
}

impl Quote {
    /// The photo, film, GIF or sticker it answers, to load its picture by. `known` is the original where the chat has it
    /// at hand. One further up is told by the words that stand for it, which begin with what kind it is.
    pub fn pictured(&self, thread: &str, known: Option<&Message>) -> Option<Message> {
        if self.id.is_empty() { return None; }
        if let Some(known) = known { return (known.kind.pictured() && !known.unsent).then(|| known.clone()); }
        let first = self.text.lines().next()?;
        let kind = [Kind::Image, Kind::Video, Kind::Gif, Kind::Sticker].into_iter().find(|kind| kind.label() == Some(first))?;
        Some(Message { id: self.id.clone(), thread: thread.into(), kind, own: self.own, ..Message::default() })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub title: String,
    pub subtitle: String,
    pub url: String,
    pub host: String,
    pub picture: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: i64,
    pub text: String,
    pub votes: i64,
    pub mine: bool,
    /// Some who chose it, by ID and name, the account first. There can be fewer than votes.
    pub voters: Vec<(String, String)>,
}

/// Options a poll's card shows of a long poll. As many as in Messenger: the card comes back with every vote.
pub const SHORT_POLL: usize = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Poll {
    pub id: i64,
    pub question: String,
    pub choices: Vec<Choice>,
    /// Votes can be sent.
    pub open: bool,
}

impl Poll {
    fn read(row: &Value, open: bool) -> Self {
        let choices = row.rows("options").iter().enumerate().map(|(at, option)| match option.as_str() {
            Some(text) => Choice { id: at as i64, text: text.into(), votes: 0, mine: false, voters: Vec::new() },
            None => {
                let words = |key: &str| option.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect::<Vec<_>>();
                Choice { id: option.number("id"), text: option.text("text").into(), votes: option.number("votes"), mine: option.flag("mine"),
                    voters: words("voter_ids").into_iter().zip(words("voters")).collect() }
            }
        }).collect();
        Self { id: row.number("id"), question: row.text("question").into(), choices, open }
    }

    /// How many people voted. One can choose several options. No fewer than the votes of the leading one.
    pub fn people(&self) -> i64 {
        let all: BTreeSet<&str> = self.choices.iter().flat_map(|choice| &choice.voters).map(|voter| voter.0.as_str()).collect();
        self.choices.iter().map(|choice| choice.votes).max().unwrap_or(0).max(all.len() as i64)
    }

    /// Whether a card leaves some options out. One alone is not worth a button.
    pub fn folds(&self) -> bool { self.choices.len() > SHORT_POLL + 1 }

    /// The options that count as the account's vote.
    pub fn mine(&self) -> BTreeSet<i64> { self.choices.iter().filter(|choice| choice.mine).map(|choice| choice.id).collect() }

    /// The options of a folded card, in their order: the marked ones first of all, then those that lead.
    pub fn leading(&self, marked: &BTreeSet<i64>) -> Vec<&Choice> {
        let mut ranked: Vec<usize> = (0..self.choices.len()).collect();
        ranked.sort_by_key(|at| {
            let choice = &self.choices[*at];
            // The vote that counts stays too, so that a mark can be taken back and set again.
            (!(choice.mine || marked.contains(&choice.id)), -choice.votes)
        });
        ranked.truncate(SHORT_POLL);
        ranked.sort_unstable();
        ranked.into_iter().map(|at| &self.choices[at]).collect()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub id: String,
    pub thread: String,
    pub sender: String,
    pub sender_name: Option<String>,
    pub body: String,
    pub kind: Kind,
    pub at: i64,
    pub own: bool,
    /// Something that happened, not something said.
    pub event: bool,
    pub edited: bool,
    pub unsent: bool,
    pub delivered: bool,
    pub seen: bool,
    pub pinned: bool,
    /// Each emoji once, then how many in all when there are more.
    pub reactions: Option<String>,
    pub mine: Option<String>,
    pub readers: Vec<(String, String)>,
    pub more_readers: i64,
    pub reply: Option<Quote>,
    /// What the photos sent together with it have in common, and its place among them.
    pub set: Option<(String, i64)>,
    /// The size an emoji was held to, 1 to 3, or 0.
    pub large: u8,
    /// Bytes of the body that name someone.
    /// The names in the text and whom each means, an empty ID for everyone.
    pub mentions: Vec<(std::ops::Range<usize>, String)>,
    pub card: Option<Card>,
    pub place: Option<(f64, f64, String)>,
    pub contact: Option<String>,
    pub poll: Option<Poll>,
}

impl Message {
    pub fn read(row: &Value, me: &str) -> Self {
        let body = row.text("body").to_owned();
        let mentions = row.rows("mentions").iter().enumerate().filter_map(|(n, span)| {
            let (at, length) = (span[0].as_u64()? as usize, span[1].as_u64()? as usize);
            Some((from_utf16(&body, at)?..from_utf16(&body, at + length)?, row["mentioned"][n].as_str().unwrap_or_default().to_owned()))
        }).collect();
        let poll = row.row("poll").map(|poll| Poll::read(poll, true))
            .or_else(|| row.row("sealed_poll").or(row.row("poll_text")).map(|poll| Poll::read(poll, false)));
        Self {
            id: row.text("id").into(),
            thread: row.text("thread").into(),
            sender: row.text("sender").into(),
            sender_name: row.words("sender_name"),
            mentions,
            kind: Kind::named(row.text("kind")),
            at: row.number("at"),
            own: row.text("sender") == me,
            event: row.flag("event"),
            edited: row.flag("edited"),
            unsent: row.flag("unsent"),
            delivered: row.flag("delivered"),
            seen: row.flag("seen"),
            large: row.number("large").clamp(0, 3) as u8,
            pinned: row.flag("pinned"),
            reactions: row.words("reactions"),
            mine: row.words("mine"),
            readers: row.rows("readers").iter().map(|r| (r.text("id").into(), r.text("name").into())).collect(),
            more_readers: row.number("more_readers"),
            reply: row.row("reply").map(|r| Quote {
                id: r.text("id").into(),
                text: r.words("excerpt").unwrap_or_else(|| "Original message".into()),
                name: r.words("name"),
                own: r.text("sender") == me,
            }),
            set: row.row("set").map(|set| (set.text("id").into(), set.number("index"))),
            card: row.row("card").map(|c| Card {
                title: c.text("title").into(), subtitle: c.text("subtitle").into(), url: c.text("url").into(), host: c.text("host").into(),
                picture: c.flag("picture"),
            }),
            place: row.row("place").map(|p| (p["latitude"].as_f64().unwrap_or(0.), p["longitude"].as_f64().unwrap_or(0.),
                p.words("name").or_else(|| p.words("address")).unwrap_or_default())),
            contact: row.row("contact").map(|c| c.text("name").into()),
            poll,
            body,
        }
    }

    /// One line that stands for the message in a quote or a notice.
    pub fn short(&self) -> String {
        if self.unsent { return words::UNSENT.into(); }
        // A card without a name is called by what it is.
        let card = self.card.as_ref().map(|card| Some(card.title.as_str()).filter(|title| !title.is_empty()).unwrap_or("Link"));
        words::display(self.kind, &self.body, true, card).replace('\n', " ")
    }

    /// One to three emoji and nothing else are shown large.
    pub fn jumbo(&self) -> bool { self.kind == Kind::Text && self.card.is_none() && !self.unsent && (emoji::large(&self.body) || emoticons::alone(&self.body)) }

    /// How many times larger than another emoji alone.
    pub fn grown(&self) -> f32 { emoji::grown(self.large) }

    /// The call that this line tells of, which is over. Its id begins like that, whatever it says.
    pub fn call(&self) -> Option<PastCall<'_>> {
        if !self.event || !self.id.starts_with("call:") { return None; }
        let (title, detail) = self.body.split_once(" · ").map_or((self.body.as_str(), None), |(title, detail)| (title, Some(detail)));
        Some(PastCall { title, detail, video: title.to_lowercase().contains("video"), missed: title.starts_with("Missed") })
    }
}

/// A call that is over, as its card shows it: "Video call", and "43 sec" or "No answer".
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PastCall<'a> { pub title: &'a str, pub detail: Option<&'a str>, pub video: bool, pub missed: bool }

/// The byte where this many UTF-16 units end, which is how Messenger counts.
fn from_utf16(text: &str, units: usize) -> Option<usize> {
    let mut seen = 0;
    for (at, sign) in text.char_indices() {
        if seen >= units { return Some(at); }
        seen += sign.len_utf16();
    }
    (seen >= units).then_some(text.len())
}

/// The same emoji, however its presentation was saved.
pub fn same_emoji(a: &str, b: &str) -> bool {
    a.chars().filter(|c| *c != '\u{fe0f}').eq(b.chars().filter(|c| *c != '\u{fe0f}'))
}

/// From the saved "❤️ 2 😆 1" what a bubble shows, with the choice the server has not told of yet.
pub fn reaction_line(saved: &str, mine: Option<&str>, chosen: Option<&str>) -> (String, i64) {
    let mut kinds: Vec<(&str, i64)> = Vec::new();
    for part in saved.split(' ').filter(|part| !part.is_empty()) {
        match (part.parse::<i64>(), kinds.last_mut()) {
            (Ok(count), Some(last)) => last.1 = count,
            _ => kinds.push((part, 1)),
        }
    }
    if let Some(chosen) = chosen.filter(|chosen| !same_emoji(chosen, mine.unwrap_or_default())) {
        if let Some(old) = mine.and_then(|mine| kinds.iter_mut().find(|kind| same_emoji(kind.0, mine))) { old.1 -= 1; }
        if !chosen.is_empty() {
            match kinds.iter_mut().find(|kind| same_emoji(kind.0, chosen)) {
                Some(kind) => kind.1 += 1,
                None => kinds.push((chosen, 1)),
            }
        }
    }
    kinds.retain(|kind| kind.1 > 0);
    (kinds.iter().map(|kind| kind.0).collect(), kinds.iter().map(|kind| kind.1).sum())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: String,
    pub nickname: String,
    pub admin: bool,
}

impl Member {
    pub fn shown(&self) -> &str {
        if !self.nickname.is_empty() { &self.nickname } else if !self.name.is_empty() { &self.name } else { NOBODY }
    }
}

/// Everything saved about one chat, and what may be changed in it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Info {
    pub encrypted: bool,
    pub group: bool,
    pub name: String,
    pub peer: String,
    pub folder: String,
    pub blocked: bool,
    pub admin: bool,
    pub send_kind: i64,
    pub removal: i64,
    pub muted_until: i64,
    /// A call goes on in this group.
    pub call: bool,
    pub members: Vec<Member>,
    pub emoji: Option<String>,
    pub color: i64,
    pub theme: i64,
    pub standing: Standing,
}

impl Info {
    pub fn read(row: &Value) -> Self {
        let look = &row["look"];
        Self {
            encrypted: row.flag("encrypted"),
            group: row.flag("group"),
            name: row.text("name").into(),
            peer: row.text("peer").into(),
            folder: row.text("folder").into(),
            blocked: row.flag("blocked"),
            admin: row.flag("admin"),
            send_kind: row.number("send_kind"),
            removal: row.number("removal"),
            muted_until: row.number("mute_until_ms"),
            call: !row["call"].is_null(),
            members: row.rows("members").iter().map(|m| Member {
                id: m.text("id").into(), name: m.text("name").into(), nickname: m.text("nickname").into(), admin: m.flag("admin"),
            }).collect(),
            emoji: look.words("emoji"),
            color: look.number("color"),
            theme: look.number("theme"),
            standing: Standing {
                encrypted: row.flag("encrypted"),
                kind: row.number("kind"),
                folder: Folder::named(row.text("folder")),
                member: row.flag("member"),
                listed: row.flag("listed"),
                admin: row.flag("admin"),
                peer: !row.text("peer").is_empty(),
                blocked: row.flag("blocked"),
                restricted: row.flag("restricted"),
                approval: row["approval"].is_boolean(),
                invite: !row.text("invite").is_empty(),
                sealed: row.rows("sealed_settings").iter().filter_map(Value::as_i64).collect(),
            },
        }
    }

    pub fn request(&self) -> bool { self.standing.folder.request() }
    pub fn can(&self, offer: Offer) -> bool { self.standing.offers().contains(&offer) }
    pub fn can_block(&self) -> bool { self.can(Offer::Block) || self.can(Offer::Unblock) }
    pub fn can_poll(&self) -> bool { self.can(Offer::Leave) && !self.encrypted }
    /// The other device of an encrypted chat takes no pin from a request or a blocked chat.
    pub fn can_pin(&self) -> bool { self.standing.open() && !self.standing.restricted }

    /// Why nothing can be written here, or nothing when it can.
    pub fn closed(&self) -> Option<&'static str> {
        match self.send_kind {
            1..=4 => None,
            6 => Some("You blocked this person."),
            _ => Some("You can’t reply in this chat."),
        }
    }

    pub fn peer_name(&self) -> Option<&str> { self.members.iter().find(|m| m.id == self.peer && !self.peer.is_empty()).map(Member::shown) }
}

/// A link in a text, as its bytes.
pub fn links(text: &str) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(at) = ["https://", "http://"].iter().filter_map(|start| text[from..].find(start)).min() {
        let start = from + at;
        let length = text[start..].find(|sign: char| sign.is_whitespace() || matches!(sign, '<' | '>' | '"')).unwrap_or(text.len() - start);
        let whole = &text[start..start + length];
        let mut end = whole.trim_end_matches(['.', ',', '!', '?', ':', ';', '\'']).len();
        // A bracket closes the link only where the link opened one.
        while whole[..end].ends_with(')') && whole[..end].matches(')').count() > whole[..end].matches('(').count() { end -= 1; }
        if whole[..end].len() > "https://".len() { found.push(start..start + end); }
        from = start + length.max(1);
    }
    found
}

/// Where the chosen names stand in what is sent, in UTF-16 units. Each was chosen once for each time it is listed.
pub fn named(text: &str, mentions: &[(String, String)]) -> Vec<(String, usize, usize)> {
    // One name can start another, and then the longer one is meant.
    let mut left: Vec<_> = mentions.iter().filter(|mention| !mention.1.is_empty()).collect();
    left.sort_by_key(|mention| std::cmp::Reverse(mention.1.len()));
    let (mut found, mut from) = (Vec::new(), 0);
    while let Some((at, which)) = left.iter().enumerate().filter_map(|(which, mention)| Some((from + text[from..].find(mention.1.as_str())?, which))).min_by_key(|one| one.0) {
        let (person, name) = left.remove(which);
        found.push((person.clone(), text[..at].encode_utf16().count(), name.encode_utf16().count()));
        from = at + name.len();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_long_poll_shows_ones_own_choice_and_the_leading_ones() {
        let options: Vec<Value> = (1..=12).map(|day| json!({ "id": day, "text": format!("Day {day}"), "mine": day == 9,
            "votes": match day { 9 => 1, 11 => 2, _ => 0 }, "voters": ["Ada"], "voter_ids": ["8"] })).collect();
        let poll = Poll::read(&json!({ "id": 1, "question": "Which day?", "options": options }), true);
        assert!(poll.folds());
        assert_eq!(poll.people(), 2);
        assert_eq!(poll.leading(&poll.mine()).iter().map(|choice| choice.id).collect::<Vec<_>>(), [1, 9, 11]);
        assert_eq!(poll.choices[0].voters, [("8".to_owned(), "Ada".to_owned())]);
        assert!(!Poll::read(&json!({ "options": options[..4] }), true).folds());
    }

    #[test]
    fn a_line_of_a_call_says_what_its_card_shows() {
        let line = |id: &str, body: &str| Message::read(&json!({ "id": id, "body": body, "event": true }), "1");
        assert_eq!(line("call:a", "Video call · 43 sec").call(), Some(PastCall { title: "Video call", detail: Some("43 sec"), video: true, missed: false }));
        assert_eq!(line("call:b", "Missed audio call").call(), Some(PastCall { title: "Missed audio call", detail: None, video: false, missed: true }));
        assert_eq!(line("call:c", "Audio call · No answer").call(), Some(PastCall { title: "Audio call", detail: Some("No answer"), video: false, missed: false }));
        assert_eq!(line("e1", "Noah named the group Video call · 1").call(), None);
        assert_eq!(Message { event: false, ..line("call:d", "Audio call") }.call(), None);
    }

    #[test]
    fn a_quote_knows_the_picture_it_answers() {
        let quote = |id: &str, text: &str| Quote { id: id.into(), text: text.into(), name: None, own: false };
        let kind = |text: &str, known: Option<&Message>| quote("a", text).pictured("t", known).map(|message| message.kind);
        for (text, is) in [("📷 Photo", Some(Kind::Image)), ("📷 Photo\nLook", Some(Kind::Image)), ("🎥 Video", Some(Kind::Video)), ("GIF", Some(Kind::Gif)),
            ("Sticker", Some(Kind::Sticker)), ("🎤 Voice message", None), ("Stickers are fun", None), ("", None)] { assert_eq!(kind(text, None), is, "{text}"); }
        let told = quote("a", "Sticker").pictured("t", None).unwrap();
        assert_eq!((told.id.as_str(), told.thread.as_str()), ("a", "t"));
        assert_eq!(quote("", "📷 Photo").pictured("t", None), None);
        // The original itself knows better than the words.
        let known = |kind, unsent| Message { id: "a".into(), kind, unsent, ..Message::default() };
        assert_eq!(kind("📷 Photo", Some(&known(Kind::Sticker, false))), Some(Kind::Sticker));
        assert_eq!(kind("Sticker", Some(&known(Kind::Text, false))), None);
        assert_eq!(kind("📷 Photo", Some(&known(Kind::Image, true))), None);
    }

    #[test]
    fn a_chat_says_who_did_what() {
        let row = |more: Value| {
            let mut row = json!({ "id": "1", "name": "Team", "sender": "7", "sender_name": "Ada", "group": true, "at": 5 });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            Chat::read(&row, "1").line
        };
        assert_eq!(row(json!({ "excerpt": "Hi\nthere", "kind": "Text" })), "Ada: Hi there");
        assert_eq!(row(json!({ "excerpt": "Hi", "sender": "1" })), "You: Hi");
        assert_eq!(row(json!({ "excerpt": "Hi", "name": "Ada", "group": false, "edited": true })), "Hi · Edited");
        assert_eq!(row(json!({ "excerpt": "", "kind": "Sticker" })), "Ada sent a sticker.");
        assert_eq!(row(json!({ "excerpt": "", "kind": "Document", "sender": "1" })), "You sent a file.");
        assert_eq!(row(json!({ "unsent": true })), "Ada unsent a message");
        assert_eq!(row(json!({ "sender": "1", "reaction": { "emoji": "💛", "name": "Noah", "kind": "Image" } })), "Noah reacted 💛 to your photo");
    }

    #[test]
    fn mentions_are_counted_as_messenger_counts() {
        let message = Message::read(&json!({ "body": "🥐 @Ada Lin hi", "mentions": [[90, 2], [3, 8]], "mentioned": ["5", "7"] }), "1");
        assert_eq!(message.mentions.iter().map(|(at, person)| (&message.body[at.clone()], person.as_str())).collect::<Vec<_>>(), [("@Ada Lin", "7")]);
    }

    #[test]
    fn a_reaction_shows_before_the_server_tells_of_it() {
        assert_eq!(reaction_line("❤️ 2 😆 1", None, None), ("❤️😆".into(), 3));
        assert_eq!(reaction_line("❤️ 1", Some("❤"), Some("😆")), ("😆".into(), 1));
        assert_eq!(reaction_line("❤️ 1", Some("❤️"), Some("")), (String::new(), 0));
        assert_eq!(reaction_line("", None, Some("👍")), ("👍".into(), 1));
    }

    #[test]
    fn links_end_where_the_sentence_goes_on() {
        let found = |text: &str| links(text).into_iter().map(|at| text[at].to_owned()).collect::<Vec<_>>();
        assert_eq!(found("See https://a.example/b, and (http://c.example/d_(e))."), ["https://a.example/b", "http://c.example/d_(e)"]);
        assert_eq!(found("https:// nothing"), Vec::<String>::new());
    }

    #[test]
    fn names_are_counted_as_messenger_counts() {
        let chosen = [("8".to_owned(), "@Noah".to_owned()), ("7".to_owned(), "@Maya Chen".to_owned()), ("9".to_owned(), "@Gone".to_owned())];
        assert_eq!(named("🥐 @Maya Chen and @Noah", &chosen), [("7".into(), 3, 10), ("8".into(), 18, 5)]);
    }

    #[test]
    fn a_name_that_starts_another_does_not_take_its_place() {
        let chosen = [("1".to_owned(), "@An".to_owned()), ("2".to_owned(), "@An Nguyen".to_owned())];
        assert_eq!(named("@An Nguyen and @An", &chosen), [("2".into(), 0, 10), ("1".into(), 15, 3)]);
        assert_eq!(named("@An and @An Nguyen", &chosen), [("1".into(), 0, 3), ("2".into(), 8, 10)]);
    }
}
