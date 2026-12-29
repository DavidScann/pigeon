//! A call that is really going on: the socket where it rings, the sockets of its sound, and the threads
//! that wait for them. What to do with what comes is for [`Session`].

use std::{
    collections::VecDeque,
    net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket},
    sync::{
        Arc, Condvar, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread,
    time::{Duration, Instant},
};

use messenger_protocol::{
    connector::{Transport, TransportError, TungsteniteTransport, wake::Waker},
    gateway::{
        connect::{AuthType, ConnectParams, Disposition, GatewaySite, Line, build_connect_request, classify_close},
        frame::{DataFrame, Frame, FramePayload, MAX_ACK_ID, StreamId, decode_frames},
        ids::new_uuid_v4,
    },
    web_session::request::BROWSER_USER_AGENT,
};
use rand::rngs::OsRng;

use crate::{
    message::{Message, Relay},
    session::{Do, End, Myself, News, Person, Session},
    sound::{NoCodec, Said, Voices},
    talk::Seen,
};

/// Meta's name for the web client, which is how this is signed in.
const APP: &str = "2220391788200892";
/// All of an account's devices that hear calls are one group, each of which hears every ring.
const GROUP: &str = "group1";
const STREAM: StreamId = StreamId(0);
const PING: Duration = Duration::from_secs(15);
/// Meta's server that says how a device looks from outside, for a call that no ring names a relay of.
const OUTSIDE: (&str, u16) = ("stun.fbsbx.com", 3478);
/// How often the socket is opened again when it closes.
const TRIES: u32 = 4;
/// One that was open for so long had not failed.
pub(crate) const STEADY: Duration = Duration::from_secs(10);
/// How many pictures of one track may wait to be shown. Beyond that nobody looks, or cannot keep up.
const WAITING: usize = 60;
/// How long the last words may take.
const LAST: Duration = Duration::from_secs(2);

enum Input {
    Server(Message),
    Datagram { from: SocketAddr, to: SocketAddr, bytes: Vec<u8>, at: Instant },
    /// A piece of the microphone's sound, how loud it is, and as it was encoded.
    Said(u64, i8, Vec<u8>),
    /// A picture of the camera, encoded.
    Shown(u64, Vec<u8>),
    Mute(bool),
    Camera(bool),
    /// The pictures on this track can't be read any more.
    Refresh(Arc<str>),
    /// This device is in another network.
    Moved,
    /// Servers that say how this device looks from outside.
    Outside(Vec<SocketAddr>),
    /// People of the group to be rung.
    Invite(Vec<String>),
    Answer,
    Leave,
    /// The server cannot be reached.
    Gone,
}

/// What goes out on the socket of calls.
#[derive(Clone)]
pub(crate) struct Out {
    queue: Arc<Mutex<VecDeque<Message>>>,
    /// Whether the socket is one of a network that is gone.
    stale: Arc<AtomicBool>,
    pub(crate) waker: Waker,
}

impl Out {
    pub(crate) fn new() -> Self {
        Self { queue: Arc::default(), stale: Arc::default(), waker: Waker::new() }
    }

    /// Goes out at the next turn of the line. Its waker brings that.
    pub(crate) fn say(&self, message: Message) {
        lock(&self.queue).push_back(message);
    }
}

/// What the other side shows, until it is taken, and what it says of our pictures.
#[derive(Default)]
struct Pictures {
    coming: Mutex<VecDeque<Seen>>,
    came: Condvar,
    /// Whether the next of ours has to need none before it.
    refresh: AtomicBool,
    rate: AtomicU32,
}

fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// One call. When it is dropped it ends.
pub struct Live {
    input: Sender<Input>,
    news: Mutex<Receiver<News>>,
    people: Arc<Mutex<Vec<Person>>>,
    played: Arc<Mutex<Voices>>,
    said: Mutex<Said>,
    muted: AtomicBool,
    pictures: Arc<Pictures>,
}

impl Live {
    /// Waits for `peer` to call: they already do, as another connection said. `cookies` are the session's.
    pub fn listen(cookies: &str, me: Myself, peer: String) -> Result<Self, NoCodec> {
        Self::begin(cookies, Session::new(me, peer), None)
    }

    /// Calls `peer`, with the camera on or not.
    pub fn call(cookies: &str, me: Myself, peer: String, video: bool) -> Result<Self, NoCodec> {
        let live = Self::begin(cookies, Session::new(me, peer), Some(video))?;
        let input = live.input.clone();
        // Without it the call goes on: the two may be in one network.
        let _ = thread::Builder::new().name("call-outside".into()).spawn(move || {
            if let Ok(servers) = OUTSIDE.to_socket_addrs() {
                let _ = input.send(Input::Outside(servers.collect()));
            }
        });
        Ok(live)
    }

    /// Goes into the call of a `group`, or begins one where there is none. Nobody is rung.
    pub fn enter(cookies: &str, me: Myself, group: String, video: bool) -> Result<Self, NoCodec> {
        Self::begin(cookies, Session::of_group(me, group), Some(video))
    }

    fn begin(cookies: &str, session: Session, calls: Option<bool>) -> Result<Self, NoCodec> {
        let account = session.account().to_owned();
        let cookies = zeroize::Zeroizing::new(cookies.to_owned());
        // Who is in the call goes by this name, also when the socket is another one by then.
        let device = new_uuid_v4(&mut OsRng);
        Self::with(session, calls, move |waker| {
            let mut socket = connect(&account, &device, &cookies).ok()?;
            socket.wake_with(waker.clone());
            Some(Box::new(socket))
        })
    }

    fn with(
        session: Session,
        calls: Option<bool>,
        open: impl FnMut(&Waker) -> Option<Box<dyn Transport>> + Send + 'static,
    ) -> Result<Self, NoCodec> {
        let (input, inputs) = channel();
        let (tell, news) = channel();
        let out = Out::new();
        let played: Arc<Mutex<Voices>> = Arc::default();
        let people: Arc<Mutex<Vec<Person>>> = Arc::default();
        let live = Self {
            input: input.clone(),
            news: Mutex::new(news),
            people: Arc::clone(&people),
            played: Arc::clone(&played),
            said: Mutex::new(Said::new()?),
            muted: AtomicBool::default(),
            pictures: Arc::default(),
        };
        let over = Arc::new(AtomicBool::new(false));
        let (line, line_over, line_input) = (out.clone(), Arc::clone(&over), input.clone());
        let name = |name: &str| thread::Builder::new().name(name.into());
        name("call-line").spawn(move || run_line(open, &line, &line_input, &line_over)).map_err(|_| NoCodec)?;
        let pictures = Arc::clone(&live.pictures);
        let ends = Ends { input, out, tell, people, played, pictures, over };
        name("call").spawn(move || run(session, calls, &inputs, &ends)).map_err(|_| NoCodec)?;
        Ok(live)
    }

    /// Waits for something new. `None` when there was nothing, or nothing will be.
    pub fn news(&self, wait: Duration) -> Option<News> {
        lock(&self.news).recv_timeout(wait).ok()
    }

    /// Who is in the call of a group now, without this side: asked again after [`News::People`].
    pub fn people(&self) -> Vec<Person> {
        lock(&self.people).clone()
    }

    /// Rings these people of the group. Whom that reaches is among [`Live::people`] soon.
    pub fn invite(&self, people: Vec<String>) {
        let _ = self.input.send(Input::Invite(people));
    }

    pub fn answer(&self) {
        let _ = self.input.send(Input::Answer);
    }

    /// Declines the call, or hangs up.
    pub fn leave(&self) {
        let _ = self.input.send(Input::Leave);
    }

    pub fn mute(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
        let _ = self.input.send(Input::Mute(muted));
    }

    /// Whether the camera is on. Its pictures come by [`Live::show`].
    pub fn camera(&self, on: bool) {
        let _ = self.input.send(Input::Camera(on));
    }

    /// Takes an encoded picture of the camera, `at` parts of [`crate::talk::PICTURE_CLOCK`] after the first.
    pub fn show(&self, picture: &[u8], at: u64) {
        let _ = self.input.send(Input::Shown(at, picture.to_vec()));
    }

    /// Whether the camera's next picture has to need none before it. Said once.
    pub fn wants_refresh(&self) -> bool {
        self.pictures.refresh.swap(false, Ordering::Relaxed)
    }

    /// How many bits a second the camera's pictures may have. 0 while that is not known.
    pub fn rate(&self) -> u32 {
        self.pictures.rate.load(Ordering::Relaxed)
    }

    /// Waits for the next picture of the other side, or of anyone in the call of a group.
    pub fn seen(&self, wait: Duration) -> Option<Seen> {
        let coming = lock(&self.pictures.coming);
        let (mut coming, _) = self.pictures.came.wait_timeout_while(coming, wait, |coming| coming.is_empty()).ok()?;
        coming.pop_front()
    }

    /// The pictures on this track can't be read before one that needs none before it.
    pub fn refresh(&self, track: &Arc<str>) {
        let _ = self.input.send(Input::Refresh(Arc::clone(track)));
    }

    /// This device is in another network now.
    pub fn moved(&self) {
        let _ = self.input.send(Input::Moved);
    }

    /// Takes what the microphone hears.
    pub fn said(&self, samples: &mut [i16]) {
        if self.muted.load(Ordering::Relaxed) {
            samples.fill(0);
        }
        lock(&self.said).take(samples, |at, loud, piece| {
            let _ = self.input.send(Input::Said(at, loud, piece.to_vec()));
        });
    }

    /// Fills what the speaker plays next.
    pub fn play(&self, samples: &mut [i16]) {
        lock(&self.played).play(samples, Instant::now());
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.leave();
    }
}

pub(crate) fn connect(account: &str, device: &str, cookies: &str) -> Result<TungsteniteTransport, TransportError> {
    let request = build_connect_request(&ConnectParams {
        site: GatewaySite::Facebook,
        line: Line::Calls,
        auth_type: AuthType::FacebookWeb,
        gateway_app_id: APP,
        user_id: account,
        device_id: device,
        logging_id: Some(&new_uuid_v4(&mut OsRng)),
        app_stream_group: Some(GROUP),
        cookie_header: cookies,
        user_agent: BROWSER_USER_AGENT,
    });
    TungsteniteTransport::connect(&request.map_err(|_| TransportError::Handshake)?)
}

/// Keeps the socket of calls, over which both sides are told everything but the sound.
fn run_line(mut open: impl FnMut(&Waker) -> Option<Box<dyn Transport>>, out: &Out, input: &Sender<Input>, over: &AtomicBool) {
    let mut attempt = 0;
    while attempt < TRIES {
        if attempt > 0 {
            thread::sleep(Duration::from_millis(500) * attempt);
        }
        if over.load(Ordering::Relaxed) {
            return;
        }
        attempt += 1;
        out.stale.store(false, Ordering::Relaxed);
        let Some(mut socket) = open(&out.waker) else { continue };
        let since = Instant::now();
        let mut heard = |message| {
            let _ = input.send(Input::Server(message));
        };
        match on_line(&mut *socket, out, &mut heard, over, None) {
            Ok(()) => return socket.close(),
            // The session has ended: asking again only looks like a break-in.
            Err(TransportError::Closed { code }) if classify_close(code) == Disposition::Permanent => break,
            Err(_) => {}
        }
        if since.elapsed() > STEADY {
            attempt = 0;
        }
    }
    let _ = input.send(Input::Gone);
}

/// Until it is over and everything is said, or the socket fails, or nothing came over it for `silent`.
pub(crate) fn on_line(
    socket: &mut dyn Transport,
    out: &Out,
    heard: &mut dyn FnMut(Message),
    over: &AtomicBool,
    silent: Option<Duration>,
) -> Result<(), TransportError> {
    let send = |socket: &mut dyn Transport, frame: Frame| match frame.encode() {
        Ok(bytes) => socket.send(bytes),
        Err(_) => Ok(()),
    };
    let (mut greeted, mut ready, mut ack) = (false, false, 0);
    let mut ping = Instant::now() + PING;
    let (mut end, mut last) = (None, Instant::now());
    loop {
        if silent.is_some_and(|silent| last.elapsed() > silent) {
            return Err(TransportError::Closed { code: None });
        }
        if out.stale.load(Ordering::Relaxed) {
            return Err(TransportError::Closed { code: None });
        }
        if ready {
            loop {
                let Some(message) = lock(&out.queue).pop_front() else { break };
                let payload = FramePayload::new(message.payload());
                send(socket, Frame::Data(DataFrame { stream: STREAM, ack_id: ack, requires_ack: true, content_type: None, payload }))?;
                ack = if ack == MAX_ACK_ID { 0 } else { ack + 1 };
            }
        }
        let now = Instant::now();
        if over.load(Ordering::Relaxed) {
            // The last words have arrived, or nobody waits for that any longer.
            let end = *end.get_or_insert(now + LAST);
            if now >= end || ready && lock(&out.queue).is_empty() {
                return Ok(());
            }
        }
        if now >= ping {
            send(socket, Frame::Ping)?;
            ping = now + PING;
        }
        let wait = ping.saturating_duration_since(now).min(end.map_or(PING, |_| Duration::from_millis(50)));
        let Some(bytes) = socket.recv(wait)? else { continue };
        last = Instant::now();
        for frame in decode_frames(&bytes).map_err(|_| TransportError::Protocol)? {
            // The server speaks first, whatever it says.
            if !std::mem::replace(&mut greeted, true) {
                send(socket, Frame::EstablishStream { stream: STREAM, parameters: FramePayload::new(b"{}".to_vec()) })?;
            }
            match frame {
                Frame::EstablishStream { .. } => ready = true,
                Frame::Ping => send(socket, Frame::Pong)?,
                Frame::Data(data) => {
                    if data.requires_ack {
                        send(socket, Frame::Ack { stream: data.stream, ack_id: data.ack_id })?;
                    }
                    if let Some(message) = Message::read(data.payload.as_bytes()) {
                        heard(message);
                    }
                }
                Frame::Drain { .. } | Frame::Deauth => return Err(TransportError::Closed { code: None }),
                _ => {}
            }
        }
    }
}

/// A socket on the address from which `to` is reached. Nothing is sent to find that.
fn socket(to: IpAddr) -> Option<UdpSocket> {
    let any: IpAddr = if to.is_ipv4() { [0; 4].into() } else { [0; 16].into() };
    let probe = UdpSocket::bind((any, 0)).ok()?;
    probe.connect((to, 9)).ok()?;
    let here = probe.local_addr().ok()?.ip();
    UdpSocket::bind((here, 0)).ok()
}

/// Sockets for the sound, one for each kind of address that this device has.
fn sockets(relays: &[Relay]) -> Vec<(SocketAddr, UdpSocket)> {
    // Addresses for examples: where there is no relay, any other one tells the way out as well.
    let relays = relays.iter().flat_map(|relay| relay.addresses.iter().copied());
    let known: Vec<IpAddr> = relays.chain([[192, 0, 2, 1].into(), [0x2001, 0xdb8, 0, 0, 0, 0, 0, 1].into()]).collect();
    [true, false]
        .into_iter()
        .filter_map(|four| known.iter().find(|address| address.is_ipv4() == four))
        .filter_map(|to| socket(*to))
        .filter_map(|socket| Some((socket.local_addr().ok()?, socket)))
        .collect()
}

fn listen_to(socket: UdpSocket, here: SocketAddr, input: Sender<Input>, over: Arc<AtomicBool>) {
    let _ = socket.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = thread::Builder::new().name("call-net".into()).spawn(move || {
        let mut buffer = [0; 2048];
        while !over.load(Ordering::Relaxed) {
            match socket.recv_from(&mut buffer) {
                Ok((length, from)) => {
                    let datagram = Input::Datagram { from, to: here, bytes: buffer[..length].to_vec(), at: Instant::now() };
                    if input.send(datagram).is_err() {
                        return;
                    }
                }
                // Also where an earlier one did not arrive. Not in a tight circle, if it stays so.
                Err(error) if !matches!(error.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                    thread::sleep(Duration::from_millis(20));
                }
                Err(_) => {}
            }
        }
    });
}

/// Where what comes of a call goes.
struct Ends {
    input: Sender<Input>,
    out: Out,
    tell: Sender<News>,
    people: Arc<Mutex<Vec<Person>>>,
    played: Arc<Mutex<Voices>>,
    pictures: Arc<Pictures>,
    over: Arc<AtomicBool>,
}

/// One of the sockets that carry sound and pictures.
struct Open {
    here: SocketAddr,
    socket: UdpSocket,
    /// Whether nobody listens to it any more.
    closed: Arc<AtomicBool>,
}

impl Drop for Open {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::Relaxed);
    }
}

/// Opens a socket for each kind of address that this device has now, and listens to them.
fn listening(relays: &[Relay], input: &Sender<Input>) -> Vec<Open> {
    let listening = |(here, socket): (SocketAddr, UdpSocket)| {
        let closed = Arc::new(AtomicBool::new(false));
        listen_to(socket.try_clone().ok()?, here, input.clone(), Arc::clone(&closed));
        Some(Open { here, socket, closed })
    };
    sockets(relays).into_iter().filter_map(listening).collect()
}

/// Runs the call: everything that comes is one queue, so that nothing happens at the same time. `calls` is whether
/// a call of ours has the camera on, or `None` for one from someone.
fn run(mut session: Session, calls: Option<bool>, inputs: &Receiver<Input>, ends: &Ends) {
    let Ends { input, out, tell, people, played, pictures, over } = ends;
    let mut open: Vec<Open> = Vec::new();
    let mut relays: Vec<Relay> = Vec::new();
    if let Some(video) = calls {
        session.camera(video);
    }
    let (mut wanted, mut answered) = (false, false);
    let mut rng = OsRng;
    let mut all = Vec::new();
    loop {
        let now = Instant::now();
        let ring = session.ring().filter(|_| wanted);
        if (calls.is_some() || ring.is_some()) && !answered && !session.is_over() {
            answered = true;
            relays = ring.map(|ring| ring.relays.clone()).unwrap_or_default();
            open = listening(&relays, input);
            let addresses: Vec<_> = open.iter().map(|one| one.here).collect();
            if calls.is_some() { session.call(&addresses, now, &mut rng, &mut all) } else { session.answer(&addresses, now, &mut rng, &mut all) }
        }
        let until = session.turn(now, &mut rng, &mut all);
        for one in all.drain(..) {
            match one {
                Do::Say(message) => {
                    out.say(message);
                    out.waker.wake();
                }
                Do::Send { from, to, bytes } => {
                    // What does not get through is sent again, or is late.
                    if let Some(one) = open.iter().find(|one| one.here == from) {
                        let _ = one.socket.send_to(&bytes, to);
                    }
                }
                Do::Play(heard) => lock(played).take(heard),
                Do::Show(mut seen) => {
                    let mut coming = lock(&pictures.coming);
                    if coming.iter().filter(|other| other.track == seen.track).count() >= WAITING {
                        coming.retain(|other| other.track != seen.track);
                        seen.whole = false;
                    }
                    coming.push_back(seen);
                    pictures.came.notify_one();
                }
                Do::Refresh => pictures.refresh.store(true, Ordering::Relaxed),
                Do::Rate(rate) => pictures.rate.store(rate, Ordering::Relaxed),
                Do::People(now) => *lock(people) = now,
                Do::Tell(news) => {
                    let _ = tell.send(news);
                }
            }
        }
        if session.is_over() {
            break;
        }
        let wait = until.map_or(PING, |until| until.saturating_duration_since(Instant::now()));
        match inputs.recv_timeout(wait) {
            Ok(Input::Server(message)) => session.hear(&message, Instant::now(), &mut rng, &mut all),
            Ok(Input::Datagram { from, to, bytes, at }) => session.take(from, to, &bytes, at, &mut all),
            Ok(Input::Said(at, loud, piece)) => session.say(&piece, at, loud, Instant::now()),
            Ok(Input::Shown(at, picture)) => session.show(&picture, at, Instant::now()),
            Ok(Input::Mute(muted)) => session.mute(muted),
            Ok(Input::Camera(on)) => session.camera(on),
            Ok(Input::Invite(people)) => session.invite(&people, &mut rng, &mut all),
            Ok(Input::Refresh(track)) => session.refresh(&track),
            Ok(Input::Outside(servers)) => session.outside(servers),
            Ok(Input::Moved) => {
                // The old ones belong to a network that is gone, also where the address is the same.
                if answered {
                    open = listening(&relays, input);
                    out.stale.store(true, Ordering::Relaxed);
                    out.waker.wake();
                    let addresses: Vec<_> = open.iter().map(|one| one.here).collect();
                    session.moved(&addresses, Instant::now(), &mut rng, &mut all);
                }
            }
            Ok(Input::Answer) => {
                wanted = true;
                session.wanted(Instant::now());
            }
            Ok(Input::Leave) => session.leave(&mut rng, &mut all),
            // Sound still goes on without it, but nothing new can be set up.
            Ok(Input::Gone) if !session.is_taken() => {
                let _ = tell.send(News::Over(End::Failed));
                break;
            }
            Ok(Input::Gone) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    over.store(true, Ordering::Relaxed);
    out.waker.wake();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        message::{kind, tests::{from_server, ring}},
        sound::PIECE,
        talk::tests::{ACCOUNT, CALLER, Caller},
        thrift::{Struct, Value},
    };
    use messenger_signal::KeyPair;
    use str0m::{Candidate, Event, Output, net::{Protocol, Receive}};

    /// The server, for one device: what it says and what it is told.
    struct Server {
        says: Receiver<Vec<u8>>,
        told: Sender<Frame>,
    }

    impl Transport for Server {
        fn send(&mut self, message: Vec<u8>) -> Result<(), TransportError> {
            decode_frames(&message).unwrap().into_iter().for_each(|frame| self.told.send(frame).unwrap());
            Ok(())
        }
        fn recv(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, TransportError> {
            // It has no waker, so it looks more often.
            match self.says.recv_timeout(timeout.min(Duration::from_millis(5))) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(RecvTimeoutError::Timeout) => Ok(None),
                Err(RecvTimeoutError::Disconnected) => Err(TransportError::Closed { code: None }),
            }
        }
        fn close(&mut self) {}
    }

    fn me() -> Myself {
        Myself { account: ACCOUNT.into(), device: 66, identity: KeyPair::generate(&mut OsRng), known: Vec::new() }
    }

    fn frame(message: &Message) -> Vec<u8> {
        let payload = FramePayload::new(message.payload());
        Frame::Data(DataFrame { stream: STREAM, ack_id: 4, requires_ack: true, content_type: None, payload }).encode().unwrap()
    }

    fn requests(told: &Receiver<Frame>, kind: i64) -> Message {
        loop {
            let frame = told.recv_timeout(Duration::from_secs(5)).expect("a message");
            if let Frame::Data(data) = frame && let Some(message) = Message::read(data.payload.as_bytes())
                && message.kind() == Some(kind) && message.is_request()
            {
                return message;
            }
        }
    }

    fn until(live: &Live, wanted: News) {
        let mut all = Vec::new();
        while let Some(news) = live.news(Duration::from_secs(8)) {
            if news == wanted {
                return;
            }
            all.push(news);
        }
        panic!("no {wanted:?}, but {all:?}");
    }

    #[test]
    fn an_ended_session_is_not_tried_again() {
        struct Refuses;
        impl Transport for Refuses {
            fn send(&mut self, _: Vec<u8>) -> Result<(), TransportError> {
                Ok(())
            }
            fn recv(&mut self, _: Duration) -> Result<Option<Vec<u8>>, TransportError> {
                Err(TransportError::Closed { code: Some(4003) })
            }
            fn close(&mut self) {}
        }
        let (tell, opened) = channel();
        let live = Live::with(Session::new(me(), CALLER.into()), None, move |_| {
            tell.send(()).unwrap();
            Some(Box::new(Refuses) as Box<dyn Transport>)
        })
        .unwrap();
        until(&live, News::Over(End::Failed));
        assert_eq!(opened.try_iter().count(), 1);
    }

    #[test]
    fn a_call_is_answered_over_real_sockets() {
        let (says, server) = channel();
        let (tell, told) = channel();
        let mut server = Some(Server { says: server, told: tell });
        let live = Live::with(Session::new(me(), CALLER.into()), None, move |_| server.take().map(|server| Box::new(server) as Box<dyn Transport>)).unwrap();
        says.send(vec![10]).unwrap();
        assert!(matches!(told.recv_timeout(Duration::from_secs(5)), Ok(Frame::EstablishStream { .. })), "it asks for its stream");
        says.send(Frame::EstablishStream { stream: STREAM, parameters: FramePayload::new(br#"{"code":200}"#.to_vec()) }.encode().unwrap()).unwrap();

        let (mut caller, offer) = Caller::new(&KeyPair::generate(&mut OsRng), Instant::now());
        let net = UdpSocket::bind("127.0.0.1:0").unwrap();
        net.set_read_timeout(Some(Duration::from_millis(3))).unwrap();
        let there = net.local_addr().unwrap();
        caller.rtc.add_local_candidate(Candidate::host(there, "udp").unwrap());
        // The relay tells which way out to take: here none leads out.
        let turn = Struct::new().with(1, Value::Binary(vec![127, 0, 0, 1])).with(3, Value::I32(9));
        let relays = Struct::new().with(1, Value::List(vec![Value::Struct(turn)])).with(3, Value::text("u")).with(4, Value::text("p"));
        let ring = ring().with(10, Value::Struct(Struct::new().with(1, Value::text(offer)))).with(20, Value::Struct(relays));
        says.send(frame(&from_server(kind::RING, Struct::new().with(8, Value::Struct(ring))))).unwrap();
        until(&live, News::Rings { video: false });
        let way = Value::Struct(Struct::new().with(1, Value::text(format!("candidate:1 1 udp 2113937151 127.0.0.1 {} typ host", there.port()))));
        let ways = Struct::new().with(6, Value::Struct(Struct::new().with(1, Value::List(vec![way]))));
        says.send(frame(&from_server(kind::CANDIDATE, ways))).unwrap();
        live.answer();
        let join = requests(&told, kind::JOIN);
        caller.answered(join.body.inner(1).unwrap().inner(14).unwrap().text(1).unwrap());
        let line = requests(&told, kind::CANDIDATE);
        let line = line.body.inner(6).unwrap().each(1).to_vec();
        let Value::Struct(line) = &line[0] else { panic!("a way") };
        assert_eq!(line.text(3), Some(&*caller.sound.to_string()));
        caller.rtc.add_remote_candidate(Candidate::from_sdp_string(line.text(1).unwrap()).unwrap());

        // Both talk for a second and a half, each a little.
        let start = Instant::now();
        let (mut said, mut buffer, mut loud) = (0u64, [0; 2048], false);
        let mut encoder = Said::new().unwrap();
        let wave = |at: u64| ((at as f64 * 0.02 * (1.0 + 0.2 * (at as f64 * 0.0003).sin())).sin() * 9000.0) as i16;
        while start.elapsed() < Duration::from_millis(1500) {
            while let Ok(output) = caller.rtc.poll_output() {
                match output {
                    Output::Timeout(_) => break,
                    Output::Transmit(send) if send.source == there => drop(net.send_to(&send.contents, send.destination)),
                    Output::Event(Event::MediaData(data)) => caller.heard.push(data.data.to_vec()),
                    _ => {}
                }
            }
            let now = Instant::now();
            match net.recv_from(&mut buffer) {
                Ok((length, source)) => {
                    let receive = Receive { proto: Protocol::Udp, source, destination: there, contents: buffer[..length].try_into().unwrap() };
                    caller.rtc.handle_input(str0m::Input::Receive(now, receive)).unwrap();
                }
                Err(_) => caller.rtc.handle_input(str0m::Input::Timeout(now)).unwrap(),
            }
            while start.elapsed().as_millis() as u64 * 48 > said {
                let mut samples: Vec<i16> = (said..said + PIECE as u64).map(wave).collect();
                live.said(&mut samples);
                if caller.rtc.is_connected() {
                    encoder.take(&samples, |at, _, piece| caller.say(piece, at, now));
                }
                let mut out = [0; PIECE];
                live.play(&mut out);
                loud |= out.iter().any(|sample| sample.abs() > 3000);
                said += PIECE as u64;
            }
        }
        until(&live, News::Talking);
        assert!(loud, "the caller is heard");
        assert!(caller.heard.len() > 30, "{} pieces were heard by the caller", caller.heard.len());

        live.leave();
        until(&live, News::Over(End::Left));
        requests(&told, kind::HANG_UP);
    }

    #[test]
    fn a_server_that_cannot_be_reached_ends_it() {
        let (says, server) = channel();
        drop(says);
        let (tell, _told) = channel();
        let mut server = Some(Server { says: server, told: tell });
        let live = Live::with(Session::new(me(), CALLER.into()), None, move |_| server.take().map(|server| Box::new(server) as Box<dyn Transport>)).unwrap();
        until(&live, News::Over(End::Failed));
    }
}
