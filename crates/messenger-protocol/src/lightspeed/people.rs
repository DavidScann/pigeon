//! People in the answer to a search (`insertSearchResult` rows).
//!
//! **Unverified on a live account.** The column positions are wire facts read
//! from public protocol sources:
//!
//! | Column | Meaning |
//! | --- | --- |
//! | 1 | result ID (decimal string) |
//! | 4 | thread type |
//! | 5 | display name |
//! | 8 | context line |
//! | 11 | blocked-by-viewer status |
//! | 18 | the viewer can message them |
//! | 23 | other user ID |
//! | 28 | one-to-one chats default to end-to-end encryption |
//!
//! Column 6, the picture URL, is deliberately not read: results show initials.
//!
//! A row is a usable person when its thread type is one-to-one (1 or 15), a
//! user ID exists (column 23, else column 1 when decimal), and either column
//! 18 is true or column 23 is set with a blocked status of 0. Anything else,
//! including a column of an unexpected type, skips that row. A search row
//! never rejects the whole response.
//!
//! The row stays an [`Record::Unhandled`] in [`super::records`], so a shape
//! change cannot stop a sync.

use super::{Record, Value};
use std::{collections::HashSet, fmt};

pub const INSERT_SEARCH_RESULT: &str = "insertSearchResult";
/// Local caps, not protocol limits.
pub const MAX_PEOPLE: usize = 50;
pub const MAX_PERSON_NAME_BYTES: usize = 256;
pub const MAX_CONTEXT_BYTES: usize = 256;

/// One person who can be messaged. The name and context line are private, so
/// `Debug` shows neither them nor the ID.
#[derive(Clone, PartialEq, Eq)]
pub struct Person {
    pub user_id: i64,
    pub name: String,
    pub context: Option<String>,
    pub default_e2ee: bool,
}

impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person")
            .field("default_e2ee", &self.default_e2ee)
            .finish_non_exhaustive()
    }
}

/// Whether this record is a search result row, readable or not.
pub fn is_search_row(record: &Record) -> bool {
    matches!(record, Record::Unhandled { name, .. } if name == INSERT_SEARCH_RESULT)
}

/// The usable people in one response, in server order, without repeats.
pub fn people(records: &[Record]) -> Vec<Person> {
    let mut seen = HashSet::new();
    records
        .iter()
        .filter_map(person)
        .filter(|person| seen.insert(person.user_id))
        .take(MAX_PEOPLE)
        .collect()
}

/// One row, or `None` for any other record and for rows that cannot be used.
pub fn person(record: &Record) -> Option<Person> {
    let Record::Unhandled { name, args } = record else {
        return None;
    };
    if name != INSERT_SEARCH_RESULT {
        return None;
    }
    let column = |index: usize| args.get(index).unwrap_or(&Value::Undefined);
    if !matches!(column(4), Value::I64(1 | 15)) {
        return None;
    }
    let other = match column(23) {
        Value::I64(id) if *id >= 0 => *id,
        value if value.is_absent() => 0,
        _ => return None,
    };
    let user_id = if other != 0 {
        other
    } else {
        let id = column(1).as_str()?;
        id.parse::<i64>()
            .ok()
            .filter(|key| *key > 0 && key.to_string() == id)?
    };
    let unblocked = match column(11) {
        Value::I64(status) => *status == 0,
        value => value.is_absent(),
    };
    if column(18).as_bool() != Some(true) && !(other != 0 && unblocked) {
        return None;
    }
    let name = text(column(5), MAX_PERSON_NAME_BYTES)?;
    Some(Person {
        user_id,
        name,
        context: text(column(8), MAX_CONTEXT_BYTES),
        default_e2ee: column(28).as_bool() == Some(true),
    })
}

/// A displayable string within the cap: not blank, no control characters.
fn text(value: &Value, max: usize) -> Option<String> {
    let text = value.as_str()?;
    (!text.trim().is_empty() && text.len() <= max && !text.chars().any(char::is_control))
        .then(|| text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic people only.
    fn row(fields: &[(usize, Value)]) -> Record {
        let mut args = vec![Value::Undefined; 35];
        for (index, value) in [
            (1, Value::String("100000000000007".into())),
            (4, Value::I64(1)),
            (5, Value::String("Synthetic Person".into())),
            (8, Value::String("Synthetic context".into())),
            (11, Value::I64(0)),
            (18, Value::Bool(true)),
        ] {
            args[index] = value;
        }
        for (index, value) in fields {
            args[*index] = value.clone();
        }
        Record::Unhandled {
            name: INSERT_SEARCH_RESULT.into(),
            args,
        }
    }

    fn string(text: &str) -> Value {
        Value::String(text.into())
    }

    #[test]
    fn a_usable_row_reads_the_listed_columns() {
        let found = person(&row(&[
            (23, Value::I64(100_000_000_000_008)),
            (28, Value::Bool(true)),
        ]))
        .unwrap();
        assert_eq!(found.user_id, 100_000_000_000_008);
        assert_eq!(found.name, "Synthetic Person");
        assert_eq!(found.context.as_deref(), Some("Synthetic context"));
        assert!(found.default_e2ee);
        // Without column 23 the decimal result ID is the user.
        let plain = person(&row(&[])).unwrap();
        assert_eq!(
            (plain.user_id, plain.default_e2ee),
            (100_000_000_000_007, false)
        );
        assert!(!format!("{found:?}").contains("Synthetic"));
        assert!(!format!("{found:?}").contains("100000000000008"));
    }

    #[test]
    fn who_can_be_messaged() {
        let usable = |fields: &[(usize, Value)]| person(&row(fields)).is_some();
        assert!(usable(&[(4, Value::I64(15))]));
        for kind in [0, 2, 16, 18] {
            assert!(!usable(&[(4, Value::I64(kind))]), "type {kind}");
        }
        // Column 18 off needs column 23 and an unblocked status.
        let off = (18, Value::Bool(false));
        assert!(!usable(std::slice::from_ref(&off)));
        assert!(usable(&[off.clone(), (23, Value::I64(9))]));
        assert!(usable(&[
            off.clone(),
            (23, Value::I64(9)),
            (11, Value::Undefined)
        ]));
        assert!(!usable(&[
            off.clone(),
            (23, Value::I64(9)),
            (11, Value::I64(1))
        ]));
        assert!(!usable(&[off, (23, Value::I64(0))]));
    }

    #[test]
    fn malformed_rows_are_skipped_without_panicking() {
        let long = "x".repeat(MAX_PERSON_NAME_BYTES + 1);
        for fields in [
            vec![(1, string("abc"))],
            vec![(1, string("007"))],
            vec![(1, string("-4"))],
            vec![(1, Value::I64(7))],
            vec![(1, Value::Undefined)],
            vec![(4, string("1"))],
            vec![(4, Value::Undefined)],
            vec![(5, Value::Undefined)],
            vec![(5, string("   "))],
            vec![(5, string("a\u{0}b"))],
            vec![(5, string(&long))],
            vec![(5, Value::I64(3))],
            vec![(23, string("9"))],
            vec![(23, Value::I64(-1))],
        ] {
            assert!(person(&row(&fields)).is_none(), "{fields:?}");
        }
        // Short rows, and other procedures, are simply not people.
        assert!(
            person(&Record::Unhandled {
                name: INSERT_SEARCH_RESULT.into(),
                args: Vec::new()
            })
            .is_none()
        );
        assert!(
            person(&Record::Unhandled {
                name: "updateSearchQueryStatus".into(),
                args: Vec::new()
            })
            .is_none()
        );
        // A long context line is dropped; the person stays.
        let found = person(&row(&[(8, string(&long))])).unwrap();
        assert_eq!(found.context, None);
    }

    #[test]
    fn a_response_is_deduplicated_and_capped_at_fifty() {
        let mut records = vec![row(&[]), row(&[(5, string("Again"))])];
        records.extend((1..=80).map(|id| row(&[(23, Value::I64(id))])));
        records.insert(1, row(&[(4, Value::I64(2))]));
        let found = people(&records);
        assert_eq!(found.len(), MAX_PEOPLE);
        assert_eq!(found[0].user_id, 100_000_000_000_007);
        assert_eq!(found[1].user_id, 1);
    }
}
