//! Who has a note or a story up, what it is, and in which order the row over the chats shows it. The
//! order and the pace of asking are those of the phone app's `Stories.java`.

use crate::{
    core::Core,
    engine::{self, Place, Read},
    when::now_ms,
};
use futures::{StreamExt, channel::mpsc};
use gpui::{AsyncApp, Context, WeakEntity};
use serde_json::{Value, json};
use std::{collections::HashSet, path::Path, time::{Duration, SystemTime}};

/// People asked about in one request; the server refuses more.
const TOGETHER: usize = 5;
/// Most people in the row.
const MOST: usize = 40;
/// Longest note, in UTF-16 units.
pub const NOTE_LIMIT: usize = 60;
/// What a story can be reacted to with, in Facebook's order.
pub const REACTIONS: [&str; 7] = ["👍", "❤️", "😆", "😮", "😢", "😡", "🤗"];
const EVERY_MS: i64 = 600_000;
const RETRY_MS: i64 = 70_000;
/// How long a note or a story is up.
const UP: Duration = Duration::from_secs(86_400);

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
    title: String,
    artist: String,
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

    #[cfg(feature = "demo")]
    pub fn made_up(id: &str, minutes: i64, sort: Sort, text: &str, song: &str, seen: bool) -> Self {
        let (title, artist) = song.split_once(" · ").unwrap_or((song, ""));
        Self { id: id.into(), at: now_ms() / 1000 - minutes * 60, seen, answerable: true, sort, title: title.into(), artist: artist.into(), from: (!song.is_empty()).then_some(5_000), text: text.into() }
    }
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
    fn read(line: &str) -> Option<Self> {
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
    loading: bool,
    next: i64,
    /// Opened or answered here: with read receipts off, the server does not know of the first.
    opened: HashSet<String>,
    answered: HashSet<String>,
}

enum Heard { People(Vec<Person>), Cards(Vec<String>, Vec<String>), Failed }

/// Everything the row shows, piece by piece. Waits for the network.
fn read_all(place: &Place, tell: impl Fn(Heard)) {
    let lines = |ask: Value| -> Option<Vec<String>> { Some(place.chat("", ask).ok()?.rows("lines").iter().filter_map(Value::as_str).map(str::to_owned).collect()) };
    let own = lines(json!({ "story_own": {} })).and_then(|lines| Person::read(lines.first()?)).map(|own| Person { own: true, ..own });
    let Some(tray) = lines(json!({ "story_tray": {} })) else { return tell(Heard::Failed) };
    let mut people: Vec<Person> = own.into_iter().chain(tray.iter().filter_map(|line| Person::read(line))).collect();
    for person in people.iter_mut().filter(|person| !person.own) {
        person.thread = place.chat("", json!({ "chat_with": { "person": person.id } })).ok().and_then(|found| found.words("thread"));
    }
    let up: Vec<String> = people.iter().filter(|person| person.up).take(MOST).map(|person| person.id.clone()).collect();
    tell(Heard::People(people));
    for some in up.chunks(TOGETHER) {
        if let Some(cards) = lines(json!({ "story_cards": { "people": some } })) { tell(Heard::Cards(some.to_vec(), cards)); }
    }
}

impl Stories {
    /// The cards of those asked for. Who is not in the answer has none.
    fn fill(&mut self, asked: &[String], lines: &[String]) {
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

    pub fn soon(&mut self) { self.next = 0; }
}

/// How a change ended that others see, in words where it did not go well.
pub fn outcome(answer: engine::Answer) -> i64 {
    match answer { Ok(answer) => answer["done"].as_i64().unwrap_or(2), Err(why) => if why == "internal" { 2 } else { 1 } }
}

/// Takes away the files of stories that have ended.
pub fn forget_old(folder: &Path) {
    for home in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let ended = home.metadata().and_then(|data| data.modified()).is_ok_and(|at| SystemTime::now().duration_since(at).is_ok_and(|age| age > UP));
        if ended { let _ = std::fs::remove_dir_all(home.path()); }
    }
}

impl Core {
    /// Reads the row when it is time. Asked with every word from the core.
    pub fn read_stories(&mut self, cx: &mut Context<Self>) {
        if self.demo || !self.keep.saved.stories || !self.online() || !self.in_front || self.stories.loading || now_ms() < self.stories.next { return; }
        self.stories.loading = true;
        self.stories.next = now_ms() + EVERY_MS;
        let (place, folder) = (self.place.clone(), self.media.stories());
        let (tell, mut told) = mpsc::unbounded();
        drop(engine::aside(move || { forget_old(&folder); read_all(&place, |heard| { let _ = tell.unbounded_send(heard); }); }));
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(heard) = told.next().await {
                let _ = this.update(cx, |core, cx| {
                    let stories = &mut core.stories;
                    match heard {
                        Heard::People(mut people) => {
                            // What was read before stays until its successor is there.
                            for person in &mut people { person.cards = stories.of(&person.id).filter(|_| person.up).and_then(|old| old.cards.clone()); }
                            (stories.people, stories.loaded) = (people, true);
                        }
                        Heard::Cards(asked, lines) => stories.fill(&asked, &lines),
                        Heard::Failed => stories.next = now_ms() + RETRY_MS,
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |core, cx| { core.stories.loading = false; cx.notify(); });
        }).detach();
    }

    pub fn story_row(&self) -> Vec<Person> {
        let active: Vec<_> = self.chats.iter().filter(|chat| !chat.group && self.is_active(&chat.id)).map(|chat| (chat.id.clone(), chat.name.clone())).collect();
        self.stories.row(&active, now_ms() / 1000)
    }

    /// The person looks at this story now. Its owner is told, unless read receipts are off.
    pub fn saw_story(&mut self, card: &str, cx: &mut Context<Self>) {
        if !self.stories.opened.insert(card.to_owned()) { return; }
        for one in self.stories.people.iter_mut().flat_map(|person| person.cards.iter_mut().flatten()) { if one.id == card { one.seen = true; } }
        cx.notify();
        if !self.demo { drop(self.ask_far("", json!({ "story_seen": { "story": card } }))); }
    }

    /// Asks for a change that others see, once, and says how it ended where that is not plain to see.
    pub fn story_change(&mut self, thread: &str, what: Value, words: [&'static str; 3], cx: &mut Context<Self>) -> gpui::Task<bool> {
        let asked = self.ask_far(thread, what);
        let demo = self.demo;
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let ended = if demo { cx.background_executor().timer(Duration::from_millis(500)).await; 0 } else { outcome(asked.await).clamp(0, 2) };
            let _ = this.update(cx, |core, cx| {
                if !words[ended as usize].is_empty() { core.say(words[ended as usize], cx); }
                // What was changed shows once the row is read again.
                if ended != 1 { core.stories.soon(); core.read_stories(cx); }
            });
            ended == 0
        })
    }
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
}
