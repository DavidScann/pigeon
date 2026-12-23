//! Which reactions are news, for a notification about one.
//!
//! A sync, a reconnect and a second device all store the same reaction again, so a saved
//! reaction says nothing about whether it was told. Where a change is applied, a reaction that
//! alters what is stored (a new person, or another emoji from the same one) is told apart from
//! one read again: only that leaves a row here, numbered in the order it was saved. A reader
//! asks for the numbers above the last it saw. An old reaction that is stored for the first
//! time (a first sync) also gets a number, so the reader must bound them by their time too.
//! Emoji and names are personal data: nothing here logs them.

use super::{InboxReader, InboxStore, MessageKind, StorageError, error, folders, read_progress, read_thread, state, threads_schema};
use rusqlite::{Connection, Transaction, params};

pub(super) const DDL: &str = "CREATE TABLE inbox_reaction_news(seq INTEGER PRIMARY KEY AUTOINCREMENT,message_id TEXT NOT NULL,sender_id TEXT NOT NULL,UNIQUE(message_id,sender_id)) STRICT";

/// Most new reactions one look returns. When more arrived, the newest are kept.
pub const MAX_REACTION_NEWS: usize = 50;

/// A reaction of someone else to one of this account's messages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReactionNotice {
    pub seq: u64,
    pub message_id: String,
    pub thread_id: String,
    /// Who reacted.
    pub sender_id: String,
    pub emoji: String,
    pub timestamp_ms: u64,
    /// What the message reacted to is.
    pub kind: MessageKind,
    pub title: Option<String>,
    pub sender_name: Option<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ReactionSnapshot {
    /// The highest number saved, to ask from next time.
    pub head: u64,
    /// Saved after the number asked from, oldest first.
    pub fresh: Vec<ReactionNotice>,
    /// Which of the numbers already posted still stand.
    pub standing: Vec<u64>,
}

pub(super) fn migrate(tx: &Transaction<'_>) -> Result<(), StorageError> {
    if !available(tx)? {
        tx.execute_batch(DDL)?;
    }
    Ok(())
}

fn available(connection: &Connection) -> Result<bool, StorageError> {
    state::exact(connection, "inbox_reaction_news", DDL)
}

/// Record that this person's reaction to this message changed what is stored.
pub(super) fn note(tx: &Transaction<'_>, message_id: &str, sender_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.prepare_cached("INSERT OR REPLACE INTO inbox_reaction_news(message_id,sender_id) VALUES(?1,?2)")?
            .execute([message_id, sender_id])?;
    }
    Ok(())
}

pub(super) fn forget(tx: &Transaction<'_>, message_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.prepare_cached("DELETE FROM inbox_reaction_news WHERE message_id=?1")?.execute([message_id])?;
    }
    Ok(())
}

/// Runs before the chat's messages are deleted.
pub(super) fn forget_thread(tx: &Transaction<'_>, thread_id: &str) -> Result<(), StorageError> {
    if available(tx)? {
        tx.execute(
            "DELETE FROM inbox_reaction_news WHERE message_id IN (SELECT id FROM inbox_messages WHERE thread_id=?1)",
            [thread_id],
        )?;
    }
    Ok(())
}

impl InboxReader {
    /// The reactions to this account's messages saved after `after` (none when it is unknown)
    /// and stamped no earlier than `since_ms`, and which of the `posted` numbers still stand:
    /// not taken back, not changed, the message still here and its chat still one that notifies.
    pub fn reaction_snapshot(
        &mut self,
        path: &std::path::Path,
        account: &str,
        after: Option<u64>,
        since_ms: u64,
        posted: &[u64],
    ) -> Result<ReactionSnapshot, StorageError> {
        if posted.len() > super::MAX_POSTED {
            return Err(error("input_invalid", "Invalid notification count"));
        }
        let number = |value: u64| i64::try_from(value).map_err(|_| error("input_invalid", "Invalid reaction number"));
        let since = number(since_ms)?;
        let after = after.map(number).transpose()?;
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            if !available(tx)? || !state::available(tx)? {
                return Err(error("schema_unsupported", "Reaction notices are unavailable"));
            }
            let head: i64 = tx.query_row("SELECT coalesce(max(seq),0) FROM inbox_reaction_news", [], |r| r.get(0))?;
            let folder = if folders::available(tx)? {
                super::notify::outside_inbox()
            } else { String::new() };
            let restricted = super::notify::quiet_restricted(tx)?;
            let from = format!(
                "FROM inbox_reaction_news n JOIN inbox_messages m ON m.id=n.message_id
                 JOIN inbox_reactions r ON r.message_id=n.message_id AND r.sender_id=n.sender_id
                 LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.sender_id=?1 AND r.sender_id<>?1 AND r.emoji<>'' AND coalesce(s.unsent,0)=0 {folder} {restricted}");
            let mut fresh = Vec::new();
            if let Some(after) = after {
                let mut query = tx.prepare(&format!(
                    "SELECT n.seq,m.id,m.thread_id,r.sender_id,r.emoji,r.timestamp_ms,coalesce(s.kind,0) {from}
                     AND n.seq>?2 AND r.timestamp_ms>=?3 ORDER BY n.seq DESC LIMIT ?4"))?;
                let rows = query.query_map(params![account, after, since, MAX_REACTION_NEWS as i64], |r| {
                    Ok(ReactionNotice {
                        seq: u64::try_from(r.get::<_, i64>(0)?).unwrap_or(0),
                        message_id: r.get(1)?,
                        thread_id: r.get(2)?,
                        sender_id: r.get(3)?,
                        emoji: r.get(4)?,
                        timestamp_ms: u64::try_from(r.get::<_, i64>(5)?).unwrap_or(0),
                        kind: MessageKind::from_code(r.get(6)?).unwrap_or(MessageKind::Other),
                        title: None,
                        sender_name: None,
                    })
                })?;
                fresh = rows.collect::<Result<Vec<_>, _>>()?;
                fresh.reverse();
            }
            let mut standing = Vec::new();
            let mut still = tx.prepare(&format!("SELECT EXISTS(SELECT 1 {from} AND n.seq=?2)"))?;
            for seq in posted {
                if still.query_row(params![account, number(*seq)?], |r| r.get::<_, bool>(0))? {
                    standing.push(*seq);
                }
            }
            let has_threads = threads_schema(tx)?.is_some();
            for notice in &mut fresh {
                let meta = if has_threads { read_thread(tx, &notice.thread_id)? } else { None };
                let kind = meta.as_ref().map_or(0, |m| m.kind);
                notice.title = InboxStore::thread_title(tx, account, &notice.thread_id, kind, meta.and_then(|m| m.name))?;
                notice.sender_name = InboxStore::name_in_thread(tx, &notice.thread_id, &notice.sender_id)?;
            }
            Ok(ReactionSnapshot { head: u64::try_from(head).unwrap_or(0), fresh, standing })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::inbox::{InboxBatch, InboxChange, InboxMessage, PlainRemoval, ThreadFolder, ThreadMeta, ThreadReaction};

    fn store(name: &str) -> (std::path::PathBuf, InboxStore) {
        let dir = std::env::temp_dir().join(format!("messengpui-reaction-news-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "100").unwrap();
        let meta = |id: &str| ThreadMeta { thread_id: id.into(), name: Some(format!("chat {id}")), kind: 2, encrypted: false,
            last_activity_ms: 1, unread_count: Some(0), has_messages: false };
        store.upsert_threads("100", &[meta("t1"), meta("t2")]).unwrap();
        let message = |id: &str, thread: &str, sender: &str| InboxMessage { id: id.into(), thread_id: thread.into(),
            sender_id: sender.into(), body: "synthetic".into(), timestamp_ms: 10 };
        store.apply_batch(&InboxBatch { account: "100".into(), expected_checkpoint: None, next_checkpoint: "c1".into(),
            messages: vec![message("mine", "t1", "100"), message("theirs", "t1", "200"), message("other", "t2", "100")] }).unwrap();
        (path, store)
    }

    fn react(store: &mut InboxStore, message: &str, sender: &str, emoji: &str, at: u64) {
        store.apply_changes("100", &[InboxChange::Reaction { message_id: message.into(), sender_id: sender.into(),
            emoji: emoji.into(), timestamp_ms: at }]).unwrap();
    }

    fn look(path: &std::path::Path, after: Option<u64>, since: u64, posted: &[u64]) -> ReactionSnapshot {
        InboxReader::default().reaction_snapshot(path, "100", after, since, posted).unwrap()
    }

    fn told(snapshot: &ReactionSnapshot) -> Vec<(&str, &str, &str)> {
        snapshot.fresh.iter().map(|n| (n.message_id.as_str(), n.sender_id.as_str(), n.emoji.as_str())).collect()
    }

    #[test]
    fn only_a_reaction_that_changes_what_is_stored_is_news() {
        let (path, mut store) = store("news");
        react(&mut store, "mine", "200", "a", 1_000);
        let first = look(&path, None, 0, &[]);
        assert!(first.fresh.is_empty(), "nothing is told without a number to start from");
        let found = look(&path, Some(0), 0, &[]);
        assert_eq!(told(&found), [("mine", "200", "a")]);
        assert_eq!((found.head, found.fresh[0].seq), (first.head, first.head));
        assert_eq!(found.fresh[0].thread_id, "t1");
        assert_eq!(found.fresh[0].title.as_deref(), Some("chat t1"));
        // Read again, and read again under a newer stamp: the same reaction.
        react(&mut store, "mine", "200", "a", 1_000);
        react(&mut store, "mine", "200", "a", 2_000);
        react(&mut store, "mine", "200", "b", 1_500);
        assert_eq!(look(&path, Some(first.head), 0, &[]).head, first.head);
        // Another emoji is news, and the old number no longer stands.
        react(&mut store, "mine", "200", "b", 3_000);
        let changed = look(&path, Some(first.head), 0, &[first.head]);
        assert_eq!(told(&changed), [("mine", "200", "b")]);
        assert!(changed.standing.is_empty() && changed.head > first.head);
        assert_eq!(look(&path, None, 0, &[changed.head]).standing, [changed.head]);
        // Taken back, then given again.
        react(&mut store, "mine", "200", "", 4_000);
        let gone = look(&path, Some(changed.head), 0, &[changed.head]);
        assert!(gone.fresh.is_empty() && gone.standing.is_empty());
        react(&mut store, "mine", "200", "b", 5_000);
        assert_eq!(told(&look(&path, Some(changed.head), 0, &[])), [("mine", "200", "b")]);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn old_reactions_others_messages_and_chats_that_never_notify_are_left_out() {
        let (path, mut store) = store("left-out");
        react(&mut store, "theirs", "300", "a", 9_000);
        react(&mut store, "mine", "100", "a", 9_000);
        react(&mut store, "mine", "200", "a", 999);
        react(&mut store, "mine", "300", "a", 1_000);
        react(&mut store, "other", "200", "a", 9_000);
        let all = look(&path, Some(0), 1_000, &[]);
        assert_eq!(told(&all), [("mine", "300", "a"), ("other", "200", "a")]);
        let posted: Vec<_> = all.fresh.iter().map(|n| n.seq).collect();
        for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
            store.set_thread_folders("100", &[("t2".into(), folder)]).unwrap();
            let seen = look(&path, Some(0), 1_000, &posted);
            assert_eq!(told(&seen), [("mine", "300", "a")], "{folder:?}");
            assert_eq!(seen.standing, posted[..1], "{folder:?}");
        }
        store.set_thread_folders("100", &[("t2".into(), ThreadFolder::Archived)]).unwrap();
        assert_eq!(look(&path, Some(0), 1_000, &posted).standing, posted);
        store.apply_unsend("100", "other", "100").unwrap();
        assert_eq!(look(&path, Some(0), 1_000, &posted).standing, posted[..1]);
        // A server removal has no stamp of its own.
        store.apply_thread_reactions("100", &[ThreadReaction { thread_id: "t1".into(), message_id: "mine".into(),
            sender_id: "300".into(), emoji: String::new(), timestamp_ms: None }]).unwrap();
        assert!(look(&path, Some(0), 1_000, &posted).standing.is_empty());
        assert!(InboxReader::default().reaction_snapshot(&path, "101", None, 0, &[]).is_err());
        assert!(InboxReader::default().reaction_snapshot(&path, "100", None, 0, &vec![1; super::super::MAX_POSTED + 1]).is_err());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_removed_message_leaves_no_row_and_an_older_inbox_starts_with_no_news() {
        let (path, mut store) = store("removed");
        react(&mut store, "mine", "200", "a", 1_000);
        react(&mut store, "other", "200", "a", 1_000);
        let db = Connection::open(&path).unwrap();
        let rows = |db: &Connection| db.query_row("SELECT count(*) FROM inbox_reaction_news", [], |r| r.get::<_, i64>(0)).unwrap();
        store.remove_plain("100", &[PlainRemoval::Message { thread: "t1", id: "mine" }]).unwrap();
        assert_eq!(rows(&db), 1);
        store.remove_plain("100", &[PlainRemoval::Thread { thread: "t2" }]).unwrap();
        assert_eq!(rows(&db), 0);
        drop(store);
        db.execute_batch("DROP TABLE inbox_reaction_news").unwrap();
        assert!(InboxReader::default().reaction_snapshot(&path, "100", Some(0), 0, &[]).is_err());
        let _store = InboxStore::open(&path, "100").unwrap();
        assert_eq!(look(&path, Some(0), 0, &[]), ReactionSnapshot { head: 0, fresh: vec![], standing: vec![] });
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_flood_keeps_the_newest_in_order() {
        let (path, mut store) = store("flood");
        for sender in 0..MAX_REACTION_NEWS + 3 {
            react(&mut store, "mine", &(1_000 + sender).to_string(), "a", 1_000);
        }
        let found = look(&path, Some(0), 0, &[]);
        assert_eq!(found.fresh.len(), MAX_REACTION_NEWS);
        assert_eq!(found.fresh.last().unwrap().seq, found.head);
        assert!(found.fresh.windows(2).all(|pair| pair[0].seq < pair[1].seq));
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }
}
