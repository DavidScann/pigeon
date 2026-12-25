//! Plain unsends can precede the parent message by several pages. Keep the
//! exact pair even across a reconnect. No message content or media link is
//! needed to reject the delayed parent.

use super::{
    InboxMessage, InboxStore, MAX_CHANGES, StorageError, error, read_progress, state,
    threads_schema, valid_id,
};
use rusqlite::{Transaction, TransactionBehavior, params};

const DDL: &str = "CREATE TABLE inbox_plain_withdrawals(thread_id TEXT NOT NULL,message_id TEXT NOT NULL,PRIMARY KEY(thread_id,message_id)) STRICT, WITHOUT ROWID";

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !state::exact(tx, "inbox_plain_withdrawals", DDL)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

pub(super) fn available(connection: &rusqlite::Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_plain_withdrawals", DDL)
}

pub(super) fn check(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !state::exact(tx, "inbox_plain_withdrawals", DDL)?
        || !super::removals::clears(tx)?
        || threads_schema(tx)?.is_none()
        || !state::available(tx)?
    {
        return Err(error(
            "schema_unsupported",
            "Inbox withdrawal state unavailable",
        ));
    }
    Ok(())
}

impl InboxStore {
    /// Only apply a server withdrawal to its original plain conversation.
    /// On an unknown route keep a missing-parent marker, never alter history.
    pub fn withdraw_plain(
        &mut self,
        account: &str,
        keys: &[(String, String)],
    ) -> Result<usize, StorageError> {
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        if keys.len() > MAX_CHANGES {
            return Err(error("input_invalid", "Too many withdrawals"));
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        check(&tx)?;
        let mut changed = 0;
        {
            let mut missing = tx.prepare(
                "INSERT OR IGNORE INTO inbox_plain_withdrawals(thread_id,message_id)
                 SELECT ?1,?2 WHERE NOT EXISTS(SELECT 1 FROM inbox_messages WHERE id=?2)
                 AND NOT EXISTS(SELECT 1 FROM inbox_threads WHERE thread_id=?1 AND (encrypted=1 OR kind NOT IN (1,2)))")?;
            let mut mark = tx.prepare(
                "INSERT INTO inbox_message_state(message_id,kind,edited_at_ms,unsent)
                 SELECT m.id,0,NULL,1 FROM inbox_messages m JOIN inbox_threads t ON t.thread_id=m.thread_id
                 WHERE m.id=?2 AND m.thread_id=?1 AND t.encrypted=0 AND t.kind IN (1,2)
                 ON CONFLICT(message_id) DO UPDATE SET unsent=1 WHERE unsent=0")?;
            let mut clear =
                tx.prepare("UPDATE inbox_messages SET body='' WHERE thread_id=?1 AND id=?2")?;
            // An event line that is taken back just goes.
            let mut event = super::events::available(&tx)?
                .then(|| tx.prepare("DELETE FROM inbox_events WHERE thread_id=?1 AND message_id=?2"))
                .transpose()?;
            for (thread, id) in keys {
                valid_id(thread)?;
                valid_id(id)?;
                changed += super::polls::retire_message(&tx, thread, id)?;
                changed += super::pins::forget(&tx, thread, id)?;
                changed += super::extras::forget_target(&tx, id)?;
                if let Some(event) = &mut event {
                    changed += event.execute(params![thread, id])?;
                }
                if mark.execute(params![thread, id])? > 0 {
                    super::cards::forget(&tx, id)?;
                    super::hot_emoji::forget(&tx, id)?;
                    changed += clear.execute(params![thread, id])?;
                } else {
                    missing.execute(params![thread, id])?;
                }
            }
        }
        tx.commit()?;
        Ok(changed)
    }

    /// The live gateway loses its list of encrypted chats on reconnect. Apply
    /// durable cutovers and early withdrawals before writing the plain batch.
    pub fn filter_plain_messages(
        &self,
        account: &str,
        messages: &mut Vec<InboxMessage>,
    ) -> Result<(), StorageError> {
        if messages.is_empty() {
            return Ok(());
        }
        if account != self.account {
            return Err(error("owner_mismatch", "Inbox belongs to another account"));
        }
        let tx = self.connection.unchecked_transaction()?;
        read_progress(&tx, account)?;
        check(&tx)?;
        {
            let mut allowed=tx.prepare(
                "SELECT NOT EXISTS(SELECT 1 FROM inbox_threads WHERE thread_id=?1 AND encrypted=1)
                 AND NOT EXISTS(SELECT 1 FROM inbox_plain_withdrawals WHERE thread_id=?1 AND message_id=?2)
                 AND NOT EXISTS(SELECT 1 FROM inbox_message_state WHERE message_id=?2 AND unsent=1)
                 AND NOT EXISTS(SELECT 1 FROM inbox_plain_clears WHERE thread_id=?1 AND through_ms>=?3)")?;
            let mut keep = Vec::with_capacity(messages.len());
            for message in messages.iter() {
                keep.push(allowed.query_row(
                    params![message.thread_id, message.id, message.timestamp_ms as i64],
                    |r| r.get::<_, bool>(0),
                )?);
            }
            let mut iter = keep.into_iter();
            messages.retain(|_| iter.next().unwrap());
        }
        tx.commit()?;
        Ok(())
    }
}
