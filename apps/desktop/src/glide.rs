//! A notch of a mouse wheel glides, as in a browser, where GPUI would jump. A touchpad says exactly how far it moved,
//! and is left alone.

use crate::scale::px;
use gpui::{App, DispatchPhase, MouseDownEvent, Pixels, PlatformInput, Point, ScrollDelta, ScrollEvent, Window, canvas, point, prelude::*};
use std::{cell::RefCell, rc::Rc, time::{Duration, Instant}};

/// How far one line goes. The system calls a notch three of them.
const LINE: f32 = 100. / 3.;
/// In this time about two thirds of the way are done.
const PACE: Duration = Duration::from_millis(50);

#[derive(Default)]
struct Way { left: Point<f32>, last: Option<Instant> }

#[derive(Clone, Default)]
pub struct Glide(Rc<RefCell<Way>>);

/// What to go now of what is left, in whole pixels of the screen, so that letters stay sharp.
fn part(left: f32, time: Duration, scale: f32) -> f32 {
    let all = left * scale;
    let now = (all * (1. - (-time.as_secs_f32() / PACE.as_secs_f32()).exp())).round();
    let now = if now == 0. { all.signum() } else { now };
    if all.abs() <= 1. { left } else { now / scale }
}

/// More of the same way adds up. The other way starts anew.
fn more(left: f32, by: f32) -> f32 { if left * by < 0. { by } else { left + by } }

impl Glide {
    /// Hears the wheel before anything else in the window does.
    pub fn hears(&self) -> impl IntoElement {
        let glide = self.clone();
        canvas(|_, _, _| {}, move |_, _, window, _| {
            let stops = glide.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, phase, _, _| if phase == DispatchPhase::Capture { stops.0.borrow_mut().left = Point::default(); });
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                // With Control held it zooms a photo.
                let ScrollDelta::Lines(lines) = event.delta else { return };
                if phase != DispatchPhase::Capture || event.modifiers.control || event.modifiers.platform { return; }
                cx.stop_propagation();
                let far = |lines: f32| f32::from(px(lines * LINE));
                let mut way = glide.0.borrow_mut();
                way.left = point(more(way.left.x, far(lines.x)), more(way.left.y, far(lines.y)));
                if way.last.is_none() { way.last = Some(Instant::now()); drop(way); glide.next(window); }
            });
        }).absolute().size_0()
    }

    fn next(&self, window: &Window) { let glide = self.clone(); window.on_next_frame(move |window, cx| glide.step(window, cx)); }

    fn step(&self, window: &mut Window, cx: &mut App) {
        let by = {
            let mut way = self.0.borrow_mut();
            let now = Instant::now();
            // A late frame does not make up for all it missed.
            let time = way.last.replace(now).map_or(Duration::ZERO, |last| now - last).clamp(Duration::from_millis(4), Duration::from_millis(34));
            let scale = window.scale_factor();
            let by = if cx.reduce_motion() { way.left } else { point(part(way.left.x, time, scale), part(way.left.y, time, scale)) };
            way.left = way.left - by;
            if by == Point::default() { way.last = None; return; }
            by
        };
        let exact = |by: f32| -> Pixels { gpui::px(by) };
        window.dispatch_event(PlatformInput::Scroll(ScrollEvent { position: window.mouse_position(), delta: ScrollDelta::Pixels(point(exact(by.x), exact(by.y))), modifiers: window.modifiers(), ..ScrollEvent::default() }), cx);
        self.next(window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notch_slows_down_and_ends_where_it_should() {
        let (mut left, mut steps) = (100_f32, Vec::new());
        while left != 0. { let by = part(left, Duration::from_millis(16), 1.); left -= by; steps.push(by); }
        assert_eq!(steps.iter().sum::<f32>(), 100.);
        assert!(steps.len() < 24 && steps[0] > 20. && steps.is_sorted_by(|one, next| one >= next), "{steps:?}");
        assert_eq!((part(0., PACE, 1.), part(-0.4, PACE, 1.)), (0., -0.4));
    }

    #[test]
    fn turning_back_does_not_wait() { assert_eq!((more(60., 100.), more(60., -100.), more(0., -5.)), (160., -100., -5.)); }
}
