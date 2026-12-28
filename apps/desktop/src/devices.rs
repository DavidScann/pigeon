//! Which speaker, microphone and camera the app uses, how loud they are, and where one chooses that.

#![cfg_attr(not(any(target_os = "linux", windows)), allow(dead_code, reason = "nothing plays there"))]

use crate::{core::Core, engine, icons::icon, parts::{line, paint}, reach::Reach, scale::px, wires};
use gpui::{Bounds, Context, Entity, FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Role, Subscription, WeakEntity, Window, div, prelude::*};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, rc::Rc, sync::{PoisonError, RwLock}};

/// How far the arrow keys turn the sound, in percent.
const TURN: f32 = 5.;

/// The name is kept too, for while it is not connected.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Device { pub id: String, pub name: String }

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind { Speaker, Microphone, Camera }

/// What was chosen. Nothing leaves it to the system.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Gear {
    pub speaker: Option<Device>,
    pub microphone: Option<Device>,
    pub camera: Option<Device>,
    /// How loud everything is that the app plays, in percent.
    pub plays: u32,
    /// How loud the others hear this side, in percent.
    pub says: u32,
}

impl Gear {
    const USUAL: Self = Self { speaker: None, microphone: None, camera: None, plays: 100, says: 100 };

    fn chosen(&self, kind: Kind) -> &Option<Device> { match kind { Kind::Speaker => &self.speaker, Kind::Microphone => &self.microphone, Kind::Camera => &self.camera } }
    fn place(&mut self, kind: Kind) -> &mut Option<Device> { match kind { Kind::Speaker => &mut self.speaker, Kind::Microphone => &mut self.microphone, Kind::Camera => &mut self.camera } }
    /// A camera has none.
    fn loud(&mut self, kind: Kind) -> Option<&mut u32> { match kind { Kind::Speaker => Some(&mut self.plays), Kind::Microphone => Some(&mut self.says), Kind::Camera => None } }
}

impl Default for Gear { fn default() -> Self { Self::USUAL } }

/// For all that opens a device, on any thread.
static NOW: RwLock<Gear> = RwLock::new(Gear::USUAL);

pub fn now() -> Gear { NOW.read().unwrap_or_else(PoisonError::into_inner).clone() }
pub fn set(gear: &Gear) { gear.clone_into(&mut NOW.write().unwrap_or_else(PoisonError::into_inner)); }
pub fn plays() -> u32 { NOW.read().unwrap_or_else(PoisonError::into_inner).plays }
pub fn says() -> u32 { NOW.read().unwrap_or_else(PoisonError::into_inner).says }

/// What the sound server is told of a stream to a device that was chosen: others, such as Easy Effects, leave it there.
#[cfg(target_os = "linux")]
pub const STAYS: &str = "node.dont-move=(string)true";

/// What samples are multiplied by. The ear hears steps by the cube.
pub fn gain(percent: u32) -> f64 { (f64::from(percent.min(100)) / 100.).powi(3) }

pub fn turned(samples: &mut [i16], percent: u32) {
    if percent >= 100 { return; }
    let gain = gain(percent) as f32;
    for sample in samples { *sample = (f32::from(*sample) * gain) as i16; }
}

/// What is connected now.
#[derive(Clone, Debug, Default)]
pub struct Found { pub speakers: Vec<Device>, pub microphones: Vec<Device>, pub cameras: Vec<Device> }

impl Found { fn of(&self, kind: Kind) -> &[Device] { match kind { Kind::Speaker => &self.speakers, Kind::Microphone => &self.microphones, Kind::Camera => &self.cameras } } }

impl Core {
    /// Changes what is used, also for the call that goes on. `lasts` is false while a line is still dragged.
    fn refit(&mut self, kind: Kind, lasts: bool, edit: impl FnOnce(&mut Gear), cx: &mut Context<Self>) {
        let before = self.keep.saved.gear.clone();
        edit(&mut self.keep.saved.gear);
        let gear = &self.keep.saved.gear;
        set(gear);
        let other = before.chosen(kind) != gear.chosen(kind);
        if lasts { self.keep.write(); }
        if other && let Some(call) = self.call.clone() { call.update(cx, |call, cx| call.refit(kind, cx)); }
        cx.notify();
    }
}

/// The part of the preferences where they are chosen. The window of a call has it too.
pub struct Devices {
    core: Entity<Core>,
    /// Nothing until they were looked for.
    found: Option<Found>,
    /// The list that is open.
    open: Option<Kind>,
    /// The line that is dragged.
    drags: Option<Kind>,
    lines: [Rc<Cell<Bounds<Pixels>>>; 2],
    keys: [FocusHandle; 2],
    _seen: Subscription,
}

impl Devices {
    pub fn new(core: &Entity<Core>, cx: &mut Context<Self>) -> Self {
        let mut devices = Self { core: core.clone(), found: None, open: None, drags: None, lines: Default::default(), keys: [(); 2].map(|()| cx.focus_handle().tab_index(0).tab_stop(true)), _seen: cx.observe(core, |_, _, cx| cx.notify()) };
        devices.look(cx);
        devices
    }

    /// One may have been plugged in since.
    fn look(&mut self, cx: &mut Context<Self>) {
        let found = engine::aside(wires::found);
        cx.spawn(async move |this: WeakEntity<Self>, cx| {
            let Ok(found) = found.await else { return };
            let _ = this.update(cx, |devices, cx| { devices.found = Some(found); cx.notify(); });
        }).detach();
    }

    fn turn(&mut self, kind: Kind, to: f32, lasts: bool, cx: &mut Context<Self>) {
        let to = to.round().clamp(0., 100.) as u32;
        self.core.update(cx, |core, cx| core.refit(kind, lasts, |gear| if let Some(loud) = gear.loud(kind) { *loud = to; }, cx));
    }

    fn drag(&mut self, kind: Kind, x: Option<Pixels>, cx: &mut Context<Self>) {
        if self.drags != Some(kind) { return; }
        let Some(x) = x else { self.drags = None; return self.core.read(cx).keep.write() };
        let line = self.lines[kind as usize].get();
        if line.size.width > px(0.) { self.turn(kind, (x - line.left()) / line.size.width * 100., false, cx); }
    }

    fn slider(&self, kind: Kind, loud: u32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = paint(cx);
        let (id, says, name) = if kind == Kind::Speaker { ("speaker-volume", "Speaker volume", if loud == 0 { "volume-off" } else { "volume" }) } else { ("microphone-volume", "Microphone volume", if loud == 0 { "mic-off" } else { "mic" }) };
        let moved = if kind == Kind::Speaker { |this: &mut Self, x, cx: &mut Context<Self>| this.drag(Kind::Speaker, x, cx) } else { |this: &mut Self, x, cx: &mut Context<Self>| this.drag(Kind::Microphone, x, cx) };
        div().h(px(36.)).pl(px(2.)).flex().items_center().gap(px(6.)).child(icon(name, px(20.), colors.quiet))
            .child(div().id(id).track_focus(&self.keys[kind as usize]).flex_1().h(px(28.)).px(px(10.)).flex().items_center().cursor_pointer().rounded_full().reach(Role::Slider, says, colors.ink)
                .aria_numeric_value(f64::from(loud)).aria_min_numeric_value(0.).aria_max_numeric_value(100.).aria_value(format!("{loud}%"))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                    let by = match event.keystroke.key.as_str() { "left" | "down" => -TURN, "right" | "up" => TURN, _ => return };
                    cx.stop_propagation();
                    this.turn(kind, loud as f32 + by, true, cx);
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, event: &MouseDownEvent, _, cx| { this.drags = Some(kind); this.drag(kind, Some(event.position.x), cx); }))
                .child(line(&cx.weak_entity(), loud as f32 / 100., colors.accent, self.lines[kind as usize].clone(), moved)))
            .child(div().w(px(44.)).text_right().text_size(px(13.)).text_color(colors.quiet).child(format!("{loud}%")))
    }

    fn part(&self, kind: Kind, gear: &mut Gear, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let colors = paint(cx);
        let (says, usual) = match kind { Kind::Speaker => ("Speaker", "System default"), Kind::Microphone => ("Microphone", "System default"), Kind::Camera => ("Camera", "Automatic") };
        let there = self.found.as_ref().map_or(&[][..], |found| found.of(kind));
        let chosen = gear.chosen(kind).clone();
        let gone = |device: &Device| self.found.is_some() && there.iter().all(|one| one.id != device.id);
        let named = |device: &Device| if gone(device) { format!("{} (not connected)", device.name) } else { device.name.clone() };
        let shown = chosen.as_ref().map_or_else(|| usual.to_owned(), named);
        let open = self.open == Some(kind);
        let mut rows = vec![(None, usual.to_owned())];
        rows.extend(chosen.iter().filter(|device| gone(device)).chain(there).map(|device| (Some(device.clone()), named(device))));
        let none = kind == Kind::Camera && self.found.is_some() && there.is_empty();
        let list = open.then(|| div().mt(px(4.)).p(px(4.)).flex().flex_col().rounded(px(8.)).border_1().border_color(colors.line).children(rows.into_iter().enumerate().map(|(at, (device, name))| {
            let is = device.as_ref().map(|device| &device.id) == chosen.as_ref().map(|device| &device.id);
            div().id((says, at)).min_h(px(36.)).px(px(10.)).py(px(6.)).flex().items_center().gap(px(10.)).rounded(px(6.)).cursor_pointer().hover(|s| s.bg(colors.hover)).reach(Role::RadioButton, name.clone(), colors.ink)
                .aria_toggled(if is { gpui::Toggled::True } else { gpui::Toggled::False })
                .child(div().flex_1().min_w_0().child(name)).when(is, |this| this.child(icon("check", px(18.), colors.accent)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open = None;
                    let device = device.clone();
                    this.core.update(cx, |core, cx| core.refit(kind, true, |gear| *gear.place(kind) = device, cx));
                    cx.notify();
                }))
        })).when(none, |this| this.child(div().px(px(10.)).py(px(8.)).text_size(px(13.)).text_color(colors.quiet).child("No camera found"))));
        div().py(px(8.)).flex().flex_col()
            .child(div().pb(px(6.)).font_weight(FontWeight::SEMIBOLD).text_size(px(14.)).child(says))
            .child(div().id(says).h(px(40.)).px(px(12.)).flex().items_center().gap(px(10.)).rounded(px(8.)).bg(colors.field).cursor_pointer().hover(|s| s.opacity(0.9)).reach(Role::Button, format!("{says}: {shown}"), colors.ink)
                .aria_expanded(open)
                .child(div().flex_1().min_w_0().truncate().child(shown)).child(icon(if open { "chevron-up" } else { "chevron-down" }, px(18.), colors.quiet))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open = (this.open != Some(kind)).then_some(kind);
                    if this.open.is_some() { this.look(cx); }
                    cx.notify();
                })))
            .children(list).children(gear.loud(kind).map(|loud| self.slider(kind, *loud, cx)))
    }
}

impl Render for Devices {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut gear = self.core.read(cx).keep.saved.gear.clone();
        div().flex().flex_col().children([Kind::Speaker, Kind::Microphone, Kind::Camera].map(|kind| self.part(kind, &mut gear, cx).into_any_element()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quieter_is_heard_and_all_the_way_down_is_silent() {
        let after = |percent| { let mut samples = [8_000, -8_000, i16::MIN]; turned(&mut samples, percent); samples };
        assert_eq!(after(100), [8_000, -8_000, i16::MIN]);
        assert_eq!(after(50), [1_000, -1_000, -4_096]);
        assert_eq!(after(0), [0; 3]);
    }

    #[test]
    fn a_file_from_before_leaves_everything_to_the_system() {
        let saved: crate::keep::Saved = serde_json::from_str("{\"zoom\":110}").unwrap();
        assert_eq!(saved.gear, Gear::USUAL);
        let gear: Gear = serde_json::from_str("{\"camera\":{\"id\":\"a\",\"name\":\"A\"}}").unwrap();
        assert_eq!((gear.plays, gear.says, gear.camera.unwrap().name), (100, 100, "A".to_owned()));
    }
}
