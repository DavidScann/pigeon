//! Link cards and shared posts shown with a stored message.
//!
//! One additive table, `inbox_cards`, sits beside `inbox_messages`: at most one card per
//! message. A card only decorates its message. It has no place of its own in any ordering, so
//! saving one never changes message order, unread state or paging. A message that is only a card
//! is stored as ordinary text with an empty body.
//!
//! Titles, addresses and picture addresses are personal data: nothing here logs or formats one.

use super::{
    InboxMessage, InboxReader, InboxStore, MAX_CHANGES, MediaOutcome, StorageError, error,
    insert_message, read_progress, state, threads_schema, valid_id, validate_message,
};
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use std::collections::{HashMap, HashSet};

pub(super) const DDL: &str = "CREATE TABLE inbox_cards(message_id TEXT NOT NULL UNIQUE,shared INTEGER NOT NULL CHECK(shared IN (0,1)),title TEXT NOT NULL,subtitle TEXT NOT NULL,url TEXT NOT NULL,host TEXT NOT NULL,picture TEXT NOT NULL,sealed INTEGER NOT NULL CHECK(sealed IN (0,1)),cards INTEGER NOT NULL CHECK(cards BETWEEN 1 AND 32)) STRICT";

/// Most cards of one message that are counted. The first is shown.
pub const MAX_CARDS_PER_MESSAGE: u32 = 32;
const MAX_TITLE_BYTES: usize = 1_024;
const MAX_SUBTITLE_BYTES: usize = 2_048;
const MAX_URL_BYTES: usize = 4_096;
const MAX_HOST_BYTES: usize = 256;
const MAX_PICTURE_BYTES: usize = 8_192;
/// Most rows kept. The oldest saved card makes room; its message keeps its text.
const MAX_ROWS: i64 = 20_000;

/// The card of one message. The text and the address were cleaned by the caller.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct MessageCard {
    /// A shared post, reel or story rather than a link.
    pub shared: bool,
    pub title: String,
    pub subtitle: String,
    /// The address to open, or empty.
    pub url: String,
    /// The host of `url`, or empty.
    pub host: String,
    /// A plain chat's preview picture address, or empty.
    pub picture: String,
    /// The preview picture is a saved encrypted-media descriptor.
    pub sealed: bool,
    /// How many cards the message carried.
    pub count: u32,
}

impl std::fmt::Debug for MessageCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessageCard").field("shared", &self.shared).field("count", &self.count).finish_non_exhaustive()
    }
}

impl MessageCard {
    /// What stands for the message where its text would be shown and it has none.
    pub fn label(&self) -> &str {
        label(&self.title, self.shared)
    }

    fn usable(&self) -> bool {
        let web = self.url.starts_with("https://") || self.url.starts_with("http://");
        (1..=MAX_CARDS_PER_MESSAGE).contains(&self.count)
            && self.title.len() <= MAX_TITLE_BYTES
            && self.subtitle.len() <= MAX_SUBTITLE_BYTES
            && self.url.len() <= MAX_URL_BYTES
            && self.host.len() <= MAX_HOST_BYTES
            && self.picture.len() <= MAX_PICTURE_BYTES
            && (self.url.is_empty() && self.host.is_empty() || web && !self.host.is_empty())
            && (self.picture.is_empty() || self.picture.starts_with("https://"))
            // A shared post may have nothing to show yet, and is still a message.
            && (self.shared || !(self.title.is_empty() && self.subtitle.is_empty() && self.url.is_empty()))
    }
}

fn label(title: &str, shared: bool) -> &str {
    match (title.is_empty(), shared) {
        (false, _) => title,
        (true, true) => "Shared post",
        (true, false) => "Link",
    }
}

/// One plain-chat message's card, as received.
pub struct PlainCard<'a> {
    pub thread: &'a str,
    pub id: &'a str,
    /// Absent on an attachment-only page. It may only update an existing row.
    pub original: Option<&'a InboxMessage>,
    pub card: &'a MessageCard,
    /// The message has no attachment besides its cards.
    pub card_only: bool,
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

pub(super) fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_cards", DDL)
}

/// Forget the card of a message that is going away.
pub(super) fn forget(tx: &Transaction<'_>, message_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.prepare_cached("DELETE FROM inbox_cards WHERE message_id=?1")?.execute([message_id])?;
    }
    Ok(())
}

/// Forget the cards of a whole chat. Runs before its messages are deleted.
pub(super) fn forget_thread(tx: &Transaction<'_>, thread_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.execute(
            "DELETE FROM inbox_cards WHERE message_id IN (SELECT id FROM inbox_messages WHERE thread_id=?1)",
            [thread_id],
        )?;
    }
    Ok(())
}

/// Whether `text` contains the address, however its scheme and last slash were typed.
pub(super) fn holds(text: &str, url: &str) -> bool {
    let bare = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    let bare = bare.trim_end_matches('/').to_lowercase();
    !bare.is_empty() && text.to_lowercase().contains(&bare)
}

/// Called before a message's text is replaced by an edit. A link preview goes with its link; a
/// shared post stays unless its address was part of the old text.
pub(super) fn edited(tx: &Transaction<'_>, message_id: &str, new_text: &str) -> Result<(), StorageError> {
    if !available(tx)? {
        return Ok(());
    }
    let card: Option<(bool, String, String)> = tx
        .prepare_cached(
            "SELECT c.shared,c.url,m.body FROM inbox_cards c JOIN inbox_messages m ON m.id=c.message_id
             WHERE c.message_id=?1",
        )?
        .query_row([message_id], |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?)))
        .optional()?;
    let Some((shared, url, old_text)) = card else { return Ok(()) };
    if !url.is_empty() && !holds(new_text, &url) && (!shared || holds(&old_text, &url)) {
        forget(tx, message_id)?;
    }
    Ok(())
}

fn stored(connection: &Connection, message_id: &str) -> Result<Option<MessageCard>, StorageError> {
    Ok(connection
        .prepare_cached(
            "SELECT shared,title,subtitle,url,host,picture,sealed,cards FROM inbox_cards WHERE message_id=?1",
        )?
        .query_row([message_id], |r| read(r, 0))
        .optional()?)
}

fn read(row: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<MessageCard> {
    Ok(MessageCard {
        shared: row.get::<_, i64>(at)? != 0,
        title: row.get(at + 1)?,
        subtitle: row.get(at + 2)?,
        url: row.get(at + 3)?,
        host: row.get(at + 4)?,
        picture: row.get(at + 5)?,
        sealed: row.get::<_, i64>(at + 6)? != 0,
        count: u32::try_from(row.get::<_, i64>(at + 7)?).unwrap_or(1),
    })
}

/// Save one card. A repeated record updates the saved one and keeps what it does not repeat.
/// Returns whether anything changed; `None` when the card may not be saved because the message
/// was edited since and no longer holds its link.
fn put(tx: &Transaction<'_>, message_id: &str, card: &MessageCard) -> Result<Option<bool>, StorageError> {
    let old = stored(tx, message_id)?;
    let mut new = card.clone();
    if let Some(old) = &old {
        if new.url.is_empty() {
            // Without an address the record cannot tell a link from a post.
            new.shared = old.shared;
            new.url.clone_from(&old.url);
            new.host.clone_from(&old.host);
        }
        for (field, saved) in [(&mut new.title, &old.title), (&mut new.subtitle, &old.subtitle), (&mut new.picture, &old.picture)] {
            if field.is_empty() {
                field.clone_from(saved);
            }
        }
        new.sealed |= old.sealed;
        new.count = new.count.max(old.count);
    } else if !new.shared && !new.url.is_empty() {
        let body: Option<String> = tx
            .prepare_cached(
                "SELECT m.body FROM inbox_messages m JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND s.edited_at_ms IS NOT NULL",
            )?
            .query_row([message_id], |r| r.get(0))
            .optional()?;
        if body.is_some_and(|body| !holds(&body, &new.url)) {
            return Ok(None);
        }
    }
    if old.as_ref() == Some(&new) {
        return Ok(Some(false));
    }
    if old.is_none() {
        let rows: i64 = tx.prepare_cached("SELECT count(*) FROM inbox_cards")?.query_row([], |r| r.get(0))?;
        if rows >= MAX_ROWS {
            tx.execute("DELETE FROM inbox_cards WHERE rowid=(SELECT min(rowid) FROM inbox_cards)", [])?;
        }
    }
    tx.prepare_cached(
        "INSERT INTO inbox_cards(message_id,shared,title,subtitle,url,host,picture,sealed,cards)
         VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)
         ON CONFLICT(message_id) DO UPDATE SET shared=excluded.shared,title=excluded.title,
         subtitle=excluded.subtitle,url=excluded.url,host=excluded.host,picture=excluded.picture,
         sealed=excluded.sealed,cards=excluded.cards",
    )?
    .execute(params![message_id, new.shared, new.title, new.subtitle, new.url, new.host, new.picture, new.sealed, new.count])?;
    Ok(Some(true))
}

/// Add each listed message's card to its details, in one lookup.
pub(super) fn fill(
    connection: &Connection,
    ids: &[String],
    found: &mut HashMap<String, super::MessageDetail>,
) -> Result<(), StorageError> {
    if ids.is_empty() || !available(connection)? {
        return Ok(());
    }
    let placeholders = std::iter::repeat_n("?", ids.len()).collect::<Vec<_>>().join(",");
    let mut query = connection.prepare(&format!(
        "SELECT c.message_id,c.shared,c.title,c.subtitle,c.url,c.host,c.picture,c.sealed,c.cards
         FROM inbox_cards c LEFT JOIN inbox_message_state s ON s.message_id=c.message_id
         WHERE c.message_id IN ({placeholders}) AND coalesce(s.unsent,0)=0"
    ))?;
    let mut rows = query.query(rusqlite::params_from_iter(ids))?;
    while let Some(row) = rows.next()? {
        found.entry(row.get(0)?).or_default().card = Some(read(row, 1)?);
    }
    Ok(())
}

/// The label of a message's card, for a preview of a message without text.
pub(super) fn label_of(connection: &Connection, message_id: &str) -> Result<Option<String>, StorageError> {
    if !available(connection)? {
        return Ok(None);
    }
    Ok(stored(connection, message_id)?.map(|card| card.label().to_owned()))
}

/// Messages whose card title matches `needle`.
pub(super) fn titled(connection: &Connection, needle: &super::matching::Needle) -> Result<HashSet<String>, StorageError> {
    let mut found = HashSet::new();
    if !available(connection)? {
        return Ok(found);
    }
    let mut query = connection.prepare("SELECT message_id,title FROM inbox_cards WHERE title<>''")?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        if needle.matches(&row.get::<_, String>(1)?) {
            found.insert(row.get(0)?);
        }
    }
    Ok(found)
}

impl InboxStore {
    /// The card of a stored message of this chat that has not been unsent.
    pub fn message_card(&self, account: &str, thread_id: &str, message_id: &str) -> Result<Option<MessageCard>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread_id)?;
        valid_id(message_id)?;
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        if !available(&tx)? || !live(&tx, thread_id, message_id)? {
            return Ok(None);
        }
        stored(&tx, message_id)
    }

    /// Save the card of a message already stored in its chat, as an encrypted chat does after
    /// saving the message. Returns whether the message now has a card.
    pub fn store_card(&mut self, account: &str, thread_id: &str, message_id: &str, card: &MessageCard) -> Result<bool, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        valid_id(thread_id)?;
        valid_id(message_id)?;
        if !card.usable() {
            return Ok(false);
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox card state unavailable"));
        }
        if !live(&tx, thread_id, message_id)? {
            return Ok(false);
        }
        let saved = put(&tx, message_id, card)?.is_some();
        tx.commit()?;
        Ok(saved)
    }

    /// Save plain-chat cards, with their message when this page carries it. The checks on the
    /// chat, the parent message and withdrawals are those of
    /// [`InboxStore::apply_plain_media`], in one transaction with the card.
    pub fn apply_plain_cards(&mut self, account: &str, items: &[PlainCard<'_>]) -> Result<Vec<MediaOutcome>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if items.len() > MAX_CHANGES {
            return Err(error("input_invalid", "Too many card updates"));
        }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        super::withdrawals::check(&tx)?;
        if !available(&tx)? {
            return Err(error("schema_unsupported", "Inbox card state unavailable"));
        }
        let mut results = Vec::with_capacity(items.len());
        for item in items {
            results.push(apply(&tx, item)?);
        }
        tx.commit()?;
        Ok(results)
    }
}

impl InboxReader {
    /// The card of a live message of this chat, and whether the chat is encrypted.
    pub fn message_card(&mut self, path: &std::path::Path, account: &str, thread_id: &str, message_id: &str)
        -> Result<Option<(MessageCard, bool)>, StorageError> {
        valid_id(thread_id)?;
        valid_id(message_id)?;
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            if !state::available(tx)? || !available(tx)? || threads_schema(tx)?.is_none() || !live(tx, thread_id, message_id)? {
                return Ok(None);
            }
            // A chat without a route is treated as encrypted: nothing is fetched by address.
            let encrypted: bool = tx
                .prepare_cached("SELECT coalesce((SELECT encrypted FROM inbox_threads WHERE thread_id=?1),1)")?
                .query_row([thread_id], |r| r.get(0))?;
            Ok(stored(tx, message_id)?.map(|card| (card, encrypted)))
        })
    }
}

/// Stored in this chat and not unsent.
fn live(connection: &Connection, thread_id: &str, message_id: &str) -> Result<bool, StorageError> {
    Ok(connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
             WHERE m.id=?1 AND m.thread_id=?2 AND coalesce(s.unsent,0)=0)",
        )?
        .query_row([message_id, thread_id], |r| r.get(0))?)
}

fn apply(tx: &Transaction<'_>, item: &PlainCard<'_>) -> Result<MediaOutcome, StorageError> {
    valid_id(item.thread)?;
    valid_id(item.id)?;
    if let Some(m) = item.original {
        validate_message(m)?;
        if m.thread_id != item.thread || m.id != item.id {
            return Ok(MediaOutcome::Refused);
        }
    }
    if !item.card.usable() || item.card.sealed {
        return Ok(MediaOutcome::Refused);
    }
    let route: Option<bool> = tx
        .prepare_cached(
            "SELECT encrypted=0 AND kind IN (1,2)
             AND NOT EXISTS(SELECT 1 FROM inbox_plain_withdrawals WHERE thread_id=?1 AND message_id=?2)
             AND NOT EXISTS(SELECT 1 FROM inbox_plain_clears WHERE thread_id=?1 AND through_ms>=?3)
             FROM inbox_threads WHERE thread_id=?1",
        )?
        .query_row(params![item.thread, item.id, item.original.map(|m| m.timestamp_ms as i64)], |r| r.get(0))
        .optional()?;
    match route {
        None => return Ok(MediaOutcome::Pending),
        Some(false) => return Ok(MediaOutcome::Refused),
        Some(true) => {}
    }
    let existing: Option<(String, String, i64, bool)> = tx
        .prepare_cached(
            "SELECT m.thread_id,m.sender_id,m.timestamp_ms,coalesce(s.unsent,0)
             FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id WHERE m.id=?1",
        )?
        .query_row([item.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .optional()?;
    let inserted = match existing {
        Some((thread, sender, timestamp, unsent)) => {
            if unsent
                || thread != item.thread
                || item.original.is_some_and(|m| m.sender_id != sender || m.timestamp_ms as i64 != timestamp)
            {
                return Ok(MediaOutcome::Refused);
            }
            false
        }
        None => {
            let Some(message) = item.original else { return Ok(MediaOutcome::Pending) };
            // Not stored means this device removed it.
            if !insert_message(tx, message)? {
                return Ok(MediaOutcome::Refused);
            }
            true
        }
    };
    let saved = put(tx, item.id, item.card)?;
    // A message kept as an unknown attachment before its card could be read is text with a card.
    let relabelled = item.card_only
        && saved.is_some()
        && tx
            .prepare_cached("UPDATE inbox_message_state SET kind=0 WHERE message_id=?1 AND kind=7 AND unsent=0")?
            .execute([item.id])?
            > 0;
    Ok(if inserted {
        MediaOutcome::Inserted
    } else if saved == Some(true) || relabelled {
        MediaOutcome::Updated
    } else {
        MediaOutcome::Unchanged
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_found_in_text_however_it_was_typed() {
        assert!(holds("see Example.org/a now", "https://example.org/a"));
        assert!(holds("http://example.org", "https://example.org/"));
        assert!(!holds("see example.org/b", "https://example.org/a"));
        assert!(!holds("anything", ""));
    }
}
