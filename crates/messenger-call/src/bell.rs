//! Hears when a group calls. Encrypted chats tell of their calls themselves, but an ordinary group only rings on the
//! socket of calls, so one stays open for that. The call itself goes on in [`crate::live`], with a socket of its own.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, Thread},
    time::{Duration, Instant},
};

use messenger_protocol::{
    connector::{Transport, TransportError, wake::Waker},
    gateway::{connect::{Disposition, classify_close}, ids::new_uuid_v4},
};
use rand::{RngCore, rngs::OsRng};

use crate::{
    live::{Out, STEADY, connect, on_line},
    message::{Event, Leave, Message, Over, Ring, Side},
};

/// How long is waited before the socket is opened again, at first and at the longest.
const AGAIN: (Duration, Duration) = (Duration::from_secs(1), Duration::from_secs(60));
/// The server answers every ping. Where nothing at all came for so long, the network is another one.
const SILENT: Duration = Duration::from_secs(40);
/// How long a group rings at most. That it stopped is not always heard: the socket may just be another one.
pub const RINGS: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rung {
    /// The group calls. `call` is another number for every time it rings. Said again when it is rung anew meanwhile.
    Rings { call: u64, group: String, video: bool },
    /// It rings no more. `answered` is whether another device of the account did something about it.
    Over { call: u64, answered: bool },
}

/// What rings now, and what is to be said of it. No I/O.
#[derive(Default)]
struct Ears {
    rings: Option<Rings>,
}

struct Rings {
    call: u64,
    ring: Ring,
    side: Side,
    until: Instant,
    /// The person went into it here.
    taken: bool,
}

fn number(ring: &Ring) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&ring.room, &ring.transaction).hash(&mut hasher);
    hasher.finish()
}

impl Ears {
    fn hear(&mut self, message: &Message, now: Instant, rng: &mut impl RngCore) -> (Option<Message>, Option<Rung>) {
        if let Some((ring, group)) = Ring::read(message).and_then(|ring| ring.thread.clone().map(|group| (ring, group))) {
            let mut side = Side::of(&ring, rng);
            let said = side.received(message);
            // The server says it again until it knows that this was heard.
            let last = self.rings.as_ref().filter(|last| last.ring.room == ring.room);
            if last.is_some_and(|last| last.ring.transaction == ring.transaction) {
                return (Some(said), None);
            }
            let same = last.filter(|last| !last.taken && now < last.until).map(|last| last.call);
            let (call, video) = (same.unwrap_or_else(|| number(&ring)), ring.video);
            self.rings = Some(Rings { call, ring, side, until: now + RINGS, taken: false });
            return (Some(said), Some(Rung::Rings { call, group, video }));
        }
        // The rest is about calls that others here take care of.
        let Some(rings) = self.rings.as_mut().filter(|rings| rings.ring.room == message.room()) else { return (None, None) };
        let said = message.is_request().then(|| rings.side.received(message));
        let Event::Over(why) = Event::of(message) else { return (said, None) };
        let call = rings.call;
        self.rings = None;
        (said, Some(Rung::Over { call, answered: why == Over::Elsewhere }))
    }

    fn decline(&mut self, call: u64, rng: &mut impl RngCore) -> Option<Message> {
        let mut rings = self.rings.take_if(|rings| rings.call == call)?;
        Some(rings.side.leave(Leave::Declined, rng))
    }

    fn take(&mut self, call: u64) {
        if let Some(rings) = self.rings.as_mut().filter(|rings| rings.call == call) {
            rings.taken = true;
        }
    }
}

/// Listens for as long as this is kept.
pub struct Bell {
    ears: Arc<Mutex<Ears>>,
    out: Out,
    over: Arc<AtomicBool>,
    thread: Thread,
}

impl Bell {
    /// `cookies` are the session's. `tell` is called on the thread that listens.
    pub fn listen(cookies: &str, account: &str, tell: impl FnMut(Rung) + Send + 'static) -> Option<Self> {
        let (account, cookies) = (account.to_owned(), zeroize::Zeroizing::new(cookies.to_owned()));
        let device = new_uuid_v4(&mut OsRng);
        Self::with(tell, move |waker| {
            let mut socket = connect(&account, &device, &cookies)?;
            socket.wake_with(waker.clone());
            Ok(Box::new(socket))
        })
    }

    fn with(
        mut tell: impl FnMut(Rung) + Send + 'static,
        mut open: impl FnMut(&Waker) -> Result<Box<dyn Transport>, TransportError> + Send + 'static,
    ) -> Option<Self> {
        let (ears, out, over): (Arc<Mutex<Ears>>, _, Arc<AtomicBool>) = (Arc::default(), Out::new(), Arc::default());
        let (hears, says, ends) = (Arc::clone(&ears), out.clone(), Arc::clone(&over));
        let run = move || {
            let mut heard = |message: Message| {
                let (said, rung) = hears.lock().unwrap_or_else(PoisonError::into_inner).hear(&message, Instant::now(), &mut OsRng);
                said.into_iter().for_each(|said| says.say(said));
                rung.into_iter().for_each(&mut tell);
            };
            let mut wait = AGAIN.0;
            while !ends.load(Ordering::Relaxed) {
                let since = Instant::now();
                let gone = match open(&says.waker) {
                    Ok(mut socket) => match on_line(&mut *socket, &says, &mut heard, &ends, Some(SILENT)) {
                        Ok(()) => return socket.close(),
                        Err(gone) => gone,
                    },
                    Err(gone) => gone,
                };
                // The session has ended: asking again only looks like a break-in.
                if matches!(gone, TransportError::Closed { code } if classify_close(code) == Disposition::Permanent) {
                    return;
                }
                wait = if since.elapsed() > STEADY { AGAIN.0 } else { (wait * 2).min(AGAIN.1) };
                let until = Instant::now() + wait;
                while !ends.load(Ordering::Relaxed) && Instant::now() < until {
                    thread::park_timeout(until.saturating_duration_since(Instant::now()));
                }
            }
        };
        let thread = thread::Builder::new().name("call-bell".into()).spawn(run).ok()?.thread().clone();
        Some(Self { ears, out, over, thread })
    }

    /// The person went into this call here. When they are rung for it once more, that is another time.
    pub fn take(&self, call: u64) {
        self.ears.lock().unwrap_or_else(PoisonError::into_inner).take(call);
    }

    /// The person does not want this call. The one who calls is told, and their other devices are quiet.
    pub fn decline(&self, call: u64) {
        let said = self.ears.lock().unwrap_or_else(PoisonError::into_inner).decline(call, &mut OsRng);
        if let Some(said) = said {
            self.out.say(said);
            self.out.waker.wake();
        }
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        self.over.store(true, Ordering::Relaxed);
        self.out.waker.wake();
        self.thread.unpark();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        message::{head, kind, tests::{from_server, ring}},
        thrift::{Struct, Value},
    };

    fn group_rings(time: &str) -> Message {
        let chat = Struct::new().with(1, Value::text("900"));
        let ring = ring().with(2, Value::Set(vec![Value::text("10"), Value::text("30")])).with(4, Value::I32(3)).with(15, Value::I32(1)).with(24, Value::Struct(chat));
        let mut rings = from_server(kind::RING, Struct::new().with(8, Value::Struct(ring)));
        rings.header = rings.header.with(head::TRANSACTION, Value::text(time));
        rings
    }

    fn over(reason: i32) -> Message {
        from_server(kind::DISMISS, Struct::new().with(10, Value::Struct(Struct::new().with(1, Value::I32(reason)))))
    }

    #[test]
    fn a_group_rings_once_until_it_is_over() {
        let mut ears = Ears::default();
        let (said, rung) = ears.hear(&group_rings("77"), Instant::now(), &mut OsRng);
        let Some(Rung::Rings { call, group, video: true }) = rung else { panic!("it rings: {rung:?}") };
        assert_eq!((&*group, said.unwrap().body.inner(9).unwrap().number(2)), ("900", Some(0)), "the caller hears that it rings here");
        let (said, rung) = ears.hear(&group_rings("77"), Instant::now(), &mut OsRng);
        assert!(said.is_some() && rung.is_none(), "said again");
        let (said, rung) = ears.hear(&over(1), Instant::now(), &mut OsRng);
        assert!(said.is_some() && rung == Some(Rung::Over { call, answered: true }));
        assert!(ears.hear(&over(1), Instant::now(), &mut OsRng) == (None, None) && ears.decline(call, &mut OsRng).is_none());
        ears.hear(&group_rings("77"), Instant::now(), &mut OsRng);
        assert_eq!(ears.hear(&over(0), Instant::now(), &mut OsRng).1, Some(Rung::Over { call, answered: false }));
    }

    #[test]
    fn a_group_can_ring_again_for_the_same_call() {
        let (mut ears, now) = (Ears::default(), Instant::now());
        let rings = |ears: &mut Ears, time: &str, at| match ears.hear(&group_rings(time), at, &mut OsRng).1 {
            Some(Rung::Rings { call, .. }) => Some(call),
            _ => None,
        };
        let first = rings(&mut ears, "1", now).unwrap();
        assert_eq!(rings(&mut ears, "1", now + RINGS / 2), None);
        assert_eq!(rings(&mut ears, "2", now + RINGS / 2), Some(first), "it goes on ringing");
        // That it stopped was not heard, as while the socket was another one.
        let next = rings(&mut ears, "3", now + RINGS * 2).unwrap();
        assert_ne!(next, first);
        // Who went into it and left is rung once more.
        ears.take(next);
        assert_eq!(rings(&mut ears, "3", now + RINGS * 2), None);
        assert!(rings(&mut ears, "4", now + RINGS * 2).is_some_and(|call| call != next));
    }

    #[test]
    fn a_call_between_two_is_left_to_the_encrypted_chat() {
        let message = from_server(kind::RING, Struct::new().with(8, Value::Struct(ring())));
        assert_eq!(Ears::default().hear(&message, Instant::now(), &mut OsRng), (None, None));
    }

    #[test]
    fn a_declined_group_is_told() {
        let mut ears = Ears::default();
        let Some(Rung::Rings { call, .. }) = ears.hear(&group_rings("77"), Instant::now(), &mut OsRng).1 else { panic!("it rings") };
        assert!(ears.decline(call ^ 1, &mut OsRng).is_none());
        let said = ears.decline(call, &mut OsRng).unwrap();
        assert_eq!((said.kind(), said.room(), said.body.inner(5).unwrap().number(1)), (Some(kind::HANG_UP), "ROOM:5", Some(0)));
    }

    #[test]
    fn it_stops_at_once_when_nobody_listens_any_more() {
        let (tell, opened) = std::sync::mpsc::channel();
        let bell = Bell::with(|_| {}, move |_| {
            let _ = tell.send(());
            Err(TransportError::Handshake)
        }).unwrap();
        opened.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(bell);
        // What it opens with is gone with its thread.
        let since = Instant::now();
        while opened.recv_timeout(Duration::from_secs(5)).is_ok() {}
        assert!(since.elapsed() < Duration::from_secs(1));
    }
}
