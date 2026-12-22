//! An attachment and its caption can arrive in different sync pages.
//! Only a confirmed plain chat can acquire a plain download link. The URL,
//! filename and part identifiers never enter the SQLite message database.

use super::{
    InboxMessage, InboxStore, MAX_CHANGES, MessageKind, StorageError, error, read_progress,
    valid_id, validate_message,
};
use rusqlite::{OptionalExtension, TransactionBehavior, params};

pub struct PlainMedia<'a> {
    pub thread: &'a str,
    pub id: &'a str,
    /// Absent on an attachment-only page. It may only update an existing row.
    pub original: Option<&'a InboxMessage>,
    pub kind: MessageKind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum MediaOutcome {
    Inserted,
    Updated,
    Unchanged,
    /// Missing thread metadata or parent message.
    Pending,
    Refused,
}

impl InboxStore {
    /// Validate the owner, thread, immutable parent and withdrawal state in the
    /// same transaction that sets the display kind. A late part preserves edits,
    /// reactions, replies and the original rowid used by history pagination.
    pub fn apply_plain_media(
        &mut self,
        account: &str,
        items: &[PlainMedia<'_>],
    ) -> Result<Vec<MediaOutcome>, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if items.len() > MAX_CHANGES {
            return Err(error("input_invalid", "Too many attachment updates"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        super::withdrawals::check(&tx)?;
        let mut results = Vec::with_capacity(items.len());
        {
            let mut route = tx.prepare(
                "SELECT encrypted=0 AND kind IN (1,2)
                 AND NOT EXISTS(SELECT 1 FROM inbox_plain_withdrawals WHERE thread_id=?1 AND message_id=?2)
                 AND NOT EXISTS(SELECT 1 FROM inbox_plain_clears WHERE thread_id=?1 AND through_ms>=?3)
                 FROM inbox_threads WHERE thread_id=?1",
            )?;
            let mut parent = tx.prepare(
                "SELECT m.thread_id,m.sender_id,m.timestamp_ms,coalesce(s.unsent,0),coalesce(s.kind,0)
                 FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id WHERE m.id=?1",
            )?;
            let mut mark = tx.prepare(
                "INSERT INTO inbox_message_state(message_id,kind,unsent) VALUES(?1,?2,0)
                 ON CONFLICT(message_id) DO UPDATE SET kind=excluded.kind WHERE unsent=0",
            )?;
            for item in items {
                valid_id(item.thread)?;
                valid_id(item.id)?;
                if let Some(m) = item.original {
                    validate_message(m)?;
                    if m.thread_id != item.thread || m.id != item.id {
                        results.push(MediaOutcome::Refused);
                        continue;
                    }
                }
                if item.kind == MessageKind::Text {
                    return Err(error("input_invalid", "Missing attachment kind"));
                }
                match route
                    .query_row(
                        params![
                            item.thread,
                            item.id,
                            item.original.map(|m| m.timestamp_ms as i64)
                        ],
                        |r| r.get::<_, bool>(0),
                    )
                    .optional()?
                {
                    None => {
                        results.push(MediaOutcome::Pending);
                        continue;
                    }
                    Some(false) => {
                        results.push(MediaOutcome::Refused);
                        continue;
                    }
                    Some(true) => {}
                }
                let existing = parent
                    .query_row([item.id], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i64>(2)?,
                            r.get::<_, bool>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    })
                    .optional()?;
                let result = match existing {
                    Some((thread, sender, timestamp, unsent, kind)) => {
                        if unsent
                            || thread != item.thread
                            || item.original.is_some_and(|m| {
                                m.sender_id != sender || m.timestamp_ms as i64 != timestamp
                            })
                        {
                            MediaOutcome::Refused
                        } else if kind == 0
                            && item.original.is_none()
                            && item.kind == MessageKind::Other
                        {
                            MediaOutcome::Refused
                        } else if kind == item.kind.code()
                            || kind != 0 && item.kind == MessageKind::Other
                        {
                            MediaOutcome::Unchanged
                        } else {
                            mark.execute(params![item.id, item.kind.code()])?;
                            MediaOutcome::Updated
                        }
                    }
                    None => {
                        if let Some(m) = item.original {
                            // Not stored means this device removed it.
                            if super::insert_message(&tx, m)? {
                                mark.execute(params![item.id, item.kind.code()])?;
                                MediaOutcome::Inserted
                            } else {
                                MediaOutcome::Refused
                            }
                        } else {
                            MediaOutcome::Pending
                        }
                    }
                };
                results.push(result);
            }
        }
        tx.commit()?;
        Ok(results)
    }
}
