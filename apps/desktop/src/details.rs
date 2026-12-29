//! The panel beside a chat: who is in it, what is pinned and shared, and what can be changed.

use crate::{
    chats::{ask_delete, mute_menu}, core::{Core, News, Outcome}, data::{Info, Member, Message}, engine::Read, icons::icon, input::{TextBox, Typed}, motion::{Comes, QUICK}, look::{COLORS, Look, Own, Theme, solid},
    over::{self, Question, item}, parts::{chat_face, dots, heading, paint, person_face, round, wide}, people::{Aim, People, line}, pick::EmojiPicker, room::Room,
    when::{ago, divider, now_ms},
};
use crate::reach::{Follow, Reach};
use crate::scale::px;
use gpui::{Anchor, AnyElement, App, ClickEvent, Context, Entity, Focusable, FontWeight, ObjectFit, ScrollHandle, Subscription, Task, Window, div, img, linear_color_stop, linear_gradient, prelude::*};
use messenger_app::rights::Offer;
use serde_json::{Value, json};
use std::{cell::RefCell, collections::HashMap, time::Duration};

#[derive(Clone, Copy, PartialEq)]
enum Part { Info, Look, Members, Shared, Privacy }

#[derive(Clone, Copy, PartialEq)]
enum Page { Main, Search, Themes, Names, Pins, Shared(i32) }

pub struct Details {
    core: Entity<Core>,
    /// How far each page is scrolled.
    scrolls: RefCell<HashMap<&'static str, ScrollHandle>>,
    room: Entity<Room>,
    open: Vec<Part>,
    page: Page,
    /// The themes shown are for this computer only.
    here: bool,
    /// The page that was shown last, how often one was opened or left, and from which side the last one came.
    showed: Page,
    turned: usize,
    side: f32,
    field: Entity<TextBox>,
    found: Vec<Message>,
    shared: Vec<Message>,
    cursor: Option<String>,
    busy: bool,
    work: Option<Task<()>>,
    _subs: [Subscription; 3],
}

type Yes = Box<dyn Fn(String, &mut Window, &mut App)>;

impl Details {
    pub fn new(room: &Entity<Room>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let core = room.read(cx).core.clone();
        let field = line("Search in this chat", cx);
        let typed = cx.subscribe_in(&field, window, |this, _, typed, _, cx| match typed { Typed::Changed => this.search(cx), Typed::Leave => { this.page = Page::Main; cx.notify(); } _ => {} });
        let heard = cx.subscribe(&core, |_, _, news, cx| if matches!(news, News::Media(_)) { cx.notify(); });
        Self {
            core, scrolls: RefCell::default(), room: room.clone(), open: vec![Part::Info, Part::Look, Part::Members], page: Page::Main, here: false, showed: Page::Main, turned: 0, side: 0., field, found: Vec::new(), shared: Vec::new(), cursor: None, busy: false, work: None,
            _subs: [typed, heard, cx.observe(room, |_, _, cx| cx.notify())],
        }
    }

    fn show_themes(&mut self, cx: &mut Context<Self>) {
        self.page = Page::Themes;
        self.core.update(cx, |core, cx| core.load_themes(true, cx));
    }

    fn thread(&self, cx: &App) -> String { self.room.read(cx).spot.id.clone() }

    fn change(&self, what: Value, done: &'static str, leave: bool, cx: &mut App) {
        let (core, thread) = (self.core.clone(), self.thread(cx));
        let task = core.update(cx, |core, cx| core.change(&thread, what, done, cx));
        cx.spawn(async move |cx| if task.await == Outcome::Done && leave { core.update(cx, |core, cx| core.leave_chat(&thread, cx)); }).detach();
    }

    /// Asks first, then changes.
    fn asked(&self, what: Value, done: &'static str, leave: bool, cx: &mut Context<Self>) -> Yes {
        let this = cx.entity();
        Box::new(move |_, _, cx| { let what = what.clone(); this.update(cx, |this, cx| this.change(what, done, leave, cx)); })
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let words = self.field.read(cx).text().trim().to_owned();
        let thread = self.thread(cx);
        if words.is_empty() { self.found.clear(); self.work = None; return cx.notify(); }
        let core = self.core.clone();
        self.busy = true;
        self.work = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let found = core.update(cx, |core, cx| core.ask(cx, move |place| place.chat(&thread, json!({ "search": { "query": words, "limit": 80 } })).ok()
                .map(|page| page.rows("rows").iter().map(|row| Message::read(row, &place.account)).collect()).unwrap_or_default())).await;
            let _ = this.update(cx, |this, cx| { (this.found, this.busy) = (found, false); cx.notify(); });
        }));
        cx.notify();
    }

    fn show_shared(&mut self, tab: i32, more: bool, cx: &mut Context<Self>) {
        self.page = Page::Shared(tab);
        let cursor = if more { self.cursor.take() } else { self.shared.clear(); None };
        let thread = self.thread(cx);
        self.busy = true;
        let read = self.core.read(cx).ask(cx, move |place| place.chat(&thread, json!({ "gallery": { "tab": tab, "cursor": cursor, "limit": 48 } })).ok()
            .map(|page| (page.rows("rows").iter().map(|row| Message::read(row, &place.account)).collect::<Vec<_>>(), page.words("cursor"))));
        self.work = Some(cx.spawn(async move |this, cx| {
            let read = read.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| { this.shared.extend(read.0); (this.cursor, this.busy) = (read.1, false); cx.notify(); });
        }));
        cx.notify();
    }

    fn scroll(&self, page: &'static str) -> ScrollHandle { self.scrolls.borrow_mut().entry(page).or_default().clone() }

    fn section(&self, part: Part, title: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let open = self.open.contains(&part);
        div().id(title).h(px(44.)).px(px(10.)).flex().flex_none().items_center().justify_between().rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover)).font_weight(FontWeight::SEMIBOLD).reach(gpui::Role::Button, title, colors.ink).aria_expanded(open).child(title)
            .child(icon(if open { "chevron-up" } else { "chevron-down" }, px(18.), colors.ink))
            .on_click(cx.listener(move |this, _, _, cx| { if let Some(at) = this.open.iter().position(|one| *one == part) { this.open.remove(at); } else { this.open.push(part); } cx.notify(); })).into_any_element()
    }

    fn row(&self, name: &'static str, words: &'static str, danger: bool, act: impl Fn(&mut Self, &ClickEvent, &mut Window, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let ink = if danger { colors.danger } else { colors.ink };
        div().id(words).h(px(44.)).px(px(10.)).gap(px(12.)).flex().flex_none().items_center().rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover)).text_color(ink).reach(gpui::Role::Button, words, ink).child(icon(name, px(20.), ink)).child(words)
            .on_click(cx.listener(move |this, event, window, cx| act(this, event, window, cx))).into_any_element()
    }

    /// Asks for one line of text, then changes something with it.
    fn ask_line(&self, title: &str, text: &str, now: &str, button: &'static str, act: impl Fn(String, &mut App) + 'static, window: &mut Window, cx: &mut Context<Self>) {
        let field = line(title, cx);
        field.update(cx, |field, cx| field.set(now, window, cx));
        cx.subscribe_in(&field, window, |_, _, typed, window, cx| match typed {
            // After this event, as answering reads the box that sent it.
            Typed::Submit => window.defer(cx, over::agree),
            Typed::Leave => window.defer(cx, |window, cx| { over::close(window, cx); }),
            _ => {}
        }).detach();
        over::ask(Question { title: title.into(), text: text.into(), button, danger: false, field: Some(field), act: Box::new(move |words, _, cx| act(words, cx)) }, window, cx);
    }

    fn member(&self, member: &Member, info: &Info, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let me = self.core.read(cx).place.account.clone();
        let mine = *member.id == *me;
        let under = match (member.admin, member.nickname.is_empty() || member.name.is_empty()) { (true, true) => "Admin".to_owned(), (true, false) => format!("Admin · {}", member.name), (false, false) => member.name.clone(), _ => String::new() };
        let (who, admin, manage) = (member.clone(), info.admin, info.can(Offer::Leave));
        let encrypted = info.encrypted;
        div().min_h(px(56.)).px(px(10.)).gap(px(12.)).flex().flex_none().items_center().child(person_face(&self.core, &member.id, member.shown(), 36., cx))
            .child(div().flex_1().min_w_0().child(div().truncate().child(if mine { format!("{} (you)", member.shown()) } else { member.shown().to_owned() })).when(!under.is_empty(), |this| this.child(div().truncate().text_size(px(13.)).text_color(colors.quiet).child(under))))
            .when(!mine, |this| this.child(round(gpui::ElementId::Name(format!("member-{}", member.id).into()), "ellipsis", 32., colors.ink, None, "Options").on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let view = cx.entity();
                let mut items = Vec::new();
                { let (core, id, name) = (this.core.clone(), who.id.clone(), who.name.clone()); items.push(item("chats", "Message", move |window, cx| crate::people::message(&core, &id, &name, window, cx))); }
                let Ok(person) = who.id.parse::<i64>() else { return };
                if admin && !encrypted {
                    let (view, on, name) = (view.clone(), !who.admin, who.shown().to_owned());
                    items.push(item("users", if on { "Make admin" } else { "Remove as admin" }, move |window, cx| view.update(cx, |this, cx| {
                        let act = this.asked(json!({ "admin": { "person": person, "admin": on } }), "Done", false, cx);
                        over::ask(Question { title: if on { format!("Make {name} an admin?") } else { format!("Remove {name} as admin?") }, text: "Everyone in the group will see this change.".into(), button: if on { "Make admin" } else { "Remove admin" }, danger: false, field: None, act }, window, cx);
                    })));
                }
                if manage {
                    let name = who.shown().to_owned();
                    items.push(item("x", "Remove from group", move |window, cx| view.update(cx, |this, cx| {
                        let act = this.asked(json!({ "remove_person": { "person": person } }), "Removed", false, cx);
                        over::ask(Question { title: format!("Remove {name}?"), text: "They’ll no longer get messages from this group.".into(), button: "Remove", danger: true, field: None, act }, window, cx);
                    })).danger());
                }
                over::menu(items, event.position(), Anchor::TopRight, window, cx);
            })))).into_any_element()
    }

    fn main(&mut self, info: &Info, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let (spot, title, peer, pins) = { let room = self.room.read(cx); (room.spot.clone(), room.title(), room.peer().map(str::to_owned), room.pins.len()) };
        let muted = self.core.read(cx).is_muted(&spot.id);
        let mut rows: Vec<AnyElement> = Vec::new();
        if crate::shell::narrow(window) {
            rows.push(div().flex_none().h(px(60.)).px(px(6.)).flex().items_center().child(round("to-chat", "chevron-left", 34., colors.ink, None, "Back").on_click(cx.listener(|this, _, _, cx| this.core.update(cx, |core, cx| { core.covered = false; cx.notify(); })))).into_any_element());
        }
        let big = |id: &'static str, name: &'static str, words: &'static str| (round(id, name, 36., colors.ink, Some(colors.button), words), words);
        let (mute, mute_words) = big("mute", if muted { "bell-off" } else { "bell" }, if muted { "Unmute" } else { "Mute" });
        let (search, search_words) = big("search", "search", "Search");
        let under = |button: gpui::Stateful<gpui::Div>, words: &'static str| div().w(px(70.)).flex().flex_col().items_center().gap(px(6.)).child(button).child(div().text_size(px(13.)).child(words));
        let id = spot.id.clone();
        rows.push(div().flex_none().pt(px(16.)).pb(px(16.)).flex().flex_col().items_center().gap(px(8.)).child(chat_face(&self.core, &spot.id, peer.as_deref(), &title, 72., colors.panel, cx))
            .child(div().px(px(16.)).text_center().text_size(px(17.)).font_weight(FontWeight::BOLD).child(title))
            .when(spot.encrypted, |this| this.child(div().flex().items_center().gap(px(5.)).text_size(px(13.)).text_color(colors.quiet).child(icon("lock", px(13.), colors.quiet)).child("End-to-end encrypted")))
            .child(div().pt(px(10.)).flex().gap(px(2.))
                .child(under(mute.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| if muted { this.core.update(cx, |core, cx| core.mute(&id, Some(0), cx)) } else { mute_menu(&this.core, &id, event.position(), window, cx) })), mute_words))
                .child(under(search.on_click(cx.listener(|this, _, window, cx| { this.page = Page::Search; let focus = this.field.focus_handle(cx); window.focus(&focus, cx); cx.notify(); })), search_words))).into_any_element());
        rows.push(self.section(Part::Info, "Chat info", cx));
        if self.open.contains(&Part::Info) {
            rows.push(self.row("pin", if pins == 0 { "No pinned messages" } else { "View pinned messages" }, false, move |this, _, _, cx| if pins > 0 { this.page = Page::Pins; cx.notify(); }, cx));
        }
        rows.push(self.section(Part::Look, "Customise chat", cx));
        if self.open.contains(&Part::Look) {
            if info.can(Offer::Rename) {
                let now = info.name.clone();
                rows.push(self.row("pencil", "Change chat name", false, move |this, _, window, cx| { let view = cx.entity();
                    this.ask_line("Change chat name", "Changing the name of a group chat changes it for everyone.", &now, "Save", move |name, cx| if !name.is_empty() { view.update(cx, |this, cx| this.change(json!({ "rename": { "name": name } }), "Group renamed", false, cx)) }, window, cx); }, cx));
                rows.push(self.row("image", "Change photo", false, |this, _, window, cx| this.photo(window, cx), cx));
            }
            rows.push(self.row("palette", "Change theme", false, |this, _, _, cx| { this.show_themes(cx); cx.notify(); }, cx));
            if info.can(Offer::Emoji) { rows.push(self.row("smile", "Change emoji", false, |this, event, window, cx| {
                let view = cx.entity();
                let picker = EmojiPicker::new(&this.core, false, move |sign, _, cx| view.update(cx, |this, cx| this.change(json!({ "quick_emoji": { "emoji": sign } }), "Emoji changed", false, cx)), window, cx);
                over::popup(picker, event.position(), Anchor::TopRight, window, cx);
            }, cx)); }
            if info.can(Offer::Nicknames) || info.can(Offer::Rename) { rows.push(self.row("pencil", "Edit nicknames", false, |this, _, _, cx| { this.page = Page::Names; cx.notify(); }, cx)); }
        }
        if info.group {
            rows.push(self.section(Part::Members, "Chat members", cx));
            if self.open.contains(&Part::Members) {
                for member in &info.members { rows.push(self.member(member, info, cx)); }
                if info.can(Offer::Leave) { let members: Vec<String> = info.members.iter().map(|member| member.id.clone()).collect();
                    rows.push(self.row("user-plus", "Add people", false, move |this, _, window, cx| { let thread = this.thread(cx); People::open(&this.core, Aim::Add(thread, members.clone()), "", window, cx); }, cx)); }
            }
        }
        rows.push(self.section(Part::Shared, "Media, files and links", cx));
        if self.open.contains(&Part::Shared) {
            rows.push(self.row("image", "Media", false, |this, _, _, cx| this.show_shared(0, false, cx), cx));
            rows.push(self.row("file", "Files", false, |this, _, _, cx| this.show_shared(1, false, cx), cx));
            rows.push(self.row("link", "Links", false, |this, _, _, cx| this.show_shared(2, false, cx), cx));
        }
        rows.push(self.section(Part::Privacy, "Privacy & support", cx));
        if self.open.contains(&Part::Privacy) {
            let who = info.peer_name().unwrap_or("this person").to_owned();
            if info.can(Offer::Archive) { rows.push(self.row("archive", "Archive chat", false, |this, _, _, cx| this.change(json!({ "archive": { "archive": true } }), "Chat archived", true, cx), cx)); }
            if info.can(Offer::Unarchive) { rows.push(self.row("archive", "Unarchive chat", false, |this, _, _, cx| this.change(json!({ "archive": { "archive": false } }), "Chat unarchived", false, cx), cx)); }
            if info.can_block() {
                if info.blocked { rows.push(self.row("ban", "Unblock", false, |this, _, _, cx| this.change(json!({ "block": { "block": false } }), "Unblocked", false, cx), cx)); }
                else { rows.push(self.row("ban", "Block", false, move |this, _, window, cx| {
                    let act = this.asked(json!({ "block": { "block": true } }), "Blocked", false, cx);
                    over::ask(Question { title: format!("Block {who}?"), text: "You won’t get messages or calls from them.".into(), button: "Block", danger: true, field: None, act }, window, cx);
                }, cx)); }
            }
            if info.can(Offer::Leave) { rows.push(self.row("log-out", "Leave group", true, |this, _, window, cx| {
                let act = this.asked(json!({ "leave": {} }), "You left the group", true, cx);
                over::ask(Question { title: "Leave this group?".into(), text: "You’ll stop getting messages from this group. Someone in it will have to add you back.".into(), button: "Leave", danger: true, field: None, act }, window, cx);
            }, cx)); }
            if info.can(Offer::Delete) { rows.push(self.row("trash", "Delete chat", true, move |this, _, window, cx| ask_delete(&this.core, &spot.id, &spot.name, spot.encrypted, window, cx), cx)); }
        }
        div().id("details").size_full().overflow_y_scroll().track_scroll(&self.scroll("details")).follow(&self.scroll("details")).p(px(6.)).pb(px(20.)).flex().flex_col().children(rows).into_any_element()
    }

    fn photo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        let outbox = self.core.read(cx).outbox();
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(files))) = asked.await else { return };
            let Some(file) = files.into_iter().next() else { return };
            let small = cx.background_executor().spawn(async move { crate::files::smaller(&file, &outbox, 1024) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(small) = small else { return this.core.update(cx, |core, cx| core.say("This photo can’t be read.", cx)) };
                let act = this.asked(json!({ "photo": { "path": small } }), "Photo changed", false, cx);
                over::ask(Question { title: "Change the group photo?".into(), text: "Everyone in the group will see it. Group photos aren’t end-to-end encrypted.".into(), button: "Change photo", danger: false, field: None, act }, window, cx);
            });
        }).detach();
    }

    /// Where a theme is chosen: for everyone in the chat, or for this computer only.
    fn themes(&mut self, info: &Info, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let here = self.here || !info.can(Offer::Theme);
        let thread = self.thread(cx);
        let (listed, worn, own, now) = { let core = self.core.read(cx); (core.themes.clone(), core.worn.clone(), core.keep.saved.looks.get(&thread).cloned().unwrap_or_default(), core.worn_by(info)) };
        // What someone made for a chat comes first. For everyone, Messenger takes only what it lists, so only this chat's own is shown there.
        let mut made: Vec<Theme> = worn.into_values().filter(|theme| (here || theme.id == now) && listed.iter().all(|one| one.id != theme.id)).collect();
        made.sort_by_key(|theme| (theme.id != now, theme.name.clone()));
        let waits = listed.is_empty();
        let chosen = if here { own.theme.filter(|_| own.color.is_none()) } else { Some(now) };
        let part = |words: &'static str| div().w_full().pt(px(6.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(colors.quiet).child(words);
        let tab = |id: &'static str, to: bool, cx: &mut Context<Self>| div().id(id).flex_1().py(px(7.)).rounded(px(8.)).cursor_pointer().text_center().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD)
            .when(here == to, |this| this.bg(colors.panel).shadow_sm()).child(id).reach(gpui::Role::Button, id, colors.ink).aria_selected(here == to).on_click(cx.listener(move |this, _, _, cx| { this.here = to; cx.notify(); }));
        let tabs = info.can(Offer::Theme).then(|| div().w_full().p(px(3.)).flex().rounded(px(10.)).bg(colors.field).child(tab("For everyone", false, cx)).child(tab("On this device only", true, cx)));
        let mut all: Vec<AnyElement> = Vec::new();
        if here {
            let change = |this: &mut Self, edit: Box<dyn FnOnce(&mut Own)>, cx: &mut Context<Self>| { let thread = this.thread(cx); this.core.update(cx, |core, cx| core.restyle(&thread, edit, cx)); };
            all.push(part("Color").into_any_element());
            all.push(div().w_full().flex().flex_wrap().gap(px(8.)).children(COLORS.map(|(color, name)| {
                let on = own.color == Some(color);
                div().id(name).size(px(36.)).rounded_full().p(px(3.)).border_2().border_color(if on { colors.accent.into() } else { gpui::transparent_black() }).cursor_pointer().hover(|s| s.opacity(0.85))
                    .reach(gpui::Role::Button, name, colors.ink).tooltip(crate::parts::tip(name)).child(div().size_full().rounded_full().bg(solid(color)))
                    .on_click(cx.listener(move |this, _, _, cx| change(this, Box::new(move |own| own.color = Some(color)), cx)))
            })).into_any_element());
            all.push(part("Background").into_any_element());
            let photo = own.photo.is_some();
            all.push(div().w_full().flex().gap(px(8.)).child(wide("own-photo", if photo { "Change photo" } else { "Choose photo" }, colors.button, colors.ink).on_click(cx.listener(|this, _, _, cx| {
                let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
                let (core, thread) = (crate::core::Weak::of(&this.core, cx), this.thread(cx));
                cx.spawn(async move |_, cx| if let Ok(Ok(Some(files))) = asked.await && let Some(file) = files.into_iter().next() { let _ = core.update(cx, |core, cx| core.photo_behind(&thread, file, cx)); }).detach();
            }))).when(photo, |this| this.child(wide("no-photo", "Remove", colors.button, colors.ink).on_click(cx.listener(move |this, _, _, cx| change(this, Box::new(|own| own.photo = None), cx))))).into_any_element());
            if own != Own::default() {
                all.push(div().w_full().pt(px(4.)).child(wide("reset-look", "Reset to chat theme", colors.button, colors.ink).on_click(cx.listener(move |this, _, _, cx| change(this, Box::new(|own| *own = Own::default()), cx)))).into_any_element());
            }
        }
        if !made.is_empty() { all.push(part("Custom themes").into_any_element()); }
        for theme in made { all.push(self.sample(&theme, chosen, here, cx)); }
        all.push(part("Themes").into_any_element());
        for theme in listed { all.push(self.sample(&theme, chosen, here, cx)); }
        div().id("themes").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll("themes")).follow(&self.scroll("themes")).p(px(12.)).pt_0().flex().flex_wrap().content_start().gap(px(10.)).children(tabs).children(all)
            .when(waits, |this| this.child(div().w_full().py(px(24.)).flex().justify_center().map(|this| if self.core.read(cx).online() { this.child(dots("themes", colors.quiet, 7.)) } else { this.text_color(colors.quiet).child("Connect to see more themes.") })))
            .into_any_element()
    }

    fn sample(&mut self, theme: &Theme, chosen: Option<i64>, here: bool, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let look = Look::of(theme, colors.dark);
        let bubbles = theme.sample(colors.dark);
        let (from, to, id, on) = (look.back.first().copied(), look.back.last().copied(), theme.id, chosen == Some(theme.id));
        // Only for the few that a chat wears: the list is long, and each picture is a large one.
        let worn = self.core.read(cx).worn.contains_key(&id) || on;
        let picture = (worn && !look.picture.is_empty()).then(|| { let address = look.picture.clone();
            self.core.update(cx, |core, cx| core.side_picture(&address, "", |to| json!({ "theme_picture": { "address": address, "to": to } }), cx)) }).flatten();
        let name = if theme.name.is_empty() { "Custom".to_owned() } else { theme.name.clone() };
        div().id(("theme", id as u64)).w(px(88.)).flex().flex_col().items_center().gap(px(5.)).cursor_pointer().hover(|s| s.opacity(0.85)).role(gpui::Role::Button).aria_label(name.clone())
            .child(div().relative().size(px(88.)).p(px(10.)).rounded(px(14.)).overflow_hidden().border_2().border_color(if on { colors.accent } else { colors.line }).flex().flex_col().justify_end().gap(px(6.))
                .map(|this| match (from, to) { (Some(from), Some(to)) => this.bg(linear_gradient(180., linear_color_stop(solid(from), 0.), linear_color_stop(solid(to), 1.))), _ => this.bg(colors.field) })
                .when_some(picture, |this, file| this.child(img(file).absolute().top_0().left_0().size_full().rounded(px(12.)).object_fit(ObjectFit::Cover)))
                .child(div().w(px(36.)).h(px(13.)).rounded_full().bg(look.other.as_ref().map_or(colors.incoming, |fill| solid(fill.stops[0]))))
                .child(div().self_end().w(px(46.)).h(px(13.)).rounded_full().bg(linear_gradient(180., linear_color_stop(solid(bubbles[0]), 0.), linear_color_stop(solid(bubbles[bubbles.len() - 1]), 1.)))))
            .child(div().w_full().text_center().text_size(px(12.)).truncate().child(name))
            .on_click(cx.listener(move |this, _, _, cx| {
                if on { return; }
                if !here { return this.change(json!({ "theme": { "theme": id } }), "Theme changed", false, cx); }
                let thread = this.thread(cx);
                this.core.update(cx, |core, cx| core.restyle(&thread, |own| (own.color, own.theme, own.photo) = (None, Some(id), None), cx));
            })).into_any_element()
    }

    fn names(&mut self, info: &Info, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        div().id("names").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll("names")).follow(&self.scroll("names")).p(px(6.)).children(info.members.iter().map(|member| {
            let one = member.clone();
            div().id(gpui::ElementId::Name(format!("name-{}", member.id).into())).h(px(56.)).px(px(10.)).gap(px(12.)).flex().items_center().rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, member.shown().to_owned(), colors.ink).child(person_face(&self.core, &member.id, member.shown(), 36., cx))
                .child(div().flex_1().min_w_0().child(div().truncate().child(member.shown().to_owned())).child(div().truncate().text_size(px(13.)).text_color(colors.quiet).child(if member.nickname.is_empty() { "Set nickname".to_owned() } else { member.name.clone() })))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let Ok(person) = one.id.parse::<i64>() else { return };
                    let (view, before) = (cx.entity(), one.nickname.clone());
                    this.ask_line("Edit nickname", "Everyone in this chat will see this.", &one.nickname, "Save", move |name, cx| if name != before {
                        let done = if name.is_empty() { "Nickname removed" } else { "Nickname set" };
                        view.update(cx, |this, cx| this.change(json!({ "nickname": { "person": person, "name": name } }), done, false, cx));
                    }, window, cx);
                }))
        })).into_any_element()
    }

    fn message_row(&self, message: &Message, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let id = message.id.clone();
        let name = if message.own { "You".to_owned() } else { message.sender_name.clone().or_else(|| self.room.read(cx).member(&message.sender).map(|member| member.shown().to_owned())).unwrap_or_else(|| crate::data::NOBODY.into()) };
        div().id(gpui::ElementId::Name(format!("found-{id}").into())).px(px(10.)).py(px(8.)).flex().gap(px(10.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, format!("{name}: {}", message.short()), colors.ink).child(person_face(&self.core, &message.sender, &name, 36., cx))
            .child(div().flex_1().min_w_0().child(div().flex().gap(px(6.)).child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name)).child(div().flex_none().text_color(colors.quiet).text_size(px(13.)).child(ago(message.at, now_ms()))))
                .child(div().line_clamp(3).text_size(px(13.)).child(message.short())))
            .on_click(cx.listener(move |this, _, _, cx| this.room.update(cx, |room, cx| room.jump(id.clone(), cx)))).into_any_element()
    }

    fn shared(&mut self, tab: i32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let all = self.shared.clone();
        for one in all.iter().filter(|_| tab < 2) { self.core.update(cx, |core, cx| core.want_media(one, cx)); }
        let _ = window;
        let tabs = div().flex_none().px(px(12.)).pb(px(8.)).flex().gap(px(6.)).children([(0, "Media"), (1, "Files"), (2, "Links")].map(|(at, words)| {
            div().id(words).px(px(14.)).py(px(7.)).rounded_full().cursor_pointer().font_weight(FontWeight::SEMIBOLD).text_size(px(13.)).when(at == tab, |this| this.bg(colors.chosen).text_color(colors.accent)).hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, words, colors.ink).aria_selected(at == tab).child(words)
                .on_click(cx.listener(move |this, _, _, cx| this.show_shared(at, false, cx)))
        }));
        let empty = all.is_empty() && !self.busy;
        let list = match tab {
            0 => div().flex().flex_wrap().gap(px(4.)).children(all.iter().map(|message| {
                let (still, token) = { let core = self.core.read(cx); let shown = core.media.of(&message.id); (shown.and_then(|shown| shown.stills.values().next().cloned()), shown.and_then(|shown| shown.parts.first()).map_or(0, |part| part.0)) };
                let (one, video) = (message.clone(), message.kind == crate::data::Kind::Video);
                div().id(gpui::ElementId::Name(format!("tile-{}", message.id).into())).relative().size(px(96.)).rounded(px(6.)).overflow_hidden().bg(colors.field).cursor_pointer().hover(|s| s.opacity(0.85)).reach_picture(message.kind.words(), colors.ink)
                    .when_some(still, |this, still| this.child(crate::sharp::filling(still.file, px(96.), px(96.)).size_full().rounded(px(6.)).object_fit(ObjectFit::Cover)))
                    .when(video, |this| this.child(div().absolute().left(px(6.)).bottom(px(6.)).child(icon("play", px(18.), gpui::white()))))
                    .on_click(cx.listener(move |this, _, window, cx| this.room.update(cx, |room, cx| room.open(&one, token, window, cx))))
            })),
            1 => div().children(all.iter().map(|message| {
                let (name, size, token) = { let core = self.core.read(cx); let shown = core.media.of(&message.id); let part = shown.and_then(|shown| shown.parts.first());
                    (part.map(|part| part.1.clone()).filter(|name| !name.is_empty()).unwrap_or_else(|| message.kind.words().into()), shown.map_or(0, |shown| shown.size), part.map_or(0, |part| part.0)) };
                let one = message.clone();
                div().id(gpui::ElementId::Name(format!("shared-{}", message.id).into())).h(px(56.)).px(px(8.)).gap(px(12.)).flex().items_center().rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover))
                    .reach(gpui::Role::Button, name.clone(), colors.ink).child(div().size(px(36.)).flex_none().rounded(px(8.)).bg(colors.button).flex().items_center().justify_center().child(icon("file", px(18.), colors.ink)))
                    .child(div().flex_1().min_w_0().child(div().truncate().child(name)).child(div().text_size(px(13.)).text_color(colors.quiet).child(if size > 0 { crate::files::size_words(size) } else { divider(message.at, now_ms()) })))
                    .on_click(cx.listener(move |this, _, _, cx| this.room.update(cx, |room, cx| room.save(&one, token, cx))))
            })),
            _ => div().children(all.iter().map(|message| {
                let link = crate::data::links(&message.body).first().map(|at| message.body[at.clone()].to_owned()).unwrap_or_default();
                let shown = if link.is_empty() { message.short() } else { link.clone() };
                div().id(gpui::ElementId::Name(format!("link-{}", message.id).into())).h(px(56.)).px(px(8.)).gap(px(12.)).flex().items_center().rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover))
                    .reach(gpui::Role::Link, shown.clone(), colors.ink).child(div().size(px(36.)).flex_none().rounded(px(8.)).bg(colors.button).flex().items_center().justify_center().child(icon("link", px(18.), colors.ink)))
                    .child(div().flex_1().min_w_0().child(div().truncate().child(shown)).child(div().text_size(px(13.)).text_color(colors.quiet).child(divider(message.at, now_ms()))))
                    .on_click(move |_, _, cx| if !link.is_empty() { cx.open_url(&link) })
            })),
        };
        div().flex_1().min_h_0().flex().flex_col().child(tabs).child(div().id("shared").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll("shared")).follow(&self.scroll("shared")).px(px(12.)).pb(px(12.)).child(list)
            .when(empty, |this| this.child(div().py(px(32.)).text_center().text_color(colors.quiet).child(["No media yet", "No files yet", "No links yet"][tab.clamp(0, 2) as usize])))
            .when(self.busy, |this| this.child(div().py(px(16.)).flex().justify_center().child(dots("shared", colors.quiet, 7.))))
            .when(self.cursor.is_some() && !self.busy, |this| this.child(div().pt(px(12.)).flex().justify_center().child(wide("more", "See more", colors.button, colors.ink).on_click(cx.listener(move |this, _, _, cx| this.show_shared(tab, true, cx)))))))
            .into_any_element()
    }
}

impl Render for Details {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        if self.core.update(cx, |core, _| std::mem::take(&mut core.to_themes)) { self.show_themes(cx); }
        let info = self.room.read(cx).info.clone();
        let panel = div().size_full().flex().flex_col().rounded(px(12.)).overflow_hidden().bg(colors.panel).text_color(colors.ink);
        let Some(info) = info else { return panel };
        // A page comes from the right, and the first one back from the left. The tabs of a page only change.
        if (self.showed == Page::Main) != (self.page == Page::Main) {
            self.side = if self.page == Page::Main { -16. } else { 16. };
            self.turned += 1;
        }
        self.showed = self.page;
        let (turned, side) = (self.turned, self.side);
        // The first page comes with the panel itself.
        let turns = move |page: gpui::Div| if turned == 0 { page.into_any_element() } else { page.comes(("details-page", turned), QUICK, side, 0.).into_any_element() };
        let title = match self.page { Page::Main => { let main = self.main(&info, window, cx); return panel.child(turns(div().size_full().flex().flex_col().child(main))) }, Page::Search => "Search", Page::Themes => "Change theme", Page::Names => "Nicknames", Page::Pins => "Pinned messages", Page::Shared(_) => "Media, files and links" };
        let body = match self.page {
            Page::Themes => self.themes(&info, cx),
            Page::Names => self.names(&info, cx),
            Page::Shared(tab) => self.shared(tab, window, cx),
            Page::Pins => { let pins = self.room.read(cx).pins.clone(); div().id("pins").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll("pins")).follow(&self.scroll("pins")).p(px(6.)).children(pins.into_iter().map(|(id, who, text)| {
                div().id(gpui::ElementId::Name(format!("pinned-{id}").into())).px(px(10.)).py(px(8.)).rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, format!("{who}: {text}"), colors.ink).child(div().text_size(px(13.)).text_color(colors.quiet).child(who)).child(div().line_clamp(3).child(text))
                    .on_click(cx.listener(move |this, _, _, cx| this.room.update(cx, |room, cx| room.jump(id.clone(), cx))))
            })).into_any_element() }
            _ => {
                self.field.update(cx, |field, _| field.colors(colors.ink, colors.quiet, colors.accent));
                let (found, words) = (self.found.clone(), self.field.read(cx).text().trim().to_owned());
                div().flex_1().min_h_0().flex().flex_col().child(div().flex_none().mx(px(12.)).mb(px(8.)).h(px(36.)).px(px(12.)).gap(px(8.)).flex().items_center().rounded_full().bg(colors.field).child(icon("search", px(18.), colors.quiet)).child(self.field.clone()))
                    .child(div().id("found").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll("found")).follow(&self.scroll("found")).px(px(6.)).children(found.iter().map(|message| self.message_row(message, cx)))
                        .when(found.is_empty() && !words.is_empty() && !self.busy, |this| this.child(div().p(px(16.)).text_center().text_color(colors.quiet).child("Nothing found on this computer")))).into_any_element()
            }
        };
        panel.child(turns(div().size_full().flex().flex_col().child(div().flex_none().h(px(60.)).px(px(12.)).gap(px(8.)).flex().items_center().child(round("back", "chevron-left", 34., colors.ink, None, "Back").on_click(cx.listener(|this, _, _, cx| { this.page = Page::Main; cx.notify(); }))).child(heading(title, px(17.)))).child(body)))
    }
}
