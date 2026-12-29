//! The signed-in account: its connection, its chats and what is on its way. The views draw what is here
//! and ask it for changes; nothing in here draws.

use crate::{
    accounts::Accounts,
    data::{Chat, Info, Kind, Message, NOBODY, same_emoji},
    engine::{self, Answer, Place, Read},
    files, keep::{self, Keep},
    look::{Look, Own, Theme},
    shelf::{Faces, Media},
    stories::{Pace, Stories},
    when::now_ms,
};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, AsyncApp, Context, EventEmitter, Global, SystemNotification, SystemNotificationAction, Task, WeakEntity};
use serde::{Deserialize, Serialize};
use messenger_app::{photos::{Part, settled}, rights::Offer, rings::Rings};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::{Zeroize, Zeroizing};

const PAGE: usize = 40;
/// How long a question for news waits. It is also how often the core is asked who types and who is active.
const WAIT_MS: u64 = 1_500;
/// After this long without being taken, a message is the person's turn again.
const PATIENCE_MS: i64 = 90_000;
/// A theme that could not be read is asked for again after this long at the earliest.
const THEME_PAUSE_MS: i64 = 60_000;

/// What must stay secret: the Facebook session and the key of the encrypted chats.
#[derive(Clone, Default, Deserialize, Serialize)]
struct Secrets { cookies: String, key: String }

impl Drop for Secrets {
    fn drop(&mut self) { self.cookies.zeroize(); self.key.zeroize(); }
}

impl Secrets {
    fn read((_, bytes): (String, Vec<u8>)) -> Option<Self> { serde_json::from_slice(&Zeroizing::new(bytes)).ok() }
}

fn account_of(cookies: &str) -> Option<String> { engine::ask(&json!({ "op": "account", "cookies": cookies })).ok().and_then(|answer| answer.words("account")) }

/// Waits a little for messages that are on their way or made ready, and tells whether none is any more. They would be lost.
async fn all_sent(core: &Weak, cx: &mut AsyncApp) -> bool {
    for _ in 0..50 {
        if !core.update(cx, |core, _| core.sends()).unwrap_or(false) { return true; }
        cx.background_executor().timer(Duration::from_millis(100)).await;
    }
    false
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum List { #[default] Chats, Requests, Spam, Archived }

impl List {
    pub fn name(self) -> &'static str {
        match self { Self::Chats => "chats", Self::Requests => "requests", Self::Spam => "spam", Self::Archived => "archived" }
    }
    pub fn title(self) -> &'static str {
        match self { Self::Chats => "Chats", Self::Requests => "Message requests", Self::Spam => "Spam", Self::Archived => "Archived chats" }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage { Opening, SignedOut, SigningIn, Inside }

/// Which chat is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Spot { pub id: String, pub name: String, pub encrypted: bool, pub group: bool }

impl From<&Chat> for Spot {
    fn from(chat: &Chat) -> Self { Self { id: chat.id.clone(), name: chat.name.clone(), encrypted: chat.encrypted, group: chat.group } }
}

/// What a view may have to read again.
pub enum News {
    /// Something saved changed.
    Saved,
    /// Another chat is open.
    Open,
    /// The picture of this message is there, so its row has another height.
    Media(String),
    /// What is on its way changed.
    Outbox,
    /// The themes or the links of the pictures.
    Look,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way { Waiting, Sending, Sent, Unsure, Failed }

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Text,
    /// A large emoji's step.
    Large(u8),
    File(Value),
    Sticker(i64),
    /// A sticker of another message: its chat and its id.
    Copied(String, String),
}

/// Something sent that is not saved as a message yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub thread: String,
    pub text: String,
    /// Person, place and length in UTF-16 units.
    pub mentions: Vec<(String, usize, usize)>,
    pub reply: Option<crate::data::Quote>,
    /// Of a link in the text, for an encrypted chat.
    pub card: Option<crate::preview::Preview>,
    pub what: What,
    pub way: Way,
    pub at: i64,
    /// How far an upload is.
    pub part: Option<f32>,
    request: Option<i64>,
    /// Its chat is encrypted from end to end.
    pub sealed: bool,
    /// It goes with others as one message, once all of them are uploaded.
    pub joined: bool,
    /// It is uploaded and waits for them.
    held: bool,
    pub saved: Option<String>,
    settled: i64,
}

impl Item {
    pub fn new(thread: &str, what: What, text: String) -> Self {
        Self { id: rand::random(), thread: thread.into(), text, mentions: Vec::new(), reply: None, card: None, what, way: Way::Waiting, at: now_ms(), part: None,
            request: None, sealed: false, joined: false, held: false, saved: None, settled: 0 }
    }

    /// The name of what it goes with as one message.
    fn set(&self) -> Option<&str> { match &self.what { What::File(file) if self.joined => file["set"]["id"].as_str(), _ => None } }

    /// To be handed over anew.
    fn renew(&mut self) { (self.way, self.request, self.held, self.saved, self.part, self.at) = (Way::Waiting, None, false, None, None, now_ms()); }

    pub fn kind(&self) -> Kind {
        match &self.what {
            What::Text | What::Large(_) => Kind::Text,
            What::Sticker(_) | What::Copied(..) => Kind::Sticker,
            What::File(file) if file.flag("gif") || file.text("mime") == "image/gif" => Kind::Gif,
            What::File(file) => match file.text("mime").split('/').next() {
                Some("image") => Kind::Image,
                Some("video") => Kind::Video,
                Some("audio") => if file.flag("voice") { Kind::Voice } else { Kind::Audio },
                _ => Kind::Document,
            },
        }
    }

    /// `folder` holds the files of chats, `outbox` those on their way. May wait for the network.
    fn hand(&self, place: &Place, folder: &Path, outbox: &Path) -> Answer {
        let reply = self.reply.as_ref().map(|quote| &quote.id);
        // An encrypted chat takes no sticker by its number: its picture is sent, as from a phone.
        let pictured = |file: Option<PathBuf>| {
            let file = file.ok_or("fetch")?;
            let mut made = crate::files::sticker(&file, outbox).ok_or("fetch");
            if let Ok(made) = &mut made { made["reply"] = json!(reply); }
            let copy = made.as_ref().ok().map(|made| PathBuf::from(made.text("path")));
            let answer = made.map_err(String::from).and_then(|made| place.chat(&self.thread, json!({ "file": { "file": made } })));
            // The core has read it by now.
            for file in [Some(file), copy].into_iter().flatten() { if file.parent() == Some(outbox) { let _ = std::fs::remove_file(file); } }
            answer
        };
        match &self.what {
            What::Sticker(sticker) if self.sealed => return pictured([true, false].into_iter().find_map(|moving| {
                let to = outbox.join(format!("{:016x}.sticker", rand::random::<u64>()));
                place.chat("", json!({ "sticker_picture": { "sticker": sticker, "moving": moving, "to": to } })).ok().map(|_| to)
            })),
            What::Copied(source, message) => {
                let copied = if self.sealed { Err("none".into()) } else { place.chat(&self.thread, json!({ "copy_sticker": { "source": source, "message": message, "reply": reply } })) };
                // One without a number, as from an encrypted chat, goes as its picture too.
                return if copied.as_ref().is_err_and(|why: &String| why == "none") { pictured(crate::shelf::sticker(place, folder, source, message)) } else { copied };
            }
            _ => {}
        }
        place.chat(&self.thread, match &self.what {
            What::Text => json!({ "text": { "text": self.text, "reply": reply, "card": self.card.as_ref().map(crate::preview::Preview::told), "mentions": self.mentions.iter()
                .map(|(person, at, length)| json!({ "person": person, "at": at, "length": length })).collect::<Vec<_>>() } }),
            What::Large(size) => json!({ "large_emoji": { "emoji": self.text, "size": size } }),
            What::File(file) => { let mut file = file.clone(); file["reply"] = json!(reply); json!({ "file": { "file": file } }) }
            What::Sticker(sticker) => json!({ "listed_sticker": { "sticker": sticker, "reply": reply } }),
            What::Copied(..) => unreachable!("handed over above"),
        })
    }
}

/// Where the older messages of encrypted chats stand: the core's own stages, 2 when it takes a PIN, 3 when
/// this computer has joined the account's secure storage.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Restore { pub stage: i64, pub tries: Option<i64>, pub why: String }

/// Why the page for the PIN is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asking {
    /// By itself, before anything else. It goes away when there is nothing to enter.
    First,
    Wanted,
}

/// How a change on the account ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outcome { Done, Not }

pub struct Core {
    pub stage: Stage,
    pub place: Place,
    pub me: String,
    pub list: List,
    pub chats: Vec<Chat>,
    pub loaded: bool,
    pub requests: usize,
    pub phase: String,
    /// The connection of the encrypted chats.
    pub sealed: String,
    /// Facebook no longer takes the saved session.
    pub expired: bool,
    pub typing: HashMap<String, Vec<String>>,
    pub active: HashMap<String, (i64, i64)>,
    pub open: Option<Spot>,
    pub items: Vec<Item>,
    /// Reactions just chosen, by message, until the saved row says the same. Empty takes one back.
    pub chosen: HashMap<String, String>,
    pub keep: Keep,
    pub faces: Faces,
    pub media: Media,
    pub themes: Vec<Theme>,
    /// By number, those in no list among them.
    pub worn: HashMap<i64, Theme>,
    theme_asked: HashMap<i64, i64>,
    pub stories: Stories,
    pub pace: Pace,
    pub restore: Restore,
    pub asking: Option<Asking>,
    /// A PIN is being tried, not only looked whether one can be.
    pub trying: bool,
    pub toast: Option<String>,
    pub in_front: bool,
    /// In a narrow window, the open chat's information has taken its place.
    pub covered: bool,
    /// And that is so in the window as it is now.
    pub under: bool,
    /// Chat information opens at its themes.
    pub to_themes: bool,
    pub demo: bool,
    life: u64,
    folder: PathBuf,
    pub accounts: Accounts,
    /// Facebook's login page is open.
    pub adding: bool,
    /// Another account is about to be opened.
    turning: bool,
    secrets: Option<Secrets>,
    cursor: Option<String>,
    signature: String,
    appearance: i64,
    failures: u32,
    registered: bool,
    /// Another look at the inbox is wanted after the one under way.
    reading: Option<bool>,
    pumping: bool,
    /// Taken back while messages are handed over.
    dropped: Arc<Mutex<HashSet<u64>>>,
    changing: bool,
    swept: i64,
    toasts: u64,
    /// What to say when one of these requests fails, and whose reaction it takes back.
    acts: HashMap<i64, (String, &'static str)>,
    themes_asked: bool,
    /// Older messages of the newest chats are on their way.
    pub syncing: bool,
    synced: bool,
    /// Whether this connection asked how the secure storage stands.
    restore_looked: bool,
    watching: Option<Task<()>>,
    /// Held by whatever is made ready to be sent.
    ready: Rc<()>,
    pub rings: Rings,
    /// The one call that rings or goes on.
    pub call: Option<gpui::Entity<crate::calls::Call>>,
    /// When the last one was over.
    pub last_call: Option<std::time::Instant>,
}

impl EventEmitter<News> for Core {}

/// The one core, for what the system tells the app.
pub struct Shared(pub gpui::Entity<Core>);
impl Global for Shared {}

/// The core for as long as the same account is signed in. What was begun before a sign-out finds nothing
/// after it, as the next account is given the same place.
#[derive(Clone)]
pub struct Weak { core: WeakEntity<Core>, life: u64 }

impl Weak {
    pub fn of(core: &gpui::Entity<Core>, cx: &App) -> Self { Self { core: core.downgrade(), life: core.read(cx).life } }

    pub fn update<R>(&self, cx: &mut AsyncApp, work: impl FnOnce(&mut Core, &mut Context<Core>) -> R) -> Result<R, ()> {
        self.core.update(cx, |core, cx| (core.life == self.life).then(|| work(core, cx))).ok().flatten().ok_or(())
    }
}

/// A number for each login and each time without one.
fn next_life() -> u64 {
    static LIVES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    LIVES.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Core {
    pub fn new(demo: bool, cx: &mut Context<Self>) -> Self {
        let mut core = Self::blank(demo);
        if demo { core.start_demo(cx); } else { core.read_vault(cx); }
        core
    }

    fn blank(demo: bool) -> Self {
        Self {
            stage: Stage::Opening, place: Place::default(), me: String::new(), list: List::Chats, chats: Vec::new(), loaded: false, requests: 0,
            phase: "starting".into(), sealed: "off".into(), expired: false, typing: HashMap::new(), active: HashMap::new(), open: None, items: Vec::new(),
            chosen: HashMap::new(), keep: Keep::default(), faces: Faces::default(), media: Media::default(), themes: Vec::new(), worn: HashMap::new(), theme_asked: HashMap::new(), stories: Stories::default(), pace: Pace::default(), restore: Restore::default(), asking: None, trying: false, toast: None,
            in_front: true, covered: false, under: false, to_themes: false, demo, life: next_life(), folder: PathBuf::new(), secrets: None, cursor: None, signature: String::new(), appearance: -1, failures: 0, registered: false,
            reading: None, pumping: false, dropped: Arc::default(), changing: false, swept: 0, toasts: 0, acts: HashMap::new(), themes_asked: false, syncing: false, synced: false, restore_looked: false, watching: None,
            rings: Rings::default(), call: None, last_call: None, accounts: Accounts::default(), adding: false, turning: false, ready: Rc::default(),
        }
    }

    pub fn online(&self) -> bool { self.phase == "live" }

    /// Nothing when connected and nothing needs saying.
    pub fn notice(&self) -> Option<&'static str> {
        if self.expired { return Some("Session expired. Log out in Preferences, then log in again."); }
        match self.phase.as_str() {
            "live" => None,
            "disconnected" | "failed" | "stopped" => Some("Waiting to connect…"),
            _ => Some("Connecting…"),
        }
    }

    /// Whether someone looks at the open chat: nothing lies over it.
    pub fn watched(&self) -> bool { self.in_front && !self.under && self.asking.is_none() }

    /// Does something while the window goes on. What it finds counts only for the account of now.
    pub fn go<R: 'static>(&self, cx: &mut Context<Self>, work: impl AsyncFnOnce(Weak, &mut AsyncApp) -> R + 'static) -> Task<R> {
        let life = self.life;
        cx.spawn(async move |core, cx| work(Weak { core, life }, cx).await)
    }

    // Asking

    /// A quick question, answered away from the window's thread.
    pub fn ask<T: Send + 'static>(&self, cx: &App, work: impl FnOnce(Place) -> T + Send + 'static) -> Task<T> {
        let place = self.place.clone();
        cx.background_executor().spawn(async move { work(place) })
    }

    /// One that waits for the network.
    pub fn ask_far(&self, thread: &str, what: Value) -> impl Future<Output = Answer> + use<> {
        let (place, thread) = (self.place.clone(), thread.to_owned());
        let answer = engine::aside(move || place.chat(&thread, what));
        async move { answer.await.unwrap_or(Err("internal".into())) }
    }

    /// A short line over the window that goes away by itself.
    pub fn say(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.toasts += 1;
        let (text, mine) = (text.into(), self.toasts);
        let stay = Duration::from_millis(2_000 + 40 * text.len() as u64);
        self.toast = Some(text);
        cx.notify();
        self.go(cx, async move |this, cx| {
            cx.background_executor().timer(stay).await;
            let _ = this.update(cx, |core, cx| if core.toasts == mine { core.toast = None; cx.notify(); });
        }).detach();
    }

    // Account

    fn read_vault(&mut self, cx: &mut Context<Self>) {
        self.accounts = Accounts::read();
        // Nobody signed in yet, so the system need not ask for a keyring.
        if !keep::any() && self.accounts.all.is_empty() { self.stage = Stage::SignedOut; return cx.notify(); }
        let vault = self.accounts.vault();
        let found = cx.read_credentials(&vault);
        self.go(cx, async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |core, cx| {
                match found.map(|found| found.and_then(Secrets::read)) {
                    Ok(Some(secrets)) => return core.enter(secrets, &vault, cx),
                    Ok(None) => core.stage = Stage::SignedOut,
                    Err(_) => { core.stage = Stage::SignedOut; core.say(NO_VAULT, cx); }
                }
                cx.notify();
            });
        }).detach();
    }

    /// Opens Facebook's own page and goes on once the person is signed in there. An account that is open stays so
    /// until then.
    pub fn sign_in(&mut self, cx: &mut Context<Self>) {
        if self.adding || self.turning || !matches!(self.stage, Stage::SignedOut | Stage::Inside) { return; }
        self.adding = true;
        if self.stage == Stage::SignedOut { self.stage = Stage::SigningIn; }
        cx.notify();
        let page = engine::aside(crate::login::show);
        self.go(cx, async move |this, cx| {
            let page = page.await.unwrap_or(Err("page"));
            let done: Result<Option<(Secrets, String)>, &'static str> = async {
                let Some(cookies) = page.map_err(|_| "Couldn’t open Facebook’s login page.")? else { return Ok(None) };
                let account = account_of(&cookies).ok_or(NO_LOGIN)?;
                let vault = this.update(cx, |core, _| core.accounts.vault_of(&account)).map_err(|()| NO_LOGIN)?;
                // One that is here already keeps its key, or its encrypted chats could not be read any more.
                let known = cx.update(|cx| cx.read_credentials(&vault)).await.map_err(|_| NO_VAULT)?.and_then(Secrets::read);
                let key = known.map_or_else(|| rand::random::<[u8; 32]>().iter().map(|byte| format!("{byte:02x}")).collect(), |known| known.key.clone());
                let secrets = Secrets { cookies: cookies.to_string(), key };
                // Kept before it is used: a device added to the account must not lose its key.
                let bytes = Zeroizing::new(serde_json::to_vec(&secrets).unwrap_or_default());
                cx.update(|cx| cx.write_credentials(&vault, "session", &bytes)).await.map_err(|_| NO_VAULT)?;
                Ok(Some((secrets, vault)))
            }.await;
            let sent = !matches!(done, Ok(Some(_))) || all_sent(&this, cx).await;
            let _ = this.update(cx, |core, cx| {
                core.adding = false;
                match done {
                    Ok(Some((secrets, vault))) => {
                        // It is in the list, to be opened when the call is over or everything is sent.
                        if core.call.is_some() || !sent {
                            if let Some(account) = account_of(&secrets.cookies) { core.accounts.added(&account, &vault); }
                            return cx.notify();
                        }
                        core.change_to(secrets, &vault, cx);
                        // Asked for before the first chat is seen, as in Messenger.
                        if core.stage == Stage::Inside && !core.keep.saved.asked { core.asking = Some(Asking::First); }
                    }
                    other => {
                        if core.stage == Stage::SigningIn { core.stage = Stage::SignedOut; }
                        if let Err(why) = other { core.say(why, cx); }
                        cx.notify();
                    }
                }
            });
        }).detach();
    }

    /// Whether another account can be opened now.
    pub fn can_turn(&self) -> bool { self.call.is_none() && !self.adding && !self.turning }

    /// Opens another account of this computer. The one that is open is left as it is, to be opened again.
    pub fn turn_to(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.can_turn() || !matches!(self.stage, Stage::Inside | Stage::SignedOut) || self.stage == Stage::Inside && self.accounts.open == id { return; }
        let Some(vault) = self.accounts.of(id).map(|one| one.vault.clone()) else { return };
        #[cfg(feature = "demo")]
        if self.demo {
            self.accounts.open = id.into();
            self.leave();
            self.start_demo(cx);
            return cx.emit(News::Open);
        }
        self.turning = true;
        cx.notify();
        let found = cx.read_credentials(&vault);
        self.go(cx, async move |this, cx| {
            let found = found.await;
            let sent = all_sent(&this, cx).await;
            let _ = this.update(cx, |core, cx| {
                core.turning = false;
                cx.notify();
                // One that began to ring meanwhile.
                if core.call.is_some() { return; }
                if !sent { return core.say("Wait until your messages are sent, then try again.", cx); }
                match found.map(|found| found.and_then(Secrets::read)) {
                    Ok(Some(secrets)) => core.change_to(secrets, &vault, cx),
                    Ok(None) => core.say(NO_LOGIN, cx),
                    Err(_) => core.say(NO_VAULT, cx),
                }
            });
        }).detach();
    }

    fn change_to(&mut self, secrets: Secrets, vault: &str, cx: &mut Context<Self>) {
        // What belongs to this computer more than to an account goes along to a new one.
        let before = (self.stage == Stage::Inside).then(|| self.keep.saved.clone());
        self.leave();
        self.enter(secrets, vault, cx);
        if let Some(before) = before && self.keep.is_new() {
            self.keep.change(|saved| saved.take_ways(before));
            self.dress(cx);
        }
        cx.emit(News::Open);
        cx.notify();
    }

    /// Leaves the account that is open. Nothing of it is deleted.
    fn leave(&mut self) {
        self.keep.finish();
        let session = std::mem::take(&mut self.place.session);
        if session != 0 { drop(engine::aside(move || engine::ask(&json!({ "op": "stop", "session": session })))); }
        *self = Self { in_front: self.in_front, accounts: std::mem::take(&mut self.accounts), ..Self::blank(self.demo) };
    }

    fn enter(&mut self, secrets: Secrets, vault: &str, cx: &mut Context<Self>) {
        let opened = account_of(&secrets.cookies).and_then(|account| Some((keep::folder(&account).ok()?, account)));
        let Some((folder, account)) = opened else {
            self.stage = Stage::SignedOut;
            self.say(NO_LOGIN, cx);
            return;
        };
        self.accounts.opened(&account, vault);
        self.secrets = Some(secrets);
        self.move_in(folder, account, cx);
        self.connect(cx);
    }

    /// Makes everything larger or smaller, or as it was with nothing said.
    pub fn zoom(&mut self, larger: Option<bool>, cx: &mut Context<Self>) {
        crate::scale::set(larger.map_or(100, |larger| crate::scale::beside(crate::scale::percent(), larger)));
        self.keep.change(|saved| saved.zoom = crate::scale::percent());
        cx.refresh_windows();
        cx.notify();
    }

    fn move_in(&mut self, folder: PathBuf, account: String, cx: &mut Context<Self>) {
        self.place = Place { session: 0, inbox: Arc::new(folder.join("inbox.sqlite")), account: account.into() };
        self.keep = Keep::open(&folder);
        self.dress(cx);
        self.faces.open(&folder);
        self.media.open(&folder);
        let old = folder.clone();
        cx.background_executor().spawn(async move {
            files::tidy(&old.join("media"));
            // Nothing leaves by itself after a restart, so nothing here is needed any more.
            for file in std::fs::read_dir(old.join("outbox")).into_iter().flatten().flatten() { let _ = std::fs::remove_file(file.path()); }
        }).detach();
        self.folder = folder;
        self.stage = Stage::Inside;
        self.load_worn(cx);
        self.reload(cx);
        cx.notify();
    }

    /// Does as the settings say.
    fn dress(&self, cx: &mut Context<Self>) {
        crate::motion::person_asks(self.keep.saved.still, cx);
        crate::scale::set(self.keep.saved.zoom);
        crate::film::set_volume(self.keep.saved.volume);
        crate::devices::set(&self.keep.saved.gear);
    }

    /// Takes this computer off the account's encrypted chats and forgets everything about the account.
    pub fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.end_call(cx);
        self.keep.finish();
        self.life = next_life();
        self.stage = Stage::Opening;
        self.watching = None;
        let (session, folder) = (self.place.session, std::mem::take(&mut self.folder));
        let gone = engine::aside(move || {
            if session != 0 { let _ = engine::ask(&json!({ "op": "sign_out", "session": session })); }
            if folder.is_absolute() { let _ = std::fs::remove_dir_all(folder); }
        });
        let vault = cx.delete_credentials(&self.accounts.vault());
        self.accounts.forget_open();
        cx.notify();
        self.go(cx, async move |this, cx| {
            let _ = gone.await;
            let kept = vault.await.is_err();
            let _ = this.update(cx, |core, cx| {
                *core = Self::new(core.demo, cx);
                if kept { core.say("Couldn’t remove your login from the keyring.", cx); }
                cx.emit(News::Open);
                cx.notify();
            });
        }).detach();
    }

    // Connection

    pub fn connect(&mut self, cx: &mut Context<Self>) {
        let Some(secrets) = self.secrets.clone().filter(|_| self.place.session == 0 && !self.expired && self.stage == Stage::Inside) else { return };
        let inbox = self.place.inbox.clone();
        let answer = engine::ask(&json!({ "op": "start", "cookies": secrets.cookies, "key": secrets.key, "inbox": *inbox, "send": true }));
        let Ok(answer) = answer else { self.phase = "failed".into(); return cx.notify() };
        self.place.session = answer["session"].as_u64().unwrap_or(0);
        (self.registered, self.restore_looked, self.synced, self.appearance, self.phase) = (false, false, false, -1, "starting".into());
        let (place, receipts) = (self.place.clone(), self.keep.saved.receipts);
        self.ask(cx, move |place| { let _ = place.chat("", json!({ "activity": { "share": receipts } })); }).detach();
        let (tell, mut told) = mpsc::unbounded();
        std::thread::spawn(move || {
            let mut seen = 0;
            while let Ok(news) = engine::ask(&json!({ "op": "news", "session": place.session, "seen": seen, "wait_ms": WAIT_MS })) {
                seen = news["seen"].as_u64().unwrap_or(0);
                let now = place.chat("", json!({ "now": {} })).unwrap_or_default();
                let restore = place.chat("", json!({ "restore_state": {} })).unwrap_or_default();
                if tell.unbounded_send((news["status"].clone(), now, restore)).is_err() { break; }
            }
        });
        let mine = self.place.session;
        self.watching = Some(self.go(cx, async move |this, cx| {
            while let Some((mut status, mut now, mut restore)) = told.next().await {
                // Only the newest counts when several came at once.
                while let Ok(newer) = told.try_recv() { (status, now, restore) = newer; }
                if this.update(cx, |core, cx| { core.heard(&status, &now, cx); core.restores(&restore, cx); }).is_err() { return; }
            }
            let _ = this.update(cx, |core, cx| if core.place.session == mine { core.disconnect(cx); core.retry(cx); });
        }));
        cx.notify();
    }

    /// How a call with this person is opened: `calls` them, with the camera on or not, or takes theirs. For a `group`
    /// it goes into the one that is on, or begins one. Reads a file.
    pub fn call_line(&self, peer: String, group: bool, calls: Option<bool>) -> Option<impl FnOnce() -> Option<messenger_call::live::Live> + Send + use<>> {
        let (secrets, place) = (self.secrets.clone()?, self.place.clone());
        Some(move || {
            let (inbox, account, key, cookies) = (&place.inbox, &place.account, &secrets.key, &secrets.cookies);
            if group { messenger_android::app_bridge::enter_call(account, cookies, &peer, calls == Some(true)) } else { messenger_android::app_bridge::open_call(inbox, account, key, cookies, &peer, calls) }
        })
    }

    fn disconnect(&mut self, cx: &mut Context<Self>) {
        let session = std::mem::take(&mut self.place.session);
        if session != 0 { drop(engine::aside(move || engine::ask(&json!({ "op": "stop", "session": session })))); }
        self.phase = "stopped".into();
        self.sealed = "off".into();
        self.typing.clear();
        self.active.clear();
        // The session ended, so nothing will hear of these any more.
        for item in &mut self.items { if item.way == Way::Sending { (item.way, item.part) = (Way::Unsure, None); } }
        self.acts.clear();
        self.chosen.clear();
        cx.emit(News::Outbox);
        cx.notify();
    }

    fn retry(&mut self, cx: &mut Context<Self>) {
        self.failures += 1;
        let wait = Duration::from_secs((2 << self.failures.min(5)).min(60));
        self.go(cx, async move |this, cx| {
            cx.background_executor().timer(wait).await;
            let _ = this.update(cx, |core, cx| core.connect(cx));
        }).detach();
    }

    /// Tries now instead of after the wait.
    pub fn hurry(&mut self, cx: &mut Context<Self>) { self.failures = 0; self.connect(cx); }

    fn heard(&mut self, status: &Value, now: &Value, cx: &mut Context<Self>) {
        let sealed = &status["e2ee"];
        let phase = status.words("phase").unwrap_or_else(|| "failed".into());
        let was_live = self.online();
        if self.phase != phase { self.phase = phase; cx.notify(); }
        let sealed_phase = sealed.words("phase").unwrap_or_else(|| "off".into());
        if self.sealed != sealed_phase { self.sealed = sealed_phase; cx.notify(); }
        if self.online() {
            self.failures = 0;
            // Encrypted chats are on without asking, as in Messenger: this computer joins the account once.
            if self.sealed == "not_registered" && !self.registered {
                self.registered = true;
                self.ask(cx, |place| { let _ = engine::ask(&json!({ "op": "register", "session": place.session })); }).detach();
            }
            if !was_live { self.faces.again(); self.media.again(); self.load_themes(false, cx); }
        }
        self.settle(status.rows("sends").iter().chain(sealed.rows("sends")), cx);
        let counts: Vec<i64> = ["changes", "directory", "messages", "threads", "history"].iter().map(|key| status.number(key))
            .chain(["saved", "edited", "unsent", "reacted", "sent"].iter().map(|key| sealed.number(key))).collect();
        let signature = format!("{counts:?}");
        if self.signature != signature { self.signature = signature; self.reload(cx); }
        let appearance = status.number("appearance");
        if self.appearance != appearance {
            self.appearance = appearance;
            self.faces.again();
            self.media.again();
            cx.emit(News::Look);
            cx.notify();
        }
        self.around(now, cx);
        self.hear_calls(sealed, cx);
        self.read_stories(cx);
        // The list of chats comes first, or there would be nothing to go by.
        if self.online() && !self.synced && self.loaded && !self.chats.is_empty() { self.synced = true; self.sync_recent(cx); }
        self.pump(cx);
        if matches!(self.phase.as_str(), "failed" | "disconnected" | "stopped") {
            let permanent = status.flag("permanent");
            self.watching = None;
            self.disconnect(cx);
            if permanent { self.expired = true; } else { self.retry(cx); }
        }
    }

    fn restores(&mut self, state: &Value, cx: &mut Context<Self>) {
        let Some(stage) = state["stage"].as_i64() else { return };
        let next = Restore { stage, tries: state["tries"].as_i64(), why: state.text("why").to_owned() };
        if self.online() && self.sealed == "online" && stage == 0 && !self.restore_looked {
            self.restore_looked = true;
            self.ask(cx, |place| { let _ = place.chat("", json!({ "restore_look": {} })); }).detach();
        }
        if next == self.restore { return; }
        let before = std::mem::replace(&mut self.restore, next);
        if stage != 1 && std::mem::take(&mut self.trying) && stage == 3 {
            self.say("Chat history restored", cx);
            self.restore_later(cx);
        }
        match stage {
            2 | 7 if before.stage != 7 && !self.keep.saved.asked && self.asking.is_none() => self.asking = Some(Asking::First),
            3..=6 if self.asking == Some(Asking::First) && before.stage != 7 => self.restore_later(cx),
            _ => {}
        }
        if stage == 3 && self.synced { self.sync_recent(cx); }
        cx.notify();
    }

    /// Opens the page for the PIN.
    pub fn ask_restore(&mut self, cx: &mut Context<Self>) {
        self.asking = Some(Asking::Wanted);
        if self.restore.stage == 9 { self.restore_again(cx); }
        cx.notify();
    }

    /// Closes it. It does not come up by itself again.
    pub fn restore_later(&mut self, cx: &mut Context<Self>) {
        self.asking = None;
        self.keep.change(|saved| saved.asked = true);
        cx.notify();
    }

    pub fn restore_with(&mut self, digits: Zeroizing<String>, cx: &mut Context<Self>) {
        self.trying = true;
        #[cfg(feature = "demo")]
        if self.demo { return self.demo_pin(&digits, cx); }
        self.start_restore(json!({ "restore_pin": { "pin": &*digits } }), cx);
    }

    /// Looks again, or sends the same request again where Messenger did not confirm it.
    pub fn restore_again(&mut self, cx: &mut Context<Self>) {
        self.trying = self.restore.stage == 8;
        self.start_restore(if self.trying { json!({ "restore_settle": {} }) } else { json!({ "restore_look": {} }) }, cx);
    }

    fn start_restore(&mut self, what: Value, cx: &mut Context<Self>) {
        let begun = self.ask(cx, move |place| (place.chat("", what).is_ok_and(|answer| answer.flag("started")), place.chat("", json!({ "restore_state": {} })).unwrap_or_default()));
        self.go(cx, async move |this, cx| {
            let (begun, state) = begun.await;
            let _ = this.update(cx, |core, cx| {
                if begun { return core.restores(&state, cx); }
                core.trying = false;
                core.say("Couldn’t restore. Check your connection or try a different PIN.", cx);
            });
        }).detach();
    }

    /// Who types and who is active, and now and then what has run out.
    fn around(&mut self, now: &Value, cx: &mut Context<Self>) {
        let typing: HashMap<_, _> = now.rows("typing").iter()
            .map(|row| (row.text("thread").to_owned(), row.rows("names").iter().filter_map(Value::as_str).map(str::to_owned).collect())).collect();
        let active: HashMap<_, _> = now.rows("active").iter().map(|row| (row.text("id").to_owned(), (row.number("until_ms"), row.number("last_ms")))).collect();
        if typing != self.typing || active != self.active { (self.typing, self.active) = (typing, active); cx.notify(); }
        if now.flag("pin_refused") { self.say("Couldn’t update the pinned message.", cx); }
        if !self.online() || now_ms() - self.swept < 20_000 { return; }
        self.swept = now_ms();
        self.tell_presence(cx);
        let sweep = self.ask(cx, |place| place.chat("", json!({ "sweep": {} })).is_ok_and(|swept| swept.number("removed") > 0));
        self.go(cx, async move |this, cx| {
            if sweep.await { let _ = this.update(cx, |core, cx| core.reload(cx)); }
        }).detach();
    }

    /// Keeps what is being written. The file follows after a moment, and not with each key.
    pub fn draft(&mut self, thread: &str, text: &str, cx: &mut Context<Self>) {
        if !self.keep.draft(thread, text) { return; }
        self.go(cx, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let _ = this.update(cx, |core, _| core.keep.finish());
        }).detach();
    }

    pub fn tell_presence(&self, cx: &App) {
        let on = self.keep.saved.active;
        let threads: Vec<_> = self.open.iter().map(|spot| spot.id.clone()).chain(self.chats.iter().take(PAGE).map(|chat| chat.id.clone())).collect();
        let may_ask = on && self.online() && self.in_front;
        self.ask(cx, move |place| { let _ = place.chat("", json!({ "presence": { "enabled": on, "may_ask": may_ask, "threads": threads } })); }).detach();
    }

    pub fn is_active(&self, id: &str) -> bool { self.active.get(id).is_some_and(|active| active.0 > now_ms()) }

    // Reading

    /// Reads the chats again, once for all that changed meanwhile.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if let Some(again) = &mut self.reading { *again = true; return; }
        self.reading = Some(false);
        let (list, count) = (self.list, self.chats.len().max(PAGE));
        let read = self.ask(cx, move |place| {
            let chats = read_list(&place, list, None, count);
            let requests = read_list(&place, List::Requests, None, PAGE).map_or(0, |found| found.0.iter().filter(|chat| chat.unread).count());
            (chats, requests, place.chat("", json!({ "me": {} })).ok().and_then(|me| me.words("name")))
        });
        self.go(cx, async move |this, cx| {
            let (chats, requests, me) = read.await;
            let _ = this.update(cx, |core, cx| {
                // The list was changed meanwhile: what was read belongs to the other one.
                if let Some((chats, cursor)) = chats.filter(|_| core.list == list) { (core.chats, core.cursor, core.loaded) = (chats, cursor, true); }
                core.requests = requests;
                if let Some(me) = me { core.accounts.named(&me); core.me = me; }
                let again = core.reading.take() == Some(true);
                cx.emit(News::Saved);
                cx.notify();
                core.tell(cx);
                if again { core.reload(cx); }
            });
        }).detach();
    }

    pub fn show_list(&mut self, list: List, cx: &mut Context<Self>) {
        if self.list == list { return; }
        (self.list, self.loaded, self.cursor) = (list, false, None);
        self.chats.clear();
        self.reload(cx);
        cx.notify();
    }

    /// The end of the chat list is in sight.
    pub fn more_chats(&mut self, cx: &mut Context<Self>) {
        let Some(last) = self.chats.last() else { return };
        let (list, last_at) = (self.list, last.at);
        if let Some(cursor) = self.cursor.take() {
            let more = self.ask(cx, move |place| read_list(&place, list, Some(cursor), PAGE));
            self.go(cx, async move |this, cx| {
                let Some((more, cursor)) = more.await else { return };
                let _ = this.update(cx, |core, cx| {
                    if core.list != list { return; }
                    let known: HashSet<String> = core.chats.iter().map(|chat| chat.id.clone()).collect();
                    core.chats.extend(more.into_iter().filter(|chat| !known.contains(&chat.id)));
                    core.cursor = cursor;
                    cx.notify();
                });
            }).detach();
        } else if self.online() && list == List::Chats {
            self.ask(cx, move |place| { let _ = place.chat("", json!({ "older_chats": { "shown_ms": last_at } })); }).detach();
        }
    }

    pub fn show(&mut self, spot: Spot, cx: &mut Context<Self>) {
        if self.open.as_ref() == Some(&spot) { return; }
        self.open = Some(spot);
        self.tell_presence(cx);
        cx.emit(News::Open);
        cx.notify();
    }

    /// Shows a chat known only by its number.
    pub fn show_thread(&mut self, thread: &str, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.iter().find(|chat| chat.id == thread) { return self.show(chat.into(), cx); }
        let id = thread.to_owned();
        let info = self.ask(cx, { let id = id.clone(); move |place| place.chat(&id, json!({ "info": {} })).map(|row| Info::read(&row)) });
        self.go(cx, async move |this, cx| {
            let info = info.await;
            let _ = this.update(cx, |core, cx| match info {
                Ok(info) => {
                    let name = info.peer_name().map(str::to_owned).or(Some(info.name.clone()).filter(|name| !name.is_empty())).unwrap_or_else(|| NOBODY.into());
                    core.show(Spot { id, name, encrypted: info.encrypted, group: info.group }, cx);
                }
                Err(_) => core.say("This chat hasn’t loaded yet.", cx),
            });
        }).detach();
    }

    /// The window is gone. True when the app goes on without it.
    pub fn closed(&mut self, cx: &mut Context<Self>) -> bool {
        self.in_front = false;
        self.tell_presence(cx);
        self.keep.saved.stays && self.stage == Stage::Inside && !self.demo
    }

    /// Opens the chat this far down the list from the open one.
    pub fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let at = self.open.as_ref().and_then(|spot| self.chats.iter().position(|chat| chat.id == spot.id));
        let next = match at { Some(at) => at.checked_add_signed(by), None => Some(0) };
        self.show_at(next.unwrap_or(0), cx);
    }

    pub fn show_at(&mut self, at: usize, cx: &mut Context<Self>) {
        if self.stage == Stage::Inside && self.asking.is_none() && let Some(chat) = self.chats.get(at) { self.show(chat.into(), cx); }
    }

    pub fn leave_chat(&mut self, thread: &str, cx: &mut Context<Self>) {
        if self.open.as_ref().is_some_and(|spot| spot.id == thread) { self.open = None; cx.emit(News::Open); cx.notify(); }
    }

    /// The newest message is on screen.
    pub fn viewed(&mut self, thread: &str, message: &str, cx: &mut Context<Self>) {
        let (thread, message) = (thread.to_owned(), message.to_owned());
        let changed = self.ask(cx, move |place| {
            let read = place.inbox("viewed", json!({ "session": place.session, "thread": thread, "message": message })).is_ok_and(|answer| answer.flag("changed"));
            place.chat(&thread, json!({ "opened": {} })).is_ok_and(|answer| answer.flag("changed")) || read
        });
        self.go(cx, async move |this, cx| {
            if changed.await { let _ = this.update(cx, |core, cx| core.reload(cx)); }
        }).detach();
    }

    // Looks

    /// The list kept on this computer first; the server's when a chat wears one missing from it, or to choose from.
    pub fn load_themes(&mut self, choosing: bool, cx: &mut Context<Self>) {
        if self.demo || choosing && (self.themes_asked || !self.online()) { return; }
        self.themes_asked |= choosing;
        let found = self.ask_far("", json!({ "themes": { "refresh": choosing } }));
        self.go(cx, async move |this, cx| {
            let Ok(found) = found.await else { return };
            let _ = this.update(cx, |core, cx| {
                let themes: Vec<Theme> = found.rows("lines").iter().filter_map(Value::as_str).filter_map(Theme::read).collect();
                if !themes.is_empty() { core.themes = themes; cx.emit(News::Look); cx.notify(); }
            });
        }).detach();
    }

    /// The themes that chats wear and no list offers, such as those that people made for one chat.
    fn load_worn(&mut self, cx: &mut Context<Self>) {
        if self.demo { return; }
        let found = self.ask(cx, |place| place.chat("", json!({ "worn_themes": {} })).unwrap_or_default());
        self.go(cx, async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |core, cx| core.wear(&found, cx));
        }).detach();
    }

    fn wear(&mut self, found: &Value, cx: &mut Context<Self>) {
        let themes: Vec<Theme> = found.rows("lines").iter().filter_map(Value::as_str).filter_map(Theme::read).collect();
        if themes.is_empty() { return; }
        for theme in themes { self.worn.insert(theme.id, theme); }
        cx.emit(News::Look);
        cx.notify();
    }

    /// A theme by its number. It is asked for when it is not known, or when its picture has moved.
    pub fn theme(&mut self, id: i64, dark: bool, cx: &mut Context<Self>) -> Option<Theme> {
        let found = self.worn.get(&id).or_else(|| self.themes.iter().find(|theme| theme.id == id)).cloned();
        let lost = found.as_ref().is_none_or(|theme| self.media.is_lost(&Look::of(theme, dark).picture));
        if !lost || !self.online() || self.demo || self.theme_asked.get(&id).is_some_and(|at| now_ms() - at < THEME_PAUSE_MS) { return found; }
        if self.themes_asked {
            self.theme_asked.insert(id, now_ms());
            let asked = self.ask_far("", json!({ "one_theme": { "theme": id } }));
            self.go(cx, async move |this, cx| {
                if let Ok(asked) = asked.await { let _ = this.update(cx, |core, cx| core.wear(&asked, cx)); }
            }).detach();
        } else {
            // Most are in the list, so that is read first and this one by itself a little later.
            self.theme_asked.insert(id, now_ms() - THEME_PAUSE_MS + 5_000);
            self.load_themes(true, cx);
        }
        found
    }

    pub fn look(&mut self, thread: &str, info: &Info, dark: bool, cx: &mut Context<Self>) -> Look {
        let own = self.keep.saved.looks.get(thread).cloned().unwrap_or_default();
        let plain = |color: Option<u32>| Look::plain(color.filter(|color| *color != 0), dark);
        let mut look = if own.color.is_some() { plain(own.color) } else {
            let id = own.theme.unwrap_or(self.worn_by(info));
            let theme = if id > 0 { self.theme(id, dark, cx) } else { None };
            theme.map_or_else(|| plain(Some(info.color as u32 & 0xffffff)), |theme| Look::of(&theme, dark))
        };
        look.photo = own.photo.map(|name| self.folder.join("looks").join(name));
        look
    }

    /// The theme that everyone in the chat sees, or 0.
    pub fn worn_by(&self, info: &Info) -> i64 {
        #[cfg(feature = "demo")]
        if self.demo && info.theme == 0 && info.peer == "9" { return 9; }
        info.theme
    }

    /// Changes how a chat looks on this computer.
    pub fn restyle(&mut self, thread: &str, edit: impl FnOnce(&mut Own), cx: &mut Context<Self>) {
        let mut own = self.keep.saved.looks.get(thread).cloned().unwrap_or_default();
        let before = own.photo.clone();
        edit(&mut own);
        if let Some(old) = before.filter(|old| own.photo.as_ref() != Some(old)) { let _ = std::fs::remove_file(self.folder.join("looks").join(old)); }
        self.keep.change(|saved| if own == Own::default() { saved.looks.remove(thread); } else { saved.looks.insert(thread.into(), own); });
        cx.emit(News::Look);
        cx.notify();
    }

    /// Puts a photo behind a chat on this computer, as a copy of its own.
    pub fn photo_behind(&mut self, thread: &str, file: PathBuf, cx: &mut Context<Self>) {
        let (thread, folder) = (thread.to_owned(), self.folder.join("looks"));
        let copied = cx.background_executor().spawn(async move { files::smaller(&file, &folder, 2560) });
        self.go(cx, async move |this, cx| {
            let name = copied.await.and_then(|file| Some(file.file_name()?.to_string_lossy().into_owned()));
            let _ = this.update(cx, |core, cx| match name { Some(name) => core.restyle(&thread, |own| own.photo = Some(name), cx), None => core.say("Couldn’t open this photo.", cx) });
        }).detach();
    }

    // Sending

    /// To be kept for as long as something is made ready that will be sent.
    pub fn preparing(&self) -> Rc<()> { self.ready.clone() }

    /// Whether anything is on its way, or will be in a moment.
    fn sends(&self) -> bool { Rc::strong_count(&self.ready) > 1 || self.items.iter().any(|item| matches!(item.way, Way::Waiting | Way::Sending)) }

    pub fn send(&mut self, mut item: Item, cx: &mut Context<Self>) {
        if self.demo { item.way = Way::Sent; }
        self.items.push(item);
        cx.emit(News::Outbox);
        cx.notify();
        self.pump(cx);
    }

    /// With what goes with it as one message, where that failed too.
    pub fn send_again(&mut self, id: u64, cx: &mut Context<Self>) {
        let failed = |item: &Item| matches!(item.way, Way::Failed | Way::Unsure);
        let Some(chosen) = self.items.iter().find(|item| item.id == id && failed(item)) else { return };
        let set = chosen.set().map(str::to_owned);
        let (again, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items).into_iter().partition(|item| failed(item) && (item.id == id || set.is_some() && item.set() == set.as_deref()));
        self.items = rest;
        for mut item in again { item.renew(); self.send(item, cx); }
    }

    pub fn forget(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(item) = self.items.iter().find(|item| item.id == id && item.way == Way::Sending).cloned() {
            if item.held && let Some(set) = item.set() {
                // The core gives the others back, too. They go again without this one, and nothing is uploaded twice.
                let _ = self.place.chat("", json!({ "settle_set": { "set": set, "send": false } }));
                for other in self.items.iter_mut().filter(|other| other.held && other.set() == Some(set)) { other.renew(); }
            } else if let Some(request) = item.request {
                self.ask(cx, move |place| { let _ = place.chat("", json!({ "cancel_upload": { "request": request } })); }).detach();
            }
        }
        if self.pumping && let Ok(mut dropped) = self.dropped.lock() { dropped.insert(id); }
        self.drop_items(|item| item.id == id);
        self.settle_sets(cx);
        self.pump(cx);
        cx.emit(News::Outbox);
        cx.notify();
    }

    /// Photos of one message leave once all are uploaded, or none of them does.
    fn settle_sets(&mut self, cx: &mut Context<Self>) {
        let parts = self.items.iter().filter_map(|item| Some((item.set()?, match item.way {
            Way::Sending if item.held => Part::Held,
            Way::Waiting | Way::Sending => Part::Moving,
            Way::Failed | Way::Unsure => Part::Failed,
            Way::Sent => return None,
        })));
        let ended: Vec<Value> = settled(parts).into_iter().map(|(set, send)| json!({ "settle_set": { "set": set, "send": send } })).collect();
        if !ended.is_empty() { self.ask(cx, move |place| for set in ended { let _ = place.chat("", set); }).detach(); }
    }

    fn drop_items(&mut self, gone: impl Fn(&Item) -> bool) {
        let outbox = self.outbox();
        let (out, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.items).into_iter().partition(gone);
        self.items = rest;
        for item in out {
            if let Some((picture, ..)) = item.card.and_then(|card| card.picture) { let _ = std::fs::remove_file(picture); }
            let What::File(file) = &item.what else { continue };
            for path in [file.text("path"), file.text("thumbnail")] {
                // Only the app's own copies, never the person's file.
                if Path::new(path).parent() == Some(&*outbox) { let _ = std::fs::remove_file(path); }
            }
        }
    }

    pub fn outbox(&self) -> PathBuf { self.folder.join("outbox") }

    /// Hands over what waits, oldest first in each chat. A refusal means nothing was sent, so it is tried again.
    fn pump(&mut self, cx: &mut Context<Self>) {
        let ready = self.place.session != 0 && self.phase != "starting";
        let waiting: Vec<Item> = self.items.iter().filter(|item| item.way == Way::Waiting).cloned().collect();
        if waiting.is_empty() || self.pumping || self.demo { return; }
        if !ready { return self.give_up(cx); }
        self.pumping = true;
        let (place, folder, outbox) = (self.place.clone(), self.media.folder.clone(), self.outbox());
        let (session, dropped) = (place.session, self.dropped.clone());
        let handed = engine::aside(move || {
            let mut held = HashSet::new();
            let mut answers = Vec::new();
            for item in waiting {
                if held.contains(&item.thread) || dropped.lock().is_ok_and(|dropped| dropped.contains(&item.id)) { continue; }
                let answer = item.hand(&place, &folder, &outbox);
                if answer.is_err() { held.insert(item.thread); }
                answers.push((item.id, answer));
            }
            answers
        });
        self.go(cx, async move |this, cx| {
            let handed = handed.await.unwrap_or_default();
            let _ = this.update(cx, |core, cx| {
                core.pumping = false;
                if let Ok(mut dropped) = core.dropped.lock() { dropped.clear(); }
                let same = core.place.session == session;
                for (id, answer) in handed {
                    let Some(item) = core.items.iter_mut().find(|item| item.id == id) else {
                        // Taken back just as it was handed over. A file that is still uploaded stops.
                        if same && let Ok(answer) = answer { core.ask(cx, move |place| { let _ = place.chat("", json!({ "cancel_upload": { "request": answer.number("request") } })); }).detach(); }
                        continue;
                    };
                    match answer {
                        // Of a session that ended, no news will come.
                        Ok(_) if !same => item.way = Way::Unsure,
                        Ok(answer) => (item.request, item.way) = (Some(answer.number("request")), Way::Sending),
                        Err(why) if ["refused", "no_session", "read_only", "read"].contains(&why.as_str()) => {}
                        Err(_) => item.way = Way::Failed,
                    }
                }
                core.give_up(cx);
                core.settle_sets(cx);
                cx.emit(News::Outbox);
                cx.notify();
            });
        }).detach();
    }

    fn give_up(&mut self, cx: &mut Context<Self>) {
        // A long upload before it is no reason to give up.
        if self.items.iter().any(|item| item.way == Way::Sending) { return; }
        for item in &mut self.items {
            if item.way == Way::Waiting && now_ms() - item.at > PATIENCE_MS { item.way = Way::Failed; cx.emit(News::Outbox); cx.notify(); }
        }
    }

    fn settle<'a>(&mut self, sends: impl Iterator<Item = &'a Value>, cx: &mut Context<Self>) {
        self.drop_items(|item| item.way == Way::Sent && now_ms() - item.settled > 8_000);
        if self.items.is_empty() && self.acts.is_empty() { return; }
        let mut news = Vec::new();
        let mut changed = false;
        for row in sends {
            let request = row.number("request");
            let mut item = self.items.iter_mut().find(|item| item.request == Some(request) && item.way == Way::Sending);
            if let Some(item) = &mut item {
                let held = row.text("state") == "held";
                if item.held != held { (item.held, item.part) = (held, None); changed = true; }
            }
            let way = match row.text("state") {
                "confirmed" => { self.acts.remove(&request); Way::Sent }
                "unconfirmed" => {
                    if self.acts.remove(&request).is_some() { news.push("Couldn’t confirm this. Check before trying again."); }
                    Way::Unsure
                }
                "failed" | "rejected" | "not_sent" => {
                    if let Some((message, failed)) = self.acts.remove(&request) { self.chosen.remove(&message); news.push(failed); }
                    Way::Failed
                }
                _ => continue,
            };
            if let Some(item) = &mut item { (item.way, item.part, item.settled) = (way, None, now_ms()); changed = true; }
        }
        for words in news { self.say(words, cx); }
        self.settle_sets(cx);
        if changed { cx.emit(News::Outbox); cx.notify(); }
        let asked: Vec<i64> = self.items.iter().filter(|item| item.saved.is_none() && matches!(item.way, Way::Sending | Way::Sent)).filter_map(|item| item.request).collect();
        let uploads: Vec<i64> = self.items.iter().filter(|item| item.way == Way::Sending && matches!(item.what, What::File(_))).filter_map(|item| item.request).collect();
        if asked.is_empty() { return; }
        let found = self.ask(cx, move |place| {
            let saved = place.chat("", json!({ "saved_as": { "requests": asked } })).unwrap_or_default()["saved"].clone();
            let parts: Vec<_> = uploads.into_iter().filter_map(|request| {
                let progress = place.chat("", json!({ "upload_progress": { "request": request } })).ok()?;
                Some((request, progress["done"].as_f64()? as f32 / progress["total"].as_f64().filter(|total| *total > 0.)? as f32))
            }).collect();
            (saved, parts)
        });
        self.go(cx, async move |this, cx| {
            let (saved, parts) = found.await;
            let _ = this.update(cx, |core, cx| {
                for item in &mut core.items {
                    let Some(request) = item.request else { continue };
                    if let Some(id) = saved.words(&request.to_string()) { item.saved = Some(id); }
                    if let Some(part) = parts.iter().find(|part| part.0 == request && item.way == Way::Sending) { item.part = Some(part.1); }
                }
                cx.emit(News::Outbox);
                cx.notify();
            });
        }).detach();
    }

    /// The rows of a chat were read again: what they show need not be pretended any more.
    pub fn read_rows(&mut self, rows: &[Message]) {
        let saved: HashSet<&str> = rows.iter().map(|row| row.id.as_str()).collect();
        self.drop_items(|item| item.way == Way::Sent && item.saved.as_deref().is_some_and(|id| saved.contains(id)));
        for row in rows {
            if self.chosen.get(&row.id).is_some_and(|chosen| same_emoji(chosen, row.mine.as_deref().unwrap_or_default())) { self.chosen.remove(&row.id); }
        }
    }

    /// Asks for a change of one message, and says `failed` when it did not happen.
    pub fn act(&mut self, message: &Message, what: Value, failed: &'static str, cx: &mut Context<Self>) {
        let (id, thread) = (message.id.clone(), message.thread.clone());
        let session = self.place.session;
        let asked = self.ask(cx, move |place| place.chat(&thread, what));
        self.go(cx, async move |this, cx| {
            let asked = asked.await;
            let _ = this.update(cx, |core, cx| match asked {
                Ok(answer) if core.place.session == session => { core.acts.insert(answer.number("request"), (id, failed)); }
                _ => { core.chosen.remove(&id); core.say(failed, cx); cx.emit(News::Outbox); }
            });
        }).detach();
    }

    /// Chooses a reaction, or takes the same one back.
    pub fn react(&mut self, message: &Message, emoji: &str, cx: &mut Context<Self>) {
        let mine = self.chosen.get(&message.id).map(String::as_str).or(message.mine.as_deref()).unwrap_or_default();
        let next = if same_emoji(mine, emoji) { "" } else { emoji }.to_owned();
        self.chosen.insert(message.id.clone(), next.clone());
        cx.emit(News::Media(message.id.clone()));
        cx.notify();
        if !self.demo { self.act(message, json!({ "react": { "message": message.id, "emoji": next } }), "Couldn’t react", cx); }
    }

    // Changing

    /// Asks for a change on the account and waits until Messenger settles it. Never repeated by itself.
    pub fn change(&mut self, thread: &str, what: Value, done: &'static str, cx: &mut Context<Self>) -> Task<Outcome> {
        self.change_as(thread, what, "manage_state", done, cx).0
    }

    /// The same for a vote or a new poll.
    pub fn poll(&mut self, thread: &str, what: Value, done: &'static str, cx: &mut Context<Self>) -> Task<Outcome> {
        self.change_as(thread, what, "poll_state", done, cx).0
    }

    /// The new group's chat, once Messenger made it.
    pub fn new_group(&mut self, people: Vec<i64>, cx: &mut Context<Self>) {
        let (changed, request) = self.change_as("", json!({ "new_group": { "people": people } }), "manage_state", "Group created", cx);
        self.go(cx, async move |this, cx| {
            if changed.await != Outcome::Done { return; }
            let Ok(request) = request.await else { return };
            let Ok(made) = this.update(cx, |core, _| core.ask_far("", json!({ "created_group": { "request": request } }))) else { return };
            let Some(thread) = made.await.ok().and_then(|made| made.words("thread")) else { return };
            cx.background_executor().timer(Duration::from_millis(600)).await;
            let _ = this.update(cx, |core, cx| core.show_thread(&thread, cx));
        }).detach();
    }

    fn change_as(&mut self, thread: &str, what: Value, state: &'static str, done: &'static str, cx: &mut Context<Self>) -> (Task<Outcome>, futures::channel::oneshot::Receiver<i64>) {
        let (tell, request) = futures::channel::oneshot::channel();
        (self.begin(thread, what, state, done, tell, cx), request)
    }

    fn begin(&mut self, thread: &str, what: Value, state_of: &'static str, done: &'static str, tell: futures::channel::oneshot::Sender<i64>, cx: &mut Context<Self>) -> Task<Outcome> {
        if self.changing { self.say("Still working on your last change.", cx); return Task::ready(Outcome::Not); }
        if !self.online() { self.say("You’re offline.", cx); return Task::ready(Outcome::Not); }
        self.changing = true;
        let (place, thread) = (self.place.clone(), thread.to_owned());
        let state = engine::aside(move || {
            let Ok(asked) = place.chat(&thread, what) else { return "refused".to_owned() };
            let _ = tell.send(asked.number("request"));
            for _ in 0..80 {
                std::thread::sleep(Duration::from_millis(400));
                match place.chat(&thread, json!({ (state_of): { "request": asked.number("request") } })) {
                    Ok(answer) if ["queued", "sent"].contains(&answer.text("state")) => {}
                    Ok(answer) => return answer.text("state").to_owned(),
                    Err(_) => break,
                }
            }
            "unknown".into()
        });
        self.go(cx, async move |this, cx| {
            let state = state.await.unwrap_or_default();
            this.update(cx, |core, cx| {
                core.changing = false;
                core.reload(cx);
                let (words, outcome) = match state.as_str() {
                    "done" | "partial" => (done, Outcome::Done),
                    "refused" => ("You can’t do that right now.", Outcome::Not),
                    "failed" => ("Something went wrong. Please try again.", Outcome::Not),
                    "gone" => ("This chat was deleted.", Outcome::Done),
                    _ => ("Couldn’t confirm the change. Check before trying again.", Outcome::Not),
                };
                if !words.is_empty() { core.say(words, cx); }
                outcome
            }).unwrap_or(Outcome::Not)
        })
    }

    /// Something only this account sees of a chat, saved here first.
    pub fn note(&mut self, thread: &str, what: Value, failed: &'static str, cx: &mut Context<Self>) {
        let thread = thread.to_owned();
        let noted = self.ask(cx, move |place| place.chat(&thread, what).is_ok());
        self.go(cx, async move |this, cx| {
            let noted = noted.await;
            let _ = this.update(cx, |core, cx| { if !noted { core.say(failed, cx); } core.reload(cx); });
        }).detach();
    }

    pub fn mark_unread(&mut self, thread: &str, cx: &mut Context<Self>) {
        self.note(thread, json!({ "unread": { "unread": true } }), "Couldn’t mark this chat as unread.", cx);
        let thread = thread.to_owned();
        if self.online() { self.ask(cx, move |place| { let _ = place.chat(&thread, json!({ "mark_unread": {} })); }).detach(); }
    }

    pub fn mark_read(&mut self, thread: &str, cx: &mut Context<Self>) {
        let thread = thread.to_owned();
        let newest = self.ask(cx, { let thread = thread.clone(); move |place|
            place.inbox("messages", json!({ "thread": thread, "limit": 1 })).ok().and_then(|page| page.rows("rows").first().map(|row| row.text("id").to_owned())) });
        self.go(cx, async move |this, cx| {
            if let Some(newest) = newest.await { let _ = this.update(cx, |core, cx| core.viewed(&thread, &newest, cx)); }
        }).detach();
    }

    pub fn is_muted(&self, chat: &str) -> bool {
        self.keep.muted(chat, now_ms()) || self.chats.iter().any(|one| one.id == chat && one.muted)
    }

    /// On the account where it can, else on this computer. `minutes` is nothing until turned off, 0 for not at all.
    pub fn mute(&mut self, thread: &str, minutes: Option<i64>, cx: &mut Context<Self>) {
        let thread = thread.to_owned();
        let until = match minutes { None => -1, Some(0) => 0, Some(minutes) => now_ms() + minutes * 60_000 };
        let info = self.ask(cx, { let thread = thread.clone(); move |place| place.chat(&thread, json!({ "info": {} })).map(|row| Info::read(&row)) });
        self.go(cx, async move |this, cx| {
            let far = info.await.is_ok_and(|info| info.can(Offer::Mute));
            let _ = this.update(cx, |core, cx| {
                if until == 0 { core.keep.change(|saved| { saved.muted.remove(&thread); }); }
                let done = if until == 0 { "Unmuted" } else { "Muted" };
                if far && core.online() {
                    core.change(&thread, json!({ "mute": { "until_ms": until } }), done, cx).detach();
                } else {
                    if until != 0 { core.keep.change(|saved| { saved.muted.insert(thread, until); }); }
                    core.say(if until == 0 { "Unmuted" } else { "Muted on this computer" }, cx);
                    cx.notify();
                }
            });
        }).detach();
    }

    /// Deletes a chat after the person agreed.
    pub fn delete_chat(&mut self, thread: &str, encrypted: bool, cx: &mut Context<Self>) {
        let thread = thread.to_owned();
        if encrypted {
            self.note(&thread, json!({ "delete_sealed": {} }), "Couldn’t delete this chat.", cx);
            self.leave_chat(&thread, cx);
            return;
        }
        let changed = self.change(&thread, json!({ "delete_chat": {} }), "Chat deleted", cx);
        self.go(cx, async move |this, cx| {
            if changed.await == Outcome::Done { let _ = this.update(cx, |core, cx| core.leave_chat(&thread, cx)); }
        }).detach();
    }

    // Notices

    /// What names the notice of a chat. It can stay on the screen until another account is open.
    pub fn tag(&self, thread: &str) -> String { format!("{} {thread}", self.place.account) }

    /// The person pressed the notice of a chat, or a button on it.
    pub fn chat_notice(&mut self, tag: &str, action: Option<&str>, cx: &mut Context<Self>) {
        let (account, thread) = tag.split_once(' ').unwrap_or_default();
        let here = account == &*self.place.account;
        match action {
            Some("read") => if here { self.mark_read(thread, cx) },
            _ if here => self.show_thread(thread, cx),
            _ => self.turn_to(account, cx),
        }
    }

    /// Tells of what came since the last look.
    fn tell(&mut self, cx: &mut Context<Self>) {
        if self.demo { return; }
        let Some((after, after_id)) = self.keep.saved.told.clone() else {
            // Nothing was told of yet, so everything saved up to now is old.
            if self.online() { self.keep.change(|saved| saved.told = Some((now_ms(), String::new()))); }
            return;
        };
        let found = self.ask(cx, move |place| place.chat("", json!({ "incoming": { "after_ms": after, "after_id": after_id, "limit": 50 } })));
        self.go(cx, async move |this, cx| {
            let Ok(found) = found.await else { return };
            let _ = this.update(cx, |core, cx| core.tell_of(found.rows("rows"), cx));
        }).detach();
    }

    fn tell_of(&mut self, rows: &[Value], cx: &mut Context<Self>) {
        let place = |row: &Value| (row.number("at"), row.text("id").to_owned());
        let Some(last) = rows.iter().map(place).max() else { return };
        // Another look can have told of these while this one was reading.
        let told = self.keep.saved.told.clone().unwrap_or_default();
        if last <= told { return; }
        self.keep.change(|saved| saved.told = Some(last));
        if !self.keep.saved.notices { return; }
        for row in rows.iter().filter(|row| place(row) > told && row.text("sender") != &*self.place.account) {
            let thread = row.text("thread");
            if self.watched() && self.open.as_ref().is_some_and(|spot| spot.id == thread) { continue; }
            // A muted chat is quiet unless someone is named in it. One in no list is a request.
            let known = self.list != List::Chats || self.chats.iter().any(|chat| chat.id == thread);
            if (!known || self.is_muted(thread)) && !row.flag("for_viewer") { continue; }
            let sender = row.words("sender_name").unwrap_or_else(|| "New message".into());
            let title = row.words("title").filter(|title| *title != sender);
            let words = messenger_app::words::notice(Kind::named(row.text("kind")), row.text("body"));
            let (title, body) = if !self.keep.saved.previews { ("Pigeon".into(), "New message".into()) } else {
                match title { Some(title) => (title, format!("{sender}: {words}")), None => (sender, words) }
            };
            cx.show_system_notification(SystemNotification {
                tag: self.tag(thread).into(), title: title.into(), body: body.into(),
                actions: vec![SystemNotificationAction { id: "read".into(), label: "Mark as read".into() }],
            });
        }
    }

    // The made-up inbox

    #[cfg(not(feature = "demo"))]
    fn start_demo(&mut self, _: &mut Context<Self>) { self.stage = Stage::SignedOut; }

    /// Takes 123456.
    #[cfg(feature = "demo")]
    fn demo_pin(&mut self, digits: &str, cx: &mut Context<Self>) {
        let (stage, tries) = if digits == "123456" { (3, None) } else { (7, self.restore.tries.map(|tries| tries - 1)) };
        self.restore.stage = 1;
        cx.notify();
        self.go(cx, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(900)).await;
            let _ = this.update(cx, |core, cx| core.restores(&json!({ "stage": stage, "tries": tries }), cx));
        }).detach();
    }

    #[cfg(feature = "demo")]
    fn start_demo(&mut self, cx: &mut Context<Self>) {
        if std::env::args().any(|word| word == "welcome") { self.stage = Stage::SignedOut; return; }
        const ALL: [(&str, &str); 3] = [("100000000000001", "Robin Hale"), ("100000000000002", "Harbor Bakery"), ("100000000000003", "R. Hale")];
        if self.accounts.current().is_none() { self.accounts = Accounts::demo(&ALL, ALL[0].0); }
        #[allow(non_snake_case)]
        let ME: &str = &self.accounts.open.clone();
        let folder = std::env::temp_dir().join(format!("pigeon-demo-{}-{}", std::process::id(), &ME[14..]));
        for part in ["faces", "media", "outbox", "looks", "stories"] { let _ = std::fs::create_dir_all(folder.join(part)); }
        let _ = engine::ask(&json!({ "op": "demo", "inbox": folder.join("inbox.sqlite"), "account": ME }));
        self.media.demo = true;
        self.themes = crate::demo::themes();
        self.worn = [(10, crate::demo::custom())].into();
        self.stories.people = crate::demo::people(ME);
        self.stories.loaded = true;
        self.move_in(folder, ME.into(), cx);
        self.phase = "live".into();
        self.sealed = "online".into();
        self.restore = Restore { stage: 2, tries: Some(5), why: String::new() };
        if std::env::args().any(|word| word == "pin") { self.asking = Some(Asking::First); }
        self.typing = [("105".to_owned(), vec!["Sofia".to_owned()])].into();
        if std::env::args().any(|word| word == "ring") { self.go(cx, async move |this, cx| { let _ = this.update(cx, |core, cx| core.demo_ring(cx)); }).detach(); }
        self.active = [("101".to_owned(), (i64::MAX, 0)), ("7".to_owned(), (i64::MAX, 0)), ("103".to_owned(), (0, now_ms() - 900_000))].into();
    }
}

const NO_LOGIN: &str = "Couldn’t load your login.";
const NO_VAULT: &str = "Pigeon needs a keyring to save your login. Unlock KWallet or GNOME Keyring, then try again.";

/// Chats of one list, or those a search finds, from a place on.
pub fn read_list(place: &Place, list: List, cursor: Option<String>, count: usize) -> Option<(Vec<Chat>, Option<String>)> {
    let (mut rows, mut next, mut seen) = (Vec::new(), cursor, HashSet::new());
    loop {
        let page = place.inbox("threads", json!({ "list": list.name(), "limit": PAGE, "cursor": next })).ok()?;
        rows.extend(page.rows("rows").iter().map(|row| Chat::read(row, &place.account)).filter(|chat| seen.insert(chat.id.clone())));
        next = page.words("cursor");
        if next.is_none() || rows.len() >= count { return Some((rows, next)); }
    }
}
