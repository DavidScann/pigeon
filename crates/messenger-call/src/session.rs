//! One call from someone, from the ring to the end: what is to be said and sent at every turn. No I/O.

use std::{
    net::SocketAddr,
    time::{Duration, Instant},
};

use rand::{CryptoRng, RngCore};

use crate::{
    bundle,
    message::{Answer, Event, Leave, Message, Over, Ring, Side, kind},
    talk::{Fault, Heard, Me, Step, Talk},
};

/// How long the ring may take to come after the call was answered, and the connection after that.
const PATIENCE: Duration = Duration::from_secs(25);
/// How long nothing may get through before the call is given up.
const LOST: Duration = Duration::from_secs(20);

/// What is new, for whoever shows the call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    Rings { video: bool },
    /// It cannot be taken this way: it goes over a server of Meta's, or is a group's.
    NotForUs,
    Connecting,
    Talking,
    /// Nothing gets through for now.
    Cut,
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
    /// The offer is not proven to come from the caller.
    Unproven,
    Failed,
}

#[derive(Debug, PartialEq)]
pub enum Do {
    Say(Message),
    Send { from: SocketAddr, to: SocketAddr, bytes: Vec<u8> },
    Play(Heard),
    Tell(News),
}

/// Who takes the call.
pub struct Myself {
    pub account: String,
    pub device: u32,
    pub identity: messenger_signal::KeyPair,
    /// The devices of the caller that encrypted chats know, with their keys.
    pub known: Vec<(u32, [u8; 32])>,
}

struct Rung {
    ring: Ring,
    side: Side,
    /// Ways to the caller that came before the answer.
    ways: Vec<String>,
}

pub struct Session {
    me: Myself,
    peer: String,
    rung: Option<Rung>,
    talk: Option<Talk>,
    muted: bool,
    until: Option<Instant>,
    cut: Option<Instant>,
    over: bool,
}

impl Session {
    pub fn new(me: Myself, peer: String) -> Self {
        Self { me, peer, rung: None, talk: None, muted: false, until: None, cut: None, over: false }
    }

    pub fn is_over(&self) -> bool {
        self.over
    }

    /// The call that rings, once it does.
    pub fn ring(&self) -> Option<&Ring> {
        self.rung.as_ref().map(|rung| &rung.ring)
    }

    /// The person wants the call. It is taken with [`Session::answer`], as soon as it rings here too.
    pub fn wanted(&mut self, now: Instant) {
        self.until.get_or_insert(now + PATIENCE);
    }

    fn end(&mut self, why: End, out: &mut Vec<Do>) {
        if !std::mem::replace(&mut self.over, true) {
            out.push(Do::Tell(News::Over(why)));
        }
    }

    /// Takes what the server said.
    pub fn hear(&mut self, message: &Message, rng: &mut impl RngCore, out: &mut Vec<Do>) {
        if self.rung.is_none() {
            let Some(ring) = Ring::read(message).filter(|ring| ring.caller == self.peer && ring.account == self.me.account) else { return };
            let (video, ours) = (ring.video, ring.direct && !ring.group);
            let side = Side::of(&ring, rng);
            self.rung = Some(Rung { ring, side, ways: Vec::new() });
            out.push(Do::Tell(if ours { News::Rings { video } } else { News::NotForUs }));
        }
        let Some(rung) = self.rung.as_mut().filter(|rung| rung.ring.room == message.room()) else { return };
        if message.is_request() {
            out.push(Do::Say(rung.side.received(message)));
        }
        match Event::of(message) {
            Event::Candidates(ways) => match &mut self.talk {
                Some(talk) => ways.iter().for_each(|way| talk.way(way)),
                None => rung.ways.extend(ways),
            },
            Event::Refused { kind: kind::JOIN, .. } => self.end(End::Failed, out),
            Event::Over(why) => {
                let why = match why {
                    Over::Elsewhere => End::Elsewhere,
                    Over::Lost => End::Lost,
                    Over::Ended | Over::Other(_) => End::Ended,
                };
                self.end(why, out);
            }
            _ => {}
        }
    }

    /// Takes the call, with sockets at `addresses`.
    pub fn answer<R: RngCore + CryptoRng>(&mut self, addresses: &[SocketAddr], now: Instant, rng: &mut R, out: &mut Vec<Do>) {
        let Some(rung) = self.rung.as_mut().filter(|_| self.talk.is_none() && !self.over) else { return };
        let me = Me { account: &self.me.account, device: self.me.device, identity: &self.me.identity };
        let relays: Vec<_> =
            rung.ring.relays.iter().flat_map(|relay| relay.addresses.iter().map(|address| SocketAddr::new(*address, relay.udp))).collect();
        let answer = Talk::answer(&rung.ring.offer, &rung.ring.caller, &self.me.known, me, (addresses, &relays), now, rng);
        let (mut talk, description) = match answer {
            Ok(answer) => answer,
            Err(fault) => {
                out.push(Do::Say(rung.side.leave(Leave::Failed, rng)));
                return self.end(if fault == Fault::Unproven { End::Unproven } else { End::Failed }, out);
            }
        };
        let Some(keys) = bundle::keys(me.identity, me.device, rng) else { return self.end(End::Failed, out) };
        let answer = Answer { description: &description.text, track: &description.track, muted: self.muted, keys: &keys };
        out.push(Do::Say(rung.side.join(answer, rng)));
        rung.ways.drain(..).for_each(|way| talk.way(&way));
        self.talk = Some(talk);
        self.until = Some(now + PATIENCE);
        out.push(Do::Tell(News::Connecting));
    }

    /// Only for what the join says. Who is muted says nothing: see [`crate::sound::Said`].
    pub fn mute(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Ends the call from here. Before it was answered it is declined.
    pub fn leave(&mut self, rng: &mut impl RngCore, out: &mut Vec<Do>) {
        if self.over {
            return;
        }
        if let Some(rung) = &mut self.rung {
            let why = if self.talk.is_some() { Leave::HungUp } else { Leave::Declined };
            out.push(Do::Say(rung.side.leave(why, rng)));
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

    pub fn say(&mut self, sound: &[u8], at: u64, now: Instant) {
        if let Some(talk) = &mut self.talk {
            let _ = talk.say(sound, at, now);
        }
    }

    /// Everything that is to be done now, and when to ask again at the latest.
    pub fn turn(&mut self, now: Instant, rng: &mut impl RngCore, out: &mut Vec<Do>) -> Option<Instant> {
        let mut until = self.until;
        if let (Some(talk), Some(rung)) = (&mut self.talk, &mut self.rung) {
            loop {
                match talk.next(now) {
                    Ok(Step::Wait(next)) => {
                        until = Some(until.map_or(next, |until| until.min(next)));
                        break;
                    }
                    Ok(Step::Send { from, to, bytes }) => out.push(Do::Send { from, to, bytes }),
                    Ok(Step::Way(line)) => {
                        out.push(Do::Say(rung.side.candidate(&line, &talk.medium(), 0, rng)));
                    }
                    Ok(Step::Connected) => {
                        (self.until, self.cut) = (None, None);
                        out.push(Do::Tell(News::Talking));
                    }
                    Ok(Step::Cut) => {
                        self.cut = Some(now + LOST);
                        out.push(Do::Tell(News::Cut));
                    }
                    Ok(Step::Heard(heard)) => out.push(Do::Play(heard)),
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
            if let Some(rung) = &mut self.rung {
                out.push(Do::Say(rung.side.leave(Leave::Failed, rng)));
            }
            self.end(if self.cut.is_some() { End::Lost } else { End::Failed }, out);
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
        session.hear(&offered(&offer), &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::RING, false)], vec![News::Rings { video: false }]));
        let way = Value::Struct(Struct::new().with(1, Value::text("candidate:1 1 udp 2113937151 10.0.0.1 1000 typ host")));
        let ways = Struct::new().with(6, Value::Struct(Struct::new().with(1, Value::List(vec![way]))));
        session.hear(&from_server(kind::CANDIDATE, ways), &mut OsRng, &mut out);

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
        assert_eq!(said(&all), [(kind::CANDIDATE, true)]);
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

    #[test]
    fn a_call_goes_from_the_ring_to_the_end() {
        let (mut session, _, now) = talking();
        let mut out = Vec::new();
        session.turn(now + Duration::from_secs(3), &mut OsRng, &mut out);
        assert_eq!(news(&out), [], "it was answered in time");
        out.clear();
        session.hear(&dismissed(0), &mut OsRng, &mut out);
        assert_eq!((said(&out), news(&out)), (vec![(kind::DISMISS, false)], vec![News::Over(End::Ended)]));
        out.clear();
        session.leave(&mut OsRng, &mut out);
        assert_eq!(out, [], "over is over");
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
        quiet.hear(&rings(ring().with(1, Value::text("21"))), &mut OsRng, &mut out);
        quiet.hear(&dismissed(0), &mut OsRng, &mut out);
        assert_eq!(out, [], "someone else's call");
        quiet.hear(&rings(ring().with(15, Value::I32(1))), &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::NotForUs]);

        let mut wrong = session(Vec::new());
        out.clear();
        wrong.hear(&offered("v=0"), &mut OsRng, &mut out);
        wrong.answer(&[at("10.0.0.2:2000")], Instant::now(), &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Rings { video: false }, News::Over(End::Unproven)]);
        assert_eq!(said(&out)[1..], [(kind::HANG_UP, true)]);
    }

    #[test]
    fn a_call_that_nobody_answers_or_that_never_connects_ends() {
        let mut out = Vec::new();
        let mut declined = session(Vec::new());
        declined.hear(&rings(ring()), &mut OsRng, &mut out);
        out.clear();
        declined.leave(&mut OsRng, &mut out);
        let [Do::Say(no), Do::Tell(News::Over(End::Left))] = &out[..] else { panic!("{out:?}") };
        assert_eq!(no.body.inner(5).unwrap().number(1), Some(0), "declined, not hung up");

        let mut elsewhere = session(Vec::new());
        out.clear();
        elsewhere.hear(&rings(ring()), &mut OsRng, &mut out);
        elsewhere.hear(&dismissed(1), &mut OsRng, &mut out);
        assert_eq!(news(&out).last(), Some(&News::Over(End::Elsewhere)));

        let mut silent = session(Vec::new());
        let now = Instant::now();
        out.clear();
        silent.wanted(now);
        assert_eq!(silent.turn(now, &mut OsRng, &mut out), Some(now + PATIENCE));
        silent.turn(now + PATIENCE, &mut OsRng, &mut out);
        assert_eq!(news(&out), [News::Over(End::Failed)], "answered, but the ring never came");
    }
}
