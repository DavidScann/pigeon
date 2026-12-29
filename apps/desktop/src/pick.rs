//! Pickers that open beside a button: emoji, reactions, stickers and GIFs.

use crate::{
    core::{Core, Item, What},
    data::{Kind, Message, Quote, same_emoji},
    emoji, engine::{self, Read}, files, input::{TextBox, Typed}, over, parts::{dots, paint, round}, sharp,
};
use crate::reach::Reach;
use crate::scale::px;
use gpui::{
    AnyElement, App, Context, Entity, Focusable, FontWeight, ObjectFit, ScrollStrategy, Subscription, Task, UniformListScrollHandle, Window, div, prelude::*,
    uniform_list,
};
use serde_json::{Value, json};
use std::{rc::Rc, time::Duration};

type Chosen = Rc<dyn Fn(&str, &mut Window, &mut App)>;

fn search_box(hint: &str, window: &mut Window, cx: &mut App) -> Entity<TextBox> {
    let colors = paint(cx);
    let field = cx.new(|cx| { let mut field = TextBox::new(hint, 1, cx); field.colors(colors.ink, colors.quiet, colors.accent); field });
    let focus = field.focus_handle(cx);
    // Only once the picker is up, so that closing it gives the keys back to where they were.
    window.defer(cx, move |window, cx| window.focus(&focus, cx));
    field
}

fn search_row(field: &Entity<TextBox>, cx: &App) -> AnyElement {
    let colors = paint(cx);
    div().m(px(10.)).px(px(12.)).h(px(36.)).flex_none().flex().items_center().rounded_full().bg(colors.field).child(field.clone()).into_any_element()
}

pub struct EmojiPicker {
    core: Entity<Core>,
    field: Entity<TextBox>,
    query: String,
    scroll: UniformListScrollHandle,
    chosen: Chosen,
    /// Stays open for more, as in the message box.
    stay: bool,
    _typed: Subscription,
}

enum Line { Title(&'static str), Signs(Vec<String>) }

const ACROSS: usize = 9;

impl EmojiPicker {
    pub fn new(core: &Entity<Core>, stay: bool, chosen: impl Fn(&str, &mut Window, &mut App) + 'static, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let field = search_box("Search emoji", window, cx);
        cx.new(|cx| Self {
            core: core.clone(), query: String::new(), scroll: UniformListScrollHandle::new(), chosen: Rc::new(chosen), stay,
            _typed: cx.subscribe_in(&field, window, |this: &mut Self, field, typed, window, cx| match typed {
                Typed::Changed => { this.query = field.read(cx).text().to_owned(); this.scroll.scroll_to_item(0, ScrollStrategy::Top); cx.notify(); }
                Typed::Leave => { over::close(window, cx); }
                _ => {}
            }),
            field,
        })
    }

    fn lines(&self, cx: &App) -> Vec<Line> {
        let rows = |signs: &[String]| signs.chunks(ACROSS).map(|chunk| Line::Signs(chunk.to_vec())).collect::<Vec<_>>();
        if !self.query.trim().is_empty() { return rows(&emoji::find(&self.query).into_iter().map(str::to_owned).collect::<Vec<_>>()); }
        let used = &self.core.read(cx).keep.saved.emoji;
        let mut lines = Vec::new();
        if !used.is_empty() { lines.push(Line::Title("Recently used")); lines.extend(rows(used)); }
        for section in &*emoji::SECTIONS {
            lines.push(Line::Title(section.name));
            lines.extend(rows(&section.all.iter().map(|emoji| emoji.sign.to_owned()).collect::<Vec<_>>()));
        }
        lines
    }
}

impl Render for EmojiPicker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let lines = Rc::new(self.lines(cx));
        let mut places = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            if let Line::Title(name) = line && let Some(section) = emoji::SECTIONS.iter().find(|section| section.name == *name) { places.push((section.sign, at)); }
        }
        let (count, this) = (lines.len(), cx.entity());
        div().w(px(352.)).h(px(380.)).flex().flex_col().child(search_row(&self.field, cx))
            .when(count == 0, |this| this.child(div().flex_1().flex().items_center().justify_center().text_color(colors.quiet).child("No emoji found")))
            .child(uniform_list("emoji", count, move |range, _, _| {
                range.map(|at| match &lines[at] {
                    Line::Title(name) => div().h(px(38.)).px(px(12.)).flex().items_end().pb(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(colors.quiet).child(*name),
                    Line::Signs(signs) => div().h(px(38.)).px(px(8.)).flex().children(signs.iter().enumerate().map(|(place, sign)| {
                        let (this, chosen) = (this.clone(), sign.clone());
                        div().id(("sign", at * ACROSS + place)).size(px(37.)).flex().items_center().justify_center().text_size(px(23.)).rounded(px(8.)).cursor_pointer()
                            .hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, sign.clone(), colors.ink).child(sign.clone()).on_click(move |_, window, cx| {
                                let (act, stay) = this.update(cx, |this, cx| { this.core.update(cx, |core, _| core.keep.used_emoji(&chosen)); (this.chosen.clone(), this.stay) });
                                if !stay { over::close(window, cx); }
                                act(&chosen, window, cx);
                            })
                    })),
                }).collect()
            }).track_scroll(&self.scroll).flex_1())
            .child(div().h(px(42.)).px(px(8.)).flex().items_center().justify_between().border_t_1().border_color(colors.line).children(places.into_iter().map(|(sign, at)| {
                div().id(("section", at)).size(px(34.)).flex().items_center().justify_center().text_size(px(19.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, sign, colors.ink).child(sign)
                    .on_click(cx.listener(move |this, _, _, cx| { this.scroll.scroll_to_item_strict(at, ScrollStrategy::Top); cx.notify(); }))
            })))
    }
}

/// Messenger's own reactions, and a way to all others.
pub struct Reactions { pub core: Entity<Core>, pub message: Message }

pub const USUAL: [&str; 6] = ["❤️", "😆", "😮", "😢", "😡", "👍"];

impl Render for Reactions {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let mine = self.core.read(cx).chosen.get(&self.message.id).cloned().or(self.message.mine.clone()).unwrap_or_default();
        let mut signs: Vec<String> = USUAL.map(str::to_owned).into();
        if !mine.is_empty() && !signs.iter().any(|sign| same_emoji(sign, &mine)) { signs.push(mine.clone()); }
        div().px(px(8.)).py(px(6.)).flex().items_center().gap(px(2.)).children(signs.into_iter().map(|sign| {
            let chosen = sign.clone();
            div().id(sign.clone()).size(px(42.)).flex().items_center().justify_center().rounded_full().text_size(px(27.)).cursor_pointer().hover(|s| s.bg(colors.hover))
                .when(same_emoji(&sign, &mine), |this| this.bg(colors.button)).reach(gpui::Role::Button, format!("React with {sign}"), colors.ink).child(sign)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.core.update(cx, |core, cx| core.react(&this.message, &chosen, cx));
                    over::close(window, cx);
                }))
        })).child(round("more", "plus", 36., colors.ink, Some(colors.button), "Another emoji").on_click(cx.listener(|this, _, window, cx| {
            let (core, message, at) = (this.core.clone(), this.message.clone(), window.mouse_position());
            let picker = EmojiPicker::new(&this.core, false, move |sign, _, cx| core.update(cx, |core, cx| core.react(&message, sign, cx)), window, cx);
            over::popup(picker, at, gpui::Anchor::TopCenter, window, cx);
        })))
    }
}

#[derive(Clone, PartialEq)]
struct Thing { id: i64, name: String }

fn things(answer: &Value) -> Vec<Thing> {
    answer.rows("lines").iter().filter_map(Value::as_str).filter_map(|line| {
        let (id, name) = line.split_once('\t').unwrap_or((line, ""));
        Some(Thing { id: id.parse().ok()?, name: name.into() })
    }).collect()
}

/// Stickers or GIFs. A click sends one.
pub struct Tray {
    core: Entity<Core>,
    thread: String,
    encrypted: bool,
    gifs: bool,
    reply: Option<Quote>,
    sent: Rc<dyn Fn(&mut Window, &mut App)>,
    field: Entity<TextBox>,
    packs: Vec<Thing>,
    pack: Option<i64>,
    /// Stickers seen in chats: their chat and message.
    recent: Vec<(String, String)>,
    found: Vec<Thing>,
    more: bool,
    busy: bool,
    failed: bool,
    work: Option<Task<()>>,
    _subs: [Subscription; 2],
}

impl Tray {
    pub fn new(core: &Entity<Core>, thread: &str, encrypted: bool, gifs: bool, reply: Option<Quote>, sent: impl Fn(&mut Window, &mut App) + 'static,
        window: &mut Window, cx: &mut App) -> Entity<Self> {
        let field = search_box(if gifs { "Search GIFs" } else { "Search stickers" }, window, cx);
        cx.new(|cx| {
            let typed = cx.subscribe_in(&field, window, |this: &mut Self, _, typed, window, cx| match typed {
                Typed::Changed => this.look(false, cx),
                Typed::Leave => { over::close(window, cx); }
                _ => {}
            });
            let mut tray = Self {
                core: core.clone(), thread: thread.into(), encrypted, gifs, reply, sent: Rc::new(sent), packs: Vec::new(), pack: None, recent: Vec::new(),
                found: Vec::new(), more: false, busy: false, failed: false, work: None, _subs: [typed, cx.observe(core, |_, _, cx| cx.notify())], field,
            };
            tray.look(false, cx);
            tray
        })
    }

    fn look(&mut self, more: bool, cx: &mut Context<Self>) {
        let query = self.field.read(cx).text().trim().to_owned();
        let (gifs, pack, first) = (self.gifs, self.pack, !self.gifs && self.packs.is_empty());
        let place = self.core.read(cx).place.clone();
        // An ordinary chat takes only those with a number.
        let numbered = !self.encrypted;
        (self.busy, self.failed) = (true, false);
        if !more { self.found.clear(); }
        cx.notify();
        self.work = Some(cx.spawn(async move |this, cx| {
            if !query.is_empty() { cx.background_executor().timer(Duration::from_millis(300)).await; }
            let answer = engine::aside(move || {
                let ask = |what: Value| place.chat("", what);
                let start = first.then(|| (ask(json!({ "sticker_recents": { "catalog_only": numbered } })).unwrap_or_default(), ask(json!({ "sticker_tray": { "more": false } }))));
                let found = if gifs { ask(json!({ "gif_search": { "query": query } })).map(|found| (false, things(&found))) }
                    else if !query.is_empty() { ask(json!({ "sticker_search": { "query": query } })).map(|found| (false, things(&found))) }
                    else if let Some(pack) = pack { ask(json!({ "sticker_pack": { "pack": pack, "more": more } })).map(paged) }
                    else { Ok((false, Vec::new())) };
                (start, found)
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                let Ok((start, found)) = answer else { this.failed = true; return cx.notify() };
                if let Some((recent, packs)) = start {
                    this.recent = recent.rows("rows").iter().take(24).map(|row| (row.text("thread").into(), row.text("id").into())).collect();
                    match packs { Ok(packs) => this.packs = paged(packs).1, Err(_) => this.failed = true }
                    if this.recent.is_empty() && this.pack.is_none() && let Some(first) = this.packs.first() { this.pack = Some(first.id); return this.look(false, cx); }
                }
                match found {
                    Ok((left, found)) => { this.more = left; for one in found { if !this.found.contains(&one) { this.found.push(one); } } }
                    Err(_) => this.failed = true,
                }
                cx.notify();
            });
        }));
    }

    fn send(&mut self, what: What, window: &mut Window, cx: &mut Context<Self>) {
        let mut item = Item::new(&self.thread, what, String::new());
        item.reply = self.reply.take();
        item.sealed = self.encrypted;
        self.core.update(cx, |core, cx| core.send(item, cx));
        over::close(window, cx);
        (self.sent.clone())(window, cx);
    }

    fn send_gif(&mut self, gif: i64, window: &mut Window, cx: &mut Context<Self>) {
        let (place, outbox, sealed) = { let core = self.core.read(cx); (core.place.clone(), core.outbox(), self.encrypted) };
        let (thread, reply) = (self.thread.clone(), self.reply.take());
        // A sealed chat wants a film, as Messenger sends it there.
        let file = engine::aside(move || {
            let to = outbox.join(format!("{:016x}.{}", rand::random::<u64>(), if sealed { "mp4" } else { "gif" }));
            place.chat("", json!({ "gif_file": { "gif": gif, "video": sealed, "to": to } })).ok()?;
            files::outgoing(&to, &outbox, sealed, true)
        });
        let core = crate::core::Weak::of(&self.core, cx);
        let ready = self.core.read(cx).preparing();
        cx.spawn(async move |_, cx| {
            let _ready = ready;
            let file = file.await.ok().flatten();
            let _ = core.update(cx, |core, cx| match file {
                Some(file) => { let mut item = Item::new(&thread, What::File(file), String::new()); item.reply = reply; core.send(item, cx); }
                None => core.say("Couldn’t load this GIF.", cx),
            });
        }).detach();
        over::close(window, cx);
        (self.sent.clone())(window, cx);
    }
}

/// The first line says whether there is more.
fn paged(answer: Value) -> (bool, Vec<Thing>) {
    let more = answer.rows("lines").first().and_then(Value::as_str) == Some("1");
    let mut answer = answer;
    if let Some(lines) = answer["lines"].as_array_mut() && !lines.is_empty() { lines.remove(0); }
    (more, things(&answer))
}

impl Render for Tray {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let searching = !self.field.read(cx).text().trim().is_empty();
        let (across, side) = if self.gifs { (2, 164.) } else { (4, 80.) };
        let cell = |file: Option<std::path::PathBuf>| div().w(px(side)).h(px(if across == 2 { 120. } else { side })).rounded(px(8.)).overflow_hidden().cursor_pointer()
            .hover(|s| s.bg(colors.hover)).map(|this| match file {
                Some(file) if across == 2 => this.child(sharp::filling(file, px(side), px(120.)).size_full().object_fit(ObjectFit::Cover)),
                Some(file) => this.child(sharp::fitting(file, px(side), px(side), |_| {}).size_full().object_fit(ObjectFit::Contain)),
                None => this.bg(colors.field),
            });
        let mut cells: Vec<AnyElement> = Vec::new();
        if !self.gifs && !searching && self.pack.is_none() {
            for (thread, message) in self.recent.clone() {
                let file = self.core.update(cx, |core, cx| {
                    core.want_media(&Message { id: message.clone(), thread: thread.clone(), kind: Kind::Sticker, ..Message::default() }, cx);
                    core.media.still(&message)
                });
                let what = What::Copied(thread, message.clone());
                cells.push(cell(file).id(message).reach_picture("Sticker", colors.ink).on_click(cx.listener(move |this, _, window, cx| this.send(what.clone(), window, cx))).into_any_element());
            }
        }
        for one in self.found.clone() {
            let gifs = self.gifs;
            let key = format!("{}/{}", if gifs { "gif" } else { "listed" }, one.id);
            let file = self.core.update(cx, |core, cx| {
                if gifs { return core.side_picture(&key, "", |to| json!({ "gif_preview": { "gif": one.id, "to": to } }), cx); }
                let still = core.side_picture(&key, "", |to| json!({ "sticker_picture": { "sticker": one.id, "to": to } }), cx)?;
                // The one that moves takes its place once it is here.
                core.side_picture(&format!("moving/{}", one.id), "", |to| json!({ "sticker_picture": { "sticker": one.id, "moving": true, "to": to } }), cx).or(Some(still))
            });
            cells.push(cell(file).id(("thing", one.id as u64)).reach_picture(one.name.clone(), colors.ink)
                .on_click(cx.listener(move |this, _, window, cx| if this.gifs { this.send_gif(one.id, window, cx) } else { this.send(What::Sticker(one.id), window, cx) })).into_any_element());
        }
        let nothing = cells.is_empty() && !self.busy;
        let tab = |id: usize, words: String, on: bool| div().id(("pack", id)).flex_none().px(px(12.)).py(px(6.)).rounded_full().cursor_pointer().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
            .when(on, |this| this.bg(colors.button)).hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, words.clone(), colors.ink).aria_selected(on).child(words);
        div().w(px(364.)).h(px(400.)).flex().flex_col().child(search_row(&self.field, cx))
            .when(!self.gifs && !searching && !self.packs.is_empty(), |this| this.child(
                div().id("packs").flex_none().flex().gap(px(4.)).px(px(10.)).pb(px(8.)).overflow_x_scroll()
                    .child(tab(0, "Recent".into(), self.pack.is_none()).on_click(cx.listener(|this, _, _, cx| { this.pack = None; this.look(false, cx); })))
                    .children(self.packs.iter().enumerate().map(|(at, pack)| { let id = pack.id;
                        tab(at + 1, pack.name.clone(), self.pack == Some(id)).on_click(cx.listener(move |this, _, _, cx| { this.pack = Some(id); this.look(false, cx); }))
                    }))))
            .child(div().id("things").flex_1().min_h_0().overflow_y_scroll().px(px(12.)).pb(px(12.)).flex().flex_col().gap(px(8.))
                .child(div().flex().flex_wrap().gap(px(6.)).children(cells))
                .when(self.busy, |this| this.child(div().py(px(20.)).flex().justify_center().child(dots("tray", colors.quiet, 7.))))
                .when(nothing, |this| this.child(div().py(px(40.)).text_center().text_color(colors.quiet).child(
                    if self.failed { if self.gifs { "Couldn’t load the GIFs." } else { "Couldn’t load the stickers." } } else { "Nothing found" })))
                .when(self.more && !self.busy, |this| this.child(div().id("more").py(px(8.)).text_center().text_color(colors.accent).cursor_pointer().reach(gpui::Role::Button, "See more", colors.accent).child("See more")
                    .on_click(cx.listener(|this, _, _, cx| this.look(true, cx))))))
    }
}
