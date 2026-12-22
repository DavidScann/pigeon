//! Fetch people on demand so history pages only carry counts and the
//! viewer's own choice. No sender or name is written to diagnostics.
use super::{
    InboxReader, InboxStore, MAX_EMOJI_BYTES, StorageError, error, read_progress, state, valid_id,
};
use rusqlite::params;
use std::path::Path;

pub struct ReactionPerson {
    pub id: String,
    pub name: Option<String>,
    pub emoji: String,
}

pub const REACTION_PAGE: usize = 50;
/// Most different emoji counted for one message's filters.
pub const MAX_REACTION_FILTERS: usize = 64;

/// How many people reacted to one message, in all and with each emoji.
#[derive(Default)]
pub struct ReactionCounts {
    pub total: u32,
    /// Most chosen first, in the order of the summary under the message. At most
    /// [`MAX_REACTION_FILTERS`]; a rarer emoji counts only towards the total.
    pub emoji: Vec<(String, u32)>,
}

impl InboxReader {
    /// Counted by the database; no row is loaded to count it.
    pub fn reaction_counts(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        id: &str,
    ) -> Result<ReactionCounts, StorageError> {
        valid_id(thread)?;
        valid_id(id)?;
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            let mut counts = ReactionCounts::default();
            if !state::available(tx)? {
                return Ok(counts);
            }
            let mut query = tx.prepare(
                "SELECT r.emoji,count(*) AS n,min(r.timestamp_ms) AS first FROM inbox_reactions r
                 JOIN inbox_messages m ON m.id=r.message_id
                 LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2 AND coalesce(s.unsent,0)=0 AND r.emoji<>''
                 GROUP BY r.emoji ORDER BY n DESC,first ASC,r.emoji ASC",
            )?;
            let mut rows = query.query([id, thread])?;
            while let Some(row) = rows.next()? {
                let emoji: String = row.get(0)?;
                let count = u32::try_from(row.get::<_, i64>(1)?).unwrap_or(u32::MAX);
                counts.total = counts.total.saturating_add(count);
                if counts.emoji.len() < MAX_REACTION_FILTERS && usable(&emoji) {
                    counts.emoji.push((emoji, count));
                }
            }
            Ok(counts)
        })
    }

    /// Fetch one page plus a lookahead: the viewer first, on the first page only,
    /// then everyone else in sender-ID order. The stable keyset boundary works
    /// even if that person removes or replaces their reaction. `only` leaves the
    /// people who reacted with that emoji.
    pub fn reaction_people(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        id: &str,
        after: Option<&str>,
        only: Option<&str>,
    ) -> Result<Vec<ReactionPerson>, StorageError> {
        valid_id(thread)?;
        valid_id(id)?;
        if let Some(key) = after {
            valid_id(key)?;
        }
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            if !state::available(tx)? {
                return Ok(Vec::new());
            }
            let mut query = tx.prepare(
                "SELECT r.sender_id,r.emoji FROM inbox_reactions r
                 JOIN inbox_messages m ON m.id=r.message_id
                 LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2 AND coalesce(s.unsent,0)=0
                 AND r.emoji<>'' AND (?3='' AND r.sender_id=?6 OR r.sender_id>?3 AND r.sender_id<>?6)
                 AND (?5 IS NULL OR r.emoji=?5)
                 ORDER BY r.sender_id<>?6,r.sender_id LIMIT ?4",
            )?;
            let mut matched = query.query(params![
                id,
                thread,
                after.unwrap_or_default(),
                (REACTION_PAGE + 1) as i64,
                only,
                account
            ])?;
            let mut rows = Vec::new();
            while let Some(row) = matched.next()? {
                let actor: String = row.get(0)?;
                valid_id(&actor)?;
                let emoji: String = row.get(1)?;
                if !usable(&emoji) {
                    return Err(error("storage_corrupt", "Invalid stored reaction"));
                }
                rows.push(ReactionPerson {
                    id: actor,
                    name: None,
                    emoji,
                });
            }
            for row in &mut rows {
                row.name = InboxStore::name_in_thread(tx, thread, &row.id)?;
            }
            Ok(rows)
        })
    }
}

fn usable(emoji: &str) -> bool {
    emoji.len() <= MAX_EMOJI_BYTES && !emoji.chars().any(char::is_control)
}
