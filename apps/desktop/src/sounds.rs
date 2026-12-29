//! Sounds of chats: the one that is heard, and how one is made ready for an encrypted chat. Such a chat plays only
//! voice messages, so a song goes as one: Opus in Ogg, with its length and its bars.

use crate::{data::Message, film::{Signal, works::Works}, files, room::Room};
use futures::{StreamExt, channel::mpsc};
use gpui::{Context, Task};
use std::{path::Path, time::Duration};

pub use works::noted;

/// How many bars are told of a sound.
pub const BARS: usize = 64;
/// How often the place of what plays is shown anew.
const TICK: Duration = Duration::from_millis(200);

/// Endings of files that are heard here though they were sent as files.
pub fn named(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ending)| ["mp3", "m4a", "aac", "ogg", "oga", "opus", "wav", "flac"].iter().any(|one| ending.eq_ignore_ascii_case(one)))
}

/// Bars from 0 to 100 out of how loud each moment is, against the loudest.
fn bars(levels: &[f64]) -> Vec<u8> {
    let count = BARS.min(levels.len());
    let means: Vec<f64> = (0..count).map(|at| {
        let part = &levels[at * levels.len() / count..(at + 1) * levels.len() / count];
        part.iter().sum::<f64>() / part.len() as f64
    }).collect();
    let most = means.iter().copied().fold(0.01, f64::max);
    means.iter().map(|mean| (mean / most * 100.).round() as u8).collect()
}

/// The sound that was started last in a chat. It ends with the chat.
pub struct Tune {
    message: String,
    token: i64,
    works: Works,
    pub playing: bool,
    /// Where it is and how long it takes, in seconds.
    pub at: f64,
    pub long: f64,
    ticks: Option<Task<()>>,
    _hears: Task<()>,
}

impl Tune {
    pub fn is(&self, message: &str, token: i64) -> bool { self.message == message && self.token == token }

    /// It plays, or was stopped on its way.
    pub fn under_way(&self) -> bool { self.playing || self.at > 0. }

    /// How far it is, from 0 to 1.
    pub fn part(&self) -> Option<f32> { self.under_way().then(|| if self.long > 0. { (self.at / self.long) as f32 } else { 0. }) }

    fn look(&mut self) {
        let (at, long) = self.works.place();
        (self.at, self.long) = (at.unwrap_or(self.at), long.unwrap_or(self.long));
    }

    fn play(&mut self, on: bool, cx: &mut Context<Room>) {
        self.works.play(on);
        self.playing = on;
        self.ticks = on.then(|| cx.spawn(async move |room, cx| loop {
            cx.background_executor().timer(TICK).await;
            if room.update(cx, |room, cx| { if let Some(tune) = &mut room.tune { tune.look(); } cx.notify(); }).is_err() { return; }
        }));
        cx.notify();
    }
}

impl Room {
    /// Plays a sound, or stops the one that plays.
    pub fn sound(&mut self, message: &Message, token: i64, cx: &mut Context<Self>) {
        if let Some(tune) = self.tune.as_mut().filter(|tune| tune.is(&message.id, token)) { let on = !tune.playing; return tune.play(on, cx); }
        let (room, id) = (cx.weak_entity(), message.id.clone());
        self.core.update(cx, |core, cx| core.with_file(message, token, cx, move |_, file, cx| {
            cx.defer(move |cx| { let _ = room.update(cx, |room, cx| room.start(id, token, &file, cx)); });
        }));
    }

    fn start(&mut self, message: String, token: i64, file: &Path, cx: &mut Context<Self>) {
        let (send, mut signals) = mpsc::unbounded();
        let Some(works) = files::is_sound(file).then(|| Works::sound(file, send)).flatten() else {
            if files::plays(file) { cx.open_with_system(file); } else { self.core.update(cx, |core, cx| core.say("Can’t open this file here. Save it instead.", cx)); }
            return;
        };
        works.loud(100);
        let hears = cx.spawn(async move |room, cx| {
            while let Some(signal) = signals.next().await { if room.update(cx, |room, cx| room.signal(&signal, cx)).is_err() { return; } }
        });
        let mut tune = Tune { message, token, works, playing: false, at: 0., long: 0., ticks: None, _hears: hears };
        tune.play(true, cx);
        self.tune = Some(tune);
    }

    fn signal(&mut self, signal: &Signal, cx: &mut Context<Self>) {
        let Some(tune) = &mut self.tune else { return };
        match signal {
            Signal::Ended => { tune.play(false, cx); tune.works.go(0., true); tune.at = 0.; }
            Signal::Broken => { self.tune = None; self.core.update(cx, |core, cx| core.say("Can’t play this file.", cx)); cx.notify(); }
            Signal::Ready => { tune.look(); cx.notify(); }
            Signal::Picture => {}
        }
    }

    /// Goes on from this part of the sound that was started, from 0 to 1.
    pub fn seek_sound(&mut self, part: f64, cx: &mut Context<Self>) {
        let Some(tune) = self.tune.as_mut().filter(|tune| tune.long > 0.) else { return };
        tune.at = tune.long * part;
        tune.works.go(tune.at, true);
        cx.notify();
    }
}

#[cfg(any(target_os = "linux", windows))]
mod works {
    use gstreamer::{self as gst, prelude::*};
    use gstreamer_app::AppSink;
    use std::{path::Path, time::{Duration, Instant}};

    /// How long the next piece may take.
    const PATIENCE: Duration = Duration::from_secs(10);
    const RATE: usize = 48_000;
    /// One level is read for each tenth of a second.
    const STEP: usize = RATE / 10;

    /// The length of a sound in seconds and its bars. With `to`, it is written there as Opus in Ogg, too.
    pub fn noted(file: &Path, to: Option<&Path>) -> Option<(u32, Vec<u8>)> {
        gst::init().ok()?;
        let writes = if to.is_some() { "both. ! queue ! opusenc name=notes bitrate=128000 ! oggmux ! filesink name=out" } else { "" };
        let pipe = gst::parse::launch(&format!("filesrc name=in ! decodebin ! audioconvert ! audioresample ! audio/x-raw,format=S16LE,layout=interleaved,rate={RATE},channels=[1,2] ! tee name=both \
            both. ! queue ! appsink name=heard sync=false max-buffers=50 {writes}")).ok()?.downcast::<gst::Pipeline>().ok()?;
        pipe.by_name("in")?.set_property("location", file.to_str()?);
        if let Some(to) = to { pipe.by_name("out")?.set_property("location", to.to_str()?); }
        // The title, the cover and what else a song says of itself stay here.
        if let Some(notes) = pipe.by_name("notes") {
            notes.static_pad("sink")?.add_probe(gst::PadProbeType::EVENT_DOWNSTREAM, |_, about| match &about.data {
                Some(gst::PadProbeData::Event(event)) if event.type_() == gst::EventType::Tag => gst::PadProbeReturn::Drop,
                _ => gst::PadProbeReturn::Ok,
            });
        }
        let heard = pipe.by_name("heard")?.downcast::<AppSink>().ok()?;
        let read = pipe.set_state(gst::State::Playing).ok().and_then(|_| listen(&pipe, &heard));
        let _ = pipe.set_state(gst::State::Null);
        if read.is_none() && let Some(to) = to { let _ = std::fs::remove_file(to); }
        read
    }

    fn listen(pipe: &gst::Pipeline, heard: &AppSink) -> Option<(u32, Vec<u8>)> {
        let bus = pipe.bus()?;
        let (mut levels, mut sum, mut count, mut frames, mut whole) = (Vec::new(), 0f64, 0usize, 0usize, false);
        loop {
            let began = Instant::now();
            let sample = loop {
                if let Some(sample) = heard.try_pull_sample(gst::ClockTime::from_mseconds(100)) { break Some(sample); }
                match bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos]).map(|message| message.type_()) {
                    Some(gst::MessageType::Eos) => whole = true,
                    Some(_) => return None,
                    None => {}
                }
                if heard.is_eos() { break None; }
                if began.elapsed() > PATIENCE { return None; }
            };
            let Some(sample) = sample else { break };
            let channels = usize::try_from(sample.caps()?.structure(0)?.get::<i32>("channels").ok()?).ok()?.max(1);
            let bytes = sample.buffer()?.map_readable().ok()?;
            for frame in bytes.chunks_exact(2 * channels) {
                let one = f64::from(i16::from_le_bytes([frame[0], frame[1]])) / 32_768.;
                sum += one * one;
                (count, frames) = (count + 1, frames + 1);
                if count == STEP { levels.push((sum / count as f64).sqrt()); (sum, count) = (0., 0); }
            }
        }
        // The file is whole once every end of it says so.
        if !whole {
            let last = bus.timed_pop_filtered(gst::ClockTime::from_seconds(PATIENCE.as_secs()), &[gst::MessageType::Error, gst::MessageType::Eos])?;
            if last.type_() != gst::MessageType::Eos { return None; }
        }
        if count > 0 { levels.push((sum / count as f64).sqrt()); }
        (frames > 0).then(|| (u32::try_from(frames.div_ceil(RATE)).unwrap_or(u32::MAX), super::bars(&levels)))
    }
}

/// Elsewhere a sound goes as a file.
#[cfg(not(any(target_os = "linux", windows)))]
mod works {
    pub fn noted(_: &std::path::Path, _: Option<&std::path::Path>) -> Option<(u32, Vec<u8>)> { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_stand_against_the_loudest() {
        assert_eq!(bars(&[]), Vec::<u8>::new());
        assert_eq!(bars(&[0.1, 0.2, 0.05]), [50, 100, 25]);
        assert_eq!(bars(&[0.; 200]), [0; BARS]);
        let all = bars(&(0..1000).map(f64::from).collect::<Vec<_>>());
        assert_eq!((all.len(), all[BARS - 1]), (BARS, 100));
        assert!(all.is_sorted());
    }

    #[test]
    fn a_song_is_known_by_its_name() {
        for name in ["a.mp3", "a.b.FLAC", "Voice.Opus"] { assert!(named(name), "{name}"); }
        for name in ["mp3", "a.pdf", "", "a.mp3.zip"] { assert!(!named(name), "{name}"); }
    }
}
