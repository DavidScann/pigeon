//! The sound that is heard in a chat.

use crate::{data::Message, film::{Signal, works::Works}, files, room::Room};
use futures::{StreamExt, channel::mpsc};
use gpui::{Context, Task};
use std::{path::Path, time::Duration};

/// How often the place of what plays is shown anew.
const TICK: Duration = Duration::from_millis(200);

/// Endings of files that are heard here though they were sent as files.
pub fn named(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ending)| ["mp3", "m4a", "aac", "ogg", "oga", "opus", "wav", "flac"].iter().any(|one| ending.eq_ignore_ascii_case(one)))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_song_is_known_by_its_name() {
        for name in ["a.mp3", "a.b.FLAC", "Voice.Opus"] { assert!(named(name), "{name}"); }
        for name in ["mp3", "a.pdf", "", "a.mp3.zip"] { assert!(!named(name), "{name}"); }
    }
}
