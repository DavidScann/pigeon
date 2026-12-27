//! The core: one JSON question, one JSON answer. The questions are listed in `app_bridge.rs` of
//! `messenger-android` and, for everything about a chat, in its `web_connector/app.rs`.

use futures::channel::oneshot;
pub use messenger_app::read::{Answer, Read};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
};

/// Answers on the caller's thread. Some questions wait for the network: never call it on the window's.
pub fn ask(question: &Value) -> Answer {
    let answer = messenger_android::app_bridge::answer(question.to_string().as_bytes());
    let value: Value = serde_json::from_str(&answer).map_err(|_| "answer".to_owned())?;
    if value.flag("ok") { Ok(value) } else { Err(value.text("error").to_owned()) }
}

/// Lets a few through at a time, so that a chat full of photos does not open fifty connections.
struct Gate {
    free: Mutex<usize>,
    freed: Condvar,
}

impl Gate {
    fn pass<T>(&self, work: impl FnOnce() -> T) -> T {
        let mut free = self.free.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while *free == 0 { free = self.freed.wait(free).unwrap_or_else(|poisoned| poisoned.into_inner()); }
        *free -= 1;
        drop(free);
        let out = work();
        *self.free.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) += 1;
        self.freed.notify_one();
        out
    }
}

static DOWNLOADS: Gate = Gate { free: Mutex::new(6), freed: Condvar::new() };

/// Runs work that waits, on a thread of its own. The window's own pool stays free for reading chats.
pub fn aside<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (done, result) = oneshot::channel();
    std::thread::spawn(move || { let _ = done.send(work()); });
    result
}

/// The same for downloads, a few at a time.
pub fn download<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    aside(move || DOWNLOADS.pass(work))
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
