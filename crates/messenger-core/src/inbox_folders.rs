//! Conversations the server keeps outside the inbox.
//!
//! The companion table holds only those threads, so an unlisted thread is in
//! the inbox. That is also what an older store without the table means. Folder
//! names come from public protocol references and have not been seen live, so
//! an unknown name never hides a chat.

use super::{InboxStore, MAX_CHANGES, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub(super) const DDL: &str = "CREATE TABLE inbox_folders(thread_id TEXT PRIMARY KEY,folder INTEGER NOT NULL CHECK(folder BETWEEN 1 AND 4)) STRICT";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThreadFolder {
    #[default]
    Inbox,
    Requests,
    Spam,
    Archived,
    Hidden,
}

impl ThreadFolder {
    /// The server's folder name. `inbox`, `e2ee_cutover` and every name this
    /// build does not know are the inbox, so a new one cannot make a chat vanish.
    pub fn from_server(name: &str) -> Self {
        match name {
            "pending" | "e2ee_cutover_pending" => Self::Requests,
            "spam" | "other" | "e2ee_cutover_other" => Self::Spam,
            "archived" | "e2ee_cutover_archived" => Self::Archived,
            "hidden" | "blocked" | "restricted" => Self::Hidden,
            _ => Self::Inbox,
        }
    }

    /// Whether the account may answer, show that it read, or be notified as in the inbox.
    /// A message request must reveal nothing before it is accepted.
    pub fn reachable(self) -> bool {
        matches!(self, Self::Inbox | Self::Archived)
    }

    /// The stored code. The inbox has no row.
    pub(super) fn code(self) -> Option<i64> {
        match self {
            Self::Inbox => None,
            Self::Requests => Some(1),
            Self::Spam => Some(2),
            Self::Archived => Some(3),
            Self::Hidden => Some(4),
        }
    }

    fn from_code(code: i64) -> Result<Self, StorageError> {
        match code {
            1 => Ok(Self::Requests),
            2 => Ok(Self::Spam),
            3 => Ok(Self::Archived),
            4 => Ok(Self::Hidden),
            _ => Err(error("storage_corrupt", "Invalid stored inbox folder")),
        }
    }
}

/// Which conversations one list shows. Each has its own page cursors.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ThreadList {
    #[default]
    Chats,
    Requests,
    Spam,
    Archived,
    /// The chats of the main list that are unread or marked unread.
    Unread,
}

impl ThreadList {
    pub(super) fn folder(self) -> Option<ThreadFolder> {
        match self {
            Self::Chats | Self::Unread => None,
            Self::Requests => Some(ThreadFolder::Requests),
            Self::Spam => Some(ThreadFolder::Spam),
            Self::Archived => Some(ThreadFolder::Archived),
        }
    }

    /// An SQL condition on `thread` for this list. It runs before any LIMIT and
    /// is one primary key lookup a row. A chat search from Chats also finds
    /// archived conversations. Every interpolated value is a constant.
    pub(super) fn condition(self, thread: &str, searching: bool, stored: bool) -> String {
        let row = |extra: String| format!("EXISTS(SELECT 1 FROM inbox_folders f WHERE f.thread_id={thread}{extra})");
        match self.folder().and_then(ThreadFolder::code) {
            // A store without the table has everything in the inbox.
            None if !stored => "1".into(),
            Some(_) if !stored => "0".into(),
            None if searching => format!("NOT {}", row(format!(
                " AND f.folder<>{}", ThreadFolder::Archived.code().unwrap_or_default()))),
            None => format!("NOT {}", row(String::new())),
            Some(code) => row(format!(" AND f.folder={code}")),
        }
    }
}

pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_folders", DDL)
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

/// The folder of one thread, within the caller's snapshot.
pub(super) fn read(connection: &Connection, thread: &str) -> Result<ThreadFolder, StorageError> {
    if !available(connection)? {
        return Ok(ThreadFolder::Inbox);
    }
    connection
        .query_row("SELECT folder FROM inbox_folders WHERE thread_id=?1", [thread], |r| r.get(0))
        .optional()?
        .map_or(Ok(ThreadFolder::Inbox), ThreadFolder::from_code)
}

/// Take a chat out of the hidden folder. Any other folder stays as it is.
pub(super) fn unhide(tx: &Transaction<'_>, thread: &str) -> Result<(), StorageError> {
    tx.prepare_cached("DELETE FROM inbox_folders WHERE thread_id=?1 AND folder=4")?.execute([thread])?;
    Ok(())
}

impl InboxStore {
    /// Apply folder changes in order, so the last one for a thread wins. A
    /// thread need not be known yet, and an unusable thread ID is ignored.
    /// Returns how many rows changed.
    pub fn set_thread_folders(
        &mut self,
        account: &str,
        changes: &[(String, ThreadFolder)],
    ) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if changes.len() > MAX_CHANGES {
            return Err(error("input_invalid", "Too many inbox folder changes"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox folders are unavailable"));
        }
        // Only the final folder of each thread is compared with the saved one, so a batch
        // that leaves and returns reports no change.
        let mut last = std::collections::BTreeMap::new();
        for (thread, folder) in changes.iter().filter(|(thread, _)| valid_id(thread).is_ok()) {
            last.insert(thread.as_str(), *folder);
        }
        let mut changed = 0;
        for (thread, folder) in last {
            if folder == ThreadFolder::Archived {
                super::pinned_chats::forget(&tx, thread)?;
            }
            changed += match folder.code() {
                None => tx
                    .prepare_cached("DELETE FROM inbox_folders WHERE thread_id=?1")?
                    .execute([thread])?,
                Some(code) => tx
                    .prepare_cached(
                        "INSERT INTO inbox_folders(thread_id,folder) VALUES(?1,?2)
                         ON CONFLICT(thread_id) DO UPDATE SET folder=?2 WHERE folder<>?2",
                    )?
                    .execute(params![thread, code])?,
            };
        }
        tx.commit()?;
        Ok(changed)
    }

    /// The folder of a thread; the inbox when nothing says otherwise.
    pub fn thread_folder(&self, account: &str, thread: &str) -> Result<ThreadFolder, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        let folder = read(&tx, thread)?;
        tx.commit()?;
        Ok(folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_list_asks_the_folder_primary_key_once_a_row() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(DDL).unwrap();
        db.execute_batch("CREATE TABLE heads(thread_id TEXT PRIMARY KEY,activity INTEGER)").unwrap();
        for list in [ThreadList::Chats, ThreadList::Requests, ThreadList::Spam, ThreadList::Archived] {
            for searching in [false, true] {
                let condition = list.condition("heads.thread_id", searching, true);
                let plan: Vec<String> = db
                    .prepare(&format!("EXPLAIN QUERY PLAN SELECT thread_id FROM heads WHERE {condition}"))
                    .unwrap()
                    .query_map([], |row| row.get(3))
                    .unwrap()
                    .collect::<Result<_, _>>()
                    .unwrap();
                assert!(
                    plan.iter().any(|step| step.starts_with("SEARCH f ") && step.contains("(thread_id=?)")),
                    "{list:?} {searching}: {plan:?}"
                );
                assert!(!plan.iter().any(|step| step.starts_with("SCAN f")), "{plan:?}");
            }
        }
    }
}
