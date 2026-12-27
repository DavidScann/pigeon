//! Brings the newest messages of the chats one is likely to open next, so that they are there at once and
//! also without a connection. One chat after another, as a person opening them would.

use crate::read::{Answer, Read};
use serde_json::{Value, json};
use std::time::Duration;

/// A chat with this many messages saved is left alone.
pub const ENOUGH: usize = 20;

/// What the filling needs of the core.
pub trait Source {
    /// How many of a chat's messages are saved, up to [`ENOUGH`], and when the oldest of those was sent.
    fn saved(&self, thread: &str) -> (usize, i64);
    fn ask(&self, thread: &str, what: Value) -> Answer;
    fn wait(&self, time: Duration);
}

/// Fills up these chats and names those that hold nothing older. Ends early when the connection does.
pub fn fill(source: &impl Source, chats: &[String]) -> Vec<String> {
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
