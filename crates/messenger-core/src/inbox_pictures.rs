//! Latest profile-picture URL per thread and per contact for the web inbox.
//!
//! One additive table, `inbox_pictures`, sits beside the directory tables. A resumed sync mostly
//! delivers changes, so a URL seen in an earlier launch must survive a restart. The links are
//! short-lived CDN links: a caller that finds one expired forgets it and waits for a fresh record.
//! Nothing here logs or formats a URL outside a result value.

use super::{InboxStore, StorageError, directory, error, read_progress, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};

pub(super) const PICTURES_TABLE: &str = "CREATE TABLE inbox_pictures(kind INTEGER NOT NULL CHECK(kind IN (0,1)),id TEXT NOT NULL,url TEXT NOT NULL CHECK(length(url)>0),PRIMARY KEY(kind,id)) STRICT";

/// Most rows accepted by one call.
pub const MAX_PICTURE_UPDATES: usize = 1_000;
/// Longest URL stored, in bytes.
pub const MAX_PICTURE_URL_BYTES: usize = 8_192;
/// Most rows kept per owner kind, and most returned by one read.
pub const MAX_PICTURE_ROWS: i64 = 20_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PictureOwner {
    Thread,
    Contact,
}

impl PictureOwner {
    fn code(self) -> i64 {
        match self { Self::Thread => 0, Self::Contact => 1 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureUpdate {
    pub owner: PictureOwner,
    pub id: String,
    pub url: String,
}

/// What the store remembers: URLs by thread and by contact, and the other person
/// for each private thread with complete participant data.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredPictures {
    pub threads: Vec<(String, String)>,
    pub contacts: Vec<(String, String)>,
    pub peers: Vec<(String, String)>,
}

// A partially synced group can have two participants. Only confirmed private
// threads can substitute the other person's photo for a thread picture. The
// encrypted chat with yourself, whose one participant is the account, shows its own.
const PEERS: &str = "SELECT t.thread_id,p.contact_id FROM inbox_threads t
    JOIN inbox_participants p ON p.thread_id=t.thread_id AND (p.contact_id<>?1 OR t.kind=15
        AND NOT EXISTS(SELECT 1 FROM inbox_participants other WHERE other.thread_id=t.thread_id AND other.contact_id<>?1))
    WHERE ((t.kind=15 AND t.encrypted=1) OR (t.kind=1 AND t.encrypted=0))
      AND EXISTS(SELECT 1 FROM inbox_participants me WHERE me.thread_id=t.thread_id AND me.contact_id=?1)
      AND (SELECT count(*) FROM inbox_participants q WHERE q.thread_id=t.thread_id)=2-(p.contact_id=?1)";

fn exact(connection: &Connection) -> Result<bool, StorageError> {
    let schema: Option<String> = connection.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='inbox_pictures' COLLATE NOCASE AND type IN ('table','view')",
        [], |r| r.get(0),
    ).optional()?;
    match schema.as_deref() {
        None => Ok(false),
        Some(sql) if sql == PICTURES_TABLE => Ok(true),
        Some(_) => Err(error("schema_unsupported", "Unsupported inbox database schema")),
    }
}

/// Creates the table when it is absent. Older stores gain it on their next writable open.
pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !exact(tx)? { tx.execute_batch(PICTURES_TABLE)?; }
    Ok(())
}

fn valid_url(url: &str) -> Result<(), StorageError> {
    if url.is_empty() || url.len() > MAX_PICTURE_URL_BYTES || url.chars().any(char::is_control) {
        return Err(error("input_invalid", "Invalid inbox picture link"));
    }
    Ok(())
}

impl InboxStore {
    /// Keep the newest link per owner. Returns how many rows were inserted or changed.
    pub fn upsert_pictures(&mut self, account: &str, updates: &[PictureUpdate]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if updates.len() > MAX_PICTURE_UPDATES { return Err(error("input_invalid", "Too many inbox picture updates")); }
        for update in updates { valid_id(&update.id)?; valid_url(&update.url)?; }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !exact(&tx)? { return Err(error("schema_unsupported", "Inbox pictures are unavailable")); }
        let mut counts = [0i64; 2];
        for kind in 0..2 {
            counts[kind] = tx.query_row("SELECT count(*) FROM inbox_pictures WHERE kind=?1", [kind as i64], |r| r.get(0))?;
        }
        let mut changed = 0;
        for update in updates {
            let kind = update.owner.code();
            let known: Option<String> = tx.query_row(
                "SELECT url FROM inbox_pictures WHERE kind=?1 AND id=?2", params![kind, update.id], |r| r.get(0)).optional()?;
            match known {
                None if counts[kind as usize] >= MAX_PICTURE_ROWS => {}
                None => {
                    tx.execute("INSERT INTO inbox_pictures(kind,id,url) VALUES(?1,?2,?3)", params![kind, update.id, update.url])?;
                    counts[kind as usize] += 1;
                    changed += 1;
                }
                Some(old) if old != update.url => {
                    tx.execute("UPDATE inbox_pictures SET url=?3 WHERE kind=?1 AND id=?2", params![kind, update.id, update.url])?;
                    changed += 1;
                }
                Some(_) => {}
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// Forget links that the CDN no longer accepts. A fresh record stores a new one.
    pub fn forget_pictures(&mut self, account: &str, urls: &[String]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if urls.len() > MAX_PICTURE_UPDATES { return Err(error("input_invalid", "Too many inbox picture updates")); }
        for url in urls { valid_url(url)?; }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !exact(&tx)? { return Ok(0); }
        let mut removed = 0;
        for url in urls { removed += tx.execute("DELETE FROM inbox_pictures WHERE url=?1", [url])?; }
        tx.commit()?;
        Ok(removed)
    }

    /// Everything remembered, at most [`MAX_PICTURE_ROWS`] rows per list.
    pub fn stored_pictures(&self, account: &str) -> Result<StoredPictures, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        let mut found = StoredPictures::default();
        if !exact(&tx)? { return Ok(found); }
        for (kind, list) in [(0i64, &mut found.threads), (1i64, &mut found.contacts)] {
            let mut statement = tx.prepare("SELECT id,url FROM inbox_pictures WHERE kind=?1 ORDER BY rowid DESC LIMIT ?2")?;
            let rows = statement.query_map(params![kind, MAX_PICTURE_ROWS], |r| Ok((r.get(0)?, r.get(1)?)))?;
            *list = rows.collect::<Result<_, _>>()?;
        }
        if super::threads_schema(&tx)?.is_some() && directory::available(&tx)? {
            let mut statement = tx.prepare(&format!("{PEERS} LIMIT ?2"))?;
            let rows = statement.query_map(params![account, MAX_PICTURE_ROWS], |r| Ok((r.get(0)?, r.get(1)?)))?;
            found.peers = rows.collect::<Result<_, _>>()?;
        }
        tx.commit()?;
        Ok(found)
    }

    /// Resolve only the thread keys affected by an incremental sync. Matching
    /// entries correspond to the exact input order, including absent peers.
    pub fn picture_peers(&self, account: &str, threads: &[String]) -> Result<Vec<Option<String>>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if threads.len() > MAX_PICTURE_UPDATES { return Err(error("input_invalid", "Too many inbox picture lookups")); }
        for id in threads { valid_id(id)?; }
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        if super::threads_schema(&tx)?.is_none() || !directory::available(&tx)? {
            return Ok(vec![None; threads.len()]);
        }
        let mut statement = tx.prepare(&format!("{PEERS} AND t.thread_id=?2"))?;
        let mut peers = Vec::with_capacity(threads.len());
        for thread in threads {
            peers.push(statement.query_row([account, thread.as_str()], |r| r.get(1)).optional()?);
        }
        drop(statement);
        tx.commit()?;
        Ok(peers)
    }
}

impl InboxStore {
    /// Clear a particular chat picture. Several contacts and threads can
    /// share the same URL, so this differs from retiring an expired URL.
    pub fn clear_thread_pictures(&mut self, account:&str, threads:&[String]) -> Result<usize,StorageError> {
        if account!=self.account { return Err(error("owner_mismatch","Inbox belongs to another account")); }
        if threads.len()>MAX_PICTURE_UPDATES { return Err(error("input_invalid","Too many picture updates")); }
        let tx=self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx,account)?;
        if !exact(&tx)? { return Err(error("schema_unsupported","Inbox pictures are unavailable")); }
        let mut removed=0;
        {
            let mut clear=tx.prepare("DELETE FROM inbox_pictures WHERE kind=0 AND id=?1")?;
            for id in threads {
                valid_id(id)?;
                removed+=clear.execute([id])?;
            }
        }
        tx.commit()?;
        Ok(removed)
    }
}
