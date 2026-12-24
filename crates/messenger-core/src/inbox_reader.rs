//! Reuse only a successful quick_check of the same local inbox. Each page
//! gets a fresh SQLite connection and a single read transaction for the
//! metadata checks, any required integrity scan, and the actual rows.

use super::{
    InboxPage, InboxStore, MessageKind, PageRequest, StorageError, ThreadList, ThreadMeta, ThreadMetaPage, error,
    recovery_required, resolve_existing_path, rollback_pending, valid_id,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, ffi};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

/// The last locally saved message. Keep names and text out of diagnostics.
pub struct ThreadPreview {
    pub sender_id: String,
    pub sender_name: Option<String>,
    pub excerpt: String,
    pub kind: MessageKind,
    pub edited: bool,
    pub unsent: bool,
    /// What the message says is saved here, so its line need not send anyone elsewhere.
    pub shown: bool,
}

pub struct ThreadSummary {
    pub thread: ThreadMeta,
    pub latest: Option<ThreadPreview>,
    /// Absent if the server count exceeds the incoming messages saved here.
    pub first_unread: Option<String>,
    /// Marked unread on this device, whatever the server's count says.
    pub marked: bool,
    /// Pinned to the top of the main list.
    pub pinned: bool,
}

pub struct ThreadSummaryPage {
    pub rows: Vec<ThreadSummary>,
    pub next_cursor: Option<String>,
}

/// Worker-local reader for app-private files. Drop it to release its one
/// optional change watch. No connection, transaction, rows or cursors survive
/// a call. A failed read also forgets the last successful integrity scan.
///
/// Assumes a local filesystem, ordinary SQLite DELETE-mode writers and an
/// app-owned directory. A raw rewrite via writable mmap, remote filesystem
/// or hostile changes that bypass OS notifications and SQLite locking are
/// outside this contract. Without a usable watch every page runs quick_check.
/// Before restarting a read, give a concurrent rollback-mode writer up to
/// one second of capped backoff and three attempts at a full query. A slow
/// query exhausts this budget. Recovery files are never removed. Concurrent
/// database migrations, including switches to WAL, are unsupported.
#[derive(Default)]
pub struct InboxReader {
    validated: Option<Validated>,
}

struct CheckedRead<T> {
    value: T,
    watch: Option<fs::File>,
    header: [u8; 100],
}

struct Validated {
    account: String,
    file: DatabaseFile,
    header: [u8; 100],
    watch: fs::File,
}

#[derive(PartialEq)]
struct DatabaseFile {
    path: PathBuf,
    len: u64,
    #[cfg(unix)]
    identity: (u64, u64),
    #[cfg(unix)]
    links: u64,
    #[cfg(unix)]
    modified: (i64, i64),
    #[cfg(unix)]
    changed: (i64, i64),
}

impl DatabaseFile {
    fn inspect(path: &Path) -> Result<Self, StorageError> {
        let metadata = fs::symlink_metadata(path)?;
        if !metadata.is_file() {
            return Err(error(
                "input_invalid",
                "Inbox database must be a regular file",
            ));
        }
        Ok(Self {
            path: resolve_existing_path(path)?,
            len: metadata.len(),
            #[cfg(unix)]
            identity: (metadata.dev(), metadata.ino()),
            #[cfg(unix)]
            links: metadata.nlink(),
            #[cfg(unix)]
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            #[cfg(unix)]
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        })
    }

    fn same_file(&self, current: &Self) -> Result<(), StorageError> {
        if self.path != current.path {
            return Err(changed());
        }
        #[cfg(unix)]
        if self.identity != current.identity {
            return Err(changed());
        }
        Ok(())
    }

    fn open(&self) -> Result<(Connection, [u8; 100]), StorageError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let db = Connection::open_with_flags(&self.path, flags)?;
        db.busy_timeout(Duration::from_secs(2))?;
        if !db.is_readonly(rusqlite::MAIN_DB)? {
            return Err(error("storage_error", "Expected a read-only inbox"));
        }
        let header = rollback_header(&db)?;
        Ok((db, header))
    }

    fn is_current(&self, path: &Path, db: &Connection) -> Result<bool, StorageError> {
        #[cfg(unix)]
        {
            let mut moved = -1;
            db.file_control(
                rusqlite::DEFAULT_NAME,
                rusqlite::FileControl::HasMoved(&mut moved),
            )?;
            if moved != 0 {
                return Err(changed());
            }
        }
        let latest = Self::inspect(path)?;
        self.same_file(&latest)?;
        Ok(!rollback_pending(&self.path)? && *self == latest)
    }

    // These Linux UAPI flags match the Android and Linux host build targets.
    // A single watch catches even a write with unchanged header and timestamps.
    #[cfg(any(
        target_os = "android",
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    ))]
    fn watch(&self) -> Option<fs::File> {
        use std::{
            ffi::{CString, c_char, c_int},
            os::{
                fd::{AsRawFd, FromRawFd},
                unix::ffi::OsStrExt,
            },
        };
        unsafe extern "C" {
            fn inotify_init1(flags: c_int) -> c_int;
            fn inotify_add_watch(fd: c_int, name: *const c_char, mask: u32) -> c_int;
        }
        if self.links != 1 {
            // Another name can have its own rollback journal.
            return None;
        }
        const IN_NONBLOCK: c_int = 0x800;
        const IN_CLOEXEC: c_int = 0x80000;
        // IN_MODIFY | IN_ATTRIB | IN_DELETE_SELF | IN_MOVE_SELF
        const EVENTS: u32 = 0x0002 | 0x0004 | 0x0400 | 0x0800;
        const IN_DONT_FOLLOW: u32 = 0x02000000;
        const IN_ONESHOT: u32 = 0x80000000;
        let path = CString::new(self.path.as_os_str().as_bytes()).ok()?;
        // SAFETY: A successful init transfers a new fd exactly once. The path
        // is NUL-terminated and lives through the synchronous add_watch call.
        unsafe {
            let fd = inotify_init1(IN_NONBLOCK | IN_CLOEXEC);
            if fd < 0 {
                return None;
            }
            let watch = fs::File::from_raw_fd(fd);
            let flags = EVENTS | IN_DONT_FOLLOW | IN_ONESHOT;
            (inotify_add_watch(watch.as_raw_fd(), path.as_ptr(), flags) >= 0 && unchanged(&watch))
                .then_some(watch)
        }
    }

    #[cfg(not(any(
        target_os = "android",
        all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        )
    )))]
    fn watch(&self) -> Option<fs::File> {
        None
    }
}

fn changed() -> StorageError {
    error("storage_error", "Inbox changed during read")
}

// Only an empty nonblocking queue is a cache hit. Any event (including
// overflow or a lost watch) or unexpected read error invalidates the scan.
fn unchanged(mut watch: &fs::File) -> bool {
    matches!(watch.read(&mut [0u8; 32]), Err(e) if e.kind() == ErrorKind::WouldBlock)
}

// Even read-only SQLite can create -wal and -shm on its first query against
// a WAL-format file. Check the read/write versions first. Use SQLite's own
// file because closing a separate fd can release another handle's POSIX locks.
fn rollback_header(db: &Connection) -> Result<[u8; 100], StorageError> {
    let invalid = || error("schema_unsupported", "Unsupported inbox database header");
    let mut header = [0u8; 100];
    let mut file: *mut ffi::sqlite3_file = std::ptr::null_mut();
    // SAFETY: SQLITE_FCNTL_FILE_POINTER writes a borrowed sqlite3_file* for
    // main. The connection is live and exclusively used here. xRead writes
    // exactly the supplied buffer length or returns an error.
    unsafe {
        let rc = ffi::sqlite3_file_control(
            db.handle(),
            c"main".as_ptr(),
            ffi::SQLITE_FCNTL_FILE_POINTER,
            std::ptr::addr_of_mut!(file).cast(),
        );
        if rc != ffi::SQLITE_OK || file.is_null() || (*file).pMethods.is_null() {
            return Err(invalid());
        }
        let read = (*(*file).pMethods).xRead.ok_or_else(invalid)?;
        if read(file, header.as_mut_ptr().cast(), header.len() as i32, 0) != ffi::SQLITE_OK
            || &header[..16] != b"SQLite format 3\0"
            || header[18..20] != [1, 1]
        {
            return Err(invalid());
        }
    }
    Ok(header)
}

pub(super) fn open_read_only(path: &Path) -> Result<Connection, StorageError> {
    let file = DatabaseFile::inspect(path)?;
    if rollback_pending(&file.path)? {
        return Err(recovery_required());
    }
    let (db, _) = file.open()?;
    if !file.is_current(path, &db)? {
        return Err(changed());
    }
    Ok(db)
}

impl InboxReader {
    pub fn threads_page(
        &mut self,
        path: &Path,
        account: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(path, account, PageRequest::Threads, cursor, limit)
    }

    /// Thread metadata (name, kind, encryption) from the web session's `inbox_threads`, newest
    /// activity first. Activity is the newer of the saved thread row and its newest stored
    /// message, and a thread with only messages is listed unnamed. A store that predates the
    /// table lists its message threads the same way.
    pub fn thread_metas_page(
        &mut self,
        path: &Path,
        account: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ThreadMetaPage, StorageError> {
        self.read_checked(path, account, |tx| {
            InboxStore::thread_metas_in_transaction(tx, account, ThreadList::Chats, cursor, limit, true)
        })
    }

    /// One snapshot for ordering, titles and previews. Look up only the returned page's
    /// heads using inbox_thread_messages, with the same tie break as history.
    pub fn thread_summaries_page(
        &mut self,
        path: &Path,
        account: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<ThreadSummaryPage, StorageError> {
        self.thread_summaries_in_list(path, account, ThreadList::Chats, cursor, limit)
    }

    /// Like [`thread_summaries_page`](Self::thread_summaries_page), for one list.
    pub fn thread_summaries_in_list(
        &mut self, path: &Path, account: &str, list: ThreadList, cursor: Option<&str>, limit: usize,
    ) -> Result<ThreadSummaryPage, StorageError> {
        self.read_checked(path, account, |tx| {
            Self::summaries(tx, account, list, None, cursor, limit)
        })
    }

    /// Search inbox and archived conversation heads, titles and other participants;
    /// requests, spam and hidden conversations stay out. Never reads the draft store. Full history search remains a separate operation.
    pub fn search_chats(
        &mut self, path: &Path, account: &str, query: &str, cursor: Option<&str>, limit: usize,
    ) -> Result<ThreadSummaryPage, StorageError> {
        self.read_checked(path, account, |tx| Self::summaries(tx, account, ThreadList::Chats, Some(query), cursor, limit))
    }

    fn summaries(
        tx: &rusqlite::Transaction<'_>, account: &str, list: ThreadList, filter: Option<&str>,
        cursor: Option<&str>, limit: usize,
    ) -> Result<ThreadSummaryPage, StorageError> {
        let needle = filter.map(|query| query.trim().to_lowercase());
        let (fields, join) = if super::state::available(tx)? {
            ("coalesce(s.kind,0),s.edited_at_ms IS NOT NULL,coalesce(s.unsent,0)",
             "LEFT JOIN inbox_message_state s ON s.message_id=m.id")
        } else {
            ("0,0,0", "")
        };
        let directory = super::directory::available(tx)?;
        let nicknamed = directory && super::nicknames::available(tx)?;
        let (name, contacts) = if nicknamed {
            ("coalesce(n.name,c.name)", "LEFT JOIN inbox_contacts c ON c.contact_id=m.sender_id
              LEFT JOIN inbox_nicknames n ON n.thread_id=m.thread_id AND n.contact_id=m.sender_id")
        } else if directory {
            ("c.name", "LEFT JOIN inbox_contacts c ON c.contact_id=m.sender_id")
        } else {
            ("NULL", "")
        };
        let mut head = tx.prepare(&format!(
            "SELECT m.sender_id,substr(m.body,1,161),{fields},{name},m.id FROM inbox_messages m {join} {contacts}
             WHERE m.thread_id=?1 ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT 1"
        ))?;
        let mut members = if directory && filter.is_some() {
            // A person is found by either name.
            Some(tx.prepare(if nicknamed {
                "SELECT c.name FROM inbox_participants p
                JOIN inbox_contacts c ON c.contact_id=p.contact_id
                WHERE p.thread_id=?1 AND p.contact_id<>?2 AND c.name IS NOT NULL
                UNION ALL SELECT name FROM inbox_nicknames WHERE thread_id=?1 AND contact_id<>?2"
            } else {
                "SELECT c.name FROM inbox_participants p
                JOIN inbox_contacts c ON c.contact_id=p.contact_id
                WHERE p.thread_id=?1 AND p.contact_id<>?2 AND c.name IS NOT NULL"
            })?)
        } else { None };
        let mut rows = Vec::with_capacity(limit.min(100));
        let marked = super::marks::all(tx)?;
        let pinned = super::pinned_chats::all(tx)?;
        let mut incoming = if super::threads_schema(tx)?.is_some() && super::marks::incoming_available(tx)? {
            Some(tx.prepare(&super::marks::count_sql())?)
        } else { None };
        // Resolve the opening position in the same snapshot as the badge. Do not
        // walk back past a read watermark, count our own messages or use events.
        let mut boundary = if incoming.is_some() {
            Some(tx.prepare("SELECT m.id FROM inbox_messages m WHERE m.thread_id=?1
                AND m.timestamp_ms>coalesce((SELECT local_ms FROM inbox_read_state WHERE thread_id=?1),0)
                AND m.sender_id<>?2
                AND NOT EXISTS(SELECT 1 FROM inbox_message_state s WHERE s.message_id=m.id AND s.unsent=1)
                ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT 1 OFFSET ?3")?)
        } else { None };
        let next_cursor = InboxStore::visit_thread_metas(tx, account, list, cursor, limit, true, filter, true, |mut thread| {
            let latest = if thread.has_messages {
                let latest = head.query_row([&thread.thread_id], |row| {
                    let unsent = row.get(4)?;
                    let excerpt = if unsent { String::new() } else { row.get(1)? };
                    Ok((row.get::<_, String>(6)?, ThreadPreview {
                        sender_id: row.get(0)?,
                        sender_name: row.get::<_, Option<String>>(5)?
                            .filter(|s| !s.is_empty() && s.len() <= super::MAX_NAME_BYTES),
                        excerpt,
                        kind: MessageKind::from_code(row.get(2)?).unwrap_or_default(),
                        edited: row.get(3)?,
                        unsent,
                        shown: false,
                    }))
                }).optional()?;
                match latest {
                    Some((id, mut latest)) => {
                        latest.shown = !latest.unsent
                            && super::readable::line(tx, &id, latest.kind)?.is_some();
                        // A message that is only a card shows the card's label.
                        if latest.excerpt.is_empty() && !latest.unsent && latest.kind == MessageKind::Text {
                            latest.excerpt = super::cards::label_of(tx, &id)?.unwrap_or_default();
                        }
                        latest.excerpt = super::compose::excerpt(&super::mentions::named(
                            tx, account, &thread.thread_id, &id, latest.excerpt)?);
                        Some(latest)
                    }
                    None => None,
                }
            } else {
                None
            };
            if let Some(needle) = &needle {
                let contains = |value: &str| value.to_lowercase().contains(needle);
                let mut found = contains(&thread.thread_id) || thread.name.as_deref().is_some_and(contains)
                    || latest.as_ref().is_some_and(|p| contains(&p.sender_id)
                        || p.sender_name.as_deref().is_some_and(contains)
                        || (!p.unsent && contains(&p.excerpt)));
                if !found && let Some(members) = &mut members {
                    let mut names = members.query([thread.thread_id.as_str(), account])?;
                    while let Some(row) = names.next()? {
                        let name: String = row.get(0)?;
                        if name.len() <= super::MAX_NAME_BYTES && contains(&name) {
                            found = true;
                            break;
                        }
                    }
                }
                if !found { return Ok(false); }
            }
            if rows.len() < limit {
                if thread.has_messages && let Some(count) = &mut incoming {
                    // A server count can include rows that have not reached this phone.
                    // Never add the same incoming message to both counters.
                    let local: Option<u32> = count.query_row([&thread.thread_id], |r| r.get(0)).optional()?;
                    if let Some(n) = local.filter(|n| *n > thread.unread_count.unwrap_or(0)) {
                        thread.unread_count = Some(n);
                    }
                }
                let marked = marked.contains(&thread.thread_id);
                let pinned = pinned.contains(&thread.thread_id);
                let first_unread = match (&mut boundary, thread.unread_count) {
                    (Some(find), Some(n)) if n > 0 && thread.has_messages => {
                        let id: Option<String> = find.query_row(
                            rusqlite::params![thread.thread_id, account, n - 1], |r| r.get(0)).optional()?;
                        id.filter(|id| valid_id(id).is_ok())
                    }
                    _ => None,
                };
                rows.push(ThreadSummary { thread, latest, first_unread, marked, pinned });
            }
            Ok(true)
        })?;
        Ok(ThreadSummaryPage { rows, next_cursor })
    }

    /// Contact names for the given IDs (at most 100), for the senders on a history page.
    /// An unknown contact is simply absent, and a store without contact tables returns none.
    pub fn contact_names(
        &mut self,
        path: &Path,
        account: &str,
        ids: &[String],
    ) -> Result<std::collections::HashMap<String, String>, StorageError> {
        self.read_checked(path, account, |tx| {
            InboxStore::contact_names_in_transaction(tx, account, ids)
        })
    }

    /// Validate the media locator against the same account and exact conversation.
    /// This query never materializes message bodies, reactions or quotes.
    pub fn attachment_kind(&mut self, path:&Path, account:&str, thread:&str, id:&str)
        -> Result<Option<(MessageKind,bool)>, StorageError> {
        valid_id(thread)?;
        valid_id(id)?;
        self.read_checked(path, account, |tx| {
            super::read_progress(tx,account)?;
            if !super::state::available(tx)? || super::threads_schema(tx)?.is_none() {return Ok(None);}
            let found:Option<(i64,bool)> = tx.query_row(
                "SELECT s.kind,coalesce(t.encrypted,1) FROM inbox_messages m
                 JOIN inbox_message_state s ON s.message_id=m.id
                 LEFT JOIN inbox_threads t ON t.thread_id=m.thread_id
                 WHERE m.thread_id=?1 AND m.id=?2 AND s.unsent=0 AND s.kind<>0
                 AND (coalesce(t.encrypted,1)=1 OR t.kind IN (1,2))",
                rusqlite::params![thread,id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
            // A message that only says what came has no media to fetch.
            Ok(found.and_then(|(kind,encrypted)|Some((MessageKind::from_code(kind)?,encrypted)))
                .filter(|(kind,_)|kind.unshown_line().is_none()))
        })
    }

    /// A saved reply draft only needs a short, still-visible original in this thread.
    /// Test the withdrawal flag and read the excerpt in the same snapshot.
    pub fn reply_excerpt(&mut self, path: &Path, account: &str, thread: &str, id: &str)
        -> Result<Option<String>, StorageError> {
        valid_id(thread)?;
        valid_id(id)?;
        self.read_checked(path, account, |tx| {
            super::read_progress(tx, account)?;
            if !super::state::available(tx)? { return Ok(None); }
            let text: Option<(String,i64)> = tx.query_row(
                "SELECT substr(m.body,1,161),coalesce(s.kind,0) FROM inbox_messages m
                 LEFT JOIN inbox_message_state s ON s.message_id=m.id
                 WHERE m.id=?1 AND m.thread_id=?2 AND coalesce(s.unsent,0)=0",
                [id, thread], |row| Ok((row.get(0)?, row.get(1)?)),
            ).optional()?;
            let Some((mut body, kind)) = text else { return Ok(None) };
            body = super::mentions::named(tx, account, thread, id, body)?;
            let kind = MessageKind::from_code(kind).unwrap_or_default();
            if body.is_empty() && kind == MessageKind::Text {
                body = super::cards::label_of(tx, id)?.unwrap_or_default();
            }
            let shown = super::readable::line(tx, id, kind)?;
            Ok(Some(kind.reply_text(&body, shown)).filter(|excerpt| !excerpt.is_empty()))
        })
    }

    /// Edit, unsend, attachment and reaction details for the given message IDs (at most 100), for
    /// the rows on a history page. A message with nothing to show is absent, and a store that
    /// has not yet been migrated for them returns none.
    pub fn message_details(
        &mut self,
        path: &Path,
        account: &str,
        ids: &[String],
    ) -> Result<std::collections::HashMap<String, super::MessageDetail>, StorageError> {
        self.read_checked(path, account, |tx| {
            InboxStore::message_details_in_transaction(tx, account, ids)
        })
    }

    pub fn history_page(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(path, account, PageRequest::History(thread), cursor, limit)
    }

    pub fn history_from_message(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        id: &str,
        limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(
            path,
            account,
            PageRequest::FromMessage { thread, id },
            None,
            limit,
        )
    }

    pub fn newer_history_page(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        cursor: &str,
        limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(
            path,
            account,
            PageRequest::Newer(thread),
            Some(cursor),
            limit,
        )
    }

    pub fn search_page(
        &mut self,
        path: &Path,
        account: &str,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(path, account, PageRequest::Search(query), cursor, limit)
    }

    pub fn search_thread_page(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        query: &str,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(
            path,
            account,
            PageRequest::ThreadSearch { thread, query },
            cursor,
            limit,
        )
    }

    pub(super) fn page(
        &mut self,
        path: &Path,
        account: &str,
        request: PageRequest<'_>,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.read_checked(path, account, |tx| {
            InboxStore::page_in_transaction(tx, account, request, cursor, limit)
        })
    }

    /// Repeat only read-only projections. A changed database can invalidate
    /// all rows after the query returns, before its snapshot is accepted.
    pub(super) fn read_checked<T>(
        &mut self,
        path: &Path,
        account: &str,
        query: impl Fn(&rusqlite::Transaction<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        // A message that came due while nothing swept is removed before this read answers.
        let fresh = |tx: &rusqlite::Transaction<'_>| {
            super::expiry::refuse_due(tx)?;
            query(tx)
        };
        match self.read_with_backoff(path, account, &fresh, std::thread::sleep) {
            Err(e) if super::expiry::is_due_signal(&e) => {
                drop(InboxStore::open_existing(path, account)?);
                self.read_with_backoff(path, account, &fresh, std::thread::sleep)
            }
            other => other,
        }
    }

    // Only a regular rollback journal or a change to the same file can be retried.
    // SQLite errors, WAL, stale cursors, moves and owner mismatches return immediately.
    fn read_with_backoff<T>(
        &mut self,
        path: &Path,
        account: &str,
        query: impl Fn(&rusqlite::Transaction<'_>) -> Result<T, StorageError>,
        mut pause: impl FnMut(Duration),
    ) -> Result<T, StorageError> {
        let mut previous = self.validated.take();
        valid_id(account)?;
        let mut file = DatabaseFile::inspect(path)?;
        let start = Instant::now();
        let mut attempts = 0;
        let mut waits = 0;
        loop {
            let journal = rollback_pending(&file.path)?;
            if !journal {
                attempts += 1;
                if let Some(CheckedRead {
                    value,
                    watch,
                    header,
                }) = Self::read_once(path, account, &file, previous.take(), &query)?
                {
                    self.validated = watch.map(|watch| Validated {
                        account: account.to_owned(),
                        file,
                        header,
                        watch,
                    });
                    return Ok(value);
                }
            }
            // All statements, transactions, locks and file handles must be gone before waiting.
            previous = None;
            if attempts >= 3 || waits >= 64 || start.elapsed() >= Duration::from_secs(1) {
                return Err(if journal {
                    recovery_required()
                } else {
                    changed()
                });
            }
            waits += 1;
            pause(Duration::from_millis(1 << (waits / 3).min(5)));
            let current = DatabaseFile::inspect(path)?;
            file.same_file(&current)?;
            file = current;
        }
    }

    fn read_once<T>(
        path: &Path,
        account: &str,
        file: &DatabaseFile,
        previous: Option<Validated>,
        query: &impl Fn(&rusqlite::Transaction<'_>) -> Result<T, StorageError>,
    ) -> Result<Option<CheckedRead<T>>, StorageError> {
        let (mut db, header) = file.open()?;
        let validated = previous.filter(|v| {
            v.account == account && v.file == *file && v.header == header && unchanged(&v.watch)
        });
        let check_integrity = validated.is_none();
        let watch = validated.map(|v| v.watch).or_else(|| file.watch());
        if !file.is_current(path, &db)? {
            return Ok(None);
        }
        let tx = db.transaction()?;
        InboxStore::validate(&tx, account, check_integrity)?;
        let value = query(&tx)?;
        // With the read lock still held, check that the selected name and
        // file (including SQLite's change counter at offset 24) still agree.
        if !file.is_current(path, &tx)? {
            return Ok(None);
        }
        if header != rollback_header(&tx)? || watch.as_ref().is_some_and(|w| !unchanged(w)) {
            return Ok(None);
        }
        tx.commit()?;
        Ok(Some(CheckedRead {
            value,
            watch,
            header,
        }))
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static INTEGRITY_SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[test]
fn eligibility_reads_reuse_only_integrity_and_refresh_on_a_member_change() {
    use super::{ParticipantChange, ThreadPeer};
    let dir = std::env::temp_dir().join(format!("messenger-route-watch-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("inbox.sqlite");
    let mut writer = InboxStore::open(&file, "owner").unwrap();
    let meta = ThreadMeta { thread_id: "10".into(), name: None, kind: 15, encrypted: true,
        last_activity_ms: 1, unread_count: None, has_messages: false };
    writer.upsert_threads("owner", &[meta]).unwrap();
    let add = |member: &str| ParticipantChange::Add { thread_id: "10".into(), contact_id: member.into() };
    writer.apply_participants("owner", &[add("owner"), add("other")]).unwrap();
    let mut reader = InboxReader::default();
    INTEGRITY_SCANS.set(0);
    for _ in 0..32 {
        assert_eq!(reader.thread_route(&file, "owner", "10").unwrap().peer, ThreadPeer::Peer("other".into()));
    }
    let scans = INTEGRITY_SCANS.get();
    assert_eq!(scans, if reader.validated.is_some() { 1 } else { 32 });
    writer.apply_participants("owner", &[add("third")]).unwrap();
    assert_eq!(reader.thread_route(&file, "owner", "10").unwrap().peer, ThreadPeer::NotOneToOne);
    assert_eq!(INTEGRITY_SCANS.get(), scans + 1);
    assert!(reader.thread_route(&file, "wrong", "10").is_err());
    assert!(reader.validated.is_none());
    drop(writer);
    drop(reader);
    fs::remove_dir_all(dir).unwrap();
}

#[cfg(test)]
#[test]
fn repeated_pages_reuse_only_one_watched_validation() {
    let path = std::env::temp_dir().join(format!("messenger-inbox-watch-{}", std::process::id()));
    fs::create_dir(&path).unwrap();
    let file = path.join("inbox.sqlite");
    let mut writer = InboxStore::open(&file, "owner").unwrap();
    let mut reader = InboxReader::default();
    INTEGRITY_SCANS.set(0);
    let read = |reader: &mut InboxReader| reader.threads_page(&file, "owner", None, 1).unwrap();
    read(&mut reader);
    assert_eq!(INTEGRITY_SCANS.get(), 1);
    let watching = reader.validated.is_some();
    read(&mut reader);
    assert_eq!(INTEGRITY_SCANS.get(), if watching { 1 } else { 2 });
    let scans = INTEGRITY_SCANS.get();
    // A mode change and a no-op both commit without adding a message.
    writer.initialize_sequence("owner", 7).unwrap();
    read(&mut reader);
    writer
        .apply_record("owner", 8, super::InboxRecord::NoOp { count: None })
        .unwrap();
    read(&mut reader);
    assert_eq!(INTEGRITY_SCANS.get(), scans + 2);
    assert!(reader.threads_page(&file, "wrong", None, 1).is_err());
    assert!(reader.validated.is_none());
    read(&mut reader);
    assert_eq!(INTEGRITY_SCANS.get(), scans + 4);
    #[cfg(unix)]
    {
        fs::hard_link(&file, path.join("alias")).unwrap();
        read(&mut reader);
        read(&mut reader);
        assert_eq!(INTEGRITY_SCANS.get(), scans + 6);
        assert!(reader.validated.is_none());
    }
    drop(reader);
    drop(writer);
    fs::remove_dir_all(path).unwrap();
}

#[cfg(test)]
#[test]
fn journal_wait_is_bounded_and_restarts_validation_on_the_same_file_only() {
    let dir = std::env::temp_dir().join(format!("messenger-inbox-pause-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("inbox.sqlite");
    let journal = dir.join("inbox.sqlite-journal");
    let mut reader = InboxReader::default();
    let mut writer = InboxStore::open(&path, "owner").unwrap();
    let heads = |tx: &rusqlite::Transaction<'_>| {
        InboxStore::page_in_transaction(tx, "owner", PageRequest::Threads, None, 5)
    };
    INTEGRITY_SCANS.set(0);
    reader
        .read_with_backoff(&path, "owner", heads, |_| panic!("clean database"))
        .unwrap();
    fs::write(&journal, b"active").unwrap();
    let mut waits = 0;
    let page = reader
        .read_with_backoff(&path, "owner", heads, |duration| {
            waits += 1;
            assert!((1..=32).contains(&duration.as_millis()));
            assert_eq!(fs::read(&journal).unwrap(), b"active");
            if waits == 18 {
                fs::remove_file(&journal).unwrap();
                writer.initialize_sequence("owner", 9).unwrap();
                let text = super::InboxMessage {
                    id: "committed".into(),
                    thread_id: "chat".into(),
                    sender_id: "actor".into(),
                    body: "arrival".into(),
                    timestamp_ms: 24,
                };
                writer
                    .apply_record("owner", 10, super::InboxRecord::Text(&text))
                    .unwrap();
            }
        })
        .unwrap();
    assert_eq!(waits, 18);
    assert_eq!(page.messages[0].id, "committed");
    assert_eq!(INTEGRITY_SCANS.get(), 2);
    drop(writer);
    fs::write(&journal, b"persist").unwrap();
    waits = 0;
    let result = reader.read_with_backoff(&path, "owner", heads, |_| {
        waits += 1;
        assert!(waits <= 64);
    });
    assert_eq!(result.unwrap_err().code(), "storage_recovery_required");
    assert!(waits > 0 && reader.validated.is_none());
    assert_eq!(fs::read(&journal).unwrap(), b"persist");
    for name in ["inbox.sqlite-wal", "inbox.sqlite-shm"] {
        let file = dir.join(name);
        fs::write(&file, b"preserve").unwrap();
        assert_eq!(
            reader
                .read_with_backoff(&path, "owner", heads, |_| panic!("unexpected WAL retry"))
                .unwrap_err()
                .code(),
            "storage_recovery_required"
        );
        assert_eq!(fs::read(&file).unwrap(), b"preserve");
        fs::remove_file(file).unwrap();
    }
    #[cfg(unix)]
    {
        let other = dir.join("replacement");
        fs::copy(&path, &other).unwrap();
        let result = reader.read_with_backoff(&path, "owner", heads, |_| {
            fs::remove_file(&journal).unwrap();
            fs::rename(&other, &path).unwrap();
        });
        assert_eq!(result.unwrap_err().code(), "storage_error");
    }
    assert_eq!(INTEGRITY_SCANS.get(), 2);
    fs::remove_dir_all(dir).unwrap();
}
