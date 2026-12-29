//! Votes on polls of encrypted group chats.
//!
//! The question and options are the message's own (`inbox_readable`); its key is a sealed file
//! the app keeps and is never stored here. A row of `inbox_sealed_polls` says that the key was
//! kept, so the poll counts votes. A voter has one row, which an emptied vote keeps, so that an
//! older one cannot come back. A vote that came before its poll waits, still sealed, within a
//! bound. Triggers drop all of this with the poll's message and on unsend, whichever code path does
//! it. Voters and choices are personal data: nothing here logs or formats them.

use super::{
    InboxStore, MessageDetail, MessageKind, Poll, PollChoice, StorageError, error, polls, read_progress, readable,
    removals, state, valid_id,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::HashMap;

const SEALED: &str = "CREATE TABLE inbox_sealed_polls(message_id TEXT PRIMARY KEY) STRICT, WITHOUT ROWID";
const VOTES: &str = "CREATE TABLE inbox_sealed_votes(message_id TEXT NOT NULL,voter_id TEXT NOT NULL,at_ms INTEGER NOT NULL CHECK(at_ms>0),choices BLOB NOT NULL,PRIMARY KEY(message_id,voter_id)) STRICT, WITHOUT ROWID";
const HELD: &str = "CREATE TABLE inbox_held_votes(vote_id TEXT PRIMARY KEY,poll_id TEXT NOT NULL,thread_id TEXT NOT NULL,voter_id TEXT NOT NULL,payload BLOB NOT NULL,iv BLOB NOT NULL) STRICT";
const GONE: &str = "BEGIN DELETE FROM inbox_sealed_polls WHERE message_id=NEW_ID; DELETE FROM inbox_sealed_votes WHERE message_id=NEW_ID; DELETE FROM inbox_held_votes WHERE poll_id=NEW_ID; END";

/// Most votes waiting for their poll, and most of them from one voter for one poll. The oldest
/// makes room.
pub const MAX_HELD_VOTES: i64 = 256;
pub const MAX_HELD_PER_VOTER: i64 = 4;
/// The largest group there is.
const MAX_VOTERS: i64 = 1_024;
/// Most votes kept in all. A new voter past it is dropped.
const MAX_VOTE_ROWS: i64 = 100_000;

/// A vote whose poll has not come yet.
#[derive(Clone, PartialEq, Eq)]
pub struct HeldVote {
    pub thread_id: String,
    /// The message ID of the poll.
    pub poll_id: String,
    /// The message ID of the vote.
    pub vote_id: String,
    pub voter_id: String,
    pub payload: Vec<u8>,
    pub iv: [u8; 12],
}

/// Names nothing: every field is a person, a chat, a message or their sealed choice.
impl std::fmt::Debug for HeldVote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("HeldVote(..)")
    }
}

/// What a vote for a message ID of a chat can do.
#[derive(Clone, PartialEq, Eq)]
pub enum SealedPoll {
    /// It can be opened. `author` made the poll.
    Open { author: String },
    /// The message has not come. The vote can wait.
    Absent,
    /// The message is not a poll that counts votes, or was removed or unsent.
    Refused,
}

fn triggers() -> [(&'static str, String); 3] {
    let on = |name: &'static str, when: &str, id: &str| {
        (name, format!("CREATE TRIGGER {name} AFTER {when} {}", GONE.replace("NEW_ID", id)))
    };
    [
        on("inbox_sealed_poll_deleted", "DELETE ON inbox_messages", "OLD.id"),
        on("inbox_sealed_poll_unsent_added", "INSERT ON inbox_message_state WHEN NEW.unsent=1", "NEW.message_id"),
        on("inbox_sealed_poll_unsent_set", "UPDATE OF unsent ON inbox_message_state WHEN NEW.unsent=1", "NEW.message_id"),
    ]
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    for (name, ddl) in [("inbox_sealed_polls", SEALED), ("inbox_sealed_votes", VOTES), ("inbox_held_votes", HELD)] {
        if !state::exact(tx, name, ddl)? {
            tx.execute_batch(ddl)?;
        }
    }
    for (name, ddl) in triggers() {
        if !readable::schema_matches(tx, "trigger", name, &ddl)? {
            tx.execute_batch(&ddl)?;
        }
    }
    // What a removal left behind if a database lost its triggers.
    for table in ["inbox_sealed_polls", "inbox_sealed_votes"] {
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

fn available(db: &Connection) -> Result<bool, StorageError> {
    Ok(state::exact(db, "inbox_sealed_polls", SEALED)?
        && state::exact(db, "inbox_sealed_votes", VOTES)?
        && state::exact(db, "inbox_held_votes", HELD)?)
}

/// A chat was deleted or cleared. Votes waiting in it go: their polls are not wanted.
pub(super) fn retire_thread(tx: &Transaction<'_>, thread: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.execute("DELETE FROM inbox_held_votes WHERE thread_id=?1", [thread])?;
    }
    Ok(())
}

/// Adds the counted votes to the details of the polls that have a key. A page without a poll asks
/// nothing.
pub(super) fn fill(db: &Connection, account: &str, found: &mut HashMap<String, MessageDetail>) -> Result<(), StorageError> {
    if found.values().all(|detail| detail.poll_text.is_none()) || !available(db)? {
        return Ok(());
    }
    let mut names = HashMap::<(String, String), String>::new();
    for (id, detail) in found.iter_mut() {
        let Some(text) = &detail.poll_text else { continue };
        let thread: Option<String> = db
            .prepare_cached(
                "SELECT m.thread_id FROM inbox_sealed_polls p JOIN inbox_messages m ON m.id=p.message_id
                 WHERE p.message_id=?1",
            )?
            .query_row([id], |r| r.get(0))
            .optional()?;
        let Some(thread) = thread else { continue };
        let mut options: Vec<PollChoice> = text.options.iter().enumerate()
            .map(|(at, option)| PollChoice { id: at as i64 + 1, text: option.clone(), votes: 0, mine: false, voters: Vec::new(), voter_ids: Vec::new() })
            .collect();
        let mut query = db.prepare_cached(
            "SELECT voter_id,choices FROM inbox_sealed_votes WHERE message_id=?1
             ORDER BY voter_id<>?2,at_ms,voter_id",
        )?;
        let mut rows = query.query([id.as_str(), account])?;
        while let Some(row) = rows.next()? {
            let voter: String = row.get(0)?;
            let choices: Vec<u8> = row.get(1)?;
            for at in choices {
                let Some(option) = options.get_mut(usize::from(at)) else { continue };
                option.votes += 1;
                option.mine |= voter == account;
                if option.voters.len() >= polls::MAX_VOTER_NAMES {
                    continue;
                }
                option.voter_ids.push(voter.clone());
                let name = if voter == account {
                    "You".to_owned()
                } else {
                    names.entry((thread.clone(), voter.clone())).or_insert_with(|| {
                        InboxStore::name_in_thread(db, &thread, &voter).unwrap_or_default()
                            .unwrap_or_else(|| "Someone".to_owned())
                    }).clone()
                };
                option.voters.push(name);
            }
        }
        // There is one poll to a message, so any positive number names it.
        detail.poll_votes = Some(Poll { id: 1, question: text.question.clone(), options });
    }
    Ok(())
}

impl InboxStore {
    fn votes_tx(&mut self, account: &str) -> Result<Transaction<'_>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox vote state unavailable"));
        }
        Ok(tx)
    }

    /// The key of this poll is kept: its votes count from now. False unless the message is a poll
    /// of this chat whose words are saved.
    pub fn keep_sealed_poll(&mut self, account: &str, thread_id: &str, message_id: &str) -> Result<bool, StorageError> {
        valid_id(thread_id)?;
        valid_id(message_id)?;
        let tx = self.votes_tx(account)?;
        let kept = tx.execute(
            "INSERT OR IGNORE INTO inbox_sealed_polls(message_id)
             SELECT m.id FROM inbox_messages m JOIN inbox_message_state s ON s.message_id=m.id
             JOIN inbox_poll_texts t ON t.message_id=m.id
             WHERE m.id=?1 AND m.thread_id=?2 AND s.kind=?3 AND s.unsent=0",
            params![message_id, thread_id, MessageKind::Poll.code()],
        )?;
        tx.commit()?;
        Ok(kept > 0)
    }

    pub fn sealed_poll(&mut self, account: &str, thread_id: &str, message_id: &str) -> Result<SealedPoll, StorageError> {
        valid_id(thread_id)?;
        valid_id(message_id)?;
        let tx = self.votes_tx(account)?;
        let row: Option<(String, bool)> = tx
            .query_row(
                "SELECT m.sender_id,m.thread_id=?2 AND EXISTS(SELECT 1 FROM inbox_sealed_polls p WHERE p.message_id=m.id)
                 FROM inbox_messages m WHERE m.id=?1",
                [message_id, thread_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((author, true)) => SealedPoll::Open { author },
            Some(_) => SealedPoll::Refused,
            None if removals::removed_here(&tx, message_id)? => SealedPoll::Refused,
            None => SealedPoll::Absent,
        })
    }

    /// Keeps what `voter` chose at `at_ms`, by the positions of the options, unless a choice of
    /// theirs from that time or later is kept. No positions take the vote back. True when the
    /// counted votes changed.
    pub fn store_sealed_vote(&mut self, account: &str, thread_id: &str, poll_id: &str, voter_id: &str, at_ms: u64,
        choices: &[u8]) -> Result<bool, StorageError> {
        valid_id(thread_id)?;
        valid_id(poll_id)?;
        valid_id(voter_id)?;
        let mut choices = choices.to_vec();
        choices.sort_unstable();
        choices.dedup();
        let at = i64::try_from(at_ms).unwrap_or(0);
        if at <= 0 || choices.iter().any(|&at| usize::from(at) >= readable::MAX_OPTIONS) {
            return Ok(false);
        }
        let tx = self.votes_tx(account)?;
        let counted: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM inbox_sealed_polls p JOIN inbox_messages m ON m.id=p.message_id
             WHERE p.message_id=?1 AND m.thread_id=?2)",
            [poll_id, thread_id],
            |r| r.get(0),
        )?;
        if !counted {
            return Ok(false);
        }
        let saved: Option<(i64, Vec<u8>)> = tx
            .query_row("SELECT at_ms,choices FROM inbox_sealed_votes WHERE message_id=?1 AND voter_id=?2",
                [poll_id, voter_id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        match &saved {
            Some((saved_at, _)) if at <= *saved_at => return Ok(false),
            Some(_) => {}
            None => {
                let (of_poll, all): (i64, i64) = tx.query_row(
                    "SELECT (SELECT count(*) FROM inbox_sealed_votes WHERE message_id=?1),
                            (SELECT count(*) FROM inbox_sealed_votes)",
                    [poll_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                if of_poll >= MAX_VOTERS || all >= MAX_VOTE_ROWS {
                    return Ok(false);
                }
            }
        }
        tx.execute(
            "INSERT OR REPLACE INTO inbox_sealed_votes(message_id,voter_id,at_ms,choices) VALUES(?1,?2,?3,?4)",
            params![poll_id, voter_id, at, choices],
        )?;
        tx.commit()?;
        Ok(saved.map_or_else(|| !choices.is_empty(), |(_, before)| before != choices))
    }

    /// Keeps a vote until its poll comes.
    pub fn hold_vote(&mut self, account: &str, vote: &HeldVote) -> Result<(), StorageError> {
        for id in [&vote.thread_id, &vote.poll_id, &vote.vote_id, &vote.voter_id] {
            valid_id(id)?;
        }
        let tx = self.votes_tx(account)?;
        tx.execute(
            "INSERT OR IGNORE INTO inbox_held_votes(vote_id,poll_id,thread_id,voter_id,payload,iv)
             VALUES(?1,?2,?3,?4,?5,?6)",
            params![vote.vote_id, vote.poll_id, vote.thread_id, vote.voter_id, vote.payload, &vote.iv[..]],
        )?;
        tx.execute(
            "DELETE FROM inbox_held_votes WHERE poll_id=?1 AND voter_id=?2 AND rowid NOT IN
             (SELECT rowid FROM inbox_held_votes WHERE poll_id=?1 AND voter_id=?2 ORDER BY rowid DESC LIMIT ?3)",
            params![vote.poll_id, vote.voter_id, MAX_HELD_PER_VOTER],
        )?;
        tx.execute(
            "DELETE FROM inbox_held_votes WHERE rowid NOT IN
             (SELECT rowid FROM inbox_held_votes ORDER BY rowid DESC LIMIT ?1)",
            [MAX_HELD_VOTES],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// The votes that waited for this poll of this chat, in the order they came. They stop waiting.
    pub fn take_held_votes(&mut self, account: &str, thread_id: &str, poll_id: &str) -> Result<Vec<HeldVote>, StorageError> {
        valid_id(thread_id)?;
        valid_id(poll_id)?;
        let tx = self.votes_tx(account)?;
        let found = tx
            .prepare(
                "SELECT vote_id,voter_id,payload,iv FROM inbox_held_votes WHERE poll_id=?1 AND thread_id=?2 ORDER BY rowid",
            )?
            .query_map([poll_id, thread_id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?, r.get::<_, Vec<u8>>(3)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        tx.execute("DELETE FROM inbox_held_votes WHERE poll_id=?1 AND thread_id=?2", [poll_id, thread_id])?;
        tx.commit()?;
        Ok(found.into_iter().filter_map(|(vote_id, voter_id, payload, iv)| {
            Some(HeldVote { thread_id: thread_id.to_owned(), poll_id: poll_id.to_owned(), vote_id, voter_id, payload,
                iv: iv.try_into().ok()? })
        }).collect())
    }
}

#[cfg(test)]
#[path = "inbox_sealed_votes_tests.rs"]
mod tests;
