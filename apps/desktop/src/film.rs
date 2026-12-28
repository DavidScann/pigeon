//! A video that plays in the window. GStreamer reads it and hands over one picture at a time.

use crate::{motion::firm, parts::{line, round}, scale::px, reach::Reach};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnimationExt, App, Bounds, Context, Entity, EventEmitter, FocusHandle, MouseButton, MouseDownEvent, Pixels, RenderImage, Role, ScrollEvent, Task, Window, div, prelude::*};
use std::{cell::Cell, path::Path, rc::Rc, sync::{Arc, atomic::{AtomicBool, AtomicU32, Ordering}}, time::Duration};

/// Whether films play without sound. It stays for the next one.
static MUTED: AtomicBool = AtomicBool::new(false);
/// How loud films are, in percent. It is kept while they are muted, and is never nothing.
static VOLUME: AtomicU32 = AtomicU32::new(100);
/// How far the arrow keys go, in seconds.
const STEP: f64 = 5.;
/// How far they turn the sound, and one notch of the wheel does.
const TURN: f32 = 5.;
/// What is muted comes back at least this loud.
const LEAST: u32 = 10;
/// How wide the line of the volume is.
const VOLUME_LINE: f32 = 88.;

pub fn volume() -> u32 { VOLUME.load(Ordering::Relaxed) }
pub fn set_volume(percent: u32) { VOLUME.store(percent.clamp(1, 100), Ordering::Relaxed); }

/// What one hears, in percent.
fn heard() -> u32 { if MUTED.load(Ordering::Relaxed) { 0 } else { volume() } }

/// All the way down is muted.
fn turned(to: f32) {
    let to = to.round().clamp(0., 100.) as u32;
    MUTED.store(to == 0, Ordering::Relaxed);
    if to > 0 { set_volume(to); }
}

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
    volume_line: Rc<Cell<Bounds<Pixels>>>,
    /// The volume before its line was dragged.
    turning: Option<u32>,
    /// Parts of a percent that a touchpad has moved.
    rest: f32,
    /// The pointer is over the sound.
    near: bool,
    /// The volume was changed by a key, and is shown for a moment.
    told: Option<Task<()>>,
    volume_focus: FocusHandle,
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
            let film = Self { works: works.unwrap_or_default(), picture: None, playing: !broken, broken, ended: false, at: 0., long: 0., line: Rc::default(), dragged: false,
                volume_line: Rc::default(), turning: None, rest: 0., near: false, told: None, volume_focus: cx.focus_handle().tab_index(0).tab_stop(true) };
            film.works.loud(heard());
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

    pub fn mute(&mut self, cx: &mut Context<Self>) {
        if MUTED.fetch_xor(true, Ordering::Relaxed) { set_volume(volume().max(LEAST)); }
        self.sounds(cx);
    }

    fn sounds(&mut self, cx: &mut Context<Self>) {
        self.works.loud(heard());
        cx.notify();
    }

    /// Louder or quieter by this many percent.
    fn turn(&mut self, by: f32, cx: &mut Context<Self>) {
        let to = (heard() as f32 + self.rest + by).clamp(0., 100.);
        self.rest = to - to.round();
        if to.round() as u32 == heard() { return; }
        turned(to);
        self.sounds(cx);
    }

    /// One step with a key.
    pub fn louder(&mut self, up: bool, cx: &mut Context<Self>) {
        self.turn(if up { TURN } else { -TURN }, cx);
        self.told = Some(cx.spawn(async move |film, cx| {
            cx.background_executor().timer(Duration::from_millis(1_200)).await;
            let _ = film.update(cx, |film, cx| { film.told = None; cx.notify(); });
        }));
        cx.notify();
    }

    fn drag_volume(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let line = self.volume_line.get();
        if line.size.width <= px(0.) { return; }
        turned((x - line.left()) / line.size.width * 100.);
        self.rest = 0.;
        self.sounds(cx);
    }

    fn let_go_volume(&mut self, cx: &mut Context<Self>) {
        let Some(before) = self.turning.take() else { return };
        // Dragged all the way down, it comes back as loud as it was.
        if heard() == 0 { set_volume(before); }
        self.sounds(cx);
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

    fn let_go(&mut self, cx: &mut Context<Self>) { if std::mem::take(&mut self.dragged) { self.go(self.at, true, cx); } }
}

impl Film {
    /// The sound: a button that mutes, and beside it a line for the volume while the pointer or the keys are there.
    fn sound(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (white, heard) = (gpui::white(), heard());
        let open = self.near || self.turning.is_some() || self.told.is_some() || self.volume_focus.is_focused(window);
        let slider = div().id("film-volume").track_focus(&self.volume_focus).w(px(VOLUME_LINE)).h(px(24.)).px(px(10.)).flex_none().flex().items_center().cursor_pointer().rounded_full().reach(Role::Slider, "Volume", white)
            .aria_numeric_value(f64::from(heard)).aria_min_numeric_value(0.).aria_max_numeric_value(100.).aria_value(format!("{heard}%"))
            .on_key_down(cx.listener(|film, event: &gpui::KeyDownEvent, _, cx| {
                let up = match event.keystroke.key.as_str() { "left" | "down" => false, "right" | "up" => true, _ => return };
                cx.stop_propagation();
                film.louder(up, cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|film, event: &MouseDownEvent, _, cx| { film.turning = Some(volume()); film.drag_volume(event.position.x, cx); }))
            .child(line(&cx.weak_entity(), heard as f32 / 100., white, self.volume_line.clone(), |film, x, cx| if film.turning.is_some() {
                match x { Some(x) => film.drag_volume(x, cx), None => film.let_go_volume(cx) }
            }));
        div().id("film-sounds").flex_none().flex().items_center()
            .on_hover(cx.listener(|film, near, _, cx| { film.near = *near; cx.notify(); }))
            .on_scroll(cx.listener(|film, event: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                film.turn(event.delta.pixel_delta(px(100. / 3.)).y / px(100.) * TURN, cx);
            }))
            .child(div().h(px(36.)).flex().items_center().overflow_hidden().child(slider)
                .with_spring("film-volume-opens", firm(if open { 1. } else { 0. }), |this, part| { let part = part.clamp(0., 1.); this.w(px(VOLUME_LINE * part)).opacity(part) }))
            .child(round("film-sound", if heard == 0 { "volume-off" } else { "volume" }, 36., white, None, if heard == 0 { "Unmute" } else { "Mute" }).on_click(cx.listener(|film, _, _, cx| film.mute(cx))))
    }
}

/// The keys under the picture: play, where it is, and the sound.
impl Render for Film {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let white = gpui::white();
        let part = if self.long > 0. { (self.at / self.long).clamp(0., 1.) as f32 } else { 0. };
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
                .child(line(&cx.weak_entity(), part, white, self.line.clone(), |film, x, cx| if film.dragged {
                    match x { Some(x) => film.drag(x, false, cx), None => film.let_go(cx) }
                })))
            .child(time(self.long))
            .child(self.sound(window, cx))
    }
}

#[cfg(any(target_os = "linux", windows))]
pub mod works {
    use super::Signal;
    use crate::devices;
    use futures::channel::mpsc::UnboundedSender;
    use gpui::RenderImage;
    use gstreamer::{self as gst, prelude::*};
    use gstreamer_app::{AppSink, AppSinkCallbacks};
    use std::{path::Path, sync::{Arc, Mutex, PoisonError}};

    pub type Slot = Arc<Mutex<Option<Arc<RenderImage>>>>;

    /// Turned as the phone was held, no larger than a screen needs, in the order of colors that GPUI draws.
    const SINK: &str = "videoflip video-direction=auto ! videoconvert ! videoscale ! appsink name=out max-buffers=2 \
        caps=video/x-raw,format=BGRA,width=[1,1920],height=[1,1920],pixel-aspect-ratio=1/1";

    /// To the speaker that was chosen, if one was.
    fn speaks(pipe: &gst::Element, chosen: Option<devices::Device>) {
        let Some(speaker) = chosen else { return };
        if let Ok(sink) = gst::ElementFactory::make(crate::wires::SPEAKER).property("device", speaker.id).build() {
            #[cfg(target_os = "linux")]
            sink.set_property_from_str("stream-properties", &format!("props,{}", devices::STAYS));
            pipe.set_property("audio-sink", &sink);
        }
    }

    #[derive(Default)]
    pub struct Works { pipe: Option<gst::Element>, slot: Slot }

    /// The newest picture, and whether nobody has taken the one before it.
    pub fn keep(sample: &gst::Sample, slot: &Slot) -> Option<bool> {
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
            speaks(&pipe, devices::now().speaker);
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
            speaks(&pipe, devices::now().speaker);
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

        /// In percent of how loud the app is.
        pub fn loud(&self, percent: u32) {
            let Some(pipe) = &self.pipe else { return };
            pipe.set_property("volume", devices::gain(percent) * devices::gain(devices::plays()));
            pipe.set_property("mute", percent == 0);
        }

        pub fn go(&self, to: f64, exact: bool) {
            let how = gst::SeekFlags::FLUSH | if exact { gst::SeekFlags::ACCURATE } else { gst::SeekFlags::KEY_UNIT };
            if let Some(pipe) = &self.pipe { let _ = pipe.seek_simple(how, gst::ClockTime::from_nseconds((to * 1e9) as u64)); }
        }

        pub fn rest(&self) { if let Some(pipe) = &self.pipe { let _ = pipe.set_state(gst::State::Null); } }
    }

    impl Drop for Works { fn drop(&mut self) { self.rest(); } }

    #[cfg(test)]
    #[test]
    fn a_film_plays_through_the_speaker_that_was_chosen() {
        gst::init().unwrap();
        if gst::ElementFactory::find(crate::wires::SPEAKER).is_none() { return; }
        let pipe = gst::ElementFactory::make("playbin").build().unwrap();
        let end = || pipe.property::<Option<gst::Element>>("audio-sink");
        speaks(&pipe, None);
        assert!(end().is_none());
        speaks(&pipe, Some(devices::Device { id: "desk".into(), name: String::new() }));
        let end = end().unwrap();
        assert_eq!(end.property::<Option<String>>("device").as_deref(), Some("desk"));
        #[cfg(target_os = "linux")]
        assert_eq!(end.property::<Option<gst::Structure>>("stream-properties").unwrap().get::<String>("node.dont-move").as_deref(), Ok("true"));
    }
}

/// Elsewhere films open in the system's player.
#[cfg(not(any(target_os = "linux", windows)))]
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
        pub fn loud(&self, _: u32) {}
        pub fn go(&self, _: f64, _: bool) {}
        pub fn rest(&self) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_the_way_down_is_muted_and_keeps_the_volume() {
        turned(42.4);
        assert_eq!((heard(), volume()), (42, 42));
        turned(-3.);
        assert_eq!((heard(), volume()), (0, 42));
        turned(140.);
        assert_eq!((heard(), volume()), (100, 100));
    }
}
