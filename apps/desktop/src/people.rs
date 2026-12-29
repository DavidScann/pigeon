//! Finding people and chats: for a new message, a new group, more members, or to forward something.

use crate::{
    core::{Core, Item, List, What, read_list}, data::{Chat, Kind, Message, NOBODY}, engine::{self, Read}, files, icons::icon, input::{TextBox, Typed},
    over::{self, Question}, parts::{chat_face, dots, heading, paint, person_face, round, wide},
};
use crate::reach::{Follow, Reach};
use crate::scale::px;
use gpui::{AnyElement, App, Context, Entity, Focusable, FontWeight, Subscription, Task, Window, div, prelude::*};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};

/// What the people are looked for.
#[derive(Clone)]
pub enum Aim { Chat, Group, Add(String, Vec<String>), Forward(Box<Message>) }

#[derive(Clone, Debug, PartialEq)]
struct Person { id: String, name: String, context: String, thread: Option<String> }

impl Person {
    fn read(row: &Value) -> Self {
        Self { id: row.text("id").into(), name: row.words("name").unwrap_or_else(|| NOBODY.into()), context: row.text("context").into(), thread: row.words("thread") }
    }
}

pub struct People {
    core: Entity<Core>,
    scroll: gpui::ScrollHandle,
    aim: Aim,
    field: Entity<TextBox>,
    offered: Vec<Person>,
    known: Vec<Person>,
    near: Vec<Person>,
    far: Vec<Person>,
    /// The search on Messenger that `far` came from.
    search: Option<i64>,
    chats: Vec<Chat>,
    all_chats: Vec<Chat>,
    sent: HashSet<String>,
    chosen: Vec<Person>,
    note: &'static str,
    busy: bool,
    work: Option<Task<()>>,
    _typed: Subscription,
}

const TYPE: &str = "Search for people by name.";
const FAILED: &str = "Couldn’t search. Check your connection and try again.";

/// Opens the chat with a person, or the search for them where there is none yet.
pub fn message(core: &Entity<Core>, id: &str, name: &str, window: &mut Window, cx: &mut App) {
    let (core, id, name) = (core.clone(), id.to_owned(), name.to_owned());
    let known = core.read(cx).ask(cx, move |place| place.chat("", json!({ "chat_with": { "person": id } })).ok().and_then(|found| found.words("thread")));
    window.spawn(cx, async move |cx| {
        let known = known.await;
        let _ = cx.update(|window, cx| match known { Some(thread) => core.update(cx, |core, cx| core.show_thread(&thread, cx)), None => People::open(&core, Aim::Chat, &name, window, cx) });
    }).detach();
}

impl People {
    pub fn open(core: &Entity<Core>, aim: Aim, query: &str, window: &mut Window, cx: &mut App) {
        let colors = paint(cx);
        let field = cx.new(|cx| { let mut field = TextBox::new("Search", 1, cx); field.colors(colors.ink, colors.quiet, colors.accent); field.set(query, window, cx); field });
        let view = cx.new(|cx| {
            let typed = cx.subscribe_in(&field, window, |this: &mut Self, _, typed, window, cx| match typed {
                Typed::Changed => this.look(cx),
                Typed::Leave => { over::close(window, cx); }
                Typed::Submit => if let Some(person) = this.near.first().or(this.far.first()).cloned() { this.choose(person, window, cx); }
                Typed::Pasted(_) | Typed::Step(_) => {}
            });
            let mut this = Self {
                core: core.clone(), scroll: gpui::ScrollHandle::new(), aim, field: field.clone(), offered: Vec::new(), known: Vec::new(), near: Vec::new(), far: Vec::new(), search: None, chats: Vec::new(),
                all_chats: Vec::new(), sent: HashSet::new(), chosen: Vec::new(), note: "", busy: false, work: None, _typed: typed,
            };
            this.load(cx);
            this
        });
        over::page(view, window, cx);
        let focus = field.focus_handle(cx);
        window.focus(&focus, cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let read = self.core.read(cx).ask(cx, |place| {
            let people = |found: engine::Answer| found.map(|found| found.rows("people").iter().map(Person::read).collect::<Vec<_>>()).unwrap_or_default();
            let mut seen: HashSet<String> = [place.account.to_string()].into();
            let mut offered = people(place.chat("", json!({ "suggested": { "members": false, "limit": 30 } })));
            offered.retain(|person| seen.insert(person.id.clone()));
            let mut known = people(place.chat("", json!({ "saved_people": {} })));
            known.retain(|person| seen.insert(person.id.clone()));
            (offered, known, read_list(&place, List::Chats, None, 200).map(|found| found.0).unwrap_or_default())
        });
        cx.spawn(async move |this, cx| {
            let (offered, known, chats) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.known = offered.iter().cloned().chain(known).collect();
                (this.offered, this.all_chats) = (offered, chats);
                this.look(cx);
            });
        }).detach();
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        let words = self.field.read(cx).text().trim().to_lowercase();
        (self.far, self.search, self.work, self.note) = (Vec::new(), None, None, "");
        cx.notify();
        let without: &[String] = if let Aim::Add(_, members) = &self.aim { members } else { &[] };
        if matches!(self.aim, Aim::Forward(_)) { self.chats = self.all_chats.iter().filter(|chat| chat.name.to_lowercase().contains(&words)).take(40).cloned().collect(); return; }
        if words.is_empty() { self.near = self.offered.iter().filter(|person| !without.contains(&person.id)).cloned().collect(); if self.near.is_empty() { self.note = TYPE; } return; }
        self.near = self.known.iter().filter(|person| person.name.to_lowercase().contains(&words) && !without.contains(&person.id)).take(30).cloned().collect();
        if !self.core.read(cx).online() { self.note = "You’re offline. Showing people saved on this computer."; return; }
        self.note = "Searching…";
        let (core, without) = (self.core.clone(), without.to_vec());
        self.work = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(350)).await;
            let ask = |what: Value, cx: &mut gpui::AsyncApp| core.update(cx, |core, cx| core.ask(cx, move |place| place.chat("", what)));
            let begun = ask(json!({ "find_people": { "query": words } }), cx).await;
            let mut note = FAILED;
            if let Ok(search) = begun.map(|begun| begun.number("search")) {
                for _ in 0..100 {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    let Ok(found) = ask(json!({ "found_people": { "search": search } }), cx).await else { break };
                    match found.text("state") {
                        "pending" => continue,
                        "done" => {
                            let _ = this.update(cx, |this, cx| {
                                let me = this.core.read(cx).place.account.clone();
                                this.far = found.rows("people").iter().map(Person::read).filter(|person| *person.id != *me && !without.contains(&person.id) && !this.near.iter().any(|near| near.id == person.id)).collect();
                                this.search = Some(search);
                            });
                            note = "";
                        }
                        _ => {}
                    }
                    break;
                }
            }
            let _ = this.update(cx, |this, cx| { this.note = if note.is_empty() && this.near.is_empty() && this.far.is_empty() { "No people found" } else { note }; cx.notify(); });
        }));
    }

    fn choose(&mut self, person: Person, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy { return; }
        if !matches!(self.aim, Aim::Chat) {
            if let Some(at) = self.chosen.iter().position(|one| one.id == person.id) { self.chosen.remove(at); } else { self.chosen.push(person); }
            return cx.notify();
        }
        if let Some(thread) = person.thread.clone() { return self.show(&thread, window, cx); }
        self.busy = true;
        cx.notify();
        let id = person.id.clone();
        let known = self.core.read(cx).ask(cx, move |place| place.chat("", json!({ "chat_with": { "person": id } })).ok().and_then(|found| found.words("thread")));
        cx.spawn_in(window, async move |this, cx| {
            let known = known.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                cx.notify();
                if let Some(thread) = known { return this.show(&thread, window, cx); }
                let Some(search) = this.search else {
                    let words = if this.core.read(cx).online() { "Search for this person by name to start a chat." } else { "You’re offline." };
                    return this.core.update(cx, |core, cx| core.say(words, cx));
                };
                let (view, name) = (cx.entity(), person.name.clone());
                over::ask(Question { title: format!("Start a chat with {name}?"), text: "This won’t send a message.".into(), button: "Start chat", danger: false, field: None,
                    act: Box::new(move |_, window, cx| view.update(cx, |this, cx| this.start(person.id.clone(), search, window, cx))) }, window, cx);
            });
        }).detach();
    }

    fn show(&mut self, thread: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| core.show_thread(thread, cx));
        over::close(window, cx);
    }

    fn start(&mut self, person: String, search: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let place = self.core.read(cx).place.clone();
        let made = engine::aside(move || {
            let ask = |what: Value| place.chat("", what).map_err(|_| "Couldn’t start the chat. Please try again.");
            let request = ask(json!({ "new_chat": { "search": search, "person": person } }))?.number("request");
            for _ in 0..120 {
                std::thread::sleep(Duration::from_millis(350));
                match ask(json!({ "new_chat_state": { "request": request } }))?.text("state") { "queued" | "sent" => {} "failed" => return Err("The chat could not be created."), _ => break }
            }
            for _ in 0..12 {
                if let Some(thread) = ask(json!({ "chat_with": { "person": person } }))?.words("thread") { return Ok(thread); }
                std::thread::sleep(Duration::from_millis(500));
            }
            Err("Your new chat will show up soon.")
        });
        cx.spawn_in(window, async move |this, cx| {
            let made = made.await.unwrap_or(Err(FAILED));
            let _ = this.update_in(cx, |this, window, cx| {
                this.busy = false;
                cx.notify();
                match made { Ok(thread) => this.show(&thread, window, cx), Err(words) => this.core.update(cx, |core, cx| core.say(words, cx)) }
            });
        }).detach();
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let people: Vec<i64> = self.chosen.iter().filter_map(|person| person.id.parse().ok()).collect();
        let aim = self.aim.clone();
        self.core.update(cx, |core, cx| match aim {
            Aim::Group if people.len() < 2 => core.say("Add at least two people.", cx),
            Aim::Group => core.new_group(people, cx),
            Aim::Add(thread, _) => core.change(&thread, json!({ "add_people": { "people": people } }), "Added", cx).detach(),
            _ => {}
        });
        if !(matches!(self.aim, Aim::Group) && self.chosen.len() < 2) { over::close(window, cx); }
    }

    /// Sends the same again to another chat.
    fn forward(&mut self, chat: &Chat, cx: &mut Context<Self>) {
        let Aim::Forward(message) = &self.aim else { return };
        if !self.sent.insert(chat.id.clone()) { return; }
        cx.notify();
        let (thread, message, sealed) = (chat.id.clone(), message.clone(), chat.encrypted);
        let gif = message.kind == Kind::Gif;
        if message.kind == Kind::Sticker { 
            let mut item = Item::new(&thread, What::Copied(message.thread.clone(), message.id.clone()), String::new());
            item.sealed = sealed;
            return self.core.update(cx, |core, cx| core.send(item, cx));
        }
        let tokens: Vec<i64> = self.core.read(cx).media.of(&message.id).map(|shown| shown.parts.iter().map(|part| part.0).collect()).unwrap_or_default();
        if message.kind.filed() {
            for token in if tokens.is_empty() { vec![0] } else { tokens } {
                let (thread, message) = (thread.clone(), message.clone());
                self.core.update(cx, |core, cx| core.with_file(&message.clone(), token, cx, move |core, file, cx| {
                    let outbox = core.outbox();
                    let ready = cx.background_executor().spawn(async move { files::outgoing(&file, &outbox, sealed, gif) });
                    core.go(cx, async move |core, cx| {
                        let ready = ready.await;
                        let _ = core.update(cx, |core, cx| match ready {
                            Some(file) => core.send(Item::new(&thread, What::File(file), String::new()), cx),
                            None => core.say("Couldn’t open this file.", cx),
                        });
                    }).detach();
                }));
            }
        }
        if !message.body.is_empty() { self.core.update(cx, |core, cx| core.send(Item::new(&thread, What::Text, message.body.clone()), cx)); }
    }

    fn row(&self, person: &Person, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let mark = (!matches!(self.aim, Aim::Chat)).then(|| self.chosen.iter().any(|one| one.id == person.id));
        let chosen = person.clone();
        div().id(gpui::ElementId::Name(format!("person-{}", person.id).into())).h(px(56.)).px(px(8.)).flex().items_center().gap(px(12.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover))
            .reach(gpui::Role::Button, person.name.clone(), colors.ink).when_some(mark, |this, on| this.aria_selected(on)).child(person_face(&self.core, &person.id, &person.name, 40., cx))
            .child(div().flex_1().min_w_0().child(div().truncate().child(person.name.clone())).when(!person.context.is_empty(), |this| this.child(div().truncate().text_size(px(13.)).text_color(colors.quiet).child(person.context.clone()))))
            .when_some(mark, |this, on| this.child(div().size(px(22.)).rounded_full().border_2().border_color(if on { colors.accent } else { colors.quiet }).flex().items_center().justify_center()
                .when(on, |this| this.bg(colors.accent).child(icon("check", px(14.), gpui::white())))))
            .on_click(cx.listener(move |this, _, window, cx| this.choose(chosen.clone(), window, cx))).into_any_element()
    }
}

impl Render for People {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let title = match self.aim { Aim::Chat => "New message", Aim::Group => "New group", Aim::Add(..) => "Add people", Aim::Forward(_) => "Forward" };
        let label = |words: &'static str| div().px(px(8.)).pt(px(8.)).pb(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(colors.quiet).child(words).into_any_element();
        let mut rows: Vec<AnyElement> = Vec::new();
        if matches!(self.aim, Aim::Forward(_)) {
            for chat in self.chats.clone() {
                let sent = self.sent.contains(&chat.id);
                rows.push(div().h(px(56.)).px(px(8.)).flex().items_center().gap(px(12.)).child(chat_face(&self.core, &chat.id, None, &chat.name, 40., colors.popup, cx))
                    .child(div().flex_1().min_w_0().truncate().child(chat.name.clone()))
                    .child(wide(gpui::ElementId::Name(format!("send-{}", chat.id).into()), if sent { "Sent" } else { "Send" }, if sent { colors.button } else { colors.fill }, if sent { colors.quiet.into() } else { gpui::white() })
                        .on_click(cx.listener(move |this, _, _, cx| this.forward(&chat, cx)))).into_any_element());
            }
        } else {
            let empty = self.field.read(cx).text().trim().is_empty();
            if matches!(self.aim, Aim::Chat) && empty {
                rows.push(div().id("group").reach(gpui::Role::Button, "New group", colors.ink).h(px(56.)).px(px(8.)).flex().items_center().gap(px(12.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover))
                    .child(div().size(px(40.)).rounded_full().bg(colors.button).flex().items_center().justify_center().child(icon("users", px(20.), colors.ink))).child("New group")
                    .on_click(cx.listener(|this, _, _, cx| { this.aim = Aim::Group; cx.notify(); })).into_any_element());
            }
            if empty && !self.near.is_empty() { rows.push(label("Suggested")); }
            for person in &self.near { rows.push(self.row(person, cx)); }
            if !self.far.is_empty() { rows.push(label("More people")); }
            for person in &self.far { rows.push(self.row(person, cx)); }
            if !self.note.is_empty() { rows.push(div().p(px(8.)).text_size(px(13.)).text_color(colors.quiet).child(self.note).into_any_element()); }
        }
        let picking = matches!(self.aim, Aim::Group | Aim::Add(..));
        div().w(px(480.)).h(px(560.).min(window.viewport_size().height - px(32.))).flex().flex_col().rounded(px(16.)).bg(colors.popup).text_color(colors.ink).overflow_hidden().shadow_lg()
            .child(div().flex_none().h(px(60.)).px(px(16.)).flex().items_center().justify_between().child(heading(title, px(20.)))
                .child(round("close", "x", 34., colors.ink, Some(colors.button), "Close").on_click(|_, window, cx| { over::close(window, cx); })))
            .child(div().flex_none().mx(px(16.)).mb(px(8.)).h(px(38.)).px(px(12.)).gap(px(8.)).flex().items_center().rounded_full().bg(colors.field).child(icon("search", px(18.), colors.quiet)).child(self.field.clone()))
            .when(!self.chosen.is_empty(), |this| this.child(div().flex_none().px(px(16.)).pb(px(8.)).flex().flex_wrap().gap(px(6.)).children(self.chosen.iter().map(|person| { let one = person.clone();
                div().id(gpui::ElementId::Name(format!("chosen-{}", person.id).into())).px(px(10.)).py(px(4.)).flex().items_center().gap(px(6.)).rounded_full().bg(colors.chosen).text_color(colors.accent).cursor_pointer().reach(gpui::Role::Button, format!("Remove {}", person.name), colors.accent).child(person.name.clone()).child(icon("x", px(14.), colors.accent))
                    .on_click(cx.listener(move |this, _, window, cx| this.choose(one.clone(), window, cx))) }))))
            .child(div().id("found").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).follow(&self.scroll).px(px(8.)).pb(px(8.)).children(rows).when(self.busy, |this| this.child(div().py(px(16.)).flex().justify_center().child(dots("people", colors.quiet, 7.)))))
            .when(picking, |this| this.child(div().flex_none().p(px(12.)).border_t_1().border_color(colors.line).child(
                wide("finish", if matches!(self.aim, Aim::Group) { "Create" } else { "Add" }, colors.fill, gpui::white()).when(self.chosen.is_empty(), |this| this.opacity(0.5))
                    .on_click(cx.listener(|this, _, window, cx| if !this.chosen.is_empty() { this.finish(window, cx) })))))
    }
}

/// The form for a new poll, or for one more option of a poll.
pub struct NewPoll { core: Entity<Core>, thread: String, fields: Vec<Entity<TextBox>>, to: Option<i64>, scroll: gpui::ScrollHandle }

/// As many as the core sends. The server may take fewer.
const OPTIONS: usize = 100;

impl NewPoll {
    pub fn open(core: &Entity<Core>, thread: &str, window: &mut Window, cx: &mut App) {
        Self::show(core, thread, &["Question", "Option 1", "Option 2"], None, window, cx);
    }

    pub fn add_to(core: &Entity<Core>, thread: &str, poll: i64, window: &mut Window, cx: &mut App) { Self::show(core, thread, &["Option"], Some(poll), window, cx); }

    fn show(core: &Entity<Core>, thread: &str, hints: &[&str], to: Option<i64>, window: &mut Window, cx: &mut App) {
        let fields: Vec<_> = hints.iter().map(|hint| line(hint, cx)).collect();
        let focus = fields[0].focus_handle(cx);
        let view = cx.new(|_| Self { core: core.clone(), thread: thread.into(), fields, to, scroll: gpui::ScrollHandle::new() });
        over::page(view, window, cx);
        window.focus(&focus, cx);
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut words = self.fields.iter().map(|field| field.read(cx).text().trim().to_owned());
        let question = words.next().unwrap_or_default();
        if let Some(poll) = self.to {
            if question.is_empty() { return; }
            self.core.update(cx, |core, cx| core.poll(&self.thread, json!({ "add_option": { "poll": poll, "option": question } }), "", cx).detach());
            over::close(window, cx);
            return;
        }
        let options: Vec<String> = words.filter(|option| !option.is_empty()).collect();
        if question.is_empty() || options.len() < 2 { return self.core.update(cx, |core, cx| core.say("Add a question and at least two options.", cx)); }
        self.core.update(cx, |core, cx| core.poll(&self.thread, json!({ "new_poll": { "question": question, "options": options } }), "Poll created", cx).detach());
        over::close(window, cx);
    }
}

pub fn line(hint: &str, cx: &mut App) -> Entity<TextBox> {
    let colors = paint(cx);
    cx.new(|cx| { let mut field = TextBox::new(hint, 1, cx); field.colors(colors.ink, colors.quiet, colors.accent); field })
}

impl Render for NewPoll {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        div().w(px(420.)).p(px(20.)).flex().flex_col().gap(px(10.)).rounded(px(16.)).bg(colors.popup).text_color(colors.ink).shadow_lg().child(heading(if self.to.is_some() { "Add option" } else { "Create a poll" }, px(20.)))
            // Many options scroll, so that the buttons stay in the window.
            .child(div().id("fields").max_h(window.viewport_size().height * 0.6).overflow_y_scroll().track_scroll(&self.scroll).flex().flex_col().gap(px(10.))
                .children(self.fields.iter().map(|field| div().flex_none().px(px(12.)).py(px(9.)).rounded(px(8.)).bg(colors.field).child(field.clone()))))
            .child(div().pt(px(6.)).flex().justify_between().map(|this| if self.to.is_some() { this.child(div()) } else { this.child(wide("option", "Add option", colors.button, colors.ink).on_click(cx.listener(|this, _, window, cx| {
                if this.fields.len() <= OPTIONS {
                    let field = line(&format!("Option {}", this.fields.len()), cx);
                    window.focus(&field.focus_handle(cx), cx);
                    this.fields.push(field);
                    this.scroll.scroll_to_bottom();
                    cx.notify();
                }
            }))) }).child(wide("create", if self.to.is_some() { "Add" } else { "Create" }, colors.fill, gpui::white()).on_click(cx.listener(|this, _, window, cx| this.create(window, cx)))))
    }
}
