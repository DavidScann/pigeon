//! Contact names and thread participants for the web inbox.
//!
//! Two additive tables sit beside `inbox_threads`: `inbox_contacts` maps a
//! contact ID to its latest known display name, and `inbox_participants`
//! lists the contacts of each thread. Readers use them to title a thread the
//! server left unnamed and to show who sent a message. Names are personal
//! data: nothing here logs, formats or returns one outside a result value.

use super::{InboxReader, InboxStore, MAX_NAME_BYTES, StorageError, ThreadFolder, blocks, error, folders, nicknames, read_progress, restrictions, state::exact, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::HashMap;

pub(super) const CONTACTS_TABLE: &str = "CREATE TABLE inbox_contacts(contact_id TEXT PRIMARY KEY,name TEXT CHECK(name IS NULL OR length(name)>0)) STRICT";
pub(super) const PARTICIPANTS_TABLE: &str = "CREATE TABLE inbox_participants(thread_id TEXT NOT NULL,contact_id TEXT NOT NULL,PRIMARY KEY(thread_id,contact_id)) STRICT";
const PARTICIPANTS_BY_CONTACT: &str = "CREATE INDEX IF NOT EXISTS inbox_participants_contact ON inbox_participants(contact_id,thread_id)";

// A bare moveThreadToE2EECutoverFolder marker blocks plain sends on the old
// key. Keep it in the database even when the encrypted chat owns the history.
const CUTOVER: &str = "known.kind=0 AND known.encrypted=1 AND known.last_activity_ms=0
    AND known.name IS NULL AND known.unread_count IS NULL
    AND NOT EXISTS(SELECT 1 FROM inbox_participants old WHERE old.thread_id=known.thread_id)
    AND NOT EXISTS(SELECT 1 FROM inbox_folders f WHERE f.thread_id=known.thread_id)";

// Both adoption and listing require one and only one two-person destination.
// The peer ID is the old key. Never infer identity from a title.
const PRIVATE_PAIRS: &str = "FROM inbox_threads t
    JOIN inbox_participants other ON other.thread_id=t.thread_id
    JOIN inbox_meta owner ON owner.singleton=1 AND other.contact_id<>owner.account
    LEFT JOIN inbox_threads known ON known.thread_id=other.contact_id
    WHERE t.encrypted=1 AND t.kind=15
      AND EXISTS(SELECT 1 FROM inbox_participants me WHERE me.thread_id=t.thread_id AND me.contact_id=owner.account)
      AND (SELECT count(*) FROM inbox_participants q WHERE q.thread_id=t.thread_id)=2";

/// Exclude only empty, resolved markers before applying list limits, and the empty plain row of the
/// chat with yourself. Unresolved markers still expose any history waiting for the full participant list.
/// The count names `known` so that SQLite scans the chats only once that row is found.
pub(super) fn resolved_markers() -> String {
    format!("SELECT other.contact_id {PRIVATE_PAIRS} AND {CUTOVER}
        AND NOT EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=known.thread_id)
        GROUP BY other.contact_id HAVING count(*)=1
        UNION ALL SELECT owner.account FROM inbox_meta owner JOIN inbox_threads known ON known.thread_id=owner.account
        WHERE owner.singleton=1
          AND NOT EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=known.thread_id)
          AND (SELECT count(*) FROM inbox_threads t WHERE t.thread_id<>known.thread_id AND {OWN_CHAT})=1")
}

// An encrypted chat that lists the account alone: the chat with yourself. The server also sends a
// plain row keyed by the account's own ID, which stays empty.
const OWN_CHAT: &str = "t.encrypted=1 AND t.kind=15 AND t.thread_id<>owner.account
      AND EXISTS(SELECT 1 FROM inbox_participants me WHERE me.thread_id=t.thread_id AND me.contact_id=owner.account)
      AND NOT EXISTS(SELECT 1 FROM inbox_participants q WHERE q.thread_id=t.thread_id AND q.contact_id<>owner.account)";

/// Most rows accepted by one call.
pub const MAX_DIRECTORY_UPDATES: usize = 1_000;
/// Most contacts and participant rows kept. A change past a cap is dropped,
/// never an error, so a sync cannot stall on an oversized account.
const MAX_CONTACTS: i64 = 200_000;
const MAX_PARTICIPANT_ROWS: i64 = 500_000;
const MAX_PARTICIPANTS_PER_THREAD: i64 = 2_000;
/// Most unambiguous peer keys moved by one adoption call.
pub const MAX_ADOPTED_KEYS: usize = 1_000;
/// Names shown in a derived group title.
const TITLE_NAMES: usize = 3;
/// Contact IDs resolved in one read.
pub const MAX_NAME_LOOKUPS: usize = 100;

/// A contact's display name. A missing name never erases a known one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContactName {
    pub contact_id: String,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParticipantChange {
    Add { thread_id: String, contact_id: String },
    Remove { thread_id: String, contact_id: String },
    /// Drop every participant of the thread.
    Clear { thread_id: String },
    /// What a person is called in this thread; `None` brings the contact name back.
    Nickname { thread_id: String, contact_id: String, name: Option<String> },
}

/// What a thread is, for deciding whether an encrypted message can be sent into it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ThreadPeer {
    /// An encrypted chat with exactly two participants, the account and this one.
    Peer(String),
    /// The chat with yourself: an encrypted one-to-one whose only participant is the account.
    /// A message goes to the account's own other devices and nobody else.
    Itself,
    /// An encrypted group the account is in. Who gets a message is the server's list, not ours.
    Group,
    /// No such thread, or participants not known yet.
    Unknown,
    NotEncrypted,
    /// Encrypted, but neither a chat with one other person nor a group of ours.
    NotOneToOne,
}

/// The stored thread type and the matching participant decision, from one snapshot.
/// A missing thread or directory cannot authorize a send.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadRoute {
    pub kind: i64,
    pub peer: ThreadPeer,
    /// Set when the thread's folder forbids sending and sharing activity, whatever its peer.
    pub held: Option<ThreadFolder>,
    /// A one-to-one chat with a person the account blocked. Nothing may be sent into it.
    pub blocked: bool,
}

/// An encrypted chat with one person that the server has not described yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Waiting {
    /// The account wrote in it. Until then it may be a request.
    pub answered: bool,
}

/// Whether `id` is a person whose encrypted chat is known by its messages alone. A chat started on
/// another device can stay like this: its messages come, and no row for it. They are filed under
/// the person's ID, which is also the address an answer goes to. `None` for a chat with a row of
/// its own (a bare cutover marker is none), for a group, and when anyone else wrote in it.
pub(super) fn waiting(tx: &Connection, account: &str, id: &str) -> Result<Option<Waiting>, StorageError> {
    if id == account || id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) { return Ok(None); }
    if super::threads_schema(tx)?.is_none() || !available(tx)? { return Ok(None); }
    let marker = if folders::available(tx)? { CUTOVER } else { "0" };
    let described: bool = tx.prepare_cached(&format!(
        "SELECT EXISTS(SELECT 1 FROM inbox_threads known WHERE known.thread_id=?1 AND NOT ({marker}))"))?
        .query_row([id], |r| r.get(0))?;
    if described { return Ok(None); }
    // The encrypted socket's own messages; a plain one is a `mid.`.
    let (theirs, ours, others): (bool, bool, bool) = tx.prepare_cached(
        "SELECT coalesce(max(sender_id=?1),0),coalesce(max(sender_id=?2),0),coalesce(max(sender_id NOT IN (?1,?2)),0)
           FROM inbox_messages WHERE thread_id=?1 AND id NOT GLOB 'mid.*'")?
        .query_row([id, account], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
    // A group's ID is nobody's, so our own messages alone need a saved person to go with them.
    let person = theirs || ours && tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_contacts WHERE contact_id=?1)")?
        .query_row([id], |r| r.get::<_, bool>(0))?;
    Ok((person && !others).then_some(Waiting { answered: ours }))
}

fn route_in_transaction(tx: &Transaction<'_>, account: &str, id: &str) -> Result<ThreadRoute, StorageError> {
    valid_id(id)?;
    read_progress(tx, account)?;
    // Known without the thread row, so it must not depend on one.
    let mut folder = folders::read(tx, id)?;
    // A restriction can file the chat as hidden, and a restricted person can still be written to.
    // Sharing is held back by `may_share_activity`, not by the folder.
    if folder == ThreadFolder::Hidden && restrictions::is_shown(tx, id)? {
        folder = ThreadFolder::Inbox;
    }
    let held = (!folder.reachable()).then_some(folder);
    let unknown = ThreadRoute { kind: 0, peer: ThreadPeer::Unknown, held, blocked: false };
    if super::threads_schema(tx)?.is_none() || !available(tx)? { return Ok(unknown); }
    let meta = super::read_thread(tx, id)?;
    if waiting(tx, account, id)?.is_some() {
        return Ok(ThreadRoute { kind: 15, peer: ThreadPeer::Peer(id.to_owned()), held, blocked: blocks::contains(tx, id)? });
    }
    let Some(meta) = meta else { return Ok(unknown) };
    let peer = match (meta.encrypted, meta.kind) {
        (false, _) => ThreadPeer::NotEncrypted,
        (true, 15) => {
            let mut statement = tx.prepare("SELECT contact_id FROM inbox_participants WHERE thread_id=?1 LIMIT 3")?;
            let members = statement.query_map([id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            match members.as_slice() {
                [] => ThreadPeer::Unknown,
                [a, b] if a == account && b != account => ThreadPeer::Peer(b.clone()),
                [a, b] if b == account && a != account => ThreadPeer::Peer(a.clone()),
                // The chat with yourself lists the account alone.
                [only] if only == account => ThreadPeer::Itself,
                _ => ThreadPeer::NotOneToOne,
            }
        }
        (true, 16) => {
            let (members, ours) = tx.query_row(
                "SELECT COUNT(*), COALESCE(SUM(contact_id=?2),0) FROM inbox_participants WHERE thread_id=?1",
                [id, account], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
            match (members, ours) {
                (0, _) => ThreadPeer::Unknown,
                (_, 0) => ThreadPeer::NotOneToOne,
                _ => ThreadPeer::Group,
            }
        }
        _ => ThreadPeer::NotOneToOne,
    };
    let blocked = blocks::other_person(tx, account, id, meta.kind, meta.encrypted)?.is_some_and(|(_, blocked)| blocked);
    Ok(ThreadRoute { kind: meta.kind, peer, held, blocked })
}

impl InboxReader {
    /// Reuse the worker's integrity watch, never a previous eligibility decision.
    pub fn thread_route(&mut self, path: &std::path::Path, account: &str, id: &str) -> Result<ThreadRoute, StorageError> {
        self.read_checked(path, account, |tx| route_in_transaction(tx, account, id))
    }
}

/// The counterpart of a one-to-one thread, for handing a call to another app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallTarget {
    pub peer: String,
    pub encrypted: bool,
    pub title: Option<String>,
}

/// True when both tables exist with exactly the definitions this store creates.
/// A foreign definition is refused rather than trusted.
pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    Ok(exact(connection, "inbox_contacts", CONTACTS_TABLE)? && exact(connection, "inbox_participants", PARTICIPANTS_TABLE)?)
}

/// Creates whichever of the two tables is absent.
pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    for (name, ddl) in [("inbox_contacts", CONTACTS_TABLE), ("inbox_participants", PARTICIPANTS_TABLE)] {
        if !exact(tx, name, ddl)? { tx.execute_batch(ddl)?; }
    }
    // The chats of a person, which the primary key (thread, person) cannot find. Additive like the
    // tables: readers and builds that do not know it only read slower.
    tx.execute_batch(PARTICIPANTS_BY_CONTACT)?;
    Ok(())
}

fn usable_name(name: &Option<String>) -> Result<Option<&str>, StorageError> {
    match name.as_deref() {
        None => Ok(None),
        Some(text) if text.len() > MAX_NAME_BYTES => Err(error("input_invalid", "Invalid inbox contact name")),
        Some(text) if text.trim().is_empty() => Ok(None),
        Some(text) => Ok(Some(text)),
    }
}

impl InboxStore {
    /// Merge contact names in one immediate transaction. A known name is only
    /// replaced by a newer non-empty one. Returns how many rows were inserted or changed.
    pub fn upsert_contacts(&mut self, account: &str, contacts: &[ContactName]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if contacts.len() > MAX_DIRECTORY_UPDATES { return Err(error("input_invalid", "Too many inbox contact updates")); }
        for contact in contacts { valid_id(&contact.contact_id)?; usable_name(&contact.name)?; }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? { return Err(error("schema_unsupported", "Inbox contact names are unavailable")); }
        let mut count: i64 = tx.query_row("SELECT count(*) FROM inbox_contacts", [], |r| r.get(0))?;
        let mut changed = 0;
        for contact in contacts {
            let name = usable_name(&contact.name)?;
            let known = tx.query_row("SELECT name FROM inbox_contacts WHERE contact_id=?1", [&contact.contact_id], |r| r.get::<_, Option<String>>(0)).optional()?;
            match known {
                None if count >= MAX_CONTACTS => {}
                None => {
                    tx.execute("INSERT INTO inbox_contacts(contact_id,name) VALUES(?1,?2)", params![contact.contact_id, name])?;
                    count += 1;
                    changed += 1;
                }
                Some(old) => {
                    if name.is_some() && old.as_deref() != name {
                        tx.execute("UPDATE inbox_contacts SET name=?2 WHERE contact_id=?1", params![contact.contact_id, name])?;
                        changed += 1;
                    }
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Apply participant changes in order. Returns how many rows were added or removed.
    pub fn apply_participants(&mut self, account: &str, changes: &[ParticipantChange]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if changes.len() > MAX_DIRECTORY_UPDATES { return Err(error("input_invalid", "Too many inbox participant updates")); }
        for change in changes {
            match change {
                ParticipantChange::Add { thread_id, contact_id } | ParticipantChange::Remove { thread_id, contact_id } => {
                    valid_id(thread_id)?; valid_id(contact_id)?;
                }
                ParticipantChange::Clear { thread_id } => valid_id(thread_id)?,
                ParticipantChange::Nickname { thread_id, contact_id, .. } => {
                    valid_id(thread_id)?; valid_id(contact_id)?;
                }
            }
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? { return Err(error("schema_unsupported", "Inbox participants are unavailable")); }
        let mut total: i64 = tx.query_row("SELECT count(*) FROM inbox_participants", [], |r| r.get(0))?;
        let mut changed = 0;
        for change in changes {
            match change {
                ParticipantChange::Add { thread_id, contact_id } => {
                    let present: bool = tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM inbox_participants WHERE thread_id=?1 AND contact_id=?2)",
                        [thread_id, contact_id], |r| r.get(0))?;
                    if present || total >= MAX_PARTICIPANT_ROWS { continue; }
                    let in_thread: i64 = tx.query_row("SELECT count(*) FROM inbox_participants WHERE thread_id=?1", [thread_id], |r| r.get(0))?;
                    if in_thread >= MAX_PARTICIPANTS_PER_THREAD { continue; }
                    tx.execute("INSERT INTO inbox_participants(thread_id,contact_id) VALUES(?1,?2)", [thread_id, contact_id])?;
                    total += 1;
                    changed += 1;
                }
                ParticipantChange::Remove { thread_id, contact_id } => {
                    let removed = tx.execute("DELETE FROM inbox_participants WHERE thread_id=?1 AND contact_id=?2", [thread_id, contact_id])?;
                    total -= removed as i64;
                    changed += removed;
                }
                ParticipantChange::Clear { thread_id } => {
                    let removed = tx.execute("DELETE FROM inbox_participants WHERE thread_id=?1", [thread_id])?;
                    total -= removed as i64;
                    changed += removed;
                }
                ParticipantChange::Nickname { thread_id, contact_id, name } => {
                    changed += nicknames::apply(&tx, thread_id, contact_id, name.as_deref())?;
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Move messages stored under a missing key or a bare cutover marker into the one
    /// encrypted one-to-one thread whose participants are exactly `account` and
    /// that key. The encrypted socket files a chat under its peer's account ID,
    /// which is not the thread key the web sync uses for the same chat. The chat with yourself
    /// is filed under the account's own ID and moves into the one thread that lists the account alone.
    ///
    /// A key with no match, several matches or its own conversation stays put. At most [`MAX_ADOPTED_KEYS`] eligible
    /// keys move per call. Unresolvable keys cannot starve the rest. Returns the number of
    /// messages moved. Nothing is derived from messages beyond their thread
    /// (previews, activity and search read them on demand), and moving keeps
    /// row IDs, so a pinned history cursor of another thread stays valid; a
    /// cursor into the old key no longer matches and is refused.
    pub fn adopt_orphan_messages(&mut self, account: &str) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if super::threads_schema(&tx)?.is_none() || !available(&tx)? { return Ok(0); }
        // Look up candidate peer keys in the thread/time index instead of walking
        // the entire message history whenever an encrypted event arrives. Apply
        // the limit only after all matches for a key have been considered.
        // The line of a screenshot is filed the same way. A plain chat's own lines (`mid.`) stay.
        let events = super::events::available(&tx)?;
        let line_of = |key: &str| if events {
            format!("OR EXISTS(SELECT 1 FROM inbox_events e WHERE e.thread_id={key} AND e.message_id NOT GLOB 'mid.*')")
        } else { String::new() };
        let move_lines = |key: &str, thread: &str| -> Result<(), StorageError> {
            if events {
                tx.execute("UPDATE inbox_events SET thread_id=?1 WHERE thread_id=?2 AND message_id NOT GLOB 'mid.*'",
                    [thread, key])?;
            }
            Ok(())
        };
        let matches: Vec<(String, String)> = {
            let lines = line_of("other.contact_id");
            // Only the encrypted socket files direct messages under the peer
            // key. Leave historical web rows and unexpected senders alone.
            let marker = if folders::available(&tx)? { CUTOVER } else { "0" };
            let mut statement = tx.prepare(&format!(
                "SELECT other.contact_id, min(t.thread_id) {PRIVATE_PAIRS}
                   AND (known.thread_id IS NULL OR ({marker}
                        AND NOT EXISTS(SELECT 1 FROM inbox_messages old WHERE old.thread_id=known.thread_id
                            AND (old.id GLOB 'mid.*' OR old.sender_id NOT IN (owner.account,other.contact_id)))))
                   AND (EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=other.contact_id)
                        OR EXISTS(SELECT 1 FROM inbox_chat_timers c WHERE c.thread_id=other.contact_id) {lines})
                 GROUP BY other.contact_id HAVING count(*)=1 LIMIT ?1"))?;
            let rows = statement.query_map([MAX_ADOPTED_KEYS as i64], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<Result<_, _>>()?
        };
        let mut moved = 0;
        if !matches.is_empty() {
            let mut adopt = tx.prepare("UPDATE inbox_messages SET thread_id=?1 WHERE thread_id=?2")?;
            for (key, thread) in matches {
                moved += adopt.execute([&thread, &key])?;
                super::expiry::move_chat(&tx, &key, &thread)?;
                super::receipts::answered(&tx, &thread, None)?;
                move_lines(&key, &thread)?;
            }
        }
        // The chat with yourself is filed under the account's own ID, by the same rule. The server
        // can send a plain row with that ID as well. Plain messages (`mid.`) are that row's own and stay.
        let (selves, thread): (i64, Option<String>) = tx.query_row(&format!(
            "SELECT count(*), min(t.thread_id) FROM inbox_threads t JOIN inbox_meta owner ON owner.singleton=1
               WHERE {OWN_CHAT}
                 AND NOT EXISTS(SELECT 1 FROM inbox_threads known WHERE known.thread_id=?1 AND known.encrypted=1)
                 AND (EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=?1 AND m.id NOT GLOB 'mid.*')
                      OR EXISTS(SELECT 1 FROM inbox_chat_timers c WHERE c.thread_id=?1) {})", line_of("?1")),
            [account], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if let (1, Some(thread)) = (selves, thread) {
            moved += tx.execute("UPDATE inbox_messages SET thread_id=?1 WHERE thread_id=?2 AND id NOT GLOB 'mid.*'",
                [&thread, account])?;
            super::expiry::move_chat(&tx, account, &thread)?;
            super::receipts::answered(&tx, &thread, None)?;
            move_lines(account, &thread)?;
        }
        tx.commit()?;
        Ok(moved)
    }

    /// Who an encrypted thread's messages go to. Reads only the thread row and
    /// its participants, which never hold message content.
    pub fn encrypted_peer(&self, account: &str, thread_id: &str) -> Result<ThreadPeer, StorageError> {
        Ok(self.thread_route(account, thread_id)?.peer)
    }

    /// Whether `contact` is listed in the thread.
    pub fn is_participant(&self, account: &str, thread_id: &str, contact: &str) -> Result<bool, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(thread_id)?;
        valid_id(contact)?;
        if !available(&self.connection)? { return Ok(false); }
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_participants WHERE thread_id=?1 AND contact_id=?2)",
            [thread_id, contact], |r| r.get(0))?)
    }

    pub fn thread_route(&self, account: &str, thread_id: &str) -> Result<ThreadRoute, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.unchecked_transaction()?;
        let found = route_in_transaction(&tx, account, thread_id)?;
        tx.commit()?;
        Ok(found)
    }

    /// The other person of a one-to-one thread (plain or encrypted: exactly the account and one
    /// other participant), with whether it is encrypted and its title. `None` for a group, a thread
    /// with no participants yet, or one that does not exist. Reads thread metadata and names only.
    pub fn call_target(&self, account: &str, thread_id: &str) -> Result<Option<CallTarget>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(thread_id)?;
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        if super::threads_schema(&tx)?.is_none() || !available(&tx)? { return Ok(None); }
        if waiting(&tx, account, thread_id)?.is_some() {
            let title = Self::thread_title(&tx, account, thread_id, 15, None)?;
            tx.commit()?;
            return Ok(Some(CallTarget { peer: thread_id.to_owned(), encrypted: true, title }));
        }
        let Some(meta) = super::read_thread(&tx, thread_id)? else { return Ok(None) };
        // A group can temporarily have just two known participants during sync.
        if !matches!((meta.encrypted, meta.kind), (true,15) | (false,1)) { return Ok(None); }
        let mut statement = tx.prepare("SELECT contact_id FROM inbox_participants WHERE thread_id=?1 LIMIT 3")?;
        let members: Vec<String> = statement.query_map([thread_id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        drop(statement);
        let peer = match members.as_slice() {
            [a, b] if a == account && b != account => b.clone(),
            [a, b] if b == account && a != account => a.clone(),
            _ => return Ok(None),
        };
        let title = Self::thread_title(&tx, account, thread_id, meta.kind, meta.name)?;
        tx.commit()?;
        Ok(Some(CallTarget { peer, encrypted: meta.encrypted, title }))
    }

    /// The one-to-one thread with this contact, preferring an encrypted one. Used to attach an
    /// incoming call alert to a conversation; the answer is not stored anywhere.
    pub fn thread_with_peer(&self, account: &str, contact_id: &str) -> Result<Option<String>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(contact_id)?;
        let tx = self.connection.unchecked_transaction()?;
        let found = match Self::pair_with(&tx, account, contact_id)? {
            None if waiting(&tx, account, contact_id)?.is_some() => Some(contact_id.to_owned()),
            found => found,
        };
        tx.commit()?;
        Ok(found)
    }

    fn pair_with(tx: &Transaction<'_>, account: &str, contact_id: &str) -> Result<Option<String>, StorageError> {
        if contact_id == account { return Ok(None); }
        read_progress(tx, account)?;
        if super::threads_schema(tx)?.is_none() || !available(tx)? { return Ok(None); }
        let mut statement = tx.prepare(
            "SELECT t.thread_id FROM inbox_threads t
             WHERE ((t.encrypted=1 AND t.kind=15) OR (t.encrypted=0 AND t.kind=1))
               AND EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=t.thread_id AND p.contact_id=?1)
               AND EXISTS(SELECT 1 FROM inbox_participants p WHERE p.thread_id=t.thread_id AND p.contact_id=?2)
               AND (SELECT COUNT(*) FROM inbox_participants p WHERE p.thread_id=t.thread_id)=2
             ORDER BY t.encrypted DESC, t.last_activity_ms DESC, t.thread_id LIMIT 1")?;
        Ok(statement.query_row(params![contact_id, account], |r| r.get(0)).optional()?)
    }

    /// The known name of a contact, if any.
    pub fn contact_name(&self, contact_id: &str) -> Result<Option<String>, StorageError> {
        valid_id(contact_id)?;
        let tx = self.connection.unchecked_transaction()?;
        let found = if available(&tx)? { name_of(&tx, contact_id)? } else { None };
        tx.commit()?;
        Ok(found)
    }

    /// Names of the thread's participants other than the signed-in account, as
    /// a title: one person for a private chat, up to three joined by ", " for
    /// a group. A thread with no known participant name falls back to a
    /// contact whose ID is the thread's (a private chat before any participant
    /// row arrived). None when nothing is known.
    pub(super) fn derived_thread_name(tx: &Transaction<'_>, account: &str, thread_id: &str, kind: i64) -> Result<Option<String>, StorageError> {
        let nicknamed = nicknames::available(tx)?;
        let mut statement = tx.prepare_cached(if nicknamed {
            "SELECT coalesce(n.name,c.name) FROM inbox_participants p
             LEFT JOIN inbox_contacts c ON c.contact_id=p.contact_id
             LEFT JOIN inbox_nicknames n ON n.thread_id=p.thread_id AND n.contact_id=p.contact_id
             WHERE p.thread_id=?1 AND p.contact_id<>?2 AND coalesce(n.name,c.name) IS NOT NULL ORDER BY p.rowid LIMIT ?3"
        } else {
            "SELECT c.name FROM inbox_participants p JOIN inbox_contacts c ON c.contact_id=p.contact_id
             WHERE p.thread_id=?1 AND p.contact_id<>?2 AND c.name IS NOT NULL ORDER BY p.rowid LIMIT ?3"
        })?;
        let mut names: Vec<String> = Vec::with_capacity(TITLE_NAMES);
        let mut rows = statement.query(params![thread_id, account, (TITLE_NAMES * 2) as i64])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(0)?;
            if !names.contains(&name) && names.len() < TITLE_NAMES { names.push(name); }
        }
        if names.is_empty() {
            // Messenger calls the chat with yourself by your own name.
            if self_chat(tx, account, thread_id, kind)? && let Some(own) = Self::name_in_thread(tx, thread_id, account)? {
                return Ok(Some(own));
            }
            return Self::name_in_thread(tx, thread_id, thread_id);
        }
        Ok(Some(names.join(", ")))
    }

    /// What a chat is called: the other person's nickname in a one-to-one, else the name the
    /// server saved, else one made of the participants.
    pub(super) fn thread_title(tx: &Transaction<'_>, account: &str, thread_id: &str, kind: i64, saved: Option<String>)
        -> Result<Option<String>, StorageError> {
        if matches!(kind, 1 | 15) && let Some(name) = nicknames::of_peer(tx, account, thread_id)? {
            return Ok(Some(name));
        }
        match saved.filter(|name| !name.trim().is_empty()) {
            Some(name) => Ok(Some(name)),
            None if available(tx)? => Self::derived_thread_name(tx, account, thread_id, kind),
            None => Ok(None),
        }
    }

    /// What a person is called in one chat: their nickname there, else their name.
    pub(super) fn name_in_thread(connection: &Connection, thread_id: &str, contact_id: &str)
        -> Result<Option<String>, StorageError> {
        if let Some(name) = nicknames::of(connection, thread_id, contact_id)? { return Ok(Some(name)); }
        if !available(connection)? { return Ok(None); }
        name_of(connection, contact_id)
    }

    /// Names for the given contact IDs. Unknown contacts are absent from the result.
    pub(super) fn contact_names_in_transaction(tx: &Transaction<'_>, account: &str, ids: &[String]) -> Result<HashMap<String, String>, StorageError> {
        if ids.len() > MAX_NAME_LOOKUPS { return Err(error("input_invalid", "Too many inbox name lookups")); }
        for id in ids { valid_id(id)?; }
        read_progress(tx, account)?;
        let mut found = HashMap::new();
        if ids.is_empty() || !available(tx)? { return Ok(found); }
        for id in ids {
            if let Some(name) = name_of(tx, id)? { found.insert(id.clone(), name); }
        }
        Ok(found)
    }
}

/// The chat with yourself: a plain thread keyed by the account's own ID (saved with or without a
/// row), or a one-to-one chat, plain or encrypted, whose only member is the account.
pub(super) fn self_chat(tx: &Transaction<'_>, account: &str, thread_id: &str, kind: i64) -> Result<bool, StorageError> {
    if thread_id == account { return Ok(matches!(kind, 0 | 1)); }
    if !matches!(kind, 1 | 15) { return Ok(false); }
    let mut statement = tx.prepare_cached("SELECT contact_id FROM inbox_participants WHERE thread_id=?1 LIMIT 2")?;
    let members = statement.query_map([thread_id], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(matches!(members.as_slice(), [only] if only == account))
}

pub(super) fn name_of(connection: &Connection, contact_id: &str) -> Result<Option<String>, StorageError> {
    let name: Option<Option<String>> = connection.prepare_cached("SELECT name FROM inbox_contacts WHERE contact_id=?1")?
        .query_row([contact_id], |r| r.get(0)).optional()?;
    Ok(name.flatten().filter(|name| !name.is_empty() && name.len() <= MAX_NAME_BYTES))
}

impl InboxStore {
    /// What to call someone typing in one chat: their nickname there, else their name. None when
    /// neither is saved.
    pub fn name_of_typer(&self, account: &str, thread_id: &str, contact_id: &str)
        -> Result<Option<String>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        valid_id(thread_id)?;
        valid_id(contact_id)?;
        Self::name_in_thread(&self.connection, thread_id, contact_id)
    }

    /// A dedicated rename never changes the chat's position, unread count,
    /// participants or encryption. Empty names restore the derived title.
    pub fn rename_threads(&mut self, account:&str, updates:&[(String,Option<String>)]) -> Result<usize,StorageError> {
        if account!=self.account {return Err(error("owner_mismatch","Inbox belongs to another account"));}
        if updates.len()>MAX_DIRECTORY_UPDATES {return Err(error("input_invalid","Too many chat renames"));}
        let tx=self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx,account)?;
        if super::threads_schema(&tx)?.is_none() {return Err(error("schema_unsupported","Inbox threads unavailable"));}
        let mut changed=0;
        {
            let mut rename=tx.prepare("UPDATE inbox_threads SET name=?2 WHERE thread_id=?1 AND name IS NOT ?2")?;
            for (thread,name) in updates {
                valid_id(thread)?;
                let label=usable_name(name)?;
                changed+=rename.execute(params![thread,label])?;
            }
        }
        tx.commit()?;
        Ok(changed)
    }
}

impl InboxReader {
    /// Recheck a single visible heading, including for a notification or
    /// search hit that opened a chat outside the current list page.
    pub fn chat_heading(&mut self,path:&std::path::Path,account:&str,thread:&str)->Result<Option<String>,StorageError>{
        valid_id(thread)?;
        self.read_checked(path,account,|tx|{
            read_progress(tx,account)?;
            if super::threads_schema(tx)?.is_none() {return Ok(None);}
            let Some(meta)=super::read_thread(tx,thread)? else {
                // The first messages of an encrypted chat can arrive before any row for it, under the other
                // person's ID, or our own for the chat with yourself.
                return if thread==account {InboxStore::thread_title(tx,account,thread,0,None)}
                    else if available(tx)? && tx.query_row("SELECT EXISTS(SELECT 1 FROM inbox_messages WHERE thread_id=?1)",[thread],|r|r.get(0))? {name_of(tx,thread)}
                    else {Ok(None)};
            };
            InboxStore::thread_title(tx,account,thread,meta.kind,meta.name)
        })
    }

    /// Where the messages of a chat that was opened before it had a row have gone: the chat with that person.
    /// `None` for one that has a row, and while there is no such chat.
    pub fn chat_home(&mut self,path:&std::path::Path,account:&str,thread:&str)->Result<Option<String>,StorageError>{
        valid_id(thread)?;
        self.read_checked(path,account,|tx|{
            if super::threads_schema(tx)?.is_none() || super::read_thread(tx,thread)?.is_some() {return Ok(None);}
            InboxStore::pair_with(tx,account,thread)
        })
    }
}
