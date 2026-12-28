//! The core: one JSON question, one JSON answer. The questions are listed in `app_bridge.rs` of
//! `messenger-android` and, for everything about a chat, in its `web_connector/app.rs`.

use futures::channel::oneshot;
pub use messenger_app::read::{Answer, Read};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

/// Answers on the caller's thread. Some questions wait for the network: never call it on the window's.
pub fn ask(question: &Value) -> Answer {
    let answer = messenger_android::app_bridge::answer(question.to_string().as_bytes());
    let value: Value = serde_json::from_str(&answer).map_err(|_| "answer".to_owned())?;
    if value.flag("ok") { Ok(value) } else { Err(value.text("error").to_owned()) }
}

type Work = Box<dyn FnOnce() + Send>;

/// Does a few things at a time, so that a chat full of photos does not open fifty connections. Its threads come
/// when there is work, and go when there has been none for a while.
struct Few { most: usize, rests: Duration, state: Mutex<Line>, came: Condvar }

struct Line { waiting: VecDeque<Work>, threads: usize, idle: usize }

impl Few {
    const fn new(most: usize, rests: Duration) -> Self {
        Self { most, rests, state: Mutex::new(Line { waiting: VecDeque::new(), threads: 0, idle: 0 }), came: Condvar::new() }
    }

    fn line(&self) -> MutexGuard<'_, Line> { self.state.lock().unwrap_or_else(PoisonError::into_inner) }

    fn add(&'static self, work: Work) {
        let mut line = self.line();
        line.waiting.push_back(work);
        if line.waiting.len() > line.idle && line.threads < self.most {
            line.threads += 1;
            std::thread::spawn(|| self.serve());
        }
        drop(line);
        self.came.notify_one();
    }

    fn serve(&self) {
        let mut line = self.line();
        loop {
            while let Some(work) = line.waiting.pop_front() {
                drop(line);
                // Whoever waits for the answer sees that there is none. The next one gets its turn all the same.
                let _ = catch_unwind(AssertUnwindSafe(work));
                line = self.line();
            }
            line.idle += 1;
            let (back, rested) = self.came.wait_timeout_while(line, self.rests, |line| line.waiting.is_empty()).unwrap_or_else(PoisonError::into_inner);
            line = back;
            line.idle -= 1;
            if rested.timed_out() && line.waiting.is_empty() { line.threads -= 1; return; }
        }
    }
}

static DOWNLOADS: Few = Few::new(6, Duration::from_secs(10));

/// Runs work that waits, on a thread of its own. The window's own pool stays free for reading chats.
pub fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (done, result) = oneshot::channel();
    std::thread::spawn(move || { let _ = done.send(work()); });
    result
}

/// The same for downloads, a few at a time.
pub fn download<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (done, result) = oneshot::channel();
    DOWNLOADS.add(Box::new(move || { let _ = done.send(work()); }));
    result
}

/// Whose inbox questions are about, to be taken along to any thread.
#[derive(Clone, Default)]
pub struct Place {
    pub session: u64,
    pub inbox: Arc<PathBuf>,
    pub account: Arc<str>,
}

impl Place {
    /// One question about a chat, the people, the files or the settings.
    pub fn chat(&self, thread: &str, ask_for: Value) -> Answer {
        ask(&json!({ "op": "chat", "session": self.session, "inbox": *self.inbox, "account": &*self.account, "thread": thread, "ask": ask_for }))
    }

    /// Any other question about this inbox.
    pub fn inbox(&self, op: &str, mut fields: Value) -> Answer {
        fields["op"] = op.into();
        fields["inbox"] = json!(*self.inbox);
        fields["account"] = (&*self.account).into();
        ask(&fields)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{atomic::{AtomicUsize, Ordering::SeqCst}, mpsc};

    #[test]
    fn a_few_threads_do_all_the_work_and_then_go() {
        static FEW: Few = Few::new(3, Duration::from_millis(50));
        static AT_ONCE: AtomicUsize = AtomicUsize::new(0);
        static MOST: AtomicUsize = AtomicUsize::new(0);
        let (tell, told) = mpsc::channel();
        for round in 0..2 {
            for at in 0..20 {
                let tell = tell.clone();
                FEW.add(Box::new(move || {
                    MOST.fetch_max(AT_ONCE.fetch_add(1, SeqCst) + 1, SeqCst);
                    std::thread::sleep(Duration::from_millis(3));
                    AT_ONCE.fetch_sub(1, SeqCst);
                    let _ = tell.send(at);
                    if at == 4 { std::panic::resume_unwind(Box::new("this one fell over")); }
                }));
            }
            let mut done: Vec<_> = (0..20).map(|_| told.recv_timeout(Duration::from_secs(10)).unwrap()).collect();
            done.sort_unstable();
            assert_eq!((done, MOST.load(SeqCst)), ((0..20).collect(), 3), "round {round}");
            let began = std::time::Instant::now();
            while FEW.line().threads > 0 { assert!(began.elapsed() < Duration::from_secs(10)); std::thread::sleep(Duration::from_millis(5)); }
        }
    }
}
