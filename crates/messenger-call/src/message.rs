//! What is said on the socket of calls (`rpsignaling`), from the ring to the end.
//!
//! A message is a header and a body, one after the other, inside a struct that says nothing more.
//! Every request is answered with one of the same kind and transaction, whichever side sent it.

use rand::RngCore;

use crate::thrift::{Struct, Value};

/// What a message is about. Those not used here are only acknowledged.
pub mod kind {
    pub const JOIN: i64 = 0;
    pub const MEDIA: i64 = 1;
    pub const HANG_UP: i64 = 2;
    pub const CANDIDATE: i64 = 3;
    pub const RING: i64 = 4;
    pub const DISMISS: i64 = 5;
    pub const STATE: i64 = 6;
    /// Rings people for a call that is on already.
    pub const INVITE: i64 = 7;
    /// Which pictures of the others the server is to send.
    pub const WATCH: i64 = 8;
    /// Of our own media.
    pub const CHANGE: i64 = 9;
    pub const NOTIFY: i64 = 21;
    pub const HAPPENED: i64 = 23;
}

pub(crate) mod head {
    pub const KIND: i16 = 1;
    pub const ROOM: i16 = 2;
    pub const TRANSACTION: i16 = 3;
    pub const RETRY: i16 = 4;
    pub const SERVER: i16 = 5;
    pub const STATUS: i16 = 6;
    pub const SEQUENCE: i16 = 8;
    pub const SESSION: i16 = 9;
    pub const SUB_STATUS: i16 = 11;
    pub const PLACE: i16 = 13;
    pub const RECEIVER: i16 = 17;
    pub const STACK: i16 = 18;
    pub const SENT: i16 = 19;
    pub const SENDER: i16 = 20;
    pub const TAGS: i16 = 22;
}

const OK: i32 = 200;
/// A room, which every call of today is, also between two.
const ROOM: i32 = 15;
/// The client that answers for itself in a browser. It is the one whose way of calling this is.
const WEB: i32 = 5;
/// Media that goes straight from one to the other, or through a relay that cannot read it.
const DIRECT: i32 = 2;
const E2EE_ONLY: i32 = 2;
/// Media that goes to a server of Meta's, which hands it to everyone in the call.
const SERVED: i32 = 1;
const CONNECTED: i32 = 1;
/// What a track carries.
const SOUND: i32 = 0;
const PICTURES: i32 = 1;
/// What is watched is a track, not whoever talks.
const ONE_TRACK: i32 = 1;
/// Our first change comes after what the call began with, which the server counts too.
const FIRST_CHANGE: i64 = 5;

#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub header: Struct,
    pub body: Struct,
}

impl Message {
    pub fn read(payload: &[u8]) -> Option<Self> {
        let (whole, _) = Struct::decode(payload).ok()?;
        let inner = whole.bytes(1)?;
        let (header, length) = Struct::decode(inner).ok()?;
        let (body, _) = Struct::decode(&inner[length..]).ok()?;
        Some(Self { header, body })
    }

    pub fn payload(&self) -> Vec<u8> {
        let mut inner = self.header.encode();
        inner.extend(self.body.encode());
        Struct::new().with(1, Value::Binary(inner)).with(2, Value::I32(1)).encode()
    }

    pub fn kind(&self) -> Option<i64> {
        self.header.number(head::KIND)
    }

    pub fn transaction(&self) -> &str {
        self.header.text(head::TRANSACTION).unwrap_or_default()
    }

    /// The outcome where this answers a request of ours, with the finer code beside it.
    pub fn status(&self) -> Option<(i64, i64)> {
        Some((self.header.number(head::STATUS)?, self.header.number(head::SUB_STATUS).unwrap_or_default()))
    }

    /// Whether the other side waits for an answer to this.
    pub fn is_request(&self) -> bool {
        self.header.get(head::STATUS).is_none()
    }

    pub fn room(&self) -> &str {
        self.header.text(head::ROOM).unwrap_or_default()
    }
}

/// Someone calls.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    pub caller: String,
    /// Whose account rings.
    pub account: String,
    pub room: String,
    pub server: String,
    pub transaction: String,
    pub video: bool,
    pub group: bool,
    /// The chat, where an ordinary group calls.
    pub thread: Option<String>,
    /// Whether the caller speaks only end to end encrypted.
    pub e2ee: bool,
    /// Media goes straight between the two; false where a server of Meta's stands between.
    pub direct: bool,
    /// The caller's session description.
    pub offer: String,
    pub relays: Vec<Relay>,
    /// The server's clock, in milliseconds.
    pub sent_ms: i64,
}

/// A TURN server that passes on the encrypted media where the two cannot reach each other.
#[derive(Debug, Clone, PartialEq)]
pub struct Relay {
    pub addresses: Vec<std::net::IpAddr>,
    pub udp: u16,
    pub user: String,
    pub password: String,
}

impl Ring {
    pub fn read(message: &Message) -> Option<Self> {
        if message.kind()? != kind::RING || !message.is_request() {
            return None;
        }
        let ring = message.body.inner(8)?;
        let form = ring.number(4).unwrap_or_default();
        Some(Self {
            caller: ring.text(1)?.into(),
            account: message.header.text(head::RECEIVER)?.into(),
            room: message.room().into(),
            server: message.header.text(head::SERVER)?.into(),
            transaction: message.transaction().into(),
            video: matches!(form, 1 | 3 | 5) || ring.inner(11).is_some_and(shows_video),
            group: ring.each(2).len() > 1,
            thread: group_of(ring),
            e2ee: ring.inner(16).and_then(|mode| mode.number(1)) == Some(i64::from(E2EE_ONLY)),
            direct: ring.number(15) == Some(i64::from(DIRECT)),
            offer: ring.inner(10).and_then(|offer| offer.text(1)).unwrap_or_default().into(),
            relays: ring.inner(20).map(relays).unwrap_or_default(),
            sent_ms: message.header.number(head::SENT).unwrap_or_default(),
        })
    }
}

/// The group that calls: by a field of its own, or by what is told beside it. See [`context`].
fn group_of(ring: &Struct) -> Option<String> {
    let named = ring.inner(24).and_then(|chat| chat.text(1)).map(String::from);
    let beside = || {
        ring.each(8).iter().find_map(|beside| {
            let Value::Struct(beside) = beside else { return None };
            let context: serde_json::Value = serde_json::from_slice(beside.inner(3)?.inner(1)?.bytes(2)?).ok()?;
            let id = &context["group_thread_id"];
            id.as_str().map(String::from).or_else(|| id.as_u64().map(|id| id.to_string()))
        })
    };
    named.or_else(beside).filter(|id| !matches!(id.as_str(), "" | "0"))
}

/// Whether a track of pictures is on.
fn shows_video(status: &Struct) -> bool {
    pictures(status).any(|track| track.flag(1) == Some(true))
}

fn pictures(status: &Struct) -> impl Iterator<Item = &Struct> {
    let tracks = match status.get(1) {
        Some(Value::Map(tracks)) => &tracks[..],
        _ => &[],
    };
    tracks.iter().filter_map(|(_, track)| match track {
        Value::Struct(track) if track.number(5) == Some(i64::from(PICTURES)) => Some(track),
        _ => None,
    })
}

/// Whether the camera of `person` is on, where the message says so.
pub fn shows(message: &Message, person: &str) -> Option<bool> {
    let status = message.body.inner(3).filter(|_| message.kind() == Some(kind::MEDIA))?.inner(7)?;
    let mut theirs = pictures(status).filter(|track| track.text(4) == Some(person)).peekable();
    theirs.peek()?;
    Some(theirs.any(|track| track.flag(1) == Some(true)))
}

/// What someone in the call of a group sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Track {
    pub name: String,
    pub person: String,
    pub on: bool,
    pub pictures: bool,
}

/// Everything that the message says of what is sent. `None` where it says nothing of it.
pub fn sent(message: &Message) -> Option<Vec<Track>> {
    let status = message.body.inner(3).filter(|_| message.kind() == Some(kind::MEDIA))?.inner(7)?;
    let Some(Value::Map(tracks)) = status.get(1) else { return None };
    let track = |(name, track): &(Value, Value)| {
        let (Value::Binary(name), Value::Struct(track)) = (name, track) else { return None };
        Some(Track {
            name: String::from_utf8(name.clone()).ok()?,
            person: track.text(4)?.into(),
            on: track.flag(1) == Some(true),
            pictures: track.number(5) == Some(i64::from(PICTURES)),
        })
    };
    Some(tracks.iter().filter_map(track).collect())
}

/// The server's own description, with which it lets this side into the call of a group.
pub fn welcome(message: &Message) -> Option<&str> {
    message.body.inner(2).filter(|_| message.kind() == Some(kind::JOIN))?.inner(1)?.text(1).filter(|text| !text.is_empty())
}

fn relays(info: &Struct) -> Vec<Relay> {
    let (Some(user), Some(password)) = (info.text(3), info.text(4)) else { return Vec::new() };
    let address = |turn: &Struct, field| {
        let bytes = turn.bytes(field)?;
        <[u8; 4]>::try_from(bytes).map(Into::into).or_else(|_| <[u8; 16]>::try_from(bytes).map(Into::into)).ok()
    };
    info.each(1)
        .iter()
        .filter_map(|turn| {
            let Value::Struct(turn) = turn else { return None };
            let addresses: Vec<_> = [1, 2].into_iter().filter_map(|field| address(turn, field)).collect();
            let udp = u16::try_from(turn.number(3)?).ok()?;
            (!addresses.is_empty() && udp != 0).then(|| Relay { addresses, udp, user: user.into(), password: password.into() })
        })
        .collect()
}

/// Why a call ends, as told to the other side.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Leave {
    Declined = 0,
    HungUp = 1,
    Failed = 3,
    Busy = 4,
}

/// Why the server ended it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Over {
    Ended,
    /// Another device of this account took the call or turned it down.
    Elsewhere,
    Lost,
    Other(i64),
}

/// How good the server's pictures are to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Low = 0,
    Medium = 1,
    High = 2,
}

/// Where someone called stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Their devices are looked for. None of them rings yet.
    Called,
    Ringing,
    In,
    Other(i64),
}

/// What a message means for the call.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Joined,
    /// A request of ours was turned down, with the server's two codes.
    Refused { kind: i64, status: i64, sub: i64 },
    /// Ways to reach the other side, as lines of a session description.
    Candidates(Vec<String>),
    /// A new session description: the media changed.
    Offer(String),
    /// How the other side would take the call, or takes it.
    Answer(String),
    /// Where each person of the call stands.
    States(Vec<(String, State)>),
    Over(Over),
    Nothing,
}

impl Event {
    pub fn of(message: &Message) -> Self {
        let kind = message.kind().unwrap_or(-1);
        if let Some((status, sub)) = message.status() {
            return match (kind, status) {
                (kind::JOIN, 200) => Self::Joined,
                (_, 200) => Self::Nothing,
                _ => Self::Refused { kind, status, sub },
            };
        }
        match kind {
            kind::CANDIDATE => Self::Candidates(message.body.inner(6).map(candidates).unwrap_or_default()),
            kind::DISMISS => Self::Over(match message.body.inner(10).and_then(|dismiss| dismiss.number(1)).unwrap_or(-1) {
                0 | 6 | 19 => Over::Ended,
                1 | 4 => Over::Elsewhere,
                3 => Over::Lost,
                other => Over::Other(other),
            }),
            kind::MEDIA => {
                let media = message.body.inner(3);
                let description = |field| {
                    let text = media.and_then(|media| media.inner(field)).and_then(|description| description.text(1));
                    text.filter(|text| !text.is_empty()).map(String::from)
                };
                // The answer itself, or the whole description again after a change.
                match (description(4), description(9).or_else(|| description(6))) {
                    (Some(offer), _) => Self::Offer(offer),
                    (None, Some(answer)) => Self::Answer(answer),
                    _ => Self::Nothing,
                }
            }
            kind::STATE => Self::States(message.body.inner(11).map(states).unwrap_or_default()),
            _ => Self::Nothing,
        }
    }
}

fn states(news: &Struct) -> Vec<(String, State)> {
    let Some(Value::Map(people)) = news.get(2) else { return Vec::new() };
    let state = |(person, state): &(Value, Value)| {
        let (Value::Binary(person), Value::Struct(state)) = (person, state) else { return None };
        let state = match state.number(1)? {
            6 => State::Called,
            7 => State::Ringing,
            9 => State::In,
            other => State::Other(other),
        };
        Some((String::from_utf8(person.clone()).ok()?, state))
    };
    people.iter().filter_map(state).collect()
}

/// The topic of a notice and its version. One that brings several is answered by its first.
fn noticed(notice: &Struct) -> (Vec<u8>, i32) {
    let version = |of: &Struct, field| i32::try_from(of.number(field).unwrap_or_default()).unwrap_or_default();
    match notice.inner(5).and_then(|batch| batch.get(1)) {
        Some(Value::Map(topics)) if !topics.is_empty() => match &topics[0] {
            (Value::Binary(topic), Value::Struct(news)) => (topic.clone(), version(news, 1)),
            _ => Default::default(),
        },
        _ => (notice.bytes(2).unwrap_or_default().to_vec(), version(notice, 3)),
    }
}

fn candidates(request: &Struct) -> Vec<String> {
    let line = |candidate: &Value| match candidate {
        Value::Struct(candidate) => candidate.text(1).map(String::from),
        _ => None,
    };
    request.each(1).iter().filter_map(line).collect()
}

/// This side of one call: writes its messages, each under the next number.
#[derive(Debug)]
pub struct Side {
    account: String,
    peer: String,
    room: String,
    server: String,
    session: String,
    sequence: i64,
    changes: i64,
}

/// What this side sends, each as its description names it.
#[derive(Debug, Clone, Copy)]
pub struct Tracks<'a> {
    pub sound: &'a str,
    pub muted: bool,
    /// The camera and whether it is on, unless there can be no pictures.
    pub picture: Option<(&'a str, bool)>,
}

impl Tracks<'_> {
    fn each(&self) -> impl Iterator<Item = (&str, bool, i32)> {
        [(self.sound, !self.muted, SOUND)].into_iter().chain(self.picture.map(|(picture, on)| (picture, on, PICTURES)))
    }

    /// Which of them are on.
    fn on(&self) -> Value {
        Value::Map(self.each().map(|(track, on, _)| (Value::text(track), Value::Bool(on))).collect())
    }

    fn status(&self) -> Value {
        let track = |on, what| Struct::new().with(1, Value::Bool(on)).with(5, Value::I32(what)).with(6, Value::I32(0)).with(8, Value::I32(0));
        let tracks = self.each().map(|(name, on, what)| (Value::text(name), Value::Struct(track(on, what)))).collect();
        Value::Struct(Struct::new().with(1, Value::Map(tracks)))
    }
}

const JOINING: &str = "joining_context";
const INVITING: &str = "new_room_context";

/// What is told beside a join or an invitation: which chat the call is of.
fn context(topic: &str, of: &serde_json::Value) -> Value {
    let topic = || Value::text(topic);
    let context = Struct::new().with(1, topic()).with(2, Value::text(of.to_string()));
    let context = Struct::new()
        .with(1, Value::Struct(Struct::new().with(2, topic())))
        .with(3, Value::Struct(Struct::new().with(1, Value::Struct(context))));
    Value::List(vec![Value::Struct(context)])
}

/// The description of this side, an answer or an offer, with what a join says beside it.
#[derive(Debug, Clone, Copy)]
pub struct Answer<'a> {
    pub description: &'a str,
    pub tracks: Tracks<'a>,
    /// The keys for a call that would come to run over a server: see [`crate::bundle`].
    pub keys: &'a [u8],
}

const ABLE: &str = r#"{"AddParticipantEnabled":false,"MultipleVideoStreamsAllowed":false,"screen_sharing":false}"#;

impl Side {
    pub fn of(ring: &Ring, rng: &mut impl RngCore) -> Self {
        Self {
            account: ring.account.clone(),
            peer: ring.caller.clone(),
            room: ring.room.clone(),
            server: ring.server.clone(),
            session: number(rng),
            sequence: 0,
            changes: FIRST_CHANGE,
        }
    }

    /// The side that calls. The server gives the room with its answer to [`Side::call`].
    pub fn calling(account: &str, peer: &str, rng: &mut impl RngCore) -> Self {
        let (account, peer) = (account.into(), peer.into());
        Self { account, peer, room: String::new(), server: String::new(), session: number(rng), sequence: 0, changes: FIRST_CHANGE }
    }

    /// Takes the room from the answer to [`Side::call`]. False where there is none.
    pub fn placed(&mut self, answer: &Message) -> bool {
        self.room = answer.room().into();
        self.server = answer.header.text(head::SERVER).unwrap_or_default().into();
        !self.room.is_empty() && !self.server.is_empty()
    }

    fn header(&mut self, kind: i64, transaction: String) -> Struct {
        let sequence = self.sequence;
        self.sequence += 1;
        let header = Struct::new()
            .with(head::KIND, Value::I32(kind as i32))
            .with(head::ROOM, Value::text(&*self.room))
            .with(head::TRANSACTION, Value::text(transaction))
            .with(head::RETRY, Value::I16(0));
        let header = if self.server.is_empty() { header } else { header.with(head::SERVER, Value::text(&*self.server)) };
        header
            .with(head::SEQUENCE, Value::I64(sequence))
            .with(head::SESSION, Value::text(&*self.session))
            .with(head::PLACE, Value::I32(ROOM))
            .with(head::STACK, Value::I32(WEB))
            .with(head::SENDER, Value::Struct(Struct::new().with(1, Value::text(&*self.account))))
            .with(head::TAGS, Value::Set(Vec::new()))
    }

    fn request(&mut self, kind: i64, body: Struct, rng: &mut impl RngCore) -> Message {
        Message { header: self.header(kind, number(rng)), body }
    }

    /// The answer to any request, which says that it arrived. For a ring: that this device rings.
    pub fn received(&mut self, message: &Message) -> Message {
        let kind = message.kind().unwrap_or_default();
        let header = self.header(kind, message.transaction().into()).with(head::STATUS, Value::I32(OK));
        let version = |request: i16, field: i16| {
            let version = message.body.inner(request).and_then(|request| request.number(field)).unwrap_or_default();
            Value::Struct(Struct::new().with(1, Value::I64(version)))
        };
        let body = match kind {
            kind::RING => Struct::new().with(9, Value::Struct(Struct::new().with(2, Value::I32(0)))),
            kind::MEDIA => Struct::new().with(4, version(3, 2)),
            kind::STATE => Struct::new().with(12, version(11, 1)),
            kind::NOTIFY => {
                let (topic, version) = message.body.inner(32).map(noticed).unwrap_or_default();
                let seen = Struct::new().with(2, Value::Binary(topic)).with(3, Value::I32(version));
                Struct::new().with(33, Value::Struct(seen))
            }
            _ => Struct::new(),
        };
        Message { header, body }
    }

    /// The answer to a new offer, which [`Side::received`] would only say arrived.
    pub fn agreed(&mut self, message: &Message, answer: &str) -> Message {
        let mut reply = self.received(message);
        let version = message.body.inner(3).and_then(|media| media.number(2)).unwrap_or_default();
        let answer = Struct::new().with(1, Value::text(answer));
        let media = Struct::new().with(1, Value::I64(version)).with(2, Value::Struct(answer));
        reply.body = Struct::new().with(4, Value::Struct(media));
        reply
    }

    /// Rings these people of the group for the call.
    pub fn invite(&mut self, people: &[String], rng: &mut impl RngCore) -> Message {
        // Without it their devices would not know which group calls.
        let context = context(INVITING, &serde_json::json!({ "calling_tags": 2, "group_thread_id": self.peer }));
        let invite = Struct::new().with(1, Value::Set(people.iter().map(Value::text).collect())).with(2, context);
        self.request(kind::INVITE, Struct::new().with(13, Value::Struct(invite)), rng)
    }

    /// Names the tracks of pictures that the server is to send, instead of those it was told before. Sound comes unasked.
    pub fn watch(&mut self, tracks: &[&str], quality: Quality, rng: &mut impl RngCore) -> Message {
        let one = |track: &&str| {
            let wanted = Struct::new().with(1, Value::I32(quality as i32));
            Value::Struct(Struct::new().with(1, Value::text("")).with(2, Value::Struct(wanted)).with(3, Value::I32(ONE_TRACK)).with(4, Value::text(*track)))
        };
        let watch = Struct::new().with(1, Value::List(tracks.iter().map(one).collect()));
        self.request(kind::WATCH, Struct::new().with(14, Value::Struct(watch)), rng)
    }

    /// Says that the microphone or the camera was turned on or off.
    pub fn changed(&mut self, tracks: Tracks<'_>, rng: &mut impl RngCore) -> Message {
        let version = self.changes;
        self.changes += 1;
        let media = Struct::new().with(1, tracks.on()).with(2, tracks.status());
        let change = Struct::new()
            .with(1, Value::I64(version))
            .with(2, Value::I64(version))
            .with(3, Value::List(vec![Value::Struct(media)]));
        self.request(kind::CHANGE, Struct::new().with(15, Value::Struct(change)), rng)
    }

    /// Takes the call.
    pub fn join(&mut self, answer: Answer<'_>, rng: &mut impl RngCore) -> Message {
        self.come_in(answer, false, rng)
    }

    /// Calls the other person, with the offer as the description.
    pub fn call(&mut self, offer: Answer<'_>, rng: &mut impl RngCore) -> Message {
        self.come_in(offer, true, rng)
    }

    /// Goes into the call of a group, which is the peer here. Where there is none, this begins one. Nobody is rung.
    pub fn enter(&mut self, offer: Answer<'_>, rng: &mut impl RngCore) -> Message {
        let context = context(JOINING, &serde_json::json!({
            "call_trigger": null, "callable_post_id": null, "group_thread_id": self.peer, "ig_thread_id": null,
            "link_url": null, "live_broadcast_id": null, "meeting_id": null, "peer_id": null, "server_info_data": null,
        }));
        let join = Struct::new()
            .with(1, Value::Struct(Struct::new().with(1, Value::text(offer.description))))
            // New states of the participants, and a whole description on every change.
            .with(2, Value::Set([3, 4, 6].map(Value::I32).to_vec()))
            .with(4, offer.tracks.on())
            .with(5, Value::text(ABLE))
            .with(9, context)
            .with(13, offer.tracks.status())
            .with(17, Value::Struct(Struct::new().with(1, Value::I32(0)).with(2, Value::Bool(false)).with(3, Value::I32(0))))
            .with(19, Value::I32(SERVED));
        self.request(kind::JOIN, Struct::new().with(1, Value::Struct(join)), rng)
    }

    fn come_in(&mut self, answer: Answer<'_>, calls: bool, rng: &mut impl RngCore) -> Message {
        let server = (!calls).then_some(&self.server);
        let context = context(JOINING, &serde_json::json!({
            "call_trigger": null, "callable_post_id": null, "calling_tags": 2, "group_thread_id": null,
            "ig_thread_id": null, "link_url": null, "live_broadcast_id": null, "meeting_id": null,
            "peer_id": self.peer, "server_info_data": server,
        }));
        let keys = Struct::new().with(1, Value::I32(1)).with(2, Value::Binary(answer.keys.to_vec()));
        let keys = Struct::new()
            .with(1, Value::Map(vec![(Value::text("E2eeState"), Value::Struct(keys))]))
            .with(4, Value::Map(Vec::new()));
        // New states of the participants, a whole description on every change, and direct media.
        let able = [3, 4, 5, 6, 8].map(Value::I32).to_vec();
        let description = || Struct::new().with(1, Value::text(answer.description));
        let join = Struct::new().with(1, Value::Struct(if calls { description() } else { Struct::new() })).with(2, Value::Set(able));
        let join = if calls { join.with(3, Value::Set(vec![Value::text(&*self.peer)])) } else { join };
        let join = join
            .with(4, answer.tracks.on())
            .with(5, Value::text(ABLE))
            .with(9, context)
            .with(13, answer.tracks.status());
        let join = if calls { join } else { join.with(14, Value::Struct(description())) };
        let join = join
            .with(15, Value::Struct(keys))
            .with(17, Value::Struct(Struct::new().with(1, Value::I32(E2EE_ONLY)).with(2, Value::Bool(false)).with(3, Value::I32(0))))
            .with(19, Value::I32(DIRECT))
            .with(20, Value::Struct(Struct::new().with(1, Value::I32(0))));
        self.request(kind::JOIN, Struct::new().with(1, Value::Struct(join)), rng)
    }

    /// One more way to reach this side, as a line of its description, for the medium `mid`.
    pub fn candidate(&mut self, line: &str, mid: &str, index: i64, rng: &mut impl RngCore) -> Message {
        let candidate = Struct::new().with(1, Value::text(line)).with(2, Value::I64(index)).with(3, Value::text(mid));
        let all = Struct::new().with(1, Value::List(vec![Value::Struct(candidate)]));
        self.request(kind::CANDIDATE, Struct::new().with(6, Value::Struct(all)), rng)
    }

    /// Says that the call connected. Without it, it stands in the chat as a missed one, also where it was answered.
    pub fn connected(&mut self, rng: &mut impl RngCore) -> Message {
        let events = Value::List(vec![Value::Struct(Struct::new().with(1, Value::I32(CONNECTED)))]);
        self.request(kind::HAPPENED, Struct::new().with(36, Value::Struct(Struct::new().with(1, events))), rng)
    }

    pub fn leave(&mut self, why: Leave, rng: &mut impl RngCore) -> Message {
        let hang_up = Struct::new().with(1, Value::I32(why as i32)).with(2, Value::text(""));
        self.request(kind::HANG_UP, Struct::new().with(5, Value::Struct(hang_up)), rng)
    }
}

fn number(rng: &mut impl RngCore) -> String {
    (rng.next_u32() | 1).to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};

    fn text(text: &str) -> Value {
        Value::text(text)
    }

    pub(crate) fn from_server(kind: i64, body: Struct) -> Message {
        let header = Struct::new()
            .with(head::KIND, Value::I32(kind as i32))
            .with(head::ROOM, text("ROOM:5"))
            .with(head::TRANSACTION, text("77"))
            .with(head::SERVER, text("abc"))
            .with(head::RECEIVER, text("10"))
            .with(head::SENT, Value::I64(1_798_000_000_123));
        Message { header, body }
    }

    pub(crate) fn ring() -> Struct {
        let turn = Struct::new().with(1, Value::Binary(vec![192, 0, 2, 1])).with(2, Value::Binary(vec![1; 16])).with(3, Value::I32(40003));
        let edge = Struct::new().with(2, Value::Binary(vec![1, 2, 3, 4]));
        Struct::new()
            .with(1, text("20"))
            .with(2, Value::Set(vec![text("10")]))
            .with(4, Value::I32(0))
            .with(10, Value::Struct(Struct::new().with(1, text("v=0"))))
            .with(15, Value::I32(2))
            .with(16, Value::Struct(Struct::new().with(1, Value::I32(2))))
            .with(20, Value::Struct(Struct::new()
                .with(1, Value::List(vec![Value::Struct(turn)]))
                .with(2, Value::List(vec![Value::Struct(edge)]))
                .with(3, text("user"))
                .with(4, text("word"))))
    }

    fn read(ring: Struct) -> Option<Ring> {
        Ring::read(&from_server(kind::RING, Struct::new().with(8, Value::Struct(ring))))
    }

    #[test]
    fn a_ring_is_read_with_its_relays() {
        let message = from_server(kind::RING, Struct::new().with(8, Value::Struct(ring())));
        let read = Ring::read(&Message::read(&message.payload()).unwrap()).unwrap();
        assert_eq!((&*read.caller, &*read.account, &*read.room, &*read.server, &*read.transaction), ("20", "10", "ROOM:5", "abc", "77"));
        assert_eq!((read.video, read.group, read.e2ee, read.direct, &*read.offer), (false, false, true, true, "v=0"));
        assert_eq!(read.sent_ms, 1_798_000_000_123);
        let [relay] = &read.relays[..] else { panic!("one relay") };
        assert_eq!((relay.addresses.len(), relay.udp, &*relay.user, &*relay.password), (2, 40003, "user", "word"));
        assert_eq!(relay.addresses[0].to_string(), "192.0.2.1");
    }

    #[test]
    fn a_ring_names_the_group_that_calls() {
        assert_eq!(read(ring()).unwrap().thread, None);
        let named = Struct::new().with(1, text("900"));
        assert_eq!(read(ring().with(24, Value::Struct(named))).unwrap().thread.as_deref(), Some("900"));
        for id in [serde_json::json!("901"), serde_json::json!(901)] {
            let beside = context(INVITING, &serde_json::json!({ "group_thread_id": id }));
            assert_eq!(read(ring().with(8, beside)).unwrap().thread.as_deref(), Some("901"));
        }
        let pair = context(JOINING, &serde_json::json!({ "group_thread_id": null, "peer_id": "20" }));
        assert_eq!(read(ring().with(8, pair)).unwrap().thread, None);
    }

    #[test]
    fn video_and_groups_are_told_from_a_voice_call() {
        assert!(read(ring().with(4, Value::I32(1))).unwrap().video);
        let track = |on| Struct::new().with(1, Value::Bool(on)).with(5, Value::I32(1));
        let status = |on| Value::Struct(Struct::new().with(1, Value::Map(vec![(text("t"), Value::Struct(track(on)))])));
        assert!(read(ring().with(11, status(true))).unwrap().video);
        assert!(!read(ring().with(11, status(false))).unwrap().video, "a camera that is off");
        assert!(read(ring().with(2, Value::Set(vec![text("10"), text("30")]))).unwrap().group);
        assert!(!read(ring().with(15, Value::I32(1))).unwrap().direct);
        assert_eq!(read(Struct::new()), None, "a ring from nobody");
    }

    #[test]
    fn every_message_of_ours_has_the_next_number_and_one_session() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut side = Side::of(&read(ring()).unwrap(), &mut rng);
        let ringing = side.received(&from_server(kind::RING, Struct::new()));
        let answer = Answer { description: "v=0", tracks: Tracks { sound: "mic", muted: true, picture: None }, keys: &[1, 2] };
        let join = side.join(answer, &mut rng);
        let path = side.candidate("candidate:1", "0", 0, &mut rng);
        let end = side.leave(Leave::Declined, &mut rng);
        let all = [&ringing, &join, &path, &end];
        assert_eq!(all.map(|one| one.header.number(head::SEQUENCE)), [0, 1, 2, 3].map(Some));
        assert!(all.iter().all(|one| one.header.text(head::SESSION) == ringing.header.text(head::SESSION) && one.room() == "ROOM:5"));
        assert_eq!((ringing.transaction(), ringing.status()), ("77", Some((200, 0))));
        assert_eq!(ringing.body.inner(9).unwrap().number(2), Some(0));
        assert!(join.is_request() && join.transaction() != "77");
        let said = join.body.inner(1).unwrap();
        assert_eq!((said.inner(14).unwrap().text(1), said.number(19)), (Some("v=0"), Some(2)));
        let Some(Value::Map(tracks)) = said.get(4) else { panic!("tracks") };
        assert_eq!(tracks[..], [(text("mic"), Value::Bool(false))]);
        let Some(Value::Struct(topic)) = said.each(9).first() else { panic!("context") };
        let context: serde_json::Value = serde_json::from_slice(topic.inner(3).unwrap().inner(1).unwrap().bytes(2).unwrap()).unwrap();
        assert_eq!((&context["peer_id"], &context["server_info_data"]), (&"20".into(), &"abc".into()));
        // A receiver leaves out a number of another width, and an iPhone then leaves the call.
        let Some(Value::Map(states)) = said.inner(15).unwrap().get(1) else { panic!("states") };
        let Value::Struct(keys) = &states[0].1 else { panic!("keys") };
        assert_eq!((&states[0].0, keys.get(1)), (&text("E2eeState"), Some(&Value::I32(1))));
        assert_eq!(end.body.inner(5).unwrap().number(1), Some(0));
        assert_eq!(Message::read(&join.payload()), Some(join));
    }

    #[test]
    fn a_camera_is_told_of_and_heard_of() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut side = Side::of(&read(ring()).unwrap(), &mut rng);
        let tracks = |on| Tracks { sound: "mic", muted: false, picture: Some(("cam", on)) };
        let version = |message: &Message| message.body.inner(15).unwrap().number(1);
        let on = side.changed(tracks(true), &mut rng);
        assert_eq!((on.kind(), version(&on), version(&side.changed(tracks(false), &mut rng))), (Some(kind::CHANGE), Some(5), Some(6)));
        let Some(Value::Struct(media)) = on.body.inner(15).unwrap().each(3).first() else { panic!("media") };
        assert!(shows_video(media.inner(2).unwrap()));
        assert_eq!(media.get(1), Some(&Value::Map(vec![(text("mic"), Value::Bool(true)), (text("cam"), Value::Bool(true))])));

        let track = |person, what, on| Value::Struct(Struct::new().with(1, Value::Bool(on)).with(4, text(person)).with(5, Value::I32(what)));
        let said = |tracks: Vec<Value>| {
            let tracks = tracks.into_iter().map(|track| (text("t"), track)).collect();
            let media = Struct::new().with(2, Value::I64(7)).with(7, Value::Struct(Struct::new().with(1, Value::Map(tracks))));
            from_server(kind::MEDIA, Struct::new().with(3, Value::Struct(media)))
        };
        assert_eq!(shows(&said(vec![track("20", 0, true), track("20", 1, true)]), "20"), Some(true));
        assert_eq!(shows(&said(vec![track("20", 0, true), track("20", 1, false)]), "20"), Some(false));
        assert_eq!(shows(&said(vec![track("20", 0, true), track("30", 1, true)]), "20"), None, "nothing of theirs");
        let answer = side.agreed(&said(Vec::new()), "v=0").body;
        assert_eq!((answer.inner(4).unwrap().number(1), answer.inner(4).unwrap().inner(2).unwrap().text(1)), (Some(7), Some("v=0")));
    }

    #[test]
    fn a_call_names_whom_it_is_for_and_gets_its_room() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut side = Side::calling("10", "20", &mut rng);
        let call = side.call(Answer { description: "v=0", tracks: Tracks { sound: "mic", muted: false, picture: Some(("cam", true)) }, keys: &[1, 2] }, &mut rng);
        assert!(call.is_request() && call.room().is_empty() && call.header.get(head::SERVER).is_none());
        let said = call.body.inner(1).unwrap();
        assert_eq!((said.inner(1).unwrap().text(1), said.get(14)), (Some("v=0"), None));
        assert_eq!(said.get(3), Some(&Value::Set(vec![text("20")])));
        let Some(Value::Struct(topic)) = said.each(9).first() else { panic!("context") };
        let context: serde_json::Value = serde_json::from_slice(topic.inner(3).unwrap().inner(1).unwrap().bytes(2).unwrap()).unwrap();
        assert_eq!((&context["peer_id"], &context["server_info_data"]), (&"20".into(), &serde_json::Value::Null));
        assert!(side.placed(&from_server(kind::JOIN, Struct::new())));
        let end = side.leave(Leave::HungUp, &mut rng);
        assert_eq!((end.room(), end.header.text(head::SERVER)), ("ROOM:5", Some("abc")));
        assert!(!side.placed(&Message { header: Struct::new(), body: Struct::new() }));
    }

    #[test]
    fn a_request_is_answered_by_its_kind() {
        let mut side = Side::of(&read(ring()).unwrap(), &mut StdRng::seed_from_u64(1));
        let mut body = |kind, field, inner| side.received(&from_server(kind, Struct::new().with(field, Value::Struct(inner)))).body;
        let state = body(kind::STATE, 11, Struct::new().with(1, Value::I64(8)));
        assert_eq!(state.inner(12).unwrap().number(1), Some(8));
        let media = body(kind::MEDIA, 3, Struct::new().with(1, Value::I64(2)).with(2, Value::I64(3)));
        assert_eq!(media.inner(4).unwrap().number(1), Some(3));
        let notify = body(kind::NOTIFY, 32, Struct::new().with(2, text("topic")).with(3, Value::I32(4)));
        let seen = notify.inner(33).unwrap();
        assert_eq!((seen.text(2), seen.number(3)), (Some("topic"), Some(4)));
        let news = Value::Map(vec![(text("first"), Value::Struct(Struct::new().with(1, Value::I64(2))))]);
        let batch = Struct::new().with(2, text("batch")).with(5, Value::Struct(Struct::new().with(1, news)));
        let several = body(kind::NOTIFY, 32, batch);
        assert_eq!((several.inner(33).unwrap().text(2), several.inner(33).unwrap().number(3)), (Some("first"), Some(2)));
        assert_eq!(body(kind::DISMISS, 10, Struct::new()), Struct::new());
    }

    #[test]
    fn what_the_server_says_is_an_event() {
        let answered = |kind, status| {
            let mut message = from_server(kind, Struct::new());
            message.header.set(head::STATUS, Value::I32(status));
            message.header.set(head::SUB_STATUS, Value::I32(2029));
            Event::of(&message)
        };
        assert_eq!(answered(kind::JOIN, 200), Event::Joined);
        assert_eq!(answered(kind::JOIN, 400), Event::Refused { kind: kind::JOIN, status: 400, sub: 2029 });
        assert_eq!(answered(kind::CANDIDATE, 200), Event::Nothing);
        let over = |why| Event::of(&from_server(kind::DISMISS, Struct::new().with(10, Value::Struct(Struct::new().with(1, Value::I32(why))))));
        assert_eq!([0, 1, 4, 3, 24].map(over), [Over::Ended, Over::Elsewhere, Over::Elsewhere, Over::Lost, Over::Other(24)].map(Event::Over));
        let line = Value::Struct(Struct::new().with(1, text("candidate:1")));
        let paths = Struct::new().with(6, Value::Struct(Struct::new().with(1, Value::List(vec![line]))));
        assert_eq!(Event::of(&from_server(kind::CANDIDATE, paths)), Event::Candidates(vec!["candidate:1".into()]));
        let described = |field| Event::of(&from_server(kind::MEDIA, Struct::new().with(3, Value::Struct(
            Struct::new().with(field, Value::Struct(Struct::new().with(1, text("v=0"))))))));
        assert_eq!([4, 6, 9, 7].map(described), [Event::Offer("v=0".into()), Event::Answer("v=0".into()), Event::Answer("v=0".into()), Event::Nothing]);
        let person = |id: &str, state| (text(id), Value::Struct(Struct::new().with(1, Value::I32(state))));
        let people = Struct::new().with(2, Value::Map(vec![person("20", 7), person("10", 9), person("30", 6)]));
        assert_eq!(Event::of(&from_server(kind::STATE, Struct::new().with(11, Value::Struct(people)))),
            Event::States(vec![("20".into(), State::Ringing), ("10".into(), State::In), ("30".into(), State::Called)]));
        assert_eq!(Event::of(&from_server(99, Struct::new())), Event::Nothing);
    }

    #[test]
    fn what_is_not_a_message_is_none() {
        let whole = from_server(kind::RING, Struct::new().with(8, Value::Struct(ring()))).payload();
        for cut in 0..whole.len() - 3 {
            assert_eq!(Message::read(&whole[..cut]), None, "cut at {cut}");
        }
        assert_eq!(Message::read(br#"{"code":200}"#), None);
    }

    #[test]
    fn a_group_is_entered_without_ringing_anyone() {
        let mut rng = StdRng::seed_from_u64(1);
        let mut side = Side::calling("10", "900", &mut rng);
        let tracks = Tracks { sound: "s", muted: false, picture: Some(("p", false)) };
        let message = side.enter(Answer { description: "v=0", tracks, keys: &[] }, &mut rng);
        let join = message.body.inner(1).unwrap();
        assert!(message.room().is_empty() && message.header.get(head::SERVER).is_none() && join.get(3).is_none());
        assert_eq!((join.inner(1).unwrap().text(1), join.number(19)), (Some("v=0"), Some(1)));
        assert_eq!(join.inner(17).unwrap().number(1), Some(0), "it can't be encrypted for everyone");
        let Value::Struct(context) = &join.each(9)[0] else { panic!("a context") };
        let context: serde_json::Value = serde_json::from_str(context.inner(3).unwrap().inner(1).unwrap().text(2).unwrap()).unwrap();
        assert_eq!((&context["group_thread_id"], &context["peer_id"]), (&"900".into(), &serde_json::Value::Null));
    }
}
