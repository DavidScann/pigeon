//! The list of chats, with the search over it.

use crate::{
    brand::Mark,
    core::{Core, List, read_list},
    data::{Chat, Message, NOBODY},
    engine::Read, icons::icon, input::{TextBox, Typed}, over::{self, Question, item}, parts::{chat_face, dots, heading, paint, person_face, round}, people::People,
    room::Room, story, when::{ago, now_ms},
};
use crate::reach::{Follow, Reach};
use crate::scale::px;
use gpui::{
    Anchor, AnyElement, App, Context, Entity, EventEmitter, Focusable, FontWeight, ListAlignment, ListState, Point, Pixels, ScrollHandle, Subscription, Task, Window, div, prelude::*, };
use serde_json::json;
use std::{collections::HashMap, time::Duration};

pub struct Chats {
    core: Entity<Core>,
    pub field: Entity<TextBox>,
    query: String,
    found: Vec<Chat>,
    said: Vec<Message>,
    names: HashMap<String, String>,
    looked: bool,
    /// Which of the results the arrow keys are at.
    pick: usize,
    hits: ScrollHandle,
    /// The notes and stories first, then the chats.
    rows: ListState,
    /// What the rows were made for: which list, and whether the first one shows anything.
    shape: (List, bool, u32),
    stories: Entity<story::Row>,
    work: Option<Task<()>>,
    brand: Entity<Mark>,
    _subs: [Subscription; 2],
}

/// A message found by the search, to be shown in its chat.
pub struct Jump(pub String, pub String);
impl EventEmitter<Jump> for Chats {}

impl Chats {
    pub fn new(core: &Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| TextBox::new("Search", 1, cx));
        let typed = cx.subscribe_in(&field, window, |this, field, typed, window, cx| match typed {
            Typed::Changed => this.look(cx),
            Typed::Leave => { field.update(cx, |field, cx| field.set("", window, cx)); this.look(cx); window.blur(cx); }
            Typed::Submit => this.choose(cx),
            Typed::Step(by) => {
                this.pick = this.pick.saturating_add_signed(*by).min((this.found.len() + this.said.len()).saturating_sub(1));
                this.hits.scroll_to_item(this.pick + usize::from(this.pick >= this.found.len()));
                cx.notify();
            }
            Typed::Pasted(_) => {}
        });
        Self {
            core: core.clone(), field, query: String::new(), found: Vec::new(), said: Vec::new(), names: HashMap::new(), looked: false, pick: 0, hits: ScrollHandle::new(),
            rows: ListState::new(1, ListAlignment::Top, px(400.)), shape: (List::Chats, false, 100), stories: cx.new(|cx| story::Row::new(core, cx)), work: None, brand: cx.new(|_| Mark::new(40., false)), _subs: [typed, cx.observe(core, |_, _, cx| cx.notify())],
        }
    }

    pub fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) { let focus = self.field.focus_handle(cx); window.focus(&focus, cx); }

    /// What was searched belongs to another account.
    pub fn search_nothing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| field.set("", window, cx));
        self.look(cx);
        self.names.clear();
        self.rows.reset(1);
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if let Some(chat) = self.found.get(self.pick) { let spot = chat.into(); return self.core.update(cx, |core, cx| core.show(spot, cx)); }
        if let Some(message) = self.said.get(self.pick - self.found.len().min(self.pick)) { cx.emit(Jump(message.thread.clone(), message.id.clone())); }
    }

    fn look(&mut self, cx: &mut Context<Self>) {
        self.query = self.field.read(cx).text().trim().to_owned();
        self.pick = 0;
        cx.notify();
        if self.query.is_empty() { (self.found, self.said, self.looked, self.work) = (Vec::new(), Vec::new(), false, None); return; }
        let (core, query) = (self.core.clone(), self.query.clone());
        self.work = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let read = core.update(cx, |core, cx| core.ask(cx, move |place| {
                let chats = place.inbox("threads", json!({ "list": "chats", "limit": 20, "query": query })).ok()
                    .map(|page| page.rows("rows").iter().map(|row| Chat::read(row, &place.account)).collect::<Vec<_>>()).unwrap_or_default();
                let said = place.chat("", json!({ "search": { "query": query, "limit": 40 } })).ok()
                    .map(|page| page.rows("rows").iter().map(|row| Message::read(row, &place.account)).collect::<Vec<_>>()).unwrap_or_default();
                // Only a message found needs the name of its chat.
                let names = if said.is_empty() { HashMap::new() } else { read_list(&place, List::Chats, None, 200).map(|found| found.0.into_iter().map(|chat| (chat.id, chat.name)).collect()).unwrap_or_default() };
                (chats, said, names)
            }));
            let (found, said, names) = read.await;
            let _ = this.update(cx, |this, cx| { (this.found, this.said, this.names, this.looked) = (found, said, names, true); cx.notify(); });
        }));
    }

    fn row(&self, chat: &Chat, folded: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let now = now_ms();
        let core = self.core.read(cx);
        let (open, muted) = (core.open.as_ref().is_some_and(|spot| spot.id == chat.id), core.is_muted(&chat.id));
        let typing = core.typing.get(&chat.id).filter(|names| !names.is_empty()).is_some();
        let draft = core.keep.saved.drafts.get(&chat.id).filter(|_| !open).cloned();
        let unread = chat.unread && !open;
        let ground = if open { colors.chosen } else { colors.panel };
        let picture = chat_face(&self.core, &chat.id, None, &chat.name, 56., ground, cx);
        let group = gpui::SharedString::from(format!("chat-{}", chat.id));
        let (spot, id) = (chat.into(), chat.id.clone());
        let body = div().id(gpui::ElementId::Name(chat.id.clone().into())).group(group.clone()).relative().h(px(70.)).w_full().px(px(8.)).flex().items_center().gap(px(12.))
            .rounded(px(8.)).cursor_pointer().when(open, |this| this.bg(colors.chosen)).when(!open, |this| this.hover(|s| s.bg(colors.hover)))
            .reach(gpui::Role::Button, if unread { format!("{}, unread", chat.name) } else { chat.name.clone() }, colors.ink)
            .on_click(cx.listener(move |this, _, _, cx| { let spot = crate::core::Spot::clone(&spot); this.core.update(cx, |core, cx| core.show(spot, cx)); }))
            .on_mouse_down(gpui::MouseButton::Right, { let chat = chat.clone(); cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| this.menu(&chat, event.position, window, cx)) })
            .child(picture);
        if folded {
            return div().py(px(1.)).child(body.justify_center().when(unread, |this| this.child(div().absolute().top(px(6.)).right(px(6.)).size(px(12.)).rounded_full().bg(colors.accent)))).into_any_element();
        }
        let (line, ink) = match draft {
            _ if typing => ("Typing…".to_owned(), colors.accent),
            Some(draft) => (format!("Draft: {}", draft.replace('\n', " ")), colors.quiet),
            None => (chat.line.clone(), if unread { colors.ink } else { colors.quiet }),
        };
        let weight = if unread { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
        let readers: Vec<AnyElement> = if chat.group {
            chat.readers.iter().take(3).map(|(id, name)| person_face(&self.core, id, name, 16., cx).into_any_element()).collect()
        } else if chat.own && chat.seen { vec![chat_face(&self.core, &chat.id, None, &chat.name, 16., ground, cx).into_any_element()] } else { Vec::new() };
        let mark = if unread { div().size(px(12.)).rounded_full().bg(colors.accent).into_any_element() }
            else if muted { icon("bell-off", px(18.), colors.quiet).into_any_element() }
            else if !readers.is_empty() { div().flex().children(readers).into_any_element() }
            else if chat.own && !chat.line.is_empty() && !chat.group {
                div().size(px(15.)).rounded_full().flex().items_center().justify_center()
                    .map(|this| if chat.delivered { this.bg(colors.quiet).child(icon("check", px(10.), colors.panel)) } else { this.border_1().border_color(colors.quiet).child(icon("check", px(10.), colors.quiet)) }).into_any_element()
            } else { div().into_any_element() };
        let options = { let chat = chat.clone(); div().absolute().right(px(38.)).top(px(17.))
            .child(round(gpui::ElementId::Name(format!("options-{id}").into()), "ellipsis", 36., colors.ink, Some(colors.button), "Menu").shown_over(group)
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| { cx.stop_propagation(); this.menu(&chat, event.position(), window, cx) }))) };
        div().py(px(1.)).child(body
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                .child(div().flex().items_center().gap(px(4.)).child(div().truncate().text_size(px(15.)).font_weight(weight).child(chat.name.clone()))
                    .when(chat.pinned, |this| this.child(icon("pin", px(12.), colors.quiet))))
                .child(div().flex().text_size(px(13.)).text_color(ink).font_weight(weight)
                    .child(div().truncate().child(line)).child(div().flex_none().child(format!(" · {}", ago(chat.at, now))))))
            .child(div().w(px(if chat.readers.len() > 1 { 40. } else { 18. })).flex_none().flex().justify_end().child(mark))
            .child(options)).into_any_element()
    }

    fn menu(&self, chat: &Chat, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let core = self.core.clone();
        let (muted, online, list) = { let read = core.read(cx); (read.is_muted(&chat.id), read.online(), read.list) };
        let does = |act: Box<dyn Fn(&mut Core, &str, &mut Context<Core>)>| { let (core, id) = (core.clone(), chat.id.clone()); move |_: &mut Window, cx: &mut App| core.update(cx, |core, cx| act(core, &id, cx)) };
        let mut items = Vec::new();
        if chat.unread { items.push(item("check", "Mark as read", does(Box::new(|core, id, cx| core.mark_read(id, cx))))); }
        else { items.push(item("mail", "Mark as unread", does(Box::new(|core, id, cx| core.mark_unread(id, cx))))); }
        if muted { items.push(item("bell", "Unmute", does(Box::new(|core, id, cx| core.mute(id, Some(0), cx))))); }
        else { let (core, id) = (core.clone(), chat.id.clone()); items.push(item("bell-off", "Mute notifications", move |window, cx| mute_menu(&core, &id, at, window, cx))); }
        let pinned = chat.pinned;
        items.push(item("pin", if pinned { "Unpin" } else { "Pin" }, does(Box::new(move |core, id, cx| core.note(id, json!({ "pin_chat": { "pin": !pinned } }), "Couldn’t pin this chat.", cx)))));
        if online && matches!(list, List::Chats | List::Archived) {
            let away = list == List::Chats;
            items.push(item(if away { "archive" } else { "chats" }, if away { "Archive chat" } else { "Unarchive chat" }, does(Box::new(move |core, id, cx| {
                core.change(id, json!({ "archive": { "archive": away } }), if away { "Chat archived" } else { "Chat unarchived" }, cx).detach();
            }))));
        }
        { let (core, chat) = (core.clone(), chat.clone()); items.push(item("trash", "Delete chat", move |window, cx| ask_delete(&core, &chat.id, &chat.name, chat.encrypted, window, cx)).danger()); }
        over::menu(items, at, Anchor::TopLeft, window, cx);
    }

    fn results(&self, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let title = |words: &'static str| div().px(px(8.)).pt(px(12.)).pb(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(colors.quiet).child(words);
        let mut rows: Vec<AnyElement> = Vec::new();
        // The one that Enter opens has a frame.
        let framed = |row: AnyElement, on: bool| div().flex_none().rounded(px(9.)).border_1().border_color(if on { colors.accent.into() } else { gpui::transparent_black() }).child(row).into_any_element();
        for (at, chat) in self.found.iter().enumerate() { rows.push(framed(self.row(chat, false, cx), at == self.pick)); }
        if !self.said.is_empty() { rows.push(title("Messages").into_any_element()); }
        for (at, message) in self.said.iter().enumerate() {
            let name = self.names.get(&message.thread).cloned().or(message.sender_name.clone()).unwrap_or_else(|| NOBODY.into());
            let (thread, id) = (message.thread.clone(), message.id.clone());
            let line = if message.own { format!("You: {}", message.short()) } else { message.short() };
            let (on, said) = (self.found.len() + at == self.pick, format!("{name}: {line}"));
            rows.push(framed(div().id(gpui::ElementId::Name(format!("said-{id}").into())).h(px(64.)).px(px(8.)).flex().items_center().gap(px(12.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover))
                .child(chat_face(&self.core, &thread, None, &name, 44., colors.panel, cx))
                .child(div().flex_1().min_w_0().child(div().truncate().child(name))
                    .child(div().flex().text_size(px(13.)).text_color(colors.quiet).child(div().truncate().child(line)).child(div().flex_none().child(format!(" · {}", ago(message.at, now_ms()))))))
                .reach(gpui::Role::Button, said, colors.ink).on_click(cx.listener(move |_, _, _, cx| cx.emit(Jump(thread.clone(), id.clone())))).into_any_element(), on));
        }
        let query = self.query.clone();
        rows.push(div().id("people").h(px(56.)).px(px(8.)).flex().items_center().gap(px(12.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover))
            .child(div().size(px(44.)).rounded_full().bg(colors.button).flex().items_center().justify_center().child(icon("search", px(20.), colors.ink)))
            .child(div().flex_1().min_w_0().truncate().child(format!("Find people named “{query}”")))
            .reach(gpui::Role::Button, "Find people", colors.ink).on_click(cx.listener(move |this, _, window, cx| People::open(&this.core, crate::people::Aim::Chat, &query, window, cx))).into_any_element());
        if self.looked && self.found.is_empty() && self.said.is_empty() {
            rows.push(div().p(px(8.)).text_color(colors.quiet).child("No results found").into_any_element());
        }
        div().id("results").track_scroll(&self.hits).follow(&self.hits).flex_1().min_h_0().overflow_y_scroll().px(px(8.)).pb(px(8.)).children(rows).into_any_element()
    }
}

pub fn mute_menu(core: &Entity<Core>, chat: &str, at: Point<Pixels>, window: &mut Window, cx: &mut App) {
    let items = [(Some(15), "For 15 minutes"), (Some(60), "For 1 hour"), (Some(480), "For 8 hours"), (Some(1_440), "For 24 hours"), (None, "Until I turn it back on")].map(|(minutes, words)| {
        let (core, chat) = (core.clone(), chat.to_owned());
        item("bell-off", words, move |_, cx| core.update(cx, |core, cx| core.mute(&chat, minutes, cx)))
    });
    over::menu(items.into(), at, Anchor::TopLeft, window, cx);
}

pub fn ask_delete(core: &Entity<Core>, chat: &str, name: &str, encrypted: bool, window: &mut Window, cx: &mut App) {
    let (core, chat) = (core.clone(), chat.to_owned());
    over::ask(Question {
        title: "Delete chat?".into(),
        text: if encrypted { format!("This will delete “{name}” from all your devices. You can’t undo this.") }
            else { "You can’t undo this. The chat will be deleted from all your devices.".into() },
        button: "Delete", danger: true, field: None, act: Box::new(move |_, _, cx| core.update(cx, |core, cx| core.delete_chat(&chat, encrypted, cx))),
    }, window, cx);
}

impl Render for Chats {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        self.field.update(cx, |field, _| field.colors(colors.ink, colors.quiet, colors.accent));
        let (list, count, loaded, folded, stories, notice) = { let core = self.core.read(cx); (core.list, core.chats.len(), core.loaded, crate::shell::folds(core.keep.saved.folded, window), core.keep.saved.stories, core.notice()) };
        let stories = stories && list == List::Chats && !folded;
        let this = cx.entity();
        // All chats are as tall as each other, so only their number matters to the list.
        let shape = (list, stories, crate::scale::percent());
        if self.shape != shape { self.shape = shape; self.rows.reset(count + 1); }
        let held = self.rows.item_count();
        if held != count + 1 { let from = held.min(count + 1); self.rows.splice(from..held, count + 1 - from); }
        let rows = gpui::list(self.rows.clone(), move |at, _, cx| this.update(cx, |this, cx| {
            let Some(at) = at.checked_sub(1) else { return div().when(stories, |div| div.pb(px(6.)).child(this.stories.clone())).into_any_element() };
            if at + 5 >= count && count >= 20 { this.core.update(cx, |core, cx| core.more_chats(cx)); }
            let chat = this.core.read(cx).chats.get(at).cloned();
            div().px(px(8.)).children(chat.map(|chat| this.row(&chat, folded, cx))).into_any_element()
        })).flex_1();
        let title = if list == List::Chats { div().ml(px(-4.)).child(self.brand.clone()).into_any_element() } else { heading(list.title(), px(24.)).truncate().into_any_element() };
        let write = |size| round("write", "square-pen", size, colors.ink, Some(colors.button), "New message")
            .on_click(cx.listener(|this, _, window, cx| People::open(&this.core, crate::people::Aim::Chat, "", window, cx)));
        div().size_full().flex().flex_col().text_color(colors.ink).rounded(px(12.)).bg(colors.panel).overflow_hidden()
            .map(|this| if folded { this.child(div().flex_none().py(px(12.)).flex().justify_center().child(write(40.))) } else {
                this.child(div().flex_none().h(px(60.)).px(px(16.)).pt(px(4.)).flex().items_center().justify_between()
                        .child(title)
                        .child(write(36.)))
                    .child(div().flex_none().mx(px(16.)).mb(px(10.)).h(px(36.)).px(px(12.)).gap(px(8.)).flex().items_center().rounded_full().bg(colors.field)
                        .child(icon("search", px(18.), colors.quiet)).child(self.field.clone()))
            })
            .when_some(notice.filter(|_| !folded), |this, notice| this.child(div().flex_none().mx(px(16.)).mb(px(8.)).px(px(12.)).py(px(8.)).rounded(px(8.)).bg(colors.field)
                .text_size(px(13.)).text_color(colors.quiet).id("notice").cursor_pointer().reach(gpui::Role::Button, notice, colors.quiet).child(notice).on_click(cx.listener(|this, _, _, cx| this.core.update(cx, |core, cx| core.hurry(cx))))))
            .map(|this| if !self.query.is_empty() && !folded { this.child(self.results(cx)) }
                else if count == 0 {
                    this.child(div().flex_1().flex().items_center().justify_center().p(px(24.)).text_center().text_color(colors.quiet).map(|this| {
                        if !loaded || list == List::Chats && notice.is_some() { this.child(dots("chats-wait", colors.quiet, 7.)) }
                        else { this.child(match list { List::Requests => "No message requests", List::Spam => "No spam", List::Archived => "No archived chats", List::Chats => "No chats yet" }) }
                    }))
                } else { this.child(div().flex_1().min_h_0().flex().flex_col().follow_list(&self.rows).child(rows)) })
    }
}

/// So that the room knows where to go once it is open.
pub fn go(room: &Entity<Room>, message: String, cx: &mut App) { room.update(cx, |room, cx| room.jump(message, cx)); }
