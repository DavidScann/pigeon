//! The page that asks for the PIN of the account's secure storage, where the older messages of encrypted
//! chats lie. The PIN is asked for each time, shown only as dots and never kept.

use crate::{
    core::{Core, Restore}, icons::icon, look::faded, motion::{CALM, Comes, QUICK, eased, firm},
    parts::{dots, heading, paint, wide},
};
use gpui::{AnimationExt, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, Subscription, Window, div, prelude::*, px};
use std::time::Duration;
use zeroize::Zeroizing;

/// How many digits a PIN has.
const LONG: usize = 6;

/// Six cells that fill with dots. A PIN has few tries, so nothing is sent before the person says so.
pub struct PinBox {
    focus: FocusHandle,
    digits: Zeroizing<String>,
    refused: usize,
    /// While it is being tried, nothing can be typed.
    pub busy: bool,
}

pub struct Entered;
impl EventEmitter<Entered> for PinBox {}

impl Focusable for PinBox { fn focus_handle(&self, _: &gpui::App) -> FocusHandle { self.focus.clone() } }

/// Room for all digits from the start, so that no copy stays behind in memory.
fn empty() -> Zeroizing<String> { Zeroizing::new(String::with_capacity(LONG)) }

fn put(digits: &mut String, typed: &str) {
    for sign in typed.chars().filter(char::is_ascii_digit) { if digits.len() < LONG { digits.push(sign); } }
}

impl PinBox {
    pub fn new(cx: &mut Context<Self>) -> Self { Self { focus: cx.focus_handle(), digits: empty(), refused: 0, busy: false } }

    pub fn full(&self) -> bool { self.digits.len() == LONG }

    pub fn digits(&self) -> Zeroizing<String> { self.digits.clone() }

    pub fn clear(&mut self, cx: &mut Context<Self>) { self.digits = empty(); cx.notify(); }

    /// Shakes its head.
    fn refuse(&mut self, cx: &mut Context<Self>) { self.refused += 1; self.clear(cx); }

    fn key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let keys = &event.keystroke;
        if self.busy { return; }
        match keys.key.as_str() {
            "backspace" => { self.digits.pop(); }
            "enter" => cx.emit(Entered),
            "v" if keys.modifiers.secondary(cx) => if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) { put(&mut self.digits, &Zeroizing::new(text)); },
            _ if keys.modifiers.secondary(cx) || keys.modifiers.alt => return,
            key => match keys.key_char.as_deref().unwrap_or(key) { typed if typed.len() == 1 && typed.as_bytes()[0].is_ascii_digit() => put(&mut self.digits, typed), _ => return },
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for PinBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let (count, busy, looked_at) = (self.digits.len(), self.busy, self.focus.is_focused(window));
        div().id("pin").role(gpui::Role::PasswordInput).aria_label(format!("PIN, {count} of {LONG} digits entered")).track_focus(&self.focus).on_key_down(cx.listener(Self::key)).cursor_text()
            .flex().justify_center().gap(px(10.)).when(busy, |this| this.opacity(0.6))
            .on_click(cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .children((0..LONG).map(|at| {
                let next = looked_at && !busy && at == count.min(LONG - 1);
                div().size(px(52.)).rounded(px(12.)).bg(colors.field).border_2().border_color(if next { colors.accent.into() } else { gpui::transparent_black() }).flex().items_center().justify_center()
                    .child(div().rounded_full().bg(colors.ink).with_spring(("digit", at), firm(if at < count { 1. } else { 0. }), |dot, part| dot.size(px(14. * part.max(0.))).opacity(part.clamp(0., 1.))))
            }))
            .with_animation(("shake", self.refused), eased(Duration::from_millis(if self.refused == 0 { 1 } else { 420 })), {
                let far = if self.refused == 0 { 0. } else { 12. };
                move |this, part| this.relative().left(px(far * (part * std::f32::consts::TAU * 3.).sin() * (1. - part)))
            })
    }
}

pub struct PinPage { core: Entity<Core>, pin: Entity<PinBox>, seen: Restore, _subs: [Subscription; 2] }

impl Focusable for PinPage { fn focus_handle(&self, cx: &gpui::App) -> FocusHandle { self.pin.focus_handle(cx) } }

impl PinPage {
    pub fn new(core: &Entity<Core>, cx: &mut Context<Self>) -> Self {
        let pin = cx.new(PinBox::new);
        let subs = [
            cx.subscribe(&pin, |this, _, _: &Entered, cx| this.go(cx)),
            cx.observe(core, |this, core, cx| {
                let now = core.read(cx).restore.clone();
                if now != this.seen {
                    let stage = now.stage;
                    this.seen = now;
                    this.pin.update(cx, |pin, cx| if stage == 7 { pin.refuse(cx) } else if stage != 1 { pin.clear(cx) });
                }
                cx.notify();
            }),
        ];
        let seen = core.read(cx).restore.clone();
        Self { core: core.clone(), pin, seen, _subs: subs }
    }

    fn go(&mut self, cx: &mut Context<Self>) {
        let stage = self.core.read(cx).restore.stage;
        if !matches!(stage, 2 | 7) { return self.core.update(cx, |core, cx| core.restore_again(cx)); }
        let pin = self.pin.read(cx);
        if pin.full() { let digits = pin.digits(); self.core.update(cx, |core, cx| core.restore_with(digits, cx)); }
    }
}

/// What the page says below its heading, and whether something is under way.
fn words(restore: &Restore, ready: bool, trying: bool) -> (String, bool) {
    let left = restore.tries.map(|tries| if tries == 1 { "1 PIN try is left.".to_owned() } else { format!("{tries} PIN tries are left.") });
    match restore.stage {
        3 => ("Chat history can be restored on this computer. Older messages load when you scroll up in an end-to-end encrypted chat.".into(), false),
        _ if !ready => ("Connecting…".into(), true),
        0 | 1 if !trying => ("Checking your secure storage…".into(), true),
        1 => ("Restoring… Keep the app open.".into(), true),
        2 => (left.unwrap_or_default(), false),
        4 => ("This account has no secure storage, so there is nothing to restore.".into(), false),
        5 => ("Your secure storage has no PIN. This app can only restore with a PIN.".into(), false),
        6 => (format!("{} This app stops here so that you are not locked out. Restore in Messenger instead.", left.unwrap_or("Messenger does not say how many PIN tries are left.".into())), false),
        7 => (format!("Incorrect PIN. {}", left.unwrap_or_default()), false),
        8 => ("Messenger did not confirm adding this computer. Trying again sends the same request, so it is not added twice.".into(), false),
        _ if restore.why.is_empty() => ("Couldn’t restore your chats.".into(), false),
        _ => (format!("Couldn’t restore your chats ({}).", restore.why), false),
    }
}

impl Render for PinPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let (restore, ready, trying) = { let core = self.core.read(cx); (core.restore.clone(), core.online() && core.sealed == "online", core.trying) };
        let (words, waits) = words(&restore, ready, trying);
        // The cells stay while the PIN is tried, so that the page does not jump.
        let cells = ready && (matches!(restore.stage, 2 | 7) || restore.stage == 1 && trying);
        self.pin.update(cx, |pin, _| pin.busy = restore.stage == 1);
        let full = self.pin.read(cx).full();
        let go = match restore.stage { 2 | 7 | 1 if cells => Some("Restore now"), 8 | 9 if ready => Some("Try again"), _ => None };
        let can = restore.stage != 1 && (full || !cells);
        let done = matches!(restore.stage, 3..=6);
        div().size_full().flex().flex_col().items_center().justify_center().bg(colors.window).text_color(colors.ink).child(
            div().w(px(560.)).max_w_full().px(px(20.)).flex().flex_col().items_center().text_center()
                .child(div().size(px(64.)).rounded_full().bg(faded(colors.accent, 0.16)).flex().items_center().justify_center().child(icon("lock", px(28.), colors.accent)))
                .child(div().pt(px(20.)).child(heading(if cells { "Enter your PIN to restore your chat history" } else { "Restore chat history" }, px(22.))))
                .child(div().pt(px(10.)).max_w(px(430.)).text_color(colors.quiet).child("Personal chats are secured with end-to-end encryption, so you need to restore chat history when you switch devices."))
                .when(cells, |this| this.child(div().pt(px(28.)).child(self.pin.clone())))
                .child(div().pt(px(18.)).min_h(px(58.)).flex().flex_col().items_center().gap(px(12.)).text_color(if restore.stage == 7 && ready { colors.danger } else { colors.quiet })
                    .child(words).when(waits, |this| this.child(dots("restore", colors.quiet, 7.))))
                .child(div().pt(px(12.)).flex().gap(px(10.))
                    .child(wide("later", if done { "Done" } else { "Not now" }, colors.button, colors.ink).h(px(40.)).on_click(cx.listener(|this, _, _, cx| this.core.update(cx, |core, cx| core.restore_later(cx)))))
                    .when_some(go, |this, words| this.child(wide("restore-go", words, colors.fill, gpui::white()).h(px(40.)).when(!can, |this| this.opacity(0.45).cursor_default())
                        .on_click(cx.listener(move |this, _, _, cx| if can { this.go(cx) })))))
                .when(cells, |this| this.child(div().pt(px(22.)).text_size(px(12.)).text_color(colors.quiet)
                    .child("Restoring adds this computer to the devices of your secure storage. Pigeon can’t remove it again.")))
                .comes("pin-page", CALM, 0., 14.))
            .with_animation("pin-ground", eased(QUICK), |this, part| this.opacity(part))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_takes_six_digits_wherever_they_come_from() {
        let mut digits = String::new();
        put(&mut digits, "1");
        put(&mut digits, " 23-45 a");
        assert_eq!(digits, "12345");
        put(&mut digits, "6789");
        assert_eq!(digits, "123456");
    }

    #[test]
    fn the_page_says_how_many_tries_are_left() {
        let at = |stage, tries| words(&Restore { stage, tries, why: String::new() }, true, false).0;
        assert_eq!((at(2, Some(1)), at(7, Some(4)), at(2, None)), ("1 PIN try is left.".into(), "Incorrect PIN. 4 PIN tries are left.".into(), String::new()));
        assert_eq!(words(&Restore::default(), false, false), ("Connecting…".into(), true));
    }
}
