//! The line a chat shows for a call that is over: "Audio call · 2 min 50 sec".
//!
//! It is kept beside the messages, like a group's event lines, so it never notifies, counts or
//! can be answered. Its id begins with [`PREFIX`], by which a screen can show it as a card. The
//! words are Messenger's own.

use messenger_core::sqlite::{StorageError, inbox::{InboxMessage, InboxStore}};
use messenger_e2ee::call_notice::{CallNotice, CallState};

pub(crate) const PREFIX: &str = "call:";

/// As Messenger says it: "58 sec", "2 min 50 sec".
fn length(seconds: u32) -> String {
    let (hours, minutes, rest) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let parts: Vec<String> = [(hours, "hr"), (minutes, "min"), (if hours > 0 { 0 } else { rest }, "sec")].iter()
        .filter(|(count, _)| *count > 0)
        .map(|(count, unit)| format!("{count} {unit}"))
        .collect();
    parts.join(" ")
}

fn line(call: &CallNotice) -> String {
    let kind = if call.video { "video call" } else { "audio call" };
    let titled = format!("{}{}", kind[..1].to_uppercase(), &kind[1..]);
    match (call.state, call.seconds) {
        (CallState::Missed, _) if call.from_me => titled + " · No answer",
        (CallState::Missed, _) => format!("Missed {kind}"),
        (_, 0) => titled,
        (_, seconds) => format!("{titled} · {}", length(seconds)),
    }
}

/// Saves the line of each call that is over, once, in the chat it belongs to. A call of a chat
/// that is not known here has none. Returns how many rows were added or changed.
pub(crate) fn save(store: &mut InboxStore, account: &str, calls: &[CallNotice]) -> Result<usize, StorageError> {
    let mut rows = Vec::new();
    for call in calls.iter().filter(|call| call.state != CallState::Started) {
        let thread = if call.group { Some(call.chat.clone()) } else { store.thread_with_peer(account, &call.chat)? };
        let Some(thread) = thread else { continue };
        rows.push(InboxMessage {
            id: format!("{PREFIX}{}", call.id),
            thread_id: thread,
            sender_id: call.actor.clone(),
            body: line(call),
            timestamp_ms: call.timestamp.saturating_mul(1000),
        });
    }
    if rows.is_empty() { Ok(0) } else { store.store_events(account, &rows) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_is_said_as_messenger_says_it() {
        let call = |state, video, seconds| CallNotice { token: 1, id: "7".into(), chat: "2".into(), group: false, actor: "2".into(),
            from_me: false, video, state, seconds, timestamp: 1 };
        assert_eq!(line(&call(CallState::Ended, false, 58)), "Audio call · 58 sec");
        assert_eq!(line(&call(CallState::Ended, true, 170)), "Video call · 2 min 50 sec");
        assert_eq!(line(&call(CallState::Ended, false, 120)), "Audio call · 2 min");
        assert_eq!(line(&call(CallState::Ended, false, 3_725)), "Audio call · 1 hr 2 min");
        assert_eq!(line(&call(CallState::Ended, false, 0)), "Audio call");
        assert_eq!(line(&call(CallState::Missed, false, 51)), "Missed audio call");
        assert_eq!(line(&call(CallState::Missed, true, 51)), "Missed video call");
        assert_eq!(line(&CallNotice { from_me: true, ..call(CallState::Missed, false, 51) }), "Audio call · No answer");
    }
}
