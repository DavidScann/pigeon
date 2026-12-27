//! What can be chosen for the whole app, and the older messages of encrypted chats.

use crate::{
    core::Core, engine::Read, input::{TextBox, Typed}, look::faded, over::{self, Question}, parts::{dots, heading, paint, person_face, round, switch, wide}, people::line,
};
use gpui::{App, Context, Entity, FontWeight, Subscription, Task, Window, div, prelude::*, px};
use serde_json::{Value, json};
use std::time::Duration;

pub struct Settings { core: Entity<Core>, restore: Option<Restore>, _seen: Subscription }

/// The older messages lie in the account's secure storage, behind its PIN. The PIN is asked for each time
/// and never kept.
struct Restore { stage: i64, tries: Option<i64>, why: String, looking: bool, pin: Entity<TextBox>, _watch: Task<()>, _typed: Subscription }

impl Settings {
    pub fn open(core: &Entity<Core>, window: &mut Window, cx: &mut App) {
        let view = cx.new(|cx| Self { core: core.clone(), restore: None, _seen: cx.observe(core, |_, _, cx| cx.notify()) });
        over::page(view, window, cx);
    }

    fn keep(&self, edit: impl FnOnce(&mut crate::keep::Saved), cx: &mut Context<Self>) { self.core.update(cx, |core, cx| { core.keep.change(edit); cx.notify(); }); }

    fn begin_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pin = line("Enter your PIN", cx);
        let typed = cx.subscribe_in(&pin, window, |this, _, typed, window, cx| match typed { Typed::Submit => this.press(window, cx), Typed::Leave => { this.restore = None; cx.notify(); } _ => cx.notify() });
        let core = self.core.clone();
        let watch = cx.spawn(async move |this, cx| loop {
            let state = core.update(cx, |core, cx| core.ask(cx, |place| place.chat("", json!({ "restore_state": {} })))).await;
            let alive = this.update(cx, |this, cx| {
                if let (Some(restore), Ok(state)) = (&mut this.restore, state) {
                    let next = (state.number("stage"), state["tries"].as_i64(), state.text("why").to_owned());
                    if (restore.stage, restore.tries, &restore.why) != (next.0, next.1, &next.2) { (restore.stage, restore.tries, restore.why) = next; cx.notify(); }
                }
            });
            if alive.is_err() { return; }
            cx.background_executor().timer(Duration::from_millis(600)).await;
        });
        self.restore = Some(Restore { stage: 0, tries: None, why: String::new(), looking: true, pin, _watch: watch, _typed: typed });
        cx.notify();
    }

    fn press(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(restore) = &mut self.restore else { return };
        if !matches!(restore.stage, 2 | 7) {
            restore.looking = restore.stage != 8;
            let what = if restore.stage == 8 { json!({ "restore_settle": {} }) } else { json!({ "restore_look": {} }) };
            return self.start(what, cx);
        }
        let digits: String = restore.pin.read(cx).text().chars().filter(char::is_ascii_digit).collect();
        if digits.len() != 6 { return self.core.update(cx, |core, cx| core.say("The PIN has six digits.", cx)); }
        let tries = restore.tries.map(|tries| format!("{tries} ")).unwrap_or_default();
        let this = cx.entity();
        over::ask(Question {
            title: "Add this computer to your secure storage?".into(),
            text: format!("This uses one of your {tries}PIN tries. If the PIN is right, this computer is added to the devices of your secure storage. This app can’t remove it again."),
            button: "Restore now", danger: false, field: None,
            act: Box::new(move |_, window, cx| this.update(cx, |this, cx| {
                if let Some(restore) = &mut this.restore { restore.looking = false; restore.pin.update(cx, |pin, cx| pin.set("", window, cx)); }
                this.start(json!({ "restore_pin": { "pin": digits } }), cx);
            })),
        }, window, cx);
    }

    fn start(&mut self, what: Value, cx: &mut Context<Self>) {
        let begun = self.core.read(cx).ask(cx, move |place| place.chat("", what).is_ok_and(|answer| answer.flag("started")));
        cx.spawn(async move |this, cx| if !begun.await { let _ = this.update(cx, |this, cx| this.core.update(cx, |core, cx|
            core.say("That could not be started. Check the connection. A PIN that was just refused is not tried again.", cx))); }).detach();
    }

    fn restoring(&self, restore: &Restore, cx: &mut Context<Self>) -> gpui::Div {
        let colors = paint(cx);
        let ready = { let core = self.core.read(cx); core.online() && core.sealed == "online" };
        let left = restore.tries.map(|tries| if tries == 1 { "1 PIN try is left.".to_owned() } else { format!("{tries} PIN tries are left.") });
        let words = match restore.stage {
            _ if !ready => "Connect to Messenger, with encrypted chats turned on, to restore.".into(),
            1 if restore.looking => "Checking your secure storage…".into(),
            1 => "Restoring… Keep the app open.".into(),
            2 => left.unwrap_or_default(),
            3 => "Chat history can be restored on this computer. Older messages load when you scroll up in an end-to-end encrypted chat.".into(),
            4 => "This account has no secure storage, so there is nothing to restore.".into(),
            5 => "Your secure storage has no PIN. This app can only restore with a PIN.".into(),
            6 => format!("{} This app stops here so that you are not locked out. Restore in Messenger instead.", left.unwrap_or("Messenger does not say how many PIN tries are left.".into())),
            7 => format!("Incorrect PIN. {}", left.unwrap_or_default()),
            8 => "Messenger did not confirm adding this computer. Trying again sends the same request, so it is not added twice.".into(),
            9 if restore.why.is_empty() => "Couldn’t restore your chats.".into(),
            9 => format!("Couldn’t restore your chats ({}).", restore.why),
            _ => String::new(),
        };
        let button = match restore.stage { _ if !ready => None, 0 => Some("Continue"), 2 | 7 => Some("Restore now"), 8 | 9 => Some("Try again"), _ => None };
        div().p(px(20.)).flex().flex_col().items_center().gap(px(16.)).text_center().child(heading("Restore chat history", px(19.)))
            .child(div().text_color(colors.quiet).child("Personal chats are secured with end-to-end encryption, so you need to restore chat history when you switch devices."))
            .when(ready && matches!(restore.stage, 2 | 7), |this| this.child(div().w(px(200.)).px(px(12.)).py(px(9.)).rounded(px(8.)).bg(colors.field).child(restore.pin.clone())))
            .when(!words.is_empty(), |this| this.child(words)).when(ready && restore.stage == 1, |this| this.child(dots("restore", colors.quiet, 7.)))
            .when_some(button, |this, words| this.child(wide("restore-go", words, colors.fill, gpui::white()).on_click(cx.listener(|this, _, window, cx| this.press(window, cx)))))
    }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let (saved, me, account, sealed) = { let core = self.core.read(cx); (core.keep.saved.clone(), core.me.clone(), core.place.account.to_string(), core.sealed.clone()) };
        let part = |words: &'static str| div().pt(px(16.)).pb(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(colors.quiet).child(words);
        let row = |words: &'static str, more: &'static str| div().min_h(px(48.)).py(px(6.)).flex().items_center().gap(px(16.)).child(div().flex_1().min_w_0().child(words).when(!more.is_empty(), |this| this.child(div().text_size(px(13.)).text_color(colors.quiet).child(more))));
        let shade = |words: &'static str, dark: Option<bool>, cx: &mut Context<Self>| div().id(words).px(px(14.)).py(px(7.)).rounded(px(8.)).cursor_pointer().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).when(saved.dark == dark, |this| this.bg(colors.panel).shadow_sm()).child(words)
            .on_click(cx.listener(move |this, _, _, cx| this.keep(|saved| saved.dark = dark, cx)));
        let mine = person_face(&self.core, &account, &me, 56., cx);
        let shades = div().p(px(3.)).flex().rounded(px(10.)).bg(colors.button).child(shade("Off", Some(false), cx)).child(shade("On", Some(true), cx)).child(shade("Automatic", None, cx));
        let body = match &self.restore { Some(restore) => self.restoring(restore, cx), None => div()
            .child(div().py(px(8.)).flex().items_center().gap(px(14.)).child(mine).child(heading(me.clone(), px(18.))))
            .child(part("Appearance"))
            .child(row("Dark mode", "").child(shades))
            .child(row("Reduce motion", "Pages, menus and messages come up without moving").child(switch("still", saved.still, cx).on_click(cx.listener(|this, _, _, cx| {
                this.keep(|saved| saved.still = !saved.still, cx);
                let still = this.core.read(cx).keep.saved.still;
                cx.set_reduce_motion(still);
            }))))
            .child(part("Notifications"))
            .child(row("Notifications", "While Pigeon is open").child(switch("notices", saved.notices, cx).on_click(cx.listener(|this, _, _, cx| this.keep(|saved| saved.notices = !saved.notices, cx)))))
            .child(row("Message previews", "Show who wrote and what").child(switch("previews", saved.previews, cx).on_click(cx.listener(|this, _, _, cx| this.keep(|saved| saved.previews = !saved.previews, cx)))))
            .child(part("Privacy"))
            .child(row("Active Status", "Show when you’re active, and see when others are").child(switch("active", saved.active, cx).on_click(cx.listener(|this, _, _, cx| { this.keep(|saved| saved.active = !saved.active, cx); this.core.update(cx, |core, cx| core.tell_presence(cx)); }))))
            .child(row("Read receipts and typing", "Others see when you have read a message or are typing").child(switch("receipts", saved.receipts, cx).on_click(cx.listener(|this, _, _, cx| {
                this.keep(|saved| saved.receipts = !saved.receipts, cx);
                let core = this.core.clone();
                let on = core.read(cx).keep.saved.receipts;
                core.read(cx).ask(cx, move |place| { let _ = place.chat("", json!({ "activity": { "share": on } })); }).detach();
            }))))
            .child(part("End-to-end encrypted chats"))
            .child(row("Encrypted chats", match sealed.as_str() { "online" => "On", "registering" | "not_registered" => "Turning on…", "failed" => "Couldn’t connect", _ => "Connecting…" })
                .child(wide("restore", "Restore chat history", colors.button, colors.ink).on_click(cx.listener(|this, _, window, cx| this.begin_restore(window, cx)))))
            .child(div().pt(px(20.)).child(wide("log-out", "Log out", colors.button, colors.danger).on_click(cx.listener(|this, _, window, cx| {
                let core = this.core.clone();
                over::ask(Question { title: "Log out?".into(), text: "Everything this app keeps on this computer is deleted, also encrypted messages that no other device has. This computer is taken off your account’s encrypted chats.".into(), button: "Log out", danger: true, field: None,
                    act: Box::new(move |_, window, cx| { over::close(window, cx); core.update(cx, |core, cx| core.sign_out(cx)); }) }, window, cx);
            }))))
            .child(div().pt(px(20.)).text_size(px(12.)).text_color(faded(colors.quiet, 0.9)).child(format!("Pigeon {} for the desktop. Not made by, or connected with, Meta.", env!("CARGO_PKG_VERSION")))) };
        let inside = self.restore.is_some();
        div().w(px(560.)).max_h_full().flex().flex_col().rounded(px(16.)).bg(colors.popup).text_color(colors.ink).overflow_hidden().shadow_lg()
            .child(div().flex_none().h(px(60.)).px(px(20.)).gap(px(8.)).flex().items_center()
                .when(inside, |this| this.child(round("back", "chevron-left", 34., colors.ink, None, "Back").on_click(cx.listener(|this, _, _, cx| { this.restore = None; cx.notify(); }))))
                .child(div().flex_1().child(heading(if inside { "" } else { "Preferences" }, px(20.))))
                .child(round("close", "x", 34., colors.ink, Some(colors.button), "Close").on_click(|_, window, cx| { over::close(window, cx); })))
            .child(div().id("settings").flex_1().min_h_0().overflow_y_scroll().px(px(20.)).pb(px(20.)).child(body))
    }
}
