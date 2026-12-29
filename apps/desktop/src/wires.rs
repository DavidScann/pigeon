//! What a call hears, plays, films and shows, all of it by GStreamer: the microphone with the speaker's echo taken out,
//! the speaker, the tones, the camera and the other person's pictures. What it is encoded for is a [`Line`].

use futures::channel::mpsc::UnboundedSender;
use gstreamer::{self as gst, prelude::*};
use gstreamer_app::{AppSink, AppSinkCallbacks, AppSrc};
use messenger_call::{live::Live, talk::{PICTURE_CLOCK, Seen}};
use std::{collections::HashMap, sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering}}, time::{Duration, Instant}};

pub use crate::film::works::Slot;
use crate::{devices::{self, Device, Found}, film::works::keep};

/// Whether this app can carry a call itself.
pub const WORKS: bool = true;

/// Where sound and pictures go to and come from. A call that goes on, or one that only pretends to.
pub trait Line: Send + Sync {
    fn said(&self, samples: &mut [i16]);
    fn play(&self, samples: &mut [i16]);
    fn show(&self, picture: &[u8], at: u64);
    fn wants_refresh(&self) -> bool;
    fn rate(&self) -> u32;
    fn seen(&self, wait: Duration) -> Option<Seen>;
    fn refresh(&self, track: &Arc<str>);
}

impl Line for Live {
    fn said(&self, samples: &mut [i16]) { Live::said(self, samples); }
    fn play(&self, samples: &mut [i16]) { Live::play(self, samples); }
    fn show(&self, picture: &[u8], at: u64) { Live::show(self, picture, at); }
    fn wants_refresh(&self) -> bool { Live::wants_refresh(self) }
    fn rate(&self) -> u32 { Live::rate(self) }
    fn seen(&self, wait: Duration) -> Option<Seen> { Live::seen(self, wait) }
    fn refresh(&self, track: &Arc<str>) { Live::refresh(self, track); }
}

/// What changed, for the call to take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign { Theirs, Mine, NoSound, NoCamera }

const RATE: usize = 48_000;
/// The echo is taken out of a hundredth of a second at a time.
const TURN: usize = RATE / 100;
const TURN_NS: u64 = 10_000_000;
/// How far ahead of its time sound is handed over.
const AHEAD_NS: u64 = 20_000_000;
const PCM: &str = "audio/x-raw,format=S16LE,rate=48000,channels=1,layout=interleaved";

fn has(element: &str) -> bool { gst::ElementFactory::find(element).is_some() }

#[cfg(target_os = "linux")]
pub const SPEAKER: &str = "pulsesink";
#[cfg(target_os = "linux")]
const MICROPHONE: &str = "pulsesrc";
#[cfg(windows)]
pub const SPEAKER: &str = "wasapi2sink";
#[cfg(windows)]
const MICROPHONE: &str = "wasapi2src";

/// Use the same device identifiers that the monitor gave us. With no selection, follow the system default.
fn sound_end(factory: &str, other: &str, role: &str, chosen: Option<&Device>) -> String {
    if !has(factory) { return other.to_owned(); }
    let device = chosen.map_or_else(String::new, |device| format!("device=\"{}\"", device.id.replace('\\', "\\\\").replace('"', "\\\"")));
    #[cfg(target_os = "linux")]
    {
        // PulseAudio, which PipeWire speaks too, is told that this is a call.
        let stays = chosen.map_or_else(String::new, |_| format!(",{}", devices::STAYS));
        // The usual way of keeping in step can leave the speaker silent for good after the sound server was held up.
        let step = if factory == SPEAKER { "slave-method=resample" } else { "" };
        format!("{factory} {device} {step} buffer-time=40000 latency-time=10000 stream-properties=\"props,media.role={role}{stays}\"")
    }
    #[cfg(windows)]
    {
        let low_latency = role == "phone";
        format!("{factory} {device} low-latency={low_latency}")
    }
}

fn part<T: IsA<gst::Element>>(pipe: &gst::Pipeline, name: &str) -> Option<T> { pipe.by_name(name)?.downcast().ok() }

fn made(description: &str) -> Option<gst::Pipeline> {
    gst::init().ok()?;
    gst::parse::launch(description).ok()?.downcast().ok()
}

/// Runs `broken` for the first thing that goes wrong.
fn watch(pipe: &gst::Pipeline, broken: impl Fn() + Send + Sync + 'static) -> Option<()> {
    let told = AtomicBool::new(false);
    pipe.bus()?.set_sync_handler(move |_, message| {
        if matches!(message.view(), gst::MessageView::Error(_)) && !told.swap(true, Ordering::Relaxed) { broken(); }
        gst::BusSyncReply::Drop
    });
    Some(())
}

/// A pipeline that runs until it is dropped. Letting go of a device can take a while, so nobody waits for it.
struct Running { pipe: gst::Pipeline, over: Arc<AtomicBool> }

impl Running {
    fn new(pipe: gst::Pipeline) -> Self { Self { pipe, over: Arc::default() } }

    fn start(&self) -> Option<()> { self.pipe.set_state(gst::State::Playing).ok().map(|_| ()) }

    /// Hands over sound as fast as time goes by.
    fn feed(&self, mut fill: impl FnMut(&mut [i16]) + Send + 'static) -> Option<()> {
        let (pipe, over, into) = (self.pipe.clone(), self.over.clone(), part::<AppSrc>(&self.pipe, "plays")?);
        std::thread::Builder::new().name("call-speaks".into()).spawn(move || {
            let (mut at, mut samples) = (0, [0; TURN]);
            while !over.load(Ordering::Relaxed) {
                let Some(now) = pipe.current_running_time().map(gst::ClockTime::nseconds) else { std::thread::sleep(Duration::from_millis(5)); continue };
                // This thread was held up, and what is late would not be played.
                if at < now { at = now; }
                if at > now + AHEAD_NS { std::thread::sleep(Duration::from_millis(4)); continue; }
                fill(&mut samples);
                let mut piece = gst::Buffer::from_mut_slice(samples.iter().flat_map(|one| one.to_le_bytes()).collect::<Vec<_>>());
                if let Some(piece) = piece.get_mut() { piece.set_pts(gst::ClockTime::from_nseconds(at)); piece.set_duration(gst::ClockTime::from_nseconds(TURN_NS)); }
                if into.push_buffer(piece).is_err() { return; }
                at += TURN_NS;
            }
        }).ok().map(|_| ())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        let pipe = self.pipe.clone();
        std::thread::spawn(move || { let _ = pipe.set_state(gst::State::Null); });
    }
}

/// The microphone and the speaker, or the speaker alone.
pub struct Sound { _runs: Running }

impl Sound {
    /// With `usual` it takes the system's devices, whatever was chosen.
    pub fn of_call(line: &Arc<dyn Line>, microphone: bool, usual: bool, tell: UnboundedSender<Sign>) -> Option<Self> {
        gst::init().ok()?;
        let gear = if usual { devices::Gear::default() } else { devices::now() };
        let microphone = microphone.then(|| sound_end(MICROPHONE, "autoaudiosrc", "phone", gear.microphone.as_ref()));
        Self::between(line, microphone.as_deref(), &sound_end(SPEAKER, "autoaudiosink", "phone", gear.speaker.as_ref()), tell)
    }

    fn between(line: &Arc<dyn Line>, microphone: Option<&str>, speaker: &str, tell: UnboundedSender<Sign>) -> Option<Self> {
        gst::init().ok()?;
        static MADE: AtomicUsize = AtomicUsize::new(0);
        let echo = format!("echo{}", MADE.fetch_add(1, Ordering::Relaxed));
        let clean = microphone.is_some() && has("webrtcdsp") && has("webrtcechoprobe");
        let probe = if clean { format!("! webrtcechoprobe name={echo}") } else { String::new() };
        let mut all = format!("appsrc name=plays format=time is-live=true caps={PCM} {probe} ! audioconvert ! audioresample ! {speaker}");
        if let Some(microphone) = microphone {
            let dsp = if clean { format!("! webrtcdsp probe={echo}") } else { String::new() };
            all += &format!(" {microphone} ! audioconvert ! audioresample ! {PCM} {dsp} ! appsink name=heard sync=false max-buffers=20 drop=true");
        }
        let runs = Running::new(made(&all)?);
        // Or the microphone's clock would be taken, and the speaker would go quiet with it.
        #[cfg(target_os = "linux")]
        runs.pipe.use_clock(Some(&gst::SystemClock::obtain()));
        watch(&runs.pipe, move || { let _ = tell.unbounded_send(Sign::NoSound); })?;
        if let Some(heard) = part::<AppSink>(&runs.pipe, "heard") {
            let line = line.clone();
            heard.set_callbacks(AppSinkCallbacks::builder().new_sample(move |heard| {
                let sample = heard.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                if let Some(bytes) = sample.buffer().and_then(|buffer| buffer.map_readable().ok()) {
                    let mut samples: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|pair| i16::from_le_bytes(*pair)).collect();
                    devices::turned(&mut samples, devices::says());
                    line.said(&mut samples);
                }
                Ok(gst::FlowSuccess::Ok)
            }).build());
        }
        runs.start()?;
        runs.feed({ let line = line.clone(); move |samples| { line.play(samples); devices::turned(samples, devices::plays()); } })?;
        Some(Self { _runs: runs })
    }

    /// What one hears while a call rings: here, or with the other person.
    pub fn tone(tone: Tone) -> Option<Self> {
        gst::init().ok()?;
        let end = sound_end(SPEAKER, "autoaudiosink", if tone == Tone::Rings { "event" } else { "phone" }, devices::now().speaker.as_ref());
        let runs = Running::new(made(&format!("appsrc name=plays format=time is-live=true caps={PCM} ! audioconvert ! audioresample ! {end}"))?);
        runs.start()?;
        let mut at = 0;
        runs.feed(move |samples| {
            for sample in samples.iter_mut() { *sample = tone.at(at); at += 1; }
            devices::turned(samples, devices::plays());
        })?;
        Some(Self { _runs: runs })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tone {
    /// Someone calls.
    Rings,
    /// It rings with the other person.
    Waits,
}

impl Tone {
    /// The sample at this place. Each begins and ends softly, or it would click.
    fn at(self, at: usize) -> i16 {
        let time = at as f32 / RATE as f32;
        let wave = |pitch: f32| (std::f32::consts::TAU * pitch * (time % 60.)).sin();
        let loud = match self {
            // Two notes, twice, then a pause.
            Self::Rings => {
                const NOTES: [(f32, f32); 4] = [(0., 659.26), (0.22, 880.), (0.62, 659.26), (0.84, 880.)];
                let turn = time % 2.6;
                NOTES.iter().filter(|(from, _)| (0. ..0.6).contains(&(turn - from))).map(|(from, pitch)| {
                    let since = turn - from;
                    (since / 0.012).min(1.) * (-7. * since).exp() * ((0.6 - since) / 0.05).min(1.) * (wave(*pitch) + 0.25 * wave(2. * pitch))
                }).sum::<f32>() * 0.32
            }
            // As telephones do it: two seconds, then four of nothing.
            Self::Waits => {
                let turn = time % 6.;
                if turn >= 2. { return 0; }
                (turn / 0.02).min((2. - turn) / 0.02).min(1.) * (wave(440.) + wave(480.)) * 0.06
            }
        };
        (loud.clamp(-1., 1.) * f32::from(i16::MAX)) as i16
    }
}

/// From how many bits a second on the pictures have this size.
const SIZES: [(u32, i32, i32); 3] = [(0, 640, 360), (400_000, 960, 540), (1_100_000, 1_280, 720)];
/// Until the connection has shown how much gets through.
const FIRST: u32 = 600_000;
const LEAST: u32 = 100_000;
const MOST: u32 = 2_500_000;
/// After so many pictures it is looked at again.
const LOOK: u32 = 15;

/// How the pictures fit what gets through, with some room: what does not fit waits, and is seen late.
fn fits(gets: u32, size: usize) -> (u32, usize) {
    let rate = if gets == 0 { FIRST } else { (gets / 5 * 4).clamp(LEAST, MOST) };
    // Back to a larger size only with some room, or it would go back and forth.
    let size = (0..SIZES.len()).rev().find(|at| rate >= SIZES[*at].0 / 4 * if *at > size { 5 } else { 4 }).unwrap_or(0);
    (rate, size)
}

fn shape(size: usize) -> gst::Caps {
    gst::Caps::builder("video/x-raw").field("format", "I420").field("width", SIZES[size].1).field("height", SIZES[size].2)
        .field("framerate", gst::Fraction::new(30, 1)).field("pixel-aspect-ratio", gst::Fraction::new(1, 1)).build()
}

/// Encoders that write what calls speak, how each is set up, and how many bits its rate counts in. Fresh pictures are
/// many times as large and hold up those after them, so they come only when asked for.
const ENCODERS: [(&str, &str, u32); 2] = [
    ("x264enc", "tune=zerolatency speed-preset=veryfast bframes=0 key-int-max=100000 vbv-buf-capacity=300 threads=4 byte-stream=true", 1_000),
    ("openh264enc", "rate-control=bitrate complexity=low gop-size=100000", 1),
];

/// This computer's cameras, each once. Takes a moment.
fn cameras() -> Vec<gst::Device> {
    let monitor = gst::DeviceMonitor::new();
    if monitor.add_filter(Some("Video/Source"), None).is_none() || monitor.start().is_err() { return Vec::new(); }
    let mut found: Vec<gst::Device> = Vec::new();
    for one in monitor.devices() { if found.iter().all(|other| other.display_name() != one.display_name()) { found.push(one); } }
    monitor.stop();
    found
}

/// Keep output loopback endpoints out of the microphone picker.
fn audio_device(one: &gst::Device, factory: &str) -> Option<String> {
    let properties = one.properties();
    #[cfg(windows)]
    if properties.as_ref().is_some_and(|p| p.get::<bool>("wasapi2.device.loopback").unwrap_or(false)) { return None; }
    #[cfg(target_os = "linux")]
    if let Some(properties) = properties {
        if properties.get::<String>("device.class").ok().as_deref() == Some("monitor") { return None; }
        if let Ok(name) = properties.get::<String>("node.name") { return Some(name); }
    }
    let end = one.create_element(None).ok()?;
    if end.factory()?.name() != factory { return None; }
    end.property("device")
}

/// What there is to choose from. Takes a moment.
pub fn found() -> Found {
    #[cfg(feature = "demo")]
    if made_up() {
        let some = |names: &[&str]| names.iter().map(|name| Device { id: (*name).into(), name: (*name).into() }).collect();
        return Found { speakers: some(&["Built-in speakers", "USB headset"]), microphones: some(&["Built-in microphone", "USB headset"]), cameras: some(&MADE_UP) };
    }
    if gst::init().is_err() { return Found::default(); }
    let ends = |class: &str, factory: &str| {
        let mut ends: Vec<Device> = Vec::new();
        let monitor = gst::DeviceMonitor::new();
        if !has(factory) || monitor.add_filter(Some(class), None).is_none() || monitor.start().is_err() { return ends; }
        for one in monitor.devices() {
            let id = audio_device(&one, factory);
            if let Some(id) = id && ends.iter().all(|other| other.id != id) { ends.push(Device { id, name: one.display_name().into() }); }
        }
        monitor.stop();
        ends
    };
    // A camera may be another number after the next start, so it goes by its name.
    let cameras = cameras().iter().map(|one| Device { id: one.display_name().into(), name: one.display_name().into() }).collect();
    Found { speakers: ends("Audio/Sink", SPEAKER), microphones: ends("Audio/Source", MICROPHONE), cameras }
}

#[cfg(feature = "demo")]
fn made_up() -> bool { std::env::args().any(|word| word == "--demo") }
#[cfg(feature = "demo")]
const MADE_UP: [&str; 2] = ["Built-in camera", "USB camera"];

/// Which of these: the one wanted, or the one after it. The first when that is not there.
fn pick(names: &[String], wanted: Option<&str>, next: bool) -> Option<usize> {
    let at = names.iter().position(|name| Some(name.as_str()) == wanted);
    if names.is_empty() { None } else { Some(at.map_or(0, |at| (at + usize::from(next)) % names.len())) }
}

/// This side's camera while it is on: seen here as in a mirror, and encoded for the other person.
pub struct Camera {
    _runs: Running,
    pub mine: Slot,
    sends: gst::Element,
    /// How many there are to change between.
    pub many: usize,
    pub name: String,
}

impl Camera {
    /// Opens the one with this name, or the next one. Not on the window's thread. `since` is one clock for the whole call, however often the
    /// camera goes off and on.
    pub fn open(wanted: Option<&str>, next: bool, line: &Arc<dyn Line>, since: Instant, tell: UnboundedSender<Sign>) -> Option<Self> {
        gst::init().ok()?;
        #[cfg(feature = "demo")]
        if made_up() {
            let names = MADE_UP.map(str::to_owned);
            let at = pick(&names, wanted, next)?;
            let shows = format!("videotestsrc is-live=true pattern={} ! capsfilter caps=video/x-raw,width=1280,height=720,framerate=30/1", ["smpte75", "ball"][at]);
            return Self::from(gst::parse::bin_from_description(&shows, true).ok()?.upcast(), (names[at].clone(), 2), line, since, tell);
        }
        let found = cameras();
        let names: Vec<String> = found.iter().map(|one| one.display_name().into()).collect();
        let at = pick(&names, wanted, next)?;
        Self::from(found[at].create_element(None).ok()?, (names[at].clone(), found.len()), line, since, tell)
    }

    fn from(camera: gst::Element, (name, many): (String, usize), line: &Arc<dyn Line>, since: Instant, tell: UnboundedSender<Sign>) -> Option<Self> {
        let (encoder, setup, unit) = ENCODERS.into_iter().find(|encoder| has(encoder.0))?;
        // Cameras give large pictures at full speed only as JPEG.
        let takes = "image/jpeg,width=1280,height=720;video/x-raw,width=1280,height=720;video/x-raw,width=640,height=480;video/x-raw;image/jpeg";
        // All in one pipeline: in a bin of its own, `decodebin` would never get to play.
        let pipe = made(&format!("capsfilter name=takes caps=\"{takes}\" ! decodebin ! videoconvert ! tee name=both \
            both. ! queue leaky=downstream max-size-buffers=2 ! videoscale ! videoflip video-direction=horiz ! videoconvert ! \
                video/x-raw,format=BGRA,width=[1,640],height=[1,640],pixel-aspect-ratio=1/1 ! appsink name=mine async=false sync=false max-buffers=1 drop=true \
            both. ! queue leaky=downstream max-size-buffers=2 ! valve name=sends drop=true ! videorate drop-only=false ! videoscale add-borders=true ! videoconvert ! capsfilter name=size ! \
                {encoder} name=encodes {setup} ! video/x-h264,profile=constrained-baseline,stream-format=byte-stream,alignment=au ! h264parse config-interval=-1 ! \
                video/x-h264,stream-format=byte-stream,alignment=au ! appsink name=out async=false sync=false max-buffers=30"))?;
        pipe.add(&camera).ok()?;
        camera.link(&part::<gst::Element>(&pipe, "takes")?).ok()?;
        let runs = Running::new(pipe);
        watch(&runs.pipe, { let tell = tell.clone(); move || { let _ = tell.unbounded_send(Sign::NoCamera); } })?;
        let (size, encodes, sends): (gst::Element, gst::Element, gst::Element) = (part(&runs.pipe, "size")?, part(&runs.pipe, "encodes")?, part(&runs.pipe, "sends")?);
        let (mut rate, mut large) = fits(line.rate(), 1);
        size.set_property("caps", shape(large));
        encodes.set_property("bitrate", rate / unit);
        let mine = Slot::default();
        part::<AppSink>(&runs.pipe, "mine")?.set_callbacks(shows(&mine, tell, Sign::Mine));
        let (line, count, first) = (line.clone(), AtomicU32::new(1), std::sync::OnceLock::<(Duration, u64)>::new());
        part::<AppSink>(&runs.pipe, "out")?.set_callbacks(AppSinkCallbacks::builder().new_sample(move |out| {
            let sample = out.pull_sample().map_err(|_| gst::FlowError::Eos)?;
            let Some(buffer) = sample.buffer() else { return Ok(gst::FlowSuccess::Ok) };
            let time = buffer.pts().map_or(0, gst::ClockTime::nseconds);
            let (began, from) = *first.get_or_init(|| (since.elapsed(), time));
            let at = began.as_nanos() as u64 + time.saturating_sub(from);
            if let Ok(picture) = buffer.map_readable() { line.show(&picture, (u128::from(at) * u128::from(PICTURE_CLOCK) / 1_000_000_000) as u64); }
            if line.wants_refresh() && let Some(pad) = encodes.static_pad("src") {
                pad.send_event(gst::event::CustomUpstream::new(gst::Structure::builder("GstForceKeyUnit").field("all-headers", true).field("count", 0u32).build()));
            }
            if count.fetch_add(1, Ordering::Relaxed) % LOOK == 0 {
                let (next, fit) = fits(line.rate(), large);
                if fit != large { large = fit; size.set_property("caps", shape(large)); }
                if next.abs_diff(rate) * 10 >= rate { rate = next; encodes.set_property("bitrate", rate / unit); }
            }
            Ok(gst::FlowSuccess::Ok)
        }).build());
        runs.start()?;
        Some(Self { _runs: runs, mine, sends, many, name })
    }

    /// From now on the other person gets the pictures too.
    pub fn send(&self) { self.sends.set_property("drop", false); }
}

/// Keeps the newest picture, and says so when the one before it was taken.
fn shows(slot: &Slot, tell: UnboundedSender<Sign>, sign: Sign) -> AppSinkCallbacks {
    let slot = slot.clone();
    AppSinkCallbacks::builder().new_sample(move |out| {
        let sample = out.pull_sample().map_err(|_| gst::FlowError::Eos)?;
        if keep(&sample, &slot) == Some(false) { let _ = tell.unbounded_send(sign); }
        Ok(gst::FlowSuccess::Ok)
    }).build()
}

pub fn taken(slot: &Slot) -> Option<Arc<gpui::RenderImage>> { slot.lock().unwrap_or_else(PoisonError::into_inner).take() }

/// Those that show a picture at once, not some later. The last ones need the right graphics card.
const DECODERS: [(&str, &str); 4] = [("avdec_h264", "thread-type=slice output-corrupt=false"), ("openh264dec", ""), ("vah264dec", ""), ("nvh264dec", "")];
/// So many pictures behind, the reader begins anew.
const BEHIND: u64 = 30;
const ASK: Duration = Duration::from_millis(500);

/// A camera that showed nothing for so long is off. Its reader takes memory.
const IDLE: Duration = Duration::from_secs(10);

/// The pictures of the others, for as long as this is kept. Each track has its own place, and that between two no name.
pub struct Pictures { theirs: Arc<Mutex<HashMap<Arc<str>, Slot>>>, over: Arc<AtomicBool> }

impl Drop for Pictures { fn drop(&mut self) { self.over.store(true, Ordering::Relaxed); } }

struct Reader { runs: Running, into: AppSrc, broken: Arc<AtomicBool> }

impl Reader {
    fn open(theirs: &Slot, tell: &UnboundedSender<Sign>) -> Option<Self> {
        gst::init().ok()?;
        let (decoder, setup) = DECODERS.into_iter().find(|decoder| has(decoder.0))?;
        let runs = Running::new(made(&format!("appsrc name=in format=time is-live=true do-timestamp=true caps=video/x-h264,stream-format=byte-stream,alignment=au ! h264parse ! {decoder} {setup} ! \
            videoconvert ! video/x-raw,format=BGRA ! appsink name=out sync=false max-buffers=1 drop=true"))?);
        let broken = Arc::new(AtomicBool::new(false));
        watch(&runs.pipe, { let broken = broken.clone(); move || broken.store(true, Ordering::Relaxed) })?;
        part::<AppSink>(&runs.pipe, "out")?.set_callbacks(shows(theirs, tell.clone(), Sign::Theirs));
        let into = part(&runs.pipe, "in")?;
        runs.start()?;
        Some(Self { runs, into, broken })
    }

    fn take(&self, picture: &[u8]) -> bool {
        !self.broken.load(Ordering::Relaxed) && !self.runs.over.load(Ordering::Relaxed) && self.into.property::<u64>("current-level-buffers") < BEHIND
            && self.into.push_buffer(gst::Buffer::from_slice(picture.to_vec())).is_ok()
    }
}

/// What is read of one track.
struct Watched { reader: Option<Reader>, lost: bool, asked: Option<Instant>, last: Instant }

impl Pictures {
    /// Those that are new since this was asked last, with their tracks.
    pub fn taken(&self) -> Vec<(Arc<str>, Arc<gpui::RenderImage>)> {
        self.theirs.lock().unwrap_or_else(PoisonError::into_inner).iter().filter_map(|(track, slot)| Some((track.clone(), taken(slot)?))).collect()
    }

    pub fn watch(line: &Arc<dyn Line>, tell: UnboundedSender<Sign>) -> Option<Self> {
        let pictures = Self { theirs: Arc::default(), over: Arc::default() };
        let (line, theirs, over) = (line.clone(), pictures.theirs.clone(), pictures.over.clone());
        std::thread::Builder::new().name("call-pictures".into()).spawn(move || {
            let mut all: HashMap<Arc<str>, Watched> = HashMap::new();
            while !over.load(Ordering::Relaxed) {
                let seen = line.seen(ASK);
                let count = all.len();
                all.retain(|_, one| one.last.elapsed() < IDLE);
                if all.len() < count { theirs.lock().unwrap_or_else(PoisonError::into_inner).retain(|track, _| all.contains_key(track)); }
                let Some(seen) = seen else { continue };
                let Watched { reader, lost, asked, last } = all.entry(seen.track.clone()).or_insert_with(|| Watched { reader: None, lost: true, asked: None, last: Instant::now() });
                *last = Instant::now();
                if seen.fresh { *lost = false; } else if !seen.whole { *lost = true; }
                if !*lost {
                    if reader.is_none() {
                        let slot = theirs.lock().unwrap_or_else(PoisonError::into_inner).entry(seen.track.clone()).or_default().clone();
                        *reader = Reader::open(&slot, &tell);
                    }
                    if !reader.as_ref().is_some_and(|reader| reader.take(&seen.picture)) { (*reader, *lost) = (None, true); }
                }
                if *lost && asked.is_none_or(|at| at.elapsed() > ASK) { *asked = Some(Instant::now()); line.refresh(&seen.track); }
            }
        }).ok()?;
        Some(pictures)
    }
}

/// A call with oneself: what the camera shows comes back, on each of these tracks if there are any.
#[cfg(any(test, feature = "demo"))]
#[derive(Default)]
pub struct Mirror { tracks: Vec<Arc<str>>, coming: std::sync::Mutex<std::collections::VecDeque<Seen>>, came: std::sync::Condvar, refresh: AtomicBool, pub heard: AtomicUsize }

#[cfg(any(test, feature = "demo"))]
impl Mirror { pub fn of(tracks: Vec<Arc<str>>) -> Self { Self { tracks, ..Self::default() } } }

#[cfg(any(test, feature = "demo"))]
impl Line for Mirror {
    fn said(&self, samples: &mut [i16]) { self.heard.fetch_add(samples.len(), Ordering::Relaxed); }
    fn play(&self, samples: &mut [i16]) { samples.fill(0); }
    fn show(&self, picture: &[u8], at: u64) {
        // As the network does it: a picture that needs none before it brings what it is read with.
        let fresh = picture.windows(4).any(|four| four[..3] == [0, 0, 1] && four[3] & 0x1f == 7);
        let seen = |track| Seen { at, track, fresh, whole: true, picture: picture.into() };
        if self.tracks.is_empty() { self.coming.lock().unwrap().push_back(seen(Arc::default())); }
        self.coming.lock().unwrap().extend(self.tracks.iter().cloned().map(seen));
        self.came.notify_one();
    }
    fn wants_refresh(&self) -> bool { self.refresh.swap(false, Ordering::Relaxed) }
    fn rate(&self) -> u32 { 0 }
    fn seen(&self, wait: Duration) -> Option<Seen> {
        self.came.wait_timeout_while(self.coming.lock().unwrap(), wait, |coming| coming.is_empty()).unwrap().0.pop_front()
    }
    fn refresh(&self, _: &Arc<str>) { self.refresh.store(true, Ordering::Relaxed); }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::channel::mpsc::unbounded;

    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let since = Instant::now();
        while !done() { assert!(since.elapsed() < Duration::from_secs(10), "{what}"); std::thread::sleep(Duration::from_millis(10)); }
    }

    #[test]
    fn pictures_get_smaller_with_what_gets_through_and_do_not_go_back_and_forth() {
        assert_eq!(fits(0, 1), (600_000, 1));
        assert_eq!(fits(5_000_000, 1), (2_500_000, 2));
        assert_eq!(fits(100_000, 2), (100_000, 0));
        // 440 000 is enough to stay at the middle size, not to come back to it.
        assert_eq!((fits(550_000, 1).1, fits(550_000, 0).1), (1, 0));
    }

    #[test]
    fn a_camera_goes_by_its_name_and_the_first_stands_in() {
        let names = ["a", "b"].map(str::to_owned);
        assert_eq!([(None, false), (Some("b"), false), (Some("b"), true), (Some("a"), true), (Some("gone"), true)].map(|(wanted, next)| pick(&names, wanted, next)), [0, 1, 0, 1, 0].map(Some));
        assert_eq!(pick(&[], Some("a"), false), None);
    }

    #[cfg(windows)]
    #[test]
    fn windows_devices_use_wasapi_and_media_foundation() {
        gst::init().unwrap();
        for name in [SPEAKER, MICROPHONE, "mfvideosrc"] {
            assert!(has(name), "missing Windows plugin for {name}");
        }
        let mic = Device { id: "{0.0.1.00000000}.{12345678-1234-1234-1234-123456789abc}".into(), name: String::new() };
        let source = sound_end(MICROPHONE, "autoaudiosrc", "phone", Some(&mic));
        let pipe = made(&format!("{source} name=mic ! fakesink")).unwrap();
        let end = pipe.by_name("mic").unwrap();
        assert_eq!(end.property::<String>("device"), mic.id);
        assert!(end.property::<bool>("low-latency"));
        assert!(!end.property::<bool>("loopback"));
    }

    #[test]
    fn a_device_is_named_to_the_sound_server_and_none_is_left_to_it() {
        gst::init().unwrap();
        if !has(SPEAKER) { return; }
        let odd = Device { id: "a \"b\" \\c".into(), name: String::new() };
        let made = |chosen| made(&format!("audiotestsrc ! {} name=end", sound_end(SPEAKER, "", "phone", chosen))).unwrap().by_name("end").unwrap().property::<Option<String>>("device");
        assert_eq!(made(Some(&odd)), Some(odd.id.clone()));
        assert_eq!(made(None), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_speaker_keeps_in_step_so_that_it_comes_back_after_a_hang() {
        gst::init().unwrap();
        if !has(SPEAKER) { return; }
        let end = made(&format!("audiotestsrc ! {} name=end", sound_end(SPEAKER, "", "phone", None))).unwrap().by_name("end").unwrap();
        assert_eq!(end.property_value("slave-method").serialize().unwrap(), "resample");
        let line = Arc::new(Mirror::default()) as Arc<dyn Line>;
        let sound = Sound::between(&line, Some("audiotestsrc is-live=true"), "fakesink sync=true", unbounded().0).unwrap();
        until("it plays", || sound._runs.pipe.clock().is_some());
        assert!(sound._runs.pipe.clock().unwrap().is::<gst::SystemClock>());
    }

    #[test]
    fn what_the_camera_films_can_be_seen_on_the_other_side() {
        gst::init().unwrap();
        let mirror = Arc::new(Mirror::default());
        let (line, (tell, _signs)) = (mirror.clone() as Arc<dyn Line>, unbounded());
        let source = gst::parse::bin_from_description("videotestsrc is-live=true pattern=red ! capsfilter caps=video/x-raw,width=1280,height=720,framerate=30/1", true).unwrap();
        let camera = Camera::from(source.upcast(), (String::new(), 1), &line, Instant::now(), tell.clone()).expect("a camera");
        until("sees itself", || taken(&camera.mine).is_some());
        assert!(mirror.coming.lock().unwrap().is_empty(), "nothing leaves before the call was taken");
        let pictures = Pictures::watch(&line, tell).unwrap();
        camera.send();
        let mut seen = Vec::new();
        until("is seen", || { seen = pictures.taken(); !seen.is_empty() });
        let (_, picture) = &seen[0];
        assert_eq!((picture.size(0).width.0, picture.size(0).height.0), (960, 540));
        let [blue, green, red] = [0, 1, 2].map(|at| picture.as_bytes(0).unwrap()[4 * (960 * 270 + 480) + at]);
        assert!(red > 200 && green < 60 && blue < 60, "{red} {green} {blue}");
    }

    #[test]
    fn one_who_comes_late_asks_for_a_fresh_picture_and_gets_it() {
        gst::init().unwrap();
        let mirror = Arc::new(Mirror::default());
        let (line, (tell, _signs)) = (mirror.clone() as Arc<dyn Line>, unbounded());
        let source = gst::parse::bin_from_description("videotestsrc is-live=true ! capsfilter caps=video/x-raw,width=640,height=480,framerate=30/1", true).unwrap();
        let camera = Camera::from(source.upcast(), (String::new(), 1), &line, Instant::now(), tell.clone()).unwrap();
        camera.send();
        until("films", || mirror.coming.lock().unwrap().len() > 8);
        mirror.coming.lock().unwrap().clear();
        let pictures = Pictures::watch(&line, tell).unwrap();
        until("is seen", || !pictures.taken().is_empty());
    }

    #[test]
    fn everyone_in_a_group_is_seen_at_once() {
        gst::init().unwrap();
        let mirror = Arc::new(Mirror::of(vec!["a".into(), "b".into()]));
        let (line, (tell, _signs)) = (mirror as Arc<dyn Line>, unbounded());
        let source = gst::parse::bin_from_description("videotestsrc is-live=true ! capsfilter caps=video/x-raw,width=640,height=480,framerate=30/1", true).unwrap();
        let camera = Camera::from(source.upcast(), (String::new(), 1), &line, Instant::now(), tell.clone()).unwrap();
        let pictures = Pictures::watch(&line, tell).unwrap();
        camera.send();
        let mut seen = std::collections::BTreeSet::new();
        until("both are seen", || { seen.extend(pictures.taken().into_iter().map(|(track, _)| track)); seen.len() == 2 });
    }

    #[test]
    fn the_microphone_is_heard_with_the_echo_taken_out() {
        let mirror = Arc::new(Mirror::default());
        let (tell, mut signs) = unbounded();
        let sound = Sound::between(&(mirror.clone() as Arc<dyn Line>), Some("audiotestsrc is-live=true"), "fakesink sync=true", tell);
        assert!(sound.is_some());
        until("hears", || mirror.heard.load(Ordering::Relaxed) > RATE / 2);
        assert!(signs.try_recv().is_err(), "nothing broke");
    }

    #[test]
    fn a_missing_microphone_is_told_of() {
        let (tell, mut signs) = unbounded();
        let _sound = Sound::between(&(Arc::new(Mirror::default()) as Arc<dyn Line>), Some("filesrc location=/nonexistent ! rawaudioparse"), "fakesink sync=true", tell);
        until("told", || signs.try_recv() == Ok(Sign::NoSound));
    }

    #[test]
    fn tones_are_neither_silent_nor_too_loud_and_pause() {
        for (tone, pause) in [(Tone::Rings, 2.0), (Tone::Waits, 3.)] {
            let all: Vec<i16> = (0..6 * RATE).map(|at| tone.at(at)).collect();
            let most = all.iter().map(|one| one.unsigned_abs()).max().unwrap();
            assert!((2_000..24_000).contains(&most), "{tone:?} {most}");
            assert_eq!(tone.at((pause * RATE as f32) as usize), 0);
            assert!(all.windows(2).all(|two| two[0].abs_diff(two[1]) < 4_000), "{tone:?} clicks");
        }
    }
}
