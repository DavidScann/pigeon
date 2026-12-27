//! What lies over the window: menus and pickers beside what was clicked, questions before something that
//! cannot be undone, whole pages like the settings, and one picture shown large.

use crate::{icons::icon, input::TextBox, motion::{CALM, Comes, QUICK, eased}, parts::{heading, paint, wide}, look::faded};
use gpui::{
    Anchor, AnimationExt, AnyView, App, Context, Entity, FocusHandle, Focusable, Global, Pixels, Point, SharedString, Window, anchored, deferred, div, point, prelude::*, px,
};
use std::{rc::Rc, sync::atomic::{AtomicUsize, Ordering}};

type Act = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Popup { at: Point<Pixels>, anchor: Anchor, view: AnyView, turn: usize }

pub struct Question {
    pub title: String,
    pub text: String,
    pub button: &'static str,
    pub danger: bool,
    /// A line to be typed, such as a name.
    pub field: Option<Entity<TextBox>>,
    pub act: Box<dyn Fn(String, &mut Window, &mut App)>,
}

pub struct Over {
    /// Has the keys while something is open, unless that has a field of its own. Else they would reach the message box.
    focus: FocusHandle,
    popup: Option<Popup>,
    question: Option<Rc<Question>>,
    page: Option<AnyView>,
    /// Where one typed before.
    before: Option<FocusHandle>,
}

impl Over {
    pub fn new(cx: &mut Context<Self>) -> Self { Self { focus: cx.focus_handle(), popup: None, question: None, page: None, before: None } }

    fn take_keys(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let before = window.focused(cx);
        if self.before.is_none() { self.before = before; }
        window.focus(&self.focus, cx);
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
    front(cx).update(cx, |over, cx| { over.popup = Some(Popup { at, anchor, view, turn: depth() }); over.take_keys(window, cx); });
}

pub fn page(view: impl Into<AnyView>, window: &mut Window, cx: &mut App) {
    let view = view.into();
    front(cx).update(cx, |over, cx| { over.popup = None; over.page = Some(view); over.take_keys(window, cx); });
}

pub fn ask(question: Question, window: &mut Window, cx: &mut App) {
    let field = question.field.as_ref().map(|field| field.focus_handle(cx));
    front(cx).update(cx, |over, cx| { over.popup = None; over.question = Some(Rc::new(question)); over.take_keys(window, cx); });
    if let Some(field) = field { window.focus(&field, cx); }
}

/// Rises with everything that opens or closes over the window.
static DEPTH: AtomicUsize = AtomicUsize::new(0);

pub fn depth() -> usize { DEPTH.load(Ordering::Relaxed) }

/// Closes the topmost thing. False when there was none.
pub fn close(window: &mut Window, cx: &mut App) -> bool {
    let (closed, back) = front(cx).update(cx, |over, cx| {
        let closed = over.popup.take().is_some() || over.question.take().is_some() || over.page.take().is_some();
        cx.notify();
        let empty = over.popup.is_none() && over.question.is_none() && over.page.is_none();
        (closed, if empty { over.before.take() } else { Some(over.focus.clone()) })
    });
    if let Some(back) = back { window.focus(&back, cx); }
    closed
}

fn answer(window: &mut Window, cx: &mut App) {
    let Some(question) = front(cx).read(cx).question.clone() else { return };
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
        let shade = |dark: f32| div().absolute().top_0().left_0().size_full().occlude().bg(gpui::black().opacity(dark));
        div().track_focus(&self.focus).absolute().top_0().left_0().when(self.popup.is_some() || self.question.is_some() || self.page.is_some(), |this| this.size_full())
            .when_some(self.page.clone(), |this, page| {
                this.child(shade(0.55).flex().items_center().justify_center().id("page-shade").on_click(|_, window, cx| { close(window, cx); })
                    .child(div().id("page").occlude().on_click(|_, _, cx| cx.stop_propagation()).max_w(size.width - px(32.)).max_h(size.height - px(32.)).flex().child(page).comes("page-in", CALM, 0., 14.))
                    .with_animation("page-shade-in", eased(QUICK), |this, part| this.opacity(part)))
            })
            .when_some(self.question.clone(), |this, question| {
                let ground = if question.danger { gpui::rgb(0xd0353f) } else { gpui::rgb(0x0064e0) };
                this.child(shade(0.55).flex().items_center().justify_center().child(
                    div().w(px(420.)).p(px(20.)).rounded(px(16.)).bg(colors.popup).text_color(colors.ink).shadow_lg().flex().flex_col().gap(px(12.))
                        .child(heading(question.title.clone(), px(18.)))
                        .when(!question.text.is_empty(), |this| this.child(div().text_color(colors.quiet).child(question.text.clone())))
                        .when_some(question.field.clone(), |this, field| this.child(div().px(px(12.)).py(px(8.)).rounded(px(8.)).bg(colors.field).child(field)))
                        .child(div().flex().justify_end().gap(px(8.)).pt(px(4.))
                            .child(wide("cancel", "Cancel", colors.button, colors.ink).on_click(|_, window, cx| { close(window, cx); }))
                            .child(wide("agree", question.button, ground, gpui::white()).on_click(|_, window, cx| answer(window, cx))))
                        .comes("question-in", CALM, 0., 14.))
                    .with_animation("question-shade", eased(QUICK), |this, part| this.opacity(part)))
            })
            .when_some(self.popup.as_ref().map(|popup| (popup.at, popup.anchor, popup.view.clone(), popup.turn)), |this, (at, anchor, view, turn)| {
                this.child(div().absolute().top_0().left_0().size_full().occlude()
                    .on_mouse_down(gpui::MouseButton::Left, |_, window, cx| { close(window, cx); })
                    .on_mouse_down(gpui::MouseButton::Right, |_, window, cx| { close(window, cx); })
                    .on_scroll(|_, window, cx| { close(window, cx); }))
                    .child(deferred(anchored().anchor(anchor).position(at).snap_to_window_with_margin(px(8.))
                        // Drawn after the rest of the window, so it does not take over how the window writes.
                        .child(div().text_size(px(15.)).line_height(px(20.)).font(crate::letters::font()).occlude().rounded(px(12.)).bg(colors.popup).text_color(colors.ink).border_1().border_color(colors.line).shadow_lg().child(view)
                            .comes(("popup", turn), QUICK, 0., if matches!(anchor, Anchor::BottomLeft | Anchor::BottomRight) { 8. } else { -8. }))).with_priority(3))
            })
    }
}

/// One line of a menu.
pub struct Item { icon: &'static str, words: SharedString, danger: bool, act: Act }

pub fn item(icon: &'static str, words: impl Into<SharedString>, act: impl Fn(&mut Window, &mut App) + 'static) -> Item {
    Item { icon, words: words.into(), danger: false, act: Rc::new(act) }
}

impl Item { pub fn danger(mut self) -> Self { self.danger = true; self } }

pub struct Menu(Vec<Item>);

pub fn menu(items: Vec<Item>, at: Point<Pixels>, anchor: Anchor, window: &mut Window, cx: &mut App) {
    let menu = cx.new(|_| Menu(items));
    popup(menu, at + point(px(0.), px(4.)), anchor, window, cx);
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        div().p(px(6.)).min_w(px(220.)).flex().flex_col().children(self.0.iter().enumerate().map(|(at, item)| {
            let (act, ink) = (item.act.clone(), if item.danger { colors.danger } else { colors.ink });
            div().id(at).h(px(38.)).px(px(10.)).gap(px(12.)).flex().items_center().rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover))
                .role(gpui::Role::MenuItem).aria_label(item.words.clone())
                .text_color(ink).child(icon(item.icon, px(20.), faded(ink, 0.9))).child(item.words.clone())
                .on_click(move |_, window, cx| { close(window, cx); act(window, cx); })
        }))
    }
}
