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

impl InboxReader {
    /// Fetch one page plus a lookahead in sender-ID order. The stable keyset
    /// boundary works even if that person removes or replaces their reaction.
    pub fn reaction_people(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        id: &str,
        after: Option<&str>,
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
                 AND r.emoji<>'' AND r.sender_id>?3 ORDER BY r.sender_id LIMIT ?4",
            )?;
            let mut matched = query.query(params![
                id,
                thread,
                after.unwrap_or_default(),
                (REACTION_PAGE + 1) as i64
            ])?;
            let mut rows = Vec::new();
            let mut senders = Vec::new();
            while let Some(row) = matched.next()? {
                let actor: String = row.get(0)?;
                valid_id(&actor)?;
                let emoji: String = row.get(1)?;
                if emoji.len() > MAX_EMOJI_BYTES || emoji.chars().any(char::is_control) {
                    return Err(error("storage_corrupt", "Invalid stored reaction"));
                }
                senders.push(actor.clone());
                rows.push(ReactionPerson {
                    id: actor,
                    name: None,
                    emoji,
                });
            }
            let mut names = InboxStore::contact_names_in_transaction(tx, account, &senders)?;
            for row in &mut rows {
                row.name = names.remove(&row.id);
            }
            Ok(rows)
        })
    }
}
