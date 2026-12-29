//! What is said and heard. The microphone's samples are encoded in pieces of 20 ms, and what comes is
//! decoded and handed to the speaker in time, though the network brings it early, late or not at all.
//!
//! Samples are 48000 a second, one channel.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::Arc,
    time::{Duration, Instant},
};

use opus::{Application, Bandwidth, Bitrate, Channels, Decoder, Encoder};

use crate::talk::{CLOCK, Heard};

const MS: usize = CLOCK as usize / 1000;
/// One piece of sound as it is sent.
pub const PIECE: usize = 20 * MS;
/// The longest that Opus knows.
const LONGEST: usize = 120 * MS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoCodec;

/// Encodes the microphone.
#[derive(Debug)]
pub struct Said {
    encoder: Encoder,
    waiting: Vec<i16>,
    at: u64,
}

impl Said {
    pub fn new() -> Result<Self, NoCodec> {
        let encoder = || {
            let mut encoder = Encoder::new(CLOCK, Channels::Mono, Application::Voip)?;
            // Phones say that they play up to 8 kHz, for which this is plenty.
            encoder.set_bitrate(Bitrate::Bits(24_000))?;
            encoder.set_max_bandwidth(Bandwidth::Wideband)?;
            encoder.set_complexity(6)?;
            // A piece holds a poorer copy of the one before, for when that is lost.
            encoder.set_inband_fec(true)?;
            encoder.set_packet_loss_perc(10)?;
            encoder.set_dtx(true)?;
            Ok::<_, opus::Error>(encoder)
        };
        Ok(Self { encoder: encoder().map_err(|_| NoCodec)?, waiting: Vec::with_capacity(2 * PIECE), at: 0 })
    }

    /// Takes samples, however many, and gives each piece that got whole to `send`, with its time and how loud it is. Of silence only
    /// a little is sent.
    pub fn take(&mut self, samples: &[i16], mut send: impl FnMut(u64, i8, &[u8])) {
        self.waiting.extend_from_slice(samples);
        let mut encoded = [0; 1275];
        let mut done = 0;
        for piece in self.waiting.as_chunks::<PIECE>().0 {
            // Up to two bytes only say that nothing is said.
            if let Ok(length @ 3..) = self.encoder.encode(piece, &mut encoded) {
                send(self.at, loudness(piece), &encoded[..length]);
            }
            self.at += PIECE as u64;
            done += PIECE;
        }
        self.waiting.drain(..done);
    }
}

/// In decibels under the loudest there is: from 0 down to -127.
fn loudness(samples: &[i16]) -> i8 {
    let power = samples.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>() / samples.len().max(1) as f64;
    (10.0 * (power / f64::from(i16::MAX).powi(2)).log10()).clamp(-127.0, 0.0) as i8
}

/// How unevenly pieces come. A piece that comes this much later than the quickest is still to be in time.
#[derive(Debug, Default)]
struct Unevenness {
    /// How long each of the last pieces took, against some fixed length.
    took: VecDeque<i64>,
    now: usize,
}

impl Unevenness {
    const KEPT: usize = 200;
    const LEAST: usize = 40 * MS;
    const MOST: usize = 400 * MS;

    fn saw(&mut self, took: i64) {
        if self.took.len() == Self::KEPT {
            self.took.pop_front();
        }
        self.took.push_back(took);
        let mut sorted: Vec<i64> = self.took.iter().copied().collect();
        sorted.sort_unstable();
        // The latest few of a hundred are not worth waiting for.
        let late = sorted[(sorted.len() - 1) * 97 / 100] - sorted[0];
        self.now = usize::try_from(late).unwrap_or_default();
    }

    /// How much sound to hold back.
    fn wait(&self) -> usize {
        (self.now + 20 * MS).clamp(Self::LEAST, Self::MOST)
    }
}

/// Plays everyone who is heard at once.
#[derive(Debug, Default)]
pub struct Voices(Vec<Voice>);

#[derive(Debug)]
struct Voice {
    name: Arc<str>,
    played: Played,
    last: Instant,
}

impl Voices {
    /// Who said nothing for so long is forgotten, unless there is nobody else.
    const GONE: Duration = Duration::from_secs(30);

    /// Takes a piece that came.
    pub fn take(&mut self, heard: Heard) {
        let at = self.0.iter().position(|voice| voice.name == heard.voice).or_else(|| {
            let played = Played::new().ok()?;
            self.0.push(Voice { name: Arc::clone(&heard.voice), played, last: heard.came });
            Some(self.0.len() - 1)
        });
        if let Some(at) = at {
            self.0[at].last = heard.came;
            self.0[at].played.take(heard);
        }
    }

    /// Fills the speaker's next samples.
    pub fn play(&mut self, out: &mut [i16], now: Instant) {
        if self.0.len() > 1 {
            self.0.retain(|voice| now.saturating_duration_since(voice.last) < Self::GONE);
        }
        out.fill(0);
        let mut one = Vec::new();
        for (at, voice) in self.0.iter_mut().enumerate() {
            if at == 0 {
                voice.played.play(out, now);
                continue;
            }
            one.resize(out.len(), 0);
            voice.played.play(&mut one, now);
            out.iter_mut().zip(&one).for_each(|(all, one)| *all = all.saturating_add(*one));
        }
    }
}

/// Plays what came of one person.
#[derive(Debug)]
pub struct Played {
    decoder: Decoder,
    pieces: BTreeMap<u64, Heard>,
    /// The time of the piece to be played next, or `None` while there is nothing to play.
    next: Option<u64>,
    ready: VecDeque<i16>,
    uneven: Unevenness,
    began: Option<Instant>,
    /// How much was made up at the end, for want of the next piece.
    made_up: usize,
    /// The least that was held back in a while, and over how much sound.
    least: usize,
    over: usize,
    piece: usize,
}

impl Played {
    /// What has not come by then is not coming: the other side paused, or it is lost.
    const GIVE_UP: usize = 200 * MS;
    const MADE_UP: usize = 60 * MS;
    /// So much more than need be is not caught up little by little: some of it is left out.
    const TOO_MUCH: usize = 200 * MS;

    pub fn new() -> Result<Self, NoCodec> {
        Ok(Self {
            decoder: Decoder::new(CLOCK, Channels::Mono).map_err(|_| NoCodec)?,
            pieces: BTreeMap::new(),
            next: None,
            ready: VecDeque::new(),
            uneven: Unevenness::default(),
            began: None,
            made_up: 0,
            least: usize::MAX,
            over: 0,
            piece: PIECE,
        })
    }

    /// Takes a piece that came.
    pub fn take(&mut self, heard: Heard) {
        let began = *self.began.get_or_insert(heard.came);
        let came = heard.came.saturating_duration_since(began).as_micros() as i64 * i64::from(CLOCK) / 1_000_000;
        self.uneven.saw(came - heard.at as i64);
        if self.next.is_some_and(|next| heard.at < next) {
            return;
        }
        self.pieces.insert(heard.at, heard);
        // Nobody plays: a call that is held, or a speaker that is gone.
        while self.pieces.len() > 100 {
            self.pieces.pop_first();
        }
    }

    /// Fills the speaker's next samples.
    pub fn play(&mut self, out: &mut [i16], now: Instant) {
        while self.ready.len() < out.len() {
            self.more(now);
        }
        let ready = self.ready.drain(..out.len());
        for (to, from) in out.iter_mut().zip(ready) {
            *to = from;
        }
    }

    /// How much sound is held back now.
    pub fn held(&self) -> Duration {
        Duration::from_millis(((self.kept() + self.ready.len()) / MS) as u64)
    }

    fn kept(&self) -> usize {
        match (self.next.or(self.pieces.keys().next().copied()), self.pieces.keys().next_back()) {
            (Some(next), Some(last)) => (last + self.piece as u64).saturating_sub(next) as usize,
            _ => 0,
        }
    }

    fn silence(&mut self) {
        self.ready.extend(std::iter::repeat_n(0, 10 * MS));
    }

    fn more(&mut self, now: Instant) {
        let first = self.pieces.first_key_value().map(|(at, heard)| (*at, heard.came));
        let Some(next) = self.next else {
            // Begins once enough is held back, so that the next pieces may be late.
            let wait = self.uneven.wait();
            match first {
                Some((at, came)) if self.kept() >= wait || now.saturating_duration_since(came).as_millis() as usize * MS >= wait => {
                    // A speaker that was late begins with what is said now.
                    let at = if self.kept() > wait + Self::TOO_MUCH { self.skip() } else { at };
                    self.next = Some(at);
                    self.made_up = 0;
                    (self.least, self.over) = (usize::MAX, 0);
                }
                _ => self.silence(),
            }
            return;
        };
        match first {
            Some((at, _)) if at <= next => self.decode(next),
            Some((at, _)) if at - next > Self::GIVE_UP as u64 => self.next = None,
            // One is lost, and the one after it is here. That holds a copy of the last bit of what is missing.
            Some((at, _)) => {
                let missing = (at - next) as usize;
                let piece = self.piece.min(missing);
                if missing <= self.piece {
                    let sound = Arc::clone(&self.pieces[&at].sound);
                    self.conceal(&sound, piece);
                } else {
                    self.conceal(&[], piece);
                }
                self.next = Some(next + piece as u64);
            }
            // Not here yet. What is made up meanwhile only delays: when it comes, it is played.
            None => {
                self.made_up += 10 * MS;
                if self.made_up > Self::GIVE_UP {
                    self.next = None;
                }
                if self.made_up > Self::MADE_UP { self.silence() } else { self.conceal(&[], 10 * MS) }
            }
        }
    }

    /// Leaves out what is held back beyond need. Gives the time of the piece that comes next then.
    fn skip(&mut self) -> u64 {
        while self.pieces.len() > 1 && self.kept() > self.uneven.wait() {
            self.pieces.pop_first();
            if self.next.is_some() {
                self.next = self.pieces.keys().next().copied();
            }
        }
        self.next.or(self.pieces.keys().next().copied()).unwrap_or_default()
    }

    fn decode(&mut self, next: u64) {
        let Some((_, heard)) = self.pieces.pop_first() else { return };
        let mut samples = vec![0; LONGEST];
        let length = self.decoder.decode(&heard.sound, &mut samples, false).unwrap_or_default();
        self.next = Some(next + length.max(MS) as u64);
        if length == 0 {
            return;
        }
        samples.truncate(length);
        self.piece = length;
        self.made_up = 0;
        // More was held back than need be, all the time: catches up a little, where nobody hears it.
        self.least = self.least.min(self.kept());
        self.over += length;
        if self.over >= 500 * MS {
            if self.least > self.uneven.wait() + Self::TOO_MUCH {
                self.skip();
            } else if self.least > self.uneven.wait() + 20 * MS {
                shorten(&mut samples);
            }
            // Again soon, as long as it is too much.
            (self.over, self.least) = (400 * MS, usize::MAX);
        }
        self.ready.extend(samples);
    }

    /// Makes up `length` samples, from the copy in the next piece where there is one.
    fn conceal(&mut self, copy: &[u8], length: usize) {
        // Opus makes up multiples of 2.5 ms only.
        let mut samples = vec![0; (length.next_multiple_of(5 * MS / 2)).min(LONGEST)];
        let made = self.decoder.decode(copy, &mut samples, !copy.is_empty()).unwrap_or_default();
        if made == 0 {
            samples.fill(0);
        }
        samples.truncate(length.max(1));
        self.ready.extend(samples);
    }
}

/// Takes one wave out of a piece of sound: the one after which it goes on most alike.
fn shorten(samples: &mut Vec<i16>) {
    const FADE: usize = 5 * MS;
    let longest = (10 * MS).min(samples.len().saturating_sub(FADE));
    let shortest = 5 * MS / 2;
    if longest <= shortest {
        return;
    }
    let alike = |lag: usize| {
        let (mut both, mut one, mut other) = (0f64, 1f64, 1f64);
        for at in (0..FADE).step_by(4) {
            let (a, b) = (f64::from(samples[at]), f64::from(samples[at + lag]));
            both += a * b;
            one += a * a;
            other += b * b;
        }
        (both / (one * other).sqrt(), one + other)
    };
    let (lag, (like, loud)) = (shortest..longest)
        .step_by(4)
        .map(|lag| (lag, alike(lag)))
        .max_by(|a, b| a.1.0.total_cmp(&b.1.0))
        .expect("there is a lag to try");
    // In a loud sound that does not repeat it would be heard. Later, then.
    if like < 0.7 && loud / (FADE / 4) as f64 > 200.0 * 200.0 {
        return;
    }
    for at in 0..FADE {
        let (from, to) = (i32::from(samples[at]), i32::from(samples[at + lag]));
        samples[at] = (from + (to - from) * at as i32 / FADE as i32) as i16;
    }
    samples.drain(FADE..FADE + lag);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng};

    /// Something like a voice, around 150 Hz: a tone that stays as it is would be taken for noise.
    fn voice(length: usize) -> Vec<i16> {
        let mut turn = 0.0;
        let slow = |at: usize, often: f64| (at as f64 / f64::from(CLOCK) * std::f64::consts::TAU * often).sin();
        (0..length)
            .map(|at| {
                turn += (150.0 + 30.0 * slow(at, 1.3)) / f64::from(CLOCK) * std::f64::consts::TAU;
                let wave = (1..12).map(|over| (turn * f64::from(over)).sin() / f64::from(over)).sum::<f64>();
                (wave * 6000.0 * (0.65 + 0.35 * slow(at, 4.0))) as i16
            })
            .collect()
    }

    fn tone(length: usize) -> Vec<i16> {
        let wave = |at: usize| (at as f64 / f64::from(CLOCK) * std::f64::consts::TAU * 150.0).sin();
        (0..length).map(|at| (wave(at) * 9000.0 + wave(3 * at) * 3000.0) as i16).collect()
    }

    fn pieces(samples: &[i16]) -> Vec<(u64, Vec<u8>)> {
        let mut said = Said::new().unwrap();
        let mut pieces = Vec::new();
        for some in samples.chunks(441) {
            said.take(some, |at, _, sound| pieces.push((at, sound.to_vec())));
        }
        pieces
    }

    fn loud(samples: &[i16]) -> f64 {
        (samples.iter().map(|sample| f64::from(*sample).powi(2)).sum::<f64>() / samples.len() as f64).sqrt()
    }

    /// Plays pieces that take as long as `takes` says, in ms, or never come. Gives what was heard, and what was held back.
    fn heard(pieces: &[(u64, Vec<u8>)], mut takes: impl FnMut(usize) -> Option<u64>) -> (Vec<i16>, Vec<usize>) {
        let mut played = Played::new().unwrap();
        let start = Instant::now();
        let mut coming: Vec<_> = pieces
            .iter()
            .enumerate()
            .filter_map(|(number, (at, sound))| Some((at / MS as u64 + takes(number)?, *at, sound)))
            .collect();
        coming.sort_by_key(|(when, ..)| *when);
        let mut coming = coming.into_iter().peekable();
        let (mut all, mut held) = (Vec::new(), Vec::new());
        let last = pieces.last().unwrap().0 / MS as u64 + 20;
        for ms in (0..last).step_by(10) {
            let now = start + Duration::from_millis(ms);
            while let Some((when, at, sound)) = coming.next_if(|(when, ..)| *when <= ms) {
                let came = start + Duration::from_millis(when);
                played.take(Heard { at: at + 7_000_000, came, voice: "".into(), sound: sound.as_slice().into() });
            }
            let mut out = [0; 10 * MS];
            played.play(&mut out, now);
            all.extend(out);
            held.push(played.held().as_millis() as usize);
        }
        (all, held)
    }

    /// Hundredths of a second without sound, after the first quarter second.
    fn holes(samples: &[i16]) -> usize {
        samples[250 * MS..].chunks(10 * MS).filter(|some| loud(some) < 400.0).count()
    }

    #[test]
    fn a_voice_comes_through_soon_and_whole() {
        let voice = voice(3 * CLOCK as usize);
        let pieces = pieces(&voice);
        assert_eq!(pieces.len(), 150);
        assert_eq!(pieces[3].0, 3 * PIECE as u64);
        assert!(pieces.iter().map(|(_, sound)| sound.len()).sum::<usize>() < 3 * 4000, "32 kbit/s at the most");
        let (heard, held) = heard(&pieces, |_| Some(30));
        assert_eq!(holes(&heard), 0);
        let began = heard.chunks(10 * MS).position(|some| loud(some) > 1000.0).unwrap() * 10;
        assert!((50..=80).contains(&began), "{began} ms");
        assert!(held.iter().skip(20).all(|held| *held <= 60), "{held:?}");
        assert!((loud(&heard[CLOCK as usize..]) / loud(&voice) - 1.0).abs() < 0.15, "as loud as it was");
    }

    #[test]
    fn pieces_that_come_unevenly_are_heard_evenly() {
        let mut rng = StdRng::seed_from_u64(3);
        let pieces = pieces(&voice(10 * CLOCK as usize));
        let (heard, held) = heard(&pieces, |_| Some(30 + rng.gen_range(0..80)));
        assert!(holes(&heard) <= 3, "{}", holes(&heard));
        assert!(held.iter().skip(300).sum::<usize>() / (held.len() - 300) < 130, "{held:?}");
    }

    #[test]
    fn lost_pieces_leave_no_holes() {
        let mut rng = StdRng::seed_from_u64(4);
        let pieces = pieces(&voice(10 * CLOCK as usize));
        let (heard, _) = heard(&pieces, |_| rng.gen_bool(0.9).then_some(30));
        assert!(holes(&heard) <= 3, "{}", holes(&heard));
    }

    #[test]
    fn a_delay_that_is_over_is_caught_up() {
        let pieces = pieces(&voice(20 * CLOCK as usize));
        // For a second nothing comes, then all of it at once.
        let (heard, held) = heard(&pieces, |piece| Some(if (100..150).contains(&piece) { 30 + (150 - piece as u64) * 20 } else { 30 }));
        assert!(holes(&heard) <= 100, "{}", holes(&heard));
        let end = held[held.len() - 10..].iter().max().unwrap();
        assert!(*end <= 90, "{end} ms held back at the end: {held:?}");
    }

    #[test]
    fn a_speaker_that_is_late_plays_what_is_said_now() {
        let mut played = Played::new().unwrap();
        let start = Instant::now();
        for (at, sound) in pieces(&voice(3 * CLOCK as usize / 2)) {
            played.take(Heard { at, came: start + Duration::from_millis(at / MS as u64), voice: "".into(), sound: sound.into() });
        }
        assert!(played.held() > Duration::from_secs(1));
        let mut out = [0; 10 * MS];
        played.play(&mut out, start + Duration::from_millis(1500));
        assert!(played.held() <= Duration::from_millis(60), "{:?}", played.held());
        assert!(loud(&out) > 0.0);
    }

    #[test]
    fn silence_costs_little_and_the_next_word_is_heard() {
        let mut samples = voice(CLOCK as usize);
        samples.extend(std::iter::repeat_n(0, 3 * CLOCK as usize));
        samples.extend(voice(CLOCK as usize));
        let pieces = pieces(&samples);
        assert!(pieces.len() < 140, "{} of 250 pieces", pieces.len());
        let (heard, _) = heard(&pieces, |_| Some(30));
        assert!(loud(&heard[5 * CLOCK as usize / 2..3 * CLOCK as usize]) < 50.0);
        assert!(loud(&heard[9 * CLOCK as usize / 2..]) > 2000.0);
    }

    #[test]
    fn what_is_no_sound_does_no_harm() {
        let mut played = Played::new().unwrap();
        let now = Instant::now();
        let mut rng = StdRng::seed_from_u64(5);
        for at in 0..300u64 {
            let sound: Vec<u8> = (0..rng.gen_range(0..60)).map(|_| rng.r#gen()).collect();
            played.take(Heard { at: at * 960, came: now, voice: "".into(), sound: sound.into() });
            played.play(&mut [0; 480], now);
        }
        // Nobody played for a long time.
        assert!(played.held() < Duration::from_secs(13));
    }

    #[test]
    fn one_wave_less_is_still_the_same_sound() {
        let mut samples = tone(PIECE);
        shorten(&mut samples);
        assert_eq!(PIECE - samples.len(), CLOCK as usize / 150, "one wave of 150 Hz");
        let jump = samples.windows(2).map(|two| (i32::from(two[0]) - i32::from(two[1])).abs()).max().unwrap();
        let usual = tone(PIECE).windows(2).map(|two| (i32::from(two[0]) - i32::from(two[1])).abs()).max().unwrap();
        assert!(jump <= usual + usual / 5, "{jump} against {usual}");
    }

    #[test]
    fn everyone_is_heard_at_once() {
        let start = Instant::now();
        // Two tones, one of each person.
        let tone = |every: f64| (0..48_000).map(|at| ((f64::from(at) * every).sin() * 6000.0) as i16).collect::<Vec<_>>();
        let mut voices = Voices::default();
        let mut pieces = Vec::new();
        for (name, every) in [("a", 0.03), ("b", 0.1)] {
            Said::new().unwrap().take(&tone(every), |at, loud, sound| {
                assert!((-25..-10).contains(&loud), "{loud}");
                let came = start + Duration::from_millis(at / MS as u64);
                pieces.push(Heard { at: at + every.to_bits() % 1000, came, voice: name.into(), sound: sound.into() });
            });
        }
        pieces.sort_by_key(|piece| piece.came);
        let (mut pieces, mut all) = (pieces.into_iter().peekable(), Vec::new());
        for turn in 0..100 {
            let now = start + Duration::from_millis(turn * 10);
            while let Some(piece) = pieces.next_if(|piece| piece.came <= now) {
                voices.take(piece);
            }
            let mut out = [0; 10 * MS];
            voices.play(&mut out, now);
            all.extend(out);
        }
        let strong = |every: f64| {
            let part = &all[24_000..43_200];
            let (sin, cos) = part.iter().enumerate().fold((0.0, 0.0), |(sin, cos), (at, sample)| {
                let (at, sample) = (at as f64 * every, f64::from(*sample));
                (sin + at.sin() * sample, cos + at.cos() * sample)
            });
            sin.hypot(cos) * 2.0 / part.len() as f64
        };
        assert!(strong(0.03) > 3000.0 && strong(0.1) > 3000.0 && strong(0.06) < 500.0, "{} {} {}", strong(0.03), strong(0.1), strong(0.06));
        voices.play(&mut [0; 480], start + Duration::from_secs(60));
        assert_eq!(voices.0.len(), 0, "who is gone is forgotten");
        assert_eq!(loudness(&[0; 480]), -127);
    }
}
