//! How wide the chat list and the chat's information are, and the edges one drags to change that.

use crate::{parts::paint, reach::Reach, scale::{self, px, sized}, shell::Shell};
use gpui::{AnyElement, Context, DispatchPhase, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Role, canvas, div, prelude::*};

/// The gap between two columns.
const GAP: f32 = 12.;
/// What is left of the list, and right of the last column.
const BEFORE: f32 = 68.;
const FOLDED: f32 = 78.;
/// Dragged below this, the list shows only pictures.
const FOLDS: f32 = 160.;
const LIST: (f32, f32) = (240., 560.);
const SIDE: (f32, f32) = (270., 480.);
/// What a chat keeps for itself while there is room.
const CHAT: f32 = 320.;
/// One press of an arrow key.
const STEP: f32 = 20.;

#[derive(Clone, Copy, PartialEq)]
pub enum Column { List, Side }

/// `off` is how far from the edge it was taken.
pub struct Drag { column: Column, off: f32 }

/// The width of the chat between the two.
pub fn chat(wide: f32, list: f32, side: f32) -> f32 { wide - BEFORE - list - GAP * 2. - if side > 0. { side + GAP } else { 0. } }

/// How wide both are: as dragged, or by the window. In a small window they give way to the chat.
pub fn widths(wide: f32, folded: bool, beside: bool, list: Option<f32>, side: Option<f32>) -> (f32, f32) {
    let list = if folded { FOLDED } else { list.unwrap_or(if beside || wide < 1_100. { (wide * 0.28).clamp(240., 328.) } else { (wide * 0.31).clamp(328., 440.) }).clamp(LIST.0, LIST.1) };
    let side = if !beside { 0. } else { side.unwrap_or(if wide < 1_100. { 270. } else { 328. }).clamp(SIDE.0, SIDE.1) };
    let list = if folded { list } else { (list - (CHAT - chat(wide, list, side)).max(0.)).max(LIST.0) };
    let side = if beside { (side - (CHAT - chat(wide, list, side)).max(0.)).max(SIDE.0) } else { side };
    (list, side)
}

/// The width that a column gets when it is dragged to this one, and nothing when it folds.
fn dragged(column: Column, to: f32, wide: f32, list: f32, side: f32) -> Option<f32> {
    let ((least, most), now) = match column { Column::List => (LIST, list), Column::Side => (SIDE, side) };
    if column == Column::List && to < FOLDS { return None; }
    Some(to.clamp(least, most.min(now + chat(wide, list, side) - CHAT).max(least)))
}

impl Shell {
    fn now(&self, window: &gpui::Window, cx: &gpui::App) -> (f32, f32, f32) {
        let (wide, saved) = (scale::room(window).0, &self.core.read(cx).keep.saved);
        let beside = saved.details && self.core.read(cx).open.is_some() && !crate::shell::narrow(window);
        let (list, side) = widths(wide, crate::shell::folds(saved.folded, window), beside, saved.list, saved.side);
        (wide, list, side)
    }

    /// Without writing it down yet.
    fn widen(&mut self, column: Column, to: f32, window: &gpui::Window, cx: &mut Context<Self>) {
        let (wide, list, side) = self.now(window, cx);
        let width = dragged(column, to, wide, list, side);
        self.core.update(cx, |core, cx| {
            let saved = &mut core.keep.saved;
            match column { Column::List => { saved.folded = width.is_none(); if width.is_some() { saved.list = width; } } Column::Side => saved.side = width }
            cx.notify();
        });
    }

    fn written(&self, cx: &gpui::App) { self.core.read(cx).keep.write(); }

    /// What one takes hold of, in the gap beside a column.
    pub fn edge(&self, column: Column, list: f32, side: f32, wide: f32, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let held = self.drag.as_ref().is_some_and(|drag| drag.column == column);
        let (id, says, width, most) = match column { Column::List => ("list-edge", "Resize chat list", list, LIST.1), Column::Side => ("side-edge", "Resize chat info", side, SIDE.1) };
        div().id(id).group(id).absolute().top_0().h_full().w(px(GAP)).map(|this| match column { Column::List => this.right(px(-GAP)), Column::Side => this.left(px(-GAP)) })
            .flex().items_center().justify_center().cursor_col_resize().rounded(px(6.)).reach(Role::Splitter, says, colors.ink)
            .aria_numeric_value(f64::from(width)).aria_min_numeric_value(f64::from(if column == Column::List { FOLDED } else { SIDE.0 })).aria_max_numeric_value(f64::from(most))
            .child(div().w(px(4.)).h(px(48.)).rounded_full().bg(colors.quiet).map(|this| if held { this } else { this.opacity(0.).group_hover(id, |s| s.opacity(0.7)) }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |shell, event: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                if event.click_count == 2 {
                    shell.drag = None;
                    // As wide as the window makes it.
                    return shell.core.update(cx, |core, cx| { core.keep.change(|saved| match column { Column::List => (saved.list, saved.folded) = (None, false), Column::Side => saved.side = None }); cx.notify(); });
                }
                let x = sized(event.position.x);
                shell.drag = Some(Drag { column, off: match column { Column::List => x - BEFORE - list, Column::Side => wide - GAP - x - side } });
                cx.notify();
            }))
            .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
                let by = match event.keystroke.key.as_str() { "left" => -STEP, "right" => STEP, _ => return };
                cx.stop_propagation();
                let to = match column {
                    // From one side of the fold to the other.
                    Column::List if list <= FOLDED => if by > 0. { LIST.0 } else { return },
                    Column::List if list <= LIST.0 && by < 0. => FOLDED,
                    Column::List => list + by,
                    Column::Side => side - by,
                };
                shell.widen(column, to, window, cx);
                shell.written(cx);
            }))
            .into_any_element()
    }

    /// Over everything while an edge is held, so that nothing else answers to the pointer.
    pub fn dragging(&self, cx: &mut Context<Self>) -> AnyElement {
        let shell = cx.weak_entity();
        div().absolute().top_0().left_0().size_full().occlude().cursor_col_resize().child(canvas(|_, _, _| {}, move |_, _, window, _| {
            let moved = shell.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| if phase == DispatchPhase::Capture { let _ = moved.update(cx, |shell, cx| {
                let Some(drag) = &shell.drag else { return };
                // Let go outside of the window.
                if event.pressed_button != Some(MouseButton::Left) { return shell.let_go(cx); }
                let (column, x) = (drag.column, sized(event.position.x));
                let to = match column { Column::List => x - BEFORE - drag.off, Column::Side => scale::room(window).0 - GAP - x - drag.off };
                shell.widen(column, to, window, cx);
            }); });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| if phase == DispatchPhase::Capture { let _ = shell.update(cx, |shell, cx| shell.let_go(cx)); });
        }).size_full()).into_any_element()
    }

    fn let_go(&mut self, cx: &mut Context<Self>) { if self.drag.take().is_some() { self.written(cx); cx.notify(); } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn columns_are_as_wide_as_dragged_while_the_chat_has_room() {
        assert_eq!(widths(1_280., false, false, None, None), (1_280. * 0.31, 0.));
        assert_eq!(widths(1_280., false, true, Some(300.), Some(400.)), (300., 400.));
        assert_eq!(widths(1_280., true, true, Some(300.), None), (FOLDED, 328.));
        let (list, side) = widths(1_000., false, true, Some(560.), Some(480.));
        assert_eq!((list, side), (LIST.0, 1_000. - 104. - LIST.0 - CHAT));
        assert_eq!(widths(820., false, true, Some(560.), Some(480.)), (LIST.0, SIDE.0));
    }

    #[test]
    fn a_drag_stops_at_the_chat_and_folds_the_list() {
        assert_eq!(dragged(Column::List, 400., 1_280., 328., 0.), Some(400.));
        assert_eq!(dragged(Column::List, 900., 1_280., 328., 0.), Some(LIST.1));
        assert_eq!(dragged(Column::List, 900., 900., 300., 0.), Some(900. - 92. - CHAT));
        assert_eq!((dragged(Column::List, 200., 1_280., 328., 0.), dragged(Column::List, 100., 1_280., 328., 0.)), (Some(LIST.0), None));
        assert_eq!(dragged(Column::Side, 10., 1_280., 328., 328.), Some(SIDE.0));
        assert_eq!(dragged(Column::Side, 900., 1_280., 328., 328.), Some(1_280. - 104. - 328. - CHAT).filter(|to| *to < SIDE.1).or(Some(SIDE.1)));
    }
}
