//! Poll tasks of unencrypted group chats: create one (label 163) and set the account's votes
//! (label 164).
//!
//! **Unverified on a live account.** Labels, queue names and payload keys are wire facts read
//! from one public protocol source. Neither has crossed the wire from this project.

use super::{
    json::{JsonObject, push_string},
    request::RequestError,
    task::Task,
};
use std::fmt;

pub const LABEL_CREATE_POLL: &str = "163";
pub const LABEL_VOTE_POLL: &str = "164";
const CREATE_QUEUE: &str = "poll_creation";
const VOTE_QUEUE: &str = "poll_update";

/// Local caps, not protocol limits.
pub const MIN_POLL_CHOICES: usize = 2;
/// As many as the inbox keeps. The server may take fewer, and then refuses the poll.
pub const MAX_POLL_CHOICES: usize = 100;
pub const MAX_QUESTION_CHARS: usize = 200;
pub const MAX_CHOICE_CHARS: usize = 100;
/// Most options one vote may name. A poll others extended can hold more than a new one.
pub const MAX_SELECTED: usize = 100;

fn clean(text: &str, limit: usize) -> bool {
    !text.is_empty()
        && text.trim() == text
        && text.chars().count() <= limit
        && !text.chars().any(char::is_control)
}

/// A trimmed, short question and 2 to 100 trimmed, short, distinct options.
pub fn valid_poll(question: &str, options: &[String]) -> bool {
    clean(question, MAX_QUESTION_CHARS)
        && (MIN_POLL_CHOICES..=MAX_POLL_CHOICES).contains(&options.len())
        && options
            .iter()
            .enumerate()
            .all(|(index, option)| clean(option, MAX_CHOICE_CHARS) && !options[..index].contains(option))
}

/// Options added to a poll: trimmed, short, distinct, and no more than a new one holds.
pub fn valid_added(added: &[String]) -> bool {
    added.len() <= MAX_POLL_CHOICES
        && added
            .iter()
            .enumerate()
            .all(|(index, option)| clean(option, MAX_CHOICE_CHARS) && !added[..index].contains(option))
}

/// Option texts as a payload carries them: a list of strings, as a new poll sends them. That
/// `added_options` takes the same form is an assumption; this is the one place that says so.
fn text_list(texts: &[String]) -> String {
    let mut list = String::from("[");
    for (index, text) in texts.iter().enumerate() {
        if index > 0 {
            list.push(',');
        }
        push_string(&mut list, text);
    }
    list.push(']');
    list
}

/// Distinct positive option IDs. Empty takes every vote back.
pub fn valid_selection(selected: &[i64]) -> bool {
    selected.len() <= MAX_SELECTED
        && selected
            .iter()
            .enumerate()
            .all(|(index, id)| *id > 0 && !selected[..index].contains(id))
}

pub struct CreatePoll<'a> {
    pub thread_key: i64,
    pub question: &'a str,
    pub options: &'a [String],
}

/// The whole selection, which replaces the old one, and any options to add to the poll.
pub struct VotePoll<'a> {
    pub thread_key: i64,
    pub poll_id: i64,
    pub selected: &'a [i64],
    pub added: &'a [String],
}

impl fmt::Debug for CreatePoll<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatePoll").finish_non_exhaustive()
    }
}

impl fmt::Debug for VotePoll<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VotePoll").finish_non_exhaustive()
    }
}

fn check_thread(key: i64) -> Result<(), RequestError> {
    if key <= 0 {
        return Err(RequestError::InvalidThreadKey);
    }
    Ok(())
}

impl Task for CreatePoll<'_> {
    fn label(&self) -> &'static str {
        LABEL_CREATE_POLL
    }

    fn queue_name(&self) -> String {
        CREATE_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if !valid_poll(self.question, self.options) {
            return Err(RequestError::InvalidField("poll"));
        }
        Ok(JsonObject::new()
            .string("question_text", self.question)
            .int("thread_key", self.thread_key)
            .raw("options", &text_list(self.options))
            .int("sync_group", 1)
            .finish())
    }
}

impl Task for VotePoll<'_> {
    fn label(&self) -> &'static str {
        LABEL_VOTE_POLL
    }

    fn queue_name(&self) -> String {
        VOTE_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if self.poll_id <= 0 || !valid_selection(self.selected) || !valid_added(self.added) {
            return Err(RequestError::InvalidField("poll"));
        }
        let selected: Vec<_> = self.selected.iter().map(i64::to_string).collect();
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("poll_id", self.poll_id)
            .raw("selected_options", &format!("[{}]", selected.join(",")))
            .raw("added_options", &text_list(self.added))
            .int("sync_group", 1)
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|t| (*t).to_owned()).collect()
    }

    #[test]
    fn create_and_vote_tasks_are_exact_json() {
        let choices = options(&["Ramen", "Say \"yes\""]);
        let create = CreatePoll { thread_key: 4242, question: "Lunch?", options: &choices };
        assert_eq!((create.label(), create.queue_name().as_str()), ("163", "poll_creation"));
        assert_eq!(
            create.payload().unwrap(),
            r#"{"question_text":"Lunch?","thread_key":4242,"options":["Ramen","Say \"yes\""],"sync_group":1}"#
        );
        let vote = VotePoll { thread_key: 4242, poll_id: 77, selected: &[5, 9], added: &[] };
        assert_eq!((vote.label(), vote.queue_name().as_str()), ("164", "poll_update"));
        assert_eq!(
            vote.payload().unwrap(),
            r#"{"thread_key":4242,"poll_id":77,"selected_options":[5,9],"added_options":[],"sync_group":1}"#
        );
        let none = VotePoll { thread_key: 4242, poll_id: 77, selected: &[], added: &[] };
        assert_eq!(
            none.payload().unwrap(),
            r#"{"thread_key":4242,"poll_id":77,"selected_options":[],"added_options":[],"sync_group":1}"#
        );
    }

    #[test]
    fn unusable_polls_and_selections_make_no_task() {
        let two = options(&["a", "b"]);
        assert!(valid_poll("q", &two));
        for question in ["", " q", "q ", "q\n", &"q".repeat(MAX_QUESTION_CHARS + 1)] {
            assert!(!valid_poll(question, &two), "{question:?}");
        }
        let long = "o".repeat(MAX_CHOICE_CHARS + 1);
        for bad in [options(&["a"]), options(&["a", "a"]), options(&["a", " "]), options(&["a", &long])] {
            assert!(!valid_poll("q", &bad));
        }
        let many: Vec<String> = (0..=MAX_POLL_CHOICES).map(|n| n.to_string()).collect();
        assert!(!valid_poll("q", &many));
        assert!(valid_poll("q", &many[..MAX_POLL_CHOICES]));
        for bad in [&[0][..], &[-1], &[3, 3]] {
            assert!(VotePoll { thread_key: 1, poll_id: 1, selected: bad, added: &[] }.payload().is_err());
        }
        assert!(VotePoll { thread_key: 0, poll_id: 1, selected: &[], added: &[] }.payload().is_err());
        assert!(VotePoll { thread_key: 1, poll_id: 0, selected: &[], added: &[] }.payload().is_err());
        assert!(CreatePoll { thread_key: 0, question: "q", options: &two }.payload().is_err());
    }

    #[test]
    fn an_added_option_goes_with_the_current_selection() {
        let added = ["a \"b\"".to_owned()];
        let task = VotePoll { thread_key: 4242, poll_id: 77, selected: &[5], added: &added };
        assert_eq!(
            task.payload().unwrap(),
            r#"{"thread_key":4242,"poll_id":77,"selected_options":[5],"added_options":["a \"b\""],"sync_group":1}"#
        );
        let long = "x".repeat(MAX_CHOICE_CHARS + 1);
        let many: Vec<String> = (0..=MAX_POLL_CHOICES).map(|i| i.to_string()).collect();
        for bad in [
            vec![String::new()],
            vec![" a".to_owned()],
            vec!["a\nb".to_owned()],
            vec![long],
            vec!["a".to_owned(), "a".to_owned()],
            many,
        ] {
            let task = VotePoll { thread_key: 1, poll_id: 1, selected: &[], added: &bad };
            assert!(task.payload().is_err());
        }
    }
}
