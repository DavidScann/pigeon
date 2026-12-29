//! One call, from the ring to the end: what is to be said and sent at every turn. No I/O.

use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use rand::{CryptoRng, RngCore};

use crate::{
    bundle,
    message::{Answer, Event, Leave, Message, Over, Quality, Ring, Side, State, Track, Tracks, kind, sent, shows, welcome},
    talk::{Asked, Description, Fault, Heard, Me, Seen, Step, Talk, hears},
};

/// How long the ring may take to come after the call was answered, and the connection after that.
const PATIENCE: Duration = Duration::from_secs(25);
/// How long someone called is waited for. The server gives up before that.
const RINGING: Duration = Duration::from_secs(90);
/// How long nothing may get through before the call is given up.
const LOST: Duration = Duration::from_secs(20);
/// So many pictures of others are looked at at once.
const WATCHED: usize = 9;

/// What is new, for whoever shows the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// It rings: here, or with the one who is called.
    Rings { video: bool },
    /// It cannot be taken this way: it goes over a server of Meta's, or is a group's.
    NotForUs,
    Connecting,
    Talking,
    /// Nothing gets through for now.
    Cut,
    /// Whether the other person's camera is on.
    Shows(bool),
    /// Someone came into the call of a group, left it, or turned something on or off.
    People,
    Over(End),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// By the other person.
    Ended,
    /// By this side.
    Left,
    /// Taken or turned down on another device.
    Elsewhere,
    Lost,
    /// Nobody took it.
    Unanswered,
    /// The description is not proven to come from the other person.
    Unproven,
    Failed,
}

#[derive(Debug, PartialEq)]
pub enum Do {
    Say(Message),
    Send { from: SocketAddr, to: SocketAddr, bytes: Vec<u8> },
    Play(Heard),
    Show(Seen),
    /// The next picture of ours has to need none before it.
    Refresh,
    /// So many bits a second get through, for our pictures.
    Rate(u32),
    /// Who is in the call of a group now, without this side. [`News::People`] comes after it.
    People(Vec<Person>),
    Tell(News),
}

/// Someone in the call of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub id: String,
    /// Called, but not in it yet.
    pub ringing: bool,
    pub muted: bool,
    /// The tracks of their pictures: a camera, a screen, or both. See [`Seen::track`].
    pub shows: Vec<String>,
}

/// Who takes the call, or makes it.
pub struct Myself {
    pub account: String,
    pub device: u32,
    pub identity: messenger_signal::KeyPair,
    /// The devices of the other person that encrypted chats know, with their keys.
    pub known: Vec<(u32, [u8; 32])>,
}

impl Myself {
    /// For the call of a group. Its server knows this side by the session, so nothing is proven with a device there, and
    /// one that encrypted chats do not know yet can go into it. What stands in for that is used by nobody.
    pub fn in_group(account: String, rng: &mut (impl RngCore + CryptoRng)) -> Self {
        Self { account, device: 0, identity: messenger_signal::KeyPair::generate(rng), known: Vec::new() }
    }

    fn named(&self) -> Me<'_> {
        Me { account: &self.account, device: self.device, identity: &self.identity }
    }
}

impl End {
    fn of(fault: Fault) -> Self {
        if fault == Fault::Unproven { Self::Unproven } else { Self::Failed }
    }
}

/// What this side sends.
#[derive(Default)]
struct Ours {
    sound: String,
    picture: Option<String>,
    muted: bool,
    camera: bool,
    /// What the other side was told last of the two.
    told: (bool, bool),
}

impl Ours {
    fn now(&self) -> (bool, bool) {
        (self.muted, self.camera && self.picture.is_some())
    }

    fn tracks(&self) -> Tracks<'_> {
        Tracks { sound: &self.sound, muted: self.muted, picture: self.picture.as_deref().map(|picture| (picture, self.camera)) }
    }

    fn describe<'a>(&'a mut self, description: &'a Description, keys: &'a [u8]) -> Answer<'a> {
        self.sound.clone_from(&description.track);
        self.picture.clone_from(&description.picture);
        self.told = self.now();
        Answer { description: &description.text, tracks: self.tracks(), keys }
    }
}

/// Where the call stands with the server.
struct Line {
    /// None for a call of ours.
    ring: Option<Ring>,
    side: Side,
    /// The room, once the server gave it.
    room: Option<String>,
    /// Ways to the other person that came before the answer.
    ways: Vec<String>,
    /// Whether the end is still to be said, which needs the room.
    leaves: bool,
}

/// Who is in the call of a group, and what they send.
#[derive(Default)]
struct Group {
    states: Vec<(String, State)>,
    tracks: Vec<Track>,
    /// As it was said last.
    told: Vec<Person>,
    /// The tracks that the server was asked for last.
    watched: Vec<String>,
}

impl Group {
    /// Takes what the message says of them.
    fn hear(&mut self, message: &Message, event: &Event) {
        if let Event::States(states) = event {
            self.states.clone_from(states);
        }
        match (sent(message), event) {
            // With a new offer comes everything that is sent.
            (Some(tracks), Event::Offer(_)) => self.tracks = tracks,
            (Some(tracks), _) => {
                self.tracks.retain(|old| tracks.iter().all(|new| new.name != old.name));
                self.tracks.extend(tracks);
            }
            _ => {}
        }
    }

    /// Everyone but `me`, if that is new.
    fn news(&mut self, me: &str) -> Option<Vec<Person>> {
        let mut people: Vec<_> = self.states.iter().filter(|(id, state)| id != me && matches!(state, State::In | State::Ringing | State::Called)).map(|(id, state)| {
            let on = |pictures| self.tracks.iter().filter(move |track| track.person == *id && track.pictures == pictures && track.on);
            let mut shows: Vec<_> = on(true).map(|track| track.name.clone()).collect();
            shows.sort_unstable();
            Person { id: id.clone(), ringing: *state != State::In, muted: on(false).next().is_none(), shows }
        }).collect();
        people.sort_by(|one, other| one.id.cmp(&other.id));
        (people != self.told).then(|| self.told.clone_from(&people)).map(|()| people)
    }

    /// What the server is to be asked for, if that is new. The more there are, the smaller each is seen.
    fn watch(&mut self, side: &mut Side, rng: &mut impl RngCore) -> Option<Do> {
        let tracks: Vec<_> = self.told.iter().flat_map(|person| &person.shows).take(WATCHED).cloned().collect();
        if tracks == self.watched {
            return None;
        }
        self.watched = tracks;
        let quality = match self.watched.len() {
            0 | 1 => Quality::High,
            2..=4 => Quality::Medium,
            _ => Quality::Low,
        };
        let tracks: Vec<_> = self.watched.iter().map(String::as_str).collect();
        Some(Do::Say(side.watch(&tracks, quality, rng)))
    }
}

pub struct Session {
    me: Myself,
    /// The other person, or the group.
    peer: String,
    group: Option<Group>,
    line: Option<Line>,
    asked: Option<Asked>,
    rings: bool,
    talk: Option<Talk>,
    ours: Ours,
    /// Who else can say how this device looks from outside.
    outside: Vec<SocketAddr>,
    shows: bool,
    until: Option<Instant>,
    cut: Option<Instant>,
    over: bool,
}

impl Session {
    pub fn new(me: Myself, peer: String) -> Self {
        Self { me, peer, group: None, line: None, asked: None, rings: false, talk: None, ours: Ours::default(), outside: Vec::new(), shows: false, until: None, cut: None, over: false }
    }

    /// The call of a group, which [`Session::call`] goes into. Everyone's sound comes from a server of Meta's.
    pub fn of_group(me: Myself, group: String) -> Self {
        Self { group: Some(Group::default()), ..Self::new(me, group) }
    }

    pub fn is_over(&self) -> bool {
        self.over
    }

    pub fn account(&self) -> &str {
        &self.me.account
    }

    /// The call that rings, once it does.
    pub fn ring(&self) -> Option<&Ring> {
        self.line.as_ref().and_then(|line| line.ring.as_ref())
    }

    /// Whether the two were connected, or are about to be. The server is not needed for sound from then on.
    pub fn is_taken(&self) -> bool {
        self.talk.is_some()
    }

    /// Servers that say how this device looks from outside. Only a ring names relays, so for a call of ours the other
    /// side would have to have one, which another Pigeon has not.
    pub fn outside(&mut self, servers: Vec<SocketAddr>) {
        if let Some(talk) = &mut self.talk {
            servers.iter().for_each(|server| talk.relay(*server));
        }
        self.outside = servers;
    }

    /// The person wants the call. It is taken with [`Session::answer`], as soon as it rings here too.
    pub fn wanted(&mut self, now: Instant) {
        // Into the call of a group one goes by oneself.
        if self.group.is_none() {
            self.until.get_or_insert(now + PATIENCE);
        }
    }

    fn end(&mut self, why: End, out: &mut Vec<Do>) {
        if !std::mem::replace(&mut self.over, true) {
            out.push(Do::Tell(News::Over(why)));
        }
    }

    /// Takes what the server said.
    pub fn hear<R: RngCore + CryptoRng>(&mut self, message: &Message, now: Instant, rng: &mut R, out: &mut Vec<Do>) {
        if self.line.is_none() {
            if self.group.is_some() {
                return;
            }
            let Some(ring) = Ring::read(message).filter(|ring| ring.caller == self.peer && ring.account == self.me.account) else { return };
            let (video, ours) = (ring.video, ring.direct && !ring.group);
            let side = Side::of(&ring, rng);
            let room = Some(ring.room.clone());
            self.line = Some(Line { ring: Some(ring), side, room, ways: Vec::new(), leaves: false });
            self.shows = video;
            out.push(Do::Tell(if ours { News::Rings { video } } else { News::NotForUs }));
        }
        let Some(line) = &mut self.line else { return };
        let event = Event::of(message);
        // On this line nothing else is said before the answer to the call.
        if line.room.is_none() {
            match event {
                Event::Joined if line.side.placed(message) => line.room = Some(message.room().into()),
                Event::Joined | Event::Refused { .. } => return self.end(End::Failed, out),
                _ => return,
            }
            if line.leaves {
                out.push(Do::Say(line.side.leave(Leave::HungUp, rng)));
                return self.end(End::Left, out);
            }
            self.until = None;
            if self.group.is_some() {
                self.until = Some(now + PATIENCE);
                if let Some(answer) = welcome(message) {
                    self.taken(answer, now, rng, out);
                }
                return;
            }
            if let Some(asked) = &self.asked {
                self.until = Some(now + RINGING);
                out.extend(asked.ways().iter().map(|way| Do::Say(line.side.candidate(way, &asked.medium(), 0, rng))));
            }
            return;
        }
        if line.room.as_deref() != Some(message.room()) {
            return;
        }
        // Its own answer goes with a new offer.
        let offer = match &event {
            Event::Offer(offer) => self.talk.as_mut().map(|talk| (talk, offer)),
            _ => None,
        };
        if let Some((talk, offer)) = offer {
            let answer = match &self.group {
                Some(_) => talk.regrouped(offer),
                None => talk.offered(offer, &self.peer, &self.me.known, self.me.named(), rng),
            };
            match answer {
                Ok(answer) => out.push(Do::Say(line.side.agreed(message, &answer))),
                Err(Fault::Unproven) => {
                    out.push(Do::Say(line.side.leave(Leave::Failed, rng)));
                    return self.end(End::Unproven, out);
                }
                // What goes on goes on without it.
                Err(_) => out.push(Do::Say(line.side.received(message))),
            }
        } else if message.is_request() {
            out.push(Do::Say(line.side.received(message)));
        }
        if let Some(shows) = shows(message, &self.peer).filter(|shows| *shows != self.shows) {
            self.shows = shows;
            out.push(Do::Tell(News::Shows(shows)));
        }
        if let Some(group) = &mut self.group {
            group.hear(message, &event);
            if let Some(people) = group.news(&self.me.account) {
                out.extend([Do::People(people), Do::Tell(News::People)]);
            }
            if self.talk.is_some() {
                out.extend(group.watch(&mut line.side, rng));
            }
        }
        match event {
            Event::Candidates(ways) => match &mut self.talk {
                Some(talk) => ways.iter().for_each(|way| talk.way(way)),
                None => line.ways.extend(ways),
            },
            // Another device of theirs may still be the one that takes it.
            Event::Answer(answer) if self.group.is_some() || hears(&answer) => self.taken(&answer, now, rng, out),
            Event::States(states) if self.group.is_none() && self.asked.is_some() && !self.rings => {
                if states.iter().any(|(person, state)| *person == self.peer && *state == State::Ringing) {
                    self.rings = true;
                    out.push(Do::Tell(News::Rings { video: self.ours.camera }));
                }
            }
            Event::Refused { kind: kind::JOIN, .. } => self.end(End::Failed, out),
            Event::Over(why) => {
                let why = match why {
                    Over::Elsewhere => End::Elsewhere,
                    Over::Lost => End::Lost,
                    _ if self.asked.is_some() => End::Unanswered,
                    Over::Ended | Over::Other(_) => End::Ended,
                };
                self.end(why, out);
            }
            _ => {}
        }
    }

    /// Takes the call, with sockets at `addresses`.
    pub fn answer<R: RngCore + CryptoRng>(&mut self, addresses: &[SocketAddr], now: Instant, rng: &mut R, out: &mut Vec<Do>) {
        let Some(line) = self.line.as_mut().filter(|_| self.talk.is_none() && !self.over) else { return };
        let Some(ring) = &line.ring else { return };
        let me = self.me.named();
        let relays: Vec<_> =
            ring.relays.iter().flat_map(|relay| relay.addresses.iter().map(|address| SocketAddr::new(*address, relay.udp))).collect();
        let answer = Talk::answer(&ring.offer, &ring.caller, &self.me.known, me, (addresses, &relays), now, rng);
        let (mut talk, description) = match answer {
            Ok(answer) => answer,
            Err(fault) => {
                out.push(Do::Say(line.side.leave(Leave::Failed, rng)));
                return self.end(End::of(fault), out);
            }
        };
        let Some(keys) = bundle::keys(me.identity, me.device, rng) else { return self.end(End::Failed, out) };
        out.push(Do::Say(line.side.join(self.ours.describe(&description, &keys), rng)));
        talk.camera(self.ours.camera);
        line.ways.drain(..).for_each(|way| talk.way(&way));
        self.talk = Some(talk);
        self.until = Some(now + PATIENCE);
        out.push(Do::Tell(News::Connecting));
    }

    /// Calls the other person, or goes into the call of the group, with sockets at `addresses`.
    pub fn call<R: RngCore + CryptoRng>(&mut self, addresses: &[SocketAddr], now: Instant, rng: &mut R, out: &mut Vec<Do>) {
        if self.line.is_some() || self.over {
            return;
        }
        if self.group.is_some() {
            let Ok((asked, description)) = Asked::gather(addresses, now, rng) else { return self.end(End::Failed, out) };
            let mut side = Side::calling(&self.me.account, &self.peer, rng);
            out.push(Do::Say(side.enter(self.ours.describe(&description, &[]), rng)));
            self.line = Some(Line { ring: None, side, room: None, ways: Vec::new(), leaves: false });
            (self.asked, self.until) = (Some(asked), Some(now + PATIENCE));
            return;
        }
        let me = self.me.named();
        let (Ok((asked, description)), Some(keys)) = (Asked::offer(me, addresses, now, rng), bundle::keys(me.identity, me.device, rng)) else {
            return self.end(End::Failed, out);
        };
        let mut side = Side::calling(&self.me.account, &self.peer, rng);
        out.push(Do::Say(side.call(self.ours.describe(&description, &keys), rng)));
        self.line = Some(Line { ring: None, side, room: None, ways: Vec::new(), leaves: false });
        self.asked = Some(asked);
        self.until = Some(now + PATIENCE);
    }

    /// The other person took a call of ours, or the server lets us into that of the group.
    fn taken<R: RngCore + CryptoRng>(&mut self, answer: &str, now: Instant, rng: &mut R, out: &mut Vec<Do>) {
        let (Some(line), Some(asked)) = (&mut self.line, self.asked.take()) else { return };
        let talk = match &self.group {
            Some(_) => asked.admitted(answer, now, rng),
            None => asked.answered(answer, &self.peer, &self.me.known, now, rng),
        };
        match talk {
            Ok(mut talk) => {
                self.outside.iter().for_each(|server| talk.relay(*server));
                line.ways.drain(..).for_each(|way| talk.way(&way));
                if !talk.has_pictures() {
                    self.ours.picture = None;
                }
                talk.camera(self.ours.now().1);
                self.talk = Some(talk);
                self.until = Some(now + PATIENCE);
                out.push(Do::Tell(News::Connecting));
                // Whose pictures there are may have been said before.
                out.extend(self.group.as_mut().and_then(|group| group.watch(&mut line.side, rng)));
            }
            Err(fault) => {
                out.push(Do::Say(line.side.leave(Leave::Failed, rng)));
                self.end(End::of(fault), out);
            }
        }
    }

    /// Rings people of the group, once this side is in its call.
    pub fn invite(&mut self, people: &[String], rng: &mut impl RngCore, out: &mut Vec<Do>) {
        let line = self.line.as_mut().filter(|line| line.room.is_some() && self.group.is_some() && !self.over && !people.is_empty());
        if let Some(line) = line {
            out.push(Do::Say(line.side.invite(people, rng)));
        }
    }

    /// Only for what the other side is told. Who is muted says nothing: see [`crate::sound::Said`].
    pub fn mute(&mut self, muted: bool) {
        self.ours.muted = muted;
    }

    /// The camera is on, or off again.
    pub fn camera(&mut self, on: bool) {
        self.ours.camera = on;
        if let Some(talk) = &mut self.talk {
            talk.camera(self.ours.now().1);
        }
    }

    /// Shows an encoded picture: see [`Talk::show`].
    pub fn show(&mut self, picture: &[u8], at: u64, now: Instant) {
        if let Some(talk) = self.talk.as_mut().filter(|_| self.ours.camera) {
            let _ = talk.show(picture, at, now);
        }
    }

    /// Asks for a picture that needs none before it. `track` as in [`Seen`].
    pub fn refresh(&mut self, track: &str) {
        if let Some(talk) = &mut self.talk {
            talk.refresh(track);
        }
    }

    /// This device is in another network, with sockets at `addresses`.
    pub fn moved(&mut self, addresses: &[SocketAddr], now: Instant, rng: &mut impl RngCore, out: &mut Vec<Do>) {
        if let Some(asked) = &mut self.asked {
            asked.moved(addresses);
            if let Some(line) = self.line.as_mut().filter(|line| line.room.is_some()) {
                out.extend(asked.ways().iter().map(|way| Do::Say(line.side.candidate(way, &asked.medium(), 0, rng))));
            }
        }
        if let Some(talk) = &mut self.talk {
            let _ = talk.moved(addresses, now, rng);
        }
    }

    /// Ends the call from here. One from someone that was not answered is declined.
    pub fn leave(&mut self, rng: &mut impl RngCore, out: &mut Vec<Do>) {
        if self.over {
            return;
        }
        if let Some(line) = &mut self.line {
            if line.room.is_none() {
                // It would ring there after all: the end is said as soon as it can be.
                line.leaves = true;
                self.asked = None;
                return;
            }
            let why = if self.talk.is_none() && line.ring.is_some() { Leave::Declined } else { Leave::HungUp };
            out.push(Do::Say(line.side.leave(why, rng)));
        }
        if let Some(talk) = &mut self.talk {
            talk.close();
        }
        self.end(End::Left, out);
    }

    pub fn take(&mut self, from: SocketAddr, to: SocketAddr, bytes: &[u8], now: Instant, out: &mut Vec<Do>) {
        if self.talk.as_mut().is_some_and(|talk| talk.take(from, to, bytes, now).is_err()) {
            self.end(End::Failed, out);
        }
    }

    /// Says an encoded piece of sound that is so loud.
    pub fn say(&mut self, sound: &[u8], at: u64, loud: i8, now: Instant) {
        // Only a server has to know that: it can't hear, or doesn't.
        let loud = self.group.is_some().then_some(loud);
        if let Some(talk) = &mut self.talk {
            let _ = talk.say(sound, at, loud, now);
        }
    }

    /// Everything that is to be done now, and when to ask again at the latest.
    pub fn turn(&mut self, now: Instant, rng: &mut impl RngCore, out: &mut Vec<Do>) -> Option<Instant> {
        let mut until = self.until;
        if let (Some(talk), Some(line)) = (&mut self.talk, &mut self.line) {
            if self.ours.told != self.ours.now() {
                self.ours.told = self.ours.now();
                out.push(Do::Say(line.side.changed(self.ours.tracks(), rng)));
            }
            loop {
                match talk.next(now) {
                    Ok(Step::Wait(next)) => {
                        until = Some(until.map_or(next, |until| until.min(next)));
                        break;
                    }
                    Ok(Step::Send { from, to, bytes }) => out.push(Do::Send { from, to, bytes }),
                    Ok(Step::Way(way)) => {
                        out.push(Do::Say(line.side.candidate(&way, &talk.medium(), 0, rng)));
                    }
                    Ok(Step::Connected) => {
                        // Once: after a cut nothing is waited for this way.
                        if self.until.is_some() {
                            out.push(Do::Say(line.side.connected(rng)));
                        }
                        (self.until, self.cut) = (None, None);
                        out.push(Do::Tell(News::Talking));
                    }
                    Ok(Step::Cut) => {
                        self.cut = Some(now + LOST);
                        out.push(Do::Tell(News::Cut));
                    }
                    Ok(Step::Heard(heard)) => out.push(Do::Play(heard)),
                    Ok(Step::Seen(seen)) => out.push(Do::Show(seen)),
                    Ok(Step::Fresh) => out.push(Do::Refresh),
                    Ok(Step::Rate(rate)) => out.push(Do::Rate(rate)),
                    // The server says it too, with the reason, but not always first.
                    Ok(Step::Closed) => {
                        self.end(End::Ended, out);
                        break;
                    }
                    Err(_) => {
                        self.end(End::Failed, out);
                        break;
                    }
                }
            }
        }
        if [self.until, self.cut].into_iter().flatten().any(|late| late <= now) && !self.over {
            let placed = self.line.as_mut().filter(|line| line.room.is_some());
            let unanswered = placed.is_some() && self.asked.is_some();
            if let Some(line) = placed {
                out.push(Do::Say(line.side.leave(if unanswered { Leave::HungUp } else { Leave::Failed }, rng)));
            }
            self.end(if self.cut.is_some() { End::Lost } else if unanswered { End::Unanswered } else { End::Failed }, out);
        }
        [until, self.cut].into_iter().flatten().min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        message::tests::{from_server, ring},
        talk::tests::{ACCOUNT, CALLER, Caller, at},
        thrift::{Struct, Value},
    };
    use messenger_signal::KeyPair;
    use rand::rngs::OsRng;
    use str0m::{Input, Output, net::{Protocol, Receive}};

    fn session(known: Vec<(u32, [u8; 32])>) -> Session {
        let me = Myself { account: ACCOUNT.into(), device: 66, identity: KeyPair::generate(&mut OsRng), known };
        Session::new(me, CALLER.into())
    }

    fn rings(ring: Struct) -> Message {
        from_server(kind::RING, Struct::new().with(8, Value::Struct(ring)))
    }

    fn offered(offer: &str) -> Message {
        rings(ring().with(10, Value::Struct(Struct::new().with(1, Value::text(offer)))))
    }

    fn dismissed(why: i32) -> Message {
        from_server(kind::DISMISS, Struct::new().with(10, Value::Struct(Struct::new().with(1, Value::I32(why)))))
    }

    fn news(out: &[Do]) -> Vec<News> {
        out.iter().filter_map(|one| if let Do::Tell(news) = one { Some(*news) } else { None }).collect()
    }

    fn said(out: &[Do]) -> Vec<(i64, bool)> {
        out.iter().filter_map(|one| if let Do::Say(message) = one { Some((message.kind()?, message.is_request())) } else { None }).collect()
    }

    /// Rings, is answered, and is talked in.
    fn talking() -> (Session, Caller, Instant) {
        let theirs = KeyPair::generate(&mut OsRng);
        let mut now = Instant::now();
        let (mut caller, offer) = Caller::new(&theirs, now);
        let mut session = session(vec![(154, *theirs.public().raw())]);
        let mut out = Vec::new();
        session.hear(&offered(&offer), Instant::now(), &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::RING, false)], vec![News::Rings { video: false }]));
        let way = Value::Struct(Struct::new().with(1, Value::text("candidate:1 1 udp 2113937151 10.0.0.1 1000 typ host")));
        let ways = Struct::new().with(6, Value::Struct(Struct::new().with(1, Value::List(vec![way]))));
        session.hear(&from_server(kind::CANDIDATE, ways), Instant::now(), &mut OsRng, &mut out);

        out.clear();
        session.wanted(now);
        session.answer(&[at("10.0.0.2:2000")], now, &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::JOIN, true)], vec![News::Connecting]));
        let Do::Say(join) = &out[0] else { panic!("a join") };
        caller.answered(join.body.inner(1).unwrap().inner(14).unwrap().text(1).unwrap());

        let mut all = Vec::new();
        for _ in 0..200 {
            let mut out = Vec::new();
            session.turn(now, &mut OsRng, &mut out);
            pass(&out, &mut caller, now);
            all.extend(out);
            while let Output::Transmit(send) = caller.rtc.poll_output().unwrap() {
                session.take(send.source, send.destination, &send.contents, now, &mut all);
            }
            now += Duration::from_millis(5);
            caller.rtc.handle_input(Input::Timeout(now)).unwrap();
        }
        assert_eq!(news(&all), [News::Talking]);
        assert_eq!(said(&all), [(kind::CANDIDATE, true), (kind::HAPPENED, true)]);
        (session, caller, now)
    }

    fn pass(out: &[Do], caller: &mut Caller, now: Instant) {
        for one in out {
            if let Do::Send { from, to, bytes } = one && *to == caller.here {
                let receive = Receive { proto: Protocol::Udp, source: *from, destination: *to, contents: bytes.as_slice().try_into().unwrap() };
                caller.rtc.handle_input(Input::Receive(now, receive)).unwrap();
            }
        }
    }

    /// A router that lets in only what comes from where something was sent to.
    struct Router {
        inside: SocketAddr,
        outside: SocketAddr,
        sent: std::collections::HashSet<SocketAddr>,
    }

    /// Two of these apps, each behind a router of its own, one of which calls the other.
    #[test]
    fn two_pigeons_reach_each_other_through_their_routers() {
        let theirs = Myself { account: CALLER.into(), device: 154, identity: KeyPair::generate(&mut OsRng), known: Vec::new() };
        let mut sides = [Session::new(theirs, ACCOUNT.into()), session(Vec::new())];
        let router = |inside, outside| Router { inside: at(inside), outside: at(outside), sent: Default::default() };
        let mut routers = [router("10.0.0.2:2000", "7.7.7.7:5000"), router("192.168.1.2:3000", "8.8.8.8:6000")];
        let servers = [at("9.9.9.9:3478"), at("192.0.2.1:40003")];
        let mut now = Instant::now();
        let mut outs = [Vec::new(), Vec::new()];

        sides[0].outside(vec![servers[0]]);
        sides[0].call(&[routers[0].inside], now, &mut OsRng, &mut outs[0]);
        let Do::Say(call) = outs[0].remove(0) else { panic!("a call") };
        let offer = call.body.inner(1).unwrap().inner(1).unwrap().text(1).unwrap().to_owned();
        sides[0].hear(&placed(), now, &mut OsRng, &mut outs[0]);
        sides[1].hear(&offered(&offer), now, &mut OsRng, &mut outs[1]);
        sides[1].answer(&[routers[1].inside], now, &mut OsRng, &mut outs[1]);

        let mut heard = [Vec::new(), Vec::new()];
        for _ in 0..600 {
            for me in [0, 1] {
                let mut out = std::mem::take(&mut outs[me]);
                sides[me].turn(now, &mut OsRng, &mut out);
                for one in out {
                    match one {
                        Do::Say(message) if message.kind() == Some(kind::JOIN) => {
                            let answer = message.body.inner(1).unwrap().inner(14).unwrap().text(1).unwrap();
                            sides[1 - me].hear(&taken_with(answer), now, &mut OsRng, &mut outs[1 - me]);
                        }
                        Do::Say(message) if message.kind() == Some(kind::CANDIDATE) && message.is_request() => {
                            sides[1 - me].hear(&from_server(kind::CANDIDATE, message.body), now, &mut OsRng, &mut outs[1 - me]);
                        }
                        Do::Send { to, bytes, .. } => {
                            routers[me].sent.insert(to);
                            let (inside, outside) = (routers[me].inside, routers[me].outside);
                            if servers.contains(&to) {
                                let mut reply = vec![1, 1, 0, 12];
                                reply.extend(&bytes[4..]);
                                let SocketAddr::V4(seen) = outside else { panic!("an address of four") };
                                let hidden = [0x21, 0x12, 0xa4, 0x42];
                                reply.extend([0, 0x20, 0, 8, 0, 1]);
                                reply.extend(seen.port().to_be_bytes().iter().chain(&seen.ip().octets()).zip(hidden[..2].iter().chain(&hidden)).map(|(one, mask)| one ^ mask));
                                sides[me].take(to, inside, &reply, now, &mut outs[me]);
                            } else if to == routers[1 - me].outside && routers[1 - me].sent.contains(&outside) {
                                let there = routers[1 - me].inside;
                                sides[1 - me].take(outside, there, &bytes, now, &mut outs[1 - me]);
                            }
                        }
                        Do::Tell(news) => heard[me].push(news),
                        _ => {}
                    }
                }
            }
            now += Duration::from_millis(5);
        }
        assert_eq!(heard[0], [News::Connecting, News::Talking]);
        assert_eq!(heard[1], [News::Rings { video: false }, News::Connecting, News::Talking]);
    }

    #[test]
    fn a_call_goes_from_the_ring_to_the_end() {
        let (mut session, _, now) = talking();
        let mut out = Vec::new();
        session.turn(now + Duration::from_secs(3), &mut OsRng, &mut out);
        assert_eq!(news(&out), [], "it was answered in time");
        out.clear();
        session.hear(&dismissed(0), Instant::now(), &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::DISMISS, false)], vec![News::Over(End::Ended)]));
        out.clear();
        session.leave(&mut OsRng, &mut out);
        assert_eq!(out, [], "over is over");
    }

    fn of_state(state: i32) -> Message {
        let person = Struct::new().with(1, Value::I32(state));
        let people = Struct::new().with(2, Value::Map(vec![(Value::text(CALLER), Value::Struct(person))]));
        from_server(kind::STATE, Struct::new().with(11, Value::Struct(people)))
    }

    fn taken_with(answer: &str) -> Message {
        let answer = Struct::new().with(6, Value::Struct(Struct::new().with(1, Value::text(answer))));
        from_server(kind::MEDIA, Struct::new().with(3, Value::Struct(answer)))
    }

    fn placed() -> Message {
        let mut placed = from_server(kind::JOIN, Struct::new());
        placed.header = placed.header.with(6, Value::I32(200));
        placed
    }

    /// Calls, up to where the server has the call. With the offer.
    fn calling(known: Vec<(u32, [u8; 32])>, now: Instant) -> (Session, String) {
        let mut session = session(known);
        let mut out = Vec::new();
        session.call(&[at("10.0.0.2:2000")], now, &mut OsRng, &mut out);
        let [Do::Say(call)] = &out[..] else { panic!("{out:?}") };
        let offer = call.body.inner(1).unwrap().inner(1).unwrap().text(1).unwrap().to_owned();
        out.clear();
        session.hear(&placed(), now, &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::CANDIDATE, true)], vec![]), "only then a way");
        (session, offer)
    }

    #[test]
    fn someone_is_called_and_takes_it() {
        let theirs = KeyPair::generate(&mut OsRng);
        let mut now = Instant::now();
        let (mut session, offer) = calling(vec![(154, *theirs.public().raw())], now);
        let mut out = Vec::new();
        for state in [6, 7, 7] {
            session.hear(&of_state(state), now, &mut OsRng, &mut out);
        }
        assert_eq!(news(&out), [News::Rings { video: false }], "once");

        let (mut callee, answer) = Caller::called(&theirs, &offer, now);
        out.clear();
        session.hear(&taken_with(&answer.replace("a=sendrecv", "a=inactive")), now, &mut OsRng, &mut out);
        assert!(news(&out).is_empty() && !session.is_taken(), "it only rings");
        session.hear(&taken_with(&answer), now, &mut OsRng, &mut out);
        session.hear(&taken_with(&answer), now, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Connecting], "said again after a change");
        let way = Value::Struct(Struct::new().with(1, Value::text("candidate:1 1 udp 2113937151 10.0.0.1 1000 typ host")));
        let ways = Struct::new().with(6, Value::Struct(Struct::new().with(1, Value::List(vec![way]))));
        session.hear(&from_server(kind::CANDIDATE, ways), now, &mut OsRng, &mut out);
        callee.rtc.add_remote_candidate(str0m::Candidate::host(at("10.0.0.2:2000"), "udp").unwrap());
        let mut all = Vec::new();
        for _ in 0..200 {
            let mut out = Vec::new();
            session.turn(now, &mut OsRng, &mut out);
            pass(&out, &mut callee, now);
            all.extend(out);
            while let Output::Transmit(send) = callee.rtc.poll_output().unwrap() {
                session.take(send.source, send.destination, &send.contents, now, &mut all);
            }
            now += Duration::from_millis(5);
            callee.rtc.handle_input(Input::Timeout(now)).unwrap();
        }
        assert_eq!(news(&all), [News::Talking]);
        assert_eq!(said(&all).iter().filter(|(kind, _)| *kind == kind::HAPPENED).count(), 1);
        out.clear();
        session.hear(&dismissed(0), now, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Over(End::Ended)]);
    }

    #[test]
    fn a_call_that_is_not_taken_ends() {
        let now = Instant::now();
        let mut out = Vec::new();
        let (mut declined, offer) = calling(Vec::new(), now);
        declined.hear(&dismissed(0), now, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Over(End::Unanswered)]);

        let (mut silent, _) = calling(Vec::new(), now);
        out.clear();
        assert_eq!(silent.turn(now, &mut OsRng, &mut out), Some(now + RINGING));
        silent.turn(now + RINGING, &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::HANG_UP, true)], vec![News::Over(End::Unanswered)]));

        let (mut stranger, _) = calling(vec![(154, [1; 32])], now);
        out.clear();
        let (_, answer) = Caller::called(&KeyPair::generate(&mut OsRng), &offer, now);
        stranger.hear(&taken_with(&answer), now, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Over(End::Unproven)]);

        let mut refused = session(Vec::new());
        refused.call(&[at("10.0.0.2:2000")], now, &mut OsRng, &mut out);
        out.clear();
        let mut no = placed();
        no.header = from_server(kind::JOIN, Struct::new()).header.with(6, Value::I32(400));
        refused.hear(&no, now, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Over(End::Failed)]);
    }

    #[test]
    fn a_call_taken_back_at_once_does_not_ring_on() {
        let now = Instant::now();
        let mut out = Vec::new();
        let mut session = session(Vec::new());
        session.call(&[at("10.0.0.2:2000")], now, &mut OsRng, &mut out);
        out.clear();
        session.leave(&mut OsRng, &mut out);
        assert!(out.is_empty() && !session.is_over());
        session.hear(&placed(), now, &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::HANG_UP, true)], vec![News::Over(End::Left)]));
        let Do::Say(end) = &out[0] else { panic!("an end") };
        assert_eq!((end.room(), end.body.inner(5).unwrap().number(1)), ("ROOM:5", Some(1)));
    }

    #[test]
    fn a_camera_goes_on_in_the_middle_of_a_call() {
        let (mut session, _, now) = talking();
        let mut out = Vec::new();
        session.turn(now, &mut OsRng, &mut out);
        assert!(said(&out).iter().all(|(kind, _)| *kind != kind::CHANGE), "nothing changed");
        out.clear();
        session.camera(true);
        session.turn(now, &mut OsRng, &mut out);
        session.turn(now, &mut OsRng, &mut out);
        assert_eq!(said(&out).iter().filter(|said| **said == (kind::CHANGE, true)).count(), 1, "said once");

        let track = Struct::new().with(1, Value::Bool(true)).with(4, Value::text(CALLER)).with(5, Value::I32(1));
        let tracks = Struct::new().with(1, Value::Map(vec![(Value::text("t"), Value::Struct(track))]));
        let theirs = from_server(kind::MEDIA, Struct::new().with(3, Value::Struct(Struct::new().with(7, Value::Struct(tracks)))));
        out.clear();
        session.hear(&theirs, now, &mut OsRng, &mut out);
        session.hear(&theirs, now, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Shows(true)]);
    }

    #[test]
    fn who_hangs_up_says_so_twice() {
        let (mut session, _, now) = talking();
        let mut out = Vec::new();
        session.leave(&mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::HANG_UP, true)], vec![News::Over(End::Left)]));
        out.clear();
        session.turn(now, &mut OsRng, &mut out);
        assert!(out.iter().any(|one| matches!(one, Do::Send { .. })), "over the connection as well");
    }

    #[test]
    fn a_call_that_is_cut_for_long_is_lost() {
        let (mut session, _, now) = talking();
        let mut all = Vec::new();
        for second in 1..40 {
            let mut out = Vec::new();
            let next = session.turn(now + Duration::from_secs(second), &mut OsRng, &mut out);
            assert!(session.is_over() || next.is_some());
            all.extend(news(&out));
        }
        assert_eq!(all, [News::Cut, News::Over(End::Lost)]);
    }

    #[test]
    fn only_the_callers_own_ring_rings() {
        let mut out = Vec::new();
        let mut quiet = session(Vec::new());
        quiet.hear(&rings(ring().with(1, Value::text("21"))), Instant::now(), &mut OsRng, &mut out);
        quiet.hear(&dismissed(0), Instant::now(), &mut OsRng, &mut out);
        assert_eq!(out, [], "someone else's call");
        quiet.hear(&rings(ring().with(15, Value::I32(1))), Instant::now(), &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::NotForUs]);

        let mut wrong = session(Vec::new());
        out.clear();
        wrong.hear(&offered("v=0"), Instant::now(), &mut OsRng, &mut out);
        wrong.answer(&[at("10.0.0.2:2000")], Instant::now(), &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Rings { video: false }, News::Over(End::Unproven)]);
        assert_eq!(said(&out)[1..], [(kind::HANG_UP, true)]);
    }

    #[test]
    fn a_call_that_nobody_answers_or_that_never_connects_ends() {
        let mut out = Vec::new();
        let mut declined = session(Vec::new());
        declined.hear(&rings(ring()), Instant::now(), &mut OsRng, &mut out);
        out.clear();
        declined.leave(&mut OsRng, &mut out);
        let [Do::Say(no), Do::Tell(News::Over(End::Left))] = &out[..] else { panic!("{out:?}") };
        assert_eq!(no.body.inner(5).unwrap().number(1), Some(0), "declined, not hung up");

        let mut elsewhere = session(Vec::new());
        out.clear();
        elsewhere.hear(&rings(ring()), Instant::now(), &mut OsRng, &mut out);
        elsewhere.hear(&dismissed(1), Instant::now(), &mut OsRng, &mut out);
        assert_eq!(news(&out).last(), Some(&News::Over(End::Elsewhere)));

        let mut silent = session(Vec::new());
        let now = Instant::now();
        out.clear();
        silent.wanted(now);
        assert_eq!(silent.turn(now, &mut OsRng, &mut out), Some(now + PATIENCE));
        silent.turn(now + PATIENCE, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Over(End::Failed)], "answered, but the ring never came");
    }

    fn described(field: i16, text: &str) -> Struct {
        Struct::new().with(field, Value::Struct(Struct::new().with(1, Value::text(text))))
    }

    /// The server's news of who is in the call, with where each stands.
    fn people(all: &[(&str, i32)]) -> Message {
        let one = |(id, state): &(&str, i32)| (Value::text(*id), Value::Struct(Struct::new().with(1, Value::I32(*state))));
        let people = Struct::new().with(2, Value::Map(all.iter().map(one).collect()));
        from_server(kind::STATE, Struct::new().with(11, Value::Struct(people)))
    }

    /// The server's new offer, with whose sound is on which track, or whose pictures.
    fn regrouped(offer: &str, tracks: &[(&str, &str, bool)]) -> Message {
        let one = |(name, id, on): &(&str, &str, bool)| {
            (Value::text(*name), Value::Struct(Struct::new().with(1, Value::Bool(*on)).with(4, Value::text(*id)).with(5, Value::I32(i32::from(name.starts_with("video"))))))
        };
        let status = Struct::new().with(1, Value::Map(tracks.iter().map(one).collect()));
        from_server(kind::MEDIA, Struct::new().with(3, Value::Struct(described(4, offer).with(2, Value::I64(3)).with(7, Value::Struct(status)))))
    }

    #[test]
    fn a_group_is_talked_with_through_a_server() {
        use str0m::{Candidate, Event, RtcConfig, change::{SdpAnswer, SdpOffer}, media::{Direction, Frequency, MediaKind, MediaTime}};
        let here = at("10.0.0.1:1000");
        let mut now = Instant::now();
        let me = Myself { account: ACCOUNT.into(), device: 66, identity: KeyPair::generate(&mut OsRng), known: Vec::new() };
        let mut session = Session::of_group(me, "900".into());
        let mut out = Vec::new();
        session.call(&[at("10.0.0.2:2000")], now, &mut OsRng, &mut out);
        let [Do::Say(join)] = &out[..] else { panic!("a join") };
        let offer = join.body.inner(1).unwrap().inner(1).unwrap().text(1).unwrap().to_owned();
        assert!(!offer.contains("x-dtls-auth"));

        let mut server = RtcConfig::new()
            .set_crypto_provider(std::sync::Arc::new(crate::crypto::provider()))
            .clear_codecs().enable_opus(true, false).enable_h264(true).set_ice_lite(true).build(now);
        server.add_local_candidate(Candidate::host(here, "udp").unwrap());
        let answer = server.sdp_api().accept_offer(SdpOffer::from_sdp_string(&offer).unwrap()).unwrap().to_sdp_string();
        out.clear();
        let mut let_in = placed();
        let_in.body = Struct::new().with(2, Value::Struct(described(1, &answer)));
        session.hear(&let_in, now, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Connecting]);

        let (mut lines, mut heard, mut all) = (Vec::new(), Vec::new(), Vec::new());
        let mut pass = |session: &mut Session, server: &mut str0m::Rtc, now: &mut Instant| {
            let mut all = Vec::new();
            for _ in 0..100 {
                let mut out = Vec::new();
                session.turn(*now, &mut OsRng, &mut out);
                for one in &out {
                    if let Do::Send { from, to, bytes } = one {
                        let receive = Receive { proto: Protocol::Udp, source: *from, destination: *to, contents: bytes.as_slice().try_into().unwrap() };
                        server.handle_input(Input::Receive(*now, receive)).unwrap();
                    }
                }
                all.extend(out);
                loop {
                    match server.poll_output().unwrap() {
                        Output::Timeout(_) => break,
                        Output::Transmit(send) => session.take(send.source, send.destination, &send.contents, *now, &mut all),
                        Output::Event(Event::MediaData(data)) => heard.push((data.data[0], data.ext_vals.audio_level)),
                        Output::Event(_) => {}
                    }
                }
                *now += Duration::from_millis(5);
                server.handle_input(Input::Timeout(*now)).unwrap();
            }
            all
        };
        assert_eq!(news(&pass(&mut session, &mut server, &mut now)), [News::Talking]);

        // Two people come, one of them silent, and each gets a line.
        for (id, track) in [("31", "a"), ("32", "b")] {
            let mut change = server.sdp_api();
            lines.push(change.add_media(MediaKind::Audio, Direction::SendOnly, Some(format!("{id}:x")), Some(track.into()), None));
            let (offer, pending) = change.apply().unwrap();
            out.clear();
            // As the server may name the form of the media.
            let offer = offer.to_sdp_string().replace(" UDP/TLS/RTP/SAVPF ", " RTP/SAVPF ");
            session.hear(&regrouped(&offer, &[("a", "31", true), ("b", "32", false)]), now, &mut OsRng, &mut out);
            let [Do::Say(answer)] = &out[..] else { panic!("an answer: {out:?}") };
            let answer = answer.body.inner(4).unwrap();
            assert_eq!(answer.number(1), Some(3));
            let answer = answer.inner(2).unwrap().text(1).unwrap();
            assert!(answer.contains(" RTP/SAVPF ") && !answer.contains("UDP/TLS"));
            let answer = SdpAnswer::from_sdp_string(&answer.replace(" RTP/SAVPF ", " UDP/TLS/RTP/SAVPF ")).unwrap();
            server.sdp_api().accept_answer(pending, answer).unwrap();
        }
        out.clear();
        session.hear(&people(&[(ACCOUNT, 9), ("32", 9), ("31", 9), ("33", 1), ("34", 7), ("35", 6)]), now, &mut OsRng, &mut out);
        let person = |id: &str, ringing, muted| Person { id: id.into(), ringing, muted, shows: Vec::new() };
        let now_in = vec![person("31", false, false), person("32", false, true), person("34", true, true), person("35", true, true)];
        assert!(out.contains(&Do::People(now_in)) && news(&out) == [News::People], "{out:?}");

        out.clear();
        session.invite(&["33".into()], &mut OsRng, &mut out);
        let [Do::Say(invite)] = &out[..] else { panic!("an invitation: {out:?}") };
        assert_eq!((invite.kind(), invite.body.inner(13).unwrap().each(1)), (Some(kind::INVITE), &[Value::text("33")][..]));
        let [Value::Struct(beside)] = invite.body.inner(13).unwrap().each(2) else { panic!("the group") };
        let beside = beside.inner(3).unwrap().inner(1).unwrap();
        assert_eq!((beside.text(1), beside.text(2)), (Some("new_room_context"), Some(r#"{"calling_tags":2,"group_thread_id":"900"}"#)));

        for (line, piece) in lines.iter().zip([7u8, 8]) {
            let writer = server.writer(*line).unwrap();
            let codec = writer.payload_params().next().unwrap().pt();
            writer.write(codec, now, MediaTime::new(0, Frequency::FORTY_EIGHT_KHZ), vec![piece; 30]).unwrap();
        }
        session.say(&[9; 30], 0, -20, now);
        all.extend(pass(&mut session, &mut server, &mut now));
        let mut played: Vec<_> = all.iter().filter_map(|one| if let Do::Play(heard) = one { Some((&*heard.voice, heard.sound[0])) } else { None }).collect();
        played.sort_unstable();
        assert_eq!(played, [("a", 7), ("b", 8)]);

        // One of them turns the camera on. The server is asked for that track, and once it sends it, it is shown.
        let mut change = server.sdp_api();
        let camera = change.add_media(MediaKind::Video, Direction::SendOnly, Some("31:x".into()), Some("video-a".into()), None);
        let (offer, pending) = change.apply().unwrap();
        out.clear();
        let on = [("a", "31", true), ("b", "32", true), ("video-a", "31", true), ("video-b", "32", false), ("video-me", ACCOUNT, true)];
        session.hear(&regrouped(&offer.to_sdp_string(), &on), now, &mut OsRng, &mut out);
        let said: Vec<_> = out.iter().filter_map(|one| if let Do::Say(message) = one { Some(message) } else { None }).collect();
        let [answer, watch] = said[..] else { panic!("an answer and a wish: {out:?}") };
        let answer = SdpAnswer::from_sdp_string(answer.body.inner(4).unwrap().inner(2).unwrap().text(1).unwrap()).unwrap();
        server.sdp_api().accept_answer(pending, answer).unwrap();
        assert_eq!(watch.kind(), Some(kind::WATCH));
        let [Value::Struct(wanted)] = watch.body.inner(14).unwrap().each(1) else { panic!("one track") };
        assert_eq!((wanted.inner(2).unwrap().number(1), wanted.number(3), wanted.text(4)), (Some(2), Some(1), Some("video-a")));
        let shown = out.iter().find_map(|one| if let Do::People(people) = one { Some(people[0].shows.clone()) } else { None });
        assert_eq!(shown, Some(vec!["video-a".to_owned()]));
        out.clear();
        session.hear(&regrouped("", &on), now, &mut OsRng, &mut out);
        assert!(!out.iter().any(|one| matches!(one, Do::Say(message) if message.kind() == Some(kind::WATCH))), "once");
        let writer = server.writer(camera).unwrap();
        let codec = writer.payload_params().next().unwrap().pt();
        let mut picture = vec![0, 0, 0, 1, 0x65];
        picture.extend([5; 40]);
        writer.write(codec, now, MediaTime::new(0, Frequency::NINETY_KHZ), picture).unwrap();
        let all = pass(&mut session, &mut server, &mut now);
        let seen: Vec<_> = all.iter().filter_map(|one| if let Do::Show(seen) = one { Some((&*seen.track, seen.fresh)) } else { None }).collect();
        assert_eq!(seen, [("video-a", true)]);

        // One leaves.
        let mut change = server.sdp_api();
        change.set_direction(lines[0], Direction::Inactive);
        let offer = change.apply().unwrap().0.to_sdp_string();
        out.clear();
        session.hear(&regrouped(&offer, &[("b", "32", true)]), now, &mut OsRng, &mut out);
        session.hear(&people(&[(ACCOUNT, 9), ("31", 1), ("32", 9)]), now, &mut OsRng, &mut out);
        assert_eq!(out.iter().rev().find_map(|one| if let Do::People(people) = one { Some(people.clone()) } else { None }), Some(vec![person("32", false, false)]));
        out.clear();
        session.hear(&people(&[(ACCOUNT, 9), ("32", 1)]), now, &mut OsRng, &mut out);
        assert!(out.contains(&Do::People(Vec::new())) && !session.is_over(), "it waits for others");
        session.leave(&mut OsRng, &mut out);
        assert_eq!(news(&out), [News::People, News::Over(End::Left)]);
        assert_eq!(heard, [(9, Some(-20))], "the server is told how loud it is");
    }
}

#[cfg(test)]
mod both {
    use crate::talk::{Asked, Me, Talk};
    use messenger_signal::KeyPair;
    use rand::rngs::OsRng;
    use std::time::Instant;

    #[test]
    fn two_of_ours_agree() {
        let (a, b) = (KeyPair::generate(&mut OsRng), KeyPair::generate(&mut OsRng));
        let now = Instant::now();
        let (a, b) = (Me { account: "10", device: 1, identity: &a }, Me { account: "20", device: 2, identity: &b });
        let at = |text: &str| [text.parse().unwrap()];
        let (asked, offer) = Asked::offer(a, &at("10.0.0.2:2000"), now, &mut OsRng).unwrap();
        let (_, answer) = Talk::answer(&offer.text, "10", &[], b, (&at("10.0.0.3:2000"), &[]), now, &mut OsRng).unwrap();
        asked.answered(&answer.text, "20", &[], now, &mut OsRng).unwrap();
    }
}
