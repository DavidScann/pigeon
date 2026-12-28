//! Incoming messages after a cursor, for message notifications.
//!
//! One read-only query answers "what arrived from someone else since this
//! `(timestamp_ms, id)` position": the newest few rows, returned oldest first,
//! each with its conversation title and sender name resolved the way the inbox
//! reader resolves them. Message text and names are personal data: nothing here
//! logs or formats them outside the returned values.

use super::{
    InboxReader, InboxStore, MessageKind, StorageError, ThreadFolder, error, folders, read_progress,
    read_thread, threads_schema, valid_id,
};
use rusqlite::{OptionalExtension, Transaction, params};

/// Most new messages in a single poll.
pub const MAX_INCOMING: usize = 50;

/// A stored message from another person, with the names a notification shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncomingNotice {
    pub id: String,
    pub thread_id: String,
    pub sender_id: String,
    pub body: String,
    pub timestamp_ms: u64,
    /// When the sender's timer removes it, if it has one that is running.
    pub expires_ms: Option<u64>,
    /// The thread's saved name, else the names of its other participants (up to
    /// three), else None. A caller falls back to the sender or a generic title.
    pub title: Option<String>,
    /// The sender's known contact name.
    pub sender_name: Option<String>,
    pub encrypted: bool,
    pub kind: MessageKind,
    /// A group message that mentions this account or answers one of its messages.
    pub for_viewer: bool,
}

/// A position in message order: the timestamp, then the opaque ID.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AfterMessage<'a> {
    pub timestamp_ms: u64,
    pub id: &'a str,
}

/// What was looked at so far, in the order messages were saved and not by their times: one that comes late
/// is still new. An old message is saved late too, when a chat's past is read, so its time has a bound.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AfterRow {
    pub row: u64,
    pub since_ms: u64,
}

fn notice_row(r: &rusqlite::Row<'_>, content: Content) -> Result<IncomingNotice, rusqlite::Error> {
    // Bound the Rust copies before collecting the full recheck. SQLite
    // substr(text) stops at NUL, so truncate the validated UTF-8 in Rust.
    let body = match content {
        Content::Full => r.get(3)?,
        Content::Preview => {
            let body = r.get_ref(3)?.as_str().map_err(|e| {
                rusqlite::Error::FromSqlConversionFailure(
                    3,
                    rusqlite::types::Type::Text,
                    Box::new(e),
                )
            })?;
            match body.char_indices().nth(400) {
                Some((end, _)) => format!("{}…", &body[..end]),
                None => body.to_owned(),
            }
        }
        Content::Hidden => String::new(),
    };
    Ok(IncomingNotice {
        id: r.get(0)?,
        thread_id: r.get(1)?,
        sender_id: r.get(2)?,
        body,
        timestamp_ms: u64::try_from(r.get::<_, i64>(4)?).unwrap_or(0),
        expires_ms: r.get::<_, Option<i64>>(6)?.and_then(|at| u64::try_from(at).ok()),
        title: None,
        sender_name: None,
        encrypted: false,
        kind: MessageKind::from_code(r.get(5)?).unwrap_or(MessageKind::Other),
        for_viewer: false,
    })
}

/// The clause that leaves out chats which never notify, for a query naming its message `m`.
pub(super) fn outside_inbox() -> String {
    format!("AND NOT EXISTS(SELECT 1 FROM inbox_folders f WHERE f.thread_id=m.thread_id AND f.folder<>{})",
        ThreadFolder::Archived.code().unwrap_or_default())
}

/// The clause that leaves out restricted people's one-to-one chats, for a query naming its
/// message `m`. Empty for a store from before restrictions.
pub(super) fn quiet_restricted(tx: &Transaction<'_>) -> Result<String, StorageError> {
    Ok(if super::restrictions::available(tx)? {
        format!("AND NOT {}", super::restrictions::shown("m.thread_id"))
    } else {
        String::new()
    })
}

/// Whether a group message is meant for this account in particular: it mentions this account or
/// answers one of its messages. Read from what the message carried, never from its text. A reply
/// to a message that is not saved here is not known to be to this account.
fn mark_for_viewer(tx: &Transaction<'_>, account: &str, rows: &mut [IncomingNotice]) -> Result<(), StorageError> {
    if rows.is_empty() || threads_schema(tx)?.is_none() {
        return Ok(());
    }
    let mentions = super::mentions::available(tx)?;
    let states = super::state::available(tx)?;
    let replies = states && super::state::exact(tx, "inbox_replies", super::state::REPLIES_TABLE)?;
    let mut groups = std::collections::HashMap::<String, bool>::new();
    for row in rows {
        let group = match groups.get(&row.thread_id) {
            Some(group) => *group,
            None => {
                let group = read_thread(tx, &row.thread_id)?.is_some_and(|m| matches!(m.kind, 2 | 16));
                groups.insert(row.thread_id.clone(), group);
                group
            }
        };
        if !group {
            continue;
        }
        // An edit leaves the old spans pointing into new text.
        if mentions {
            let edited = if states {
                "AND NOT EXISTS(SELECT 1 FROM inbox_message_state s WHERE s.message_id=?1
                 AND (s.edited_at_ms IS NOT NULL OR s.unsent=1))"
            } else { "" };
            row.for_viewer = tx.prepare_cached(&format!(
                "SELECT EXISTS(SELECT 1 FROM inbox_mentions WHERE message_id=?1 AND target=?2 {edited})"))?
                .query_row([row.id.as_str(), account], |r| r.get(0))?;
        }
        if replies && !row.for_viewer {
            row.for_viewer = tx.prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM inbox_replies p JOIN inbox_messages q ON q.id=p.target_id
                 WHERE p.message_id=?1 AND q.thread_id=?2 AND q.sender_id=?3)")?
                .query_row([row.id.as_str(), row.thread_id.as_str(), account], |r| r.get(0))?;
        }
    }
    Ok(())
}

/// Both new arrivals and rechecks of existing notifications apply the same
/// visibility rules. An older store may predate message state or read marks.
fn notice_query(tx: &Transaction<'_>, predicate: &str, content: Content) -> Result<String, StorageError> {
    let (kind, state, visible) = if super::state::available(tx)? {
        ("coalesce(s.kind,0)", "LEFT JOIN inbox_message_state s ON s.message_id=m.id", "AND coalesce(s.unsent,0)=0")
    } else { ("0", "", "") };
    let unread = if super::receipts::available(tx)? {
        "AND NOT EXISTS(SELECT 1 FROM inbox_read_state r
                         WHERE r.thread_id=m.thread_id AND r.local_ms>0 AND r.local_ms>=m.timestamp_ms)"
    } else { "" };
    // Requests, spam and hidden chats never notify. Archived ones still do.
    let folder = if folders::available(tx)? { outside_inbox() } else { String::new() };
    let restricted = quiet_restricted(tx)?;
    let (body,kind) = if matches!(content,Content::Hidden) {("NULL","0")} else {("m.body",kind)};
    let expires = if super::expiry::available(tx)? {
        "(SELECT e.deadline_ms FROM inbox_expiry e WHERE e.message_id=m.id AND e.deadline_ms>=0)"
    } else { "NULL" };
    Ok(format!("SELECT m.id,m.thread_id,m.sender_id,{body},m.timestamp_ms,{kind},{expires},m.rowid
                FROM inbox_messages m {state} WHERE {predicate} {visible} {unread} {folder} {restricted}"))
}

/// Six lines in each of at most 44 posted conversations. The query for
/// newly arrived messages retains its own, smaller limit.
pub const MAX_POSTED: usize = 44 * 6;

pub struct NoticeSnapshot {
    pub active: Vec<IncomingNotice>,
    /// The first of the new arrivals, in the order they were saved.
    pub incoming: Vec<IncomingNotice>,
    /// Where to go on from. More may be waiting when `incoming` is as long as the limit.
    pub head: u64,
}

#[derive(Clone, Copy)]
enum Content {
    Full,
    Preview,
    Hidden,
}

impl InboxReader {
    /// Check the messages already posted and the new arrivals together. A
    /// failed read leaves both the visible lines and the cursor untouched.
    pub fn notice_snapshot(
        &mut self,
        path: &std::path::Path,
        account: &str,
        active: &[String],
        after: AfterRow,
        limit: usize,
        previews: bool,
    ) -> Result<NoticeSnapshot, StorageError> {
        if active.len() > MAX_POSTED || !(1..=MAX_INCOMING).contains(&limit) {
            return Err(error("input_invalid", "Invalid notification count"));
        }
        for id in active {
            valid_id(id)?;
        }
        let number = |value: u64| i64::try_from(value).map_err(|_| error("input_invalid", "Invalid notification cursor"));
        let (row, since) = (number(after.row)?, number(after.since_ms)?);
        let content = if previews {
            Content::Preview
        } else {
            Content::Hidden
        };
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            let mut rows = active_rows(tx, account, active, content)?;
            let split = rows.len();
            let (found, head) = arrivals(tx, row, since, account, limit, content)?;
            rows.extend(found);
            mark_for_viewer(tx, account, &mut rows)?;
            if previews {
                rows = InboxStore::name_notices(tx, account, rows)?;
            }
            let incoming = rows.split_off(split);
            Ok(NoticeSnapshot {
                active: rows,
                incoming,
                head: u64::try_from(head).unwrap_or(0),
            })
        })
    }
}

fn active_rows(
    tx: &Transaction<'_>,
    account: &str,
    ids: &[String],
    content: Content,
) -> Result<Vec<IncomingNotice>, StorageError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = notice_query(tx, "m.id=?1 AND m.sender_id<>?2", content)?;
    let mut query = tx.prepare(&sql)?;
    let mut rows = Vec::with_capacity(ids.len());
    for id in ids {
        if let Some(item) = query
            .query_row([id, account], |row| notice_row(row, content))
            .optional()?
        {
            rows.push(item);
        }
    }
    Ok(rows)
}

/// Messages of others saved after `row` and stamped from `since`, and the row to go on from.
fn arrivals(tx: &Transaction<'_>, row: i64, since: i64, exclude: &str, limit: usize, content: Content)
    -> Result<(Vec<IncomingNotice>, i64), StorageError> {
    let sql = notice_query(tx, "m.rowid>?1 AND +m.timestamp_ms>=?2 AND m.sender_id<>?3", content)?;
    let mut statement = tx.prepare(&format!("{sql} ORDER BY m.rowid LIMIT ?4"))?;
    let found = statement.query_map(params![row, since, exclude, limit as i64], |r| {
        Ok((notice_row(r, content)?, r.get::<_, i64>(7)?))
    })?;
    let (rows, numbers): (Vec<_>, Vec<_>) = found.collect::<Result<Vec<_>, _>>()?.into_iter().unzip();
    let head = match numbers.last() {
        Some(last) if numbers.len() == limit => *last,
        // The newest rows may have been removed; their numbers are not used again.
        _ => super::removals::last_row(tx)?.max(super::removals::floor(tx)?),
    };
    Ok((rows, head))
}

fn new_rows(
    tx: &Transaction<'_>,
    timestamp: i64,
    after: &str,
    exclude: &str,
    limit: usize,
    content: Content,
) -> Result<Vec<IncomingNotice>, StorageError> {
    let sql = notice_query(
        tx,
        "(m.timestamp_ms,m.id)>(?1,?2) AND m.sender_id<>?3",
        content,
    )?;
    let mut statement = tx.prepare(&format!(
        "{sql} ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT ?4"
    ))?;
    let found = statement.query_map(params![timestamp, after, exclude, limit as i64], |r| {
        notice_row(r, content)
    })?;
    let mut rows = found.collect::<Result<Vec<_>, _>>()?;
    rows.reverse();
    Ok(rows)
}

impl InboxReader {
    /// Re-read only the exact IDs Android still displays. Missing, withdrawn,
    /// read and outgoing messages are omitted. A failure is distinct from an
    /// empty result so callers never discard alerts on a transient read error.
    pub fn active_incoming(&mut self, path: &std::path::Path, account: &str, ids: &[String])
        -> Result<Vec<IncomingNotice>, StorageError> {
        if ids.is_empty() || ids.len() > MAX_INCOMING {
            return Err(error("input_invalid", "Invalid incoming recheck count"));
        }
        for id in ids { valid_id(id)?; }
        self.read_checked(path, account, |tx| {
            read_progress(tx, account)?;
            let mut rows = active_rows(tx,account,ids,Content::Full)?;
            mark_for_viewer(tx, account, &mut rows)?;
            InboxStore::name_notices(tx, account, rows)
        })
    }

    /// Messages strictly after `after` whose sender is not `exclude_sender`,
    /// at most `limit` of them (1..=[`MAX_INCOMING`]). When more match, the
    /// newest `limit` are kept. The result is oldest first, so the last row is
    /// the next cursor.
    pub fn incoming_after(
        &mut self,
        path: &std::path::Path,
        account: &str,
        after: AfterMessage<'_>,
        exclude_sender: &str,
        limit: usize,
    ) -> Result<Vec<IncomingNotice>, StorageError> {
        valid_id(exclude_sender)?;
        if !after.id.is_empty() { valid_id(after.id)?; }
        self.read_checked(path, account, |tx| {
            InboxStore::incoming_in_transaction(tx, account, after, exclude_sender, limit)
        })
    }
}

impl InboxStore {
    /// Only a signed-in sync owner needs a global notification scan. Keep the
    /// offline companion free of its storage and write costs. Older readers
    /// and read-only opens continue to work with or without this index.
    pub fn prepare_notifications(&mut self, account: &str) -> Result<(), StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        tx.execute_batch("CREATE INDEX IF NOT EXISTS inbox_notice_order ON inbox_messages(timestamp_ms,id)")?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn incoming_in_transaction(
        tx: &Transaction<'_>,
        account: &str,
        after: AfterMessage<'_>,
        exclude_sender: &str,
        limit: usize,
    ) -> Result<Vec<IncomingNotice>, StorageError> {
        if !(1..=MAX_INCOMING).contains(&limit) { return Err(error("input_invalid", "Invalid incoming message limit")); }
        let timestamp = i64::try_from(after.timestamp_ms).map_err(|_| error("input_invalid", "Invalid incoming message cursor"))?;
        read_progress(tx, account)?;
        let mut rows = new_rows(tx,timestamp,after.id,exclude_sender,limit,Content::Full)?;
        mark_for_viewer(tx, account, &mut rows)?;
        Self::name_notices(tx, account, rows)
    }

    fn name_notices(tx: &Transaction<'_>, account: &str, mut rows: Vec<IncomingNotice>)
        -> Result<Vec<IncomingNotice>, StorageError> {
        if rows.is_empty() { return Ok(rows); }
        let has_threads = threads_schema(tx)?.is_some();
        // A nickname belongs to one chat, so a name is resolved per chat and sender.
        let mut names = std::collections::HashMap::<(String, String), Option<String>>::new();
        // Titles are resolved once per thread; a stored name is never rewritten.
        let mut titles = std::collections::HashMap::<String, (Option<String>,bool)>::new();
        for row in &mut rows {
            let value = match titles.get(&row.thread_id) {
                Some(value) => value,
                None => {
                    let thread = row.thread_id.clone();
                    let meta = if has_threads { read_thread(tx, &thread)? } else { None };
                    let waiting = super::directory::waiting(tx, account, &thread)?.is_some();
                    let encrypted = waiting || meta.as_ref().is_some_and(|m| m.encrypted);
                    let kind = if waiting { 15 } else { meta.as_ref().map_or(0, |m| m.kind) };
                    let title = Self::thread_title(tx, account, &thread, kind, meta.and_then(|m| m.name))?;
                    titles.entry(thread).or_insert((title, encrypted))
                }
            };
            row.title = value.0.clone();
            row.encrypted = value.1;
            if row.body.is_empty() {
                if row.kind == MessageKind::Text {
                    row.body = super::cards::label_of(tx, &row.id)?.unwrap_or_default();
                } else if let Some(line) = super::readable::line(tx, &row.id, row.kind)?.or_else(|| row.kind.unshown_line()) {
                    row.body = line.to_owned();
                }
            }
            let shown = super::mentions::present(tx, account, &row.thread_id, &row.id, &row.body)
                .unwrap_or_default();
            if let Some(shown) = shown {
                if let Some(body) = shown.body {
                    row.body = body;
                }
                if shown.names_viewer && !row.body.is_empty() {
                    row.body = format!("Mentioned you: {}", row.body);
                }
            }
            row.sender_name = match names.entry((row.thread_id.clone(), row.sender_id.clone())) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.get().clone(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(Self::name_in_thread(tx, &row.thread_id, &row.sender_id)?).clone()
                }
            };
        }
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sqlite::inbox::{
        ContactName, InboxBatch, InboxMessage, InboxStore, ParticipantChange, ThreadMeta,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn inbox() -> (std::path::PathBuf, InboxStore) {
        let dir = std::env::temp_dir().join(format!(
            "messenger-inbox-notify-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let store = InboxStore::open(&path, "100").unwrap();
        (path, store)
    }

    fn message(id: &str, thread: &str, sender: &str, body: &str, at: u64) -> InboxMessage {
        InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: sender.into(), body: body.into(), timestamp_ms: at }
    }

    fn save(store: &mut InboxStore, messages: Vec<InboxMessage>) {
        let expected = store.checkpoint().unwrap();
        let next = format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed));
        store.apply_batch(&InboxBatch { account: "100".into(), expected_checkpoint: expected, next_checkpoint: next, messages }).unwrap();
    }

    fn after(timestamp_ms: u64, id: &str) -> AfterMessage<'_> { AfterMessage { timestamp_ms, id } }

    fn ids(rows: &[IncomingNotice]) -> Vec<&str> { rows.iter().map(|r| r.id.as_str()).collect() }

    #[test]
    fn cursor_is_exclusive_and_orders_by_timestamp_then_id() {
        let (path, mut store) = inbox();
        save(&mut store, vec![
            message("b", "t1", "200", "two", 20), message("a", "t1", "200", "two-first", 20),
            message("c", "t1", "200", "three", 30), message("z", "t1", "200", "one", 10),
        ]);
        let mut reader = InboxReader::default();
        let all = reader.incoming_after(&path, "100", after(0, ""), "100", 10).unwrap();
        assert_eq!(ids(&all), ["z", "a", "b", "c"]);
        // A tie on the timestamp is broken by ID, so the same row is never returned twice.
        let rest = reader.incoming_after(&path, "100", after(20, "a"), "100", 10).unwrap();
        assert_eq!(ids(&rest), ["b", "c"]);
        let none = reader.incoming_after(&path, "100", after(30, "c"), "100", 10).unwrap();
        assert!(none.is_empty());
        // An empty ID starts at a timestamp, so rows stamped exactly then are included.
        let at = reader.incoming_after(&path, "100", after(20, ""), "100", 10).unwrap();
        assert_eq!(ids(&at), ["a", "b", "c"]);
    }

    #[test]
    fn notification_index_preserves_order_and_excludes_withdrawn_messages_before_the_limit() {
        let (path, mut store) = inbox();
        save(&mut store, vec![message("a","t","200","kept",10),message("c","t","200","removed",30)]);
        store.insert_attachment("100", &message("b","t","200","",20), MessageKind::Voice).unwrap();
        store.apply_unsend("100","c","200").unwrap();
        let mut reader = InboxReader::default();
        let before = reader.incoming_after(&path,"100",after(0,""),"100",2).unwrap();
        assert_eq!(ids(&before),["a","b"]);
        assert_eq!(before[1].kind,MessageKind::Voice);
        assert!(store.prepare_notifications("999").is_err());
        let indexes = || rusqlite::Connection::open(&path).unwrap().query_row(
            "SELECT count(*) FROM sqlite_schema WHERE name='inbox_notice_order'",[],|r| r.get::<_,i64>(0)).unwrap();
        assert_eq!(indexes(),0);
        store.prepare_notifications("100").unwrap();
        store.prepare_notifications("100").unwrap();
        assert_eq!(indexes(),1);
        assert_eq!(reader.incoming_after(&path,"100",after(0,""),"100",2).unwrap(),before);
        assert!(reader.incoming_after(&path,"100",after(20,"b"),"100",2).unwrap().is_empty());
    }

    #[test]
    fn refresh_only_visible_incoming_ids_and_exclude_reads_before_limiting() {
        let (path, mut store) = inbox();
        let meta = |thread: &str| ThreadMeta { thread_id:thread.into(), name:Some(thread.into()), encrypted:false,
            kind:1, last_activity_ms:1, unread_count:Some(0), has_messages:false };
        store.upsert_threads("100", &[meta("one"),meta("two")]).unwrap();
        save(&mut store,vec![message("a","one","200","a",1),message("b","two","300","before",2),
            message("c","one","200","c",3),message("d","two","100","mine",4),message("e","one","200","e",5)]);
        let selected = ["a","b","c","d","e","missing"].map(String::from);
        let mut reader = InboxReader::default();
        assert_eq!(ids(&reader.active_incoming(&path,"100",&selected).unwrap()),["a","b","c","e"]);
        store.apply_edit("100","b","300","after",9).unwrap();
        store.apply_unsend("100","e","200").unwrap();
        assert!(store.sync_read("100","one",3).unwrap(), "new watermark even with an empty unread badge");
        assert!(!store.sync_read("100","one",3).unwrap());
        let updated = reader.active_incoming(&path,"100",&selected).unwrap();
        assert_eq!(ids(&updated),["b"]);
        assert_eq!(updated[0].body,"after");
        assert_eq!(updated[0].title.as_deref(),Some("two"));
        assert_eq!(updated, reader.incoming_after(&path,"100",after(0,""),"100",1).unwrap());
        assert!(reader.active_incoming(&path,"101",&selected).is_err());
        assert!(reader.active_incoming(&path,"100",&[]).is_err());
        assert!(reader.active_incoming(&path,"100",&["bad\nid".into()]).is_err());
        assert!(reader.active_incoming(&path,"100",&vec!["a".into(); MAX_INCOMING+1]).is_err());
        save(&mut store,vec![message("new","one","200","new",6)]);
        assert_eq!(ids(&reader.incoming_after(&path,"100",after(0,""),"100",10).unwrap()),["b","new"]);
        assert!(store.view_head("100","one","new").unwrap().unwrap().changed);
        assert!(reader.active_incoming(&path,"100",&["new".into()]).unwrap().is_empty());
        drop(store);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_message_that_comes_late_is_new_and_none_is_passed_over() {
        let (path, mut store) = inbox();
        let mut reader = InboxReader::default();
        let mut look = |after: AfterRow, limit: usize| {
            let found = reader.notice_snapshot(&path, "100", &[], after, limit, true).unwrap();
            (found.incoming.into_iter().map(|r| r.id).collect::<Vec<_>>(), found.head)
        };
        save(&mut store, vec![message("plain", "t1", "200", "hi", 5_500)]);
        let (found, head) = look(AfterRow { row: 0, since_ms: 1_000 }, 20);
        assert_eq!((found, head), (vec!["plain".to_owned()], 1));
        // Encrypted times are whole seconds, and a reconnect brings what is older still.
        save(&mut store, vec![message("sealed", "t2", "300", "yo", 5_000), message("waited", "t2", "300", "yo", 2_000),
            message("mine", "t2", "100", "me", 6_000), message("past", "t2", "300", "old", 999)]);
        let (found, head) = look(AfterRow { row: 1, since_ms: 1_000 }, 20);
        assert_eq!((found, head), (vec!["sealed".to_owned(), "waited".to_owned()], 5));
        assert_eq!(look(AfterRow { row: head, since_ms: 1_000 }, 20), (vec![], 5));
        // More than one look holds: the next goes on where this one ended.
        save(&mut store, (0..5).map(|n| message(&format!("n{n}"), "t1", "200", "x", 7_000 - n)).collect());
        let (first, head) = look(AfterRow { row: 5, since_ms: 1_000 }, 3);
        let (rest, end) = look(AfterRow { row: head, since_ms: 1_000 }, 3);
        assert_eq!((first.len(), rest.len(), end), (3, 2, 10));
        drop(store);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_group_message_is_for_the_viewer_only_by_what_it_carries() {
        use crate::sqlite::inbox::{InboxChange, MentionSpan, MessageMentions, ReplyLink};
        let (path, mut store) = inbox();
        let thread = |id: &str, kind: i64| ThreadMeta { thread_id: id.into(), name: Some(id.into()), kind, encrypted: kind >= 15,
            last_activity_ms: 1, unread_count: Some(0), has_messages: false };
        store.upsert_threads("100", &[thread("group", 2), thread("sealed", 16), thread("direct", 1)]).unwrap();
        save(&mut store, vec![
            message("mine", "group", "100", "mine", 1), message("theirs", "group", "300", "theirs", 2),
            message("mine-direct", "direct", "100", "mine", 3),
            message("named", "group", "200", "hello @x", 4), message("answer", "group", "200", "yes", 5),
            message("aside", "group", "200", "@100 mine by name in the text only", 6),
            message("to-them", "group", "200", "no", 7), message("other", "group", "200", "hello @y", 8),
            message("private", "direct", "200", "yes", 9), message("sealed-named", "sealed", "200", "hello @x", 10),
        ]);
        let spans = |id: &str, thread: &str, target: &str| MessageMentions { thread_id: thread.into(), message_id: id.into(),
            spans: vec![MentionSpan { offset: 6, length: 2, target: target.into() }] };
        store.store_mentions("100", &[spans("named", "group", "100"), spans("other", "group", "300"),
            spans("sealed-named", "sealed", "100")]).unwrap();
        let link = |id: &str, thread: &str, target: &str| ReplyLink { thread_id: thread.into(), message_id: id.into(), target_id: target.into() };
        store.link_replies("100", &[link("answer", "group", "mine"), link("to-them", "group", "theirs"),
            link("private", "direct", "mine-direct")]).unwrap();
        let mut reader = InboxReader::default();
        let marked = |reader: &mut InboxReader, previews: bool| -> Vec<String> {
            let found = reader.notice_snapshot(&path, "100", &[], AfterRow { row: 0, since_ms: 3 }, 20, previews).unwrap();
            found.incoming.into_iter().filter(|r| r.for_viewer).map(|r| r.id).collect()
        };
        assert_eq!(marked(&mut reader, true), ["named", "answer", "sealed-named"]);
        assert_eq!(marked(&mut reader, false), ["named", "answer", "sealed-named"], "hidden names change nothing");
        let posted = ["named".to_owned(), "aside".to_owned()];
        let again = reader.notice_snapshot(&path, "100", &posted, AfterRow { row: 0, since_ms: 100 }, 1, true).unwrap();
        assert_eq!(again.active.iter().map(|r| r.for_viewer).collect::<Vec<_>>(), [true, false]);
        assert!(reader.active_incoming(&path, "100", &posted).unwrap()[0].for_viewer);
        assert!(reader.incoming_after(&path, "100", after(10, ""), "100", 5).unwrap()[0].for_viewer);
        // New text leaves the old spans meaningless.
        store.apply_changes("100", &[InboxChange::Edit { message_id: "named".into(), sender_id: "200".into(),
            text: "never mind".into(), edited_at_ms: 20 }]).unwrap();
        assert_eq!(marked(&mut reader, true), ["answer", "sealed-named"]);
        drop(store);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn own_messages_are_excluded_and_never_count_toward_the_limit() {
        let (path, mut store) = inbox();
        save(&mut store, vec![
            message("m1", "t1", "200", "hi", 1), message("m2", "t1", "100", "mine", 2),
            message("m3", "t1", "100", "mine too", 3), message("m4", "t1", "200", "again", 4),
        ]);
        let mut reader = InboxReader::default();
        let rows = reader.incoming_after(&path, "100", after(0, ""), "100", 2).unwrap();
        assert_eq!(ids(&rows), ["m1", "m4"]);
        assert!(rows.iter().all(|r| r.sender_id != "100"));
    }

    #[test]
    fn limit_keeps_the_newest_rows_oldest_first() {
        let (path, mut store) = inbox();
        save(&mut store, (1..=30).map(|i| message(&format!("m{i:02}"), "t1", "200", "x", i)).collect());
        let mut reader = InboxReader::default();
        let rows = reader.incoming_after(&path, "100", after(0, ""), "100", 5).unwrap();
        assert_eq!(ids(&rows), ["m26", "m27", "m28", "m29", "m30"]);
        assert!(reader.incoming_after(&path, "100", after(0, ""), "100", 0).is_err());
        assert!(reader.incoming_after(&path, "100", after(0, ""), "100", MAX_INCOMING + 1).is_err());
    }

    #[test]
    fn titles_and_sender_names_resolve_like_the_reader() {
        let (path, mut store) = inbox();
        let thread = |id: &str, name: Option<&str>, encrypted: bool| ThreadMeta {
            thread_id: id.into(), name: name.map(Into::into), kind: 1, encrypted,
            last_activity_ms: 5, unread_count: None, has_messages: false,
        };
        store.upsert_threads("100", &[
            thread("named", Some("Book club"), false), thread("blank", Some("  "), true), thread("plain", None, false),
        ]).unwrap();
        store.upsert_contacts("100", &[
            ContactName { contact_id: "200".into(), name: Some("Ada".into()) },
            ContactName { contact_id: "300".into(), name: Some("Bo".into()) },
            ContactName { contact_id: "400".into(), name: Some("Cy".into()) },
            ContactName { contact_id: "500".into(), name: Some("Di".into()) },
            ContactName { contact_id: "100".into(), name: Some("Me".into()) },
        ]).unwrap();
        let mut participants = Vec::new();
        for (thread, people) in [("blank", vec!["100", "200"]), ("plain", vec!["100", "200", "300", "400", "500"])] {
            for person in people {
                participants.push(ParticipantChange::Add { thread_id: thread.into(), contact_id: person.into() });
            }
        }
        store.apply_participants("100", &participants).unwrap();
        save(&mut store, vec![
            message("a", "named", "200", "one", 1), message("b", "blank", "300", "two", 2),
            message("c", "plain", "400", "three", 3),
            // A thread with no row and no participants, and a sender with no name.
            message("d", "orphan", "999", "four", 4),
            // A one-to-one chat keyed by the contact's own ID names it after them.
            message("e", "500", "500", "five", 5),
        ]);
        let mut reader = InboxReader::default();
        let rows = reader.incoming_after(&path, "100", after(0, ""), "100", 10).unwrap();
        let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap();
        assert_eq!((row("a").title.as_deref(), row("a").sender_name.as_deref(), row("a").encrypted), (Some("Book club"), Some("Ada"), false));
        // A blank saved name falls back to the other participants, never the account itself.
        assert_eq!((row("b").title.as_deref(), row("b").sender_name.as_deref(), row("b").encrypted), (Some("Ada"), Some("Bo"), true));
        assert_eq!(row("c").title.as_deref(), Some("Ada, Bo, Cy"));
        assert_eq!((row("d").title.as_deref(), row("d").sender_name.as_deref()), (None, None));
        assert_eq!((row("e").title.as_deref(), row("e").sender_name.as_deref()), (Some("Di"), Some("Di")));
    }

    #[test]
    fn snapshot_truncates_oversized_and_embedded_nul_text_and_skips_hidden_metadata() {
        let (path, mut store) = inbox();
        let text = format!("a\0{}end", "🧡".repeat(400));
        let mut rows = Vec::new();
        for n in 0..MAX_POSTED {
            rows.push(message(
                &format!("m{n}"),
                "chat",
                &format!("sender{n}"),
                &text,
                n as u64,
            ));
        }
        let keys: Vec<_> = rows.iter().map(|m| m.id.clone()).collect();
        save(&mut store, rows);
        let mut reader = InboxReader::default();
        let snapshot = reader
            .notice_snapshot(&path, "100", &keys, AfterRow::default(), 20, true)
            .unwrap();
        assert_eq!(snapshot.active.len(), MAX_POSTED);
        assert_eq!(snapshot.incoming.len(), 20);
        assert_eq!(snapshot.active[0].body, format!("a\0{}…", "🧡".repeat(398)));
        for row in reader
            .notice_snapshot(&path, "100", &keys, AfterRow::default(), 20, false)
            .unwrap()
            .active
        {
            assert!(row.body.is_empty() && row.sender_name.is_none() && row.title.is_none());
        }
        for (owner, ids, limit) in [
            ("101", vec![], 1),
            ("100", vec![""; 1], 1),
            ("100", vec!["m"; MAX_POSTED + 1], 1),
            ("100", vec![], MAX_INCOMING + 1),
        ] {
            assert!(
                reader
                    .notice_snapshot(
                        &path,
                        owner,
                        &ids.into_iter().map(String::from).collect::<Vec<_>>(),
                        AfterRow::default(),
                        limit,
                        true
                    )
                    .is_err()
            );
        }
        drop(store);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_wrong_account_or_bad_input_is_refused() {
        let (path, mut store) = inbox();
        save(&mut store, vec![message("a", "t1", "200", "hi", 1)]);
        let mut reader = InboxReader::default();
        assert_eq!(reader.incoming_after(&path, "101", after(0, ""), "101", 5).unwrap_err().code(), "owner_mismatch");
        assert!(reader.incoming_after(&path, "100", after(0, ""), "", 5).is_err());
        assert!(reader.incoming_after(&path, "100", after(u64::MAX, ""), "100", 5).is_err());
    }
}
