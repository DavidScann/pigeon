//! Who has a note or a story up, what it is, and in which order the row over the chats shows it. The
//! order and the pace of asking are those of the phone app's `Stories.java`.

use crate::read::{Answer, Read};
use serde_json::{Value, json};
use std::collections::HashSet;

/// People asked about in one request; the server refuses more.
const TOGETHER: usize = 5;
/// Most people in the row.
const MOST: usize = 40;
/// Longest note, in UTF-16 units.
pub const NOTE_LIMIT: usize = 60;
/// What a story can be reacted to with, in Facebook's order.
pub const REACTIONS: [&str; 7] = ["👍", "❤️", "😆", "😮", "😢", "😡", "🤗"];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort { Note, Photo, Video }

#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    pub id: String,
    /// Unix seconds.
    pub at: i64,
    pub seen: bool,
    /// Its owner takes an answer.
    pub answerable: bool,
    pub sort: Sort,
    pub title: String,
    pub artist: String,
    /// Where in its song a note starts, in milliseconds. Nothing when there is no recording.
    pub from: Option<u32>,
    pub text: String,
}

impl Card {
    fn read(line: &str) -> Option<(&str, Self)> {
        let part: Vec<&str> = line.splitn(10, '\t').collect();
        let [owner, id, at, seen, answerable, sort, title, artist, from, text] = part[..] else { return None };
        let sort = match sort { "note" => Sort::Note, "video" => Sort::Video, "photo" => Sort::Photo, _ => return None };
        Some((owner, Self { id: id.into(), at: at.parse().ok()?, seen: seen == "1", answerable: answerable == "1", sort, title: title.into(), artist: artist.into(), from: from.parse().ok(), text: text.into() }))
    }

    /// Its words, then its song.
    pub fn words(&self) -> String {
        let song = if self.artist.is_empty() { self.title.clone() } else { format!("{} · {}", self.title, self.artist) };
        match (self.text.as_str(), song.as_str()) { (text, "") => text.into(), ("", song) => format!("♪ {song}"), (text, song) => format!("{text}\n♪ {song}") }
    }

    /// Title and artist of its song.
    pub fn song(&self) -> Option<(&str, &str)> { (!self.title.is_empty()).then_some((self.title.as_str(), self.artist.as_str())) }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Person {
    pub id: String,
    pub name: String,
    /// Something is up. What, the cards say.
    pub up: bool,
    /// Before the cards were read.
    pub seen: bool,
    pub own: bool,
    /// The one-to-one chat with them. An encrypted one has a number of its own.
    pub thread: Option<String>,
    /// Nothing until they were read.
    pub cards: Option<Vec<Card>>,
}

impl Person {
    pub fn read(line: &str) -> Option<Self> {
        let part: Vec<&str> = line.split('\t').collect();
        let [id, name, up, seen] = part[..] else { return None };
        Some(Self { id: id.into(), name: name.into(), up: up == "1", seen: seen == "1", ..Self::default() })
    }

    fn all(&self) -> impl Iterator<Item = &Card> { self.cards.iter().flatten() }

    pub fn note(&self) -> Option<&Card> { self.all().find(|card| card.sort == Sort::Note) }

    pub fn stories(&self) -> Vec<Card> { self.all().filter(|card| card.sort != Sort::Note).cloned().collect() }

    pub fn has_story(&self) -> bool { if self.cards.is_some() { self.all().any(|card| card.sort != Sort::Note) } else { self.up } }

    pub fn unseen(&self) -> bool { if self.cards.is_some() { self.all().any(|card| card.sort != Sort::Note && !card.seen) } else { self.up && !self.seen } }
}

#[derive(Default)]
pub struct Stories {
    /// The account itself, then the others, the closest first.
    pub people: Vec<Person>,
    pub loaded: bool,
    /// Opened or answered here: with read receipts off, the server does not know of the first.
    pub opened: HashSet<String>,
    pub answered: HashSet<String>,
}

/// A piece of the row that came.
pub enum Heard { People(Vec<Person>), Cards(Vec<String>, Vec<String>), Failed }

/// Everything the row shows, piece by piece. Waits for the network.
pub fn read_all(ask: impl Fn(Value) -> Answer, tell: impl Fn(Heard)) {
    let lines = |what: Value| -> Option<Vec<String>> { Some(ask(what).ok()?.rows("lines").iter().filter_map(Value::as_str).map(str::to_owned).collect()) };
    let own = lines(json!({ "story_own": {} })).and_then(|lines| Person::read(lines.first()?)).map(|own| Person { own: true, ..own });
    let Some(tray) = lines(json!({ "story_tray": {} })) else { return tell(Heard::Failed) };
    let mut people: Vec<Person> = own.into_iter().chain(tray.iter().filter_map(|line| Person::read(line))).collect();
    for person in people.iter_mut().filter(|person| !person.own) {
        person.thread = ask(json!({ "chat_with": { "person": person.id } })).ok().and_then(|found| found.words("thread"));
    }
    let up: Vec<String> = people.iter().filter(|person| person.up).take(MOST).map(|person| person.id.clone()).collect();
    tell(Heard::People(people));
    for some in up.chunks(TOGETHER) {
        if let Some(cards) = lines(json!({ "story_cards": { "people": some } })) { tell(Heard::Cards(some.to_vec(), cards)); }
    }
}

impl Stories {
    /// The cards of those asked for. Who is not in the answer has none.
    pub fn fill(&mut self, asked: &[String], lines: &[String]) {
        let cards: Vec<_> = lines.iter().filter_map(|line| Card::read(line)).collect();
        for person in self.people.iter_mut().filter(|person| asked.contains(&person.id)) {
            person.cards = Some(cards.iter().filter(|card| card.0 == person.id).map(|(_, card)| Card { seen: card.seen || self.opened.contains(&card.id), ..card.clone() }).collect());
        }
    }

    pub fn of(&self, person: &str) -> Option<&Person> { self.people.iter().find(|one| one.id == person) }

    pub fn answered(&mut self, card: &str) { self.answered.insert(card.into()); }

    /// The row: who has something up and, after Messenger's own formula, who is active. The account itself is first.
    pub fn row(&self, active: &[(String, String)], now: i64) -> Vec<Person> {
        let is_active = |person: &Person| active.iter().any(|(chat, _)| *chat == person.id || person.thread.as_ref() == Some(chat));
        let mut row: Vec<(f64, Person)> = Vec::new();
        for (place, person) in self.people.iter().filter(|person| !person.own).enumerate() {
            let shown = person.up && person.cards.as_ref().is_none_or(|cards| !cards.is_empty());
            if shown || is_active(person) { row.push((self.score(person, place as f64, is_active(person), now), person.clone())); }
        }
        for (chat, name) in active {
            if row.iter().any(|(_, person)| person.id == *chat || person.thread.as_ref() == Some(chat)) { continue; }
            let person = Person { id: chat.clone(), name: name.clone(), thread: Some(chat.clone()), ..Person::default() };
            row.push((self.score(&person, f64::INFINITY, true, now), person));
        }
        row.sort_by(|a, b| b.0.total_cmp(&a.0));
        self.people.iter().find(|person| person.own).cloned().into_iter().chain(row.into_iter().map(|one| one.1)).take(MOST).collect()
    }

    fn score(&self, person: &Person, place: f64, active: bool, now: i64) -> f64 {
        let mut score = 0.034 + 0.589 * (-place / 22.).exp();
        if active { score += 0.416; }
        if let Some(note) = person.note() { score += if self.answered.contains(&note.id) { -500. } else { 0.4 * (1. - (now - note.at) as f64 / 86_400.).clamp(0., 1.) }; }
        if person.unseen() { score += 0.14; }
        score
    }
}

/// How a change ended that others see, in words where it did not go well.
pub fn outcome(answer: Answer) -> i64 {
    match answer { Ok(answer) => answer["done"].as_i64().unwrap_or(2), Err(why) => if why == "internal" { 2 } else { 1 } }
}

/// An audience as Messenger names it.
pub fn audience(code: &str) -> &'static str {
    match code { "CONTACTS" => "Friends and connections", "FRIENDS" => "Friends", "PUBLIC" => "Public", _ => "Custom" }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stories() -> Stories {
        let people = ["1\tMe\t1\t1", "2\tNear\t1\t0", "3\tFar\t1\t0", "4\tNothing\t0\t0", "5\tEnded\t1\t0", "no line"];
        let mut stories = Stories { people: people.iter().filter_map(|line| Person::read(line)).collect(), ..Stories::default() };
        stories.people[0].own = true;
        stories
    }

    #[test]
    fn cards_go_to_their_people() {
        let mut stories = stories();
        stories.opened.insert("b".into());
        let asked = ["2", "3", "5"].map(str::to_owned);
        stories.fill(&asked, &["2\ta\t100\t0\t1\tnote\tSong\tSinger\t0\tone\ttwo".into(), "2\tb\t100\t0\t1\tphoto\t\t\t\t".into(), "3\tc\t100\t0\t0\tvideo\t\t\t\t".into(), "broken".into()]);
        let near = stories.of("2").unwrap();
        assert_eq!(near.note().unwrap().words(), "one\ttwo\n♪ Song · Singer");
        assert_eq!((near.note().unwrap().song(), near.note().unwrap().from), (Some(("Song", "Singer")), Some(0)));
        assert!(near.has_story() && !near.unseen(), "opened here before");
        assert!(stories.of("3").unwrap().unseen());
        assert_eq!(stories.of("5").unwrap().cards, Some(Vec::new()));
        assert_eq!(stories.of("4").unwrap().cards, None);
    }

    #[test]
    fn the_row_has_the_account_first_and_what_was_answered_last() {
        let mut stories = stories();
        let asked = ["2", "3", "5"].map(str::to_owned);
        stories.fill(&asked, &["2\ta\t100\t0\t1\tnote\t\t\t\thello".into(), "3\tc\t100\t0\t0\tphoto\t\t\t\t".into()]);
        let names = |stories: &Stories, active: &[(String, String)]| stories.row(active, 100).into_iter().map(|person| person.name).collect::<Vec<_>>();
        assert_eq!(names(&stories, &[]), ["Me", "Near", "Far"]);
        assert_eq!(names(&stories, &[("9".into(), "Here".into()), ("4".into(), "Nothing".into())]), ["Me", "Near", "Nothing", "Far", "Here"]);
        stories.answered("a");
        assert_eq!(names(&stories, &[]), ["Me", "Far", "Near"]);
    }

    #[test]
    fn the_row_comes_piece_by_piece() {
        let ask = |what: Value| Ok(match what.as_object().unwrap().keys().next().unwrap().as_str() {
            "story_own" => json!({ "lines": ["1\tMe\t0\t0"] }),
            "story_tray" => json!({ "lines": (2..9).map(|id| format!("{id}\tP{id}\t1\t0")).collect::<Vec<_>>() }),
            "chat_with" => json!({ "thread": "9" }),
            _ => json!({ "lines": what["story_cards"]["people"] }),
        });
        let told = std::cell::RefCell::new(Vec::new());
        read_all(ask, |heard| told.borrow_mut().push(match heard {
            Heard::People(people) => { assert!(people[0].own && people[0].thread.is_none() && people[1].thread.as_deref() == Some("9")); people.len() }
            Heard::Cards(asked, lines) => { assert_eq!(asked, lines); asked.len() }
            Heard::Failed => 0,
        }));
        assert_eq!(*told.borrow(), [8, 5, 2], "no more than five are asked about at once");
        read_all(|_| Err("no_session".into()), |heard| assert!(matches!(heard, Heard::Failed)));
    }
}
