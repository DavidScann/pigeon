//! One open chat: what it holds, its header and its message box. The messages themselves are drawn in
//! `row`.

use crate::{
    core::{Core, Item, News, Outcome, Spot, Way, What},
    data::{Info, Kind, Member, Message, Quote},
    engine::Read,
    files, icons::icon, input::{Down, TextBox, Typed, Up}, look::{Look, along, better, between, faded, ground_ink, solid},
    motion::{CALM, QUICK, eased},
    over::{self, Question, item},
    parts::{chat_face, dots, paint, person_face, round, wide},
    pick::{EmojiPicker, Tray},
    viewer::Viewer, when,
};
use crate::reach::{Follow, Reach};
use crate::row::JUMBO;
use crate::scale::px;
use gpui::{
    Anchor, AnimationExt, AnyElement, App, ClipboardEntry, Context, Entity, ExternalPaths, FocusHandle, Focusable, FontWeight, ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent,
    ObjectFit, Point, Pixels, Subscription, Task, Window, div, img, linear_color_stop, linear_gradient, list, prelude::*, };
use messenger_app::{data::named, emoji::{GROWS_MS, held, shake, swelled}, lines::lines, names::{called, meant}, photos::join, rights::Offer};
pub use messenger_app::lines::Line;
use serde_json::{Value, json};
use std::{collections::{BTreeSet, HashMap}, path::PathBuf, rc::Rc, time::{Duration, Instant}};

#[derive(Clone, Debug, PartialEq)]
pub enum Entry { Top, Line(Rc<Line>), Item(Rc<Item>), Typing }

impl Entry {
    fn key(&self) -> Option<String> {
        match self {
            Self::Top => None,
            Self::Line(line) => Some(format!("came-{}", line.message.id)),
            Self::Item(item) => Some(format!("came-item-{}", item.id)),
            Self::Typing => Some("came-typing".into()),
        }
    }
}

/// Where each entry that stays is in the old list and in the new one, in order. Their contents may have changed.
fn kept(old: &[Entry], new: &[Entry]) -> Vec<(usize, usize)> {
    let least = old.len().min(new.len());
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old.iter().rev().zip(new.iter().rev()).take(least - head).take_while(|(a, b)| a == b).count();
    let places: HashMap<_, _> = new[head..new.len() - tail].iter().enumerate().map(|(at, entry)| (entry.key(), head + at)).collect();
    let mut found: Vec<_> = (0..head).map(|at| (at, at)).collect();
    for (at, entry) in old[..old.len() - tail].iter().enumerate().skip(head) {
        if let Some(place) = places.get(&entry.key()) && found.last().is_none_or(|last| last.1 < *place) { found.push((at, *place)); }
    }
    found.extend((0..tail).rev().map(|at| (old.len() - 1 - at, new.len() - 1 - at)));
    found
}

/// The first entry that stays, from the one at the top of the view on, when that one goes away or older rows come in below
/// the head of the chat. Else the list holds its place by itself.
fn rests(top: usize, stay: &[(usize, usize)]) -> Option<usize> {
    let next = stay.iter().find(|(old, _)| *old >= top.max(1))?;
    (if top == 0 { next.1 > 1 } else { next.0 != top }).then_some(next.1)
}

/// A little longer than a row takes to move in, so that it is never cut short.
const MOVES: Duration = Duration::from_millis(300);

/// Someone who can be named: what the chat calls them, their own name below it, and the one of the two to write.
#[derive(Clone)]
struct Named { id: String, name: String, under: String, written: String }

/// A place further back in a chat, read both ways from the message it was opened at. Between it and the
/// newest messages some may be missing.
#[derive(Clone)]
struct Back {
    id: String,
    at: i64,
    older: usize,
    newer: usize,
    /// Whether newer ones than those shown are saved without a hole.
    later: bool,
}

/// From when the newest messages are shown. Those before a hole stay out until it is filled, but nothing that is on
/// screen goes away when a message comes that leaves one.
fn cut(hole: i64, shown: Option<i64>) -> i64 { shown.map_or(hole, |shown| shown.min(hole)) }

/// What was read of a chat's messages, newest first.
struct Stretch {
    rows: Vec<Message>,
    /// Where the older saved ones go on.
    more: Option<String>,
    later: bool,
    /// The times where messages are missing, before and after what is saved around here, or zero.
    holes: (i64, i64),
}

/// The quick emoji while the mouse button is held on it.
struct Held { since: Instant, state: Hold }

enum Hold {
    Pressed,
    Grows,
    /// How large it was when it was let go, and the size it is sent in, if it is.
    Ends { from: f32, size: Option<u8>, burst: bool },
}

/// How long the button is down before it is more than a click.
const RESTS: Duration = Duration::from_millis(400);
/// What is under an emoji of one's own at the end of the chat: how it stands, and the space at the foot.
const STATE: f32 = 33.;

pub struct Room {
    /// The part of the voters for each option of a poll: what it was, what it is, and since when.
    shares: HashMap<i64, (f32, f32, Instant)>,
    /// What is marked in a poll and does not count yet.
    marks: HashMap<i64, BTreeSet<i64>>,
    /// The poll whose vote is on its way.
    pub voting: Option<i64>,
    pub core: Entity<Core>,
    pub spot: Spot,
    pub info: Option<Info>,
    pub rows: Vec<Message>,
    pub entries: Vec<Entry>,
    pub list: ListState,
    /// What just came at the end of the chat, by its key, and until when it moves in.
    came: HashMap<String, Instant>,
    /// How wide the window made this chat.
    pub pane: f32,
    /// How large its rows were when they were measured.
    scale: u32,
    pub look: Look,
    /// The look this chat has, once it was read, and the one it had before while it goes over.
    wears: Option<Look>,
    wore: Option<(Look, Instant)>,
    /// Id, who and what of the pinned messages, newest first.
    pub pins: Vec<(String, String, String)>,
    pins_open: bool,
    pub loaded: bool,
    arranged: bool,
    /// Where the older saved ones go on.
    more: Option<String>,
    pub complete: bool,
    pub fetching: bool,
    /// The rows are those of the newest messages, and not of a place further back.
    settled: bool,
    count: usize,
    /// Where older messages were asked for last, and when that ended.
    asked_at: (String, i64),
    /// When messages could not be had last.
    refused: i64,
    /// Which of the names offered Enter takes.
    naming: usize,
    /// The last request for older messages brought none, though there are some.
    failed: bool,
    reading: Option<bool>,
    back: Option<Back>,
    holes: (i64, i64),
    /// Newer rows are on their way below the last one, which stays where it is.
    below: bool,
    seek: Option<String>,
    /// The one sought is saved, and near enough to read back to it.
    near: bool,
    pub marked: Option<String>,
    marking: Option<Task<()>>,
    away: bool,
    pub field: Entity<TextBox>,
    replying: Option<Message>,
    editing: Option<Message>,
    /// The text that waits while another message is edited.
    before: String,
    picked: Vec<PathBuf>,
    mentions: Vec<(String, String)>,
    pub linking: crate::preview::Linking,
    composed: bool,
    /// The quick emoji under the pressed mouse button.
    held: Option<Held>,
    /// Its message comes next, and is in its place already.
    lands: bool,
    pub selection: crate::select::Selection,
    _subs: Vec<Subscription>,
}

impl Focusable for Room {
    fn focus_handle(&self, cx: &App) -> FocusHandle { self.field.focus_handle(cx) }
}

/// How long older messages are left alone after they could not be had.
const REST_MS: i64 = 15_000;

/// Whether older messages may be asked for from this place. The same place is asked about again after a while:
/// an answer can be lost, and the chat must not end there for good.
fn may_ask(last: &(String, i64), place: &str, refused: i64, now: i64) -> bool { now - refused >= REST_MS && (last.0 != place || now - last.1 >= REST_MS) }

impl Room {
    pub fn new(core: &Entity<Core>, spot: Spot, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextBox::new("Message", 7, cx));
        let draft = core.read(cx).keep.saved.drafts.get(&spot.id).cloned().unwrap_or_default();
        field.update(cx, |field, cx| field.set(&draft, window, cx));
        let list = ListState::new(1, ListAlignment::Bottom, px(600.));
        list.set_scroll_handler({ let this = cx.weak_entity(); move |event, _, cx| {
            let (start, end, away) = (event.visible_range.start, event.visible_range.end + 4 > event.count, event.visible_range.end + 1 < event.count);
            let this = this.clone();
            cx.defer(move |cx| { let _ = this.update(cx, |room: &mut Self, cx| {
                if room.away != (away && scrolled(&room.list)) { room.away = !room.away; cx.notify(); }
                if start < 4 { room.reached_top(cx); }
                if end { room.reached_end(cx); }
            }); });
        } });
        let subs = vec![
            cx.subscribe_in(&field, window, Self::typed),
            cx.subscribe(core, |room, _, news, cx| match news {
                News::Saved => room.read(cx),
                News::Outbox => room.arrange(cx),
                News::Media(id) => room.measure(id),
                News::Look | News::Open => {}
            }),
            cx.observe(core, |room, _, cx| { room.arrange(cx); cx.notify(); }),
        ];
        let mut room = Self {
            core: core.clone(), spot, info: None, shares: HashMap::new(), marks: HashMap::new(), voting: None, rows: Vec::new(), entries: vec![Entry::Top], list, came: HashMap::new(), pane: 700., scale: crate::scale::percent(), look: Look::plain(None, paint(cx).dark), wears: None, wore: None, pins: Vec::new(), pins_open: false,
            loaded: false, arranged: false, more: None, complete: false, fetching: false, settled: false, count: 60, asked_at: (String::new(), 0), refused: 0, naming: 0, failed: false, reading: None, back: None, holes: (0, 0), below: false, seek: None, near: false, marked: None, marking: None, away: false,
            field, replying: None, editing: None, before: String::new(), picked: Vec::new(), mentions: Vec::new(), linking: Default::default(), composed: false, held: None, lands: false, selection: Default::default(), _subs: subs,
        };
        room.read(cx);
        room
    }

    pub fn sealed(&self) -> bool { self.info.as_ref().is_some_and(|info| info.send_kind == 2) }

    pub fn is_editing(&self) -> bool { self.editing.is_some() }

    pub fn can_send(&self) -> bool { self.info.as_ref().is_some_and(|info| info.closed().is_none() && !info.request()) }

    pub fn member(&self, id: &str) -> Option<&Member> { self.info.as_ref()?.members.iter().find(|member| member.id == id) }

    pub fn emoji(&self) -> String { self.info.as_ref().and_then(|info| info.emoji.clone()).unwrap_or_else(|| "👍".into()) }

    // What it holds

    pub fn read(&mut self, cx: &mut Context<Self>) { self.read_from(None, cx); }

    /// Up to `count` messages: all of them anew, or only those behind this place, after the ones that are here.
    fn read_from(&mut self, from: Option<String>, cx: &mut Context<Self>) {
        if let Some(again) = &mut self.reading { *again = true; return; }
        self.reading = Some(false);
        let (thread, count, here, back) = (self.spot.id.clone(), self.count, self.rows.len(), self.back.clone());
        // Until where the chat is on screen, when it is at its newest messages.
        let shown = self.rows.last().filter(|_| back.is_none() && self.settled).map(|row| row.at);
        // While one looks further up, what is there stays, however much comes below it.
        let until = shown.filter(|_| scrolled(&self.list));
        // What lies behind a hole is only left out while the hole can be filled.
        let online = self.core.read(cx).online();
        let read = self.core.read(cx).ask(cx, move |place| {
            let pages = |mut cursor: Option<String>, count: usize| {
                let mut rows = Vec::new();
                loop {
                    let Ok(page) = place.inbox("messages", json!({ "thread": thread, "cursor": cursor, "limit": count.saturating_sub(rows.len()).clamp(1, 100) })) else { return (rows, cursor, false) };
                    rows.extend(page.rows("rows").iter().map(|row| Message::read(row, &place.account)));
                    cursor = page.words("cursor");
                    if cursor.is_none() || rows.len() >= count { return (rows, cursor, true); }
                }
            };
            let holes = |at: Option<i64>| place.chat(&thread, json!({ "edges": { "at_ms": at } })).map_or((0, 0), |found| (found.number("from_ms"), found.number("to_ms")));
            let newest = |from: Option<String>, count: usize| {
                let (mut rows, mut more, mut whole) = pages(from, count);
                while whole && more.is_some() && until.is_some_and(|until| rows.last().is_some_and(|row| row.at > until)) {
                    let (older, on, all) = pages(more, 100);
                    rows.extend(older);
                    (more, whole) = (on, all);
                }
                let holes = (holes(None).0, 0);
                let from = cut(holes.0, shown);
                if online && holes.0 > 0 && rows.last().is_some_and(|row| row.at < from) { rows.retain(|row| row.at >= from); more = None; }
                (Stretch { rows, more, later: false, holes }, whole)
            };
            // A place that is no longer good is no matter: then all are read.
            if from.is_some() && let (stretch, true) = newest(from, count.saturating_sub(here)) { return (None, None, stretch, true); }
            let info = place.chat(&thread, json!({ "info": {} })).ok().map(|row| Info::read(&row));
            let pins = place.chat(&thread, json!({ "pins": {} })).ok().map(|found| (found.flag("coming"), found.rows("rows").iter().map(|row| {
                if row["message"].is_null() { return (row.text("id").to_owned(), "Pinned message".into(), if found.flag("coming") { "Loading…" } else { "Not loaded yet" }.into()); }
                let message = Message::read(&row["message"], &place.account);
                let words = message.short();
                (row.text("id").to_owned(), message.sender_name.clone().unwrap_or_else(|| if message.own { "You".into() } else { crate::data::NOBODY.into() }),
                    if words.is_empty() { "Attachment".into() } else { words })
            }).collect::<Vec<_>>()));
            let stretch = back.and_then(|back| {
                let page = place.chat(&thread, json!({ "from": { "message": back.id, "limit": back.older.clamp(1, 100) } })).ok()?;
                let read = |page: &Value| page.rows("rows").iter().map(|row| Message::read(row, &place.account)).collect::<Vec<_>>();
                let (mut rows, mut more, mut newer, mut above) = (read(&page), page.words("cursor"), page.words("newer"), 0);
                if more.is_some() && rows.len() < back.older {
                    let (older, on, _) = pages(more, back.older - rows.len());
                    rows.extend(older);
                    more = on;
                }
                while above < back.newer && let Some(cursor) = newer.take() {
                    let page = place.chat(&thread, json!({ "newer": { "cursor": cursor, "limit": (back.newer - above).clamp(1, 100) } })).ok()?;
                    let mut found = read(&page);
                    above += found.len();
                    newer = page.words("newer").filter(|_| !found.is_empty());
                    found.append(&mut rows);
                    rows = found;
                }
                let (holes, mut later) = (holes(Some(back.at)), newer.is_some());
                if holes.0 > 0 && rows.last().is_some_and(|row| row.at < holes.0) { rows.retain(|row| row.at >= holes.0); more = None; }
                if holes.1 > 0 && rows.first().is_some_and(|row| row.at > holes.1) { rows.retain(|row| row.at <= holes.1); later = false; }
                Some(Stretch { rows, more, later, holes })
            }).unwrap_or_else(|| newest(None, count).0);
            (info, pins, stretch, false)
        });
        cx.spawn(async move |this, cx| {
            let (info, pins, stretch, older) = read.await;
            let _ = this.update(cx, |room, cx| {
                if let Some(info) = info { room.info = Some(info); room.look_at_link(cx); }
                let mut coming = false;
                if let Some(pins) = pins { (coming, room.pins) = pins; }
                if older { room.rows.extend(stretch.rows); } else { room.rows = stretch.rows; }
                if until.is_some() { room.count = room.count.max(room.rows.len()); }
                (room.more, room.holes, room.loaded) = (stretch.more, stretch.holes, true);
                if let Some(back) = &mut room.back { back.later = stretch.later; }
                // A vote that counts now is no mark of this window any more.
                for poll in room.rows.iter().filter_map(|row| row.poll.as_ref()) { if room.marks.get(&poll.id).is_some_and(|marks| *marks == poll.mine()) { room.marks.remove(&poll.id); } }
                room.weigh();
                room.core.update(cx, |core, cx| {
                    core.read_rows(&room.rows);
                    if !older && room.back.is_none() && core.watched() && let Some(newest) = room.rows.first() { core.viewed(&room.spot.id, &newest.id, cx); }
                });
                room.arrange(cx);
                room.below = false;
                let again = room.reading.take() == Some(true);
                room.seek_on(cx);
                // Nothing is saved for a pin that cannot be had, so what stands in its place is read again.
                if coming { room.once_more(cx); }
                if again { room.read(cx); }
                // Too few to scroll through, so nothing else would ever ask for what came before or after them.
                else if let Some(place) = room.back.as_ref().and_then(|back| room.rows.iter().position(|row| row.id == back.id)) {
                    if place < 15 { room.reached_end(cx); }
                    if room.rows.len() - place < 15 { room.reached_top(cx); }
                }
                else if room.rows.len() < 20 { room.reached_top(cx); }
                // What is missing between the rows on screen comes without being scrolled to.
                else if room.back.is_none() && room.holes.0 > 0 && room.rows.last().is_some_and(|row| row.at < room.holes.0) { room.ask_older(cx); }
                room.settled = room.back.is_none();
                cx.notify();
            });
        }).detach();
    }

    fn once_more(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |room, cx| room.read(cx));
        }).detach();
    }

    /// The window is looked at again.
    pub fn noticed(&mut self, cx: &mut Context<Self>) {
        if self.core.read(cx).watched() && self.back.is_none() && let Some(newest) = self.rows.first() { self.core.update(cx, |core, cx| core.viewed(&self.spot.id, &newest.id, cx)); }
    }

    /// Makes the entries of the list from what is here, and tells the list only of what changed.
    fn arrange(&mut self, cx: &mut Context<Self>) {
        let core = self.core.read(cx);
        let mut next = vec![Entry::Top];
        next.extend(lines(&self.rows, self.spot.group, when::now_ms()).into_iter().map(|line| Entry::Line(Rc::new(line))));
        let back = self.back.is_some();
        let items: Vec<_> = core.items.iter().filter(|item| !back && item.thread == self.spot.id && !item.saved.as_ref().is_some_and(|id| self.rows.iter().any(|row| row.id == *id)))
            .map(|item| Entry::Item(Rc::new(item.clone()))).collect();
        if (back || !items.is_empty()) && let Some(Entry::Line(line)) = next.last_mut() && line.status.is_some() { Rc::make_mut(line).status = None; }
        next.extend(items);
        if !back && core.typing.get(&self.spot.id).is_some_and(|names| !names.is_empty()) { next.push(Entry::Typing); }
        if next == self.entries { return; }
        let stay = kept(&self.entries, &next);
        let top = self.list.logical_scroll_top();
        // Rows put in above must not move those one looks at.
        let hold = rests(top.item_ix, &stay).filter(|_| scrolled(&self.list));
        // What stands below all that was there.
        let last = stay.iter().rev().find(|(_, new)| next[*new] != Entry::Typing).map_or(0, |(_, new)| new + 1);
        // Own messages moved in when they were sent, and a chat that opens is there at once.
        if self.arranged && !self.below && next.len() - last <= 4 {
            let now = Instant::now();
            self.came.retain(|_, until| *until > now);
            for (at, entry) in next.iter().enumerate().skip(last) {
                if matches!(entry, Entry::Line(line) if line.message.own) || stay.iter().any(|(_, new)| *new == at) { continue; }
                if matches!(entry, Entry::Item(_)) && std::mem::take(&mut self.lands) { continue; }
                if let Some(key) = entry.key() { self.came.insert(key, now + MOVES); }
            }
            // Drawn once more without the motion. Else the first click on the row would do that, and be lost.
            if !self.came.is_empty() {
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(MOVES).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                }).detach();
            }
        }
        self.arranged = self.loaded;
        // At its end the list would go on to the new end.
        if self.below && top.item_ix >= self.entries.len() { self.list.scroll_by(-self.list.viewport_bounds().size.height); }
        // From the end, so that the places before stay good.
        let mut after = (self.entries.len(), next.len());
        for (old, new) in stay.iter().rev().map(|(old, new)| (old + 1, new + 1)).chain([(0, 0)]) {
            if (old, new) != after { self.list.splice(old..after.0, after.1 - new); }
            after = (old.saturating_sub(1), new.saturating_sub(1));
        }
        for (old, new) in &stay { if self.entries[*old] != next[*new] { self.list.remeasure_items(*new..*new + 1); } }
        self.entries = next;
        if let Some(item_ix) = hold { self.list.scroll_to(ListOffset { item_ix, offset_in_item: px(0.) }); }
        cx.notify();
    }

    /// The key of an entry that still moves in.
    pub fn fresh(&self, entry: &Entry) -> Option<gpui::ElementId> {
        let key = entry.key()?;
        self.came.get(&key).filter(|until| **until > Instant::now()).map(|_| gpui::ElementId::Name(key.into()))
    }

    /// Those that show a picture of this message: itself, and what answers it.
    fn measure(&self, id: &str) {
        for (at, entry) in self.entries.iter().enumerate() {
            let shows = match entry {
                Entry::Line(line) => line.ids().any(|one| one == id) || line.message.reply.as_ref().is_some_and(|reply| reply.id == id),
                Entry::Item(item) => item.reply.as_ref().is_some_and(|reply| reply.id == id),
                _ => false,
            };
            if shows { self.list.remeasure_items(at..at + 1); }
        }
    }

    fn place_of(&self, id: &str) -> Option<usize> {
        self.entries.iter().position(|entry| matches!(entry, Entry::Line(line) if line.ids().any(|one| one == id)))
    }

    /// The oldest row is near: more of the saved ones, else the server's.
    fn reached_top(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.reading.is_some() || self.fetching { return; }
        if let Some(back) = &mut self.back {
            if self.more.is_some() { back.older += 80; self.read(cx); }
            else if self.holes.0 > 0 { let at = back.at; self.fill(self.holes.0, at, at, cx); }
            return;
        }
        if self.more.is_some() { self.count += 80; return self.read_from(self.more.clone(), cx); }
        self.ask_older(cx);
    }

    fn try_again(&mut self, cx: &mut Context<Self>) {
        (self.refused, self.asked_at.1) = (0, 0);
        self.ask_older(cx);
    }

    /// Asks the server for what comes before the newest messages that are saved without a hole.
    fn ask_older(&mut self, cx: &mut Context<Self>) {
        if self.fetching { return; }
        let Some((id, at)) = self.rows.last().map(|oldest| (format!("{}:{}", oldest.id, self.holes.0), if self.holes.0 > 0 { self.holes.0 } else { oldest.at })) else { return };
        // The first message of the chat may be here, with a hole after it.
        if self.complete && self.holes.0 == 0 || !may_ask(&self.asked_at, &id, self.refused, when::now_ms()) || !self.core.read(cx).online() { return; }
        self.asked_at = (id, when::now_ms());
        self.fetching = true;
        cx.notify();
        let (core, thread) = (self.core.clone(), self.spot.id.clone());
        cx.spawn(async move |this, cx| {
            let ask = |what: Value, cx: &mut gpui::AsyncApp| core.update(cx, |core, _| core.ask_far(&thread, what));
            let mut state = ask(json!({ "older": { "shown_ms": at } }), cx).await.map_or(4, |answer| answer.number("state"));
            // The core gives up after 30 seconds, and its word is waited for.
            for _ in 0..80 {
                if state != 1 { break; }
                cx.background_executor().timer(Duration::from_millis(500)).await;
                state = ask(json!({ "older_state": {} }), cx).await.map_or(4, |answer| answer.number("state"));
            }
            let _ = this.update(cx, |room, cx| {
                (room.fetching, room.complete) = (false, state == 3);
                room.asked_at.1 = when::now_ms();
                room.failed = !matches!(state, 2 | 3 | 5);
                if room.failed { room.refused = when::now_ms(); }
                if matches!(state, 2 | 5) { room.count += 60; }
                room.read(cx);
                cx.notify();
            });
        }).detach();
    }

    /// The newest row of a place further back is near: what follows it, until the chat goes on to its end.
    fn reached_end(&mut self, cx: &mut Context<Self>) {
        if !self.loaded || self.reading.is_some() || self.fetching { return; }
        let Some(back) = &mut self.back else { return };
        if back.later { back.newer += 80; }
        else if self.holes.1 > 0 { let at = back.at; return self.fill(at, at, i64::MAX, cx); }
        else { (self.back, self.count) = (None, self.rows.len().max(60)); }
        self.below = true;
        self.read(cx);
    }

    /// Asks for a page of what is missing around a place further back.
    fn fill(&mut self, top: i64, at: i64, bottom: i64, cx: &mut Context<Self>) {
        if when::now_ms() - self.refused < REST_MS || !self.core.read(cx).online() { return; }
        self.fetching = true;
        cx.notify();
        let (core, thread) = (self.core.clone(), self.spot.id.clone());
        cx.spawn(async move |this, cx| {
            let ask = |at: i64, cx: &mut gpui::AsyncApp| core.update(cx, |core, _| core.ask_far(&thread, json!({ "around": { "top_ms": top, "at_ms": at, "bottom_ms": bottom } })));
            let mut state = ask(at, cx).await.map_or(4, |answer| answer.number("state"));
            for _ in 0..100 {
                if state != 1 { break; }
                cx.background_executor().timer(Duration::from_millis(300)).await;
                state = ask(0, cx).await.map_or(4, |answer| answer.number("state"));
            }
            let _ = this.update(cx, |room, cx| {
                room.fetching = false;
                if !matches!(state, 2 | 3 | 5) { room.refused = when::now_ms(); }
                else if let Some(back) = room.back.as_mut().filter(|back| back.at == at) {
                    if bottom > at { back.newer += 60; room.below = true; } else { back.older += 60; }
                }
                room.read(cx);
                cx.notify();
            });
        }).detach();
    }

    /// Goes to a message: reads back until it is there, or opens the chat around it.
    pub fn jump(&mut self, id: String, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| { core.covered = false; cx.notify(); });
        (self.seek, self.near) = (Some(id), false);
        if self.loaded && self.reading.is_none() { self.seek_on(cx); }
    }

    fn seek_on(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.seek.take() else { return };
        if let Some(at) = self.place_of(&id) {
            self.list.scroll_to(ListOffset { item_ix: at.saturating_sub(2), offset_in_item: px(0.) });
            (self.marked, self.away) = (Some(id), true);
            self.marking = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(1_600)).await;
                let _ = this.update(cx, |room, cx| { room.marked = None; cx.notify(); });
            }));
            cx.notify();
        } else if self.near && self.back.is_none() && self.more.is_some() && self.count < 2_000 { self.seek = Some(id); self.count += 400; self.read_from(self.more.clone(), cx); }
        else if self.back.as_ref().is_some_and(|back| back.id == id) { self.lost(cx); }
        else { self.look_up(id, cx); }
    }

    fn lost(&mut self, cx: &mut Context<Self>) { self.core.update(cx, |core, cx| core.say("Couldn’t load this message.", cx)); }

    /// Finds out where a message is that is not among the rows, and asks for it when it is not saved.
    fn look_up(&mut self, id: String, cx: &mut Context<Self>) {
        let (core, thread) = (self.core.clone(), self.spot.id.clone());
        cx.spawn(async move |this, cx| {
            let ask = |what: Value, cx: &mut gpui::AsyncApp| core.update(cx, |core, _| core.ask_far(&thread, what));
            let from = json!({ "from": { "message": id, "limit": 1 } });
            let time = |answer: crate::engine::Answer| answer.ok().and_then(|page| page.rows("rows").first().map(|row| row.number("at")));
            let mut at = time(ask(from.clone(), cx).await);
            if at.is_none() {
                let mut state = ask(json!({ "find": { "message": id } }), cx).await.map_or(2, |answer| answer.number("state"));
                if state == 0 { core.update(cx, |core, cx| core.say("Loading message…", cx)); }
                for _ in 0..200 {
                    if state != 0 { break; }
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                    state = ask(json!({ "found": { "message": id } }), cx).await.map_or(2, |answer| answer.number("state"));
                }
                if state == 1 { at = time(ask(from, cx).await); }
            }
            let beyond = match at { Some(at) => ask(json!({ "edges": { "at_ms": at } }), cx).await.map_or(0, |answer| answer.number("to_ms")), None => 0 };
            let _ = this.update(cx, |room, cx| {
                // Another one was asked for meanwhile.
                if room.seek.is_some() { return; }
                let Some(at) = at else { return room.lost(cx) };
                let near = beyond == 0 && !room.near && room.back.is_none() && room.more.is_some();
                if !near { room.back = Some(Back { id: id.clone(), at, older: 60, newer: 60, later: false }); }
                (room.seek, room.near) = (Some(id), near);
                if near && room.reading.is_none() { room.seek_on(cx); } else { room.read(cx); }
            });
        }).detach();
    }

    pub fn to_end(&mut self, cx: &mut Context<Self>) {
        if self.back.take().is_some() { self.count = 60; self.seek = None; self.read(cx); }
        self.list.scroll_to_end();
        self.away = false;
        cx.notify();
    }

    // Writing

    fn typed(&mut self, field: &Entity<TextBox>, typed: &Typed, window: &mut Window, cx: &mut Context<Self>) {
        match typed {
            Typed::Changed => {
                self.naming = 0;
                if self.core.read(cx).keep.saved.emoticons {
                    let names: Vec<&str> = self.mentions.iter().map(|name| name.1.as_str()).collect();
                    field.update(cx, |field, cx| field.turn_emoticon(&names, window, cx));
                }
                let text = field.read(cx).text().to_owned();
                if self.editing.is_none() {
                    self.core.update(cx, |core, cx| core.draft(&self.spot.id, &text, cx));
                    self.composing(!text.trim().is_empty(), cx);
                }
                self.look_at_link(cx);
                cx.notify();
            }
            Typed::Submit => {
                let offered = self.offered(cx);
                if let Some(chosen) = offered.get(self.naming).or(offered.last()).cloned() { self.name(&chosen.id, &chosen.written, window, cx) } else { self.send(window, cx) }
            }
            // Up in the empty box takes up the last message again, as in Messenger.
            Typed::Step(-1) if self.editing.is_none() && self.picked.is_empty() && self.can_send() => {
                let last = self.rows.iter().take(20).find(|row| row.own && !row.event && !row.unsent && row.kind == Kind::Text && !row.body.is_empty()).cloned();
                if let Some(message) = last { self.edit(&message, window, cx); }
            }
            Typed::Step(_) => {}
            Typed::Leave => if self.editing.is_some() { self.stop_editing(window, cx) } else { self.replying = None; self.pins_open = false; cx.notify(); },
            Typed::Pasted(content) => {
                let mut found = Vec::new();
                for entry in content.entries() {
                    match entry {
                        ClipboardEntry::ExternalPaths(paths) => found.extend(paths.paths().iter().cloned()),
                        ClipboardEntry::Image(image) => {
                            let ending = files::known(&image.bytes).map_or("png", |known| known.0);
                            let file = self.core.read(cx).outbox().join(format!("Pasted-{:08x}.{ending}", rand::random::<u32>()));
                            if std::fs::write(&file, &image.bytes).is_ok() { found.push(file); }
                        }
                        _ => {}
                    }
                }
                self.pick(found, cx);
            }
        }
    }

    fn composing(&mut self, on: bool, cx: &mut Context<Self>) {
        if !on && !self.composed { return; }
        self.composed = on;
        let thread = self.spot.id.clone();
        self.core.read(cx).ask(cx, move |place| { let _ = place.chat(&thread, json!({ "composing": { "active": on } })); }).detach();
    }

    fn pick(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        if !self.can_send() || self.editing.is_some() { return; }
        self.picked.extend(files.into_iter().filter(|file| file.is_file()));
        cx.notify();
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Attach".into()) });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(files))) = asked.await { let _ = this.update_in(cx, |room, window, cx| { room.pick(files, cx); let focus = room.focus_handle(cx); window.focus(&focus, cx); }); }
        }).detach();
    }

    /// Who can be named, while a name is typed after an "@".
    fn offered(&self, cx: &App) -> Vec<Named> {
        let field = self.field.read(cx);
        let (true, Some((_, word)), Some(info)) = (self.spot.group && self.editing.is_none(), field.word_after('@'), &self.info) else { return Vec::new() };
        let me = &self.core.read(cx).place.account;
        let mut people: Vec<_> = info.members.iter().filter(|member| member.id != **me).map(|member| (member.id.as_str(), member.shown(), member.name.as_str())).collect();
        if !info.encrypted && !people.is_empty() { people.push(("", "everyone", "")); }
        meant(people.iter().map(|person| [person.1, person.2]), word).into_iter().map(|at| {
            let (id, name, own) = people[at];
            let under = if id.is_empty() { "Mention everyone in this chat" } else if own == name { "" } else { own };
            Named { id: id.into(), name: name.into(), under: under.into(), written: called(name, own, word).into() }
        }).collect()
    }

    /// Up and down go through the names offered, and are the text box's own while there are none.
    fn go_through(&mut self, by: isize, cx: &mut Context<Self>) {
        let count = self.offered(cx).len();
        if count == 0 { return; }
        self.naming = around(self.naming, by, count);
        cx.stop_propagation();
        cx.notify();
    }

    fn name(&mut self, person: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| {
            let Some((at, word)) = field.word_after('@') else { return };
            let end = at + 1 + word.len();
            field.replace(at..end, &format!("@{name} "), window, cx);
        });
        self.mentions.push((person.into(), format!("@{name}")));
    }

    pub fn reply(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        self.stop_editing(window, cx);
        self.replying = Some(message.clone());
        let focus = self.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn edit(&mut self, message: &Message, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.is_none() { self.before = self.field.read(cx).text().to_owned(); }
        (self.replying, self.editing) = (None, Some(message.clone()));
        self.field.update(cx, |field, cx| field.set(&message.body, window, cx));
        let focus = self.focus_handle(cx);
        window.focus(&focus, cx);
        cx.notify();
    }

    fn stop_editing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing.take().is_none() { return; }
        let before = std::mem::take(&mut self.before);
        self.field.update(cx, |field, cx| field.set(&before, window, cx));
        cx.notify();
    }

    fn quote(&mut self) -> Option<Quote> {
        self.replying.take().map(|message| Quote { text: message.short(), id: message.id, own: message.own, name: message.sender_name })
    }

    fn post(&mut self, mut item: Item, cx: &mut Context<Self>) {
        item.reply = self.quote();
        self.core.update(cx, |core, cx| core.send(item, cx));
        self.to_end(cx);
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut text = self.field.read(cx).text().to_owned();
        // The last emoticon has nothing typed after it.
        if self.editing.is_none() && self.core.read(cx).keep.saved.emoticons && !self.mentions.iter().any(|name| text.ends_with(&name.1))
            && let Some((signs, emoji)) = messenger_app::emoticons::last(&text) { text.replace_range(text.len() - signs.len().., emoji); }
        let text = text.trim().to_owned();
        if let Some(message) = self.editing.clone() {
            if text.is_empty() { return; }
            self.stop_editing(window, cx);
            if text != message.body { self.core.update(cx, |core, cx| core.act(&message, json!({ "edit": { "message": message.id, "text": text } }), "Couldn’t edit this message.", cx)); }
            return;
        }
        if text.is_empty() && self.picked.is_empty() || !self.can_send() { return; }
        if text.len() > 20_000 { return self.core.update(cx, |core, cx| core.say("This message is too long.", cx)); }
        if !self.picked.is_empty() { self.send_files(cx); }
        if !text.is_empty() {
            let mut item = Item::new(&self.spot.id, What::Text, text);
            item.mentions = named(&item.text, &std::mem::take(&mut self.mentions));
            item.card = self.linking.take(&item.text);
            self.post(item, cx);
        }
        self.field.update(cx, |field, cx| field.set("", window, cx));
        self.core.update(cx, |core, cx| core.draft(&self.spot.id, "", cx));
        self.composing(false, cx);
    }

    /// Sends what was picked, in order. The first carries the answer.
    fn send_files(&mut self, cx: &mut Context<Self>) {
        let (picked, sealed) = (std::mem::take(&mut self.picked), self.sealed());
        let (outbox, thread, mut reply) = (self.core.read(cx).outbox(), self.spot.id.clone(), self.quote());
        let answers = reply.is_some();
        let ready = cx.background_executor().spawn(async move {
            let count = picked.len();
            let mut ready: Vec<Value> = picked.iter().filter_map(|file| files::outgoing(file, &outbox, sealed, false)).collect();
            join(&mut ready, &format!("{:032X}", rand::random::<u128>()), sealed && answers);
            (count > ready.len(), ready)
        });
        // Another chat may be open by the time they are ready.
        let core = crate::core::Weak::of(&self.core, cx);
        cx.spawn(async move |this, cx| {
            let (missing, ready) = ready.await;
            let sent = !ready.is_empty();
            let _ = core.update(cx, |core, cx| {
                for file in ready {
                    let joined = !sealed && file.row("set").is_some();
                    let mut item = Item::new(&thread, What::File(file), String::new());
                    item.joined = joined;
                    item.reply = reply.take();
                    core.send(item, cx);
                }
                if missing { core.say("Couldn’t read this file.", cx); }
            });
            if sent { let _ = this.update(cx, |room, cx| room.to_end(cx)); }
        }).detach();
    }

    fn quick_down(&mut self, cx: &mut Context<Self>) {
        let turn = Instant::now();
        self.held = Some(Held { since: turn, state: Hold::Pressed });
        // An encrypted chat takes only the usual size.
        if self.sealed() || !self.can_send() { return; }
        cx.spawn(async move |this, cx| {
            let mine = |room: &Self| room.held.as_ref().is_some_and(|held| held.since == turn || matches!(held.state, Hold::Grows) && held.since == turn + RESTS);
            cx.background_executor().timer(RESTS).await;
            let begun = this.update(cx, |room, cx| {
                if !mine(room) { return false; }
                room.held = Some(Held { since: turn + RESTS, state: Hold::Grows });
                if !room.away { room.list.scroll_to_end(); }
                cx.notify();
                true
            });
            if !begun.unwrap_or(false) { return; }
            cx.background_executor().timer(Duration::from_millis(GROWS_MS as u64)).await;
            // Held too long: it bursts, and nothing is sent.
            let _ = this.update(cx, |room, cx| if mine(room) && matches!(room.held, Some(Held { state: Hold::Grows, .. })) { room.let_go(None, true, cx); });
        }).detach();
    }

    fn quick_up(&mut self, sent: bool, cx: &mut Context<Self>) {
        let part = match &self.held {
            Some(Held { since, state: Hold::Grows }) => since.elapsed().as_secs_f32() * 1_000. / GROWS_MS,
            Some(Held { state: Hold::Pressed, .. }) => {
                self.held = None;
                if sent && self.can_send() { self.post(Item::new(&self.spot.id, What::Text, self.emoji()), cx); }
                return;
            }
            _ => return,
        };
        self.let_go((sent && self.can_send()).then(|| held(part)), false, cx);
    }

    /// Ends the growing: it eases into the size it is sent in, or goes away.
    fn let_go(&mut self, size: Option<u8>, burst: bool, cx: &mut Context<Self>) {
        let Some(before) = &self.held else { return };
        let from = swelled(before.since.elapsed().as_secs_f32() * 1_000. / GROWS_MS);
        let now = Instant::now();
        self.held = Some(Held { since: now, state: Hold::Ends { from, size, burst } });
        cx.notify();
        let item = size.map(|size| Item::new(&self.spot.id, What::Large(size), self.emoji()));
        let core = self.core.clone();
        let time = if cx.reduce_motion() { Duration::ZERO } else { QUICK };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let mut item = item;
            let _ = this.update(cx, |room, cx| {
                if room.held.as_ref().is_some_and(|held| held.since == now) { room.held = None; }
                // The message takes the place of what grew there.
                if let Some(item) = item.take() { room.lands = true; room.post(item, cx); }
                cx.notify();
            });
            // The chat was closed meanwhile.
            if let Some(item) = item { core.update(cx, |core, cx| core.send(item, cx)); }
        }).detach();
    }

    /// The held emoji at the foot of the chat, where its message will be. The messages above make room.
    fn balloon(&self, window: &mut Window, cx: &App) -> Option<AnyElement> {
        let held = self.held.as_ref()?;
        let still = cx.reduce_motion();
        let ms = held.since.elapsed().as_secs_f32() * 1_000.;
        let ease = |time: Duration| if still { 1. } else { gpui::ease_out_quint()((ms / time.as_millis() as f32).min(1.)) };
        let (size, open, there, aside) = match held.state {
            Hold::Pressed => return None,
            Hold::Grows => (swelled(ms / GROWS_MS), ease(QUICK), ease(QUICK), if still { 0. } else { 2. * shake(ms) }),
            Hold::Ends { from, size: Some(to), .. } => { let to = messenger_app::emoji::grown(to); (from + (to - from) * ease(QUICK), 1., 1., 0.) }
            Hold::Ends { from, size: None, burst } => { let part = ease(QUICK); (from * if burst { 1. + 0.2 * part } else { 1. - 0.4 * part }, 1. - part, (1. - 1.6 * part).max(0.), 0.) }
        };
        window.request_animation_frame();
        // Each size is a picture of its own to the graphics card: near ones share it.
        let size = (JUMBO * size * 4.).round() / 4.;
        Some(div().flex_none().w_full().h(px((size * 1.25 + STATE) * open)).relative().child(
            div().absolute().bottom(px(STATE)).right(px(14. + aside)).text_size(px(size)).line_height(px(size * 1.25)).opacity(there).child(self.emoji())).into_any_element())
    }

    fn tray(&mut self, gifs: bool, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let quote = self.replying.as_ref().map(|message| Quote { text: message.short(), id: message.id.clone(), own: message.own, name: message.sender_name.clone() });
        let room = cx.weak_entity();
        let tray = Tray::new(&self.core, &self.spot.id, self.spot.encrypted, gifs, quote, move |_, cx| { let _ = room.update(cx, |room, cx| { room.replying = None; room.to_end(cx); }); }, window, cx);
        over::popup(tray, at - gpui::point(px(0.), px(24.)), Anchor::BottomLeft, window, cx);
    }

    fn emoji_panel(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let field = self.field.clone();
        let picker = EmojiPicker::new(&self.core, true, move |sign, window, cx| field.update(cx, |field, cx| field.insert(sign, window, cx)), window, cx);
        over::popup(picker, at - gpui::point(px(0.), px(24.)), Anchor::BottomRight, window, cx);
    }

    // What can be done with a message

    /// `token` tells which picture was clicked, where it was one.
    pub fn message_menu(&mut self, message: &Message, token: Option<i64>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        let (sendable, info) = (self.can_send(), self.info.clone().unwrap_or_default());
        let text = !message.body.is_empty();
        let room = cx.entity();
        let does = |act: fn(&mut Self, &Message, &mut Window, &mut Context<Self>)| {
            let (room, message) = (room.clone(), message.clone());
            move |window: &mut Window, cx: &mut App| room.update(cx, |room, cx| act(room, &message, window, cx))
        };
        if sendable { items.push(item("reply", "Reply", does(|room, message, window, cx| room.reply(message, window, cx)))); }
        let part = token.unwrap_or_else(|| crate::row::first_token(self, message, cx));
        // The words of a document are only its name.
        if matches!(message.kind, Kind::Image | Kind::Gif) && (token.is_some() || !text) {
            let (core, message) = (self.core.clone(), message.clone());
            items.push(item("copy", "Copy", move |window, cx| copy(&core, &message, part, window, cx)));
        } else if message.kind.filed() && (token.is_some() || !text || matches!(message.kind, Kind::Document | Kind::Audio)) && crate::clip::gives_files(window) {
            let (core, message) = (self.core.clone(), message.clone());
            items.push(item("copy", "Copy", move |window, cx| copy(&core, &message, part, window, cx)));
        } else if text { items.push(item("copy", "Copy", does(|room, message, _, cx| {
            // What is selected, if that was clicked.
            if room.selected_in(&message.id).is_none() || !room.copy_selected(cx) { cx.write_to_clipboard(gpui::ClipboardItem::new_string(message.body.clone())); }
        }))); }
        if text || message.kind.filed() { items.push(item("external-link", "Forward", does(|room, message, window, cx| {
            crate::people::People::open(&room.core, crate::people::Aim::Forward(Box::new(message.clone())), "", window, cx);
        }))); }
        if message.own && sendable && message.kind == Kind::Text && text { items.push(item("pencil", "Edit", does(|room, message, window, cx| room.edit(message, window, cx)))); }
        if message.kind.filed() { let (core, message) = (self.core.clone(), message.clone()); items.push(item("download", "Save", move |_, cx| save(&core, &message, part, cx))); }
        if let Some(url) = message.card.as_ref().map(|card| card.url.clone()).filter(|url| !url.is_empty()) {
            items.push(item("link", "Copy link", move |_, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()))));
        }
        if info.can_pin() && (info.removal == 1 || message.id.bytes().all(|sign| sign.is_ascii_digit())) {
            items.push(if message.pinned { item("pin", "Unpin", does(|room, message, _, cx| room.pin(message, false, cx))) } else { item("pin", "Pin", does(|room, message, _, cx| room.pin(message, true, cx))) });
        }
        if message.own && sendable {
            items.push(item("x", "Unsend", does(|room, message, window, cx| {
                let (core, message) = (room.core.clone(), message.clone());
                over::ask(Question { title: "Unsend for everyone?".into(), text: "Others may have already seen or forwarded this message.".into(), button: "Unsend", danger: true, field: None,
                    act: Box::new(move |_, _, cx| core.update(cx, |core, cx| core.act(&message, json!({ "unsend": { "message": message.id } }), "Couldn’t unsend this message.", cx))) }, window, cx);
            })).danger());
        }
        if matches!(info.removal, 1 | 2) {
            let account = info.removal == 1;
            items.push(item("trash", if account { "Remove for you" } else { "Remove from this device" }, does(|room, message, window, cx| {
                let account = room.info.as_ref().is_some_and(|info| info.removal == 1);
                let (core, message) = (room.core.clone(), message.clone());
                over::ask(Question { title: if account { "Remove for you?" } else { "Remove from this device?" }.into(),
                    text: format!("{} Others in the chat will still be able to see it.", if account { "This message will be removed from all your devices." } else { "This message will be removed from your devices." }),
                    button: "Remove", danger: true, field: None,
                    act: Box::new(move |_, _, cx| core.update(cx, |core, cx| core.note(&message.thread, json!({ "remove": { "message": message.id } }), "Couldn’t remove this message.", cx))) }, window, cx);
            })).danger());
        }
        over::menu(items, at, if message.own { Anchor::TopRight } else { Anchor::TopLeft }, window, cx);
    }

    pub fn pin(&mut self, message: &Message, pin: bool, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.change(&message.thread, json!({ "pin": { "message": message.id, "pin": pin } }), if pin { "Pinned" } else { "Unpinned" }, cx).detach());
    }

    /// Photos and videos in the window; sounds with the system's player; other files to be saved.
    pub fn open(&mut self, message: &Message, token: i64, window: &mut Window, cx: &mut Context<Self>) {
        match message.kind {
            Kind::Sticker => {}
            Kind::Image | Kind::Gif | Kind::Video => {
                let all: Vec<Message> = self.rows.iter().rev().filter(|row| matches!(row.kind, Kind::Image | Kind::Gif | Kind::Video) && !row.unsent).cloned().collect();
                Viewer::open(&self.core, all, message, token, window, cx);
            }
            Kind::Document => self.save(message, token, cx),
            _ => self.core.update(cx, |core, cx| core.with_file(message, token, cx, |core, file, cx| {
                if files::plays(&file) { cx.open_with_system(&file); } else { core.say("Can’t open this file here. Save it instead.", cx); }
            })),
        }
    }

    pub fn save(&mut self, message: &Message, token: i64, cx: &mut Context<Self>) { save(&self.core, message, token, cx); }

    /// What is marked in a poll: the vote that counts, until something else is marked here.
    pub fn marked(&self, poll: &crate::data::Poll) -> BTreeSet<i64> { self.marks.get(&poll.id).cloned().unwrap_or_else(|| poll.mine()) }

    /// Marks an option, or takes the mark back. Several can be marked, and `vote` sends them together.
    pub fn mark(&mut self, poll: &crate::data::Poll, option: i64, cx: &mut Context<Self>) {
        if self.voting == Some(poll.id) { return; }
        let mut marks = self.marked(poll);
        if !marks.remove(&option) { marks.insert(option); }
        if marks == poll.mine() { self.marks.remove(&poll.id); } else { self.marks.insert(poll.id, marks); }
        self.remeasure();
        cx.notify();
    }

    pub fn unmark(&mut self, poll: i64, cx: &mut Context<Self>) {
        self.marks.remove(&poll);
        self.remeasure();
        cx.notify();
    }

    /// A poll as it is in the rows at hand.
    pub fn poll(&self, id: i64) -> Option<crate::data::Poll> { self.rows.iter().filter_map(|row| row.poll.as_ref()).find(|poll| poll.id == id).cloned() }

    /// Remembers how long the bars of polls are, so that a changed one grows from where it was.
    fn weigh(&mut self) {
        for poll in self.rows.iter().filter_map(|row| row.poll.as_ref()) {
            let people = poll.people().max(1) as f32;
            for choice in &poll.choices {
                let now = choice.votes as f32 / people;
                let last = self.shares.get(&choice.id).copied();
                if last.is_none_or(|last| last.1 != now) { self.shares.insert(choice.id, (last.map_or(now, |last| last.1), now, Instant::now())); }
            }
        }
    }

    /// From where the bar of an option grows, for a moment after a vote.
    pub fn grew(&self, option: i64) -> Option<f32> { self.shares.get(&option).filter(|share| share.0 != share.1 && share.2.elapsed() < Duration::from_millis(600)).map(|share| share.0) }

    pub fn vote(&mut self, poll: &crate::data::Poll, cx: &mut Context<Self>) {
        let (id, marks) = (poll.id, self.marked(poll));
        let sent = self.core.update(cx, |core, cx| core.poll(&self.spot.id, json!({ "vote": { "poll": id, "options": marks } }), "", cx));
        self.voting = Some(id);
        self.remeasure();
        cx.notify();
        cx.spawn(async move |this, cx| {
            // The marks stay until the rows say the same, and for another try when it failed.
            sent.await;
            let _ = this.update(cx, |room, cx| { room.voting = None; room.remeasure(); cx.notify(); });
        }).detach();
    }

    /// The height of a row changed without its message.
    pub fn remeasure(&mut self) { self.list.remeasure(); }

    // Drawing

    /// The other person of the chat, for their picture and whether they are active.
    pub fn peer(&self) -> Option<&str> { self.info.as_ref().map(|info| info.peer.as_str()).filter(|_| !self.spot.group) }

    pub fn title(&self) -> String {
        self.info.as_ref().and_then(|info| if info.group { Some(info.name.clone()) } else { info.peer_name().map(str::to_owned) }).filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.spot.name.clone())
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let ground = self.look.bar.map_or(colors.panel, solid);
        let ink = self.look.bar.map_or(colors.ink, |bar| solid(better(&[bar])));
        let keys = solid(self.look.keys);
        let (muted, active) = {
            let core = self.core.read(cx);
            let last = core.active.get(&self.spot.id).or_else(|| self.peer().and_then(|peer| core.active.get(peer)));
            (core.is_muted(&self.spot.id), last.and_then(|(until, last)| when::active(*until, *last, when::now_ms())))
        };
        let title = self.title();
        // One that this side is in already is gone back to with the keys.
        let joins = self.spot.group && !self.spot.encrypted && self.info.as_ref().is_some_and(|info| info.call) && self.core.read(cx).call.as_ref().is_none_or(|call| call.read(cx).whom.thread != self.spot.id);
        let call = |id, icon, says, video| round(id, icon, 36., keys, None, says).on_click({ let core = self.core.clone(); let spot = self.spot.clone(); move |_, _, cx| core.update(cx, |core, cx| core.call(&spot, video, cx)) });
        let details = self.core.read(cx).keep.saved.details && !crate::shell::narrow(window);
        div().flex_none().h(px(64.)).rounded_t(px(12.)).px(px(12.)).gap(px(10.)).flex().items_center().bg(ground).text_color(ink)
            .child(div().id("who").flex_1().min_w_0().flex().items_center().gap(px(10.)).cursor_pointer().rounded(px(8.)).reach(gpui::Role::Button, "Chat information", ink).on_click(cx.listener(|room, _, window, cx| room.toggle_details(window, cx)))
                .child(chat_face(&self.core, &self.spot.id, self.peer(), &title, 40., ground, cx))
                .child(div().min_w_0().flex_1().child(div().truncate().text_size(px(16.)).font_weight(FontWeight::BOLD).child(title))
                    .child(div().flex().items_center().gap(px(4.)).text_size(px(12.)).text_color(faded(ink, 0.75))
                        .when(self.spot.encrypted, |this| this.child(icon("lock", px(12.), faded(ink, 0.75))))
                        .when(muted, |this| this.child(icon("bell-off", px(13.), faded(ink, 0.75)))).when_some(active, |this, words| this.child(words)))))
            .when(joins, |this| this.child(crate::parts::wide("join", "Join call", solid(crate::call::GREEN), gpui::white()).h(px(32.)).on_click({ let core = self.core.clone(); let spot = self.spot.clone(); move |_, _, cx| core.update(cx, |core, cx| core.call(&spot, false, cx)) })))
            .when(!joins && (!self.spot.group || self.spot.encrypted || self.info.is_some()), |this| this.child(call("audio", "phone", "Start a voice call", false)).child(call("video", "video", "Start a video call", true)))
            .child(round("info", "info", 36., keys, details.then(|| solid(self.look.keys)).map(|key| gpui::Rgba { a: 0.18, ..key }), "Chat information").on_click(cx.listener(|room, _, window, cx| room.toggle_details(window, cx))))
    }

    /// What a right-click beside the messages offers. One on a message is the message's own.
    fn ground_menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        over::menu(vec![item("palette", "Change theme", move |window, cx| {
            let narrow = crate::shell::narrow(window);
            core.update(cx, |core, cx| {
                core.to_themes = true;
                if narrow { core.covered = true; } else { core.keep.change(|saved| saved.details = true); }
                cx.notify();
            });
        })], at, Anchor::TopLeft, window, cx);
    }

    fn toggle_details(&mut self, window: &Window, cx: &mut Context<Self>) {
        let narrow = crate::shell::narrow(window);
        self.core.update(cx, |core, cx| {
            if narrow { core.covered = true; } else { core.keep.change(|saved| saved.details = !saved.details); }
            cx.notify();
        });
    }

    fn pinned(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let colors = paint(cx);
        let ground = self.look.bar.map_or(colors.panel, solid);
        let ink = self.look.bar.map_or(colors.ink, |bar| solid(better(&[bar])));
        let row = |at: usize, pin: &(String, String, String)| { let id = pin.0.clone(); div().id(("pin", at)).flex_1().min_w_0().cursor_pointer().text_size(px(13.)).reach(gpui::Role::Button, format!("Pinned: {}", pin.2), ink)
            .child(div().truncate().text_color(faded(ink, 0.7)).child(pin.1.clone())).child(div().truncate().child(pin.2.clone()))
            .on_click(cx.listener(move |room, _, _, cx| { room.pins_open = false; room.jump(id.clone(), cx); })) };
        let first = self.pins.first()?;
        Some(div().flex_none().bg(ground).text_color(ink).border_t_1().border_color(faded(ink, 0.1)).child(
            div().h(px(52.)).px(px(14.)).gap(px(12.)).flex().items_center().child(icon("pin", px(18.), faded(ink, 0.7))).child(row(0, first))
                .when(self.pins.len() > 1, |this| this.child(round("pins", if self.pins_open { "chevron-up" } else { "chevron-down" }, 30., ink, None, "All pinned messages")
                    .on_click(cx.listener(|room, _, _, cx| { room.pins_open = !room.pins_open; cx.notify(); })))))
            .when(self.pins_open, |this| this.child(div().id("all-pins").max_h(px(240.)).overflow_y_scroll().pl(px(44.)).pr(px(14.)).pb(px(8.)).flex().flex_col().gap(px(10.))
                .children(self.pins.iter().enumerate().skip(1).map(|(at, pin)| div().flex().child(row(at, pin))))))
            .into_any_element())
    }

    /// Takes the look the chat has now. A new one comes over the old one.
    fn dress(&mut self, info: &Info, window: &mut Window, cx: &mut Context<Self>) {
        let colors = paint(cx);
        let look = self.core.update(cx, |core, cx| core.look(&self.spot.id, info, colors.dark, cx));
        if self.info.is_some() && self.wears.as_ref() != Some(&look) {
            let before = self.wears.replace(look.clone());
            self.wore = before.filter(|_| !cx.reduce_motion()).map(|before| (before, Instant::now()));
        }
        if self.changed() >= 1. { self.wore = None; } else { window.request_animation_frame(); }
        self.look = match &self.wore { Some((before, _)) => between(before, &look, self.changed(), &colors), None => look };
    }

    /// How far a new look has come over the old one, 0 to 1.
    fn changed(&self) -> f32 {
        self.wore.as_ref().map_or(1., |(_, since)| gpui::ease_out_quint()((since.elapsed().as_secs_f32() / CALM.as_secs_f32()).min(1.)))
    }

    /// What lies behind the messages, with what lay there before under it while the look changes.
    fn grounds(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some((before, _)) = &self.wore else { return self.backdrop(&self.look, cx).into_iter().collect() };
        let part = self.changed();
        let panel = paint(cx).panel;
        let whole = |shown: Option<AnyElement>, there: f32| div().absolute().top_0().left_0().size_full().opacity(there).bg(panel).children(shown).into_any_element();
        let (old, new) = (self.backdrop(before, cx), self.backdrop(&self.look, cx));
        // Named, for both can have the same picture.
        vec![div().id("ground-before").absolute().top_0().left_0().size_full().child(whole(old, 1.)).into_any_element(), whole(new, part)]
    }

    /// What lies behind the messages of a chat with a theme.
    fn backdrop(&self, look: &Look, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !look.themed() { return None; }
        let stops = &look.back;
        // The person's own photo is dimmed, so that times and names read on whatever it shows.
        if let Some(photo) = look.photo.clone() {
            return Some(div().absolute().top_0().left_0().size_full().bg(gpui::rgb(0x2a2a2a)).child(img(photo).size_full().object_fit(ObjectFit::Cover))
                .child(div().absolute().top_0().left_0().size_full().bg(gpui::black().opacity(0.38))).into_any_element());
        }
        let shade = |from: u32, to: u32| div().flex_1().bg(linear_gradient(180., linear_color_stop(solid(from), 0.), linear_color_stop(solid(to), 1.)));
        let picture = (!look.picture.is_empty()).then(|| { let address = look.picture.clone();
            self.core.update(cx, |core, cx| core.side_picture(&address, "", |to| json!({ "theme_picture": { "address": address, "to": to } }), cx)) }).flatten();
        Some(div().absolute().top_0().left_0().size_full().flex().flex_col().overflow_hidden()
            .map(|this| match stops.len() { 0 => this, 1 => this.bg(solid(stops[0])), _ => this.children(stops.windows(2).map(|two| shade(two[0], two[1]))) })
            // Its colors held its place while it was fetched.
            .when_some(picture, |this, file| this.child(img(file).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Cover)
                .with_animation(gpui::ElementId::Name(format!("ground-{}", look.picture).into()), eased(CALM), |this, part| this.opacity(part))))
            .into_any_element())
    }

    fn composer(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let ground = self.look.foot.map_or(colors.panel, solid);
        let ink = self.look.foot.map_or(colors.ink, |foot| solid(better(&[foot])));
        let Some(info) = self.info.clone() else { return div().h(px(60.)).flex_none().bg(ground).into_any_element() };
        if info.request() { return self.request(&info, cx).into_any_element(); }
        if let Some(why) = info.closed() {
            let core = self.core.clone();
            let thread = self.spot.id.clone();
            return div().flex_none().h(px(64.)).flex().items_center().justify_center().gap(px(12.)).rounded_b(px(12.)).bg(ground).text_color(faded(ink, 0.75)).child(why)
                .when(info.blocked, |this| this.child(wide("unblock", "Unblock", colors.button, colors.ink)
                    .on_click(move |_, _, cx| core.update(cx, |core, cx| core.change(&thread, json!({ "block": { "block": false } }), "Unblocked", cx).detach())))).into_any_element();
        }
        // The theme's own foot carries the box in a darker or lighter shade of itself.
        let boxed = |look: &Look| match look.foot { Some(_) if colors.dark => gpui::rgba(0x00000073), Some(_) => gpui::rgba(0xffffff99), None => colors.field };
        let box_ground: gpui::Hsla = match (&self.wore, &self.wears) {
            (Some((before, _)), Some(now)) => crate::look::blend(boxed(before), boxed(now), self.changed()),
            _ => boxed(&self.look),
        }.into();
        self.field.update(cx, |field, _| field.colors(ink, faded(ink, 0.6), solid(self.look.keys)));
        let keys = solid(self.look.keys);
        let empty = self.field.read(cx).text().trim().is_empty() && self.picked.is_empty();
        let (writing, editing) = (!self.field.read(cx).text().is_empty(), self.editing.is_some());
        let head = |title: String, text: String| div().px(px(16.)).pt(px(10.)).flex().items_center().gap(px(8.))
            .child(div().flex_1().min_w_0().text_size(px(13.)).child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(title)).child(div().truncate().text_color(faded(ink, 0.75)).child(text)))
            .child(round("drop", "x", 28., ink, None, "Cancel").on_click(cx.listener(|room, _, window, cx| { room.replying = None; room.stop_editing(window, cx); cx.notify(); })));
        let head = if let Some(message) = &self.editing { Some(head("Edit message".into(), message.short())) }
            else { self.replying.as_ref().map(|message| head(format!("Replying to {}", if message.own { "yourself" } else { message.sender_name.as_deref().unwrap_or("this message") }), message.short())) };
        let offered = self.offered(cx);
        let naming = self.naming.min(offered.len().saturating_sub(1));
        let names: Vec<AnyElement> = offered.into_iter().enumerate().map(|(at, Named { id, name, under, written })| {
            let picture = if id.is_empty() { div().size(px(28.)).rounded_full().bg(colors.button).flex().items_center().justify_center().child("@") } else { person_face(&self.core, &id, &name, 28., cx) };
            div().id(gpui::ElementId::Name(format!("name-{id}").into())).h(px(if under.is_empty() { 40. } else { 48. })).px(px(16.)).flex().items_center().gap(px(10.)).cursor_pointer().when(at == naming, |this| this.bg(colors.hover))
                .on_mouse_move(cx.listener(move |room, _, _, cx| if room.naming != at { room.naming = at; cx.notify(); }))
                .reach(gpui::Role::Button, if under.is_empty() { name.clone() } else { format!("{name}, {under}") }, colors.ink).child(picture)
                .child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().child(name))
                    .when(!under.is_empty(), |this| this.child(div().truncate().text_size(px(12.)).text_color(faded(ink, 0.75)).child(under))))
                .on_click(cx.listener(move |room, _, window, cx| room.name(&id, &written, window, cx))).into_any_element()
        }).collect();
        let polls = info.can_poll();
        let quick = self.emoji();
        div().flex_none().rounded_b(px(12.)).bg(ground).text_color(ink)
            .capture_action(cx.listener(|room, _: &Up, _, cx| room.go_through(-1, cx)))
            .capture_action(cx.listener(|room, _: &Down, _, cx| room.go_through(1, cx)))
            .when(!names.is_empty(), |this| this.child(div().py(px(6.)).border_t_1().border_color(faded(ink, 0.1)).children(names)))
            .children(head)
            .children(self.preview(ink.into(), cx))
            .when(!self.picked.is_empty(), |this| this.child(div().id("picked").flex().gap(px(8.)).px(px(16.)).pt(px(12.)).overflow_x_scroll().children(self.picked.iter().enumerate().map(|(at, file)| {
                let name = file.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                let picture = files::is_picture(file);
                div().relative().flex_none().h(px(56.)).rounded(px(10.)).bg(box_ground).map(|this| if picture { this.w(px(56.)).child(crate::sharp::filling(file.clone(), px(56.), px(56.)).size_full().rounded(px(10.)).object_fit(ObjectFit::Cover)) } else {
                    this.max_w(px(200.)).px(px(12.)).flex().items_center().gap(px(8.)).child(icon("file", px(20.), ink)).child(div().truncate().text_size(px(13.)).child(name)) })
                    .child(div().absolute().top(px(-4.)).right(px(-4.)).child(round(("unpick", at), "x", 20., colors.ink, Some(colors.button), "Remove").on_click(cx.listener(move |room, _, _, cx| { if at < room.picked.len() { room.picked.remove(at); } cx.notify(); }))))
            }))))
            .child(div().min_h(px(60.)).px(px(8.)).py(px(12.)).flex().items_end().gap(px(2.))
                .when(!editing, |this| { let tight = self.pane < 400.; this
                    .child(round("plus", "plus-circle", 34., keys, None, "Attach a file").on_click(cx.listener(move |room, event: &gpui::ClickEvent, window, cx| {
                        if !polls && !tight { return room.choose_files(window, cx); }
                        let (one, two, three, four, at) = (cx.entity(), cx.entity(), cx.entity(), cx.entity(), event.position());
                        let mut items = vec![
                            item("file", "Attach files", move |window, cx| one.update(cx, |room, cx| room.choose_files(window, cx))),
                        ];
                        // Too small for buttons of their own.
                        if tight {
                            items.push(item("sticker", "Choose a sticker", move |window, cx| three.update(cx, |room, cx| room.tray(false, at, window, cx))));
                            items.push(item("gif", "Choose a GIF", move |window, cx| four.update(cx, |room, cx| room.tray(true, at, window, cx))));
                        }
                        if polls { items.push(item("chart-column", "Create a poll", move |window, cx| { let room = two.read(cx); let (core, thread) = (room.core.clone(), room.spot.id.clone()); crate::people::NewPoll::open(&core, &thread, window, cx); })); }
                        over::menu(items, at, Anchor::BottomLeft, window, cx);
                    })))
                    .when(!writing && !tight, |this| this
                        .child(round("photo", "image", 34., keys, None, "Attach a photo or video").on_click(cx.listener(|room, _, window, cx| room.choose_files(window, cx))))
                        .child(round("stickers", "sticker", 34., keys, None, "Choose a sticker").on_click(cx.listener(|room, event: &gpui::ClickEvent, window, cx| room.tray(false, event.position(), window, cx))))
                        .child(round("gifs", "gif", 34., keys, None, "Choose a GIF").on_click(cx.listener(|room, event: &gpui::ClickEvent, window, cx| room.tray(true, event.position(), window, cx)))))})
                .child(div().flex_1().min_w_0().ml(px(6.)).min_h(px(36.)).pl(px(12.)).pr(px(4.)).flex().items_end().rounded(px(18.)).bg(box_ground).text_size(px(15.)).line_height(px(20.))
                    .child(div().flex_1().min_w_0().py(px(8.)).child(self.field.clone()))
                    .child(div().py(px(3.)).child(round("smile", "smile", 30., keys, None, "Choose an emoji").on_click(cx.listener(|room, event: &gpui::ClickEvent, window, cx| room.emoji_panel(event.position(), window, cx))))))
                .map(|this| if editing || !empty {
                    this.child(round("send", if editing { "check" } else { "send" }, 36., keys, None, if editing { "Save" } else { "Send" }).on_click(cx.listener(|room, _, window, cx| room.send(window, cx))))
                } else {
                    this.child(div().id("quick").relative().size(px(36.)).flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer().hover(|s| s.bg(colors.hover))
                        .text_size(px(22.)).child(quick).when(!self.sealed() && self.held.is_none(), |this| this.tooltip(crate::parts::tip("Hold for a bigger one")))
                        .on_mouse_down(MouseButton::Left, cx.listener(|room, _, _, cx| room.quick_down(cx)))
                        .on_mouse_up(MouseButton::Left, cx.listener(|room, _, _, cx| room.quick_up(true, cx)))
                        .on_mouse_up_out(MouseButton::Left, cx.listener(|room, _, _, cx| room.quick_up(false, cx))))
                }))
            .into_any_element()
    }

    /// In place of the message box in a request.
    fn request(&self, info: &Info, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let who = info.peer_name().unwrap_or("they").to_owned();
        let change = |what: Value, done: &'static str| { let (core, thread) = (self.core.clone(), self.spot.id.clone()); move |cx: &mut App| {
            let (task, core) = (core.update(cx, |core, cx| core.change(&thread, what.clone(), done, cx)), core.clone());
            let thread = thread.clone();
            cx.spawn(async move |cx| if task.await == Outcome::Done && done == "Blocked" { core.update(cx, |core, cx| core.leave_chat(&thread, cx)); }).detach();
        } };
        let (accept, block) = (change(json!({ "accept": {} }), "Accepted"), Rc::new(change(json!({ "block": { "block": true } }), "Blocked")));
        let (core, spot, name) = (self.core.clone(), self.spot.clone(), who.clone());
        div().flex_none().p(px(16.)).flex().flex_col().gap(px(12.)).rounded_b(px(12.)).bg(colors.panel).border_t_1().border_color(colors.line)
            .child(div().text_center().text_size(px(13.)).text_color(colors.quiet).child(format!("If you reply, {who} will also be able to see info like your Active Status and when you’ve read messages.")))
            .child(div().flex().justify_center().gap(px(8.))
                .when(info.can_block(), |this| this.child(wide("block", "Block", colors.button, colors.danger).on_click(move |_, window, cx| { let block = block.clone(); over::ask(Question {
                    title: format!("Block {name}?"), text: "You won’t get messages or calls from them.".into(), button: "Block", danger: true, field: None, act: Box::new(move |_, _, cx| block(cx)) }, window, cx); })))
                .when(info.can(Offer::Delete), |this| this.child(wide("delete", "Delete", colors.button, colors.danger).on_click(move |_, window, cx| crate::chats::ask_delete(&core, &spot.id, &spot.name, spot.encrypted, window, cx))))
                .when(info.can(Offer::Accept), |this| this.child(wide("accept", "Accept", colors.fill, gpui::white()).on_click(move |_, _, cx| accept(cx)))))
    }

    pub fn top(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let ink = ground_ink(&self.look, colors.quiet);
        let base = div().w_full().flex().flex_col().items_center().text_color(ink);
        if !self.loaded || self.fetching || self.more.is_some() { return base.h(px(56.)).justify_center().child(dots("older", ink, 7.)).into_any_element(); }
        // This is not where the chat starts.
        if self.holes.0 > 0 {
            let failed = self.failed && self.back.is_none() && self.core.read(cx).online();
            return base.min_h(px(56.)).when(failed, |this| this.py(px(16.)).gap(px(10.)).text_size(px(13.)).child("Couldn’t load older messages.")
                .child(wide("again", "Try again", colors.button, colors.ink).on_click(cx.listener(|room, _, _, cx| room.try_again(cx))))).into_any_element();
        }
        let title = self.title();
        // The stages in which a PIN, or another try, can bring back what is missing.
        let missing = self.spot.encrypted && matches!(self.core.read(cx).restore.stage, 2 | 7 | 8 | 9);
        base.pt(px(32.)).pb(px(20.)).gap(px(8.)).px(px(24.)).text_center().child(chat_face(&self.core, &self.spot.id, self.peer(), &title, 72., colors.panel, cx))
            .child(div().text_size(px(18.)).font_weight(FontWeight::BOLD).text_color(if self.look.themed() { ink } else { colors.ink.into() }).child(title))
            .when(self.spot.encrypted, |this| this.child(div().max_w(px(420.)).text_size(px(12.))
                .child("Messages and calls are secured with end-to-end encryption. Only people in this chat can read, listen to, or share them.")))
            .when(missing, |this| this.child(div().pt(px(8.)).max_w(px(420.)).flex().flex_col().items_center().gap(px(10.)).text_size(px(13.)).child("Messages missing? Restore your chat history.")
                .child(wide("restore", "Restore now", colors.button, colors.ink).on_click(cx.listener(|room, _, _, cx| room.core.update(cx, |core, cx| core.ask_restore(cx)))))))
            .into_any_element()
    }
}

/// The next place in a list that goes on at its other end.
fn around(at: usize, by: isize, count: usize) -> usize { (at.min(count - 1) as isize + by).rem_euclid(count as isize) as usize }

/// Not at the newest message. The list itself cannot say it before each of its rows was measured, and in a long chat that never comes.
fn scrolled(list: &ListState) -> bool { list.logical_scroll_top().item_ix < list.item_count() }

/// Where to put a file of a message: asked with the system's own dialog.
pub fn save(core: &Entity<Core>, message: &Message, token: i64, cx: &mut App) {
    core.update(cx, |core, cx| core.with_file(message, token, cx, |_, file, cx| {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_default();
        let downloads = Some(home.join("Downloads")).filter(|folder| folder.is_dir()).unwrap_or(home);
        let name = file.file_name().map(|name| name.to_string_lossy().into_owned());
        let asked = cx.prompt_for_new_path(&downloads, name.as_deref());
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(to))) = asked.await else { return };
            let copied = cx.background_executor().spawn(async move { std::fs::copy(file, to).is_ok() }).await;
            let _ = this.update(cx, |core, cx| core.say(if copied { "Saved" } else { "Couldn’t save this file." }, cx));
        }).detach();
    }));
}

/// The picture or the file itself, for another app or chat.
pub fn copy(core: &Entity<Core>, message: &Message, token: i64, window: &Window, cx: &mut App) {
    // A GIF goes as a file, or it would stand still.
    let (whole, still) = (message.kind != Kind::Image && crate::clip::gives_files(window), matches!(message.kind, Kind::Image | Kind::Gif));
    let window = window.window_handle();
    core.update(cx, |core, cx| core.with_file(message, token, cx, move |_, file, cx| {
        let read = cx.background_executor().spawn({ let file = file.clone(); async move { if still { files::png(&file) } else { None } } });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let done = window.update(cx, |_, window, cx| if whole { crate::clip::put_file(file, read, window, cx) } else { read.is_some_and(|png| crate::clip::put(png, window, cx)) }).unwrap_or(false);
            let _ = this.update(cx, |core, cx| core.say(if done { "Copied" } else if still { "Couldn’t copy this photo." } else { "Couldn’t copy this file." }, cx));
        }).detach();
    }));
}

impl Render for Room {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let info = self.info.clone().unwrap_or_default();
        self.dress(&info, window, cx);
        if self.scale != crate::scale::percent() { self.scale = crate::scale::percent(); self.list.remeasure(); }
        let this = cx.entity();
        let pointer = self.follow_pointer(this.clone());
        let rows = list(self.list.clone(), move |at, window, cx| this.update(cx, |room, cx| crate::row::draw(room, at, window, cx))).size_full();
        let composer = self.composer(cx);
        let balloon = self.balloon(window, cx);
        let ground = self.look.back.last().map_or(colors.panel, |last| solid(along(&[*last], 0.)));
        div().size_full().flex().flex_col().rounded(px(12.)).overflow_hidden().bg(ground).text_color(colors.ink)
            .on_mouse_down(MouseButton::Left, cx.listener(|room, _, _, cx| room.select_none(cx))).child(pointer)
            .on_drop(cx.listener(|room, paths: &ExternalPaths, _, cx| room.pick(paths.paths().to_vec(), cx)))
            .drag_over::<ExternalPaths>(move |style, _, _, _| style.border_2().border_color(colors.accent))
            .child(self.header(window, cx)).children(self.pinned(cx))
            .child(div().relative().flex_1().min_h_0().flex().flex_col().follow_list(&self.list)
                .on_mouse_down(MouseButton::Right, cx.listener(|room, event: &MouseDownEvent, window, cx| room.ground_menu(event.position, window, cx))).children(self.grounds(cx)).child(div().w_full().flex_1().min_h_0().child(rows)).children(balloon)
                .when(self.away || self.back.is_some(), |this| this.child(div().absolute().bottom(px(14.)).left_0().w_full().flex().justify_center()
                    .child(round("end", "arrow-down", 38., solid(self.look.keys), Some(colors.popup), "Go to the newest message").shadow_md().on_click(cx.listener(|room, _, _, cx| room.to_end(cx)))))))
            .child(composer)
    }
}

/// How something on its way stands, in words.
pub fn way_words(way: Way) -> &'static str {
    match way { Way::Waiting | Way::Sending => "Sending…", Way::Sent => "Sent", Way::Unsure => "Not confirmed. It may or may not have been sent.", Way::Failed => "Couldn’t send" }
}

#[cfg(test)]
mod tests {
    use super::{Entry, Line, Message, Rc, around, cut, kept, rests, may_ask, scrolled};
    use gpui::{ListAlignment, ListOffset, ListState, px};

    #[test]
    fn a_place_is_asked_about_again_after_a_while() {
        let last = ("a:1".to_owned(), 100_000);
        assert!(!may_ask(&last, "a:1", 0, 101_000));
        assert!(may_ask(&last, "a:1", 0, 115_000), "an answer that was lost does not end the chat");
        assert!(may_ask(&last, "a:2", 0, 101_000), "the hole moved");
        assert!(!may_ask(&last, "a:2", 100_000, 101_000), "a request that failed is not repeated at once");
    }

    fn chat(ids: &[&str]) -> Vec<Entry> {
        let line = |id: &&str| Entry::Line(Rc::new(Line { message: Message { id: id.trim_end_matches('*').into(), body: (*id).into(), ..Message::default() },
            photos: Vec::new(), time: None, first: true, last: true, status: None, seen: false }));
        std::iter::once(Entry::Top).chain(ids.iter().map(line)).collect()
    }

    #[test]
    fn rows_stay_while_others_come_below_and_go_above() {
        let (old, new) = (chat(&["a", "b", "c", "d"]), chat(&["b*", "c", "d*", "e"]));
        let stay = kept(&old, &new);
        assert_eq!(stay, [(0, 0), (2, 1), (3, 2), (4, 3)], "one that changed is still the same row");
        assert_eq!(rests(3, &stay), None, "the list keeps a row that stays by itself");
        assert_eq!(rests(1, &stay), Some(1), "the next one takes the place of one that went");
        let older = kept(&old, &chat(&["x", "y", "a", "b", "c", "d"]));
        assert_eq!(older, [(0, 0), (1, 3), (2, 4), (3, 5), (4, 6)]);
        assert_eq!((rests(0, &older), rests(2, &older)), (Some(3), None));
        assert_eq!(rests(0, &kept(&old, &chat(&["a", "b", "c", "d", "e"]))), None);
        assert_eq!(kept(&old, &chat(&[])), [(0, 0)]);
        assert_eq!(kept(&old, &chat(&["c", "a", "b"])), [(0, 0), (1, 2), (2, 3)], "never backwards");
    }

    #[test]
    fn the_names_offered_go_round() {
        assert_eq!([around(0, 1, 3), around(2, 1, 3), around(0, -1, 3), around(4, -1, 2)], [1, 0, 2, 0]);
    }

    #[test]
    fn a_list_with_rows_that_were_never_drawn_can_be_scrolled() {
        let list = ListState::new(200, ListAlignment::Bottom, px(600.));
        assert!(!scrolled(&list));
        list.scroll_to(ListOffset { item_ix: 150, offset_in_item: px(0.) });
        assert_eq!(list.is_scrolled_to_end(), None);
        assert!(scrolled(&list));
    }

    #[test]
    fn a_hole_hides_nothing_that_is_on_screen() {
        assert_eq!(cut(500, None), 500, "a chat that opens starts after the hole");
        assert_eq!(cut(500, Some(100)), 100);
        assert_eq!(cut(500, Some(700)), 500, "more of a filled stretch shows");
    }
}
