//! Who is an admin of a group, as the server's rows say.
//!
//! | Procedure | Positions read |
//! | --- | --- |
//! | `updateThreadParticipantAdminStatus` | 0 thread, 1 contact, 2 admin |
//! | `overwriteAllThreadParticipantsAdminStatus` | 0 thread, 1 admin; read only when false |
//! | `addParticipantIdToGroupThread` | the typed participant row, admin at 6 |
//!
//! Positions come from one public source (the mautrix-meta table definitions, facts only) and are
//! **unverified on a live account**. The status row stays [`Record::Unhandled`] in
//! [`super::records`] and is read here; one with a missing or odd column is ignored, so it can
//! neither stop a sync nor give anyone a role.

use super::records::Record;
use super::value::Value;
use std::fmt;

const UPDATE_ADMIN_STATUS: &str = "updateThreadParticipantAdminStatus";
const OVERWRITE_ADMIN_STATUS: &str = "overwriteAllThreadParticipantsAdminStatus";

/// One change to what is known about a group's admins, in the order the server sent it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AdminChange {
    Set {
        thread_key: i64,
        contact_id: i64,
        admin: bool,
    },
    /// Nothing is known about anyone in this chat any more; rows may follow.
    Clear { thread_key: i64 },
}

impl fmt::Debug for AdminChange {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Set { admin, .. } => write!(f, "AdminChange::Set({admin})"),
            Self::Clear { .. } => f.write_str("AdminChange::Clear"),
        }
    }
}

/// The admin status one status row states, when all three columns check out.
pub fn admin_status(record: &Record) -> Option<(i64, i64, bool)> {
    let Record::Unhandled { name, args } = record else {
        return None;
    };
    if name != UPDATE_ADMIN_STATUS {
        return None;
    }
    match (args.first(), args.get(1), args.get(2)) {
        (Some(Value::I64(thread)), Some(Value::I64(contact)), Some(Value::Bool(admin)))
            if *thread > 0 && *contact > 0 =>
        {
            Some((*thread, *contact, *admin))
        }
        _ => None,
    }
}

/// The chat whose people all lost the role at once. Nothing is read from one that makes everybody
/// an admin: who "everybody" is, is not in the row.
fn all_removed(record: &Record) -> Option<i64> {
    match record {
        Record::Unhandled { name, args } if name == OVERWRITE_ADMIN_STATUS => match args.as_slice() {
            [Value::I64(thread), Value::Bool(false), ..] => Some(*thread),
            _ => None,
        },
        _ => None,
    }
}

/// Every admin change a batch of records carries.
pub fn admin_changes(records: &[Record]) -> Vec<AdminChange> {
    let set = |thread_key: i64, contact_id: i64, admin| {
        (thread_key > 0 && contact_id > 0).then_some(AdminChange::Set {
            thread_key,
            contact_id,
            admin,
        })
    };
    let clear = |thread_key: i64| (thread_key > 0).then_some(AdminChange::Clear { thread_key });
    records
        .iter()
        .filter_map(|record| match record {
            // A short participant row says nothing about the role: it has no nickname column
            // either, so only a longer one takes a role away.
            Record::ParticipantAdded(row) if row.is_admin || row.nickname.is_some() => {
                set(row.thread_key, row.contact_id, row.is_admin)
            }
            Record::ParticipantRemoved {
                thread_key,
                contact_id,
            } => set(*thread_key, *contact_id, false),
            Record::ParticipantsCleared { thread_key } | Record::ThreadDeleted { thread_key } => {
                clear(*thread_key)
            }
            _ => match all_removed(record) {
                Some(thread) => clear(thread),
                None => admin_status(record).and_then(|(thread, contact, admin)| set(thread, contact, admin)),
            },
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::records::ThreadParticipant;
    use super::*;

    fn row(args: Vec<Value>) -> Record {
        Record::Unhandled {
            name: UPDATE_ADMIN_STATUS.into(),
            args,
        }
    }

    fn added(contact_id: i64, is_admin: bool, nickname: Option<&str>) -> Record {
        Record::ParticipantAdded(ThreadParticipant {
            thread_key: 42,
            contact_id,
            nickname: nickname.map(Into::into),
            is_admin,
            read_watermark_ms: None,
            delivered_watermark_ms: None,
        })
    }

    #[test]
    fn status_rows_are_read_and_odd_ones_ignored() {
        let n = Value::I64;
        assert_eq!(
            admin_status(&row(vec![n(42), n(8), Value::Bool(true)])),
            Some((42, 8, true))
        );
        assert_eq!(
            admin_status(&row(vec![n(42), n(8), Value::Bool(false), Value::Null])),
            Some((42, 8, false))
        );
        for odd in [
            vec![],
            vec![n(42), n(8)],
            vec![n(42), n(8), Value::Null],
            vec![n(42), n(8), n(1)],
            vec![n(42), n(8), Value::String("true".into())],
            vec![n(0), n(8), Value::Bool(true)],
            vec![n(42), n(-8), Value::Bool(true)],
            vec![Value::String("42".into()), n(8), Value::Bool(true)],
            vec![n(42), Value::Null, Value::Bool(true)],
        ] {
            assert_eq!(admin_status(&row(odd.clone())), None, "{odd:?}");
            assert!(admin_changes(&[row(odd)]).is_empty());
        }
        let other = Record::Unhandled {
            name: "somethingElse".into(),
            args: vec![n(42), n(8), Value::Bool(true)],
        };
        assert_eq!(admin_status(&other), None);
    }

    #[test]
    fn changes_keep_the_order_and_a_short_participant_row_takes_nothing_away() {
        let n = Value::I64;
        let set = |contact_id, admin| AdminChange::Set {
            thread_key: 42,
            contact_id,
            admin,
        };
        let records = [
            Record::ParticipantsCleared { thread_key: 42 },
            added(8, true, None),
            added(9, false, None),
            added(10, false, Some("")),
            row(vec![n(42), n(9), Value::Bool(true)]),
            Record::ParticipantRemoved {
                thread_key: 42,
                contact_id: 8,
            },
            Record::ThreadDeleted { thread_key: 43 },
        ];
        assert_eq!(
            admin_changes(&records),
            [
                AdminChange::Clear { thread_key: 42 },
                set(8, true),
                set(10, false),
                set(9, true),
                set(8, false),
                AdminChange::Clear { thread_key: 43 },
            ]
        );
        let shown = format!("{:?}", admin_changes(&records));
        assert!(!shown.contains("42"), "{shown}");
    }

    #[test]
    fn a_role_taken_from_everyone_clears_the_chat_and_one_given_to_everyone_says_nothing() {
        let all = |thread: Value, admin: Value| Record::Unhandled {
            name: "overwriteAllThreadParticipantsAdminStatus".into(), args: vec![thread, admin] };
        assert_eq!(admin_changes(&[all(Value::I64(42), Value::Bool(false))]), [AdminChange::Clear { thread_key: 42 }]);
        for (thread, admin) in [(Value::I64(42), Value::Bool(true)), (Value::I64(0), Value::Bool(false)), (Value::Null, Value::Bool(false))] {
            assert!(admin_changes(&[all(thread, admin)]).is_empty());
        }
    }
}
