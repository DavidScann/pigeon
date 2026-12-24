//! Who the account restricted, and the one check for what a chat may be told.
//!
//! `inbox_restricted` changes only on an answer to a request made here: see
//! `web_connector/manage.rs`. No contact row, folder row or failed or unanswered request puts a
//! person in or takes one out. A restriction made on another device is therefore not known.
//!
//! A restriction takes the one-to-one chat out of the main and unread lists, silences its
//! notifications and, through [`InboxStore::may_share_activity`], holds back read receipts and
//! typing signals. It never stops a message from arriving, being saved or being written, and
//! groups are not touched. Where the person is also blocked, the block is what shows.

use super::{InboxReader, InboxStore, StorageError, blocks, directory, error, folders, read_progress, state, valid_id};
use rusqlite::{Connection, Transaction, TransactionBehavior};
use std::{collections::HashSet, path::Path};

pub(super) const DDL: &str = "CREATE TABLE inbox_restricted(contact_id TEXT NOT NULL PRIMARY KEY) STRICT";

/// People a restriction was asked for that got no clear answer. It may have happened, so nothing is
/// shared with them; nothing else changes. An answer that settles it takes them out.
const DOUBT_DDL: &str = "CREATE TABLE inbox_restriction_doubts(contact_id TEXT NOT NULL PRIMARY KEY) STRICT";

/// Most people the list of restricted people shows.
pub const MAX_LISTED_RESTRICTED: usize = 500;
const MAX_RESTRICTED_ROWS: i64 = 10_000;

/// One restricted person: ID, saved name (empty when none) and their one-to-one chat (empty when
/// none is saved).
#[derive(Clone, PartialEq, Eq)]
pub struct RestrictedPerson {
    pub contact_id: String,
    pub name: String,
    pub thread_id: String,
}

impl std::fmt::Debug for RestrictedPerson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RestrictedPerson").finish_non_exhaustive()
    }
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    if !state::exact(tx, "inbox_restriction_doubts", DOUBT_DDL)? {
        tx.execute_batch(DOUBT_DDL)?;
    }
    Ok(())
}

/// False for a store that has not been migrated: nobody is restricted in it.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_restricted", DDL)
}

/// The rows of `inbox_restricted` that stand for the chat `thread`, an SQL expression: the person
/// whose ID is the chat's own, as a plain one-to-one's is, or one listed in a one-to-one. A group's
/// ID is nobody's. Every interpolated value is a constant of this crate.
fn rows_for(thread: &str) -> String {
    format!(
        "SELECT 1 FROM inbox_restricted x WHERE (x.contact_id={thread} OR x.contact_id IN
         (SELECT p.contact_id FROM inbox_threads h JOIN inbox_participants p ON p.thread_id=h.thread_id
          WHERE h.thread_id={thread} AND h.kind IN (1,15)))"
    )
}

/// An SQL condition on `thread`: a chat whose restriction shows, which a block of the person
/// takes over. Use only where [`available`] is true.
pub(super) fn shown(thread: &str) -> String {
    format!(
        "EXISTS({} AND NOT EXISTS(SELECT 1 FROM inbox_blocked b WHERE b.contact_id=x.contact_id))",
        rows_for(thread)
    )
}

/// [`shown`] for a column of a list query, as one set built once for the whole statement rather than
/// a lookup for every row: the chats of the unblocked restricted people, and the one-to-one chats they
/// are in. It starts from the few restricted people and finds their chats in `inbox_participants_contact`,
/// so it costs the same however many chats are listed. `thread` may be any column of the outer query; it
/// stays outside the set, so no alias in it can capture one of its own. Use only where [`available`] is
/// true. The pinned section does not use it: see [`shown_pinned`].
pub(super) fn shown_among(thread: &str) -> String {
    format!(
        "{thread} IN (SELECT x.contact_id FROM inbox_restricted x
           WHERE NOT EXISTS(SELECT 1 FROM inbox_blocked b WHERE b.contact_id=x.contact_id)
           UNION SELECT pp.thread_id FROM inbox_restricted x
           CROSS JOIN inbox_participants pp ON pp.contact_id=x.contact_id
           CROSS JOIN inbox_threads hh ON hh.thread_id=pp.thread_id AND hh.kind IN (1,15)
           WHERE NOT EXISTS(SELECT 1 FROM inbox_blocked b WHERE b.contact_id=x.contact_id))"
    )
}

/// What [`shown`] has always meant for the pinned section of the main list, whose chat column is
/// `p.thread_id`. There the `p` of `inbox_participants` inside `shown` takes the place of the pinned
/// chat's `p`, so the one-to-one test never looks at the chat: a restricted person who is in any
/// one-to-one chat counts for every pinned chat. This keeps exactly that reading. It looks each
/// restricted person up in `inbox_participants_contact` instead of listing every participant of every
/// one-to-one chat first.
pub(super) fn shown_pinned() -> String {
    "EXISTS(SELECT 1 FROM inbox_restricted x WHERE (x.contact_id=p.thread_id OR EXISTS(
           SELECT 1 FROM inbox_participants pp CROSS JOIN inbox_threads hh ON hh.thread_id=pp.thread_id
            WHERE pp.contact_id=x.contact_id AND hh.kind IN (1,15)))
        AND NOT EXISTS(SELECT 1 FROM inbox_blocked b WHERE b.contact_id=x.contact_id))"
        .to_owned()
}

/// Whether the restriction of this chat shows.
pub(super) fn is_shown(connection: &Connection, thread: &str) -> Result<bool, StorageError> {
    if !available(connection)? {
        return Ok(false);
    }
    Ok(connection
        .prepare_cached(&format!("SELECT {}", shown("?1")))?
        .query_row([thread], |row| row.get(0))?)
}

/// Whether the chat is with a restricted person at all, blocked or not.
fn holds(connection: &Connection, thread: &str) -> Result<bool, StorageError> {
    if !available(connection)? {
        return Ok(false);
    }
    Ok(connection
        .prepare_cached(&format!("SELECT EXISTS({})", rows_for("?1")))?
        .query_row([thread], |row| row.get(0))?)
}

fn contains(connection: &Connection, contact: &str) -> Result<bool, StorageError> {
    if !available(connection)? {
        return Ok(false);
    }
    Ok(connection
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_restricted WHERE contact_id=?1)")?
        .query_row([contact], |row| row.get(0))?)
}

/// Everyone a restriction is in doubt for. Few: one per unanswered request.
fn doubts(connection: &Connection) -> Result<Vec<String>, StorageError> {
    if !state::exact(connection, "inbox_restriction_doubts", DOUBT_DDL)? {
        return Ok(Vec::new());
    }
    let found = connection
        .prepare_cached("SELECT contact_id FROM inbox_restriction_doubts")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(found)
}

/// The one-to-one chats saved with this person, the most recently active first.
fn chats_with(connection: &Connection, contact: &str) -> Result<Vec<String>, StorageError> {
    let mut statement = connection.prepare_cached(
        "SELECT h.thread_id FROM inbox_threads h WHERE h.kind IN (1,15) AND (h.thread_id=?1
         OR EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=h.thread_id AND p.contact_id=?1))
         ORDER BY h.last_activity_ms DESC,h.thread_id DESC LIMIT 8",
    )?;
    let found = statement.query_map([contact], |row| row.get(0))?.collect::<Result<_, _>>()?;
    Ok(found)
}

fn listed(connection: &Connection) -> Result<Vec<RestrictedPerson>, StorageError> {
    if !available(connection)? {
        return Ok(Vec::new());
    }
    let ids = connection
        .prepare("SELECT contact_id FROM inbox_restricted")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let named = directory::available(connection)?;
    let mut people = Vec::with_capacity(ids.len());
    for contact_id in ids {
        if blocks::contains(connection, &contact_id)? {
            continue;
        }
        let name = if named {
            directory::name_of(connection, &contact_id)?.unwrap_or_default()
        } else {
            String::new()
        };
        let thread_id = chats_with(connection, &contact_id)?.into_iter().next().unwrap_or_default();
        people.push(RestrictedPerson { contact_id, name, thread_id });
    }
    people.sort_by(|a, b| {
        (a.name.is_empty(), a.name.to_lowercase(), &a.contact_id)
            .cmp(&(b.name.is_empty(), b.name.to_lowercase(), &b.contact_id))
    });
    people.truncate(MAX_LISTED_RESTRICTED);
    Ok(people)
}

impl InboxReader {
    /// [`InboxStore::restricted_people`] for the screens.
    pub fn restricted_people(&mut self, path: &Path, account: &str) -> Result<Vec<RestrictedPerson>, StorageError> {
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            listed(tx)
        })
    }
}

impl InboxStore {
    /// Record a confirmed restriction (true) or its end. True when something changed.
    ///
    /// The end of one also brings the person's chat back from the hidden folder, where a
    /// restriction can put it. A later folder row may file it elsewhere again.
    pub fn set_restricted(&mut self, account: &str, contact: &str, restricted: bool) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(contact)?;
        if contact == account {
            return Err(error("input_invalid", "An account cannot restrict itself"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Restricted people unavailable"));
        }
        let changed = if restricted {
            let count: i64 = tx.query_row("SELECT count(*) FROM inbox_restricted", [], |r| r.get(0))?;
            if count >= MAX_RESTRICTED_ROWS && !contains(&tx, contact)? {
                return Err(error("input_invalid", "Too many restricted people"));
            }
            tx.execute("INSERT OR IGNORE INTO inbox_restricted(contact_id) VALUES(?1)", [contact])?
        } else {
            if folders::available(&tx)? && directory::available(&tx)? && contains(&tx, contact)? {
                let mut chats = chats_with(&tx, contact)?;
                chats.push(contact.to_owned());
                for chat in chats {
                    folders::unhide(&tx, &chat)?;
                }
            }
            tx.execute("DELETE FROM inbox_restricted WHERE contact_id=?1", [contact])?
        };
        tx.execute("DELETE FROM inbox_restriction_doubts WHERE contact_id=?1", [contact])?;
        tx.commit()?;
        Ok(changed > 0)
    }

    /// A restriction of this person is about to be asked for. True when none was in doubt before.
    pub fn doubt_restriction(&self, account: &str, contact: &str) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(contact)?;
        Ok(self
            .connection
            .execute("INSERT OR IGNORE INTO inbox_restriction_doubts(contact_id) VALUES(?1)", [contact])?
            > 0)
    }

    /// The restriction in doubt did not happen.
    pub fn settle_restriction_doubt(&self, account: &str, contact: &str) -> Result<(), StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        self.connection.execute("DELETE FROM inbox_restriction_doubts WHERE contact_id=?1", [contact])?;
        Ok(())
    }

    pub fn is_restricted(&self, account: &str, contact: &str) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(contact)?;
        contains(&self.connection, contact)
    }

    /// The restricted people who are not also blocked, by name, unnamed last.
    pub fn restricted_people(&self, account: &str) -> Result<Vec<RestrictedPerson>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        listed(&self.connection)
    }

    /// Whether this chat is with a restricted person, blocked or not.
    pub fn chat_restricted(&self, account: &str, thread: &str) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread)?;
        holds(&self.connection, thread)
    }

    /// **The one check** for whether a read mark or a typing signal may go into this chat. Every
    /// route asks it as the signal leaves. False for a chat in requests, spam or a hidden folder,
    /// for a one-to-one with a blocked or restricted person, and for one with anyone in
    /// `pending` or in doubt: people a restriction was asked for that is not settled yet. An error means
    /// nothing is known, so nothing may be sent.
    pub fn may_share_activity(
        &self,
        account: &str,
        thread: &str,
        pending: &HashSet<String>,
    ) -> Result<bool, StorageError> {
        let route = self.thread_route(account, thread)?;
        if route.held.is_some() || route.blocked || holds(&self.connection, thread)? {
            return Ok(false);
        }
        let doubts = doubts(&self.connection)?;
        let held = |person: &str| pending.contains(person) || doubts.iter().any(|doubt| doubt == person);
        if pending.is_empty() && doubts.is_empty() {
            return Ok(true);
        }
        if held(thread) {
            return Ok(false);
        }
        if !matches!(route.kind, 1 | 15) || !directory::available(&self.connection)? {
            return Ok(true);
        }
        let members = self
            .connection
            .prepare_cached("SELECT contact_id FROM inbox_participants WHERE thread_id=?1")?
            .query_map([thread], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(!members.iter().any(|member| held(member)))
    }
}

#[cfg(test)]
#[path = "inbox_restrictions_tests.rs"]
mod tests;
