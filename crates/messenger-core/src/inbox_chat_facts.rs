//! A plain chat's invite link, whether an admin must approve new members, and whether a
//! disappearing timer is set, as the server's rows say.
//!
//! One additive table. A store without it, or a chat the rows never spoke of, has none of the
//! three. The timer's unit is unknown: it only says that disappearing messages are on, keeps the
//! chat's photos out of the gallery, and **never removes a message**. The invite link lets anyone
//! join, so nothing here logs or formats it.

use super::{InboxReader, InboxStore, StorageError, error, read_progress, state, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::{collections::HashSet, path::Path};

pub(super) const DDL: &str = "CREATE TABLE inbox_chat_facts(thread_id TEXT NOT NULL PRIMARY KEY,invite TEXT NOT NULL,approval INTEGER CHECK(approval IN (0,1)),disappearing INTEGER CHECK(disappearing IN (0,1))) STRICT";

/// Most updates accepted by one call.
pub const MAX_FACT_UPDATES: usize = 100_000;
/// Most chats kept. One past the cap is dropped, never an error.
const MAX_FACT_ROWS: i64 = 20_000;
const MAX_INVITE_BYTES: usize = 1_024;

/// One change to what is known, applied in the order given.
#[derive(Clone, PartialEq, Eq)]
pub enum FactUpdate {
    /// `None` when the link is off.
    Invite { thread_id: String, link: Option<String> },
    Approval { thread_id: String, on: bool },
    Disappearing { thread_id: String, on: bool },
    Forget { thread_id: String },
}

/// What is known about one chat.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Facts {
    /// Empty when there is no link to show.
    pub invite: String,
    pub approval: Option<bool>,
    pub disappearing: bool,
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_chat_facts", DDL)
}

pub(super) fn read(connection: &Connection, thread: &str) -> Result<Facts, StorageError> {
    if !available(connection)? {
        return Ok(Facts::default());
    }
    Ok(connection
        .prepare_cached("SELECT invite,approval,disappearing FROM inbox_chat_facts WHERE thread_id=?1")?
        .query_row([thread], |r| {
            Ok(Facts {
                invite: r.get(0)?,
                approval: r.get(1)?,
                disappearing: r.get::<_, Option<bool>>(2)? == Some(true),
            })
        })
        .optional()?
        .unwrap_or_default())
}

impl InboxStore {
    /// Apply chat facts in order, all or nothing. Returns how many stored rows changed.
    pub fn apply_chat_facts(&mut self, account: &str, updates: &[FactUpdate]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_FACT_UPDATES {
            return Err(error("input_invalid", "Too many chat updates"));
        }
        for update in updates {
            match update {
                FactUpdate::Invite { thread_id, link } => {
                    valid_id(thread_id)?;
                    if link.as_ref().is_some_and(|l| l.is_empty() || l.len() > MAX_INVITE_BYTES) {
                        return Err(error("input_invalid", "Invalid invite link"));
                    }
                }
                FactUpdate::Approval { thread_id, .. }
                | FactUpdate::Disappearing { thread_id, .. }
                | FactUpdate::Forget { thread_id } => valid_id(thread_id)?,
            }
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Chat details are unavailable"));
        }
        let mut count: i64 = tx.query_row("SELECT count(*) FROM inbox_chat_facts", [], |r| r.get(0))?;
        let mut changed = 0;
        for update in updates {
            let (thread, column, value): (&str, &str, rusqlite::types::Value) = match update {
                FactUpdate::Invite { thread_id, link } => {
                    (thread_id, "invite", link.clone().unwrap_or_default().into())
                }
                FactUpdate::Approval { thread_id, on } => (thread_id, "approval", i64::from(*on).into()),
                FactUpdate::Disappearing { thread_id, on } => (thread_id, "disappearing", i64::from(*on).into()),
                FactUpdate::Forget { thread_id } => {
                    let removed = tx
                        .prepare_cached("DELETE FROM inbox_chat_facts WHERE thread_id=?1")?
                        .execute([thread_id])?;
                    count -= removed as i64;
                    changed += removed;
                    continue;
                }
            };
            if count < MAX_FACT_ROWS {
                count += tx
                    .prepare_cached("INSERT OR IGNORE INTO inbox_chat_facts(thread_id,invite) VALUES(?1,'')")?
                    .execute([thread])? as i64;
            }
            changed += tx
                .prepare_cached(&format!(
                    "UPDATE inbox_chat_facts SET {column}=?2 WHERE thread_id=?1 AND {column} IS NOT ?2"
                ))?
                .execute(params![thread, value])?;
        }
        tx.commit()?;
        Ok(changed)
    }
}

impl InboxStore {
    /// Every chat with an invite link to show, and that link. For finding the chat a link leads
    /// to. The links let anyone join, so a caller must not log them.
    pub fn invite_chats(&self) -> Result<Vec<(String, String)>, StorageError> {
        invites(&self.connection)
    }

    /// The chats whose participant list names the account.
    pub fn listed_chats(&self, account: &str) -> Result<HashSet<String>, StorageError> {
        if !state::exact(&self.connection, "inbox_participants", super::directory::PARTICIPANTS_TABLE)? {
            return Ok(HashSet::new());
        }
        Ok(self
            .connection
            .prepare_cached("SELECT thread_id FROM inbox_participants WHERE contact_id=?1")?
            .query_map([account], |r| r.get(0))?
            .collect::<Result<HashSet<String>, _>>()?)
    }
}

impl InboxReader {
    /// [`InboxStore::invite_chats`] for a look made off the socket thread.
    pub fn invite_chats(&mut self, path: &Path, account: &str) -> Result<Vec<(String, String)>, StorageError> {
        self.read_checked(path, account, |tx| invites(tx))
    }
}

fn invites(connection: &Connection) -> Result<Vec<(String, String)>, StorageError> {
    if !available(connection)? {
        return Ok(Vec::new());
    }
    Ok(connection
        .prepare_cached("SELECT thread_id,invite FROM inbox_chat_facts WHERE invite<>''")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite(link: Option<&str>) -> FactUpdate {
        FactUpdate::Invite { thread_id: "42".into(), link: link.map(str::to_owned) }
    }

    #[test]
    fn facts_change_one_at_a_time_and_are_forgotten_with_the_chat() {
        let root = std::env::temp_dir().join(format!("chat-facts-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut store = InboxStore::open(&root.join("inbox.sqlite"), "7").unwrap();
        let facts = |store: &InboxStore| read(&store.connection, "42").unwrap();
        assert!(facts(&store) == Facts::default());
        let link = "https://example.org/j/x";
        assert!(store.apply_chat_facts("7", &[invite(Some(link))]).unwrap() > 0);
        assert!(facts(&store) == Facts { invite: link.into(), approval: None, disappearing: false });
        store
            .apply_chat_facts("7", &[
                FactUpdate::Approval { thread_id: "42".into(), on: true },
                FactUpdate::Disappearing { thread_id: "42".into(), on: true },
            ])
            .unwrap();
        assert!(facts(&store) == Facts { invite: link.into(), approval: Some(true), disappearing: true });
        assert_eq!(store.apply_chat_facts("7", &[invite(Some(link))]).unwrap(), 0);
        store.apply_chat_facts("7", &[invite(None)]).unwrap();
        assert!(facts(&store) == Facts { invite: String::new(), approval: Some(true), disappearing: true });
        store.apply_chat_facts("7", &[FactUpdate::Forget { thread_id: "42".into() }]).unwrap();
        assert!(facts(&store) == Facts::default());
        assert!(store.apply_chat_facts("8", &[]).is_err());
        assert!(store.apply_chat_facts("7", &[invite(Some(""))]).is_err());
        std::fs::remove_dir_all(&root).ok();
    }
}
