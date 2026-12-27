//! A video that plays in the window. GStreamer reads it and hands over one picture at a time.

use crate::{look::faded, parts::round, scale::px, reach::Reach};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, Bounds, Context, Entity, EventEmitter, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, RenderImage, Role, Window, canvas, div, prelude::*};
use std::{cell::Cell, path::Path, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering}}};

/// Whether films play without sound. It stays for the next one.
static MUTED: AtomicBool = AtomicBool::new(false);
/// How far the arrow keys go, in seconds.
const STEP: f64 = 5.;

/// `Ready` is only said of a sound, once it can be moved within.
pub enum Signal { Picture, Ready, Ended, Broken }

pub struct Ended;

pub struct Film {
    works: works::Works,
    picture: Option<Arc<RenderImage>>,
    pub playing: bool,
    /// It cannot be played here.
    pub broken: bool,
    ended: bool,
    /// Where it is and how long it takes, in seconds.
    pub at: f64,
    pub long: f64,
    line: Rc<Cell<Bounds<Pixels>>>,
    dragged: bool,
}

impl EventEmitter<Ended> for Film {}

impl Film {
    /// Starts to play. A file that is no film, or that nothing here can read, is `broken`.
    pub fn open(file: &Path, cx: &mut App) -> Entity<Self> {
        let (send, mut signals) = mpsc::unbounded();
        let works = crate::files::is_film(file).then(|| works::Works::start(file, send)).flatten();
        cx.new(|cx| {
            let broken = works.is_none();
            cx.spawn(async move |this, cx| {
                while let Some(signal) = signals.next().await { if this.update(cx, |film: &mut Self, cx| film.hear(signal, cx)).is_err() { return; } }
            }).detach();
            cx.on_release(|film: &mut Self, cx| if let Some(last) = film.picture.take() { cx.drop_image(last, None); }).detach();
            let film = Self { works: works.unwrap_or_default(), picture: None, playing: !broken, broken, ended: false, at: 0., long: 0., line: Rc::default(), dragged: false };
            film.works.mute(MUTED.load(Ordering::Relaxed));
            film
        })
    }

    fn hear(&mut self, signal: Signal, cx: &mut Context<Self>) {
        match signal {
            Signal::Picture => {
                let Some(next) = self.works.picture() else { return };
                if let Some(last) = self.picture.replace(next) { cx.drop_image(last, None); }
                let (at, long) = self.works.place();
                if let Some(long) = long { self.long = long; }
                if let Some(at) = at && !self.dragged { self.at = at; }
            }
            Signal::Ready => {}
            Signal::Ended => { (self.playing, self.ended, self.at) = (false, true, self.long); cx.emit(Ended); }
            Signal::Broken => { (self.playing, self.broken) = (false, true); self.works.rest(); }
        }
        cx.notify();
    }

    pub fn picture(&self) -> Option<Arc<RenderImage>> { self.picture.clone() }

    pub fn play(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.broken || self.playing == on { return; }
        if on && self.ended { self.go(0., true, cx); }
        self.playing = on;
        self.works.play(on);
        cx.notify();
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) { self.play(!self.playing, cx); }

    fn mute(&mut self, cx: &mut Context<Self>) {
        self.works.mute(!MUTED.fetch_xor(true, Ordering::Relaxed));
        cx.notify();
    }

    /// To this second. While the line is dragged, to the nearest picture that is quick to show.
    fn go(&mut self, to: f64, exact: bool, cx: &mut Context<Self>) {
        if self.broken || self.long <= 0. { return; }
        self.ended = false;
        // At the very end there is no picture any more.
        self.at = to.clamp(0., (self.long - 0.1).max(0.));
        self.works.go(self.at, exact);
        cx.notify();
    }

    fn drag(&mut self, x: Pixels, exact: bool, cx: &mut Context<Self>) {
        let line = self.line.get();
        if line.size.width > px(0.) { self.go(f64::from(((x - line.left()) / line.size.width).clamp(0., 1.)) * self.long, exact, cx); }
    }

    fn let_go(&mut self, x: Pixels, cx: &mut Context<Self>) { if std::mem::take(&mut self.dragged) { self.drag(x, true, cx); } }
}

/// The keys under the picture: play, where it is, and the sound.
impl Render for Film {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let white = gpui::white();
        let part = if self.long > 0. { (self.at / self.long).clamp(0., 1.) as f32 } else { 0. };
        let muted = MUTED.load(Ordering::Relaxed);
        let line = self.line.clone();
        let time = |seconds: f64| div().flex_none().text_size(px(13.)).child(crate::when::clock(seconds));
        div().w_full().h(px(48.)).px(px(6.)).gap(px(10.)).flex().items_center().rounded_full().bg(gpui::rgba(0x00000099)).text_color(white)
            .child(round("film-play", if self.playing { "pause" } else { "play" }, 36., white, None, if self.playing { "Pause" } else { "Play" }).on_click(cx.listener(|film, _, _, cx| film.toggle(cx))))
            .child(time(self.at))
            .child(div().id("film-line").flex_1().h(px(24.)).px(px(8.)).flex().items_center().cursor_pointer().rounded_full().reach(Role::Slider, "Video position", white)
                .aria_numeric_value(self.at).aria_min_numeric_value(0.).aria_max_numeric_value(self.long).aria_value(crate::when::clock(self.at))
                .on_key_down(cx.listener(|film, event: &gpui::KeyDownEvent, _, cx| {
                    let by = match event.keystroke.key.as_str() { "left" => -STEP, "right" => STEP, _ => return };
                    cx.stop_propagation();
                    film.go(film.at + by, true, cx);
                }))
                .on_mouse_down(MouseButton::Left, cx.listener(|film, event: &MouseDownEvent, _, cx| { film.dragged = true; film.drag(event.position.x, false, cx); }))
                .child(div().relative().w_full().h(px(4.)).rounded_full().bg(faded(white, 0.3))
                    .child(canvas(move |bounds, _, _| line.set(bounds), {
                        // The pointer may leave the line while the button is held.
                        let film = cx.weak_entity();
                        move |_, _, window, _| {
                            let moved = film.clone();
                            window.on_mouse_event(move |event: &MouseMoveEvent, _, _, cx| { let _ = moved.update(cx, |film, cx| if film.dragged {
                                if event.pressed_button == Some(MouseButton::Left) { film.drag(event.position.x, false, cx) } else { film.let_go(event.position.x, cx) }
                            }); });
                            window.on_mouse_event(move |event: &gpui::MouseUpEvent, phase, _, cx| if phase == gpui::DispatchPhase::Capture { let _ = film.update(cx, |film, cx| film.let_go(event.position.x, cx)); });
                        }
                    }).absolute().top_0().left_0().size_full())
                    .child(div().h_full().rounded_full().bg(white).w(gpui::relative(part)))
                    .child(div().absolute().top(px(-4.)).left(gpui::relative(part)).ml(px(-6.)).size(px(12.)).rounded_full().bg(white))))
            .child(time(self.long))
            .child(round("film-sound", if muted { "volume-off" } else { "volume" }, 36., white, None, if muted { "Unmute" } else { "Mute" }).on_click(cx.listener(|film, _, _, cx| film.mute(cx))))
    }
}

#[cfg(target_os = "linux")]
pub mod works {
    use super::Signal;
    use futures::channel::mpsc::UnboundedSender;
    use gpui::RenderImage;
    use gstreamer::{self as gst, prelude::*};
    use gstreamer_app::{AppSink, AppSinkCallbacks};
    use std::{path::Path, sync::{Arc, Mutex, PoisonError}};

    type Slot = Arc<Mutex<Option<Arc<RenderImage>>>>;

    /// Turned as the phone was held, no larger than a screen needs, in the order of colors that GPUI draws.
    const SINK: &str = "videoflip video-direction=auto ! videoconvert ! videoscale ! appsink name=out max-buffers=2 \
        caps=video/x-raw,format=BGRA,width=[1,1920],height=[1,1920],pixel-aspect-ratio=1/1";

    #[derive(Default)]
    pub struct Works { pipe: Option<gst::Element>, slot: Slot }

    /// The newest picture, and whether nobody has taken the one before it.
    fn keep(sample: &gst::Sample, slot: &Slot) -> Option<bool> {
        let shape = sample.caps()?.structure(0)?;
        let (width, height) = (shape.get::<i32>("width").ok()?, shape.get::<i32>("height").ok()?);
        let bytes = sample.buffer()?.map_readable().ok()?;
        let picture = image::RgbaImage::from_raw(width.try_into().ok()?, height.try_into().ok()?, bytes.to_vec())?;
        let next = Arc::new(RenderImage::new(vec![image::Frame::new(picture)]));
        Some(slot.lock().unwrap_or_else(PoisonError::into_inner).replace(next).is_some())
    }

    impl Works {
        pub fn start(file: &Path, send: UnboundedSender<Signal>) -> Option<Self> {
            gst::init().ok()?;
            let slot = Slot::default();
            let sink = gst::parse::bin_from_description(SINK, true).ok()?;
            let out = sink.by_name("out")?.downcast::<AppSink>().ok()?;
            let shows = { let (slot, send) = (slot.clone(), send.clone()); move |sample: Result<gst::Sample, _>| {
                if sample.is_ok_and(|sample| keep(&sample, &slot) == Some(false)) { let _ = send.unbounded_send(Signal::Picture); }
                Ok(gst::FlowSuccess::Ok)
            } };
            let first = shows.clone();
            out.set_callbacks(AppSinkCallbacks::builder().new_sample(move |out| shows(out.pull_sample())).new_preroll(move |out| first(out.pull_preroll())).build());
            let pipe = gst::ElementFactory::make("playbin").property("uri", gst::glib::filename_to_uri(file, None).ok()?.as_str()).property("video-sink", &sink).build().ok()?;
            pipe.set_property_from_str("flags", "video+audio+soft-volume");
            let works = Self { pipe: Some(pipe), slot };
            works.listen(send, false)?;
            works.play(true);
            Some(works)
        }

        /// Only the sound of a file. It waits to be played.
        pub fn sound(file: &Path, send: UnboundedSender<Signal>) -> Option<Self> {
            gst::init().ok()?;
            let pipe = gst::ElementFactory::make("playbin").property("uri", gst::glib::filename_to_uri(file, None).ok()?.as_str()).build().ok()?;
            pipe.set_property_from_str("flags", "audio+soft-volume");
            let works = Self { pipe: Some(pipe), slot: Slot::default() };
            works.listen(send, true)?;
            works.play(false);
            Some(works)
        }

        fn listen(&self, send: UnboundedSender<Signal>, ready: bool) -> Option<()> {
            self.pipe.as_ref()?.bus()?.set_sync_handler(move |_, message| {
                match message.view() {
                    gst::MessageView::AsyncDone(_) if ready => { let _ = send.unbounded_send(Signal::Ready); }
                    gst::MessageView::Eos(_) => { let _ = send.unbounded_send(Signal::Ended); }
                    gst::MessageView::Error(_) => { let _ = send.unbounded_send(Signal::Broken); }
                    _ => {}
                }
                gst::BusSyncReply::Drop
            });
            Some(())
        }

        /// To the start of this part, in seconds. At its end `Ended` is said.
        pub fn part(&self, from: f64, to: f64) {
            let at = |seconds: f64| gst::ClockTime::from_nseconds((seconds * 1e9) as u64);
            if let Some(pipe) = &self.pipe { let _ = pipe.seek(1., gst::SeekFlags::FLUSH | gst::SeekFlags::ACCURATE, gst::SeekType::Set, at(from), gst::SeekType::Set, at(to)); }
        }

        pub fn picture(&self) -> Option<Arc<RenderImage>> { self.slot.lock().unwrap_or_else(PoisonError::into_inner).take() }

        pub fn place(&self) -> (Option<f64>, Option<f64>) {
            let seconds = |time: gst::ClockTime| time.nseconds() as f64 / 1e9;
            self.pipe.as_ref().map_or((None, None), |pipe| (pipe.query_position::<gst::ClockTime>().map(seconds), pipe.query_duration::<gst::ClockTime>().map(seconds)))
        }

        // A change that fails is told of on the bus, too.
        pub fn play(&self, on: bool) { if let Some(pipe) = &self.pipe { let _ = pipe.set_state(if on { gst::State::Playing } else { gst::State::Paused }); } }

        pub fn mute(&self, on: bool) { if let Some(pipe) = &self.pipe { pipe.set_property("mute", on); } }

        pub fn go(&self, to: f64, exact: bool) {
            let how = gst::SeekFlags::FLUSH | if exact { gst::SeekFlags::ACCURATE } else { gst::SeekFlags::KEY_UNIT };
            if let Some(pipe) = &self.pipe { let _ = pipe.seek_simple(how, gst::ClockTime::from_nseconds((to * 1e9) as u64)); }
        }

        pub fn rest(&self) { if let Some(pipe) = &self.pipe { let _ = pipe.set_state(gst::State::Null); } }
    }

    impl Drop for Works { fn drop(&mut self) { self.rest(); } }
}

/// Elsewhere films open in the system's player.
#[cfg(not(target_os = "linux"))]
pub mod works {
    use super::Signal;
    use futures::channel::mpsc::UnboundedSender;
    use gpui::RenderImage;
    use std::{path::Path, sync::Arc};

    #[derive(Default)]
    pub struct Works;

    impl Works {
        pub fn start(_: &Path, _: UnboundedSender<Signal>) -> Option<Self> { None }
        pub fn sound(_: &Path, _: UnboundedSender<Signal>) -> Option<Self> { None }
        pub fn part(&self, _: f64, _: f64) {}
        pub fn picture(&self) -> Option<Arc<RenderImage>> { None }
        pub fn place(&self) -> (Option<f64>, Option<f64>) { (None, None) }
        pub fn play(&self, _: bool) {}
        pub fn mute(&self, _: bool) {}
        pub fn go(&self, _: f64, _: bool) {}
        pub fn rest(&self) {}
    }
}
