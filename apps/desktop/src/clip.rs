//! Photos and files on the clipboard. Under Wayland GPUI offers only text to other apps, and of what they offer it reads
//! the text before a photo, and files not at all. So there both go over a listener of its own, on the connection of
//! GPUI's window.

use gpui::{App, ClipboardItem, Image, ImageFormat, Task, Window};
use std::path::PathBuf;

fn item(format: ImageFormat, bytes: Vec<u8>) -> ClipboardItem { ClipboardItem::new_image(&Image::from_bytes(format, bytes)) }

/// Puts a PNG on the clipboard. False when the system does not take it.
pub fn put(png: Vec<u8>, window: &Window, cx: &mut App) -> bool {
    #[cfg(target_os = "linux")]
    if let Some(taken) = wayland::put(item(ImageFormat::Png, png.clone()), vec![("image/png", png.clone())], window, cx) { return taken; }
    let _ = window;
    cx.write_to_clipboard(item(ImageFormat::Png, png));
    true
}

/// Whether other apps can be given a file here.
pub fn gives_files(window: &Window) -> bool {
    #[cfg(target_os = "linux")]
    return wayland::here(window);
    #[cfg(not(target_os = "linux"))]
    { let _ = window; false }
}

/// Puts a file on the clipboard, as a file manager does, with a PNG of it for those who want a picture.
pub fn put_file(file: PathBuf, png: Option<Vec<u8>>, window: &Window, cx: &mut App) -> bool {
    #[cfg(target_os = "linux")]
    {
        let address = uris::write(&file);
        let mut kinds = vec![("text/uri-list", format!("{address}\r\n").into_bytes()), ("x-special/gnome-copied-files", format!("copy\n{address}").into_bytes()),
            ("text/plain;charset=utf-8", file.to_string_lossy().into_owned().into_bytes())];
        kinds.extend(png.map(|png| ("image/png", png)));
        wayland::put(files(vec![file]), kinds, window, cx).unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    { let _ = (file, png, window, cx); false }
}

#[cfg(target_os = "linux")]
fn files(paths: Vec<PathBuf>) -> ClipboardItem {
    ClipboardItem { entries: vec![gpui::ClipboardEntry::ExternalPaths(gpui::ExternalPaths(paths.into_iter().collect()))] }
}

/// What is on the clipboard. What this app put there is not asked for around the corner: it would wait for itself.
pub fn take(cx: &App) -> Option<ClipboardItem> {
    #[cfg(target_os = "linux")]
    if let Some(held) = wayland::held() { return Some(held); }
    cx.read_from_clipboard()
}

/// A photo or files that another app offers and [`take`] would not find. They come once that app has handed them over.
pub fn take_other(window: &Window, cx: &App) -> Option<Task<Option<ClipboardItem>>> {
    #[cfg(target_os = "linux")]
    return wayland::take(window, cx);
    #[cfg(not(target_os = "linux"))]
    { let _ = (window, cx); None }
}

/// Files as addresses, one on each line.
#[cfg(target_os = "linux")]
mod uris {
    use std::{ffi::OsString, os::unix::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}};

    pub fn write(file: &Path) -> String {
        file.as_os_str().as_bytes().iter().fold("file://".to_owned(), |mut all, sign| {
            if sign.is_ascii_alphanumeric() || b"/-._~".contains(sign) { all.push(char::from(*sign)); } else { all.push_str(&format!("%{sign:02X}")); }
            all
        })
    }

    pub fn read(list: &str) -> Vec<PathBuf> {
        list.lines().filter_map(|line| {
            let path = line.trim().strip_prefix("file://")?;
            // Some name this computer before the path.
            let path = &path.as_bytes()[path.find('/')?..];
            let (mut bytes, mut at) = (Vec::with_capacity(path.len()), 0);
            while at < path.len() {
                let code = (path[at] == b'%').then(|| path.get(at + 1..at + 3)).flatten().and_then(|code| u8::from_str_radix(std::str::from_utf8(code).ok()?, 16).ok());
                bytes.push(code.unwrap_or(path[at]));
                at += if code.is_some() { 3 } else { 1 };
            }
            Some(PathBuf::from(OsString::from_vec(bytes)))
        }).collect()
    }
}

/// Whether text that comes with a photo only says where the photo is from. Else a table or a page was copied, and the
/// photo is a picture of it.
#[cfg(any(target_os = "linux", test))]
fn only_names(text: &str) -> bool {
    let text = text.trim();
    text.is_empty() || !text.contains(char::is_whitespace) && ["https://", "http://", "file://", "data:", "blob:"].iter().any(|start| text.starts_with(start))
}

#[cfg(target_os = "linux")]
mod wayland {
    use super::{files, item, only_names, uris};
    use gpui::{App, ClipboardItem, ImageFormat, Task, Window};
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use std::{cell::RefCell, io::{PipeReader, Read, Write}, os::fd::AsFd, sync::Arc, time::Duration};
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, backend::Backend, delegate_noop, event_created_child, globals::{GlobalList, GlobalListContents, registry_queue_init},
        protocol::{wl_data_device::{self, WlDataDevice}, wl_data_device_manager::WlDataDeviceManager, wl_data_offer::{self, WlDataOffer}, wl_data_source::{self, WlDataSource}, wl_keyboard::{self, WlKeyboard}, wl_pointer::{self, WlPointer}, wl_registry::WlRegistry, wl_seat::WlSeat},
    };

    const FILES: &str = "text/uri-list";
    /// One that moves first: with it there is often a still one.
    const PHOTOS: [ImageFormat; 4] = [ImageFormat::Gif, ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Webp];
    const TEXTS: [&str; 2] = ["text/plain;charset=utf-8", "UTF8_STRING"];
    /// Far more than Messenger takes.
    const MOST: u64 = 256 << 20;
    /// How often it is looked whether another app wants what is offered.
    const LOOKS: Duration = Duration::from_millis(100);

    /// What this app offers: for itself, and for the others in each kind that they may ask for.
    struct Goods { item: ClipboardItem, kinds: Vec<(&'static str, Vec<u8>)> }

    #[derive(Default)]
    struct State {
        /// Of the newest sign that this app is the one in use. The system asks for it.
        serial: Option<u32>,
        offered: Option<(WlDataSource, Arc<Goods>)>,
        /// What others offer, with its kinds, while it is looked at.
        others: Vec<(WlDataOffer, Vec<String>)>,
        chosen: Option<WlDataOffer>,
    }

    struct Line { connection: Connection, globals: GlobalList, queue: EventQueue<State>, state: State }

    // Never closed: the connection is GPUI's.
    thread_local! { static LINE: RefCell<Option<&'static RefCell<Line>>> = const { RefCell::new(None) }; }

    fn line(window: &Window) -> Option<&'static RefCell<Line>> {
        if let Some(line) = LINE.with_borrow(|line| *line) { return Some(line); }
        let RawDisplayHandle::Wayland(display) = window.display_handle().ok()?.as_raw() else { return None };
        // SAFETY: GPUI keeps this connection open for as long as the app runs, and all of this is on its thread.
        let backend = unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
        let connection = Connection::from_backend(backend);
        let (globals, queue) = registry_queue_init::<State>(&connection).ok()?;
        let line = &*Box::leak(Box::new(RefCell::new(Line { connection, globals, queue, state: State::default() })));
        LINE.set(Some(line));
        Some(line)
    }

    impl Line {
        fn offer(&mut self, goods: Goods) -> Option<()> {
            let on = self.queue.handle();
            let seat: WlSeat = self.globals.bind(&on, 1..=3, ()).ok()?;
            let manager: WlDataDeviceManager = self.globals.bind(&on, 1..=3, ()).ok()?;
            // A new listener is told at once whether this app has the keys and the pointer, and gets a serial with it.
            self.state.serial = None;
            let (keys, pointer) = (seat.get_keyboard(&on, ()), seat.get_pointer(&on, ()));
            self.queue.roundtrip(&mut self.state).ok()?;
            let serial = self.state.serial;
            if keys.version() >= 3 { keys.release(); }
            if pointer.version() >= 3 { pointer.release(); }
            let source = manager.create_data_source(&on, ());
            for (kind, _) in &goods.kinds { source.offer((*kind).into()); }
            let device = manager.get_data_device(&seat, &on, ());
            device.set_selection(Some(&source), serial?);
            let last = self.state.offered.replace((source, Arc::new(goods)));
            self.queue.roundtrip(&mut self.state).ok()?;
            if let Some((last, _)) = last { last.destroy(); }
            if device.version() >= 2 { device.release(); }
            self.leave();
            // Taken back at once when the system refuses it.
            self.state.offered.is_some().then_some(())
        }

        fn leave(&mut self) {
            self.state.chosen = None;
            for (offer, _) in self.state.others.drain(..) { offer.destroy(); }
            let _ = self.connection.flush();
        }

        /// Asks another app for its files, or its photo and the text beside it.
        fn ask(&mut self) -> Option<Asked> {
            let on = self.queue.handle();
            let seat: WlSeat = self.globals.bind(&on, 1..=3, ()).ok()?;
            let manager: WlDataDeviceManager = self.globals.bind(&on, 1..=3, ()).ok()?;
            // A new listener is told at once what is on the clipboard.
            let device = manager.get_data_device(&seat, &on, ());
            let heard = self.queue.roundtrip(&mut self.state).is_ok();
            if device.version() >= 2 { device.release(); }
            let asked = heard.then(|| {
                let (offer, kinds) = self.state.others.iter().find(|other| self.state.chosen.as_ref() == Some(&other.0))?;
                let has = |kind: &str| kinds.iter().any(|one| one == kind);
                // Its own text, which GPUI has.
                if has(&format!("pid/{}", std::process::id())) { return None; }
                let receive = |kind: &str| {
                    let (from, to) = std::io::pipe().ok()?;
                    offer.receive(kind.into(), to.as_fd());
                    // Sent before this end is closed here.
                    self.connection.flush().ok()?;
                    Some(from)
                };
                if has(FILES) { return receive(FILES).map(Asked::Files); }
                let photo = PHOTOS.into_iter().find(|photo| has(photo.mime_type()))?;
                let text = TEXTS.into_iter().find(|text| has(text)).and_then(receive);
                Some(Asked::Photo(photo, receive(photo.mime_type())?, text))
            }).flatten();
            self.leave();
            asked
        }

        /// Hands it to whoever asked since. False once something else was copied.
        fn look(&mut self) -> bool {
            let heard = self.queue.dispatch_pending(&mut self.state).is_ok();
            let _ = self.connection.flush();
            heard && self.state.offered.is_some()
        }
    }

    enum Asked { Files(PipeReader), Photo(ImageFormat, PipeReader, Option<PipeReader>) }

    impl Asked {
        fn read(self) -> Option<ClipboardItem> {
            let all = |from: PipeReader| { let mut bytes = Vec::new(); from.take(MOST).read_to_end(&mut bytes).ok().map(|_| bytes) };
            match self {
                Self::Files(list) => Some(uris::read(&String::from_utf8_lossy(&all(list)?))).filter(|paths| !paths.is_empty()).map(files),
                Self::Photo(format, photo, text) => {
                    let text = text.and_then(all).map(|text| String::from_utf8_lossy(&text).replace("\r\n", "\n")).filter(|text| !only_names(text));
                    if let Some(text) = text { return Some(ClipboardItem::new_string(text)); }
                    all(photo).filter(|photo| !photo.is_empty()).map(|photo| item(format, photo))
                }
            }
        }
    }

    pub fn here(window: &Window) -> bool { line(window).is_some() }

    pub fn take(window: &Window, cx: &App) -> Option<Task<Option<ClipboardItem>>> {
        if held().is_some() { return None; }
        let asked = line(window)?.borrow_mut().ask()?;
        // Aside: the other app may take its time.
        let read = crate::engine::aside(move || asked.read());
        Some(cx.background_executor().spawn(async move { read.await.ok().flatten() }))
    }

    /// Nothing when this is not Wayland.
    pub fn put(item: ClipboardItem, kinds: Vec<(&'static str, Vec<u8>)>, window: &Window, cx: &mut App) -> Option<bool> {
        let line = line(window)?;
        let before = line.borrow().state.offered.is_some();
        if line.borrow_mut().offer(Goods { item, kinds }).is_none() { return Some(false); }
        if !before {
            cx.spawn(async move |cx| while line.borrow_mut().look() { cx.background_executor().timer(LOOKS).await; }).detach();
        }
        Some(true)
    }

    pub fn held() -> Option<ClipboardItem> {
        let line = LINE.with_borrow(|line| *line)?;
        let mut line = line.borrow_mut();
        line.look().then(|| line.state.offered.as_ref().map(|offered| offered.1.item.clone())).flatten()
    }

    impl Dispatch<WlDataSource, ()> for State {
        fn event(state: &mut Self, source: &WlDataSource, event: wl_data_source::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            let Some((ours, goods)) = state.offered.as_ref().filter(|offered| offered.0 == *source) else { return };
            match event {
                // Aside, since the other app reads at its own pace.
                wl_data_source::Event::Send { mime_type, fd } => {
                    let goods = goods.clone();
                    std::thread::spawn(move || if let Some((_, bytes)) = goods.kinds.iter().find(|one| one.0 == mime_type) { let _ = std::fs::File::from(fd).write_all(bytes); });
                }
                wl_data_source::Event::Cancelled => { ours.destroy(); state.offered = None; }
                _ => {}
            }
        }
    }

    impl Dispatch<WlKeyboard, ()> for State {
        fn event(state: &mut Self, _: &WlKeyboard, event: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let wl_keyboard::Event::Enter { serial, .. } = event { state.serial = Some(serial); }
        }
    }

    impl Dispatch<WlPointer, ()> for State {
        fn event(state: &mut Self, _: &WlPointer, event: wl_pointer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let wl_pointer::Event::Enter { serial, .. } = event { state.serial = Some(serial); }
        }
    }

    impl Dispatch<WlDataDevice, ()> for State {
        fn event(state: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            match event {
                wl_data_device::Event::DataOffer { id } => state.others.push((id, Vec::new())),
                wl_data_device::Event::Selection { id } => state.chosen = id,
                _ => {}
            }
        }
        event_created_child!(State, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
    }

    impl Dispatch<WlDataOffer, ()> for State {
        fn event(state: &mut Self, offer: &WlDataOffer, event: wl_data_offer::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            if let wl_data_offer::Event::Offer { mime_type } = event && let Some(other) = state.others.iter_mut().find(|other| other.0 == *offer) { other.1.push(mime_type); }
        }
    }

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    delegate_noop!(State: ignore WlSeat);
    delegate_noop!(State: WlDataDeviceManager);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn files_come_from_addresses_and_go_back() {
        let list = "# from a file manager\r\nfile:///home/me/M%C3%A8o%20con.png\r\nfile://here/tmp/100%25.txt\r\nhttps://example.com/a.png\r\n";
        assert_eq!(uris::read(list), [PathBuf::from("/home/me/Mèo con.png"), PathBuf::from("/tmp/100%.txt")]);
        for path in ["/tmp/100% Mèo & 🐦.gif", "/a#b?c.txt"] { assert_eq!(uris::read(&uris::write(std::path::Path::new(path))), [PathBuf::from(path)]); }
        assert!(uris::read("plain words").is_empty());
    }

    #[test]
    fn a_table_is_pasted_as_text_and_a_photo_with_its_address_as_a_photo() {
        assert!(only_names("") && only_names("https://example.com/cat.png\n") && only_names("data:image/png;base64,AAAA"));
        assert!(!only_names("Name\tPrice\nTea\t2") && !only_names("https://example.com is down"));
    }
}
