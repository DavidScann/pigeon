//! What to do about a call that rings, worked out from what the core says of it each time. The rules are those of the
//! Android app: a call is missed when it ends with nobody having answered or declined it, here or elsewhere; one that is
//! offered again rings once; one that is offered after its end does not ring.

use crate::read::Read;
use serde_json::Value;
use std::collections::VecDeque;

const SEEN: usize = 16;
/// An end that is older says nothing about now.
const FRESH_MS: i64 = 10_000;

/// A call that rings.
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub token: String,
    /// Until when, as Unix milliseconds.
    pub until: i64,
    pub video: bool,
    /// The chat with the caller, once that is known.
    pub thread: Option<String>,
}

/// What is to be done now. All of it can be at once: one call ends, the next begins.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    /// This one rings no more.
    pub over: Option<String>,
    /// This one rings, or its chat is known now.
    pub ring: Option<Ring>,
    pub missed: Option<Ring>,
}

#[derive(Default)]
pub struct Rings {
    current: Option<Ring>,
    /// The person answered or declined it here.
    handled: bool,
    seen: VecDeque<String>,
}

impl Rings {
    /// Takes the part of the status that is about encrypted chats.
    pub fn hear(&mut self, sealed: &Value, now_ms: i64) -> Step {
        let mut step = Step::default();
        let online = sealed.text("phase") == "online";
        let ended = sealed.words("last_call_token");
        let is_over = |token: &str| ended.as_deref() == Some(token);
        let offered = sealed.words("call_token").filter(|_| sealed.number("call_until_ms") > now_ms);
        if let Some(current) = &self.current && now_ms < current.until && !is_over(&current.token) {
            // Without a connection nothing is known of it, so it rings for as long as it may.
            if !online { return step; }
            if offered.as_ref().is_some_and(|token| *token != current.token && self.seen.contains(token)) { return step; }
        }
        let offered = offered.filter(|token| !is_over(token));
        if let Some(last) = self.current.take_if(|current| offered.as_ref() != Some(&current.token)) {
            step.over = Some(last.token.clone());
            if !self.handled && !(is_over(&last.token) && sealed.flag("last_call_answered")) { step.missed = Some(last); }
        }
        // It rang and ended between two looks.
        let at = sealed.number("last_call_at_ms");
        if let Some(token) = ended.filter(|token| !self.seen.contains(token)) && at > 0 && (0..=FRESH_MS).contains(&(now_ms - at)) {
            self.remember(&token);
            if !sealed.flag("last_call_answered") && step.missed.is_none() {
                step.missed = Some(Ring { token, until: at, video: sealed.flag("last_video_call"), thread: None });
            }
        }
        let Some(token) = offered else { return step };
        let thread = sealed.words("call_thread");
        match &mut self.current {
            None if !self.seen.contains(&token) => {
                self.remember(&token);
                let ring = Ring { token, until: sealed.number("call_until_ms"), video: sealed.flag("video_call"), thread };
                (self.current, self.handled) = (Some(ring.clone()), false);
                step.ring = Some(ring);
            }
            Some(current) if current.thread.is_none() && thread.is_some() => {
                current.thread = thread;
                if !self.handled { step.ring = Some(current.clone()); }
            }
            _ => {}
        }
        step
    }

    /// The person answered or declined this call here, so it is not missed.
    pub fn handled(&mut self, token: &str) {
        if self.current.as_ref().is_some_and(|current| current.token == token) { self.handled = true; }
    }

    /// Whether this one still rings, and nobody did anything about it here.
    pub fn rings(&self, token: &str) -> bool { !self.handled && self.current.as_ref().is_some_and(|current| current.token == token) }

    fn remember(&mut self, token: &str) {
        self.seen.push_back(token.to_owned());
        if self.seen.len() > SEEN { self.seen.pop_front(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_000_000;

    fn ringing(token: &str, thread: Option<&str>) -> Value {
        json!({ "phase": "online", "call_token": token, "call_until_ms": NOW + 45_000, "video_call": true, "call_thread": thread })
    }
    fn quiet() -> Value { json!({ "phase": "online" }) }
    fn ended(token: &str, answered: bool) -> Value {
        json!({ "phase": "online", "last_call_token": token, "last_call_answered": answered, "last_call_at_ms": NOW, "last_video_call": false })
    }

    #[test]
    fn a_call_rings_once_and_again_when_its_chat_is_known() {
        let mut rings = Rings::default();
        assert_eq!(rings.hear(&quiet(), NOW), Step::default());
        let ring = rings.hear(&ringing("a", None), NOW).ring.unwrap();
        assert_eq!((ring.token.as_str(), ring.video, ring.thread), ("a", true, None));
        assert_eq!(rings.hear(&ringing("a", None), NOW), Step::default());
        assert_eq!(rings.hear(&ringing("a", Some("7")), NOW).ring.unwrap().thread.as_deref(), Some("7"));
        assert_eq!(rings.hear(&ringing("a", Some("7")), NOW), Step::default());
    }

    #[test]
    fn it_is_missed_only_when_nobody_did_anything() {
        for (end, handled, missed) in [(ended("a", false), false, true), (ended("a", true), false, false), (ended("a", false), true, false), (quiet(), false, true)] {
            let mut rings = Rings::default();
            rings.hear(&ringing("a", Some("7")), NOW);
            if handled { rings.handled("a"); }
            assert_eq!((rings.rings("a"), rings.rings("b")), (!handled, false));
            let step = rings.hear(&end, NOW + 1);
            assert_eq!((step.over.as_deref(), step.missed.is_some(), step.ring), (Some("a"), missed, None), "{end} {handled}");
            assert_eq!(rings.hear(&end, NOW + 2), Step::default(), "said once");
            assert_eq!(rings.hear(&ringing("a", Some("7")), NOW + 3), Step::default(), "a late offer does not ring");
        }
    }

    #[test]
    fn it_goes_on_without_a_connection_until_its_time_is_over() {
        let mut rings = Rings::default();
        rings.hear(&ringing("a", Some("7")), NOW);
        let away = json!({ "phase": "connecting" });
        assert_eq!(rings.hear(&away, NOW + 1_000), Step::default());
        assert!(rings.hear(&away, NOW + 45_000).missed.is_some());
    }

    #[test]
    fn an_ordinary_group_rings_without_the_connection_of_encrypted_chats() {
        let mut rings = Rings::default();
        let mut away = ringing("a", Some("7"));
        away["phase"] = "connecting".into();
        assert_eq!(rings.hear(&away, NOW).ring.unwrap().thread.as_deref(), Some("7"));
        assert_eq!(rings.hear(&away, NOW + 1_000), Step::default());
        let mut over = ended("a", false);
        over["phase"] = "connecting".into();
        assert!(rings.hear(&over, NOW + 2_000).missed.is_some());
    }

    #[test]
    fn a_call_between_two_looks_is_missed_and_an_old_one_is_not() {
        assert_eq!(Rings::default().hear(&ended("a", false), NOW + 500).missed.unwrap().token, "a");
        assert_eq!(Rings::default().hear(&ended("a", true), NOW + 500), Step::default());
        assert_eq!(Rings::default().hear(&ended("a", false), NOW + 11_000), Step::default());
    }

    #[test]
    fn the_next_call_rings_as_the_one_before_ends() {
        let mut rings = Rings::default();
        rings.hear(&ringing("a", Some("7")), NOW);
        let step = rings.hear(&ringing("b", Some("8")), NOW + 1);
        assert_eq!((step.over.as_deref(), step.ring.unwrap().token.as_str(), step.missed.unwrap().token.as_str()), (Some("a"), "b", "a"));
        assert_eq!(rings.hear(&ringing("a", Some("7")), NOW + 2), Step::default(), "the older one does not take its place again");
    }
}
