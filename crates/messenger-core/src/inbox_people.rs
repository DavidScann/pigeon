//! People to offer before anything is typed, from the chats saved on this device.
//!
//! One-to-one chats come first, newest first, then (for picking group members) the
//! people of recent group chats. Nothing is requested and nothing is written. Names
//! are personal data: nothing here logs, formats or returns one outside a result value.

use super::{
    InboxReader, InboxStore, MAX_NAME_BYTES, StorageError, ThreadList, ThreadMeta, blocks, directory, error, folders,
    read_progress, threads_schema, valid_id,
};
use rusqlite::{Transaction, params};
use std::{collections::HashSet, path::Path};

/// Most people one call returns.
pub const MAX_SUGGESTED: usize = 30;
/// Chats looked at, newest first. Older ones are not suggested from.
const SCANNED_CHATS: usize = 100;
/// Members looked at in one group.
const GROUP_MEMBERS: i64 = 50;

/// Most people the list to share a card from holds.
pub const MAX_SAVED_PEOPLE: usize = 1_000;

/// Every person saved here with a name, by name: ID and name. Never the account itself.
fn saved_people(tx: &Transaction<'_>, account: &str) -> Result<Vec<(String, String)>, StorageError> {
    read_progress(tx, account)?;
    if !directory::available(tx)? {
        return Ok(Vec::new());
    }
    let mut people = tx
        .prepare("SELECT contact_id,name FROM inbox_contacts WHERE name IS NOT NULL AND contact_id<>?1")?
        .query_map([account], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    people.retain(|(id, name)| usable(name, id));
    people.sort_by_cached_key(|(id, name)| (name.to_lowercase(), id.clone()));
    people.truncate(MAX_SAVED_PEOPLE);
    Ok(people)
}

impl InboxReader {
    /// The people a contact card can be picked from.
    pub fn saved_people(&mut self, path: &Path, account: &str) -> Result<Vec<(String, String)>, StorageError> {
        self.read_checked(path, account, |tx| saved_people(tx, account))
    }
}

/// Most shared groups one person's page lists.
pub const MAX_SHARED_GROUPS: i64 = 50;

/// What this device has saved about one person.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    /// Empty when no name is saved.
    pub name: String,
    pub blocked: bool,
    /// Group chats that both the account and the person are in, newest first: ID and title
    /// (empty when the chat has none). Requests, spam and hidden chats are left out.
    pub groups: Vec<(String, String)>,
}

fn person(tx: &Transaction<'_>, account: &str, id: &str) -> Result<Person, StorageError> {
    valid_id(id)?;
    read_progress(tx, account)?;
    let mut found = Person::default();
    if !directory::available(tx)? || threads_schema(tx)?.is_none() {
        return Ok(found);
    }
    found.name = directory::name_of(tx, id)?.filter(|name| usable(name, id)).unwrap_or_default();
    found.blocked = blocks::contains(tx, id)?;
    if id == account {
        return Ok(found);
    }
    // A plain group, or an encrypted one.
    let mut shared = tx.prepare(
        "SELECT t.thread_id FROM inbox_participants p
         JOIN inbox_participants me ON me.thread_id=p.thread_id AND me.contact_id=?2
         JOIN inbox_threads t ON t.thread_id=p.thread_id
         WHERE p.contact_id=?1 AND ((t.encrypted=0 AND t.kind=2) OR (t.encrypted=1 AND t.kind=16))
         ORDER BY t.last_activity_ms DESC, t.thread_id LIMIT ?3",
    )?;
    let threads = shared
        .query_map(params![id, account, MAX_SHARED_GROUPS], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for thread in threads {
        if !folders::read(tx, &thread)?.reachable() {
            continue;
        }
        let Some(meta) = super::read_thread(tx, &thread)? else { continue };
        let title = InboxStore::thread_title(tx, account, &thread, meta.kind, meta.name)?.unwrap_or_default();
        found.groups.push((thread, title));
    }
    Ok(found)
}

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

    /// One person's saved name and the groups shared with them. Reads only what is saved here.
    pub fn person(&mut self, path: &Path, account: &str, id: &str) -> Result<Person, StorageError> {
        self.read_checked(path, account, |tx| person(tx, account, id))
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

#[cfg(test)]
mod saved_tests {
    use super::*;
    use crate::sqlite::inbox::ContactName;

    #[test]
    fn every_named_person_is_listed_by_name_and_never_the_account() {
        let dir = std::env::temp_dir().join(format!("messengpui-saved-people-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("db");
        let mut store = InboxStore::open(&db, "1").unwrap();
        let people = [("1", Some("Me")), ("8", Some("zed")), ("9", Some("Amy")), ("10", None), ("11", Some("11"))];
        store
            .upsert_contacts(
                "1",
                &people.map(|(id, name)| ContactName { contact_id: id.into(), name: name.map(Into::into) }),
            )
            .unwrap();
        let found = InboxReader::default().saved_people(&db, "1").unwrap();
        let expected: Vec<(String, String)> = [("9", "Amy"), ("8", "zed")].map(|(a, b)| (a.into(), b.into())).into();
        assert_eq!(found, expected);
        assert!(InboxReader::default().saved_people(&db, "2").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
