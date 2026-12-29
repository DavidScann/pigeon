//! The window: the rail, the list of chats, the open chat and its panel beside each other.

use crate::{
    chats::{Chats, Jump, go}, columns::{self, Column, Drag}, core::{Core, List, News, Stage}, details::Details, brand::Mark, frame::Frame, icons::icon, look::palette, motion::{CALM, Comes, QUICK, eased}, over::{self, Front, Over, item}, parts::{Paint, dots, heading, paint, person_face, tip, wide},
    pin::PinPage, room::Room, settings::Settings,
};
use crate::reach::Reach;
use crate::scale::{self, px};
use gpui::{
    Anchor, AnimationExt, AnyElement, ClickEvent, Context, Entity, FocusHandle, Focusable, FontWeight, Subscription, Task, Window, WindowAppearance, actions, div, prelude::*, };

use std::time::Duration;

actions!(pigeon, [Find, Write, NextChat, PreviousChat, NextKey, PreviousKey, Larger, Smaller, Usual, Close, Preferences, Quit]);

pub struct Shell {
    pub core: Entity<Core>,
    chats: Entity<Chats>,
    room: Option<Entity<Room>>,
    details: Option<Entity<Details>>,
    over: Entity<Over>,
    focus: FocusHandle,
    mark: Entity<Mark>,
    /// The page for the PIN, while it is asked for.
    pin: Option<Entity<PinPage>>,
    /// A message to go to once its chat is open.
    aim: Option<(String, String)>,
    /// Whether the open chat was looked at when the window was last drawn.
    watched: bool,
    title: String,
    /// Whose chats are shown.
    account: std::sync::Arc<str>,
    framing: Task<()>,
    /// The column whose edge is held.
    pub drag: Option<Drag>,
    glide: crate::glide::Glide,
    _subs: Vec<Subscription>,
}

/// Whether the chat's information has no room beside the chat, and takes its place instead.
pub fn narrow(window: &Window) -> bool { window.viewport_size().width < px(820.) }

/// Whether the chat list shows only pictures: as chosen, or for want of room.
pub fn folds(chosen: bool, window: &Window) -> bool { chosen || scale::room(window).0 < 600. }

impl Focusable for Shell { fn focus_handle(&self, _: &gpui::App) -> FocusHandle { self.focus.clone() } }

impl Shell {
    pub fn new(core: Entity<Core>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.set_global(Paint(palette(true)));
        let over = cx.new(Over::new);
        cx.set_global(Front(over.clone()));
        let chats = cx.new(|cx| Chats::new(&core, window, cx));
        let subs = vec![
            cx.observe(&core, |_, _, cx| cx.notify()),
            cx.subscribe_in(&core, window, |this, _, news, window, cx| if matches!(news, News::Open) { this.opened(window, cx) }),
            cx.subscribe(&chats, |this, _, jump: &Jump, cx| {
                if let Some(room) = this.room.clone().filter(|room| room.read(cx).spot.id == jump.0) { return go(&room, jump.1.clone(), cx); }
                this.aim = Some((jump.0.clone(), jump.1.clone()));
                this.core.update(cx, |core, cx| core.show_thread(&jump.0, cx));
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                let front = window.is_window_active();
                this.core.update(cx, |core, cx| { core.in_front = front; core.tell_presence(cx); if front && !core.online() { core.hurry(cx); } });
                if front && let Some(room) = &this.room { room.update(cx, |room, cx| room.noticed(cx)); }
            }),
            cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
            // Keys always go somewhere, or the shortcuts would be dead after a search was left.
            cx.on_focus_lost(window, |this, window, cx| {
                // A chat that was just opened has them already, though it is not drawn yet.
                let coming = !this.core.read(cx).covered && this.room.as_ref().is_some_and(|room| window.focused(cx) == Some(room.focus_handle(cx)));
                if !coming { window.focus(&this.focus, cx); }
            }),
            cx.observe_window_bounds(window, |this, window, cx| {
                if this.core.read(cx).demo { return; }
                let frame = Frame::of(window);
                // Written once it stands still.
                this.framing = cx.background_executor().spawn({ let wait = cx.background_executor().timer(Duration::from_millis(400)); async move { wait.await; frame.keep(); } });
            }),
        ];
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut shell = Self { core, chats, room: None, details: None, over, focus, mark: cx.new(|_| Mark::new(88., true)), pin: None, aim: None, watched: true, title: String::new(), account: "".into(), framing: Task::ready(()), drag: None, glide: Default::default(), _subs: subs };
        // The window was closed over this chat while the app went on.
        if shell.core.read(cx).open.is_some() { shell.opened(window, cx); }
        shell
    }

    fn opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (spot, account) = { let core = self.core.read(cx); (core.open.clone(), core.place.account.clone()) };
        let before = std::mem::replace(&mut self.account, account.clone());
        // What lies over the window, such as a message to be forwarded, belongs to the account before.
        if !before.is_empty() && before != account {
            self.aim = None;
            over::close_all(window, cx);
            self.chats.update(cx, |chats, cx| chats.search_nothing(window, cx));
        }
        self.details = None;
        self.core.update(cx, |core, _| core.covered = false);
        self.room = spot.map(|spot| cx.new(|cx| Room::new(&self.core, spot, window, cx)));
        match &self.room {
            Some(room) => {
                let focus = room.focus_handle(cx);
                window.focus(&focus, cx);
                if let Some((_, message)) = self.aim.take().filter(|aim| aim.0 == room.read(cx).spot.id) { go(room, message, cx); }
            }
            None => window.focus(&self.focus.clone(), cx),
        }
        cx.notify();
    }

    fn zoom(&mut self, larger: Option<bool>, cx: &mut Context<Self>) {
        self.core.update(cx, |core, cx| { core.zoom(larger, cx); core.say(format!("{}%", scale::percent()), cx); });
    }

    fn rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let (list, requests, me, account, folded) = { let core = self.core.read(cx); (core.list, core.requests, core.me.clone(), core.place.account.to_string(), core.keep.saved.folded) };
        let place = |id: &'static str, name: &'static str, to: List, count: usize| {
            let on = list == to || to == List::Requests && list == List::Spam;
            div().id(id).relative().w(px(44.)).h(px(44.)).flex().items_center().justify_center().rounded(px(8.)).cursor_pointer().reach(gpui::Role::Button, id, colors.ink).when(on, |this| this.bg(colors.chosen)).when(!on, |this| this.hover(|s| s.bg(colors.hover)))
                .child(icon(name, px(22.), if on { colors.ink } else { colors.quiet })).tooltip(tip(id))
                .when(count > 0, |this| this.child(div().absolute().top(px(3.)).right(px(3.)).min_w(px(16.)).h(px(16.)).px(px(4.)).rounded_full().bg(gpui::rgb(0xe41e3f)).text_color(gpui::white()).text_size(px(10.)).line_height(px(16.)).text_center().font_weight(FontWeight::BOLD).child(count.to_string())))
                .on_click(cx.listener(move |this, _, _, cx| this.core.update(cx, |core, cx| core.show_list(to, cx))))
        };
        div().flex_none().w(px(60.)).h_full().py(px(4.)).flex().flex_col().items_center().justify_between()
            .child(div().flex().flex_col().gap(px(6.)).child(place("Chats", "chats", List::Chats, 0)).child(place("Message requests", "requests", List::Requests, requests)).child(place("Archived chats", "archive", List::Archived, 0))
                .when(matches!(list, List::Requests | List::Spam), |this| this.child(place("Spam", "triangle-alert", List::Spam, 0))))
            .child(div().flex().flex_col().items_center().gap(px(12.))
                .child(div().id("me").cursor_pointer().rounded_full().reach_picture("Settings and more", colors.ink).hover(|s| s.opacity(0.85)).tooltip(tip("Settings and more")).child(person_face(&self.core, &account, &me, 32., cx))
                    .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                        let (one, two) = (this.core.clone(), this.core.clone());
                        let mut items = vec![
                            item("settings", "Preferences", move |window, cx| Settings::open(&one, window, cx)),
                            item("triangle-alert", "Spam", move |_, cx| two.update(cx, |core, cx| core.show_list(List::Spam, cx))),
                            item("external-link", "Source code", |_, cx| cx.open_url("https://github.com/DavidScann/pigeon")),
                        ];
                        items.extend(accounts(&this.core, cx));
                        over::menu(items, event.position(), Anchor::BottomLeft, window, cx);
                    })))
                .child(crate::parts::round("fold", "panel-left", 36., colors.ink, Some(colors.button), if folded { "Show chat list" } else { "Hide chat list" })
                    .on_click(cx.listener(|this, _, _, cx| this.core.update(cx, |core, cx| { core.keep.change(|saved| saved.folded = !saved.folded); cx.notify(); })))))
    }

    /// What came while something lay over the chat is seen once that is gone.
    fn look(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.watched, self.core.read(cx).watched());
        if self.watched && !before && let Some(room) = &self.room { room.update(cx, |room, cx| room.noticed(cx)); }
    }

    fn inside(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let (wide, _) = scale::room(window);
        let (folded, details) = { let saved = &self.core.read(cx).keep.saved; (folds(saved.folded, window), saved.details) };
        let small = narrow(window);
        let beside = details && self.room.is_some() && !small;
        let instead = small && self.room.is_some() && self.core.read(cx).covered;
        self.core.update(cx, |core, _| core.under = instead);
        if !beside && !instead { self.details = None; } else if self.details.is_none() && let Some(room) = &self.room { self.details = Some(cx.new(|cx| Details::new(room, window, cx))); }
        let (list, side) = { let saved = &self.core.read(cx).keep.saved; columns::widths(wide, folded, beside, saved.list, saved.side) };
        // Too small a window folds the list whatever one drags.
        let edge = (!folds(false, window)).then(|| self.edge(Column::List, list, side, wide, cx));
        let side_edge = beside.then(|| self.edge(Column::Side, list, side, wide, cx));
        if let Some(room) = &self.room { room.update(cx, |room, _| room.pane = columns::chat(wide, list, side)); }
        let empty = || div().size_full().rounded(px(12.)).bg(colors.panel).flex().flex_col().items_center().justify_center().gap(px(10.)).text_color(colors.quiet)
            .child(icon("chats", px(48.), colors.quiet)).child(heading("No chat selected", px(18.)).text_color(colors.ink)).child("Select a chat or start a new one.");
        div().size_full().p(px(12.)).pl(px(4.)).flex().gap(px(4.)).child(self.rail(cx))
            .child(div().flex_1().min_w_0().flex().gap(px(12.))
                .child(div().relative().w(px(list)).flex_none().h_full().child(self.chats.clone()).children(edge))
                .child(div().flex_1().min_w_0().h_full().map(|this| match (&self.room, &self.details) {
                    (Some(_), Some(details)) if instead => this.child(div().size_full().child(details.clone()).comes("details-instead", CALM, 24., 0.)),
                    // Only its light changes: a chat that also moved would tire whoever goes through many.
                    (Some(room), _) => this.child(div().size_full().child(room.clone()).with_animation(("room", room.entity_id()), eased(QUICK), |this, part| this.opacity(part))),
                    (None, _) => this.child(empty()),
                }))
                .when_some(self.details.clone().filter(|_| beside), |this, details| this.child(div().w(px(side)).flex_none().h_full().child(details).children(side_edge).comes("details-beside", CALM, 24., 0.))))
            .into_any_element()
    }

    fn welcome(&mut self, stage: Stage, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let center = div().size_full().flex().flex_col().items_center().justify_center().gap(px(14.)).text_color(colors.ink);
        if stage == Stage::Opening { return center.child(dots("opening", colors.quiet, 9.)).into_any_element(); }
        let quiet = |words: &'static str| div().max_w(px(430.)).text_center().text_size(px(13.)).text_color(colors.quiet).child(words);
        center.child(self.mark.clone())
            .child(div().text_color(colors.quiet).child("As light as an avian messenger. Get it?"))
            .child(div().pt(px(12.)).map(|this| if stage == Stage::SigningIn {
                this.flex().flex_col().items_center().gap(px(14.)).child(dots("signing-in", colors.quiet, 8.)).child(quiet("Continue in the Facebook window."))
            } else {
                let known = self.core.read(cx).accounts.all.clone();
                this.flex().flex_col().items_center().gap(px(10.))
                    .child(wide("log-in", "Log in with Facebook", colors.fill, gpui::white()).h(px(44.)).px(px(28.)).on_click(cx.listener(|this, _, _, cx| this.core.update(cx, |core, cx| core.sign_in(cx)))))
                    // The login of one could not be read. The others are still here.
                    .children(known.into_iter().map(|one| wide(gpui::SharedString::from(format!("as-{}", one.id)), format!("Continue as {}", one.shown()), colors.button, colors.ink)
                        .on_click(cx.listener(move |this, _, _, cx| this.core.update(cx, |core, cx| core.turn_to(&one.id, cx))))))
            }))
            .child(quiet("You’ll log in on Facebook. Pigeon never sees your password."))
            .into_any_element()
    }
}

/// The accounts of this computer at the foot of the menu, the open one last, where the menu was opened from.
fn accounts(core: &Entity<Core>, cx: &mut Context<Shell>) -> Vec<over::Item> {
    let (others, me, account, can) = { let core = core.read(cx); (core.accounts.others().cloned().collect::<Vec<_>>(), core.me.clone(), core.place.account.to_string(), core.can_turn()) };
    let own = core.update(cx, |core, cx| core.face(&[&format!("c:{account}")], cx));
    let add = core.clone();
    std::iter::once(item("plus", "Add account", move |_, cx| add.update(cx, |core, cx| core.sign_in(cx))).off(!can).after_line())
        .chain(others.into_iter().map(|one| {
            let core = core.clone();
            over::person(crate::shelf::face_of(&one.id), one.shown().to_owned(), move |_, cx| core.update(cx, |core, cx| core.turn_to(&one.id, cx))).off(!can)
        }))
        .chain([over::person(own, me, |_, _| {}).on()]).collect()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::sharp::begins(window, cx);
        let (stage, dark, toast, title) = { let core = self.core.read(cx); (core.stage, core.keep.saved.dark, core.toast.clone(), {
            let unread = core.chats.iter().filter(|chat| chat.unread && core.list == List::Chats && !core.is_muted(&chat.id)).count();
            if unread > 0 { format!("({unread}) Pigeon") } else { "Pigeon".to_owned() } }) };
        if title != self.title { window.set_window_title(&title); self.title = title; }
        let dark = dark.unwrap_or(matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark));
        let colors = palette(dark);
        if paint(cx) != colors { cx.set_global(Paint(colors)); cx.refresh_windows(); }
        let asking = stage == Stage::Inside && self.core.read(cx).asking.is_some();
        if asking && self.pin.is_none() {
            let page = cx.new(|cx| PinPage::new(&self.core, cx));
            let focus = page.focus_handle(cx);
            window.focus(&focus, cx);
            self.pin = Some(page);
        } else if !asking && self.pin.take().is_some() {
            let focus = self.room.as_ref().map_or(self.focus.clone(), |room| room.focus_handle(cx));
            window.focus(&focus, cx);
        }
        let body = if let Some(page) = &self.pin { page.clone().into_any_element() } else if stage == Stage::Inside { self.inside(window, cx) } else { self.welcome(stage, cx) };
        self.look(cx);
        div().relative().size_full().flex().flex_col().bg(colors.window).text_color(colors.ink).text_size(px(15.)).line_height(px(20.)).font(crate::letters::font()).track_focus(&self.focus).key_context("Pigeon")
            .on_action(cx.listener(|this, _: &Find, window, cx| this.chats.update(cx, |chats, cx| chats.search(window, cx))))
            .on_action(cx.listener(|this, _: &Write, window, cx| if this.core.read(cx).stage == Stage::Inside { crate::people::People::open(&this.core, crate::people::Aim::Chat, "", window, cx) }))
            .on_action(cx.listener(|this, _: &Preferences, window, cx| if this.core.read(cx).stage == Stage::Inside { Settings::open(&this.core, window, cx) }))
            .on_action(cx.listener(|this, _: &NextChat, _, cx| this.core.update(cx, |core, cx| core.step(1, cx))))
            .on_action(cx.listener(|this, _: &PreviousChat, _, cx| this.core.update(cx, |core, cx| core.step(-1, cx))))
            .on_action(cx.listener(|this, _: &Larger, _, cx| this.zoom(Some(true), cx)))
            .on_action(cx.listener(|this, _: &Smaller, _, cx| this.zoom(Some(false), cx)))
            .on_action(cx.listener(|this, _: &Usual, _, cx| this.zoom(None, cx)))
            // The message box had nothing to copy.
            .on_action(cx.listener(|this, _: &crate::input::Copy, _, cx| if let Some(room) = &this.room { room.read(cx).selected().inspect(|text| cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()))); }))
            // To the message box, as typing goes there.
            .on_action(cx.listener(|this, paste: &crate::input::Paste, window, cx| if this.focus.is_focused(window) && let Some(room) = &this.room {
                let field = room.read(cx).field.clone();
                let focus = field.focus_handle(cx);
                window.focus(&focus, cx);
                field.update(cx, |field, cx| field.paste(paste, window, cx));
            }))
            .on_action(|_: &NextKey, window, cx| over::turn(false, window, cx))
            .on_action(|_: &PreviousKey, window, cx| over::turn(true, window, cx))
            .on_action(|_: &Close, window, cx| { over::close(window, cx); })
            // Typing goes to the message box, wherever one clicked last.
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let keys = &event.keystroke.modifiers;
                // Control and a number: the first nine chats.
                if keys.secondary(cx) && let Ok(at @ 1..=9) = event.keystroke.key.parse::<usize>() { cx.stop_propagation(); return this.core.update(cx, |core, cx| core.show_at(at - 1, cx)); }
                let (Some(room), Some(typed)) = (&this.room, &event.keystroke.key_char) else { return };
                if !this.focus.is_focused(window) || keys.control || keys.platform || keys.alt || typed.chars().any(char::is_control) { return; }
                let field = room.read(cx).field.clone();
                let focus = field.focus_handle(cx);
                window.focus(&focus, cx);
                field.update(cx, |field, cx| field.insert(typed, window, cx));
                cx.stop_propagation();
            }))
            .child(self.glide.hears()).children(crate::frame::bar("Pigeon", colors.quiet, window)).child(div().flex_1().min_h_0().child(body))
            .children(self.drag.is_some().then(|| self.dragging(cx)))
            .child(self.over.clone())
            .children(crate::call::ringing(&self.core, cx))
            .when_some(toast, |this, words| this.child(div().absolute().bottom(px(84.)).left_0().w_full().flex().justify_center()
                .child(div().max_w(px(520.)).px(px(16.)).py(px(10.)).rounded(px(10.)).bg(colors.ink).text_color(colors.panel).shadow_lg().child(words).comes("toast", CALM, 0., 12.))))
    }
}
