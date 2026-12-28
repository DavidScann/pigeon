//! Ends a wait on a socket early, so that something queued on another thread leaves at once instead
//! of at the next timeout. Waiting costs nothing: it is one `poll` on the socket and a pipe.

use std::{
    io::{Read, Write},
    net::TcpStream,
    sync::Arc,
    time::{Duration, Instant},
};

use rustix::event::{PollFd, PollFlags, Timespec, poll};

/// The two ends that a wake goes through.
#[cfg(unix)]
type End = std::os::unix::net::UnixStream;
#[cfg(windows)]
type End = TcpStream;

#[cfg(unix)]
fn ends() -> std::io::Result<(End, End)> { End::pair() }

/// Windows can only wait on network sockets, so the two ends meet over the computer's own loopback.
#[cfg(windows)]
fn ends() -> std::io::Result<(End, End)> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")?;
    let near = End::connect(listener.local_addr()?)?;
    let (far, from) = listener.accept()?;
    // Another program of this computer could have come first.
    if from != near.local_addr()? { return Err(std::io::ErrorKind::ConnectionAborted.into()); }
    near.set_nodelay(true)?;
    Ok((near, far))
}

/// A cheap handle that any thread may wake. A wake that comes before the wait ends that wait too.
#[derive(Clone, Debug, Default)]
pub struct Waker(Option<Arc<(End, End)>>);

impl Waker {
    /// Without file handles to spare this one never wakes, and waits end by their timeout as before.
    pub fn new() -> Self {
        Self(ends().ok().and_then(|(near, far)| {
            near.set_nonblocking(true).ok()?;
            far.set_nonblocking(true).ok()?;
            Some(Arc::new((near, far)))
        }))
    }

    pub fn wake(&self) {
        // A full pipe is already awake.
        if let Some(ends) = &self.0 { let _ = (&ends.0).write(&[1]); }
    }

    /// Takes every wake so far. True when there was one.
    fn taken(&self) -> bool {
        let Some(ends) = &self.0 else { return false };
        let mut woken = false;
        let mut bytes = [0; 64];
        while (&ends.1).read(&mut bytes).is_ok_and(|read| read > 0) { woken = true; }
        woken
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wait { Readable, Woken, TimedOut }

/// Waits until the socket has something, the waker is woken or the time is up. The caller must
/// first have read everything its own TLS and websocket layers hold.
pub fn wait(tcp: &TcpStream, waker: &Waker, until: Instant) -> std::io::Result<Wait> {
    loop {
        if waker.taken() { return Ok(Wait::Woken); }
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() { return Ok(Wait::TimedOut); }
        let left = Timespec { tv_sec: left.as_secs() as i64, tv_nsec: left.subsec_nanos() as _ };
        let result = match &waker.0 {
            Some(ends) => {
                let mut fds = [PollFd::new(tcp, PollFlags::IN), PollFd::new(&ends.1, PollFlags::IN)];
                poll(&mut fds, Some(&left)).map(|_| !fds[0].revents().is_empty())
            }
            None => {
                let mut fds = [PollFd::new(tcp, PollFlags::IN)];
                poll(&mut fds, Some(&left)).map(|_| !fds[0].revents().is_empty())
            }
        };
        match result {
            Ok(true) => return Ok(Wait::Readable),
            Ok(false) | Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
}

/// How long one read may block while asking whether anything is there. The kernel rounds it up.
pub const GLANCE: Duration = Duration::from_millis(1);

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let near = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (near, listener.accept().unwrap().0)
    }

    #[test]
    fn a_wait_ends_by_data_wake_or_time() {
        let (near, mut far) = pair();
        let waker = Waker::new();
        let soon = || Instant::now() + Duration::from_millis(20);
        assert_eq!(wait(&near, &waker, soon()).unwrap(), Wait::TimedOut);
        // A wake before the wait counts, once, however often it was asked for.
        waker.wake();
        waker.wake();
        assert_eq!(wait(&near, &waker, soon()).unwrap(), Wait::Woken);
        assert_eq!(wait(&near, &waker, soon()).unwrap(), Wait::TimedOut);
        let other = waker.clone();
        let started = Instant::now();
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(30));
            other.wake();
        });
        assert_eq!(wait(&near, &waker, started + Duration::from_secs(20)).unwrap(), Wait::Woken);
        assert!(started.elapsed() < Duration::from_secs(10));
        thread.join().unwrap();
        far.write_all(b"x").unwrap();
        assert_eq!(wait(&near, &waker, Instant::now() + Duration::from_secs(20)).unwrap(), Wait::Readable);
        assert_eq!(wait(&near, &Waker::default(), soon()).unwrap(), Wait::Readable);
    }
}
