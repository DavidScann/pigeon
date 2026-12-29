//! Polls of unencrypted group chats: the question, the options and who voted.
//!
//! Four additive tables. A poll is shown on an event line (see `inbox_events`), so it is never a
//! message: nothing that reads messages can pick one up. The line is the newest one about the poll,
//! as in Messenger: each vote moves it to the end of the chat, and the older lines stay as text.
//! Rows of one poll may arrive in any order and any number of times. Some name no chat, so
//! options and votes are kept by poll ID until a row says which chat the poll is in. A vote
//! taken back stays as an absent row, so an older copy of the vote cannot bring it back.
//! Questions, options and voters are personal data: nothing here logs or formats them.

use super::{InboxReader, InboxStore, StorageError, error, read_progress, read_thread, removals, state, valid_id};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};
use std::path::Path;

pub(super) const POLLS_DDL: &str = "CREATE TABLE inbox_polls(thread_id TEXT NOT NULL,poll_id INTEGER NOT NULL UNIQUE,question TEXT NOT NULL,message_id TEXT NOT NULL,anchor INTEGER NOT NULL CHECK(anchor BETWEEN 0 AND 2),PRIMARY KEY(thread_id,poll_id)) STRICT, WITHOUT ROWID";
pub(super) const OPTIONS_DDL: &str = "CREATE TABLE inbox_poll_options(poll_id INTEGER NOT NULL,option_id INTEGER NOT NULL,text TEXT NOT NULL CHECK(length(text)>0),sort_key INTEGER NOT NULL,PRIMARY KEY(poll_id,option_id)) STRICT, WITHOUT ROWID";
pub(super) const VOTES_DDL: &str = "CREATE TABLE inbox_poll_votes(poll_id INTEGER NOT NULL,option_id INTEGER NOT NULL,voter_id TEXT NOT NULL,at_ms INTEGER NOT NULL CHECK(at_ms>=0),present INTEGER NOT NULL CHECK(present IN(0,1)),PRIMARY KEY(poll_id,option_id,voter_id)) STRICT, WITHOUT ROWID";
/// Every line about a poll, so that the one before is known when the newest is removed.
pub(super) const LINES_DDL: &str = "CREATE TABLE inbox_poll_lines(poll_id INTEGER NOT NULL,message_id TEXT NOT NULL,PRIMARY KEY(poll_id,message_id)) STRICT, WITHOUT ROWID";

/// Most rows accepted by one call.
pub const MAX_POLL_ROWS: usize = 5_000;
/// Most options of one poll. A further one is dropped.
pub const MAX_POLL_OPTIONS: usize = 100;
/// Longest stored question or option. A longer one is dropped.
pub const MAX_POLL_TEXT_BYTES: usize = 2_048;
/// Voter names listed for one option. The count is not limited.
pub(super) const MAX_VOTER_NAMES: usize = 100;
// Rows kept. One past a cap is dropped, never an error.
const MAX_POLLS: i64 = 10_000;
const MAX_OPTION_ROWS: i64 = 100_000;
const MAX_VOTE_ROWS: i64 = 200_000;
const MAX_LINE_ROWS: i64 = 100_000;

/// `inbox_polls.anchor`: how sure it is that `message_id` announced the poll.
const NO_LINE: i64 = 0;
const CARD_LINE: i64 = 1;
const CREATE_LINE: i64 = 2;

#[derive(Clone, PartialEq, Eq)]
pub enum PollChange {
    /// The poll exists.
    Seen,
    Option { option_id: i64, text: String, sort_key: Option<i64> },
    Vote { option_id: i64, voter_id: String, removed: bool },
    /// The card attached to a message of the poll: its question and first options.
    /// `declared` when the server marked the attachment as a poll. An undeclared card
    /// only fills in a poll another row has named.
    Card { question: String, options: Vec<(i64, String)>, declared: bool },
}

/// One row about one poll.
#[derive(Clone, PartialEq, Eq)]
pub struct PollUpdate {
    pub poll_id: i64,
    pub thread_id: Option<String>,
    /// The event line this row points at.
    pub message_id: Option<String>,
    /// Whether that line created the poll, when the row says.
    pub creation: Option<bool>,
    /// The row's time, or 0.
    pub at_ms: u64,
    pub change: PollChange,
}

#[derive(Clone, PartialEq, Eq)]
pub struct PollChoice {
    pub id: i64,
    pub text: String,
    pub votes: usize,
    /// The account voted for it.
    pub mine: bool,
    /// Ready to show, the account first as "You". Bounded.
    pub voters: Vec<String>,
    /// The IDs of `voters`, in the same order.
    pub voter_ids: Vec<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct Poll {
    pub id: i64,
    /// Empty when no row has carried it.
    pub question: String,
    /// In creation order.
    pub options: Vec<PollChoice>,
}

impl std::fmt::Debug for Poll {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Poll").field("options", &self.options.len()).finish_non_exhaustive()
    }
}

/// What a vote is checked against.
#[derive(Clone, PartialEq, Eq)]
pub struct PollSelection {
    pub options: Vec<i64>,
    /// The options' texts, in the same order.
    pub texts: Vec<String>,
    /// Sorted.
    pub mine: Vec<i64>,
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    for (name, ddl) in [
        ("inbox_polls", POLLS_DDL),
        ("inbox_poll_options", OPTIONS_DDL),
        ("inbox_poll_votes", VOTES_DDL),
        ("inbox_poll_lines", LINES_DDL),
    ] {
        if !state::exact(tx, name, ddl)? {
            tx.execute_batch(ddl)?;
        }
    }
    Ok(())
}

/// False for a store that has not been migrated: it shows the plain event lines.
pub(super) fn available(db: &Connection) -> Result<bool, StorageError> {
    Ok(state::exact(db, "inbox_polls", POLLS_DDL)?
        && state::exact(db, "inbox_poll_options", OPTIONS_DDL)?
        && state::exact(db, "inbox_poll_votes", VOTES_DDL)?
        && state::exact(db, "inbox_poll_lines", LINES_DDL)?)
}

fn usable(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= MAX_POLL_TEXT_BYTES
        && !text.chars().any(|c| c.is_control() && c != '\n')
}

fn delete(tx: &Transaction<'_>, poll: i64) -> Result<usize, StorageError> {
    let mut changed = 0;
    for sql in [
        "DELETE FROM inbox_poll_options WHERE poll_id=?1",
        "DELETE FROM inbox_poll_votes WHERE poll_id=?1",
        "DELETE FROM inbox_poll_lines WHERE poll_id=?1",
        "DELETE FROM inbox_polls WHERE poll_id=?1",
    ] {
        changed += tx.prepare_cached(sql)?.execute([poll])?;
    }
    Ok(changed)
}

/// The line that announced a poll was removed or unsent.
pub(super) fn retire_message(tx: &Transaction<'_>, thread: &str, id: &str) -> Result<usize, StorageError> {
    if !available(tx)? {
        return Ok(0);
    }
    let polls = tx
        .prepare_cached("SELECT poll_id FROM inbox_polls WHERE thread_id=?1 AND message_id=?2")?
        .query_map([thread, id], |r| r.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut changed = 0;
    for poll in polls {
        changed += delete(tx, poll)?;
    }
    Ok(changed)
}

/// A chat was deleted or cleared. Rows no poll row has claimed go too: they could be its.
pub(super) fn retire_thread(tx: &Transaction<'_>, thread: &str) -> Result<(), StorageError> {
    super::sealed_votes::retire_thread(tx, thread)?;
    if !available(tx)? {
        return Ok(());
    }
    for table in ["inbox_poll_options", "inbox_poll_votes", "inbox_poll_lines"] {
        tx.execute(
            &format!(
                "DELETE FROM {table} WHERE poll_id IN (SELECT poll_id FROM inbox_polls WHERE thread_id=?1)
                 OR poll_id NOT IN (SELECT poll_id FROM inbox_polls)"
            ),
            [thread],
        )?;
    }
    tx.execute("DELETE FROM inbox_polls WHERE thread_id=?1", [thread])?;
    Ok(())
}

pub(super) fn withdrawn(tx: &Transaction<'_>, thread: &str, id: &str) -> Result<bool, StorageError> {
    Ok(removals::removed_here(tx, id)?
        || tx
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM inbox_plain_withdrawals WHERE thread_id=?1 AND message_id=?2)",
            )?
            .query_row([thread, id], |r| r.get::<_, bool>(0))?)
}

/// Whether nothing of this chat's poll may be kept: it is encrypted, or the row belongs to a
/// part of the chat that was cleared.
fn refused_chat(tx: &Transaction<'_>, thread: &str, at: u64) -> Result<bool, StorageError> {
    let meta = read_thread(tx, thread)?;
    if meta.as_ref().is_some_and(|meta| meta.encrypted) {
        return Ok(true);
    }
    let cleared: Option<i64> = tx
        .prepare_cached("SELECT through_ms FROM inbox_plain_clears WHERE thread_id=?1")?
        .query_row([thread], |r| r.get(0))
        .optional()?;
    Ok(cleared.is_some_and(|through| meta.is_none() || at > 0 && at <= through.max(0) as u64))
}

struct Counts {
    polls: i64,
    options: i64,
    votes: i64,
    lines: i64,
}

fn count(tx: &Transaction<'_>, table: &str) -> Result<i64, StorageError> {
    Ok(tx.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?)
}

fn stored_thread(tx: &Connection, poll: i64) -> Result<Option<String>, StorageError> {
    Ok(tx
        .prepare_cached("SELECT thread_id FROM inbox_polls WHERE poll_id=?1")?
        .query_row([poll], |r| r.get(0))
        .optional()?)
}

fn put_option(
    tx: &Transaction<'_>,
    counts: &mut Counts,
    poll: i64,
    option: i64,
    text: &str,
    sort_key: Option<i64>,
    replace: bool,
) -> Result<usize, StorageError> {
    if option <= 0 || !usable(text) {
        return Ok(0);
    }
    let known: bool = tx
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM inbox_poll_options WHERE poll_id=?1 AND option_id=?2)")?
        .query_row([poll, option], |r| r.get(0))?;
    if known {
        if !replace {
            return Ok(0);
        }
        return Ok(tx
            .prepare_cached(
                "UPDATE inbox_poll_options SET text=?3,sort_key=coalesce(?4,sort_key)
                 WHERE poll_id=?1 AND option_id=?2 AND (text<>?3 OR sort_key<>coalesce(?4,sort_key))",
            )?
            .execute(params![poll, option, text, sort_key])?);
    }
    let of_poll: i64 = tx
        .prepare_cached("SELECT count(*) FROM inbox_poll_options WHERE poll_id=?1")?
        .query_row([poll], |r| r.get(0))?;
    if of_poll >= MAX_POLL_OPTIONS as i64 || counts.options >= MAX_OPTION_ROWS {
        return Ok(0);
    }
    counts.options += 1;
    Ok(tx
        .prepare_cached("INSERT INTO inbox_poll_options(poll_id,option_id,text,sort_key) VALUES(?1,?2,?3,?4)")?
        .execute(params![poll, option, text, sort_key.unwrap_or(i64::MAX)])?)
}

/// The newer of two rows about one vote wins. At the same time a removal wins, since a removal
/// may carry the time of the vote it takes back. A row without a time applies as it arrives.
fn put_vote(
    tx: &Transaction<'_>,
    counts: &mut Counts,
    poll: i64,
    option: i64,
    voter: &str,
    at: u64,
    removed: bool,
) -> Result<usize, StorageError> {
    if option <= 0 || valid_id(voter).is_err() {
        return Ok(0);
    }
    let at = i64::try_from(at).unwrap_or(0);
    let present = i64::from(!removed);
    let saved: Option<(i64, i64)> = tx
        .prepare_cached(
            "SELECT at_ms,present FROM inbox_poll_votes WHERE poll_id=?1 AND option_id=?2 AND voter_id=?3",
        )?
        .query_row(params![poll, option, voter], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    let Some((saved_at, saved_present)) = saved else {
        if counts.votes >= MAX_VOTE_ROWS {
            return Ok(0);
        }
        counts.votes += 1;
        tx.prepare_cached("INSERT INTO inbox_poll_votes(poll_id,option_id,voter_id,at_ms,present) VALUES(?1,?2,?3,?4,?5)")?
            .execute(params![poll, option, voter, at, present])?;
        return Ok(usize::from(!removed));
    };
    let newer = at == 0 || at > saved_at || at == saved_at && removed;
    if !newer {
        return Ok(0);
    }
    tx.prepare_cached(
        "UPDATE inbox_poll_votes SET at_ms=max(at_ms,?4),present=?5 WHERE poll_id=?1 AND option_id=?2 AND voter_id=?3",
    )?
    .execute(params![poll, option, voter, at, present])?;
    Ok(usize::from(saved_present != present))
}

/// Move the line a poll is shown on. A surer line wins and the first of two equals stays.
fn put_line(
    tx: &Transaction<'_>,
    poll: i64,
    message: &str,
    rank: i64,
) -> Result<usize, StorageError> {
    if valid_id(message).is_err() {
        return Ok(0);
    }
    Ok(tx
        .prepare_cached("UPDATE inbox_polls SET message_id=?2,anchor=?3 WHERE poll_id=?1 AND anchor<?3")?
        .execute(params![poll, message, rank])?)
}

impl InboxStore {
    /// Keep poll rows. Rows of an encrypted chat, a cleared part of a chat or a removed
    /// announcement are ignored. Returns how many visible things changed.
    pub fn store_polls(&mut self, account: &str, updates: &[PollUpdate]) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if updates.len() > MAX_POLL_ROWS {
            return Err(error("input_invalid", "Too many poll rows"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox polls are unavailable"));
        }
        // Which chat each poll is in: what is stored, else the first row that names one.
        let mut threads = HashMap::<i64, String>::new();
        for update in updates.iter().filter(|u| u.poll_id > 0) {
            if threads.contains_key(&update.poll_id) {
                continue;
            }
            let thread = match stored_thread(&tx, update.poll_id)? {
                Some(thread) => Some(thread),
                None => update.thread_id.clone().filter(|id| valid_id(id).is_ok()),
            };
            if let Some(thread) = thread {
                threads.insert(update.poll_id, thread);
            }
        }
        let elsewhere = |update: &PollUpdate| {
            matches!((&update.thread_id, threads.get(&update.poll_id)), (Some(said), Some(known)) if said != known)
        };
        let mut changed = 0;
        let mut refused = HashSet::new();
        for update in updates {
            let Some(thread) = threads.get(&update.poll_id).filter(|_| !elsewhere(update)) else {
                continue;
            };
            if refused_chat(&tx, thread, update.at_ms)? {
                refused.insert(update.poll_id);
                continue;
            }
            let announces = update.creation == Some(true) || matches!(update.change, PollChange::Card { .. });
            if let Some(message) = update.message_id.as_deref().filter(|_| announces)
                && withdrawn(&tx, thread, message)?
            {
                // A card can sit on a later line too, so only the creation takes the poll with it.
                if update.creation == Some(true) {
                    refused.insert(update.poll_id);
                    changed += delete(&tx, update.poll_id)?;
                }
            }
        }
        let later: HashSet<(i64, &str)> = updates
            .iter()
            .filter(|u| u.creation == Some(false))
            .filter_map(|u| Some((u.poll_id, u.message_id.as_deref()?)))
            .collect();
        let mut counts = Counts {
            polls: count(&tx, "inbox_polls")?,
            options: count(&tx, "inbox_poll_options")?,
            votes: count(&tx, "inbox_poll_votes")?,
            lines: count(&tx, "inbox_poll_lines")?,
        };
        // Cards last: an undeclared one needs its poll named first.
        let cards = |u: &&PollUpdate| matches!(u.change, PollChange::Card { .. });
        for update in updates.iter().filter(|u| !cards(u)).chain(updates.iter().filter(cards)) {
            let poll = update.poll_id;
            if poll <= 0 || refused.contains(&poll) || elsewhere(update) {
                continue;
            }
            let thread = threads.get(&poll);
            let mut known = stored_thread(&tx, poll)?.is_some();
            if !known
                && let Some(thread) = thread
                && !matches!(update.change, PollChange::Card { declared: false, .. })
                && counts.polls < MAX_POLLS
            {
                counts.polls += 1;
                tx.prepare_cached(
                    "INSERT INTO inbox_polls(thread_id,poll_id,question,message_id,anchor) VALUES(?1,?2,'','',?3)",
                )?
                .execute(params![thread, poll, NO_LINE])?;
                known = true;
                changed += 1;
            }
            let line = update
                .message_id
                .as_deref()
                .filter(|message| match thread {
                    Some(thread) => !withdrawn(&tx, thread, message).unwrap_or(true),
                    None => false,
                });
            if let Some(message) = line.filter(|message| known && valid_id(message).is_ok())
                && counts.lines < MAX_LINE_ROWS
            {
                let new = tx
                    .prepare_cached("INSERT OR IGNORE INTO inbox_poll_lines(poll_id,message_id) VALUES(?1,?2)")?
                    .execute(params![poll, message])?;
                counts.lines += new as i64;
                changed += new;
            }
            match &update.change {
                PollChange::Card { question, options, .. } => {
                    if !known {
                        continue;
                    }
                    if usable(question) {
                        changed += tx
                            .prepare_cached("UPDATE inbox_polls SET question=?2 WHERE poll_id=?1 AND question<>?2")?
                            .execute(params![poll, question])?;
                    }
                    for (index, (option, text)) in options.iter().enumerate() {
                        changed += put_option(&tx, &mut counts, poll, *option, text, Some(index as i64), false)?;
                    }
                    if let Some(message) = line.filter(|message| !later.contains(&(poll, *message))) {
                        changed += put_line(&tx, poll, message, CARD_LINE)?;
                    }
                    continue;
                }
                PollChange::Option { option_id, text, sort_key } => {
                    changed += put_option(&tx, &mut counts, poll, *option_id, text, *sort_key, true)?;
                }
                PollChange::Vote { option_id, voter_id, removed } => {
                    changed += put_vote(&tx, &mut counts, poll, *option_id, voter_id, update.at_ms, *removed)?;
                }
                PollChange::Seen => {}
            }
            match (update.creation, line) {
                (Some(true), Some(message)) if known => changed += put_line(&tx, poll, message, CREATE_LINE)?,
                // A card was taken for the announcement, and its line turns out to be a later one.
                (Some(false), Some(message)) => {
                    changed += tx
                        .prepare_cached(
                            "UPDATE inbox_polls SET message_id='',anchor=?3 WHERE poll_id=?1 AND message_id=?2 AND anchor=?4",
                        )?
                        .execute(params![poll, message, NO_LINE, CARD_LINE])?;
                }
                _ => {}
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// The options and the account's votes of one poll of this chat.
    pub fn poll_selection(
        &self,
        account: &str,
        thread: &str,
        poll: i64,
    ) -> Result<Option<PollSelection>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        selection(&self.connection, account, thread, poll)
    }

    /// Every poll saved for this chat. Taken before a new one is asked for.
    pub fn poll_ids(&self, thread: &str) -> Result<HashSet<i64>, StorageError> {
        if !available(&self.connection)? {
            return Ok(HashSet::new());
        }
        Ok(self
            .connection
            .prepare_cached("SELECT poll_id FROM inbox_polls WHERE thread_id=?1")?
            .query_map([thread], |r| r.get(0))?
            .collect::<Result<HashSet<i64>, _>>()?)
    }

    /// Whether a poll of this chat that is not in `before`, announced as new, is the one asked
    /// for: its question matches, or, when no row carried a question, its options do.
    pub fn poll_created(
        &self,
        thread: &str,
        before: &HashSet<i64>,
        question: &str,
        options: &[String],
    ) -> Result<bool, StorageError> {
        if !available(&self.connection)? {
            return Ok(false);
        }
        let new = self
            .connection
            .prepare_cached("SELECT poll_id,question FROM inbox_polls WHERE thread_id=?1 AND anchor=?2")?
            .query_map(params![thread, CREATE_LINE], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        let mut wanted: Vec<&str> = options.iter().map(|o| o.trim()).collect();
        wanted.sort_unstable();
        for (poll, asked) in new.into_iter().filter(|(poll, _)| !before.contains(poll)) {
            if !asked.is_empty() {
                if asked.trim() == question.trim() {
                    return Ok(true);
                }
                continue;
            }
            let saved = self
                .connection
                .prepare_cached("SELECT text FROM inbox_poll_options WHERE poll_id=?1")?
                .query_map([poll], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut saved: Vec<&str> = saved.iter().map(|o| o.trim()).collect();
            saved.sort_unstable();
            if saved == wanted {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl InboxReader {
    /// [`InboxStore::poll_selection`] for a check made off the socket thread.
    pub fn poll_selection(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        poll: i64,
    ) -> Result<Option<PollSelection>, StorageError> {
        self.read_checked(path, account, |tx| selection(tx, account, thread, poll))
    }
}

fn selection(db: &Connection, account: &str, thread: &str, poll: i64) -> Result<Option<PollSelection>, StorageError> {
    if !available(db)? || stored_thread(db, poll)?.as_deref() != Some(thread) {
        return Ok(None);
    }
    let ids = |sql: &str, values: &[&dyn rusqlite::ToSql]| -> Result<Vec<i64>, StorageError> {
        Ok(db
            .prepare_cached(sql)?
            .query_map(values, |r| r.get(0))?
            .collect::<Result<Vec<_>, _>>()?)
    };
    Ok(Some(PollSelection {
        options: ids(
            "SELECT option_id FROM inbox_poll_options WHERE poll_id=?1 ORDER BY sort_key,option_id",
            &[&poll],
        )?,
        texts: db
            .prepare_cached("SELECT text FROM inbox_poll_options WHERE poll_id=?1 ORDER BY sort_key,option_id")?
            .query_map([poll], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?,
        mine: ids(
            "SELECT option_id FROM inbox_poll_votes WHERE poll_id=?1 AND voter_id=?2 AND present=1 ORDER BY option_id",
            &[&poll, &account],
        )?,
    }))
}

/// The polls shown on these event lines of one chat, by line ID: each on the newest line about it
/// that is still in the chat. One indexed lookup when the chat has none.
pub(super) fn for_lines(
    db: &Connection,
    account: &str,
    thread: &str,
    lines: &HashSet<&str>,
) -> Result<HashMap<String, Poll>, StorageError> {
    let mut found = HashMap::new();
    if lines.is_empty() || !available(db)? {
        return Ok(found);
    }
    let polls = db
        .prepare_cached(
            "SELECT p.poll_id,(SELECT e.message_id FROM inbox_events e WHERE e.thread_id=p.thread_id
                AND (e.message_id=p.message_id OR e.message_id IN (SELECT l.message_id FROM inbox_poll_lines l WHERE l.poll_id=p.poll_id))
                ORDER BY e.timestamp_ms DESC,e.message_id DESC LIMIT 1),p.question
             FROM inbox_polls p WHERE p.thread_id=?1",
        )?
        .query_map([thread], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?, r.get::<_, String>(2)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let mut names = HashMap::<String, String>::new();
    for (poll, line, question) in polls {
        let Some(line) = line else { continue };
        if !lines.contains(line.as_str()) || found.contains_key(&line) {
            continue;
        }
        let mut options = db
            .prepare_cached("SELECT option_id,text FROM inbox_poll_options WHERE poll_id=?1 ORDER BY sort_key,option_id")?
            .query_map([poll], |r| {
                Ok(PollChoice { id: r.get(0)?, text: r.get(1)?, votes: 0, mine: false, voters: Vec::new(), voter_ids: Vec::new() })
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if options.is_empty() {
            continue;
        }
        let mut votes = db.prepare_cached(
            "SELECT voter_id FROM inbox_poll_votes WHERE poll_id=?1 AND option_id=?2 AND present=1
             ORDER BY voter_id<>?3,at_ms,voter_id",
        )?;
        for option in &mut options {
            let mut rows = votes.query(params![poll, option.id, account])?;
            while let Some(row) = rows.next()? {
                let voter: String = row.get(0)?;
                option.votes += 1;
                option.mine |= voter == account;
                if option.voters.len() >= MAX_VOTER_NAMES {
                    continue;
                }
                option.voter_ids.push(voter.clone());
                let name = if voter == account {
                    "You".to_owned()
                } else {
                    match names.get(&voter) {
                        Some(name) => name.clone(),
                        None => {
                            let name = InboxStore::name_in_thread(db, thread, &voter)
                                .unwrap_or_default()
                                .unwrap_or_else(|| "Someone".to_owned());
                            names.insert(voter, name.clone());
                            name
                        }
                    }
                };
                option.voters.push(name);
            }
        }
        found.insert(line, Poll { id: poll, question, options });
    }
    Ok(found)
}
