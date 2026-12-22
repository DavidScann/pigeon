//! Recent stickers are a projection of saved history, independent of which
//! rows happened to scroll into view. No payload, address or text is read.
use super::{
    InboxReader, InboxStore, StorageError, error, read_progress, state, threads_schema, valid_id,
};
use rusqlite::{OptionalExtension, TransactionBehavior, params};
use std::path::Path;

const MAX_PINNED: usize = 24;
const CANDIDATES: i64 = 96;

pub struct StickerRef {
    pub thread: String,
    pub id: String,
    pub time: u64,
    pub encrypted: bool,
}

impl InboxStore {
    /// A sparse index over the live sticker rows only. An older inbox or a
    /// failed optional index build can still serve the same query.
    pub fn prepare_stickers(&mut self, account: &str) -> Result<(), StorageError> {
        if self.account != account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if !state::available(&tx)? {
            return Err(error("schema_unsupported", "Missing message state"));
        }
        tx.execute_batch("CREATE INDEX IF NOT EXISTS inbox_live_stickers ON inbox_message_state(message_id) WHERE kind=6 AND unsent=0")?;
        tx.commit()?;
        Ok(())
    }
}

impl InboxReader {
    /// Check older favorites by exact pair in the same snapshot. Recent
    /// candidates include both directions. Catalog-only callers exclude
    /// encrypted rows before limiting, then check eligibility in the session.
    pub fn sticker_refs(
        &mut self,
        path: &Path,
        account: &str,
        catalog_only: bool,
        favorites: &[(String, String)],
    ) -> Result<Vec<StickerRef>, StorageError> {
        if favorites.len() > MAX_PINNED {
            return Err(error("input_invalid", "Too many sticker favorites"));
        }
        for (thread, id) in favorites {
            valid_id(thread)?;
            valid_id(id)?;
        }
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            if !state::available(tx)? || threads_schema(tx)?.is_none() {
                return Ok(Vec::new());
            }
            // Start with the partial sticker index, even when the global
            // notification time index would make the ORDER BY attractive.
            let sql = "SELECT m.thread_id,m.id,m.timestamp_ms,t.encrypted
                FROM inbox_message_state s CROSS JOIN inbox_messages m ON m.id=s.message_id
                JOIN inbox_threads t ON t.thread_id=m.thread_id
                WHERE s.kind=6 AND s.unsent=0
                AND ((t.encrypted=0 AND t.kind IN (1,2)) OR (?1=0 AND t.encrypted=1))";
            let read = |r: &rusqlite::Row<'_>| -> rusqlite::Result<StickerRef> {
                Ok(StickerRef {
                    thread: r.get(0)?,
                    id: r.get(1)?,
                    time: r.get::<_, i64>(2)?.max(0) as u64,
                    encrypted: r.get(3)?,
                })
            };
            let mut entries = Vec::new();
            if !favorites.is_empty() {
                let mut lookup =
                    tx.prepare(&format!("{sql} AND s.message_id=?2 AND m.thread_id=?3"))?;
                for (thread, id) in favorites {
                    if let Some(item) = lookup
                        .query_row(params![catalog_only, id, thread], read)
                        .optional()?
                    {
                        entries.push(item);
                    }
                }
            }
            let mut recent = tx.prepare(&format!(
                "{sql} ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT ?2"
            ))?;
            for item in recent.query_map(params![catalog_only, CANDIDATES], read)? {
                let item = item?;
                valid_id(&item.thread)?;
                valid_id(&item.id)?;
                if !favorites
                    .iter()
                    .any(|(thread, id)| *thread == item.thread && *id == item.id)
                {
                    entries.push(item);
                }
            }
            Ok(entries)
        })
    }
}
