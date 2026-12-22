//! Poll rows of unencrypted group chats.
//!
//! | Procedure | Positions read |
//! | --- | --- |
//! | `addPollForThread` | 0 poll, 1 thread, 2 last update message, 3 its time, 4 event type |
//! | `updatePollAdminMessageSummary` | 0 poll, 1 thread, 2 message, 3 time, 4 event type |
//! | `verifyPollExists` | 0 thread, 1 poll, 2 message, 3 time, 4 event type |
//! | `addPollOption` | 0 option, 1 poll, 2 text, 4 creation sort key |
//! | `addPollOptionV2` | as above, then 5 thread, 6 time, 7 message, 8 event type |
//! | `addPollVote`, `addPollVoteV2`, `removePollVoteV2` | 0 option, 1 poll, 2 voter, 3 time, 5 thread, 6 message, 7 event type |
//! | `insertAttachmentCta` | 1 attachment ID, 7 type: a poll card's starts with `xma_poll_` |
//! | `insertXmaAttachment` | 25 thread, 30 message, 32 attachment ID (the poll), 70 question, 73, 81, 89 option IDs, 74, 82, 90 their texts |
//!
//! Positions come from one public source (the mautrix-meta table definitions, facts only) and are
//! **unverified on a live account**. Nothing here ever fails a response: a row with a missing or
//! odd identity column stays unhandled, and an odd optional column reads as absent.

use super::decode::ProcedureCall;
use super::value::Value;
use std::collections::HashSet;
use std::fmt;

/// The event type of the message that created a poll.
const EVENT_CREATE: i64 = 1;
const MAX_TEXT_BYTES: usize = 2_048;
const MAX_MESSAGE_ID: usize = 512;

#[derive(Clone, PartialEq, Eq)]
pub enum PollChange {
    /// The poll exists.
    Seen,
    Option { option_id: i64, text: String, sort_key: Option<i64> },
    Vote { option_id: i64, voter_id: i64, removed: bool },
    /// The card on a message of the poll: the question and at most the first three options.
    /// `declared` when the same response marked the attachment as a poll card.
    Card { question: String, options: Vec<(i64, String)>, declared: bool },
}

#[derive(Clone, PartialEq, Eq)]
pub struct PollRow {
    pub poll_id: i64,
    /// Not every row names its chat.
    pub thread_key: Option<i64>,
    /// The event message the row points at.
    pub message_id: Option<String>,
    /// Whether that message created the poll, when the row says.
    pub creation: Option<bool>,
    /// The row's time, or 0.
    pub timestamp_ms: i64,
    pub change: PollChange,
}

impl fmt::Debug for PollRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.change {
            PollChange::Seen => "Poll",
            PollChange::Option { .. } => "PollOption",
            PollChange::Vote { removed: false, .. } => "PollVote",
            PollChange::Vote { removed: true, .. } => "PollVoteRemoved",
            PollChange::Card { .. } => "PollCard",
        };
        f.debug_struct(kind).finish_non_exhaustive()
    }
}

struct Columns<'a>(&'a [Value]);

impl Columns<'_> {
    fn number(&self, at: usize) -> Option<i64> {
        match self.0.get(at) {
            Some(Value::I64(value)) => Some(*value),
            _ => None,
        }
    }

    /// A positive integer, which every ID here is.
    fn id(&self, at: usize) -> Option<i64> {
        self.number(at).filter(|id| *id > 0)
    }

    fn text(&self, at: usize, limit: usize) -> Option<&str> {
        match self.0.get(at) {
            Some(Value::String(text)) if !text.is_empty() && text.len() <= limit => Some(text),
            _ => None,
        }
    }

    fn message(&self, at: usize) -> Option<String> {
        self.text(at, MAX_MESSAGE_ID)
            .filter(|id| !id.chars().any(char::is_control))
            .map(str::to_owned)
    }

    fn creation(&self, at: usize) -> Option<bool> {
        self.number(at).filter(|kind| *kind > 0).map(|kind| kind == EVENT_CREATE)
    }

    fn time(&self, at: usize) -> i64 {
        self.number(at).unwrap_or(0).max(0)
    }
}

/// The poll row in this call. `None` for any other procedure and for a row that does not check out.
pub(super) fn row(call: &ProcedureCall) -> Option<PollRow> {
    let c = Columns(&call.args);
    let summary = |poll_at: usize, thread_at: usize| {
        Some(PollRow {
            poll_id: c.id(poll_at)?,
            thread_key: Some(c.id(thread_at)?),
            message_id: c.message(2),
            creation: c.creation(4),
            timestamp_ms: c.time(3),
            change: PollChange::Seen,
        })
    };
    let option = |v2: bool| {
        Some(PollRow {
            poll_id: c.id(1)?,
            thread_key: c.id(5).filter(|_| v2),
            message_id: c.message(7).filter(|_| v2),
            creation: c.creation(8).filter(|_| v2),
            timestamp_ms: if v2 { c.time(6) } else { 0 },
            change: PollChange::Option {
                option_id: c.id(0)?,
                text: c.text(2, MAX_TEXT_BYTES)?.to_owned(),
                sort_key: c.number(4),
            },
        })
    };
    let vote = |removed: bool| {
        Some(PollRow {
            poll_id: c.id(1)?,
            thread_key: c.id(5),
            message_id: c.message(6),
            creation: c.creation(7),
            timestamp_ms: c.time(3),
            change: PollChange::Vote { option_id: c.id(0)?, voter_id: c.id(2)?, removed },
        })
    };
    match call.name.as_str() {
        "addPollForThread" | "updatePollAdminMessageSummary" => summary(0, 1),
        "verifyPollExists" => summary(1, 0),
        "addPollOption" => option(false),
        "addPollOptionV2" => option(true),
        "addPollVote" | "addPollVoteV2" => vote(false),
        "removePollVoteV2" => vote(true),
        _ => None,
    }
}

/// The poll cards among a response's attachments. Any card with a list could look like one, so a
/// card the response does not mark as a poll only counts for a poll named elsewhere.
pub(super) fn cards(calls: &[ProcedureCall]) -> Vec<PollRow> {
    // The attachment ID arrives as text, and may arrive as a number.
    let attachment = |c: &Columns<'_>, at: usize| {
        c.id(at)
            .or_else(|| c.text(at, 20).and_then(|id| id.parse().ok()).filter(|id| *id > 0))
    };
    let declared: HashSet<i64> = calls
        .iter()
        .filter(|call| call.name == "insertAttachmentCta")
        .filter_map(|call| {
            let c = Columns(&call.args);
            c.text(7, 128).filter(|kind| kind.starts_with("xma_poll_"))?;
            attachment(&c, 1)
        })
        .collect();
    calls
        .iter()
        .filter(|call| call.name == "insertXmaAttachment")
        .filter_map(|call| {
            let c = Columns(&call.args);
            let poll_id = attachment(&c, 32)?;
            let question = c.text(70, MAX_TEXT_BYTES).unwrap_or_default().to_owned();
            let declared = declared.contains(&poll_id);
            if question.is_empty() && !declared {
                return None;
            }
            let options: Vec<(i64, String)> = [(73, 74), (81, 82), (89, 90)]
                .into_iter()
                .filter_map(|(id, text)| Some((c.id(id)?, c.text(text, MAX_TEXT_BYTES)?.to_owned())))
                .collect();
            Some(PollRow {
                poll_id,
                thread_key: Some(c.id(25)?),
                message_id: Some(c.message(30)?),
                creation: None,
                timestamp_ms: 0,
                change: PollChange::Card { question, options, declared },
            })
        })
        .collect()
}
