//! Pigeon for the desktop. One window over the core that the phone apps have too.
// No console window beside the app on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

/// Control, or Command on a Mac.
macro_rules! main_key {
    ($key:literal) => { if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) } };
}

mod accounts;
mod brand;
mod call;
mod calls;
mod chats;
mod clip;
mod columns;
mod core;
#[cfg(feature = "demo")]
mod demo;
mod details;
mod devices;
mod emoji;
mod engine;
mod faces;
mod files;
mod glide;
mod film;
mod fold;
mod frame;
mod icons;
mod input;
mod keep;
mod letters;
mod login;
mod look;
mod loops;
mod motion;
mod over;
mod parts;
mod people;
mod pick;
mod pin;
mod preview;
mod reach;
mod recent;
mod room;
mod row;
mod scale;
mod select;
mod settings;
mod shelf;
mod sharp;
mod shell;
mod song;
mod sounds;
mod stories;
mod story;
mod viewer;
#[cfg_attr(not(any(target_os = "linux", windows)), path = "wires_none.rs")]
mod wires;

use messenger_app::{data, when};
use crate::{core::{Core, Shared}, shell::{Find, Larger, NextChat, NextKey, Preferences, PreviousChat, PreviousKey, Quit, Smaller, Usual, Write}};
use gpui::{App, AppContext, KeyBinding, QuitMode};

const ID: &str = "moe.saltcute.pigeon";

/// Room for a decoded photo goes back to the system as soon as it is let go of. By itself glibc learns from the first
/// large ones to keep it, for each thread that ever read a photo.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn give_back() {
    unsafe extern "C" { fn mallopt(what: std::ffi::c_int, value: std::ffi::c_int) -> std::ffi::c_int; }
    const M_MMAP_THRESHOLD: std::ffi::c_int = -3;
    // SAFETY: glibc's own function with one of its settings, before there is a second thread.
    unsafe { mallopt(M_MMAP_THRESHOLD, 1 << 20); }
}

fn main() -> anyhow::Result<()> {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    give_back();
    let mut arguments = std::env::args().skip(1);
    let first = arguments.next();
    // Facebook's page runs in a process of its own, which ends with everything it holds.
    if first.as_deref() == Some(login::ARGUMENT) { return login::run(); }
    let demo = cfg!(feature = "demo") && first.as_deref() == Some("--demo");
    if !demo && frame::runs_already() { return Ok(()); }
    let app = gpui_platform::application().with_assets(icons::Icons).with_quit_mode(QuitMode::Explicit);
    app.on_reopen(frame::show);
    app.run(move |cx| open(demo, cx));
    Ok(())
}

fn open(demo: bool, cx: &mut App) {
    cx.set_app_identity(ID, "Pigeon");
    letters::load(cx);
    input::bind_keys(cx);
    #[cfg(target_os = "linux")]
    motion::follow_system(cx);
    cx.bind_keys([
        KeyBinding::new(main_key!("k"), Find, None), KeyBinding::new(main_key!("f"), Find, None), KeyBinding::new(main_key!("n"), Write, None), KeyBinding::new(main_key!(","), Preferences, None),
        KeyBinding::new(main_key!("c"), input::Copy, Some("Pigeon")), KeyBinding::new(main_key!("v"), input::Paste, Some("Pigeon")), KeyBinding::new(main_key!("q"), Quit, None), KeyBinding::new("escape", shell::Close, Some("Pigeon")),
        KeyBinding::new("alt-down", NextChat, None), KeyBinding::new("alt-up", PreviousChat, None), KeyBinding::new("ctrl-tab", NextChat, None), KeyBinding::new("ctrl-shift-tab", PreviousChat, None),
        // Plus is on the key of the equals sign on many keyboards, and has one of its own on others.
        KeyBinding::new(main_key!("="), Larger, None), KeyBinding::new(main_key!("+"), Larger, None), KeyBinding::new(main_key!("shift-="), Larger, None), KeyBinding::new(main_key!("shift-+"), Larger, None),
        KeyBinding::new(main_key!("-"), Smaller, None), KeyBinding::new(main_key!("0"), Usual, None),
        KeyBinding::new("tab", NextKey, None), KeyBinding::new("shift-tab", PreviousKey, None),
    ]);
    cx.on_action(|_: &Quit, cx| calls::quit(cx));
    cx.on_window_closed(|cx, _| {
        if !cx.windows().is_empty() { return; }
        let core = cx.global::<Shared>().0.clone();
        if !core.update(cx, |core, cx| core.closed(cx)) { calls::quit(cx); }
    }).detach();
    let core = cx.new(|cx| Core::new(demo, cx));
    cx.set_global(Shared(core.clone()));
    cx.on_system_notification_response(|response, cx| {
        let core = cx.global::<Shared>().0.clone();
        let thread = response.tag.to_string();
        if core.update(cx, |core, cx| core.call_notice(&thread, response.action_id.as_deref(), cx)) { return; }
        if response.action_id.as_deref() == Some("read") { return core.update(cx, |core, cx| core.mark_read(&thread, cx)); }
        frame::show(cx);
        core.update(cx, |core, cx| core.show_thread(&thread, cx));
    });
    if !demo { frame::listen(cx); }
    frame::show(cx);
}
