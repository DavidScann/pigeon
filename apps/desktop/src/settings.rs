//! What can be chosen for the whole app.

use crate::{
    core::Core, devices::Devices, look::faded, over::{self, Question}, parts::{heading, paint, person_face, round, switch, wide},
};
use crate::reach::{Follow, Reach};
use crate::scale::px;
use gpui::{App, Context, Entity, FontWeight, ScrollHandle, Subscription, Window, div, prelude::*};
use serde_json::json;

const KEYS: [(&str, &str); 9] = [
    ("Ctrl+K", "Search"), ("Ctrl+N", "New message"), ("Alt+↓  Alt+↑", "Next or previous chat"), ("Ctrl+1 … Ctrl+9", "Go to a chat"),
    ("↑", "Edit last message"), ("Ctrl++  Ctrl+−", "Zoom in or out"), ("Ctrl+0", "Reset zoom"), ("Ctrl+,", "Preferences"), ("Ctrl+Q", "Quit"),
];

pub struct Settings { core: Entity<Core>, scroll: ScrollHandle, devices: Option<Entity<Devices>>, _seen: Subscription }

impl Settings {
    pub fn open(core: &Entity<Core>, window: &mut Window, cx: &mut App) {
        let view = cx.new(|cx| Self { core: core.clone(), scroll: ScrollHandle::new(), devices: crate::wires::WORKS.then(|| cx.new(|cx| Devices::new(core, cx))), _seen: cx.observe(core, |_, _, cx| cx.notify()) });
        over::page(view, window, cx);
    }

    fn keep(&self, edit: impl FnOnce(&mut crate::keep::Saved), cx: &mut Context<Self>) { self.core.update(cx, |core, cx| { core.keep.change(edit); cx.notify(); }); }
}

impl Render for Settings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let (saved, me, account, sealed, restored) = { let core = self.core.read(cx); (core.keep.saved.clone(), core.me.clone(), core.place.account.to_string(), core.sealed.clone(), core.restore.stage == 3) };
        let part = |words: &'static str| div().pt(px(16.)).pb(px(4.)).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(colors.quiet).child(words);
        let row = |words: &'static str, more: &'static str| div().min_h(px(48.)).py(px(6.)).flex().items_center().gap(px(16.)).child(div().flex_1().min_w_0().child(words).when(!more.is_empty(), |this| this.child(div().text_size(px(13.)).text_color(colors.quiet).child(more))));
        let shade = |words: &'static str, dark: Option<bool>, cx: &mut Context<Self>| div().id(words).px(px(14.)).py(px(7.)).rounded(px(8.)).cursor_pointer().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).when(saved.dark == dark, |this| this.bg(colors.panel).shadow_sm()).child(words)
            .reach(gpui::Role::Button, format!("Dark mode: {words}"), colors.ink).on_click(cx.listener(move |this, _, _, cx| this.keep(|saved| saved.dark = dark, cx)));
        let mine = person_face(&self.core, &account, &me, 56., cx);
        let shades = div().p(px(3.)).flex().rounded(px(10.)).bg(colors.button).child(shade("Off", Some(false), cx)).child(shade("On", Some(true), cx)).child(shade("Automatic", None, cx));
        let body = div()
            .child(div().py(px(8.)).flex().items_center().gap(px(14.)).child(mine).child(heading(me.clone(), px(18.))))
            .child(part("Appearance"))
            .child(row("Dark mode", "").child(shades))
            .child(row("Zoom", "").child(div().flex().items_center().gap(px(8.))
                .child(round("smaller", "minus", 32., colors.ink, Some(colors.button), "Zoom out").on_click(cx.listener(|this, _, _, cx| this.core.update(cx, |core, cx| core.zoom(Some(false), cx)))))
                .child(div().w(px(52.)).text_center().child(format!("{}%", crate::scale::percent())))
                .child(round("larger", "plus", 32., colors.ink, Some(colors.button), "Zoom in").on_click(cx.listener(|this, _, _, cx| this.core.update(cx, |core, cx| core.zoom(Some(true), cx)))))))
            .child(row("Reduce motion", "Turn off most animations").child(switch("still", "Reduce motion", saved.still, cx).on_click(cx.listener(|this, _, _, cx| {
                this.keep(|saved| saved.still = !saved.still, cx);
                let still = this.core.read(cx).keep.saved.still;
                crate::motion::person_asks(still, cx);
            }))))
            .child(row("Notes and stories", "Show above your chats").child(switch("stories", "Notes and stories", saved.stories, cx).on_click(cx.listener(|this, _, _, cx| this.keep(|saved| saved.stories = !saved.stories, cx)))))
            .child(row("Convert emoticons", "Turn :) into 🙂 as you type").child(switch("emoticons", "Convert emoticons", saved.emoticons, cx).on_click(cx.listener(|this, _, _, cx| this.keep(|saved| saved.emoticons = !saved.emoticons, cx)))))
            .children(self.devices.clone().map(|devices| div().child(part("Audio and video")).child(devices)))
            .child(part("Notifications"))
            .child(row("Notifications", "").child(switch("notices", "Notifications", saved.notices, cx).on_click(cx.listener(|this, _, _, cx| this.keep(|saved| saved.notices = !saved.notices, cx)))))
            .child(row("Message previews", "Show names and messages in notifications").child(switch("previews", "Message previews", saved.previews, cx).on_click(cx.listener(|this, _, _, cx| this.keep(|saved| saved.previews = !saved.previews, cx)))))
            .child(row("Keep running when closed", "Keep getting messages in the background").child(switch("stays", "Keep running when closed", saved.stays, cx).on_click(cx.listener(|this, _, _, cx| this.keep(|saved| saved.stays = !saved.stays, cx)))))
            .child(part("Privacy"))
            .child(row("Active Status", "Show when you’re active and see when others are").child(switch("active", "Active Status", saved.active, cx).on_click(cx.listener(|this, _, _, cx| { this.keep(|saved| saved.active = !saved.active, cx); this.core.update(cx, |core, cx| core.tell_presence(cx)); }))))
            .child(row("Read receipts and typing indicators", "Let others see when you’ve read a message or are typing").child(switch("receipts", "Read receipts and typing indicators", saved.receipts, cx).on_click(cx.listener(|this, _, _, cx| {
                this.keep(|saved| saved.receipts = !saved.receipts, cx);
                let core = this.core.clone();
                let on = core.read(cx).keep.saved.receipts;
                core.read(cx).ask(cx, move |place| { let _ = place.chat("", json!({ "activity": { "share": on } })); }).detach();
            }))))
            .child(part("End-to-end encrypted chats"))
            .child(row("Encrypted chats", match sealed.as_str() { "online" => "On", "registering" | "not_registered" => "Turning on…", "failed" => "Couldn’t connect", _ => "Connecting…" })
                .map(|this| if restored { this.child(div().text_color(colors.quiet).child("Chat history restored")) } else {
                    this.child(wide("restore", "Restore chat history", colors.button, colors.ink).on_click(cx.listener(|this, _, window, cx| { over::close(window, cx); this.core.update(cx, |core, cx| core.ask_restore(cx)); }))) }))
            .child(part("Keyboard shortcuts"))
            .children(KEYS.map(|(keys, does)| div().h(px(32.)).flex().items_center().justify_between().child(does).child(div().text_size(px(13.)).text_color(colors.quiet).child(if cfg!(target_os = "macos") { keys.replace("Ctrl+", "⌘").replace("Alt+", "⌥") } else { keys.to_owned() }))))
            .child(div().pt(px(20.)).child(wide("log-out", "Log out", colors.button, colors.danger).on_click(cx.listener(|this, _, window, cx| {
                let core = this.core.clone();
                over::ask(Question { title: "Log out?".into(), text: "Your messages will be deleted from this computer. Encrypted messages that aren’t on another device will be lost.".into(), button: "Log out", danger: true, field: None,
                    act: Box::new(move |_, window, cx| { over::close(window, cx); core.update(cx, |core, cx| core.sign_out(cx)); }) }, window, cx);
            }))))
            .child(div().pt(px(20.)).text_size(px(12.)).text_color(faded(colors.quiet, 0.9)).child(format!("Pigeon {} · Not affiliated with Meta", env!("CARGO_PKG_VERSION"))));
        div().w(px(560.)).max_h_full().flex().flex_col().rounded(px(16.)).bg(colors.popup).text_color(colors.ink).overflow_hidden().shadow_lg()
            .child(div().flex_none().h(px(60.)).px(px(20.)).gap(px(8.)).flex().items_center()
                .child(div().flex_1().child(heading("Preferences", px(20.))))
                .child(round("close", "x", 34., colors.ink, Some(colors.button), "Close").on_click(|_, window, cx| { over::close(window, cx); })))
            .child(div().id("settings").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).follow(&self.scroll).px(px(20.)).pb(px(20.)).child(body))
    }
}
