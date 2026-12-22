//! Who the account has blocked, as the server's successful status rows say.
//!
//! Nothing else puts a person here or takes one out. A chat moving folders, a
//! failed request or an unanswered one change nothing. The table lives in the
//! account's inbox file and is not touched when a chat is deleted.

use super::{InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior, params};

pub(super) const BLOCKED_TABLE: &str =
    "CREATE TABLE inbox_blocked(contact_id TEXT NOT NULL PRIMARY KEY) STRICT";

/// Most rows accepted by one call.
pub const MAX_BLOCK_UPDATES: usize = 1_000;
const MAX_BLOCKED_ROWS: i64 = 10_000;

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !state::exact(tx, "inbox_blocked", BLOCKED_TABLE)? {
        tx.execute_batch(BLOCKED_TABLE)?;
    }
    Ok(())
}

/// False for a store from before the table.
pub(super) fn contains(connection: &Connection, contact: &str) -> Result<bool, StorageError> {
    if !state::exact(connection, "inbox_blocked", BLOCKED_TABLE)? {
        return Ok(false);
    }
    Ok(connection
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_blocked WHERE contact_id=?1)")?
        .query_row([contact], |r| r.get(0))?)
}

/// The other person of a one-to-one chat and whether the account blocked them.
/// `None` for a group, or while the other person is not known.
///
/// The person comes from a participant list of exactly the account and one
/// other. A plain one-to-one can be saved before its list; its thread key is the
/// other person's ID, which is used only to honor a block already stored.
pub(super) fn other_person(
    connection: &Connection,
    account: &str,
    thread: &str,
    kind: i64,
    encrypted: bool,
) -> Result<Option<(String, bool)>, StorageError> {
    if !matches!((encrypted, kind), (false, 1) | (true, 15)) {
        return Ok(None);
    }
    let members = connection
        .prepare_cached("SELECT contact_id FROM inbox_participants WHERE thread_id=?1 LIMIT 3")?
        .query_map([thread], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let listed = match members.as_slice() {
        [a, b] if a == account && b != account => Some(b),
        [a, b] if b == account && a != account => Some(a),
        _ => None,
    };
    if let Some(other) = listed {
        return Ok(Some((other.clone(), contains(connection, other)?)));
    }
    let by_key = !encrypted && thread != account && contains(connection, thread)?;
    Ok(by_key.then(|| (thread.to_owned(), true)))
}

impl InboxStore {
    /// Record blocks (true) and unblocks in order, the last per person wins.
    /// Returns how many rows changed.
    pub fn set_blocked(
        &mut self,
        account: &str,
        updates: &[(String, bool)],
    ) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_BLOCK_UPDATES {
            return Err(error("input_invalid", "Too many block updates"));
        }
        for (contact, _) in updates {
            valid_id(contact)?;
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !state::exact(&tx, "inbox_blocked", BLOCKED_TABLE)? {
            return Err(error("schema_unsupported", "Blocked people unavailable"));
        }
        // Only the final state of each person is compared with the saved one, so a batch
        // that changes and restores it reports no change.
        let last: std::collections::BTreeMap<_, _> = updates
            .iter()
            .map(|(contact, blocked)| (contact.as_str(), *blocked))
            .collect();
        let mut count: i64 =
            tx.query_row("SELECT count(*) FROM inbox_blocked", [], |r| r.get(0))?;
        let mut changed = 0;
        for (contact, blocked) in last {
            if !blocked {
                let removed =
                    tx.execute("DELETE FROM inbox_blocked WHERE contact_id=?1", [contact])?;
                count -= removed as i64;
                changed += removed;
            } else if count < MAX_BLOCKED_ROWS {
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO inbox_blocked(contact_id) VALUES(?1)",
                    params![contact],
                )?;
                count += inserted as i64;
                changed += inserted;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    pub fn is_blocked(&self, account: &str, contact: &str) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(contact)?;
        contains(&self.connection, contact)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::inbox::{
        InboxReader, ParticipantChange, PlainRemoval, ThreadFolder, ThreadMeta,
    };
    use std::path::PathBuf;

    struct Dir(PathBuf);
    impl Dir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("messengpui-blocks-{label}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn thread(id: &str, kind: i64, encrypted: bool) -> ThreadMeta {
        ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 10,
            unread_count: None,
            has_messages: false,
        }
    }

    fn members(store: &mut InboxStore, thread: &str, contacts: &[&str]) {
        let changes: Vec<_> = contacts
            .iter()
            .map(|contact| ParticipantChange::Add {
                thread_id: thread.into(),
                contact_id: (*contact).into(),
            })
            .collect();
        store.apply_participants("1", &changes).unwrap();
    }

    fn block(store: &mut InboxStore, contact: &str, on: bool) -> usize {
        store.set_blocked("1", &[(contact.into(), on)]).unwrap()
    }

    #[test]
    fn blocks_persist_per_account_and_outlive_a_deleted_chat() {
        let dir = Dir::new("persist");
        let db = dir.0.join("db");
        let mut store = InboxStore::open(&db, "1").unwrap();
        store.upsert_threads("1", &[thread("8", 1, false)]).unwrap();
        assert_eq!(block(&mut store, "8", true), 1);
        assert_eq!(block(&mut store, "8", true), 0);
        assert!(store.is_blocked("1", "8").unwrap());
        assert!(store.is_blocked("2", "8").is_err());
        assert!(store.set_blocked("2", &[("8".into(), false)]).is_err());
        assert!(InboxStore::open(&db, "2").is_err());
        let both = [("8".to_owned(), false), ("8".to_owned(), true)];
        assert_eq!(store.set_blocked("1", &both).unwrap(), 0);
        store
            .remove_plain("1", &[PlainRemoval::Thread { thread: "8" }])
            .unwrap();
        drop(store);
        let mut store = InboxStore::open(&db, "1").unwrap();
        assert!(store.is_blocked("1", "8").unwrap());
        // Another account keeps its own file and starts with nobody.
        let other = InboxStore::open(&dir.0.join("other"), "2").unwrap();
        assert!(!other.is_blocked("2", "8").unwrap());
        assert_eq!(block(&mut store, "8", false), 1);
        assert!(!store.is_blocked("1", "8").unwrap());
    }

    #[test]
    fn a_route_and_chat_info_report_only_the_other_person_of_a_one_to_one() {
        let dir = Dir::new("route");
        let db = dir.0.join("db");
        let mut store = InboxStore::open(&db, "1").unwrap();
        store
            .upsert_threads(
                "1",
                &[
                    thread("8", 1, false),
                    thread("500", 15, true),
                    thread("600", 2, false),
                    thread("700", 16, true),
                ],
            )
            .unwrap();
        members(&mut store, "8", &["1", "8"]);
        members(&mut store, "500", &["1", "9"]);
        members(&mut store, "600", &["1", "8"]);
        members(&mut store, "700", &["1", "9"]);
        let blocked = |store: &InboxStore, id: &str| store.thread_route("1", id).unwrap().blocked;
        for id in ["8", "500", "600", "700"] {
            assert!(!blocked(&store, id), "{id}");
        }
        block(&mut store, "8", true);
        block(&mut store, "9", true);
        assert!(blocked(&store, "8"));
        assert!(blocked(&store, "500"));
        assert!(!blocked(&store, "600"), "a group is not one person");
        assert!(!blocked(&store, "700"), "a group is not one person");
        let info = InboxReader::default()
            .chat_info(&db, "1", "500")
            .unwrap()
            .unwrap();
        assert_eq!(
            (info.peer.as_deref(), info.blocked, info.folder),
            (Some("9"), true, ThreadFolder::Inbox)
        );
        assert!(!format!("{info:?}").contains('9'));
        let group = store.chat_info("1", "600").unwrap().unwrap();
        assert_eq!((group.peer, group.blocked), (None, false));
        store
            .set_thread_folders("1", &[("8".to_owned(), ThreadFolder::Requests)])
            .unwrap();
        assert_eq!(
            store.chat_info("1", "8").unwrap().unwrap().folder,
            ThreadFolder::Requests
        );
        block(&mut store, "9", false);
        assert!(!blocked(&store, "500"));
    }

    #[test]
    fn a_one_to_one_without_its_list_honors_only_a_stored_block_of_its_key() {
        let dir = Dir::new("unlisted");
        let db = dir.0.join("db");
        let mut store = InboxStore::open(&db, "1").unwrap();
        store
            .upsert_threads("1", &[thread("8", 1, false), thread("500", 15, true)])
            .unwrap();
        let info = store.chat_info("1", "8").unwrap().unwrap();
        assert_eq!(
            (info.peer, info.blocked),
            (None, false),
            "nobody to block yet"
        );
        block(&mut store, "8", true);
        block(&mut store, "500", true);
        let info = store.chat_info("1", "8").unwrap().unwrap();
        assert_eq!((info.peer.as_deref(), info.blocked), (Some("8"), true));
        assert!(store.thread_route("1", "8").unwrap().blocked);
        // An encrypted thread's key is not the other person's ID.
        assert!(!store.thread_route("1", "500").unwrap().blocked);
    }

    #[test]
    fn a_foreign_blocked_table_is_refused() {
        let dir = Dir::new("foreign");
        let db = dir.0.join("db");
        drop(InboxStore::open(&db, "1").unwrap());
        let raw = rusqlite::Connection::open(&db).unwrap();
        raw.execute_batch("DROP TABLE inbox_blocked; CREATE TABLE inbox_blocked(contact_id TEXT)")
            .unwrap();
        drop(raw);
        assert!(InboxStore::open(&db, "1").is_err());
    }
}
