//! Photos on the clipboard. GPUI offers only text to other apps under Wayland, so there a photo is offered here,
//! over the connection of GPUI's own window.

use gpui::{App, ClipboardItem, Image, ImageFormat, Window};

fn item(png: Vec<u8>) -> ClipboardItem { ClipboardItem::new_image(&Image::from_bytes(ImageFormat::Png, png)) }

/// Puts a PNG on the clipboard. False when the system does not take it.
pub fn put(png: Vec<u8>, window: &Window, cx: &mut App) -> bool {
    #[cfg(target_os = "linux")]
    if let Some(taken) = wayland::put(&png, window, cx) { return taken; }
    let _ = window;
    cx.write_to_clipboard(item(png));
    true
}

/// What is on the clipboard. A photo from here is not asked for around the corner: this app would wait for itself.
pub fn take(cx: &App) -> Option<ClipboardItem> {
    #[cfg(target_os = "linux")]
    if let Some(png) = wayland::held() { return Some(item(png)); }
    cx.read_from_clipboard()
}

#[cfg(target_os = "linux")]
mod wayland {
    use gpui::{App, Window};
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
    use std::{cell::RefCell, io::Write, sync::Arc, time::Duration};
    use wayland_client::{
        Connection, Dispatch, EventQueue, Proxy, QueueHandle, backend::Backend, delegate_noop, event_created_child, globals::{GlobalList, GlobalListContents, registry_queue_init},
        protocol::{wl_data_device::{self, WlDataDevice}, wl_data_device_manager::WlDataDeviceManager, wl_data_offer::WlDataOffer, wl_data_source::{self, WlDataSource}, wl_keyboard::{self, WlKeyboard}, wl_pointer::{self, WlPointer}, wl_registry::WlRegistry, wl_seat::WlSeat},
    };

    const PNG: &str = "image/png";
    /// How often it is looked whether another app wants the photo.
    const LOOKS: Duration = Duration::from_millis(100);

    #[derive(Default)]
    struct State {
        /// Of the newest sign that this app is the one in use. The system asks for it.
        serial: Option<u32>,
        offered: Option<(WlDataSource, Arc<Vec<u8>>)>,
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
        fn offer(&mut self, png: &[u8]) -> Option<()> {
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
            source.offer(PNG.into());
            let device = manager.get_data_device(&seat, &on, ());
            device.set_selection(Some(&source), serial?);
            let last = self.state.offered.replace((source, Arc::new(png.to_vec())));
            self.queue.roundtrip(&mut self.state).ok()?;
            if let Some((last, _)) = last { last.destroy(); }
            if device.version() >= 2 { device.release(); }
            // Taken back at once when the system refuses it.
            self.state.offered.is_some().then_some(())
        }

        /// Hands the photo to whoever asked since. False once something else was copied.
        fn look(&mut self) -> bool {
            let heard = self.queue.dispatch_pending(&mut self.state).is_ok();
            let _ = self.connection.flush();
            heard && self.state.offered.is_some()
        }
    }

    /// Nothing when this is not Wayland.
    pub fn put(png: &[u8], window: &Window, cx: &mut App) -> Option<bool> {
        let line = line(window)?;
        let before = line.borrow().state.offered.is_some();
        if line.borrow_mut().offer(png).is_none() { return Some(false); }
        if !before {
            cx.spawn(async move |cx| while line.borrow_mut().look() { cx.background_executor().timer(LOOKS).await; }).detach();
        }
        Some(true)
    }

    pub fn held() -> Option<Vec<u8>> {
        let line = LINE.with_borrow(|line| *line)?;
        let mut line = line.borrow_mut();
        line.look().then(|| line.state.offered.as_ref().map(|offered| offered.1.to_vec())).flatten()
    }

    impl Dispatch<WlDataSource, ()> for State {
        fn event(state: &mut Self, source: &WlDataSource, event: wl_data_source::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            let Some((ours, png)) = state.offered.as_ref().filter(|offered| offered.0 == *source) else { return };
            match event {
                // Aside, since the other app reads at its own pace.
                wl_data_source::Event::Send { mime_type, fd } if mime_type == PNG => { let png = png.clone(); std::thread::spawn(move || { let _ = std::fs::File::from(fd).write_all(&png); }); }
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
        fn event(_: &mut Self, _: &WlDataDevice, event: wl_data_device::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
            // What others offer is GPUI's to read.
            if let wl_data_device::Event::Selection { id: Some(offer) } = event { offer.destroy(); }
        }
        event_created_child!(State, WlDataDevice, [wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ())]);
    }

    impl Dispatch<WlRegistry, GlobalListContents> for State {
        fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
    }

    delegate_noop!(State: ignore WlSeat);
    delegate_noop!(State: ignore WlDataOffer);
    delegate_noop!(State: WlDataDeviceManager);
}
