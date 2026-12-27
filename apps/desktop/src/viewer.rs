//! The photos of a chat, one at a time. A photo has room around it until it is clicked.

use crate::{core::Core, data::Message, files::{self, Still}, motion::firm, over::{self, item}, parts::{dots, round}, room::{copy, save}};
use crate::reach::Reach;
use crate::scale::px;
use gpui::{
    Anchor, AnimationExt, AnyElement, ClickEvent, Context, CursorStyle, DispatchPhase, Entity, FocusHandle, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, PinchEvent, Pixels, Point, ScrollEvent,
    Size, Subscription, Window, canvas, div, img, point, prelude::*, size, };
use std::{collections::{HashMap, HashSet}, path::PathBuf};

/// How much of the window a picture takes at most, until it is clicked.
const PART: f32 = 0.8;
/// How far one can go into a photo.
const MOST: f32 = 8.;
/// From here on a press is a drag.
const SLIP: f32 = 4.;

/// How a photo lies in the window: how many times its usual size it has, and how far its middle is from the window's.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lie { times: f32, off: Point<Pixels> }

impl Lie {
    const USUAL: Self = Self { times: 1., off: Point { x: Pixels::ZERO, y: Pixels::ZERO } };

    /// No edge of the photo comes further in than the window's own, and a side that fits stays in the middle.
    fn held(self, usual: Size<Pixels>, room: Size<Pixels>) -> Self {
        let within = |off: Pixels, long: Pixels, room: Pixels| { let most = ((long * self.times - room) / 2.).max(Pixels::ZERO); off.clamp(-most, most) };
        Self { off: point(within(self.off.x, usual.width, room.width), within(self.off.y, usual.height, room.height)), ..self }
    }

    /// This many times the usual size, with the spot under the pointer where it was. `at` is counted from the window's middle.
    fn to(self, times: f32, at: Point<Pixels>) -> Self {
        let times = times.clamp(1., MOST);
        let by = times / self.times;
        Self { times, off: point(at.x - (at.x - self.off.x) * by, at.y - (at.y - self.off.y) * by) }
    }

    fn between(self, to: Self, part: f32) -> Self {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Self { times: mix(self.times, to.times), off: point(self.off.x + (to.off.x - self.off.x) * part, self.off.y + (to.off.y - self.off.y) * part) }
    }
}

/// As large as fits, but no more than `most` times its own size.
fn usual(width: f32, height: f32, room: Size<Pixels>, most: f32) -> Size<Pixels> {
    let by = (f32::from(room.width) / width).min(f32::from(room.height) / height).min(most);
    size(gpui::px(width * by), gpui::px(height * by))
}

pub struct Viewer {
    core: Entity<Core>,
    all: Vec<(Message, i64)>,
    at: usize,
    asked: HashSet<usize>,
    photos: HashMap<usize, Option<Still>>,
    lie: Lie,
    /// Where the photo comes from, and how often it was moved this way.
    from: (Lie, usize),
    /// Where the button went down, how the photo lay then, and whether it has moved since.
    held: Option<(Point<Pixels>, Lie, bool)>,
    focus: FocusHandle,
    _core: Subscription,
}

impl Viewer {
    pub fn open(core: &Entity<Core>, all: Vec<Message>, message: &Message, token: i64, window: &mut Window, cx: &mut gpui::App) {
        let read = core.read(cx);
        let all: Vec<_> = all.into_iter().flat_map(|one| {
            let tokens: Vec<i64> = read.media.of(&one.id).map(|shown| shown.parts.iter().map(|part| part.0).collect()).unwrap_or_default();
            if tokens.is_empty() { vec![(one, 0)] } else { tokens.into_iter().map(|token| (one.clone(), token)).collect() }
        }).collect();
        let at = all.iter().position(|(one, part)| one.id == message.id && *part == token).unwrap_or(0);
        let focus = cx.focus_handle();
        let viewer = cx.new(|cx| {
            // Its file may be on the way already, asked for by something else. Then it is asked for once that is done.
            let changes = cx.observe(core, |viewer: &mut Self, _, cx| { viewer.load(cx); cx.notify(); });
            let mut viewer = Self { core: core.clone(), all, at, asked: HashSet::new(), photos: HashMap::new(), lie: Lie::USUAL, from: (Lie::USUAL, 0), held: None, focus: focus.clone(), _core: changes };
            viewer.load(cx);
            viewer
        });
        over::page(viewer, window, cx);
        window.focus(&focus, cx);
    }

    fn fetching(&self, cx: &gpui::App) -> Option<f32> {
        let (message, token) = self.all.get(self.at)?;
        self.core.read(cx).media.of(&message.id).and_then(|shown| shown.fetching.get(token).copied())
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (at, this) = (self.at, cx.weak_entity());
        let Some((message, token)) = self.all.get(at).cloned() else { return };
        if self.fetching(cx).is_some() || !self.asked.insert(at) { return; }
        // After this update, as the file may be here already.
        let core = self.core.clone();
        cx.defer(move |cx| core.update(cx, |core, cx| core.with_file(&message, token, cx, move |_, file, cx| {
            cx.defer(move |cx| { let _ = this.update(cx, |viewer, cx| viewer.take(at, file, cx)); });
        })));
    }

    fn take(&mut self, at: usize, file: PathBuf, cx: &mut Context<Self>) {
        let whole = cx.background_executor().spawn(async move { files::whole(&file) });
        cx.spawn(async move |this, cx| {
            let whole = whole.await;
            let _ = this.update(cx, |viewer, cx| { viewer.photos.insert(at, whole); cx.notify(); });
        }).detach();
    }

    fn turn(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = if forward { (self.at + 1).min(self.all.len() - 1) } else { self.at.saturating_sub(1) };
        if next == self.at { return; }
        (self.at, self.lie, self.from.0, self.held) = (next, Lie::USUAL, Lie::USUAL, None);
        self.load(cx);
        cx.notify();
    }

    /// What there is of the picture now: the whole of it, else the small one of the chat.
    fn picture(&self, cx: &gpui::App) -> Option<(Still, bool)> {
        if let Some(Some(whole)) = self.photos.get(&self.at) { return Some((whole.clone(), true)); }
        let (message, token) = self.all.get(self.at)?;
        self.core.read(cx).media.of(&message.id).and_then(|shown| shown.stills.get(token).cloned()).map(|still| (still, false))
    }

    /// The room for a photo that was not clicked, clear of the buttons.
    fn room(window: &Window) -> Size<Pixels> {
        let all = window.viewport_size();
        size((all.width * PART).min(all.width - px(136.)).max(px(120.)), (all.height * PART).min(all.height - px(128.)).max(px(120.)))
    }

    fn sized(&self, window: &Window, cx: &gpui::App) -> Option<Size<Pixels>> {
        self.picture(cx).map(|(still, _)| usual(still.width as f32, still.height as f32, Self::room(window), 1.))
    }

    fn lay(&mut self, lie: Lie, glide: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(usual) = self.sized(window, cx) else { return };
        let last = std::mem::replace(&mut self.lie, lie.held(usual, window.viewport_size()));
        if glide { self.from = (last, self.from.1 + 1); } else { self.from.0 = self.lie; }
        cx.notify();
    }

    fn zoom(&mut self, times: f32, at: Option<Point<Pixels>>, glide: bool, window: &Window, cx: &mut Context<Self>) {
        let all = window.viewport_size();
        let at = at.map_or(Point::default(), |at| point(at.x - all.width / 2., at.y - all.height / 2.));
        self.lay(self.lie.to(times, at), glide, window, cx);
    }

    /// In as far as the photo has detail, but always so that one sees a difference. Or back out.
    fn click(&mut self, at: Option<Point<Pixels>>, window: &Window, cx: &mut Context<Self>) {
        let whole = self.picture(cx).zip(self.sized(window, cx)).map_or(2., |((still, _), usual)| still.width as f32 / f32::from(usual.width));
        self.zoom(if self.lie.times > 1. { 1. } else { whole.clamp(2., 4.) }, at, true, window, cx);
    }

    fn drag(&mut self, event: &MouseMoveEvent, window: &Window, cx: &mut Context<Self>) {
        let Some((from, lie, slipped)) = self.held else { return };
        if event.pressed_button != Some(MouseButton::Left) { self.held = None; return cx.notify(); }
        let by = event.position - from;
        if !slipped && f32::from(by.x).hypot(f32::from(by.y)) < SLIP { return; }
        self.held = Some((from, lie, true));
        self.lay(Lie { off: lie.off + by, ..lie }, false, window, cx);
    }

    fn menu(&self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((message, token)) = self.all.get(self.at).cloned() else { return };
        let mut items = Vec::new();
        let (core, copied) = (self.core.clone(), message.clone());
        items.push(item("copy", "Copy", move |window, cx| copy(&core, &copied, token, window, cx)));
        let core = self.core.clone();
        items.push(item("download", "Save", move |_, cx| save(&core, &message, token, cx)));
        over::menu(items, at, Anchor::TopLeft, window, cx);
    }

    fn photo(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let ((still, whole), usual) = self.picture(cx).zip(self.sized(window, cx))?;
        let small = whole.then(|| { let (message, token) = &self.all[self.at]; self.core.read(cx).media.of(&message.id).and_then(|shown| shown.stills.get(token).cloned()) }).flatten();
        let ((from, count), lie, all) = (self.from, self.lie, window.viewport_size());
        let into = lie.times > 1.;
        Some(div().id("photo").absolute().cursor(if !into { CursorStyle::PointingHand } else if self.held.is_some() { CursorStyle::ClosedHand } else { CursorStyle::OpenHand })
            .reach_picture(if into { "Zoom out" } else { "Zoom in" }, gpui::white())
            .on_mouse_down(MouseButton::Left, cx.listener(|this, event: &MouseDownEvent, _, cx| { this.held = Some((event.position, this.lie, false)); cx.notify(); }))
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                cx.stop_propagation();
                if this.held.take().is_some_and(|held| held.2) { return cx.notify(); }
                this.click(event.mouse_position(), window, cx);
            }))
            // The small one is there until the whole one is read.
            .when_some(small, |this, small| this.child(img(small.file).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Fill)))
            .child(img(still.file).absolute().top_0().left_0().size_full().object_fit(ObjectFit::Fill))
            .with_spring("zoom", firm(count as f32), move |this, part| {
                let now = from.between(lie, (part - count as f32 + 1.).clamp(0., 1.));
                let (width, height) = (usual.width * now.times, usual.height * now.times);
                this.w(width).h(height).left((all.width - width) / 2. + now.off.x).top((all.height - height) / 2. + now.off.y)
            }).into_any_element())
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let all = window.viewport_size();
        let white = gpui::white();
        let ground = Some(gpui::rgba(0x00000099));
        let shown = self.photo(window, cx);
        let waits = !self.photos.contains_key(&self.at);
        div().track_focus(&self.focus).relative().w(all.width - px(32.)).h(all.height - px(32.)).flex().items_center().justify_center()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "left" => this.turn(false, cx), "right" => this.turn(true, cx), "escape" => { over::close(window, cx); }
                    // On a button the space bar presses that button.
                    "space" if this.focus.is_focused(window) => this.click(None, window, cx),
                    "+" | "=" => this.zoom(this.lie.times * 1.5, None, true, window, cx), "-" => this.zoom(this.lie.times / 1.5, None, true, window, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            // Out to the window's edge, where a photo that was clicked goes, too.
            .child(div().image_cache(gpui::retain_all("photos")).id("viewer").absolute().top(px(-16.)).left(px(-16.)).w(all.width).h(all.height).overflow_hidden().bg(gpui::black().opacity(0.6)).flex().items_center().justify_center()
                .on_click(cx.listener(|this, _, window, cx| if this.held.take().is_none_or(|held| !held.2) { over::close(window, cx); }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, event: &MouseDownEvent, window, cx| { cx.stop_propagation(); this.menu(event.position, window, cx); }))
                // Of the whole window: while a button is held, no other element hears of the pointer.
                .child(canvas(|_, _, _| {}, { let viewer = cx.weak_entity(); move |_, _, window, _| window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture { let _ = viewer.update(cx, |viewer, cx| viewer.drag(event, window, cx)); }
                }) }).absolute())
                .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                    cx.stop_propagation();
                    let by = event.delta.pixel_delta(px(40.));
                    if event.modifiers.control || event.modifiers.platform { this.zoom(this.lie.times * (f32::from(by.y) / 200.).exp(), Some(event.position), false, window, cx); }
                    else if this.lie.times > 1. { this.lay(Lie { off: this.lie.off + by, ..this.lie }, false, window, cx); }
                }))
                .on_pinch(cx.listener(|this, event: &PinchEvent, window, cx| this.zoom(this.lie.times * (1. + event.delta), Some(event.position), false, window, cx)))
                .children(shown)
                .when(waits, |this| this.child(div().absolute().px(px(14.)).py(px(10.)).rounded_full().bg(gpui::rgba(0x00000099)).child(dots("viewer", white, 8.)))))
            .child(div().absolute().top_0().right_0().flex().gap(px(8.))
                .child(round("save", "download", 40., white, ground, "Save").on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); if let Some((message, token)) = this.all.get(this.at).cloned() { save(&this.core, &message, token, cx); } })))
                .child(round("close", "x", 40., white, ground, "Close").on_click(|_, window, cx| { cx.stop_propagation(); over::close(window, cx); })))
            .when(self.at > 0, |this| this.child(div().absolute().left_0().child(round("before", "chevron-left", 44., white, ground, "Previous").on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.turn(false, cx); })))))
            .when(self.at + 1 < self.all.len(), |this| this.child(div().absolute().right_0().child(round("after", "chevron-right", 44., white, ground, "Next").on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.turn(true, cx); })))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32) -> Point<Pixels> { point(gpui::px(x), gpui::px(y)) }

    #[test]
    fn a_photo_fits_and_never_grows_by_itself() {
        let room = size(gpui::px(800.), gpui::px(600.));
        assert_eq!(usual(4000., 2000., room, 1.), size(gpui::px(800.), gpui::px(400.)));
        assert_eq!(usual(300., 200., room, 1.), size(gpui::px(300.), gpui::px(200.)));
        assert_eq!(usual(300., 200., room, 2.), size(gpui::px(600.), gpui::px(400.)));
    }

    #[test]
    fn what_is_clicked_stays_under_the_pointer() {
        let near = Lie::USUAL.to(3., at(100., -50.));
        assert_eq!(near, Lie { times: 3., off: at(-200., 100.) });
        assert_eq!(near.to(1., at(100., -50.)), Lie::USUAL);
        assert_eq!(Lie::USUAL.to(100., at(0., 0.)).times, MOST);
    }

    #[test]
    fn a_photo_is_not_dragged_out_of_the_window() {
        let (usual, room) = (size(gpui::px(800.), gpui::px(300.)), size(gpui::px(1000.), gpui::px(700.)));
        assert_eq!(Lie { times: 2., off: at(900., 90.) }.held(usual, room).off, at(300., 0.));
        assert_eq!(Lie { times: 1., off: at(-50., 9.) }.held(usual, room).off, at(0., 0.));
    }
}
