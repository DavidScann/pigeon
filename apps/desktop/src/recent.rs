//! Brings the newest messages of the chats one is likely to open next, so that they are there at once and
//! also without a connection. One chat after another, as a person opening them would.

use crate::{core::{Core, List, read_list}, engine::{self, Answer, Place, Read}, when::now_ms};
use gpui::{AsyncApp, Context, WeakEntity};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

/// How many chats are looked after, the newest first.
const CHATS: usize = 20;
/// A chat with this many messages saved is left alone.
const ENOUGH: usize = 20;

/// What the filling needs of the core.
trait Source {
    /// How many of a chat's messages are saved, up to [`ENOUGH`], and when the oldest of those was sent.
    fn saved(&self, thread: &str) -> (usize, i64);
    fn ask(&self, thread: &str, what: Value) -> Answer;
    fn wait(&self, time: Duration);
}

impl Source for Place {
    fn saved(&self, thread: &str) -> (usize, i64) {
        let page = self.inbox("messages", json!({ "thread": thread, "limit": ENOUGH })).unwrap_or_default();
        let rows = page.rows("rows");
        (rows.len(), rows.last().map_or_else(now_ms, |row| Some(row.number("at")).filter(|at| *at > 0).unwrap_or_else(now_ms)))
    }
    fn ask(&self, thread: &str, what: Value) -> Answer { self.chat(thread, what) }
    fn wait(&self, time: Duration) { std::thread::sleep(time); }
}

/// Fills up these chats and names those that hold nothing older. Ends early when the connection does.
fn fill(source: &impl Source, chats: &[String]) -> Vec<String> {
    let mut whole = Vec::new();
    'chats: for chat in chats {
        for _ in 0..3 {
            let (count, oldest) = source.saved(chat);
            if count >= ENOUGH { break; }
            let mut state = match source.ask(chat, json!({ "older": { "shown_ms": oldest } })) {
                Ok(answer) => answer.number("state"),
                Err(why) if why == "no_session" => break 'chats,
                Err(_) => break,
            };
            for _ in 0..30 {
                if state != 1 { break; }
                source.wait(Duration::from_millis(400));
                state = source.ask(chat, json!({ "older_state": {} })).map_or(4, |answer| answer.number("state"));
            }
            if state == 3 { whole.push(chat.clone()); }
            // Loaded, or it was saved already: there may be still too few of them.
            if !matches!(state, 2 | 5) || source.saved(chat).0 == count { break; }
        }
        source.wait(Duration::from_millis(250));
    }
    whole
}

impl Core {
    /// Once for each connection, and again when the older encrypted messages can be read.
    pub fn sync_recent(&mut self, cx: &mut Context<Self>) {
        if self.demo || self.syncing || !self.online() { return; }
        self.syncing = true;
        let (sealed, whole) = (self.restore.stage == 3 && self.sealed == "online", self.keep.saved.whole.clone());
        let place = self.place.clone();
        let filled = engine::aside(move || {
            let chats: Vec<String> = read_list(&place, List::Chats, None, CHATS).map(|found| found.0).unwrap_or_default().into_iter().take(CHATS)
                .filter(|chat| (sealed || !chat.encrypted) && !whole.contains(&chat.id)).map(|chat| chat.id).collect();
            fill(&place, &chats)
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let filled = filled.await.unwrap_or_default();
            let _ = this.update(cx, |core, cx| {
                core.syncing = false;
                if !filled.is_empty() { core.keep.change(|saved| { saved.whole = saved.whole.iter().cloned().chain(filled).collect::<BTreeSet<_>>(); }); }
                // The encrypted chats became readable while the others were filled.
                if !sealed && core.restore.stage == 3 && core.sealed == "online" { core.sync_recent(cx); }
            });
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, collections::HashMap};

    /// Chats by name: how many messages are here, and how many more each question brings.
    struct Made { chats: RefCell<HashMap<&'static str, (usize, Vec<usize>)>>, asked: RefCell<Vec<String>> }

    impl Source for Made {
        fn saved(&self, thread: &str) -> (usize, i64) { (self.chats.borrow()[thread].0, 5) }
        fn ask(&self, thread: &str, what: Value) -> Answer {
            if what.get("older").is_none() { return Ok(json!({ "state": 2 })); }
            self.asked.borrow_mut().push(thread.to_owned());
            if thread == "gone" { return Err("no_session".into()); }
            let mut chats = self.chats.borrow_mut();
            let chat = chats.get_mut(thread).unwrap();
            if chat.1.is_empty() { return Ok(json!({ "state": 3 })); }
            chat.0 += chat.1.remove(0);
            Ok(json!({ "state": 1 }))
        }
        fn wait(&self, _: Duration) {}
    }

    #[test]
    fn chats_are_filled_until_they_hold_enough_or_all() {
        let chats = [("full", (20, vec![9])), ("few", (1, vec![10, 10, 10])), ("short", (2, vec![3])), ("stuck", (4, vec![0, 0])), ("gone", (0, vec![])), ("after", (0, vec![5]))];
        let made = Made { chats: RefCell::new(chats.into()), asked: RefCell::default() };
        assert_eq!(fill(&made, &["full", "few", "short", "stuck", "gone", "after"].map(str::to_owned)), ["short"]);
        assert_eq!(*made.asked.borrow(), ["few", "few", "short", "short", "stuck", "gone"]);
    }
}
