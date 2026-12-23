//! A plain chat's invite link, whether an admin must approve new members, and whether a
//! disappearing timer is set.
//!
//! | Row | Positions read |
//! | --- | --- |
//! | `updateThreadInviteLinksInfo` | 0 thread, 1 on (0 or 1), 2 link |
//! | `updateThreadApprovalMode` | 0 thread, 1 on |
//! | thread rows | see [`super::records::Thread`] |
//!
//! From one public source (facts only) and **unverified on a live account**. A row with a missing
//! or odd column is left out, so it can neither stop a sync nor say anything about a chat.

use super::records::Record;
use super::value::Value;
use std::fmt;

const UPDATE_INVITE: &str = "updateThreadInviteLinksInfo";
const UPDATE_APPROVAL: &str = "updateThreadApprovalMode";
/// Longest invite link kept.
const MAX_LINK_BYTES: usize = 1_024;

/// One thing the rows say about a chat, in the order the server sent it.
#[derive(Clone, PartialEq, Eq)]
pub enum ChatFact {
    /// The link to join, or `None` when it is off or cannot be shown.
    Invite { thread_key: i64, link: Option<String> },
    Approval { thread_key: i64, on: bool },
    Disappearing { thread_key: i64, on: bool },
    Gone { thread_key: i64 },
}

impl fmt::Debug for ChatFact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invite { link, .. } => write!(f, "ChatFact::Invite({})", link.is_some()),
            Self::Approval { on, .. } => write!(f, "ChatFact::Approval({on})"),
            Self::Disappearing { on, .. } => write!(f, "ChatFact::Disappearing({on})"),
            Self::Gone { .. } => f.write_str("ChatFact::Gone"),
        }
    }
}

/// An invite link that may be shown, copied and shared: a plain `https` address, unchanged.
pub fn invite_link(raw: &str) -> Option<String> {
    (raw.len() <= MAX_LINK_BYTES
        && raw.starts_with("https://")
        && crate::link_card::address(raw).is_some_and(|found| found.url == raw))
    .then(|| raw.to_owned())
}

fn flag(value: Option<&Value>) -> Option<bool> {
    match value? {
        Value::Bool(on) => Some(*on),
        Value::I64(0) => Some(false),
        Value::I64(1) => Some(true),
        _ => None,
    }
}

fn row(record: &Record) -> Option<ChatFact> {
    let Record::Unhandled { name, args } = record else {
        return None;
    };
    let Some(Value::I64(thread_key @ 1..)) = args.first() else {
        return None;
    };
    let thread_key = *thread_key;
    match name.as_str() {
        UPDATE_INVITE => {
            let link = if flag(args.get(1))? {
                match args.get(2)? {
                    Value::String(raw) => invite_link(raw),
                    _ => return None,
                }
            } else {
                None
            };
            Some(ChatFact::Invite { thread_key, link })
        }
        UPDATE_APPROVAL => flag(args.get(1)).map(|on| ChatFact::Approval { thread_key, on }),
        _ => None,
    }
}

/// Every fact a batch of records carries.
pub fn chat_facts(records: &[Record]) -> Vec<ChatFact> {
    let mut found = Vec::new();
    for record in records {
        match record {
            Record::Thread(t) if t.thread_key > 0 => {
                let thread_key = t.thread_key;
                if let Some(on) = t.needs_approval {
                    found.push(ChatFact::Approval { thread_key, on });
                }
                if let Some(on) = t.disappearing {
                    found.push(ChatFact::Disappearing { thread_key, on });
                }
            }
            Record::ThreadDeleted { thread_key } if *thread_key > 0 => {
                found.push(ChatFact::Gone { thread_key: *thread_key });
            }
            _ => found.extend(row(record)),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::decode::ProcedureCall;
    use super::*;

    const LINK: &str = "https://example.org/j/AbCd123/";

    fn unhandled(name: &str, args: Vec<Value>) -> Record {
        Record::Unhandled { name: name.into(), args }
    }

    fn thread_row(name: &str, columns: usize, approval: Value, ttl: Value) -> Record {
        let mut args = vec![Value::Null; columns];
        args[7] = Value::I64(42);
        args[5] = approval;
        if columns > 25 {
            args[25] = ttl;
        }
        Record::from_call(&ProcedureCall { name: name.into(), args, guarded_by_local_state: false }).unwrap()
    }

    #[test]
    fn invite_rows_keep_only_a_plain_https_link_that_is_on() {
        let n = Value::I64;
        let s = |text: &str| Value::String(text.into());
        let invite = |args| chat_facts(&[unhandled(UPDATE_INVITE, args)]);
        let said = |link: Option<&str>| {
            vec![ChatFact::Invite { thread_key: 42, link: link.map(str::to_owned) }]
        };
        assert_eq!(invite(vec![n(42), n(1), s(LINK)]), said(Some(LINK)));
        assert_eq!(invite(vec![n(42), Value::Bool(true), s(LINK)]), said(Some(LINK)));
        assert_eq!(invite(vec![n(42), n(0), s(LINK)]), said(None));
        assert_eq!(invite(vec![n(42), n(0)]), said(None));
        for bad in [
            "http://example.org/j/x",
            "javascript:alert(1)",
            "https://user@example.org/j",
            "https://example.org/a b",
            "https://example.org/\u{202e}x",
            "",
        ] {
            assert_eq!(invite(vec![n(42), n(1), s(bad)]), said(None), "{bad:?}");
        }
        let long = format!("https://example.org/{}", "a".repeat(MAX_LINK_BYTES));
        assert_eq!(invite(vec![n(42), n(1), s(&long)]), said(None));
        for odd in [
            vec![],
            vec![n(42)],
            vec![n(42), n(2), s(LINK)],
            vec![n(42), Value::Null, s(LINK)],
            vec![n(42), n(1)],
            vec![n(42), n(1), n(7)],
            vec![n(0), n(1), s(LINK)],
            vec![s("42"), n(1), s(LINK)],
        ] {
            assert!(invite(odd.clone()).is_empty(), "{odd:?}");
        }
        assert!(!format!("{:?}", invite(vec![n(42), n(1), s(LINK)])).contains("example"));
    }

    #[test]
    fn approval_and_timer_come_from_rows_that_say_so() {
        let n = Value::I64;
        let approval = |on| ChatFact::Approval { thread_key: 42, on };
        let timer = |on| ChatFact::Disappearing { thread_key: 42, on };
        assert_eq!(
            chat_facts(&[unhandled(UPDATE_APPROVAL, vec![n(42), Value::Bool(true)])]),
            [approval(true)]
        );
        assert_eq!(chat_facts(&[unhandled(UPDATE_APPROVAL, vec![n(42), n(0)])]), [approval(false)]);
        assert!(chat_facts(&[unhandled(UPDATE_APPROVAL, vec![n(42), Value::Null])]).is_empty());
        let full = |approval, ttl| chat_facts(&[thread_row("deleteThenInsertThread", 30, approval, ttl)]);
        assert_eq!(full(Value::Bool(true), n(86_400)), [approval(true), timer(true)]);
        assert_eq!(full(Value::Bool(false), n(0)), [approval(false), timer(false)]);
        assert_eq!(full(Value::Null, Value::Null), [timer(false)]);
        // Odd values say nothing.
        assert!(full(n(1), n(-5)).is_empty());
        assert!(full(Value::String("on".into()), Value::Bool(true)).is_empty());
        // A short row, and the other thread row, say nothing about a timer.
        let short = chat_facts(&[thread_row("deleteThenInsertThread", 20, Value::Bool(true), n(9))]);
        assert_eq!(short, [approval(true)]);
        let update = chat_facts(&[thread_row("updateOrInsertThread", 40, Value::Null, n(9))]);
        assert!(update.is_empty());
        assert_eq!(
            chat_facts(&[Record::ThreadDeleted { thread_key: 42 }]),
            [ChatFact::Gone { thread_key: 42 }]
        );
    }
}
