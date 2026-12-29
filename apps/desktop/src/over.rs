//! What lies over the window: menus and pickers beside what was clicked, questions before something that
//! cannot be undone, whole pages like the settings, and one picture shown large.

use crate::{icons::icon, input::TextBox, motion::{CALM, Comes, LEAVES, QUICK, eased}, parts::{face, heading, paint, wide}, look::faded};
use crate::reach::Reach;
use crate::scale::px;
use gpui::{
    Anchor, AnimationExt, AnyView, App, Context, Entity, FocusHandle, Focusable, Global, Pixels, Point, SharedString, Window, anchored, deferred, div, point, prelude::*, };
use std::{rc::Rc, sync::atomic::{AtomicUsize, Ordering}, time::Instant};

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone)]
pub struct Popup { at: Point<Pixels>, anchor: Anchor, view: AnyView, turn: usize, back: Option<FocusHandle> }

pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
    pub danger: bool,
    /// A line to be typed, such as a name.
    pub field: Option<Entity<TextBox>>,
    pub act: Box<dyn Fn(String, &mut Window, &mut App)>,
}

/// What is open, one thing of each kind.
#[derive(Clone, Default)]
struct Open { popup: Option<Popup>, question: Option<Rc<Question>>, page: Option<AnyView> }

pub struct Over {
    /// Of the page, the question and the menu. Each has the keys while it is on top, unless a field in it does. Else
    /// they would reach the message box.
    keys: [FocusHandle; 3],
    open: Open,
    /// What was closed a moment ago and still fades.
    gone: Option<(Open, Instant)>,
    /// Where one typed before.
    before: Option<FocusHandle>,
}

impl Over {
    pub fn new(cx: &mut Context<Self>) -> Self { Self { keys: [cx.focus_handle(), cx.focus_handle(), cx.focus_handle()], open: Open::default(), gone: None, before: None } }

    /// The keys of what lies on top.
    fn top(&self) -> Option<FocusHandle> {
        let at = if self.open.popup.is_some() { 2 } else if self.open.question.is_some() { 1 } else if self.open.page.is_some() { 0 } else { return None };
        Some(self.keys[at].clone())
    }

    fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = window.focused(cx);
        if self.before.is_none() { self.before = before; }
        if let Some(top) = self.top() { window.focus(&top, cx); }
        cx.notify();
    }
}

pub struct Front(pub Entity<Over>);
impl Global for Front {}

/// For a change of what is open.
fn front(cx: &App) -> Entity<Over> {
    DEPTH.fetch_add(1, Ordering::Relaxed);
    cx.global::<Front>().0.clone()
}

pub fn popup(view: impl Into<AnyView>, at: Point<Pixels>, anchor: Anchor, window: &mut Window, cx: &mut App) {
    let view = view.into();
    front(cx).update(cx, |over, cx| {
        // In a page, what had the keys gets them back.
        let back = window.focused(cx).filter(|_| over.open.popup.is_none() && over.top().is_some());
        over.open.popup = Some(Popup { at, anchor, view, turn: depth(), back });
        over.take_keys(window, cx);
    });
}

pub fn page(view: impl Into<AnyView>, window: &mut Window, cx: &mut App) {
    let view = view.into();
    front(cx).update(cx, |over, cx| { over.open.popup = None; over.open.page = Some(view); over.take_keys(window, cx); });
}

pub fn ask(question: Question, window: &mut Window, cx: &mut App) {
    let field = question.field.as_ref().map(|field| field.focus_handle(cx));
    front(cx).update(cx, |over, cx| { over.open.popup = None; over.open.question = Some(Rc::new(question)); over.take_keys(window, cx); });
    if let Some(field) = field { window.focus(&field, cx); }
}

/// Rises with everything that opens or closes over the window.
static DEPTH: AtomicUsize = AtomicUsize::new(0);

pub fn depth() -> usize { DEPTH.load(Ordering::Relaxed) }

/// Closes the topmost thing. False when there was none.
pub fn close(window: &mut Window, cx: &mut App) -> bool {
    let (closed, back) = front(cx).update(cx, |over, cx| {
        let mut gone = Open::default();
        gone.popup = over.open.popup.take();
        if gone.popup.is_none() { gone.question = over.open.question.take(); }
        if gone.popup.is_none() && gone.question.is_none() { gone.page = over.open.page.take(); }
        let back = gone.popup.as_ref().and_then(|popup| popup.back.clone());
        let closed = gone.popup.is_some() || gone.question.is_some() || gone.page.is_some();
        if closed && !cx.reduce_motion() { over.gone = Some((gone, Instant::now())); }
        cx.notify();
        (closed, back.or_else(|| over.top()).or_else(|| over.before.take()))
    });
    if closed && let Some(back) = back { window.focus(&back, cx); }
    closed
}

/// Closes everything, for another account.
pub fn close_all(window: &mut Window, cx: &mut App) { while close(window, cx) {} }

/// To the next control with Tab, or the one before. What lies on top keeps the keys to itself.
pub fn turn(back: bool, window: &mut Window, cx: &mut App) {
    let step = |window: &mut Window, cx: &mut App| if back { window.focus_prev(cx) } else { window.focus_next(cx) };
    let Some(top) = cx.global::<Front>().0.read(cx).top() else { return step(window, cx) };
    for _ in 0..2_000 {
        step(window, cx);
        if window.focused(cx).is_some_and(|now| now != top && top.contains(&now, window)) { return; }
    }
    window.focus(&top, cx);
}

fn answer(window: &mut Window, cx: &mut App) {
    let Some(question) = cx.global::<Front>().0.read(cx).open.question.clone() else { return };
    let words = question.field.as_ref().map(|field| field.read(cx).text().trim().to_owned()).unwrap_or_default();
    close(window, cx);
    (question.act)(words, window, cx);
}

/// Enter in the line of a question.
pub fn agree(window: &mut Window, cx: &mut App) { answer(window, cx); }

impl Render for Over {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let size = window.viewport_size();
        let left = self.gone.as_ref().map_or(0., |gone| 1. - gone.1.elapsed().as_secs_f32() / LEAVES.as_secs_f32());
        if left <= 0. { self.gone = None; } else { window.request_animation_frame(); }
        let gone = self.gone.as_ref().map(|gone| gone.0.clone()).unwrap_or_default();
        // What fades takes no more clicks, neither for itself nor from what is under its shade.
        let cover = |fades: bool| fades.then(|| div().absolute().top_0().left_0().size_full().occlude());
        let shade = |fades: bool| div().absolute().top_0().left_0().size_full().bg(gpui::black().opacity(0.55)).flex().items_center().justify_center().when(!fades, |this| this.occlude());
        let layer = |fades: bool| div().absolute().top_0().left_0().size_full().when(fades, |this| this.opacity(left));
        let [page_keys, question_keys, popup_keys] = self.keys.clone();
        let some = self.open.page.is_some() || self.open.question.is_some() || self.open.popup.is_some() || self.gone.is_some();
        div().absolute().top_0().left_0().when(some, |this| this.size_full())
            .when_some(self.open.page.clone().map(|page| (page, false)).or(gone.page.map(|page| (page, true))), |this, (page, fades)| {
                this.child(layer(fades).track_focus(&page_keys).child(shade(fades).id("page-shade").when(!fades, |this| this.on_click(|_, window, cx| { close(window, cx); }))
                    .child(div().id("page").role(gpui::Role::Dialog).occlude().on_click(|_, _, cx| cx.stop_propagation()).max_w(size.width - px(32.)).max_h(size.height - px(32.)).flex().child(page).children(cover(fades)).comes("page-in", CALM, 0., 14.))
                    .with_animation("page-shade-in", eased(QUICK), |this, part| this.opacity(part))))
            })
            .when_some(self.open.question.clone().map(|question| (question, false)).or(gone.question.map(|question| (question, true))), |this, (question, fades)| {
                let ground = if question.danger { gpui::rgb(0xd0353f) } else { gpui::rgb(0x0064e0) };
                let sure = !question.danger;
                this.child(layer(fades).track_focus(&question_keys)
                    // Enter takes the main button, but never one that destroys something.
                    .on_key_down({ let keys = question_keys.clone(); move |event, window, cx| if sure && event.keystroke.key == "enter" && keys.is_focused(window) { cx.stop_propagation(); answer(window, cx); } })
                    .child(shade(fades).child(
                    div().id("question").role(gpui::Role::AlertDialog).aria_label(question.title.clone()).w(px(420.)).p(px(20.)).rounded(px(16.)).bg(colors.popup).text_color(colors.ink).shadow_lg().flex().flex_col().gap(px(12.))
                        .child(heading(question.title.clone(), px(18.)))
                        .when(!question.text.is_empty(), |this| this.child(div().text_color(colors.quiet).child(question.text.clone())))
                        .when_some(question.field.clone(), |this, field| this.child(div().px(px(12.)).py(px(8.)).rounded(px(8.)).bg(colors.field).child(field)))
                        .child(div().flex().justify_end().gap(px(8.)).pt(px(4.))
                            .child(wide("cancel", "Cancel", colors.button, colors.ink).on_click(|_, window, cx| { close(window, cx); }))
                            .child(wide("agree", question.button, ground, gpui::white()).on_click(|_, window, cx| answer(window, cx))))
                        .children(cover(fades))
                        .comes("question-in", CALM, 0., 14.))
                    .with_animation("question-shade", eased(QUICK), |this, part| this.opacity(part))))
            })
            .when_some(self.open.popup.clone().map(|popup| (popup, false)).or(gone.popup.map(|popup| (popup, true))), |this, (Popup { at, anchor, view, turn: count, .. }, fades)| {
                this.when(!fades, |this| this.child(div().absolute().top_0().left_0().size_full().occlude()
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| { close(window, cx); })
                    .on_mouse_down(gpui::MouseButton::Right, |_, window, cx| { close(window, cx); })
                    .on_scroll(|_, window, cx| { close(window, cx); })))
                    .child(deferred(anchored().anchor(anchor).position(at).snap_to_window_with_margin(px(8.))
                        // Drawn after the rest of the window, so it does not take over how the window writes.
                        .child(div().track_focus(&popup_keys)
                            .on_key_down(|event, window, cx| match event.keystroke.key.as_str() { "down" => turn(false, window, cx), "up" => turn(true, window, cx), _ => {} })
                            .when(fades, |this| this.opacity(left)).text_size(px(15.)).line_height(px(20.)).font(crate::letters::font())
                            .child(div().occlude().flex().flex_col().max_h(size.height - px(16.)).overflow_hidden().rounded(px(12.)).bg(colors.popup).text_color(colors.ink).border_1().border_color(colors.line).shadow_lg().child(view).children(cover(fades))
                            .comes(("popup", count), QUICK, 0., if matches!(anchor, Anchor::BottomLeft | Anchor::BottomRight) { 8. } else { -8. })))).with_priority(3))
            })
    }
}

/// One line of a menu.
pub struct Item { icon: &'static str, words: SharedString, danger: bool, off: bool, act: Act, face: Option<Option<std::path::PathBuf>>, on: bool, line: bool }

pub fn item(icon: &'static str, words: impl Into<SharedString>, act: impl Fn(&mut Window, &mut App) + 'static) -> Item {
    Item { icon, words: words.into(), danger: false, off: false, act: Rc::new(act), face: None, on: false, line: false }
}

/// A line for a person, with their picture.
pub fn person(face: Option<std::path::PathBuf>, name: impl Into<SharedString>, act: impl Fn(&mut Window, &mut App) + 'static) -> Item {
    Item { face: Some(face), ..item("circle-user-round", name, act) }
}

impl Item {
    pub fn danger(mut self) -> Self { self.danger = true; self }
    /// Shown, but it cannot be chosen now.
    pub fn off(mut self, off: bool) -> Self { self.off = off; self }
    /// The one that is chosen now, with a tick.
    pub fn on(mut self) -> Self { self.on = true; self }
    /// Begins another part of the menu.
    pub fn after_line(mut self) -> Self { self.line = true; self }
}

pub struct Menu { name: Option<SharedString>, items: Vec<Item> }

pub fn menu(items: Vec<Item>, at: Point<Pixels>, anchor: Anchor, window: &mut Window, cx: &mut App) {
    named_menu(None, items, at, anchor, window, cx);
}

/// A menu with the name of what it is about above it.
pub fn named_menu(name: Option<SharedString>, items: Vec<Item>, at: Point<Pixels>, anchor: Anchor, window: &mut Window, cx: &mut App) {
    let menu = cx.new(|_| Menu { name, items });
    popup(menu, at + point(px(0.), px(4.)), anchor, window, cx);
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        div().id("menu").role(gpui::Role::Menu).p(px(6.)).min_w(px(220.)).flex().flex_col()
            .children(self.name.clone().map(|name| heading(name, px(16.)).max_w(px(300.)).truncate().px(px(10.)).pt(px(6.)).pb(px(4.))))
            .children(self.items.iter().enumerate().map(|(at, item)| {
            let (act, ink) = (item.act.clone(), if item.danger { colors.danger } else { colors.ink });
            let line = div().id(at).h(px(38.)).px(px(10.)).gap(px(12.)).flex().items_center().rounded(px(8.)).text_color(ink)
                .map(|this| match &item.face { Some(file) => this.gap(px(10.)).pl(px(8.)).child(face(file.clone(), &item.words, 24.)), None => this.child(icon(item.icon, px(20.), faded(ink, 0.9))) })
                .child(div().flex_1().min_w_0().max_w(px(260.)).truncate().child(item.words.clone()))
                .when(item.on, |this| this.child(icon("check", px(18.), colors.accent)));
            let line = if item.off { line.role(gpui::Role::MenuItem).aria_label(format!("{}, unavailable", item.words)).opacity(0.4) } else {
                line.cursor_pointer().hover(|s| s.bg(colors.hover)).reach(gpui::Role::MenuItem, if item.on { format!("{}, selected", item.words).into() } else { item.words.clone() }, ink)
                    .on_click(move |_, window, cx| { close(window, cx); act(window, cx); })
            };
            div().flex().flex_col().when(item.line, |this| this.child(div().h(px(1.)).mx(px(10.)).my(px(6.)).bg(colors.line))).child(line)
        }))
    }
}
