//! Small pieces that all views are made of.

use crate::{core::Core, icons::icon, look::{Palette, faded, solid}};
use crate::reach::Reach;
use crate::scale::px;
use gpui::{
    Animation, AnimationExt, AnyView, App, Bounds, Context, DispatchPhase, Div, ElementId, Entity, FontWeight, Global, Hsla, MouseButton, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Rgba, SharedString,
    Stateful, WeakEntity, Window, canvas, div, prelude::*, };
use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

/// The colors the window has now.
pub struct Paint(pub Palette);
impl Global for Paint {}

pub fn paint(cx: &App) -> Palette { cx.global::<Paint>().0 }

/// The words, and what lay over the window when they came up. Once that changed, they are out of place.
struct Tip(SharedString, usize);

impl gpui::Render for Tip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        if crate::over::depth() != self.1 { return div(); }
        div().pt(px(6.)).child(div().px(px(10.)).py(px(6.)).rounded(px(8.)).bg(colors.ink).text_color(colors.panel).text_size(px(12.)).child(self.0.clone()))
    }
}

pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let (text, depth) = (text.into(), crate::over::depth());
    move |_, cx| cx.new(|_| Tip(text.clone(), depth)).into()
}

/// What is behind the letters of someone without a picture.
pub fn ground_of(name: &str) -> u32 {
    const GROUNDS: [u32; 6] = [0x5b7fa6, 0x8a6fae, 0x4f8f86, 0xa9705f, 0x7c8a4f, 0xa0648a];
    GROUNDS[name.bytes().map(usize::from).sum::<usize>() % GROUNDS.len()]
}

/// A round picture, or the first letters of the name until there is one.
pub fn face(file: Option<PathBuf>, name: &str, size: f32) -> Div {
    let letters: String = name.split_whitespace().filter_map(|word| word.chars().find(|sign| sign.is_alphanumeric())).take(2).flat_map(char::to_uppercase).collect();
    let ground = ground_of(name);
    let round = div().size(px(size)).flex_none().rounded_full().overflow_hidden();
    match file {
        Some(file) => round.child(crate::sharp::filling(file, px(size), px(size)).size_full().rounded_full().object_fit(ObjectFit::Cover)),
        None => round.bg(solid(ground)).flex().items_center().justify_center().text_color(gpui::white()).font_weight(FontWeight::SEMIBOLD)
            .text_size(px(size * 0.38)).line_height(px(size * 0.45)).child(letters),
    }
}

/// The picture of a chat, with a green dot while the other person is active.
pub fn chat_face(core: &Entity<Core>, chat: &str, peer: Option<&str>, name: &str, size: f32, ground: impl Into<Hsla>, cx: &mut App) -> Div {
    let person = peer.filter(|peer| !peer.is_empty()).map(|peer| format!("c:{peer}")).unwrap_or_default();
    let (file, active) = core.update(cx, |core, cx| {
        (core.face(&[chat, &person], cx), core.is_active(chat) || peer.is_some_and(|peer| core.is_active(peer)))
    });
    let dot = (size * 0.27).max(9.);
    div().relative().flex_none().child(face(file, name, size)).when(active && size >= 28., |this| {
        this.child(div().absolute().right_0().bottom_0().size(px(dot)).rounded_full().bg(paint(cx).active).border_2().border_color(ground))
    })
}

pub fn person_face(core: &Entity<Core>, person: &str, name: &str, size: f32, cx: &mut App) -> Div {
    let key = format!("c:{person}");
    face(core.update(cx, |core, cx| core.face(&[&key], cx)), name, size)
}

/// A round button of one icon.
pub fn round(id: impl Into<ElementId>, name: &'static str, size: f32, color: impl Into<Hsla>, ground: Option<Rgba>, says: &'static str) -> Stateful<Div> {
    let color = color.into();
    div().id(id).size(px(size)).flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer()
        .reach(gpui::Role::Button, says, color)
        .map(|this| match ground { Some(ground) => this.bg(ground).hover(move |s| s.opacity(0.85)), None => this.hover(move |s| s.bg(faded(color, 0.12))) })
        .active(|s| s.opacity(0.7))
        .child(icon(name, px(size * 0.56), color)).tooltip(tip(says))
}

/// A wide button with words.
pub fn wide(id: impl Into<ElementId>, words: impl Into<SharedString>, ground: impl Into<Hsla>, ink: impl Into<Hsla>) -> Stateful<Div> {
    let (words, ink) = (words.into(), ink.into());
    div().id(id).reach(gpui::Role::Button, words.clone(), ink).h(px(36.)).px(px(16.)).flex().flex_none().items_center().justify_center().rounded(px(8.)).bg(ground.into()).text_color(ink)
        .font_weight(FontWeight::SEMIBOLD).cursor_pointer().hover(|s| s.opacity(0.9)).active(|s| s.opacity(0.75)).child(words)
}

pub fn switch(id: impl Into<ElementId>, name: &'static str, on: bool, cx: &App) -> Stateful<Div> {
    let colors = paint(cx);
    let ground = |color: Rgba, shown: f32| div().absolute().top_0().left_0().size_full().rounded_full().bg(color).opacity(shown);
    div().id(id).relative().w(px(44.)).h(px(26.)).flex_none().rounded_full().cursor_pointer().bg(colors.button)
        .reach_picture(name, colors.ink).role(gpui::Role::Switch).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
        .child(div().absolute().top_0().left_0().size_full().with_spring("knob", crate::motion::firm(if on { 1. } else { 0. }), move |this, part| {
            this.child(ground(colors.accent, part.clamp(0., 1.))).child(div().absolute().top(px(3.)).left(px(3. + 18. * part)).size(px(20.)).rounded_full().bg(gpui::white()))
        }))
}

/// A line with a knob, filled up to this part. `moved` hears where the pointer is while its button is held, and of nothing once it is not.
pub fn line<T: 'static>(view: &WeakEntity<T>, part: f32, ink: impl Into<Hsla>, place: Rc<Cell<Bounds<Pixels>>>, moved: impl Fn(&mut T, Option<Pixels>, &mut Context<T>) + Copy + 'static) -> Div {
    let (ink, view) = (ink.into(), view.clone());
    div().relative().w_full().h(px(4.)).rounded_full().bg(faded(ink, 0.3))
        .child(canvas(move |bounds, _, _| place.set(bounds), move |_, _, window, _| {
            // The pointer may leave the line while the button is held.
            let still = view.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| { let _ = still.update(cx, |view, cx| moved(view, (event.pressed_button == Some(MouseButton::Left)).then_some(event.position.x), cx)); });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| if phase == DispatchPhase::Capture { let _ = view.update(cx, |view, cx| moved(view, None, cx)); });
        }).absolute().top_0().left_0().size_full())
        .child(div().h_full().rounded_full().bg(ink).w(gpui::relative(part)))
        .child(div().absolute().top(px(-4.)).left(gpui::relative(part)).ml(px(-6.)).size(px(12.)).rounded_full().bg(ink))
}

/// Three dots that breathe, while something loads or someone types.
pub fn dots(id: &'static str, color: impl Into<Hsla>, size: f32) -> Div {
    let color = color.into();
    div().flex().gap(px(size * 0.6)).items_center().children((0..3).map(move |at| {
        div().size(px(size)).rounded_full().bg(color).with_animation((id, at as usize), Animation::new(Duration::from_millis(1_200)).repeat().with_max_fps(30.),
            move |dot, part| dot.opacity(0.35 + 0.65 * ((part * std::f32::consts::TAU - at as f32 * 0.9).sin() * 0.5 + 0.5)))
    }))
}

pub fn heading(words: impl Into<SharedString>, size: Pixels) -> Div { div().text_size(size).line_height(size * 1.35).font_weight(FontWeight::BOLD).child(words.into()) }
