//! The app's one window: where it stood last, and the one process that has it. A second start brings the
//! window of the first forward, as two of them would write into one inbox.

use crate::{ID, core::Shared, keep, shell::Shell};
use futures::StreamExt;
use gpui::{AnyElement, App, Bounds, Decorations, MouseButton, Pixels, Rgba, Window, WindowBounds, WindowDecorations, WindowOptions, TitlebarOptions, div, point, prelude::*, px, size};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

const SMALLEST: (f32, f32) = (680., 460.);

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Frame { x: f32, y: f32, width: f32, height: f32, maximized: bool }

fn file(name: &str) -> Option<PathBuf> { Some(keep::base().ok()?.join(name)) }

impl Frame {
    pub fn of(window: &Window) -> Self {
        let (bounds, maximized) = match window.window_bounds() { WindowBounds::Windowed(bounds) => (bounds, false), WindowBounds::Maximized(bounds) | WindowBounds::Fullscreen(bounds) => (bounds, true) };
        Self { x: bounds.origin.x.into(), y: bounds.origin.y.into(), width: bounds.size.width.into(), height: bounds.size.height.into(), maximized }
    }

    pub fn keep(self) {
        let Some(file) = file("window.json").filter(|_| self.width >= SMALLEST.0 && self.height >= SMALLEST.1) else { return };
        if let Ok(bytes) = serde_json::to_vec(&self) { let _ = std::fs::write(file, bytes); }
    }

    fn last() -> Option<Self> { serde_json::from_slice(&std::fs::read(file("window.json")?).ok()?).ok() }

    /// Where it was, unless that screen is gone.
    fn place(self, screens: &[Bounds<Pixels>]) -> (Option<Bounds<Pixels>>, gpui::Size<Pixels>) {
        let bounds = Bounds::new(point(px(self.x), px(self.y)), size(px(self.width.max(SMALLEST.0)), px(self.height.max(SMALLEST.1))));
        (screens.iter().any(|screen| screen.contains(&bounds.center())).then_some(bounds), bounds.size)
    }
}

/// Where the system draws no title bar, as in GNOME.
pub fn bar(title: &str, ink: Rgba, window: &Window) -> Option<AnyElement> {
    use crate::scale::px;
    if !matches!(window.window_decorations(), Decorations::Client { .. }) || cfg!(target_os = "macos") { return None; }
    let key = |id: &'static str, name: &'static str, says: &'static str| crate::parts::round(id, name, 26., ink, None, says);
    Some(div().id("bar").flex_none().h(px(34.)).px(px(12.)).flex().items_center().justify_between().text_color(ink).text_size(px(13.))
        .on_mouse_down(MouseButton::Left, |event, window, _| if event.click_count == 2 { window.zoom_window() } else { window.start_window_move() })
        .child(title.to_owned()).child(div().flex().gap(px(6.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(key("minimize", "chevron-down", "Minimise").on_click(|_, window, _| window.minimize_window())).child(key("shut", "x", "Close").on_click(|_, window, _| window.remove_window()))).into_any_element())
}

/// Brings the window forward, or opens it when there is none.
pub fn show(cx: &mut App) {
    cx.activate(true);
    // That of a call is not the one.
    if let Some(window) = cx.windows().iter().find_map(|window| window.downcast::<Shell>()) { let _ = window.update(cx, |_, window, _| window.activate_window()); return; }
    let core = cx.global::<Shared>().0.clone();
    let last = if core.read(cx).demo { None } else { Frame::last() };
    let screens: Vec<_> = cx.displays().iter().map(|screen| screen.bounds()).collect();
    let (there, large) = last.map_or((None, size(px(1_280.), px(800.))), |last| last.place(&screens));
    let bounds = there.unwrap_or_else(|| Bounds::centered(None, large, cx));
    let options = WindowOptions {
        window_bounds: Some(if last.is_some_and(|last| last.maximized) { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }),
        window_min_size: Some(size(px(SMALLEST.0), px(SMALLEST.1))), app_id: Some(ID.into()), window_decorations: Some(WindowDecorations::Server),
        titlebar: Some(TitlebarOptions { title: Some("Pigeon".into()), ..TitlebarOptions::default() }), ..WindowOptions::default()
    };
    let opened = cx.open_window(options, move |window, cx| cx.new(|cx| Shell::new(core, window, cx)));
    cx.spawn(async move |cx| {
        if let Err(why) = opened.await { eprintln!("Pigeon could not open its window: {why:#}"); cx.update(|cx| cx.quit()); }
    }).detach();
}

/// Whether the app runs already. Then its window comes forward, and this process has nothing more to do.
#[cfg(unix)]
pub fn runs_already() -> bool { file("running").is_some_and(|file| std::os::unix::net::UnixStream::connect(file).is_ok()) }

/// Listens for later starts.
#[cfg(unix)]
pub fn listen(cx: &mut App) {
    let Some(file) = file("running") else { return };
    // Nobody answered there, so it was left by a process that is gone.
    let _ = std::fs::remove_file(&file);
    let bound = file.parent().map(std::fs::create_dir_all).and_then(|_| std::os::unix::net::UnixListener::bind(&file).ok());
    let Some(listener) = bound else { return };
    let (tell, mut told) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || for start in listener.incoming() { if start.is_err() || tell.unbounded_send(()).is_err() { return; } });
    cx.spawn(async move |cx| while told.next().await.is_some() { cx.update(show); }).detach();
}

/// Windows has no sockets in files that a new process could call, so the port is written there instead. Whoever
/// answers says who it is, as another program may have the port by now.
#[cfg(windows)]
const HELLO: &[u8; 6] = b"pigeon";

#[cfg(windows)]
pub fn runs_already() -> bool {
    use std::io::Read;
    let answer = || {
        let port: u16 = std::fs::read_to_string(file("running")?).ok()?.parse().ok()?;
        let wait = std::time::Duration::from_millis(500);
        let mut there = std::net::TcpStream::connect_timeout(&(std::net::Ipv4Addr::LOCALHOST, port).into(), wait).ok()?;
        there.set_read_timeout(Some(wait)).ok()?;
        let mut said = [0; HELLO.len()];
        there.read_exact(&mut said).ok()?;
        Some(said == *HELLO)
    };
    answer() == Some(true)
}

#[cfg(windows)]
pub fn listen(cx: &mut App) {
    use std::io::Write;
    let Some(file) = file("running") else { return };
    let Ok(listener) = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)) else { return };
    let Ok(address) = listener.local_addr() else { return };
    let _ = file.parent().map(std::fs::create_dir_all);
    if std::fs::write(file, address.port().to_string()).is_err() { return; }
    let (tell, mut told) = futures::channel::mpsc::unbounded();
    std::thread::spawn(move || for start in listener.incoming() {
        let Ok(mut start) = start else { return };
        if start.write_all(HELLO).is_ok() && tell.unbounded_send(()).is_err() { return; }
    });
    cx.spawn(async move |cx| while told.next().await.is_some() { cx.update(show); }).detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_comes_back_only_where_a_screen_is() {
        let screen = Bounds::new(point(px(0.), px(0.)), size(px(1920.), px(1080.)));
        let frame = Frame { x: 100., y: 50., width: 900., height: 100., maximized: false };
        let (there, large) = frame.place(&[screen]);
        assert_eq!((there.map(|there| there.origin), large), (Some(point(px(100.), px(50.))), size(px(900.), px(460.))));
        assert_eq!(Frame { x: 5_000., ..frame }.place(&[screen]).0, None);
    }
}
