//! What the keyboard and a screen reader need of a control: a name, a place in the order of Tab, a ring
//! while it has the keys, and a list that scrolls along.

use crate::scale::px;
use gpui::{Bounds, BoxShadow, Div, Global, Hsla, KeyUpEvent, ListState, MouseButton, Pixels, Role, ScrollHandle, SharedString, Stateful, Window, App, canvas, point, prelude::*};
use std::{cell::Cell, rc::Rc};

/// Where the control is that Tab came to last.
struct Reached(Bounds<Pixels>);
impl Global for Reached {}

fn moves(event: &KeyUpEvent) -> bool { matches!(event.keystroke.key.as_str(), "tab" | "up" | "down") }

fn ring(ink: Hsla, inset: bool) -> Vec<BoxShadow> {
    vec![BoxShadow { color: ink, offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(if inset { 2. } else { 3. }), inset }]
}

pub trait Reach: Sized {
    fn ringed(self, role: Role, name: impl Into<SharedString>, ink: impl Into<Hsla>, inset: bool) -> Self;

    /// Makes this a control with that name. Its ring is drawn in the color of its words.
    fn reach(self, role: Role, name: impl Into<SharedString>, ink: impl Into<Hsla>) -> Self { self.ringed(role, name, ink, true) }

    /// The same for something a picture covers: the ring goes around it.
    fn reach_picture(self, name: impl Into<SharedString>, ink: impl Into<Hsla>) -> Self { self.ringed(Role::Button, name, ink, false) }

    /// Seen only while the pointer is over the group, or while it has the keys.
    fn shown_over(self, group: impl Into<SharedString>) -> Self;
}

impl Reach for Stateful<Div> {
    fn ringed(self, role: Role, name: impl Into<SharedString>, ink: impl Into<Hsla>, inset: bool) -> Self {
        let place = Rc::new(Cell::new(Bounds::default()));
        let ink = ink.into();
        self.role(role).aria_label(name).tab_index(0).focus_visible(move |s| s.opacity(1.).shadow(ring(ink, inset)))
            // A click leaves the keys where they are, so that one can go on writing.
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(canvas({ let place = place.clone(); move |bounds, _, _| place.set(bounds) }, |_, _, _, _| {}).absolute().top_0().left_0().size_full())
            .on_key_up(move |event, _, cx| if moves(event) { cx.set_global(Reached(place.get())); })
    }

    fn shown_over(self, group: impl Into<SharedString>) -> Self { self.opacity(0.).group_hover(group, |s| s.opacity(1.)) }
}

/// How far to go so that this part of a line lies within that one, with some room around it.
fn missing(from: Pixels, to: Pixels, first: Pixels, last: Pixels) -> Pixels {
    let room = px(12.);
    if from < first + room { from - first - room } else if to > last - room { (to - last + room).min(from - first - room) } else { px(0.) }
}

/// For what scrolls: a control that Tab comes to is brought into view.
pub trait Follow: InteractiveElement + Sized {
    fn follow(self, scroll: &ScrollHandle) -> Self {
        let scroll = scroll.clone();
        self.on_key_up(move |event, window: &mut Window, cx: &mut App| {
            let Some(at) = cx.try_global::<Reached>().map(|reached| reached.0).filter(|_| moves(event)) else { return };
            let (seen, now, most) = (scroll.bounds(), scroll.offset(), scroll.max_offset());
            let to = |now: Pixels, by: Pixels, most: Pixels| (now - by).max(-most).min(px(0.));
            scroll.set_offset(point(to(now.x, missing(at.left(), at.right(), seen.left(), seen.right()), most.x), to(now.y, missing(at.top(), at.bottom(), seen.top(), seen.bottom()), most.y)));
            window.refresh();
        })
    }

    fn follow_list(self, list: &ListState) -> Self {
        let list = list.clone();
        self.on_key_up(move |event, window: &mut Window, cx: &mut App| {
            let Some(at) = cx.try_global::<Reached>().map(|reached| reached.0).filter(|_| moves(event)) else { return };
            let seen = list.viewport_bounds();
            let by = missing(at.top(), at.bottom(), seen.top(), seen.bottom());
            if by != px(0.) { list.scroll_by(by); window.refresh(); }
        })
    }
}

impl<T: InteractiveElement> Follow for T {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_control_out_of_view_is_scrolled_to() {
        let by = |from: f32, to: f32| missing(px(from), px(to), px(100.), px(300.));
        assert_eq!(by(150., 190.), px(0.));
        assert_eq!((by(60., 100.), by(310., 350.)), (px(-52.), px(62.)));
        assert_eq!(by(310., 900.), px(198.), "one that is too tall begins at the top");
    }
}
