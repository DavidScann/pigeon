//! Who is an admin of each unencrypted group, as the server's rows say.
//!
//! One additive table beside `inbox_participants`, holding a row for each admin and nothing for
//! anyone else. A store without it, or a chat the rows never spoke of, has no known admins, so
//! nothing that only an admin may do is offered there.

use super::{InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

pub(super) const DDL: &str = "CREATE TABLE inbox_admins(thread_id TEXT NOT NULL,contact_id TEXT NOT NULL,PRIMARY KEY(thread_id,contact_id)) STRICT, WITHOUT ROWID";

/// Most rows accepted by one call. No decoded response holds more.
pub const MAX_ADMIN_UPDATES: usize = 100_000;
/// Most rows kept. One past the cap is dropped, never an error.
const MAX_ADMIN_ROWS: i64 = 100_000;

/// One change to what is known, applied in the order given.
#[derive(Clone, PartialEq, Eq)]
pub enum AdminUpdate {
    Set { thread_id: String, contact_id: String, admin: bool },
    /// Nobody of this chat is known to be an admin any more.
    Clear { thread_id: String },
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// False for a store that has not been migrated: nobody is known to be an admin.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_admins", DDL)
}

/// Whether one person is known to be an admin of one chat.
pub(super) fn is_admin(connection: &Connection, thread: &str, contact: &str) -> Result<bool, StorageError> {
    if !available(connection)? {
        return Ok(false);
    }
    Ok(connection
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_admins WHERE thread_id=?1 AND contact_id=?2)")?
        .query_row([thread, contact], |r| r.get(0))?)
}

impl InboxStore {
    /// Apply admin rows in order, all or nothing. Returns how many stored rows changed.
    pub fn apply_admins(&mut self, account: &str, updates: &[AdminUpdate]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_ADMIN_UPDATES {
            return Err(error("input_invalid", "Too many group admin updates"));
        }
        for update in updates {
            match update {
                AdminUpdate::Set { thread_id, contact_id, .. } => {
                    valid_id(thread_id)?;
                    valid_id(contact_id)?;
                }
                AdminUpdate::Clear { thread_id } => valid_id(thread_id)?,
            }
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Group admins are unavailable"));
        }
        let mut count: i64 = tx.query_row("SELECT count(*) FROM inbox_admins", [], |r| r.get(0))?;
        let mut changed = 0;
        for update in updates {
            match update {
                AdminUpdate::Set { thread_id, contact_id, admin: true } if count < MAX_ADMIN_ROWS => {
                    let added = tx
                        .prepare_cached("INSERT OR IGNORE INTO inbox_admins(thread_id,contact_id) VALUES(?1,?2)")?
                        .execute(params![thread_id, contact_id])?;
                    count += added as i64;
                    changed += added;
                }
                AdminUpdate::Set { thread_id, contact_id, admin: false } => {
                    let removed = tx
                        .prepare_cached("DELETE FROM inbox_admins WHERE thread_id=?1 AND contact_id=?2")?
                        .execute(params![thread_id, contact_id])?;
                    count -= removed as i64;
                    changed += removed;
                }
                AdminUpdate::Set { .. } => {}
                AdminUpdate::Clear { thread_id } => {
                    let removed = tx
                        .prepare_cached("DELETE FROM inbox_admins WHERE thread_id=?1")?
                        .execute([thread_id])?;
                    count -= removed as i64;
                    changed += removed;
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::inbox::{ParticipantChange, ThreadMeta};

    fn set(contact: &str, admin: bool) -> AdminUpdate {
        AdminUpdate::Set { thread_id: "42".into(), contact_id: contact.into(), admin }
    }

    #[test]
    fn admins_are_the_members_the_rows_named_and_a_departed_one_is_not_listed() {
        let dir = std::env::temp_dir().join(format!("messengpui-admins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), "7").unwrap();
        store.upsert_threads("7", &[ThreadMeta { thread_id: "42".into(), name: None, kind: 2, encrypted: false,
            last_activity_ms: 5, unread_count: None, has_messages: false }]).unwrap();
        let add = |contact: &str| ParticipantChange::Add { thread_id: "42".into(), contact_id: contact.into() };
        store.apply_participants("7", &[add("7"), add("8"), add("9")]).unwrap();
        let admins = |store: &InboxStore| {
            let info = store.chat_info("7", "42").unwrap().unwrap();
            let listed: Vec<String> =
                info.members.iter().filter(|m| m.admin).map(|m| m.contact_id.clone()).collect();
            (info.admin, listed)
        };
        assert_eq!(admins(&store), (false, vec![]));
        assert_eq!(store.apply_admins("7", &[set("7", true), set("8", true), set("8", true)]).unwrap(), 2);
        assert_eq!(admins(&store), (true, vec!["7".into(), "8".into()]));
        assert_eq!(store.apply_admins("7", &[set("7", false), set("9", false)]).unwrap(), 1);
        assert_eq!(admins(&store), (false, vec!["8".into()]));
        // A role kept for someone who is no longer listed gives nobody anything.
        store.apply_participants("7", &[ParticipantChange::Remove { thread_id: "42".into(), contact_id: "8".into() }])
            .unwrap();
        assert_eq!(admins(&store), (false, vec![]));
        // In order: a clear forgets what came before it and keeps what follows.
        store.apply_admins("7", &[set("7", true), AdminUpdate::Clear { thread_id: "42".into() }, set("9", true)])
            .unwrap();
        assert_eq!(admins(&store), (false, vec!["9".into()]));
        assert!(store.apply_admins("8", &[]).is_err());
        assert!(store.apply_admins("7", &[set("", true)]).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
