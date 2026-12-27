//! Pigeon for the desktop. One window over the core that the phone apps have too.

/// Control, or Command on a Mac.
macro_rules! main_key {
    ($key:literal) => { if cfg!(target_os = "macos") { concat!("cmd-", $key) } else { concat!("ctrl-", $key) } };
}

mod brand;
mod chats;
mod core;
mod data;
#[cfg(feature = "demo")]
mod demo;
mod details;
mod emoji;
mod engine;
mod files;
mod icons;
mod input;
mod keep;
mod letters;
mod login;
mod look;
mod motion;
mod over;
mod parts;
mod people;
mod pick;
mod pin;
mod recent;
mod room;
mod row;
mod settings;
mod shelf;
mod shell;
mod stories;
mod story;
mod viewer;
mod when;

use crate::{core::{Core, Shared}, shell::{Find, NextChat, Preferences, PreviousChat, Quit, Shell, Write}};
use gpui::{App, AppContext, Bounds, KeyBinding, TitlebarOptions, WindowBounds, WindowDecorations, WindowOptions, px, size};

const ID: &str = "moe.saltcute.pigeon";

fn main() -> anyhow::Result<()> {
    let mut arguments = std::env::args().skip(1);
    let first = arguments.next();
    // Facebook's page runs in a process of its own, which ends with everything it holds.
    if first.as_deref() == Some(login::ARGUMENT) { return login::run(); }
    let demo = cfg!(feature = "demo") && first.as_deref() == Some("--demo");
    gpui_platform::application().with_assets(icons::Icons).run(move |cx| open(demo, cx));
    Ok(())
}

fn open(demo: bool, cx: &mut App) {
    cx.set_app_identity(ID, "Pigeon");
    letters::load(cx);
    input::bind_keys(cx);
    cx.bind_keys([
        KeyBinding::new(main_key!("k"), Find, None), KeyBinding::new(main_key!("f"), Find, None), KeyBinding::new(main_key!("n"), Write, None), KeyBinding::new(main_key!(","), Preferences, None),
        KeyBinding::new(main_key!("q"), Quit, None), KeyBinding::new("escape", shell::Close, Some("Pigeon")),
        KeyBinding::new("alt-down", NextChat, None), KeyBinding::new("alt-up", PreviousChat, None), KeyBinding::new("ctrl-tab", NextChat, None), KeyBinding::new("ctrl-shift-tab", PreviousChat, None),
    ]);
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_window_closed(|cx, _| if cx.windows().is_empty() { cx.quit(); }).detach();
    let core = cx.new(|cx| Core::new(demo, cx));
    cx.set_global(Shared(core.clone()));
    cx.on_system_notification_response(|response, cx| {
        let core = cx.global::<Shared>().0.clone();
        let thread = response.tag.to_string();
        if response.action_id.as_deref() == Some("read") { return core.update(cx, |core, cx| core.mark_read(&thread, cx)); }
        cx.activate(true);
        if let Some(window) = cx.windows().first() { let _ = window.update(cx, |_, window, _| window.activate_window()); }
        core.update(cx, |core, cx| core.show_thread(&thread, cx));
    });
    let bounds = Bounds::centered(None, size(px(1_280.), px(800.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)), window_min_size: Some(size(px(680.), px(460.))), app_id: Some(ID.into()), window_decorations: Some(WindowDecorations::Server),
        titlebar: Some(TitlebarOptions { title: Some("Pigeon".into()), ..TitlebarOptions::default() }), ..WindowOptions::default()
    };
    let opened = cx.open_window(options, move |window, cx| cx.new(|cx| Shell::new(core, window, cx)));
    cx.spawn(async move |cx| {
        if let Err(why) = opened.await { eprintln!("Pigeon could not open its window: {why:#}"); cx.update(|cx| cx.quit()); }
    }).detach();
    cx.activate(true);
}
