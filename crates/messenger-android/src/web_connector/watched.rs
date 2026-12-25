//! A value that another thread can wait on: whoever writes it wakes the waiter when the lock is let
//! go. This is how the app hears of a message at once instead of by looking every so often.

use std::{
    ops::{Deref, DerefMut},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// What [`super::lock`] takes.
pub(crate) trait Lock {
    type Guard<'a> where Self: 'a;
    fn hold(&self) -> Self::Guard<'_>;
}

impl<T> Lock for Mutex<T> {
    type Guard<'a> = MutexGuard<'a, T> where Self: 'a;
    fn hold(&self) -> MutexGuard<'_, T> { self.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) }
}

impl<T> Lock for Arc<Mutex<T>> {
    type Guard<'a> = MutexGuard<'a, T> where Self: 'a;
    fn hold(&self) -> MutexGuard<'_, T> { (**self).hold() }
}

pub(crate) struct Watched<T> {
    /// The value, and how often it was written.
    held: Mutex<(T, u64)>,
    written: Condvar,
}

/// Reading through it leaves waiters asleep; only a mutable use counts as a write.
pub(crate) struct WatchedGuard<'a, T> {
    held: Option<MutexGuard<'a, (T, u64)>>,
    wrote: bool,
    written: &'a Condvar,
}

impl<T> Watched<T> {
    pub(crate) fn new(value: T) -> Self { Self { held: Mutex::new((value, 0)), written: Condvar::new() } }

    /// Wakes a waiter although nothing was written, to look at whatever else it waits for.
    pub(crate) fn ring(&self) {
        // Under the lock, so that a waiter between its look and its sleep is not missed.
        let held = self.held.hold();
        self.written.notify_all();
        drop(held);
    }

    /// The number of writes, once it is not `seen` any more, `timeout` has passed or `over` says so.
    pub(crate) fn wait_past(&self, seen: u64, timeout: Duration, over: impl Fn() -> bool) -> u64 {
        let until = Instant::now() + timeout;
        let mut held = self.held.hold();
        while held.1 == seen && !over() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() { break; }
            held = self.written.wait_timeout(held, left).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
        held.1
    }
}

impl<T> Lock for Watched<T> {
    type Guard<'a> = WatchedGuard<'a, T> where Self: 'a;
    fn hold(&self) -> WatchedGuard<'_, T> {
        WatchedGuard { held: Some(self.held.hold()), wrote: false, written: &self.written }
    }
}

impl<T> Deref for WatchedGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T { &self.held.as_ref().expect("held until dropped").0 }
}

impl<T> DerefMut for WatchedGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        self.wrote = true;
        &mut self.held.as_mut().expect("held until dropped").0
    }
}

impl<T> Drop for WatchedGuard<'_, T> {
    fn drop(&mut self) {
        let Some(mut held) = self.held.take() else { return };
        if !self.wrote { return; }
        held.1 += 1;
        // Let go first: a woken waiter takes the lock at once.
        drop(held);
        self.written.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    const LONG: Duration = Duration::from_secs(20);

    #[test]
    fn a_write_wakes_the_waiter_and_a_read_does_not() {
        let value = Arc::new(Watched::new(0));
        assert_eq!(*value.hold(), 0);
        assert_eq!(value.wait_past(0, Duration::from_millis(20), || false), 0);
        let other = Arc::clone(&value);
        let waiter = std::thread::spawn(move || (other.wait_past(0, LONG, || false), Instant::now()));
        std::thread::sleep(Duration::from_millis(30));
        let wrote = Instant::now();
        *value.hold() = 5;
        let (count, woke) = waiter.join().unwrap();
        assert_eq!(count, 1);
        assert!(woke.duration_since(wrote) < Duration::from_secs(5));
    }

    #[test]
    fn a_write_before_the_wait_is_not_missed() {
        let value = Watched::new(0);
        *value.hold() = 1;
        *value.hold() = 2;
        let started = Instant::now();
        assert_eq!(value.wait_past(0, LONG, || false), 2);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_stop_ends_the_wait() {
        let value = Arc::new(Watched::new(0));
        let over = Arc::new(AtomicBool::new(false));
        let (other, stopped) = (Arc::clone(&value), Arc::clone(&over));
        let waiter = std::thread::spawn(move || { other.wait_past(0, LONG, || stopped.load(Ordering::Acquire)); Instant::now() });
        std::thread::sleep(Duration::from_millis(30));
        over.store(true, Ordering::Release);
        let rang = Instant::now();
        value.ring();
        assert!(waiter.join().unwrap().duration_since(rang) < Duration::from_secs(5));
    }
}
