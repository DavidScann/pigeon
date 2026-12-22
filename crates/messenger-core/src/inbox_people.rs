//! People to offer before anything is typed, from the chats saved on this device.
//!
//! One-to-one chats come first, newest first, then (for picking group members) the
//! people of recent group chats. Nothing is requested and nothing is written. Names
//! are personal data: nothing here logs, formats or returns one outside a result value.

use super::{
    InboxReader, InboxStore, MAX_NAME_BYTES, StorageError, ThreadList, ThreadMeta, blocks, directory, error,
};
use rusqlite::{Transaction, params};
use std::{collections::HashSet, path::Path};

/// Most people one call returns.
pub const MAX_SUGGESTED: usize = 30;
/// Chats looked at, newest first. Older ones are not suggested from.
const SCANNED_CHATS: usize = 100;
/// Members looked at in one group.
const GROUP_MEMBERS: i64 = 50;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuggestedPerson {
    pub user_id: String,
    pub name: String,
    /// The one-to-one chat with them, or `None` for a person only known from a group.
    pub thread: Option<String>,
}

fn usable(name: &str, id: &str) -> bool {
    !name.trim().is_empty() && name.len() <= MAX_NAME_BYTES && name != id
}

fn suggested(
    tx: &Transaction<'_>, account: &str, group_members: bool, limit: usize,
) -> Result<Vec<SuggestedPerson>, StorageError> {
    let mut found = Vec::new();
    if !directory::available(tx)? {
        return Ok(found);
    }
    // The chat list's own order, without requests, spam, hidden and archived chats.
    let chats: Vec<ThreadMeta> =
        InboxStore::thread_metas_in_transaction(tx, account, ThreadList::Chats, None, SCANNED_CHATS, true)?.threads;
    let mut seen = HashSet::from([account.to_owned()]);
    for chat in &chats {
        if found.len() == limit {
            return Ok(found);
        }
        // `None` for a group and while the other person is not known.
        let Some((id, blocked)) = blocks::other_person(tx, account, &chat.thread_id, chat.kind, chat.encrypted)?
        else {
            continue;
        };
        let Some(name) = chat.name.as_deref().filter(|name| !blocked && usable(name, &id)) else {
            continue;
        };
        if seen.insert(id.clone()) {
            found.push(SuggestedPerson { user_id: id, name: name.to_owned(), thread: Some(chat.thread_id.clone()) });
        }
    }
    if !group_members {
        return Ok(found);
    }
    let mut members = tx.prepare("SELECT contact_id FROM inbox_participants WHERE thread_id=?1 ORDER BY rowid LIMIT ?2")?;
    for chat in chats.iter().filter(|chat| matches!((chat.encrypted, chat.kind), (false, 2) | (true, 16))) {
        let ids = members
            .query_map(params![chat.thread_id, GROUP_MEMBERS], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        // A group the account has left says nothing about who it wants to reach.
        if !ids.iter().any(|id| id == account) {
            continue;
        }
        for id in ids {
            if found.len() == limit {
                return Ok(found);
            }
            if seen.contains(&id) || blocks::contains(tx, &id)? {
                continue;
            }
            let Some(name) = directory::name_of(tx, &id)?.filter(|name| usable(name, &id)) else {
                continue;
            };
            seen.insert(id.clone());
            found.push(SuggestedPerson { user_id: id, name, thread: None });
        }
    }
    Ok(found)
}

impl InboxReader {
    /// At most `limit` people (1 to [`MAX_SUGGESTED`]), each once. Blocked people, people
    /// without a saved name and the account itself are left out.
    pub fn suggested_people(
        &mut self, path: &Path, account: &str, group_members: bool, limit: usize,
    ) -> Result<Vec<SuggestedPerson>, StorageError> {
        if !(1..=MAX_SUGGESTED).contains(&limit) {
            return Err(error("input_invalid", "Invalid number of suggested people"));
        }
        self.read_checked(path, account, |tx| suggested(tx, account, group_members, limit))
    }

    /// The account holder's own saved name, or `None`. A number is never returned as a name.
    pub fn account_name(&mut self, path: &Path, account: &str) -> Result<Option<String>, StorageError> {
        self.read_checked(path, account, |tx| {
            if !directory::available(tx)? {
                return Ok(None);
            }
            Ok(directory::name_of(tx, account)?
                .filter(|name| usable(name, account) && !name.trim().bytes().all(|byte| byte.is_ascii_digit())))
        })
    }
}
