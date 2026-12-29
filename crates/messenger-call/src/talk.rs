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
    bwe::{Bitrate, BweKind},
    change::{SdpAnswer, SdpOffer, SdpPendingOffer},
    format::Codec,
    media::{Direction, Frequency, KeyframeRequestKind, MediaKind, MediaTime, Mid, Pt},
    net::{Protocol, Receive},
    rtp::{RawPacket, rtcp::Rtcp},
};

use crate::{
    again::Again,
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
/// The one form of pictures that every phone can write and read, and that Meta's apps take: H.264, the plainest
/// kind, up to 1280 by 720.
const PICTURES: (u8, u8, u32) = (108, 109, 0x42_e01f);
/// Pictures are counted in so many parts of a second.
pub const PICTURE_CLOCK: u32 = 90_000;
/// What pictures begin with and what they may come to, in bits a second.
const RATE: (u64, u64) = (600_000, 2_500_000);

/// Whoever is not louder than this, in decibels under the loudest there is, does not talk.
const QUIET: i8 = -50;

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
    /// The camera's track, unless there can be no pictures.
    pub picture: Option<String>,
}

/// A piece of sound as it was encoded.
#[derive(Debug, Clone, PartialEq)]
pub struct Heard {
    /// When it is to be heard, on the clock of the sender: see [`CLOCK`]. It never runs over.
    pub at: u64,
    pub came: Instant,
    /// Whose it is, in the call of a group: the name of the track. Empty between two.
    pub voice: Arc<str>,
    pub sound: Arc<[u8]>,
}

/// A picture as it was encoded.
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    /// On the clock of the sender: see [`PICTURE_CLOCK`].
    pub at: u64,
    /// The track it is on, in the call of a group. Empty between two.
    pub track: Arc<str>,
    /// Whether it needs none before it.
    pub fresh: bool,
    /// Whether nothing is missing since the last one.
    pub whole: bool,
    pub picture: Arc<[u8]>,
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
    Seen(Seen),
    /// The other side needs a picture from us that needs none before it.
    Fresh,
    /// So many bits a second get through, for the pictures.
    Rate(u32),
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

/// The names of our stream and tracks.
#[derive(Clone)]
struct Names {
    group: String,
    sound: String,
    picture: String,
}

pub struct Talk {
    rtc: Rtc,
    sound: Mid,
    codec: Pt,
    pictures: Option<(Mid, Pt)>,
    /// Where the engine itself does not send lost pictures again.
    again: Option<Again>,
    names: Names,
    /// Which track comes on which line, in the call of a group.
    lines: Vec<(Mid, Arc<str>)>,
    /// Our ways, for as long as they lead here.
    ways: Vec<Candidate>,
    /// Every relay that was told so far.
    relays: Vec<SocketAddr>,
    name: String,
    asking: Vec<Asking>,
    steps: VecDeque<Step>,
    /// From where to where the last piece of a picture went.
    path: Option<(SocketAddr, SocketAddr)>,
    /// When something last came, once connected.
    heard_from: Option<Instant>,
    cut: bool,
}

impl Asking {
    fn new(from: SocketAddr, now: Instant, rng: &mut impl RngCore) -> Self {
        let mut transaction = [0; 12];
        rng.fill_bytes(&mut transaction);
        Self { from, relays: Vec::new(), transaction, next: now, left: ASK_TIMES }
    }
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

/// The lines of a server's description on which something comes, with the name of the track.
fn lines(offer: &str) -> Vec<(Mid, Arc<str>)> {
    let track = |line: &str| {
        let value = |attribute| all(line, attribute).next();
        let comes = line.lines().any(|line| matches!(line.trim(), "a=sendonly" | "a=sendrecv"));
        Some((Mid::from(value("mid").filter(|_| comes)?), value("msid")?.split_whitespace().nth(1)?.into()))
    };
    offer.split("\nm=").skip(1).filter_map(track).collect()
}

/// Whether the description comes from a device of `caller`. `known` are the devices whose keys encrypted chats have:
/// a new device is met here as it is there, but one that is known must have kept its key.
fn proven(offer: &str, caller: &str, known: &[(u32, [u8; 32])]) -> bool {
    let (Some(proof), Some(fingerprint)) = (one(offer, ATTRIBUTE).and_then(Proof::read), one(offer, "fingerprint")) else { return false };
    proof.holds(caller, fingerprint)
        && known.iter().all(|(device, key)| *device != proof.device || key == proof.identity.raw())
}

/// Asks for what gets lost of the other side's pictures. The engine leaves that out where the other side has no
/// stream of its own for it: see [`Again`].
fn asks(rtc: &mut Rtc, pictures: Mid) {
    if let Some(stream) = rtc.direct_api().stream_rx_by_mid(pictures, None) {
        stream.suppress_nack(false);
    }
}

/// A way that leads nowhere any more is given up within seconds: a phone goes from one network to another.
fn impatient(rtc: &mut RtcConfig) {
    rtc.set_max_stun_rto(Duration::from_secs(1));
    rtc.set_max_stun_retransmits(5);
}

fn connection(addresses: &[SocketAddr], now: Instant) -> Result<Rtc, Fault> {
    let mut rtc = RtcConfig::new()
        .set_crypto_provider(Arc::new(crate::crypto::provider()))
        .clear_codecs()
        .enable_opus(true, false)
        .enable_bwe(Some(Bitrate::bps(RATE.0)))
        // To hear of what the other side misses: see [`Again`].
        .enable_raw_packets(true)
        // What is late is sorted where it is played, which knows how long it can wait.
        .set_reordering_size_audio(0)
        // A lost piece of a picture is waited for as long as it takes to come again.
        .set_reordering_size_video(60);
    impatient(&mut rtc);
    let (form, again, profile) = PICTURES;
    rtc.codec_config().add_h264(form.into(), Some(again.into()), true, profile);
    let mut rtc = rtc.build(now);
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

impl Names {
    fn new(rng: &mut impl RngCore) -> Self {
        Self { group: name(rng), sound: name(rng), picture: name(rng) }
    }

    /// Puts them in an answer, which took over the names of the other side's.
    fn in_answer(&self, answer: &str) -> String {
        let mut track = "";
        let mut text = String::with_capacity(answer.len() + 64);
        for line in answer.lines() {
            if let Some(medium) = line.strip_prefix("m=") {
                track = if medium.starts_with("audio") { &self.sound } else { &self.picture };
            }
            if line.starts_with("a=msid:") {
                text += &format!("a=msid:{} {track}", self.group);
            } else if line.starts_with("a=msid-semantic:") {
                text += &format!("a=msid-semantic: WMS {}", self.group);
            } else {
                text += line;
            }
            text += "\r\n";
        }
        text
    }

    fn describe(self, text: String, pictures: bool) -> Description {
        Description { text, track: self.sound, picture: pictures.then_some(self.picture) }
    }
}

/// A call to someone who has not taken it yet.
pub struct Asked {
    rtc: Rtc,
    pending: SdpPendingOffer,
    sound: Mid,
    pictures: Mid,
    names: Names,
    name: String,
    addresses: Vec<SocketAddr>,
}

impl Asked {
    /// Offers a call. `addresses` are those of this side's sockets.
    pub fn offer<R: RngCore + CryptoRng>(me: Me<'_>, addresses: &[SocketAddr], now: Instant, rng: &mut R) -> Result<(Self, Description), Fault> {
        let (asked, mut description) = Self::gather(addresses, now, rng)?;
        description.text = written(&description.text, me, rng)?;
        Ok((asked, description))
    }

    /// Asks to be let into the call of a group. A server of Meta's is at the other end, which knows this side by the
    /// session, so there is no proof in it.
    pub fn gather(addresses: &[SocketAddr], now: Instant, rng: &mut impl RngCore) -> Result<(Self, Description), Fault> {
        let mut rtc = connection(addresses, now)?;
        let names = Names::new(rng);
        let mut change = rtc.sdp_api();
        let mut add = |kind, track: &str| change.add_media(kind, Direction::SendRecv, Some(names.group.clone()), Some(track.into()), None);
        // Pictures are agreed on in every call, so that a camera can be turned on without another round.
        let (sound, pictures) = (add(MediaKind::Audio, &names.sound), add(MediaKind::Video, &names.picture));
        change.add_channel("data".into());
        let (offer, pending) = change.apply().ok_or(Fault::Broken)?;
        let offer = offer.to_sdp_string();
        let name = one(&offer, "ice-ufrag").ok_or(Fault::Broken)?.to_owned();
        let description = names.clone().describe(offer, true);
        Ok((Self { rtc, pending, sound, pictures, names, name, addresses: addresses.to_vec() }, description))
    }

    /// The ways to reach this side that are known by now.
    pub fn ways(&self) -> Vec<String> {
        self.addresses.iter().filter_map(|address| host(*address, &self.name).ok()).collect()
    }

    pub fn medium(&self) -> String {
        self.sound.to_string()
    }

    /// This device is in another network: `addresses` are those of its sockets now.
    pub fn moved(&mut self, addresses: &[SocketAddr]) {
        let host = |address: &SocketAddr| Candidate::host(*address, "udp").ok();
        for way in self.addresses.iter().filter_map(host) {
            self.rtc.direct_api().invalidate_candidate(&way);
        }
        for way in addresses.iter().filter_map(host) {
            self.rtc.add_local_candidate(way);
        }
        self.addresses = addresses.to_vec();
    }

    /// `callee` took the call. `known` as for [`Talk::answer`].
    pub fn answered(
        self,
        answer: &str,
        callee: &str,
        known: &[(u32, [u8; 32])],
        now: Instant,
        rng: &mut impl RngCore,
    ) -> Result<Talk, Fault> {
        if !proven(answer, callee, known) {
            return Err(Fault::Unproven);
        }
        self.admitted(answer, now, rng)
    }

    /// The server lets this side into the call of a group.
    pub fn admitted(mut self, answer: &str, now: Instant, rng: &mut impl RngCore) -> Result<Talk, Fault> {
        let answer = SdpAnswer::from_sdp_string(&answer.replace(FORM.0, FORM.1)).map_err(|_| Fault::Offer)?;
        self.rtc.sdp_api().accept_answer(self.pending, answer).map_err(|_| Fault::Offer)?;
        Talk::begun(self.rtc, (self.sound, Some(self.pictures)), self.names, self.name, &self.addresses, now, rng)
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
        // The answer names the form as the offer does: another Pigeon does not name it as a phone does.
        let form = offer.contains(FORM.0);
        let offer = SdpOffer::from_sdp_string(&offer.replace(FORM.0, FORM.1).replace(EITHER.0, EITHER.1)).map_err(|_| Fault::Offer)?;
        let answer = rtc.sdp_api().accept_offer(offer).map_err(|_| Fault::Offer)?.to_sdp_string();
        let answer = if form { answer.replace(FORM.1, FORM.0) } else { answer };

        let sound = medium(&answer, "audio").map(Mid::from).filter(|sound| rtc.media(*sound).is_some()).ok_or(Fault::Offer)?;
        let pictures = medium(&answer, "video").map(Mid::from).filter(|pictures| rtc.media(*pictures).is_some());
        let names = Names::new(rng);
        let answer = names.in_answer(&answer);
        let name = one(&answer, "ice-ufrag").ok_or(Fault::Broken)?.to_owned();
        let text = written(&answer, me, rng)?;
        let mut talk = Self::begun(rtc, (sound, pictures), names.clone(), name, addresses, now, rng)?;
        relays.iter().for_each(|relay| talk.relay(*relay));
        for address in addresses {
            talk.steps.push_back(Step::Way(host(*address, &talk.name)?));
        }
        let description = names.describe(text, talk.pictures.is_some());
        Ok((talk, description))
    }

    /// With both descriptions known.
    fn begun(
        mut rtc: Rtc,
        (sound, pictures): (Mid, Option<Mid>),
        names: Names,
        name: String,
        addresses: &[SocketAddr],
        now: Instant,
        rng: &mut impl RngCore,
    ) -> Result<Self, Fault> {
        let mut codec = |medium, wanted| {
            let writer = rtc.writer(medium)?;
            writer.payload_params().find(|codec| codec.spec().codec == wanted).map(|codec| codec.pt())
        };
        let form = codec(sound, Codec::Opus).ok_or(Fault::Offer)?;
        let pictures = pictures.and_then(|pictures| Some((pictures, codec(pictures, Codec::H264)?)));
        let alone = pictures.is_some_and(|(medium, form)| {
            rtc.writer(medium).is_some_and(|writer| writer.payload_params().any(|codec| codec.pt() == form && codec.resend().is_none()))
        });
        let again = pictures.filter(|_| alone).map(|(_, form)| Again::new(*form));
        let ways = addresses.iter().filter_map(|address| Candidate::host(*address, "udp").ok()).collect();
        let asking = addresses.iter().map(|from| Asking::new(*from, now, rng)).collect();
        Ok(Self {
            rtc,
            sound,
            codec: form,
            pictures,
            again,
            names,
            lines: Vec::new(),
            ways,
            relays: Vec::new(),
            name,
            asking,
            steps: VecDeque::new(),
            path: None,
            heard_from: None,
            cut: false,
        })
    }

    /// A relay, which also tells how our sockets look from outside.
    pub fn relay(&mut self, relay: SocketAddr) {
        if self.relays.contains(&relay) {
            return;
        }
        // One of each kind of address is enough.
        for asking in self.asking.iter_mut().filter(|asking| asking.relays.is_empty() && asking.from.is_ipv4() == relay.is_ipv4()) {
            asking.relays.push(relay);
            asking.left = ASK_TIMES;
        }
        self.relays.push(relay);
    }

    /// This device is in another network: `addresses` are those of its sockets now.
    pub fn moved(&mut self, addresses: &[SocketAddr], now: Instant, rng: &mut impl RngCore) -> Result<(), Fault> {
        for way in std::mem::take(&mut self.ways) {
            if way.kind() == CandidateKind::Host && addresses.contains(&way.addr()) {
                self.ways.push(way);
            } else {
                self.rtc.direct_api().invalidate_candidate(&way);
            }
        }
        self.asking.retain(|asking| addresses.contains(&asking.from));
        let kept: Vec<_> = self.ways.iter().map(Candidate::addr).collect();
        for address in addresses.iter().filter(|address| !kept.contains(address)) {
            let way = Candidate::host(*address, "udp").map_err(|_| Fault::Broken)?;
            self.rtc.add_local_candidate(way.clone());
            self.steps.push_back(Step::Way(told(&way, &self.name)));
            self.ways.push(way);
            let mut asking = Asking::new(*address, now, rng);
            asking.relays = self.relays.iter().copied().find(|relay| relay.is_ipv4() == address.is_ipv4()).into_iter().collect();
            self.asking.push(asking);
        }
        Ok(())
    }

    /// The other side offers the call anew, after a change on its side. Gives our answer.
    pub fn offered<R: RngCore + CryptoRng>(
        &mut self,
        offer: &str,
        caller: &str,
        known: &[(u32, [u8; 32])],
        me: Me<'_>,
        rng: &mut R,
    ) -> Result<String, Fault> {
        if !proven(offer, caller, known) {
            return Err(Fault::Unproven);
        }
        let form = offer.contains(FORM.0);
        let offer = SdpOffer::from_sdp_string(&offer.replace(FORM.0, FORM.1)).map_err(|_| Fault::Offer)?;
        let answer = self.rtc.sdp_api().accept_offer(offer).map_err(|_| Fault::Offer)?.to_sdp_string();
        let answer = self.names.in_answer(&if form { answer.replace(FORM.1, FORM.0) } else { answer });
        written(&answer, me, rng)
    }

    /// The server offers the call of a group anew: someone came or left, each of whom has lines of their own.
    /// Gives our answer.
    pub fn regrouped(&mut self, offer: &str) -> Result<String, Fault> {
        let (lines, form) = (lines(offer), offer.contains(FORM.0));
        let offer = SdpOffer::from_sdp_string(&offer.replace(FORM.0, FORM.1)).map_err(|_| Fault::Offer)?;
        let answer = self.rtc.sdp_api().accept_offer(offer).map_err(|_| Fault::Offer)?.to_sdp_string();
        self.lines = lines;
        Ok(if form { answer.replace(FORM.1, FORM.0) } else { answer })
    }

    /// A way to reach the other side, as it was told. One of a form not known here is left out.
    pub fn way(&mut self, line: &str) {
        let Ok(way) = Candidate::from_sdp_string(line) else { return };
        // The other side's relay tells our address as well, where there was no ring to name one.
        if way.kind() == CandidateKind::Relayed {
            self.relay(SocketAddr::new(way.addr().ip(), RELAY));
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
                    self.ways.push(way);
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
                    if self.again.as_mut().is_some_and(|again| again.sent(&send.contents, now)) {
                        self.path = Some((send.source, send.destination));
                    }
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

    fn track(&self, line: Mid) -> Option<Arc<str>> {
        self.lines.iter().find(|(mid, _)| *mid == line).map(|(_, track)| Arc::clone(track))
    }

    fn step(&mut self, event: Event, now: Instant) -> Option<Step> {
        match event {
            Event::Connected => {
                self.heard_from = Some(now);
                Some(Step::Connected)
            }
            Event::Closed => Some(Step::Closed),
            Event::MediaData(data) if data.params.spec().codec == Codec::Opus => {
                let voice = self.track(data.mid).unwrap_or_default();
                Some(Step::Heard(Heard { at: data.time.numer(), came: data.network_time, voice, sound: data.data }))
            }
            Event::MediaData(data) if data.params.spec().codec == Codec::H264 => {
                let ours = self.pictures.is_some_and(|(medium, _)| medium == data.mid);
                let track = self.track(data.mid).or_else(|| ours.then(Arc::default))?;
                asks(&mut self.rtc, data.mid);
                Some(Step::Seen(Seen { track, at: data.time.numer(), fresh: data.is_keyframe(), whole: data.contiguous, picture: data.data }))
            }
            Event::RawPacket(packet) => {
                if let (RawPacket::RtcpRx(Rtcp::Nack(missing)), Some(again), Some((from, to))) = (*packet, &mut self.again, self.path) {
                    // One number, and which of the sixteen after it.
                    let numbers = missing.reports.iter().flat_map(|one| {
                        std::iter::once(one.pid).chain((0..16).filter(|bit| one.blp >> bit & 1 == 1).map(|bit| one.pid.wrapping_add(bit + 1)))
                    });
                    self.steps.extend(numbers.filter_map(|number| again.missed(number, now)).map(|bytes| Step::Send { from, to, bytes }));
                }
                self.steps.pop_front()
            }
            Event::KeyframeRequest(wanted) if self.pictures.is_some_and(|(medium, _)| medium == wanted.mid) => Some(Step::Fresh),
            Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. } | BweKind::Remb { estimate, .. }) => {
                Some(Step::Rate(u32::try_from(estimate.as_u64()).unwrap_or(u32::MAX)))
            }
            _ => None,
        }
    }

    /// Whether pictures can go to the other side.
    pub fn has_pictures(&self) -> bool {
        self.pictures.is_some()
    }

    /// This side's camera is on, or off again.
    pub fn camera(&mut self, on: bool) {
        self.rtc.bwe().set_bitrate(Bitrate::ZERO, if on { Bitrate::bps(RATE.1) } else { Bitrate::ZERO });
    }

    /// Shows an encoded picture, `at` parts of [`PICTURE_CLOCK`] after the first.
    pub fn show(&mut self, picture: &[u8], at: u64, now: Instant) -> Result<(), Fault> {
        let Some((medium, form)) = self.pictures.filter(|_| !picture.is_empty() && self.rtc.is_connected()) else { return Ok(()) };
        let writer = self.rtc.writer(medium).ok_or(Fault::Broken)?;
        writer.write(form, now, MediaTime::new(at, Frequency::NINETY_KHZ), picture).map_err(|_| Fault::Broken)
    }

    /// Asks for a picture that needs none before it. `track` as in [`Seen`].
    pub fn refresh(&mut self, track: &str) {
        let line = self.lines.iter().find(|(_, name)| **name == *track).map(|(line, _)| *line);
        let line = line.or_else(|| self.pictures.filter(|_| track.is_empty()).map(|(medium, _)| medium));
        if let Some(mut writer) = line.and_then(|line| self.rtc.writer(line)) {
            let _ = writer.request_keyframe(None, KeyframeRequestKind::Pli);
        }
    }

    /// Says an encoded piece of sound, `at` samples after the first. `loud` is how loud it is, for a server that is to
    /// know who talks: see [`crate::sound::Said`].
    pub fn say(&mut self, sound: &[u8], at: u64, loud: Option<i8>, now: Instant) -> Result<(), Fault> {
        if sound.is_empty() || !self.rtc.is_connected() {
            return Ok(());
        }
        let time = MediaTime::new(at, str0m::media::Frequency::FORTY_EIGHT_KHZ);
        let mut writer = self.rtc.writer(self.sound).ok_or(Fault::Broken)?;
        if let Some(loud) = loud {
            writer = writer.audio_level(loud, loud > QUIET);
        }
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
        pub(crate) pictures: Mid,
        pending: Option<SdpPendingOffer>,
        pub(crate) here: SocketAddr,
        /// Where this side is reached.
        there: SocketAddr,
        pub(crate) heard: Vec<Vec<u8>>,
        seen: Vec<Vec<u8>>,
        /// How often it was asked for a picture that needs none before it.
        asked: usize,
        /// Every so many pieces of our pictures get lost on the way, once each. 0 for none.
        loses: usize,
        lost: std::collections::HashSet<[u8; 2]>,
        pieces: usize,
    }

    impl Caller {
        pub(crate) fn new(identity: &KeyPair, now: Instant) -> (Self, String) {
            let here = at("10.0.0.1:1000");
            let mut rtc = RtcConfig::new()
                .set_crypto_provider(Arc::new(crate::crypto::provider()))
                .clear_codecs()
                .enable_opus(true, false);
            // As phones do, it wants what is lost in the same stream again.
            rtc.codec_config().add_h264(PICTURES.0.into(), None, true, PICTURES.2);
            impatient(&mut rtc);
            let mut rtc = rtc.build(now);
            rtc.add_local_candidate(Candidate::host(here, "udp").unwrap());
            let mut change = rtc.sdp_api();
            let sound = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
            let pictures = change.add_media(MediaKind::Video, Direction::SendRecv, None, None, None);
            change.add_channel("data".into());
            let (offer, pending) = change.apply().unwrap();
            let offer = offer.to_sdp_string().replace(FORM.1, FORM.0).replace("RTP/SAVPF 111", "RTP/SAVPF 96 111 63");
            let offer = offer.replace("a=rtpmap:111", "a=rtpmap:96 mlow-red-1/48000/2\r\na=rtpmap:63 red/48000/2\r\na=fmtp:63 111/111\r\na=rtpmap:111");
            let print = one(&offer, "fingerprint").unwrap();
            let proof = prove(identity, CALLER, 154, print, &mut OsRng).unwrap();
            let offer = offer.replacen("m=audio", &format!("a={ATTRIBUTE}:{proof}\r\nm=audio"), 1);
            (Self::with(rtc, (sound, pictures), Some(pending)), offer)
        }

        fn with(rtc: Rtc, (sound, pictures): (Mid, Mid), pending: Option<SdpPendingOffer>) -> Self {
            let (here, there) = (at("10.0.0.1:1000"), at("10.0.0.2:2000"));
            Self { rtc, sound, pictures, pending, here, there, heard: Vec::new(), seen: Vec::new(), asked: 0, loses: 0, lost: Default::default(), pieces: 0 }
        }

        /// The other side again, which is called this time and takes it.
        pub(crate) fn called(identity: &KeyPair, offer: &str, now: Instant) -> (Self, String) {
            let here = at("10.0.0.1:1000");
            let mut rtc = connection(&[here], now).unwrap();
            let answer = rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(offer).unwrap()).unwrap().to_sdp_string();
            let sound = medium(&answer, "audio").map(Mid::from).unwrap();
            let pictures = medium(&answer, "video").map(Mid::from).unwrap();
            let text = written(&answer, Me { account: CALLER, device: 154, identity }, &mut OsRng).unwrap();
            (Self::with(rtc, (sound, pictures), None), text)
        }

        pub(crate) fn answered(&mut self, description: &str) {
            let answer = SdpAnswer::from_sdp_string(&description.replace(FORM.0, FORM.1)).unwrap();
            self.rtc.sdp_api().accept_answer(self.pending.take().unwrap(), answer).unwrap();
        }

        pub(crate) fn say(&mut self, sound: &[u8], time: u64, now: Instant) {
            let writer = self.rtc.writer(self.sound).unwrap();
            let codec = writer.payload_params().next().unwrap().pt();
            writer.write(codec, now, MediaTime::new(time, Frequency::FORTY_EIGHT_KHZ), sound).unwrap();
        }

        fn show(&mut self, picture: &[u8], time: u64, now: Instant) {
            let writer = self.rtc.writer(self.pictures).unwrap();
            let codec = writer.payload_params().find(|codec| codec.spec().codec == Codec::H264).unwrap().pt();
            writer.write(codec, now, MediaTime::new(time, Frequency::NINETY_KHZ), picture).unwrap();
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
                        if caller.loses > 0 && bytes[1] & 0x7f == PICTURES.0 && !caller.lost.contains(&bytes[2..4]) {
                            caller.pieces += 1;
                            if caller.pieces % caller.loses == 0 {
                                caller.lost.insert([bytes[2], bytes[3]]);
                                continue;
                            }
                        }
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
            asks(&mut caller.rtc, caller.pictures);
            loop {
                match caller.rtc.poll_output().unwrap() {
                    Output::Timeout(_) => break,
                    Output::Transmit(send) if send.destination == caller.there => {
                        talk.take(send.source, send.destination, &send.contents, *now).unwrap();
                    }
                    Output::Event(Event::MediaData(data)) if data.mid == caller.pictures => caller.seen.push(data.data.to_vec()),
                    Output::Event(Event::MediaData(data)) => caller.heard.push(data.data.to_vec()),
                    Output::Event(Event::KeyframeRequest(_)) => caller.asked += 1,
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
        assert!(text.contains("m=video 9 RTP/SAVPF 108") && text.contains("a=setup:active"), "{text}");
        assert!(text.contains(&format!(" {}\r\n", description.picture.unwrap())), "{text}");

        caller.answered(text);
        talk.way(&format!("candidate:1 1 udp 2113937151 {} {} typ host generation 0 ufrag x network-id 1", caller.here.ip(), caller.here.port()));
        talk.way("not a way");
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_secs(2));
        let ways: Vec<_> = steps.iter().filter_map(|step| if let Step::Way(way) = step { Some(way) } else { None }).collect();
        assert!(ways.len() == 2 && ways[0].contains("10.0.0.2 2000 typ host"), "{ways:?}");
        assert!(ways[1].contains("7.7.7.7 2000 typ srflx"), "{ways:?}");
        assert!(steps.contains(&Step::Connected), "{steps:?}");

        for piece in 0..5u8 {
            talk.say(&[piece + 1; 30], u64::from(piece) * 960, None, now).unwrap();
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

    /// A picture as an encoder gives it, longer than fits in one packet.
    fn picture(fresh: bool, fill: u8) -> Vec<u8> {
        let start = [0, 0, 0, 1];
        let settings: &[u8] = &[&start[..], &[0x67, 0x42, 0xe0, 0x1f, 0x8c, 0x8d, 0x40], &start, &[0x68, 0xce, 0x3c, 0x80]].concat();
        let whole = [&start[..], &[if fresh { 0x65 } else { 0x41 }], &[fill; 3000]].concat();
        if fresh { [settings, &whole].concat() } else { whole }
    }

    fn talking() -> (Talk, Caller, Instant, KeyPair, KeyPair) {
        let (theirs, ours) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let mut now = Instant::now();
        let (mut caller, offer) = Caller::new(&theirs, now);
        let (mut talk, description) = answer(&offer, &[], &ours, now).unwrap();
        caller.answered(&description.text);
        talk.way("candidate:1 1 udp 2113937151 10.0.0.1 1000 typ host");
        run(&mut talk, &mut caller, &mut now, Duration::from_secs(2));
        (talk, caller, now, theirs, ours)
    }

    #[test]
    fn both_see_each_other() {
        let (mut talk, mut caller, mut now, ..) = talking();
        talk.camera(true);
        let mut steps = Vec::new();
        for turn in 0..30 {
            talk.show(&picture(turn == 0, 9), turn * 3000, now).unwrap();
            caller.show(&picture(turn == 0, 7), turn * 3000, now);
            steps.extend(run(&mut talk, &mut caller, &mut now, Duration::from_millis(35)));
        }
        let seen: Vec<_> = steps.iter().filter_map(|step| if let Step::Seen(seen) = step { Some(seen) } else { None }).collect();
        assert!(seen.len() >= 29 && seen[0].fresh && !seen[1].fresh && seen.iter().all(|seen| seen.whole), "{}", seen.len());
        assert!(seen[1].picture.ends_with(&[7; 3000]) && seen[2].at - seen[1].at == 3000);
        assert!(caller.seen.len() >= 29 && caller.seen[5].ends_with(&[9; 3000]), "{}", caller.seen.len());
        assert!(steps.iter().any(|step| matches!(step, Step::Rate(rate) if *rate > 100_000)), "told how much gets through");

        talk.refresh("");
        let writer = &mut caller.rtc.writer(caller.pictures).unwrap();
        writer.request_keyframe(None, KeyframeRequestKind::Pli).unwrap();
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_millis(200));
        assert!(caller.asked == 1 && steps.contains(&Step::Fresh), "{} {steps:?}", caller.asked);
    }

    #[test]
    fn a_lost_piece_of_a_picture_is_sent_again() {
        let (mut talk, mut caller, mut now, ..) = talking();
        talk.camera(true);
        caller.loses = 10;
        for turn in 0..60 {
            talk.show(&picture(turn == 0, 9), turn * 3000, now).unwrap();
            run(&mut talk, &mut caller, &mut now, Duration::from_millis(35));
        }
        run(&mut talk, &mut caller, &mut now, Duration::from_millis(500));
        assert!(caller.lost.len() >= 15, "{} of {}", caller.lost.len(), caller.pieces);
        assert!(caller.seen.len() >= 59 && caller.asked == 0, "{}, asked {}", caller.seen.len(), caller.asked);
    }

    #[test]
    fn a_call_goes_on_in_another_network() {
        let (mut talk, mut caller, mut now, ..) = talking();
        caller.there = at("10.8.0.3:3000");
        talk.moved(&[caller.there], now, &mut OsRng).unwrap();
        // The caller says which way is taken, and this one sticks to the old one until it is surely dead.
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_secs(20));
        assert!(steps.iter().any(|step| matches!(step, Step::Way(way) if way.contains("10.8.0.3 3000 typ host"))), "{steps:?}");
        caller.heard.clear();
        talk.say(&[5; 30], 48_000, None, now).unwrap();
        caller.say(&[6; 30], 48_000, now);
        let steps = run(&mut talk, &mut caller, &mut now, Duration::from_millis(200));
        assert!(steps.iter().any(|step| matches!(step, Step::Heard(heard) if heard.sound[0] == 6)), "{steps:?}");
        assert_eq!(caller.heard, [vec![5; 30]]);
    }

    #[test]
    fn two_of_ours_agree() {
        let (theirs, ours) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let now = Instant::now();
        let me = Me { account: ACCOUNT, device: 66, identity: &ours };
        let them = Me { account: CALLER, device: 154, identity: &theirs };
        let (asked, offer) = Asked::offer(me, &[at("10.0.0.2:2000")], now, &mut OsRng).unwrap();
        let (_, answer) = Talk::answer(&offer.text, ACCOUNT, &[], them, (&[at("10.0.0.3:2000")], &[]), now, &mut OsRng).unwrap();
        assert!(answer.text.contains("m=audio 9 UDP/TLS/RTP/SAVPF 111\r\n"), "the form as it was offered: {}", answer.text);
        // An earlier Pigeon always names it as a phone does.
        asked.answered(&answer.text.replace(FORM.1, FORM.0), CALLER, &[], now, &mut OsRng).unwrap();
    }

    #[test]
    fn a_new_offer_is_answered_and_the_call_goes_on() {
        let (mut talk, mut caller, mut now, theirs, ours) = talking();
        let mut change = caller.rtc.sdp_api();
        change.ice_restart(true);
        let (offer, pending) = change.apply().unwrap();
        caller.pending = Some(pending);
        let offer = written(&offer.to_sdp_string(), Me { account: CALLER, device: 154, identity: &theirs }, &mut OsRng).unwrap();
        let me = Me { account: ACCOUNT, device: 66, identity: &ours };
        let text = talk.offered(&offer, CALLER, &[], me, &mut OsRng).unwrap();
        assert!(text.contains(&talk.names.sound) && text.contains(&talk.names.picture), "{text}");
        caller.answered(&text);
        talk.way("candidate:1 1 udp 2113937151 10.0.0.1 1000 typ host");
        caller.rtc.add_remote_candidate(Candidate::host(caller.there, "udp").unwrap());
        run(&mut talk, &mut caller, &mut now, Duration::from_secs(2));
        talk.say(&[5; 30], 48_000, None, now).unwrap();
        run(&mut talk, &mut caller, &mut now, Duration::from_millis(200));
        assert_eq!(caller.heard, [vec![5; 30]]);

        let bare: String = offer.lines().filter(|line| !line.contains(ATTRIBUTE)).map(|line| format!("{line}\r\n")).collect();
        assert_eq!(talk.offered(&bare, CALLER, &[], me, &mut OsRng), Err(Fault::Unproven));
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
        talk.say(&[9; 30], 0, None, now).unwrap();
        callee.say(&[7; 40], 0, now);
        let steps = run(&mut talk, &mut callee, &mut now, Duration::from_millis(200));
        assert!(steps.iter().any(|step| matches!(step, Step::Heard(heard) if heard.sound[0] == 7)));
        assert_eq!(callee.heard, [vec![9; 30]]);

        // Where this side says which way is taken, another network is as good within moments.
        callee.there = at("10.8.0.3:3000");
        talk.moved(&[callee.there], now, &mut OsRng).unwrap();
        run(&mut talk, &mut callee, &mut now, Duration::from_secs(2));
        talk.say(&[8; 30], 48_000, None, now).unwrap();
        run(&mut talk, &mut callee, &mut now, Duration::from_millis(200));
        assert_eq!(callee.heard, [vec![9; 30], vec![8; 30]]);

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
