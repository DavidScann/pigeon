//! What a message says beyond its text: a shared place, a poll's question and options, a contact
//! card, and the text a message had before it was edited.
//!
//! Four additive tables sit beside `inbox_messages`, keyed by message ID, so a chat that is
//! moved or adopted keeps them. Triggers remove a message's rows with the message itself and on
//! unsend, whichever code path does it, also in an app version from before these tables. Every
//! writable open drops rows whose message is gone or unsent, and every read skips an unsent one.
//! A disappearing message is removed like any other, and a read refuses to answer while one is
//! due. Log out keeps the saved messages, and so their places and polls; it removes the earlier
//! texts with [`InboxStore::forget_earlier`].
//!
//! Places, polls, contact cards and earlier texts are personal data: nothing here logs or formats one.

use super::{
    InboxReader, InboxStore, MessageDetail, StorageError, error, read_progress, state, threads_schema, valid_id,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::HashMap;
use std::path::Path;

pub(super) const PLACES: &str = "CREATE TABLE inbox_places(message_id TEXT PRIMARY KEY,live INTEGER NOT NULL CHECK(live IN (0,1)),latitude_e7 INTEGER NOT NULL CHECK(latitude_e7 BETWEEN -900000000 AND 900000000),longitude_e7 INTEGER NOT NULL CHECK(longitude_e7 BETWEEN -1800000000 AND 1800000000),name TEXT NOT NULL,address TEXT NOT NULL) STRICT";
pub(super) const POLLS: &str = "CREATE TABLE inbox_poll_texts(message_id TEXT PRIMARY KEY,question TEXT NOT NULL,options TEXT NOT NULL) STRICT";
pub(super) const EARLIER: &str = "CREATE TABLE inbox_earlier_texts(message_id TEXT NOT NULL,body TEXT NOT NULL,replaced_ms INTEGER NOT NULL CHECK(replaced_ms>=0)) STRICT";
pub(super) const CONTACTS: &str = "CREATE TABLE inbox_shared_contacts(message_id TEXT PRIMARY KEY,name TEXT NOT NULL,details TEXT NOT NULL) STRICT";
const EARLIER_INDEX: &str = "CREATE INDEX inbox_earlier_texts_message ON inbox_earlier_texts(message_id)";

const GONE: &str = "BEGIN DELETE FROM inbox_places WHERE message_id=NEW_ID; DELETE FROM inbox_poll_texts WHERE message_id=NEW_ID; DELETE FROM inbox_earlier_texts WHERE message_id=NEW_ID; END";

/// Contact cards have triggers of their own: the ones above are stored in databases already, and a
/// stored definition that differs from the code's refuses the whole database.
const CONTACT_GONE: &str = "BEGIN DELETE FROM inbox_shared_contacts WHERE message_id=NEW_ID; END";

/// The triggers, by name, as they are stored.
fn triggers() -> [(&'static str, String); 6] {
    let body = |id: &str| GONE.replace("NEW_ID", id);
    let contact = |id: &str| CONTACT_GONE.replace("NEW_ID", id);
    let on = |name: &'static str, when: &str, body: String| (name, format!("CREATE TRIGGER {name} AFTER {when} {body}"));
    const DELETE: &str = "DELETE ON inbox_messages";
    const ADDED: &str = "INSERT ON inbox_message_state WHEN NEW.unsent=1";
    const SET: &str = "UPDATE OF unsent ON inbox_message_state WHEN NEW.unsent=1";
    [
        on("inbox_readable_deleted", DELETE, body("OLD.id")),
        on("inbox_readable_unsent_added", ADDED, body("NEW.message_id")),
        on("inbox_readable_unsent_set", SET, body("NEW.message_id")),
        on("inbox_contact_deleted", DELETE, contact("OLD.id")),
        on("inbox_contact_unsent_added", ADDED, contact("NEW.message_id")),
        on("inbox_contact_unsent_set", SET, contact("NEW.message_id")),
    ]
}

/// Most earlier texts kept for one message. The oldest makes room.
pub const MAX_EARLIER_PER_MESSAGE: i64 = 10;
/// Most rows kept in each table. The oldest saved row makes room.
const MAX_ROWS: i64 = 20_000;
const MAX_EARLIER_ROWS: i64 = 20_000;
/// Longest place name, address or poll option, and longest question, in bytes. The protocol
/// layer cuts them shorter; this refuses anything that did not come through it.
const MAX_LINE_BYTES: usize = 1_300;
pub const MAX_OPTIONS: usize = 32;
/// Most numbers and addresses of one contact card.
pub const MAX_CONTACT_DETAILS: usize = 8;

/// A shared place. The coordinates are in ten-millionths of a degree.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredPlace {
    pub latitude_e7: i32,
    pub longitude_e7: i32,
    /// Empty when the sender gave none.
    pub name: String,
    pub address: String,
    /// A live location: true when sent, never updated here.
    pub live: bool,
}

impl std::fmt::Debug for StoredPlace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredPlace").field("live", &self.live).finish_non_exhaustive()
    }
}

/// A poll's question and choices. Its votes are kept apart (`inbox_sealed_votes`).
#[derive(Clone, PartialEq, Eq)]
pub struct StoredPoll {
    pub question: String,
    pub options: Vec<String>,
}

impl std::fmt::Debug for StoredPoll {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredPoll").field("options", &self.options.len()).finish_non_exhaustive()
    }
}

/// Somebody's contact card: a name, or none, and at least one number or mail address.
#[derive(Clone, PartialEq, Eq)]
pub struct StoredContact {
    pub name: String,
    /// Whether it is a mail address (else a phone number), and the value.
    pub details: Vec<(bool, String)>,
}

impl std::fmt::Debug for StoredContact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredContact").field("details", &self.details.len()).finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum Readable<'a> {
    Place(&'a StoredPlace),
    Poll(&'a StoredPoll),
    Contact(&'a StoredContact),
}

impl Readable<'_> {
    /// The kind of message that carries this.
    fn kind(&self) -> super::MessageKind {
        match self {
            Self::Place(p) if p.live => super::MessageKind::LiveLocation,
            Self::Place(_) => super::MessageKind::Location,
            Self::Poll(_) => super::MessageKind::Poll,
            Self::Contact(_) => super::MessageKind::Contact,
        }
    }

    fn usable(&self) -> bool {
        let line = |text: &str| text.len() <= MAX_LINE_BYTES;
        match self {
            Self::Place(p) => p.latitude_e7.unsigned_abs() <= 900_000_000 && p.longitude_e7.unsigned_abs() <= 1_800_000_000
                && line(&p.name) && line(&p.address),
            Self::Poll(p) => !p.question.is_empty() && line(&p.question) && (1..=MAX_OPTIONS).contains(&p.options.len())
                && p.options.iter().all(|option| !option.is_empty() && line(option)),
            Self::Contact(c) => line(&c.name) && (1..=MAX_CONTACT_DETAILS).contains(&c.details.len())
                && c.details.iter().all(|(_, value)| !value.is_empty() && line(value)),
        }
    }
}

/// The text a message had before an edit.
#[derive(Clone, PartialEq, Eq)]
pub struct EarlierText {
    pub body: String,
    /// When the edit that replaced it says it was made, or 0 when unknown.
    pub replaced_ms: u64,
}

impl std::fmt::Debug for EarlierText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EarlierText").field("replaced_ms", &self.replaced_ms).finish_non_exhaustive()
    }
}

pub(super) fn schema_matches(connection: &Connection, kind: &str, name: &str, expected: &str) -> Result<bool, StorageError> {
    let found: Option<String> = connection
        .prepare_cached("SELECT sql FROM sqlite_schema WHERE name=?1 COLLATE NOCASE AND type=?2")?
        .query_row([name, kind], |r| r.get(0))
        .optional()?;
    match found {
        None => Ok(false),
        Some(sql) if sql == expected => Ok(true),
        Some(_) => Err(error("schema_unsupported", "Unsupported inbox database schema")),
    }
}

/// Creates what is missing and drops rows whose message is gone or unsent. A foreign definition
/// under one of these names fails the whole migration, which changes nothing.
pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    for (name, ddl) in [("inbox_places", PLACES), ("inbox_poll_texts", POLLS), ("inbox_earlier_texts", EARLIER),
        ("inbox_shared_contacts", CONTACTS)] {
        if !state::exact(tx, name, ddl)? {
            tx.execute_batch(ddl)?;
        }
    }
    if !schema_matches(tx, "index", "inbox_earlier_texts_message", EARLIER_INDEX)? {
        tx.execute_batch(EARLIER_INDEX)?;
    }
    for (name, ddl) in triggers() {
        if !schema_matches(tx, "trigger", name, &ddl)? {
            tx.execute_batch(&ddl)?;
        }
    }
    for table in ["inbox_places", "inbox_poll_texts", "inbox_earlier_texts", "inbox_shared_contacts"] {
        tx.execute(
            &format!(
                "DELETE FROM {table} WHERE NOT EXISTS(SELECT 1 FROM inbox_messages m WHERE m.id={table}.message_id)
                 OR EXISTS(SELECT 1 FROM inbox_message_state s WHERE s.message_id={table}.message_id AND s.unsent=1)"
            ),
            [],
        )?;
    }
    Ok(())
}

fn available(connection: &Connection) -> Result<bool, StorageError> {
    Ok(state::exact(connection, "inbox_places", PLACES)?
        && state::exact(connection, "inbox_poll_texts", POLLS)?
        && state::exact(connection, "inbox_earlier_texts", EARLIER)?
        && state::exact(connection, "inbox_shared_contacts", CONTACTS)?)
}

/// Called before an edit replaces a message's text, to keep the text it has now. Nothing is kept
/// of an unsent message, of an empty text, or when the text does not change.
pub(super) fn keep(tx: &Transaction<'_>, message_id: &str, new_text: &str, replaced_ms: u64) -> Result<(), StorageError> {
    if !available(tx)? {
        return Ok(());
    }
    let kept = tx
        .prepare_cached(
            "INSERT INTO inbox_earlier_texts(message_id,body,replaced_ms)
             SELECT m.id,m.body,?3 FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
             WHERE m.id=?1 AND coalesce(s.unsent,0)=0 AND m.body<>'' AND m.body<>?2",
        )?
        .execute(params![message_id, new_text, i64::try_from(replaced_ms).unwrap_or(0)])?;
    if kept == 0 {
        return Ok(());
    }
    tx.prepare_cached(
        "DELETE FROM inbox_earlier_texts WHERE message_id=?1 AND rowid NOT IN
         (SELECT rowid FROM inbox_earlier_texts WHERE message_id=?1 ORDER BY rowid DESC LIMIT ?2)",
    )?
    .execute(params![message_id, MAX_EARLIER_PER_MESSAGE])?;
    trim(tx, "inbox_earlier_texts", MAX_EARLIER_ROWS)
}

/// Add an earlier text the server lists to an edited message of a plain chat, unless it is kept
/// already or is what the message says now.
pub(super) fn add_earlier(tx: &Transaction<'_>, thread_id: &str, message_id: &str, text: &str) -> Result<usize, StorageError> {
    if !available(tx)? || threads_schema(tx)?.is_none() {
        return Ok(0);
    }
    let added = tx
        .prepare_cached(
            "INSERT INTO inbox_earlier_texts(message_id,body,replaced_ms)
             SELECT m.id,?3,0 FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
             JOIN inbox_message_state s ON s.message_id=m.id
             WHERE m.id=?1 AND m.thread_id=?2 AND t.encrypted=0 AND s.unsent=0 AND s.edited_at_ms IS NOT NULL
               AND m.body<>?3 AND NOT EXISTS(SELECT 1 FROM inbox_earlier_texts e WHERE e.message_id=?1 AND e.body=?3)
               AND (SELECT count(*) FROM inbox_earlier_texts e WHERE e.message_id=?1)<?4",
        )?
        .execute(params![message_id, thread_id, text, MAX_EARLIER_PER_MESSAGE])?;
    if added > 0 {
        trim(tx, "inbox_earlier_texts", MAX_EARLIER_ROWS)?;
    }
    Ok(added)
}

fn trim(tx: &Transaction<'_>, table: &str, most: i64) -> Result<(), StorageError> {
    let rows: i64 = tx.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
    if rows > most {
        tx.execute(
            &format!("DELETE FROM {table} WHERE rowid IN (SELECT rowid FROM {table} ORDER BY rowid LIMIT ?1)"),
            [rows - most],
        )?;
    }
    Ok(())
}

/// The line that stands for a message whose place or poll is saved, or `None`.
pub(super) fn line(connection: &Connection, message_id: &str, kind: super::MessageKind)
    -> Result<Option<&'static str>, StorageError> {
    let table = match kind {
        super::MessageKind::Location | super::MessageKind::LiveLocation => "inbox_places",
        super::MessageKind::Poll => "inbox_poll_texts",
        super::MessageKind::Contact => "inbox_shared_contacts",
        _ => return Ok(None),
    };
    if !available(connection)? {
        return Ok(None);
    }
    let saved: bool = connection
        .prepare_cached(&format!("SELECT EXISTS(SELECT 1 FROM {table} WHERE message_id=?1)"))?
        .query_row([message_id], |r| r.get(0))?;
    Ok(kind.shown_line().filter(|_| saved))
}

/// Adds each listed message's place, poll and count of earlier texts to its details, in one
/// lookup each. The caller has already left unsent messages out of the details.
pub(super) fn fill(connection: &Connection, ids: &[String], found: &mut HashMap<String, MessageDetail>)
    -> Result<(), StorageError> {
    if ids.is_empty() || !available(connection)? {
        return Ok(());
    }
    let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
    let live = |table: &str, columns: &str, tail: &str| {
        format!(
            "SELECT t.message_id,{columns} FROM {table} t
             LEFT JOIN inbox_message_state s ON s.message_id=t.message_id
             WHERE t.message_id IN ({placeholders}) AND coalesce(s.unsent,0)=0 {tail}"
        )
    };
    let mut query = connection.prepare(&live("inbox_places", "t.live,t.latitude_e7,t.longitude_e7,t.name,t.address", ""))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        found.entry(row.get(0)?).or_default().place = Some(place(row, 1)?);
    }
    let mut query = connection.prepare(&live("inbox_poll_texts", "t.question,t.options", ""))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        // A damaged row shows the line it always did.
        if let Some(poll) = poll(row, 1)? {
            found.entry(row.get(0)?).or_default().poll_text = Some(poll);
        }
    }
    let mut query = connection.prepare(&live("inbox_shared_contacts", "t.name,t.details", ""))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        if let Some(contact) = contact(row, 1)? {
            found.entry(row.get(0)?).or_default().contact = Some(contact);
        }
    }
    let mut query = connection.prepare(&live("inbox_earlier_texts", "count(*)", "GROUP BY t.message_id"))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        let count: i64 = row.get(1)?;
        found.entry(row.get(0)?).or_default().earlier = u32::try_from(count).unwrap_or(u32::MAX);
    }
    Ok(())
}

fn place(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<StoredPlace> {
    Ok(StoredPlace {
        live: row.get::<_, i64>(at)? != 0,
        latitude_e7: row.get(at + 1)?,
        longitude_e7: row.get(at + 2)?,
        name: row.get(at + 3)?,
        address: row.get(at + 4)?,
    })
}

fn poll(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Option<StoredPoll>> {
    let question: String = row.get(at)?;
    let options: String = row.get(at + 1)?;
    let poll = serde_json::from_str::<Vec<String>>(&options).ok().map(|options| StoredPoll { question, options });
    Ok(poll.filter(|poll| Readable::Poll(poll).usable()))
}

fn contact(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<Option<StoredContact>> {
    let name: String = row.get(at)?;
    let details: String = row.get(at + 1)?;
    let contact = serde_json::from_str::<Vec<(bool, String)>>(&details).ok().map(|details| StoredContact { name, details });
    Ok(contact.filter(|contact| Readable::Contact(contact).usable()))
}

impl InboxStore {
    /// Save what a message already stored in this chat says. The message must be this sender's,
    /// of the kind the content belongs to and not unsent: an ID is the sender's to choose, so it
    /// alone must not put content on another message. The first save wins, as the message it came
    /// with never changes. Returns whether it was saved now.
    pub fn store_readable(&mut self, account: &str, thread_id: &str, message_id: &str, sender_id: &str,
        content: Readable<'_>) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread_id)?;
        valid_id(message_id)?;
        valid_id(sender_id)?;
        if !content.usable() {
            return Ok(false);
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox message content state unavailable"));
        }
        let live: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
             WHERE m.id=?1 AND m.thread_id=?2 AND m.sender_id=?3 AND s.kind=?4 AND s.unsent=0)",
            params![message_id, thread_id, sender_id, content.kind().code()],
            |r| r.get(0),
        )?;
        if !live {
            return Ok(false);
        }
        let (table, saved) = match content {
            Readable::Place(p) => ("inbox_places", tx.execute(
                "INSERT OR IGNORE INTO inbox_places(message_id,live,latitude_e7,longitude_e7,name,address)
                 VALUES(?1,?2,?3,?4,?5,?6)",
                params![message_id, p.live, p.latitude_e7, p.longitude_e7, p.name, p.address],
            )?),
            Readable::Poll(p) => {
                let options = serde_json::to_string(&p.options)
                    .map_err(|_| error("input_invalid", "Invalid poll options"))?;
                ("inbox_poll_texts", tx.execute(
                    "INSERT OR IGNORE INTO inbox_poll_texts(message_id,question,options) VALUES(?1,?2,?3)",
                    params![message_id, p.question, options],
                )?)
            }
            Readable::Contact(c) => {
                let details = serde_json::to_string(&c.details)
                    .map_err(|_| error("input_invalid", "Invalid contact details"))?;
                ("inbox_shared_contacts", tx.execute(
                    "INSERT OR IGNORE INTO inbox_shared_contacts(message_id,name,details) VALUES(?1,?2,?3)",
                    params![message_id, c.name, details],
                )?)
            }
        };
        if saved > 0 {
            trim(&tx, table, MAX_ROWS)?;
        }
        tx.commit()?;
        Ok(saved > 0)
    }

    /// Drops every earlier text, for logging out. Returns how many there were.
    pub fn forget_earlier(&mut self, account: &str) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox message content state unavailable"));
        }
        let gone = tx.execute("DELETE FROM inbox_earlier_texts", [])?;
        tx.commit()?;
        Ok(gone)
    }

    /// The earlier texts of a live message of this chat, oldest first.
    pub fn earlier_texts(&self, account: &str, thread_id: &str, message_id: &str)
        -> Result<Vec<EarlierText>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.unchecked_transaction()?;
        read_earlier(&tx, account, thread_id, message_id)
    }
}

impl InboxReader {
    /// [`InboxStore::earlier_texts`] through the reader's integrity watch. A message that is due
    /// to disappear is removed before this answers.
    pub fn earlier_texts(&mut self, path: &Path, account: &str, thread_id: &str, message_id: &str)
        -> Result<Vec<EarlierText>, StorageError> {
        self.read_checked(path, account, |tx| read_earlier(tx, account, thread_id, message_id))
    }
}

fn read_earlier(tx: &Transaction<'_>, account: &str, thread_id: &str, message_id: &str)
    -> Result<Vec<EarlierText>, StorageError> {
    valid_id(thread_id)?;
    valid_id(message_id)?;
    read_progress(tx, account)?;
    if !state::available(tx)? || !available(tx)? || threads_schema(tx)?.is_none() {
        return Ok(Vec::new());
    }
    let mut query = tx.prepare(
        "SELECT e.body,e.replaced_ms FROM inbox_earlier_texts e
         JOIN inbox_messages m ON m.id=e.message_id
         LEFT JOIN inbox_message_state s ON s.message_id=e.message_id
         WHERE e.message_id=?1 AND m.thread_id=?2 AND coalesce(s.unsent,0)=0
         ORDER BY e.rowid LIMIT ?3",
    )?;
    let found = query
        .query_map(params![message_id, thread_id, MAX_EARLIER_PER_MESSAGE], |r| {
            Ok(EarlierText { body: r.get(0)?, replaced_ms: u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0) })
        })?
        .collect::<Result<_, _>>()?;
    Ok(found)
}

#[cfg(test)]
#[path = "inbox_readable_tests.rs"]
mod tests;
