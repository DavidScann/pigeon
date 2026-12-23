//! Whether people are active, as presence rows say.
//!
//! | Procedure | Positions read |
//! | --- | --- |
//! | `deleteThenInsertContactPresence` | 0 contact, 1 status, 2 last active ms, 3 expiry ms |
//! | `truncatePresenceDatabase` | none |
//!
//! Positions are facts from the phone app's stored procedures and are **unverified on a live
//! account**. Both stay [`Record::Unhandled`] in [`super::records`] and are read here; a row with
//! a missing or odd column is ignored, so it can neither stop a sync nor make anyone active.

use super::records::Record;
use super::value::Value;
use std::fmt;

const UPSERT: &str = "deleteThenInsertContactPresence";
const TRUNCATE: &str = "truncatePresenceDatabase";
/// The one status that means active now. Every other value does not.
const ACTIVE_NOW: i64 = 2;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PresenceRow {
    Person {
        contact_id: i64,
        active: bool,
        /// When they were last active (Unix milliseconds), if the row says.
        last_active_ms: Option<i64>,
        /// Until when the row holds (Unix milliseconds), if it says.
        expires_ms: Option<i64>,
    },
    /// Nothing is known about anyone any more; rows may follow.
    Cleared,
}

impl fmt::Debug for PresenceRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Person { active, .. } => write!(f, "PresenceRow::Person({active})"),
            Self::Cleared => f.write_str("PresenceRow::Cleared"),
        }
    }
}

/// Every presence row of a batch, in the order the server sent it.
pub fn presence_rows(records: &[Record]) -> Vec<PresenceRow> {
    records.iter().filter_map(row).collect()
}

fn row(record: &Record) -> Option<PresenceRow> {
    let Record::Unhandled { name, args } = record else {
        return None;
    };
    if name == TRUNCATE {
        return Some(PresenceRow::Cleared);
    }
    if name != UPSERT {
        return None;
    }
    let (Some(Value::I64(contact)), Some(Value::I64(status))) = (args.first(), args.get(1)) else {
        return None;
    };
    let time = |at: usize| match args.get(at) {
        Some(Value::I64(ms)) if *ms > 0 => Some(*ms),
        _ => None,
    };
    (*contact > 0).then(|| PresenceRow::Person {
        contact_id: *contact,
        active: *status == ACTIVE_NOW,
        last_active_ms: time(2),
        expires_ms: time(3),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: Vec<Value>) -> Record {
        Record::Unhandled { name: name.to_owned(), args }
    }

    // Synthetic values only.
    const PERSON: i64 = 100_000_000_000_002;

    fn presence(status: i64, last: Value, expiry: Value) -> Record {
        call(UPSERT, vec![Value::I64(PERSON), Value::I64(status), last, expiry, Value::Null, Value::Null])
    }

    #[test]
    fn only_status_two_is_active() {
        for status in [-1, 0, 1, 2, 3, 4, i64::MAX] {
            let rows = presence_rows(&[presence(status, Value::I64(5), Value::I64(9))]);
            assert_eq!(rows, [PresenceRow::Person { contact_id: PERSON, active: status == 2,
                last_active_ms: Some(5), expires_ms: Some(9) }], "status {status}");
        }
    }

    #[test]
    fn missing_times_stay_missing_and_an_odd_row_is_ignored() {
        let rows = presence_rows(&[presence(2, Value::Null, Value::I64(0)), call(TRUNCATE, Vec::new())]);
        assert_eq!(rows, [PresenceRow::Person { contact_id: PERSON, active: true, last_active_ms: None,
            expires_ms: None }, PresenceRow::Cleared]);
        for odd in [
            call(UPSERT, vec![Value::I64(PERSON)]),
            call(UPSERT, vec![Value::I64(0), Value::I64(2)]),
            call(UPSERT, vec![Value::Null, Value::I64(2)]),
            call(UPSERT, vec![Value::I64(PERSON), Value::Bool(true)]),
            call("deleteThenInsertContact", vec![Value::I64(PERSON), Value::I64(2)]),
        ] {
            assert!(presence_rows(&[odd]).is_empty());
        }
        assert!(!format!("{rows:?}").contains("1000000"));
    }
}
