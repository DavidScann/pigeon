//! Pictures of people and chats, and the files of messages: fetched when they come into view or are asked
//! for, and kept in the account's folder.

use crate::{
    core::{Core, News},
    data::{Kind, Message},
    engine::{self, Place, Read},
    files::{self, Still, hashed},
    when::now_ms,
};
use futures::{StreamExt, channel::mpsc};
use gpui::Context;
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

/// The most that one file may take; the core refuses larger ones.
const ROOM: u64 = 2_000_000_000;
/// A failed picture is asked for again after this long at the earliest.
const PAUSE_MS: i64 = 60_000;

/// The one shown stays until its successor is there, so none ever blinks.
#[derive(Default)]
pub struct Faces {
    folder: PathBuf,
    /// Version and file by key: a chat's number, or `c:` and a person's.
    held: HashMap<String, (String, PathBuf)>,
    wanted: HashSet<String>,
    loading: HashSet<String>,
    failed: HashMap<String, i64>,
    /// New ones were wanted since the last look.
    due: bool,
}

impl Faces {
    pub fn open(&mut self, account: &Path) {
        *self = Self { folder: account.join("faces"), ..Self::default() };
        for file in std::fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if let Some((key, version)) = name.split_once('.') && version.bytes().all(|b| b.is_ascii_digit() || b == b'-') {
                self.held.insert(key.replace('_', ":"), (version.into(), file.path()));
            }
        }
    }

    pub fn again(&mut self) { self.due = true; }
}

/// The picture of an account that is not open, as it was when it last was.
pub fn face_of(account: &str) -> Option<PathBuf> {
    let start = format!("c_{account}.");
    std::fs::read_dir(crate::keep::base().ok()?.join(format!("account-{account}")).join("faces")).ok()?.flatten()
        .filter(|file| file.file_name().to_string_lossy().starts_with(&start))
        .max_by_key(|file| file.metadata().and_then(|about| about.modified()).ok()).map(|file| file.path())
}

/// What is known of the files of one message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub encrypted: bool,
    pub gif: bool,
    pub size: i64,
    pub seconds: f64,
    pub bars: Vec<u8>,
    /// Number and name of each file. A sealed message has one, with the number 0.
    pub parts: Vec<(i64, String)>,
    pub stills: HashMap<i64, Still>,
    /// How far a fetch is, by the file's number.
    pub fetching: HashMap<i64, f32>,
    /// Nothing more is on its way.
    pub settled: bool,
    pub failed_at: i64,
}

#[derive(Default)]
pub struct Media {
    pub demo: bool,
    pub folder: PathBuf,
    known: HashMap<String, Shown>,
    pictures: HashMap<String, Option<PathBuf>>,
    shapes: HashMap<PathBuf, f32>,
    /// Pictures that could not be fetched: their address no longer works.
    lost: HashSet<String>,
}

impl Media {
    pub fn open(&mut self, account: &Path) { *self = Self { demo: self.demo, folder: account.join("media"), ..Self::default() }; }

    /// Links are new, so what failed can work now.
    pub fn again(&mut self) {
        self.known.retain(|_, shown| shown.failed_at == 0);
        self.pictures.retain(|_, file| file.is_some());
        self.lost.clear();
    }

    pub fn of(&self, message: &str) -> Option<&Shown> { self.known.get(message) }

    /// The first picture of a message.
    pub fn still(&self, message: &str) -> Option<PathBuf> { self.of(message)?.stills.values().next().map(|still| still.file.clone()) }

    /// One that `side_picture` fetched.
    pub fn picture(&self, key: &str) -> Option<PathBuf> { self.pictures.get(key).cloned().flatten() }

    /// How tall a picture is for its width. Read once.
    pub fn shape(&mut self, file: &Path) -> f32 {
        if let Some(found) = self.shapes.get(file) { return *found; }
        *self.shapes.entry(file.into()).or_insert(files::shape(file).unwrap_or(0.5))
    }

    pub fn is_lost(&self, key: &str) -> bool { self.lost.contains(key) }

    /// A folder of its own for each file, so that it can keep its name.
    pub fn home(&self, key: &str) -> PathBuf {
        if key.starts_with("story/") { self.stories().join(hashed(key)) } else { self.folder.join(hashed(key)) }
    }

    /// Stories lie by themselves, as they go away after a day.
    pub fn stories(&self) -> PathBuf { self.folder.with_file_name("stories") }
}

enum Heard {
    Facts(Shown),
    Still(i64, Still),
    Done(bool),
}

/// The whole file, once it is here.
fn here(home: &Path) -> Option<PathBuf> {
    std::fs::read_dir(home).ok()?.flatten().map(|file| file.path())
        .find(|path| path.file_name().is_some_and(|name| name != "still" && !name.to_string_lossy().starts_with('.')) && path.extension().is_none_or(|e| ["small", "small-next", "upright", "upright-next", "next"].iter().all(|ours| e != *ours)))
}

/// Fetches one file to its own folder. Waits for the network. `told` hears how far it is.
fn fetch(place: &Place, folder: &Path, home: &Path, message: &Message, token: i64, said: &str, told: Option<&dyn Fn(f32)>) -> Result<PathBuf, &'static str> {
    const LOST: &str = "Couldn’t load this file.";
    if let Some(found) = here(home) { return Ok(found); }
    std::fs::create_dir_all(home).map_err(|_| LOST)?;
    let begun = place.chat("", json!({ "begin_transfer": {} })).map_err(|_| "This file isn’t available right now.")?;
    let transfer = begun["transfer"].clone();
    let staged = home.join(format!(".to-{:016x}", rand::random::<u64>()));
    let ask = json!({ "fetch": { "message": message.id, "token": token, "transfer": transfer, "directory": folder, "room": ROOM, "to": staged } });
    let fetched = if let Some(told) = told { std::thread::scope(|scope| {
        let fetching = scope.spawn(|| place.chat(&message.thread, ask));
        while !fetching.is_finished() {
            std::thread::sleep(Duration::from_millis(80));
            if let Ok(progress) = place.chat("", json!({ "transfer_progress": { "transfer": transfer } })) && progress.number("total") > 500_000 {
                told(progress.number("done") as f32 / progress.number("total") as f32);
            }
        }
        fetching.join().is_ok_and(|answer| answer.is_ok())
    }) } else { place.chat(&message.thread, ask).is_ok() };
    let why = place.chat("", json!({ "end_transfer": { "transfer": transfer } })).map_or(0, |ended| ended.number("why"));
    if !fetched {
        let _ = std::fs::remove_file(&staged);
        return Err(match why { 2 => "This file is too large.", 3 => "There isn’t enough room on this computer.", _ => LOST });
    }
    let file = home.join(files::safe_name(said, message.kind, &staged));
    std::fs::rename(&staged, &file).map_err(|_| LOST)?;
    Ok(file)
}

/// The picture of a sticker in a chat. Waits for the network.
pub fn sticker(place: &Place, folder: &Path, thread: &str, id: &str) -> Option<PathBuf> {
    let row = place.chat(thread, json!({ "parts": { "message": id } })).ok()?;
    let token = if row.flag("encrypted") { 0 } else { row.rows("parts").first()?.number("token") };
    let message = Message { id: id.into(), thread: thread.into(), kind: Kind::Sticker, ..Message::default() };
    fetch(place, folder, &folder.join(hashed(&format!("{id}/{token}"))), &message, token, "", None).ok()
}

impl Core {
    /// Someone's picture: the first of these keys that has one. Asked for while it is on screen.
    pub fn face(&mut self, keys: &[&str], cx: &mut Context<Self>) -> Option<PathBuf> {
        for key in keys {
            if !key.is_empty() && self.faces.wanted.insert((*key).to_owned()) { self.faces.due = true; }
        }
        if self.faces.due && self.place.session != 0 { self.look_for_faces(cx); }
        keys.iter().find_map(|key| self.faces.held.get(*key)).map(|held| held.1.clone())
    }

    /// Asks which pictures are new, once for all that came into view together.
    fn look_for_faces(&mut self, cx: &mut Context<Self>) {
        self.faces.due = false;
        self.go(cx, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(100)).await;
            let Ok(asked) = this.update(cx, |core, cx| {
                let keys: Vec<String> = core.faces.wanted.iter().cloned().collect();
                core.ask(cx, move |place| place.chat("", json!({ "picture_versions": { "keys": keys } })))
            }) else { return };
            let Ok(found) = asked.await else { return };
            let _ = this.update(cx, |core, cx| {
                for (key, version) in found["versions"].as_object().into_iter().flatten() {
                    let Some(version) = version.as_str() else { continue };
                    if core.faces.held.get(key).is_none_or(|held| held.0 != version) { core.fetch_face(key.clone(), version.to_owned(), cx); }
                }
            });
        }).detach();
    }

    fn fetch_face(&mut self, key: String, version: String, cx: &mut Context<Self>) {
        let tried = format!("{key}.{version}");
        if self.faces.failed.get(&tried).is_some_and(|at| now_ms() - at < PAUSE_MS) || !self.faces.loading.insert(key.clone()) { return; }
        let (place, to) = (self.place.clone(), self.faces.folder.join(format!("{}.{version}", key.replace(':', "_"))));
        let fetched = engine::download({ let (key, to) = (key.clone(), to.clone()); move || place.chat("", json!({ "picture": { "key": key, "to": to } })).is_ok() });
        self.go(cx, async move |this, cx| {
            let fetched = fetched.await.unwrap_or(false);
            let _ = this.update(cx, |core, cx| {
                core.faces.loading.remove(&key);
                if !fetched { core.faces.failed.insert(tried, now_ms()); return; }
                if let Some((_, old)) = core.faces.held.insert(key, (version, to.clone())) && old != to {
                    crate::sharp::replaced(&old, &to, cx);
                    let _ = std::fs::remove_file(old);
                }
                cx.notify();
            });
        }).detach();
    }

    /// Fetches what the row of this message shows, the first time it is on screen.
    pub fn want_media(&mut self, message: &Message, cx: &mut Context<Self>) {
        if self.media.known.contains_key(&message.id) || !message.kind.filed() || message.unsent { return; }
        #[cfg(feature = "demo")]
        if self.media.demo { self.media.known.insert(message.id.clone(), crate::demo::shown(message, &self.media.folder)); return cx.emit(News::Media(message.id.clone())); }
        if self.place.session == 0 { return; }
        self.media.known.insert(message.id.clone(), Shown::default());
        let (place, message, folder) = (self.place.clone(), message.clone(), self.media.folder.clone());
        let homes = { let folder = folder.clone(); move |id: &str, token: i64| folder.join(hashed(&format!("{id}/{token}"))) };
        let (tell, mut told) = mpsc::unbounded();
        let id = message.id.clone();
        drop(engine::download(move || {
            let tell = |heard| { let _ = tell.unbounded_send(heard); };
            let Ok(row) = place.chat(&message.thread, json!({ "parts": { "message": message.id } })) else { return tell(Heard::Done(false)) };
            let mut shown = Shown {
                encrypted: row.flag("encrypted"), gif: row.flag("gif"), size: row.number("size"), seconds: row["seconds"].as_f64().unwrap_or(0.),
                bars: row.rows("bars").iter().filter_map(|bar| bar.as_u64()).map(|bar| bar as u8).collect(),
                parts: row.rows("parts").iter().map(|part| (part.number("token"), part.text("name").to_owned())).collect(),
                ..Shown::default()
            };
            if shown.encrypted { shown.parts = vec![(0, shown.parts.first().map(|part| part.1.clone()).unwrap_or_default())]; }
            let parts = shown.parts.clone();
            // A sealed GIF is a film. A large one is not fetched unasked, and shows its still.
            let whole = message.kind == Kind::Image || message.kind == Kind::Sticker || message.kind == Kind::Gif && (!shown.encrypted || shown.size as u64 <= crate::loops::MOST);
            let show = if message.kind == Kind::Gif { files::moving } else { files::still };
            tell(Heard::Facts(shown));
            if !message.kind.pictured() { return tell(Heard::Done(!parts.is_empty())); }
            let mut fine = !parts.is_empty();
            for (token, name) in parts {
                let home = homes(&message.id, token);
                if let Some(still) = here(&home).and_then(|file| show(&file)) { tell(Heard::Still(token, still)); continue; }
                let small = home.join("still");
                let _ = std::fs::create_dir_all(&home);
                if small.exists() || place.chat(&message.thread, json!({ "preview": { "message": message.id, "token": token, "to": small } })).is_ok() {
                    if let Some(still) = files::still(&small) { tell(Heard::Still(token, still)); } else { let _ = std::fs::remove_file(&small); }
                }
                if !whole { fine &= small.exists(); continue; }
                match fetch(&place, &folder, &home, &message, token, &name, None).ok().and_then(|file| show(&file)) {
                    Some(still) => tell(Heard::Still(token, still)),
                    None => fine &= small.exists(),
                }
            }
            tell(Heard::Done(fine));
        }));
        self.go(cx, async move |this, cx| {
            while let Some(heard) = told.next().await {
                let known = this.update(cx, |core, cx| {
                    let Some(shown) = core.media.known.get_mut(&id) else { return false };
                    match heard {
                        Heard::Facts(facts) => *shown = facts,
                        Heard::Still(token, still) => { shown.stills.insert(token, still); }
                        Heard::Done(fine) => { shown.settled = true; shown.failed_at = if fine { 0 } else { now_ms() }; }
                    }
                    cx.emit(News::Media(id.clone()));
                    cx.notify();
                    true
                });
                if !matches!(known, Ok(true)) { break; }
            }
        }).detach();
    }

    /// The whole file of a message, then what is to be done with it. Says so when it cannot be fetched.
    pub fn with_file(&mut self, message: &Message, token: i64, cx: &mut Context<Self>, then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static) {
        let home = self.media.home(&format!("{}/{token}", message.id));
        if let Some(file) = here(&home) { return then(self, file, cx); }
        let name = self.media.of(&message.id).and_then(|shown| shown.parts.iter().find(|part| part.0 == token)).map(|part| part.1.clone()).unwrap_or_default();
        if self.place.session == 0 { return self.say("This file isn’t available right now.", cx); }
        let shown = self.media.known.entry(message.id.clone()).or_default();
        if shown.fetching.contains_key(&token) { return; }
        shown.fetching.insert(token, 0.);
        cx.notify();
        let (place, folder, message) = (self.place.clone(), self.media.folder.clone(), message.clone());
        let id = message.id.clone();
        let (tell, mut told) = mpsc::unbounded();
        let fetched = engine::aside(move || fetch(&place, &folder, &home, &message, token, &name, Some(&|part| { let _ = tell.unbounded_send(part); })));
        self.go(cx, async move |this, cx| {
            while let Some(part) = told.next().await {
                let _ = this.update(cx, |core, cx| {
                    if let Some(shown) = core.media.known.get_mut(&id) { shown.fetching.insert(token, part); cx.notify(); }
                });
            }
            let fetched = fetched.await.unwrap_or(Err("Couldn’t load this file."));
            let _ = this.update(cx, |core, cx| {
                if let Some(shown) = core.media.known.get_mut(&id) { shown.fetching.remove(&token); }
                cx.notify();
                match fetched { Ok(file) => then(core, file, cx), Err(why) => core.say(why, cx) }
            });
        }).detach();
    }

    /// A picture that is not a file of a message: a link's, a theme's, a sticker's, a GIF's. `ask` gets the
    /// place where it is to be written.
    pub fn side_picture(&mut self, key: &str, thread: &str, ask: impl FnOnce(&Path) -> serde_json::Value, cx: &mut Context<Self>) -> Option<PathBuf> {
        if let Some(found) = self.media.pictures.get(key) { return found.clone(); }
        #[cfg(feature = "demo")]
        if self.media.demo && key.starts_with("card/") { return Some(crate::demo::story(&key[5..])); }
        let home = self.media.home(key);
        let file = home.join("still");
        self.media.pictures.insert(key.to_owned(), file.exists().then(|| file.clone()));
        if file.exists() { return Some(file); }
        if self.place.session == 0 { self.media.pictures.remove(key); return None; }
        let (place, thread, what, key) = (self.place.clone(), thread.to_owned(), ask(&file), key.to_owned());
        let fetched = engine::download({ let file = file.clone(); move || {
            std::fs::create_dir_all(home).is_ok() && place.chat(&thread, what).is_ok() && files::still(&file).is_some()
        } });
        self.go(cx, async move |this, cx| {
            let fetched = fetched.await.unwrap_or(false);
            let _ = this.update(cx, |core, cx| {
                if !fetched { core.media.lost.insert(key); return; }
                core.media.pictures.insert(key, Some(file));
                cx.emit(News::Look);
                cx.notify();
            });
        }).detach();
        None
    }
}
