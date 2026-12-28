//! The encrypted connection that carries a call: WebRTC, by `str0m`. It is told the time and what came
//! over the network, and says what is to be sent; it opens no socket and starts no thread.

use std::{
    collections::VecDeque,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use messenger_signal::KeyPair;
use rand::{CryptoRng, RngCore};
use str0m::{
    Candidate, CandidateKind, Event, Input, Output, Rtc, RtcConfig,
    change::{SdpAnswer, SdpOffer, SdpPendingOffer},
    format::Codec,
    media::{Direction, MediaKind, MediaTime, Mid, Pt},
    net::{Protocol, Receive},
};

use crate::{
    path,
    proof::{ATTRIBUTE, Proof, prove},
};

/// Sound is counted in samples of this many a second, whatever it was recorded at.
pub const CLOCK: u32 = 48_000;
/// How a caller on a phone names the form of its media, and what `str0m` knows it by.
const FORM: (&str, &str) = (" RTP/SAVPF ", " UDP/TLS/RTP/SAVPF ");
/// The caller leaves it to us who begins to encrypt. It is quicker if we do: we know the way first.
const EITHER: (&str, &str) = ("a=setup:actpass", "a=setup:passive");
/// Where Meta's relays listen: at one port, for everything.
const RELAY: u16 = 40_003;
/// A relay is asked for our address until it answers.
const ASK_AGAIN: Duration = Duration::from_millis(500);
const ASK_TIMES: u8 = 6;
/// Each side is asked every few seconds whether it is still there, also where nobody speaks.
const SILENT: Duration = Duration::from_secs(6);

/// Who this side is, as encrypted chats know this device.
#[derive(Clone, Copy)]
pub struct Me<'a> {
    pub account: &'a str,
    pub device: u32,
    pub identity: &'a KeyPair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// The other side's description is not one that a call can come of.
    Offer,
    /// Nothing shows that it is the other person's: whoever passed it on may have changed it.
    Unproven,
    /// The connection is not usable any more.
    Broken,
}

/// This side's description, and what a join says beside it.
#[derive(Debug, Clone, PartialEq)]
pub struct Description {
    pub text: String,
    pub track: String,
}

/// A piece of sound as it was encoded.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// When it is to be heard, on the clock of the sender: see [`CLOCK`]. It never runs over.
    pub at: u64,
    pub came: Instant,
    pub sound: Arc<[u8]>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Send { from: SocketAddr, to: SocketAddr, bytes: Vec<u8> },
    /// One more way to reach this side, to be told to the other.
    Way(String),
    /// Both can hear each other. Said again after [`Step::Cut`].
    Connected,
    /// Nothing gets through for now.
    Cut,
    /// The other side closed the connection.
    Closed,
    Heard(Heard),
    /// Nothing is to be done until then, or until something comes.
    Wait(Instant),
}

/// The question for our address, from one of our sockets.
struct Asking {
    from: SocketAddr,
    relays: Vec<SocketAddr>,
    transaction: [u8; 12],
    next: Instant,
    left: u8,
}

pub struct Talk {
    rtc: Rtc,
    sound: Mid,
    codec: Pt,
    name: String,
    asking: Vec<Asking>,
    steps: VecDeque<Step>,
    /// When something last came, once connected.
    heard_from: Option<Instant>,
    cut: bool,
}

impl std::fmt::Debug for Talk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Talk").field("connected", &self.rtc.is_connected()).finish_non_exhaustive()
    }
}

/// The values of an attribute, wherever it stands in a description.
fn all<'a>(description: &'a str, attribute: &'a str) -> impl Iterator<Item = &'a str> {
    description.lines().filter_map(move |line| line.strip_prefix("a=")?.strip_prefix(attribute)?.strip_prefix(':'))
}

/// The one value of an attribute that may stand there several times.
fn one<'a>(description: &'a str, attribute: &'a str) -> Option<&'a str> {
    let mut values = all(description, attribute);
    let first = values.next()?;
    values.all(|value| value == first).then_some(first)
}

fn name(rng: &mut impl RngCore) -> String {
    (rng.next_u64() >> 1).to_string()
}

/// The name of the first medium of this kind that is in use.
fn medium<'a>(description: &'a str, kind: &str) -> Option<&'a str> {
    let mut lines = description.lines();
    lines.find(|line| line.strip_prefix("m=").and_then(|line| line.strip_prefix(kind)).is_some_and(|line| !line.starts_with(" 0 ")))?;
    lines.take_while(|line| !line.starts_with("m=")).find_map(|line| line.strip_prefix("a=mid:"))
}

/// Whether the description comes from a device of `caller`. `known` are the devices whose keys encrypted chats have:
/// a new device is met here as it is there, but one that is known must have kept its key.
fn proven(offer: &str, caller: &str, known: &[(u32, [u8; 32])]) -> bool {
    let (Some(proof), Some(fingerprint)) = (one(offer, ATTRIBUTE).and_then(Proof::read), one(offer, "fingerprint")) else { return false };
    proof.holds(caller, fingerprint)
        && known.iter().all(|(device, key)| *device != proof.device || key == proof.identity.raw())
}

fn connection(addresses: &[SocketAddr], now: Instant) -> Result<Rtc, Fault> {
    let mut rtc = RtcConfig::new()
        .set_crypto_provider(Arc::new(crate::crypto::provider()))
        .clear_codecs()
        .enable_opus(true, false)
        // What is late is sorted where it is played, which knows how long it can wait.
        .set_reordering_size_audio(0)
        .build(now);
    for address in addresses {
        rtc.add_local_candidate(Candidate::host(*address, "udp").map_err(|_| Fault::Broken)?);
    }
    Ok(rtc)
}

/// Our description as it is sent, with the proof that it is ours.
fn written<R: RngCore + CryptoRng>(description: &str, me: Me<'_>, rng: &mut R) -> Result<String, Fault> {
    let fingerprint = one(description, "fingerprint").ok_or(Fault::Broken)?;
    let proof = prove(me.identity, me.account, me.device, fingerprint, rng).ok_or(Fault::Broken)?;
    let mut text = String::with_capacity(description.len() + proof.len());
    let mut said = false;
    for line in description.lines() {
        // Ways are told one by one: more come later. The rest is what no client of Meta's says.
        if line.starts_with("a=candidate:")
            || matches!(line, "a=end-of-candidates" | "a=extmap-allow-mixed")
            || line.starts_with("a=ssrc:") && line.contains(" msid:")
        {
            continue;
        }
        if line.starts_with("o=") {
            text += &format!("o=- {} 2 IN IP4 127.0.0.1\r\n", name(rng));
            continue;
        }
        if line.starts_with("m=") && !said {
            said = true;
            text += &format!("a={ATTRIBUTE}:{proof}\r\n");
        }
        text += line;
        text += "\r\n";
    }
    Ok(text)
}

/// A way to reach this side, as it is told. `name` is that of our description.
fn told(way: &Candidate, name: &str) -> String {
    let way = way.to_sdp_string();
    format!("{} generation 0 ufrag {name} network-cost 10", way.strip_prefix("a=").unwrap_or(&way).trim_end())
}

fn host(address: SocketAddr, name: &str) -> Result<String, Fault> {
    Ok(told(&Candidate::host(address, "udp").map_err(|_| Fault::Broken)?, name))
}

/// Whether sound goes both ways after this description: whoever only rings does not hear yet.
pub fn hears(description: &str) -> bool {
    let mut lines = description.lines().skip_while(|line| !line.starts_with("m=audio ")).peekable();
    let used = lines.next().is_some_and(|line| !line.starts_with("m=audio 0 "));
    used && !lines.take_while(|line| !line.starts_with("m=")).any(|line| matches!(line.trim(), "a=inactive" | "a=recvonly" | "a=sendonly"))
}

/// A call to someone who has not taken it yet.
pub struct Asked {
    rtc: Rtc,
    pending: SdpPendingOffer,
    sound: Mid,
    name: String,
    addresses: Vec<SocketAddr>,
}

impl Asked {
    /// Offers a call. `addresses` are those of this side's sockets.
    pub fn offer<R: RngCore + CryptoRng>(me: Me<'_>, addresses: &[SocketAddr], now: Instant, rng: &mut R) -> Result<(Self, Description), Fault> {
        let mut rtc = connection(addresses, now)?;
        let (group, track) = (name(rng), name(rng));
        let mut change = rtc.sdp_api();
        let sound = change.add_media(MediaKind::Audio, Direction::SendRecv, Some(group), Some(track.clone()), None);
        change.add_channel("data".into());
        let (offer, pending) = change.apply().ok_or(Fault::Broken)?;
        let offer = offer.to_sdp_string();
        let name = one(&offer, "ice-ufrag").ok_or(Fault::Broken)?.to_owned();
        let text = written(&offer, me, rng)?;
        Ok((Self { rtc, pending, sound, name, addresses: addresses.to_vec() }, Description { text, track }))
    }

    /// The ways to reach this side that are known by now.
    pub fn ways(&self) -> Vec<String> {
        self.addresses.iter().filter_map(|address| host(*address, &self.name).ok()).collect()
    }

    pub fn medium(&self) -> String {
        self.sound.to_string()
    }

    /// `callee` took the call. `known` as for [`Talk::answer`].
    pub fn answered(
        mut self,
        answer: &str,
        callee: &str,
        known: &[(u32, [u8; 32])],
        now: Instant,
        rng: &mut impl RngCore,
    ) -> Result<Talk, Fault> {
        if !proven(answer, callee, known) {
            return Err(Fault::Unproven);
        }
        let answer = SdpAnswer::from_sdp_string(answer).map_err(|_| Fault::Offer)?;
        self.rtc.sdp_api().accept_answer(self.pending, answer).map_err(|_| Fault::Offer)?;
        Talk::begun(self.rtc, self.sound, self.name, &self.addresses, now, rng)
    }
}

impl Talk {
    /// Answers an offer. `addresses` are those of this side's sockets, and `relays` say how those look from outside.
    pub fn answer<R: RngCore + CryptoRng>(
        offer: &str,
        caller: &str,
        known: &[(u32, [u8; 32])],
        me: Me<'_>,
        (addresses, relays): (&[SocketAddr], &[SocketAddr]),
        now: Instant,
        rng: &mut R,
    ) -> Result<(Self, Description), Fault> {
        if !proven(offer, caller, known) {
            return Err(Fault::Unproven);
        }
        let mut rtc = connection(addresses, now)?;
        let offer = SdpOffer::from_sdp_string(&offer.replace(FORM.0, FORM.1).replace(EITHER.0, EITHER.1)).map_err(|_| Fault::Offer)?;
        let answer = rtc.sdp_api().accept_offer(offer).map_err(|_| Fault::Offer)?.to_sdp_string().replace(FORM.1, FORM.0);

        let sound = medium(&answer, "audio").map(Mid::from).filter(|sound| rtc.media(*sound).is_some()).ok_or(Fault::Offer)?;
        // It took over the names of the caller's stream and track; ours has its own.
        let (stream, theirs) = all(&answer, "msid").find_map(|value| value.split_once(' ')).ok_or(Fault::Broken)?;
        let (group, track) = (name(rng), name(rng));
        let answer = answer
            .replace(&format!("{stream} {theirs}"), &format!("{group} {track}"))
            .replace(&format!("WMS {stream}"), &format!("WMS {group}"));
        let name = one(&answer, "ice-ufrag").ok_or(Fault::Broken)?.to_owned();
        let text = written(&answer, me, rng)?;
        let mut talk = Self::begun(rtc, sound, name, addresses, now, rng)?;
        for asking in &mut talk.asking {
            asking.relays = relays.iter().copied().filter(|relay| relay.is_ipv4() == asking.from.is_ipv4()).collect();
        }
        for address in addresses {
            talk.steps.push_back(Step::Way(host(*address, &talk.name)?));
        }
        Ok((talk, Description { text, track }))
    }

    /// With both descriptions known.
    fn begun(mut rtc: Rtc, sound: Mid, name: String, addresses: &[SocketAddr], now: Instant, rng: &mut impl RngCore) -> Result<Self, Fault> {
        let codec = rtc
            .writer(sound)
            .and_then(|writer| writer.payload_params().find(|codec| codec.spec().codec == Codec::Opus).map(|codec| codec.pt()))
            .ok_or(Fault::Offer)?;
        let asking = addresses
            .iter()
            .map(|from| {
                let mut transaction = [0; 12];
                rng.fill_bytes(&mut transaction);
                Asking { from: *from, relays: Vec::new(), transaction, next: now, left: ASK_TIMES }
            })
            .collect();
        Ok(Self { rtc, sound, codec, name, asking, steps: VecDeque::new(), heard_from: None, cut: false })
    }

    /// A way to reach the other side, as it was told. One of a form not known here is left out.
    pub fn way(&mut self, line: &str) {
        let Ok(way) = Candidate::from_sdp_string(line) else { return };
        // The other side's relay tells our address as well, where there was no ring to name one.
        if way.kind() == CandidateKind::Relayed {
            let relay = SocketAddr::new(way.addr().ip(), RELAY);
            for asking in self.asking.iter_mut().filter(|asking| asking.relays.is_empty() && asking.from.is_ipv4() == relay.is_ipv4()) {
                asking.relays.push(relay);
                asking.left = ASK_TIMES;
            }
        }
        self.rtc.add_remote_candidate(way);
    }

    /// Takes what came over the network. What is not of this call is dropped.
    pub fn take(&mut self, from: SocketAddr, to: SocketAddr, bytes: &[u8], now: Instant) -> Result<(), Fault> {
        if let Some(at) = self.asking.iter().position(|asking| asking.from == to && asking.relays.contains(&from))
            && let Some(seen) = path::answer(bytes, &self.asking[at].transaction)
        {
            self.asking.remove(at);
            if let Ok(way) = Candidate::server_reflexive(seen, to, "udp") {
                // The same as from inside where there is no router between.
                if self.rtc.add_local_candidate(way.clone()).is_some() && seen != to {
                    let told = told(&way, &self.name);
                    self.steps.push_back(Step::Way(told));
                }
            }
            return Ok(());
        }
        let Ok(contents) = bytes.try_into() else { return Ok(()) };
        let input = Input::Receive(now, Receive { proto: Protocol::Udp, source: from, destination: to, contents });
        if !self.rtc.accepts(&input) {
            return Ok(());
        }
        self.rtc.handle_input(input).map_err(|_| Fault::Broken)?;
        if let Some(last) = &mut self.heard_from {
            *last = now;
            if std::mem::take(&mut self.cut) {
                self.steps.push_back(Step::Connected);
            }
        }
        Ok(())
    }

    /// What is to be done now. To be asked until it says [`Step::Wait`].
    pub fn next(&mut self, now: Instant) -> Result<Step, Fault> {
        if let Some(step) = self.steps.pop_front() {
            return Ok(step);
        }
        for asking in &mut self.asking {
            if asking.next <= now && asking.left > 0 {
                asking.left -= 1;
                asking.next = now + ASK_AGAIN;
                let bytes = path::question(&asking.transaction).to_vec();
                self.steps.extend(asking.relays.iter().map(|to| Step::Send { from: asking.from, to: *to, bytes: bytes.clone() }));
            }
        }
        if let Some(step) = self.steps.pop_front() {
            return Ok(step);
        }
        let silent = self.heard_from.filter(|_| !self.cut).map(|last| last + SILENT);
        if silent.is_some_and(|silent| silent <= now) {
            self.cut = true;
            return Ok(Step::Cut);
        }
        let mut timed = false;
        loop {
            match self.rtc.poll_output().map_err(|_| Fault::Broken)? {
                Output::Transmit(send) => {
                    return Ok(Step::Send { from: send.source, to: send.destination, bytes: send.contents.to_vec() });
                }
                Output::Event(event) => {
                    if let Some(step) = self.step(event, now) {
                        return Ok(step);
                    }
                }
                Output::Timeout(until) if until <= now && !timed => {
                    timed = true;
                    self.rtc.handle_input(Input::Timeout(now)).map_err(|_| Fault::Broken)?;
                }
                Output::Timeout(until) => {
                    let asking = self.asking.iter().filter(|asking| asking.left > 0).map(|asking| asking.next).min();
                    return Ok(Step::Wait([asking, silent].into_iter().flatten().fold(until, Instant::min)));
                }
            }
        }
    }

    fn step(&mut self, event: Event, now: Instant) -> Option<Step> {
        match event {
            Event::Connected => {
                self.heard_from = Some(now);
                Some(Step::Connected)
            }
            Event::Closed => Some(Step::Closed),
            Event::MediaData(data) if data.mid == self.sound && data.pt == self.codec => {
                Some(Step::Heard(Heard { at: data.time.numer(), came: data.network_time, sound: data.data }))
            }
            _ => None,
        }
    }

    /// Says an encoded piece of sound, `at` samples after the first.
    pub fn say(&mut self, sound: &[u8], at: u64, now: Instant) -> Result<(), Fault> {
        if sound.is_empty() || !self.rtc.is_connected() {
            return Ok(());
        }
        let time = MediaTime::new(at, str0m::media::Frequency::FORTY_EIGHT_KHZ);
        let writer = self.rtc.writer(self.sound).ok_or(Fault::Broken)?;
        writer.write(self.codec, now, time, sound).map_err(|_| Fault::Broken)
    }

    /// The medium that the ways are for, as the descriptions name it.
    pub fn medium(&self) -> String {
        self.sound.to_string()
    }

    /// Tells the other side over the connection that it ends. What [`Talk::next`] says after this is the last.
    pub fn close(&mut self) {
        let _ = self.rtc.close();
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rand::rngs::OsRng;

    pub(crate) const CALLER: &str = "20";
    pub(crate) const ACCOUNT: &str = "10";

    pub(crate) fn at(address: &str) -> SocketAddr {
        address.parse().unwrap()
    }

    /// The other side of a call, whose offer is written as a phone writes it.
    pub(crate) struct Caller {
        pub(crate) rtc: Rtc,
        pub(crate) sound: Mid,
        pending: Option<SdpPendingOffer>,
        pub(crate) here: SocketAddr,
        pub(crate) heard: Vec<Vec<u8>>,
    }

    impl Caller {
        pub(crate) fn new(identity: &KeyPair, now: Instant) -> (Self, String) {
            let here = at("10.0.0.1:1000");
            let mut rtc = RtcConfig::new()
                .set_crypto_provider(Arc::new(crate::crypto::provider()))
                .clear_codecs()
                .enable_opus(true, false)
                .enable_h264(true)
                .build(now);
            rtc.add_local_candidate(Candidate::host(here, "udp").unwrap());
            let mut change = rtc.sdp_api();
            let sound = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
            change.add_media(MediaKind::Video, Direction::SendRecv, None, None, None);
            change.add_channel("data".into());
            let (offer, pending) = change.apply().unwrap();
            let offer = offer.to_sdp_string().replace(FORM.1, FORM.0).replace("RTP/SAVPF 111", "RTP/SAVPF 96 111 63");
            let offer = offer.replace("a=rtpmap:111", "a=rtpmap:96 mlow-red-1/48000/2\r\na=rtpmap:63 red/48000/2\r\na=fmtp:63 111/111\r\na=rtpmap:111");
            let print = one(&offer, "fingerprint").unwrap();
            let proof = prove(identity, CALLER, 154, print, &mut OsRng).unwrap();
            let offer = offer.replacen("m=audio", &format!("a={ATTRIBUTE}:{proof}\r\nm=audio"), 1);
            (Self { rtc, sound, pending: Some(pending), here, heard: Vec::new() }, offer)
        }

        /// The other side again, which is called this time and takes it.
        pub(crate) fn called(identity: &KeyPair, offer: &str, now: Instant) -> (Self, String) {
            let here = at("10.0.0.1:1000");
            let mut rtc = connection(&[here], now).unwrap();
            let answer = rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(offer).unwrap()).unwrap().to_sdp_string();
            let sound = medium(&answer, "audio").map(Mid::from).unwrap();
            let text = written(&answer, Me { account: CALLER, device: 154, identity }, &mut OsRng).unwrap();
            (Self { rtc, sound, pending: None, here, heard: Vec::new() }, text)
        }

        pub(crate) fn answered(&mut self, description: &str) {
            let answer = SdpAnswer::from_sdp_string(&description.replace(FORM.0, FORM.1)).unwrap();
            self.rtc.sdp_api().accept_answer(self.pending.take().unwrap(), answer).unwrap();
        }

        pub(crate) fn say(&mut self, sound: &[u8], time: u64, now: Instant) {
            let writer = self.rtc.writer(self.sound).unwrap();
            let codec = writer.payload_params().next().unwrap().pt();
            writer.write(codec, now, MediaTime::new(time, str0m::media::Frequency::FORTY_EIGHT_KHZ), sound).unwrap();
        }
    }

    fn answer(offer: &str, known: &[(u32, [u8; 32])], me: &KeyPair, now: Instant) -> Result<(Talk, Description), Fault> {
        let me = Me { account: ACCOUNT, device: 66, identity: me };
        Talk::answer(offer, CALLER, known, me, (&[at("10.0.0.2:2000")], &[at("9.9.9.9:40003"), at("[::9]:40003")]), now, &mut OsRng)
    }

    /// Passes everything on between the two for a while. The router of this side answers for the relay.
    fn run(talk: &mut Talk, caller: &mut Caller, now: &mut Instant, time: Duration) -> Vec<Step> {
        let mut steps = Vec::new();
        let until = *now + time;
        while *now < until {
            loop {
                match talk.next(*now).unwrap() {
                    Step::Wait(_) => break,
                    Step::Send { from, to, bytes } if to == caller.here => {
                        let receive = Receive { proto: Protocol::Udp, source: from, destination: to, contents: bytes.as_slice().try_into().unwrap() };
                        caller.rtc.handle_input(Input::Receive(*now, receive)).unwrap();
                    }
                    Step::Send { from, to, bytes } => {
                        assert_eq!((to, bytes.len()), (at("9.9.9.9:40003"), 20), "a question to the relay of the same kind");
                        let mut reply = vec![1, 1, 0, 12];
                        reply.extend(&bytes[4..]);
                        reply.extend([0, 0x20, 0, 8, 0, 1, 0x21 ^ 0x07, 0x12 ^ 0xd0, 0x21 ^ 7, 0x12 ^ 7, 0xa4 ^ 7, 0x42 ^ 7]);
                        talk.take(to, from, &reply, *now).unwrap();
                    }
                    Step::Way(line) => {
                        caller.rtc.add_remote_candidate(Candidate::from_sdp_string(&line).unwrap());
                        steps.push(Step::Way(line));
                    }
                    step => steps.push(step),
                }
            }
            loop {
                match caller.rtc.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(send) if send.destination == at("10.0.0.2:2000") => {
                        talk.take(send.source, send.destination, &send.contents, *now).unwrap();
                    }
                    Output::Event(Event::MediaData(data)) => caller.heard.push(data.data.to_vec()),
                    _ => {}
                }
            }
            *now += Duration::from_millis(5);
            caller.rtc.handle_input(Input::Timeout(*now)).unwrap();
        }
        steps
    }

    #[test]
    fn a_call_is_answered_and_both_are_heard() {
        let (theirs, ours) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mut now = Instant::now();
        let (mut caller, offer) = Caller::new(&theirs, now);
        let (mut talk, description) = answer(&offer, &[(154, *theirs.public().raw())], &ours, now).unwrap();

        let text = &description.text;
        assert!(text.contains(&format!(" {}\r\n", description.track)) && !text.contains("a=candidate"), "{text}");
        assert!(all(&offer, "msid").all(|theirs| !text.contains(theirs)), "names of its own: {text}");
        let proof = Proof::read(one(text, ATTRIBUTE).unwrap()).unwrap();
        assert!(proof.holds(ACCOUNT, one(text, "fingerprint").unwrap()) && proof.identity == *ours.public());
        assert!(text.contains("m=audio 9 RTP/SAVPF 111\r\n") && !text.contains("mlow"), "{text}");
        assert!(!text.contains("H264") && text.contains("a=setup:active"), "no pictures yet: {text}");

        caller.answered(text);
        talk.way(&format!("candidate:1 1 udp 2113937151 {} {} typ host generation 0 ufrag x network-id 1", caller.here.ip(), caller.here.port()));
        talk.way("not a way");
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_secs(2));
        let ways: Vec<_> = steps.iter().filter_map(|step| if let Step::Way(way) = step { Some(way) } else { None }).collect();
        assert!(ways.len() == 2 && ways[0].contains("10.0.0.2 2000 typ host"), "{ways:?}");
        assert!(ways[1].contains("7.7.7.7 2000 typ srflx"), "{ways:?}");
        assert!(steps.contains(&Step::Connected), "{steps:?}");

        for piece in 0..5u8 {
            talk.say(&[piece + 1; 30], u64::from(piece) * 960, now).unwrap();
            caller.say(&[piece + 101; 40], 5_000 + u64::from(piece) * 960, now);
            now += Duration::from_millis(20);
        }
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_millis(200));
        let heard: Vec<_> = steps.iter().filter_map(|step| if let Step::Heard(heard) = step { Some(heard) } else { None }).collect();
        assert_eq!(heard.iter().map(|heard| heard.sound[0]).collect::<Vec<_>>(), [101, 102, 103, 104, 105]);
        assert!(heard.windows(2).all(|two| two[1].at - two[0].at == 960), "{heard:?}");
        assert_eq!(caller.heard, (1..=5).map(|piece| vec![piece; 30]).collect::<Vec<_>>());

        caller.rtc.close().unwrap();
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_millis(200));
        assert!(steps.contains(&Step::Closed), "{steps:?}");
    }

    #[test]
    fn a_call_is_offered_and_taken() {
        let (theirs, ours) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mut now = Instant::now();
        let me = Me { account: ACCOUNT, device: 66, identity: &ours };
        let offer = |now| Asked::offer(me, &[at("10.0.0.2:2000")], now, &mut OsRng).unwrap();
        let (asked, description) = offer(now);
        let text = &description.text;
        assert!(text.contains(&format!(" {}\r\n", description.track)) && !text.contains("a=candidate"), "{text}");
        assert!(text.contains("m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n") && text.contains("a=setup:actpass") && hears(text), "{text}");
        assert!(Proof::read(one(text, ATTRIBUTE).unwrap()).unwrap().holds(ACCOUNT, one(text, "fingerprint").unwrap()));
        assert!(asked.ways().len() == 1 && asked.ways()[0].contains("10.0.0.2 2000 typ host"), "{:?}", asked.ways());

        let (mut callee, answer) = Caller::called(&theirs, text, now);
        assert!(hears(&answer) && !hears(&answer.replace("a=sendrecv", "a=inactive")) && !hears("v=0"), "{answer}");
        let known = [(154, *theirs.public().raw())];
        let mut talk = asked.answered(&answer, CALLER, &known, now, &mut OsRng).unwrap();
        callee.rtc.add_remote_candidate(Candidate::host(at("10.0.0.2:2000"), "udp").unwrap());
        talk.way("candidate:1 1 udp 2113937151 10.0.0.1 1000 typ host");
        // Nobody has said which relay tells our address, until the other side names its own.
        talk.way("candidate:2 1 udp 58662655 9.9.9.9 54460 typ relay raddr 0.0.0.0 rport 9 generation 0 ufrag x network-id 1");
        let steps = run(&mut talk, &mut callee, &mut now, Duration::from_secs(2));
        let ways: Vec<_> = steps.iter().filter_map(|step| if let Step::Way(way) = step { Some(way) } else { None }).collect();
        assert!(ways.len() == 1 && ways[0].contains("7.7.7.7 2000 typ srflx"), "{ways:?}");
        assert!(steps.contains(&Step::Connected), "{steps:?}");
        talk.say(&[9; 30], 0, now).unwrap();
        callee.say(&[7; 40], 0, now);
        let steps = run(&mut talk, &mut callee, &mut now, Duration::from_millis(200));
        assert!(steps.iter().any(|step| matches!(step, Step::Heard(heard) if heard.sound[0] == 7)));
        assert_eq!(callee.heard, [vec![9; 30]]);

        let (asked, description) = offer(now);
        let (_, answer) = Caller::called(&KeyPair::generate(&mut OsRng), &description.text, now);
        assert_eq!(asked.answered(&answer, CALLER, &known, now, &mut OsRng).err(), Some(Fault::Unproven), "another key");
    }

    #[test]
    fn an_offer_that_is_not_the_callers_is_not_answered() {
        let (theirs, ours) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let now = Instant::now();
        let (_, offer) = Caller::new(&theirs, now);
        let fault = |offer: &str, known: &[(u32, [u8; 32])]| answer(offer, known, &ours, now).err();
        assert_eq!(fault(&offer, &[]), None, "a device met for the first time");
        assert_eq!(fault(&offer, &[(3, [1; 32])]), None, "beside another one");
        assert_eq!(fault(&offer, &[(154, [1; 32])]), Some(Fault::Unproven), "a known device with another key");

        let bare: String = offer.lines().filter(|line| !line.contains(ATTRIBUTE)).map(|line| format!("{line}\r\n")).collect();
        assert_eq!(fault(&bare, &[]), Some(Fault::Unproven));
        let print = one(&offer, "fingerprint").unwrap().to_owned();
        let turned = print[..8].to_owned() + &print[8..].chars().rev().collect::<String>();
        assert_eq!(fault(&offer.replace(&print, &turned), &[]), Some(Fault::Unproven), "another certificate");
        assert_eq!(fault(&offer.replacen(&print, &turned, 1), &[]), Some(Fault::Unproven), "for one medium only");
        let (_, other) = Caller::new(&KeyPair::generate(&mut OsRng), now);
        let second = one(&other, ATTRIBUTE).unwrap();
        assert_eq!(fault(&offer.replacen("m=audio", &format!("a={ATTRIBUTE}:{second}\r\nm=audio"), 1), &[]), Some(Fault::Unproven), "two proofs");
    }

    #[test]
    fn the_connection_is_said_to_be_cut_when_nothing_comes() {
        let (theirs, ours) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mut now = Instant::now();
        let (mut caller, offer) = Caller::new(&theirs, now);
        let (mut talk, description) = answer(&offer, &[], &ours, now).unwrap();
        caller.answered(&description.text);
        talk.way("candidate:1 1 udp 2113937151 10.0.0.1 1000 typ host");
        run(&mut talk, &mut caller, &mut now, Duration::from_secs(2));
        let mut steps = Vec::new();
        for _ in 0..400 {
            now += Duration::from_millis(50);
            loop {
                let step = talk.next(now).unwrap();
                if matches!(step, Step::Wait(_)) {
                    break;
                }
                if !matches!(step, Step::Send { .. }) {
                    steps.push(step);
                }
            }
        }
        assert_eq!(steps, [Step::Cut]);
        // The caller did not notice, and its next word shows that it is back.
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_secs(5));
        assert_eq!(steps, [Step::Connected]);
    }
}
