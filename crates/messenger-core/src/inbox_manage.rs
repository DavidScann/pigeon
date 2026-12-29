//! What chat management reads from the inbox, and the account-wide mute.
//!
//! `inbox_mutes` holds the mute the server reported for a thread. It only
//! quiets message notifications. It is separate from the on-device mute and
//! is never consulted for calls. Names are personal data: nothing here logs
//! or formats one outside a result value.

use super::{
    InboxReader, InboxStore, StorageError, ThreadFolder, admins, blocks, chat_facts, directory, error, events, folders,
    nicknames, read_progress, read_thread, restrictions, state, threads_schema, valid_id,
};
use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use std::{fmt, path::Path};

pub use events::GroupCall;

pub(super) const MUTES_TABLE: &str = "CREATE TABLE inbox_mutes(thread_id TEXT NOT NULL PRIMARY KEY,until_ms INTEGER NOT NULL CHECK(until_ms=-1 OR until_ms>0)) STRICT";

/// Most rows accepted by one call.
pub const MAX_MUTE_UPDATES: usize = 1_000;
const MAX_MUTE_ROWS: i64 = 10_000;
/// Most members listed for one chat.
pub const MAX_LISTED_MEMBERS: i64 = 500;

#[derive(Clone, PartialEq, Eq)]
pub struct ChatMember {
    pub contact_id: String,
    pub name: Option<String>,
    /// What this chat calls them.
    pub nickname: Option<String>,
    /// The server's rows say they are an admin of the group.
    pub admin: bool,
}

/// One saved chat, as chat management needs it. `Debug` shows no names or IDs.
#[derive(Clone, PartialEq, Eq)]
pub struct ChatInfo {
    /// The server described the chat. One known by its messages alone goes by its person's number,
    /// so nothing that names the chat itself may be asked of the server.
    pub described: bool,
    pub kind: i64,
    pub encrypted: bool,
    /// The account is listed among the participants.
    pub member: bool,
    /// The participant list has any row at all.
    pub listed: bool,
    /// The account is a listed member the server's rows name as an admin.
    pub admin: bool,
    /// The name the server saved, if any.
    pub name: Option<String>,
    /// Sorted by the name shown here, unnamed last, at most [`MAX_LISTED_MEMBERS`].
    pub members: Vec<ChatMember>,
    /// The account-wide mute: -1 until turned off, 0 none, else a Unix time in ms.
    pub mute_until_ms: i64,
    pub folder: ThreadFolder,
    /// The other person of a one-to-one chat, when known.
    pub peer: Option<String>,
    /// The account blocked [`Self::peer`].
    pub blocked: bool,
    /// The account restricted the other person, and no block has taken that over.
    pub restricted: bool,
    /// The group's invite link while it is on, or empty.
    pub invite: String,
    /// Whether an admin must approve new members, when a row has said.
    pub approval: Option<bool>,
    /// A disappearing timer is set. Never a reason to delete anything.
    pub disappearing: bool,
    /// The call that goes on in an ordinary group, as its lines tell. A line can be missing, so an old one says little.
    pub call: Option<GroupCall>,
}

impl fmt::Debug for ChatInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChatInfo")
            .field("described", &self.described)
            .field("kind", &self.kind)
            .field("encrypted", &self.encrypted)
            .field("member", &self.member)
            .field("members", &self.members.len())
            .field("folder", &self.folder)
            .field("blocked", &self.blocked)
            .field("restricted", &self.restricted)
            .finish_non_exhaustive()
    }
}

/// Whether a stored mute still applies at `now_ms`.
pub fn muted_at(until_ms: i64, now_ms: i64) -> bool {
    until_ms < 0 || until_ms > now_ms
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !state::exact(tx, "inbox_mutes", MUTES_TABLE)? {
        tx.execute_batch(MUTES_TABLE)?;
    }
    Ok(())
}

pub(super) fn mute_of(tx: &Transaction<'_>, thread: &str) -> Result<i64, StorageError> {
    if !state::exact(tx, "inbox_mutes", MUTES_TABLE)? {
        return Ok(0);
    }
    Ok(tx
        .prepare_cached("SELECT until_ms FROM inbox_mutes WHERE thread_id=?1")?
        .query_row([thread], |r| r.get(0))
        .optional()?
        .unwrap_or(0))
}

/// An encrypted chat with one person that has no row yet, see [`directory::waiting`].
fn undescribed(tx: &Transaction<'_>, account: &str, person: &str) -> Result<ChatInfo, StorageError> {
    let restricted = restrictions::is_shown(tx, person)?;
    let member = |id: &str| -> Result<ChatMember, StorageError> {
        Ok(ChatMember { contact_id: id.to_owned(), name: directory::name_of(tx, id)?, nickname: None, admin: false })
    };
    Ok(ChatInfo {
        described: false,
        kind: 15,
        encrypted: true,
        member: true,
        listed: false,
        admin: false,
        name: None,
        members: vec![member(person)?, member(account)?],
        mute_until_ms: mute_of(tx, person)?,
        folder: match folders::read(tx, person)? {
            ThreadFolder::Hidden if restricted => ThreadFolder::Inbox,
            folder => folder,
        },
        peer: Some(person.to_owned()),
        blocked: blocks::contains(tx, person)?,
        restricted,
        invite: String::new(),
        approval: None,
        disappearing: false,
        call: None,
    })
}

fn info_in_transaction(
    tx: &Transaction<'_>,
    account: &str,
    thread: &str,
) -> Result<Option<ChatInfo>, StorageError> {
    valid_id(thread)?;
    read_progress(tx, account)?;
    if threads_schema(tx)?.is_none() || !directory::available(tx)? {
        return Ok(None);
    }
    if directory::waiting(tx, account, thread)?.is_some() {
        return undescribed(tx, account, thread).map(Some);
    }
    let Some(meta) = read_thread(tx, thread)? else {
        return Ok(None);
    };
    let (rows, ours): (i64, i64) = tx.query_row(
        "SELECT count(*), coalesce(sum(contact_id=?2),0) FROM inbox_participants WHERE thread_id=?1",
        [thread, account],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let members = {
        let (nickname, join) = if nicknames::available(tx)? {
            ("n.name", "LEFT JOIN inbox_nicknames n ON n.thread_id=p.thread_id AND n.contact_id=p.contact_id")
        } else {
            ("NULL", "")
        };
        let shown = format!("coalesce({nickname},c.name)");
        let mut statement = tx.prepare(&format!(
            "SELECT p.contact_id, c.name, {nickname} FROM inbox_participants p
             LEFT JOIN inbox_contacts c ON c.contact_id=p.contact_id {join}
             WHERE p.thread_id=?1
             ORDER BY {shown} IS NULL, {shown} COLLATE NOCASE, p.contact_id LIMIT ?2"
        ))?;
        statement
            .query_map(params![thread, MAX_LISTED_MEMBERS], |r| {
                Ok(ChatMember {
                    contact_id: r.get(0)?,
                    name: r.get(1)?,
                    nickname: r.get(2)?,
                    admin: false,
                })
            })?
            .collect::<Result<Vec<_>, _>>()?
    };
    let mut members = members;
    for member in &mut members {
        member.admin = admins::is_admin(tx, thread, &member.contact_id)?;
    }
    let other = blocks::other_person(tx, account, thread, meta.kind, meta.encrypted)?;
    let facts = chat_facts::read(tx, thread)?;
    let restricted = restrictions::is_shown(tx, thread)?;
    // As for sending: a restriction can file the chat as hidden, and it stays usable.
    let folder = match folders::read(tx, thread)? {
        ThreadFolder::Hidden if restricted => ThreadFolder::Inbox,
        folder => folder,
    };
    Ok(Some(ChatInfo {
        described: true,
        invite: facts.invite,
        approval: facts.approval,
        disappearing: facts.disappearing,
        folder,
        restricted,
        blocked: other.as_ref().is_some_and(|(_, blocked)| *blocked),
        peer: other.map(|(contact, _)| contact),
        kind: meta.kind,
        encrypted: meta.encrypted,
        member: ours > 0,
        listed: rows > 0,
        admin: ours > 0 && admins::is_admin(tx, thread, account)?,
        name: meta.name.filter(|name| !name.trim().is_empty()),
        members,
        mute_until_ms: mute_of(tx, thread)?,
        call: if meta.encrypted { None } else { events::call(tx, thread)? },
    }))
}

impl InboxStore {
    /// Record mutes in order, the last per thread wins. 0 clears, any negative
    /// value means until turned off. Returns how many rows changed.
    pub fn apply_mutes(
        &mut self,
        account: &str,
        updates: &[(String, i64)],
    ) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_MUTE_UPDATES {
            return Err(error("input_invalid", "Too many chat mute updates"));
        }
        for (thread, _) in updates {
            valid_id(thread)?;
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !state::exact(&tx, "inbox_mutes", MUTES_TABLE)? {
            return Err(error("schema_unsupported", "Chat mutes unavailable"));
        }
        let mut count: i64 = tx.query_row("SELECT count(*) FROM inbox_mutes", [], |r| r.get(0))?;
        let mut changed = 0;
        for (thread, until) in updates {
            let until = (*until).max(-1);
            if until == 0 {
                let removed = tx.execute("DELETE FROM inbox_mutes WHERE thread_id=?1", [thread])?;
                count -= removed as i64;
                changed += removed;
                continue;
            }
            let updated = tx.execute(
                "UPDATE inbox_mutes SET until_ms=?2 WHERE thread_id=?1 AND until_ms<>?2",
                params![thread, until],
            )?;
            changed += updated;
            if updated == 0 && count < MAX_MUTE_ROWS {
                let inserted = tx.execute(
                    "INSERT OR IGNORE INTO inbox_mutes(thread_id,until_ms) VALUES(?1,?2)",
                    params![thread, until],
                )?;
                count += inserted as i64;
                changed += inserted;
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// `None` for a thread that is not saved here.
    pub fn chat_info(&self, account: &str, thread: &str) -> Result<Option<ChatInfo>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.unchecked_transaction()?;
        let found = info_in_transaction(&tx, account, thread)?;
        tx.commit()?;
        Ok(found)
    }
}

impl InboxReader {
    /// [`InboxStore::chat_info`] through the reader's integrity watch.
    pub fn chat_info(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
    ) -> Result<Option<ChatInfo>, StorageError> {
        self.read_checked(path, account, |tx| info_in_transaction(tx, account, thread))
    }

    /// Whether the account-wide mute applies to this thread's messages now.
    pub fn account_muted(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        valid_id(thread)?;
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            Ok(muted_at(mute_of(tx, thread)?, now_ms))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::inbox::{ContactName, InboxMessage, ParticipantChange, PlainRemoval, ThreadMeta};

    struct Dir(std::path::PathBuf);
    impl Dir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir()
                .join(format!("messengpui-manage-{label}-{}", std::process::id()));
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

    fn group(id: &str) -> ThreadMeta {
        ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind: 2,
            encrypted: false,
            last_activity_ms: 10,
            unread_count: None,
            has_messages: false,
        }
    }

    fn add(contact: &str) -> ParticipantChange {
        ParticipantChange::Add {
            thread_id: "42".into(),
            contact_id: contact.into(),
        }
    }

    #[test]
    fn chat_info_lists_members_by_name_and_hides_them_from_debug() {
        let dir = Dir::new("info");
        let db = dir.0.join("db");
        let mut store = InboxStore::open(&db, "1").unwrap();
        assert_eq!(store.chat_info("1", "42").unwrap(), None);
        store.upsert_threads("1", &[group("42")]).unwrap();
        let empty = store.chat_info("1", "42").unwrap().unwrap();
        assert!(!empty.listed && !empty.member);
        store
            .upsert_contacts(
                "1",
                &[ContactName {
                    contact_id: "8".into(),
                    name: Some("Synthetic Ann".into()),
                }],
            )
            .unwrap();
        store
            .apply_participants("1", &[add("9"), add("8"), add("1")])
            .unwrap();
        let info = InboxReader::default()
            .chat_info(&db, "1", "42")
            .unwrap()
            .unwrap();
        assert_eq!((info.kind, info.encrypted, info.member), (2, false, true));
        let order: Vec<_> = info.members.iter().map(|m| m.contact_id.as_str()).collect();
        assert_eq!(order, ["8", "1", "9"]);
        assert!(!format!("{info:?}").contains("Synthetic"));
        assert!(store.chat_info("2", "42").is_err());
    }

    #[test]
    fn a_call_goes_on_until_its_line_says_that_it_ended() {
        let dir = Dir::new("call");
        let mut store = InboxStore::open(&dir.0.join("db"), "1").unwrap();
        store.upsert_threads("1", &[group("42")]).unwrap();
        let call = |store: &mut InboxStore, at, line: &str| {
            let body = line.to_owned();
            let line = InboxMessage { id: format!("e{at}"), thread_id: "42".into(), sender_id: "8".into(), body, timestamp_ms: at };
            store.store_events("1", &[line]).unwrap();
            store.chat_info("1", "42").unwrap().unwrap().call.map(|call| (call.at_ms, call.video))
        };
        assert_eq!(call(&mut store, 1, "Ann named the group Call me."), None);
        assert_eq!(call(&mut store, 2, "Ann joined the video call."), Some((2, true)));
        assert_eq!(call(&mut store, 3, "You joined the call."), Some((3, false)));
        assert_eq!(call(&mut store, 4, "Ann set the nickname for Bo to Called."), Some((3, false)));
        assert_eq!(call(&mut store, 5, "The video call ended."), None);
        assert_eq!(call(&mut store, 6, "Bo joined the audio call."), Some((6, false)));
    }

    #[test]
    fn mutes_persist_expire_and_leave_with_a_deleted_chat() {
        let dir = Dir::new("mute");
        let db = dir.0.join("db");
        let mut store = InboxStore::open(&db, "1").unwrap();
        store.upsert_threads("1", &[group("42")]).unwrap();
        let set = |store: &mut InboxStore, until| {
            store.apply_mutes("1", &[("42".to_owned(), until)]).unwrap()
        };
        assert_eq!(set(&mut store, 0), 0);
        assert_eq!(set(&mut store, 1_000), 1);
        assert_eq!(set(&mut store, 1_000), 0);
        let mut reader = InboxReader::default();
        let mut muted = |now| reader.account_muted(&db, "1", "42", now).unwrap();
        assert!(muted(999));
        assert!(!muted(1_000));
        assert_eq!(set(&mut store, -5), 1);
        assert!(muted(i64::MAX));
        assert_eq!(
            store.chat_info("1", "42").unwrap().unwrap().mute_until_ms,
            -1
        );
        assert_eq!(set(&mut store, 0), 1);
        assert!(!muted(0));
        set(&mut store, -1);
        store
            .remove_plain("1", &[PlainRemoval::Thread { thread: "42" }])
            .unwrap();
        assert!(!muted(0));
        // A store reopened after a restart keeps working.
        drop(store);
        InboxStore::open(&db, "1").unwrap();
    }

    #[test]
    fn a_foreign_mute_table_is_refused() {
        let dir = Dir::new("foreign");
        let db = dir.0.join("db");
        drop(InboxStore::open(&db, "1").unwrap());
        let raw = rusqlite::Connection::open(&db).unwrap();
        raw.execute_batch("DROP TABLE inbox_mutes; CREATE TABLE inbox_mutes(thread_id TEXT)")
            .unwrap();
        drop(raw);
        assert!(InboxStore::open(&db, "1").is_err());
        assert!(
            InboxReader::default()
                .account_muted(&db, "1", "42", 0)
                .is_err()
        );
    }
}
