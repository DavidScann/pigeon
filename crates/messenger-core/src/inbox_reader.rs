//! Reuse only a successful quick_check of the same local inbox, for as long as only
//! SQLite has written to it since, and never for longer than [`SCAN_HOLDS`]. Each page
//! gets its own read transaction for the metadata checks, any required
//! integrity scan, and the actual rows. The connection behind it is reused only
//! while the change watch proves nothing touched the file; otherwise it is new.

use super::{
    InboxPage, InboxStore, MessageDetail, MessageKind, PageRequest, StorageError, ThreadList, ThreadMeta, ThreadMetaPage, error,
    recovery_required, resolve_existing_path, rollback_pending, valid_id,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, ffi};
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::{
    collections::HashMap,
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Mutex,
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
    /// Only a card: a shared post, reel or link without words.
    pub card: bool,
    /// How far our own newest message has got: the receipts of its [`MessageDetail`], nothing else.
    /// None for someone else's, an unsent one, or one without a receipt.
    pub reached: Option<Box<MessageDetail>>,
    /// Someone's reaction to a message of ours, when nothing in the chat is newer.
    pub reaction: Option<NewestReaction>,
}

/// The newest thing in a chat, when that is a reaction to a message of ours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewestReaction {
    pub emoji: String,
    pub sender_name: Option<String>,
    /// What the message reacted to is.
    pub kind: MessageKind,
}

/// The newest message of a listed chat, by the row it stands in.
struct Head {
    id: String,
    thread: String,
    title: Option<String>,
    at: i64,
    row: usize,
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
    /// Muted for the whole account when the page was read.
    pub muted: bool,
}

pub struct ThreadSummaryPage {
    pub rows: Vec<ThreadSummary>,
    pub next_cursor: Option<String>,
}

/// Worker-local reader for app-private files. Drop it to release its one
/// optional change watch and its one optional idle connection. No transaction,
/// statement in progress, rows, cursors or SQLite lock survive a call. The idle
/// connection is kept only together with a working watch, and only for the file
/// whose name, device, inode, size, times, link count, header and watch are all
/// unchanged, so each read still sees the latest commit in its own transaction.
/// Any other case, and any failed read, closes it. Without a usable watch every
/// read opens a new connection. A new connection scans the file first unless a
/// scan in this process still speaks for it; see [`SCANNED`]. A failed read
/// forgets that scan.
///
/// Assumes a local filesystem, ordinary SQLite DELETE-mode writers and an
/// app-owned directory. A raw rewrite via writable mmap, remote filesystem
/// or hostile changes that bypass OS notifications and SQLite locking are
/// outside this contract.
/// Before restarting a read, give a concurrent rollback-mode writer up to
/// one second of capped backoff and three attempts at a full query. A slow
/// query exhausts this budget. A journal left by a process that was killed is
/// handed to SQLite once, which undoes that write; see [`finish_write`]. Concurrent
/// database migrations, including switches to WAL, are unsupported.
#[derive(Default)]
pub struct InboxReader {
    validated: Option<Validated>,
}

/// By row, the newest reaction of someone else to a message of ours in the chats that have nothing
/// newer. A synced plain reaction carries its message's time, so one to the newest message always counts.
fn newest_reactions(tx: &rusqlite::Transaction<'_>, account: &str, heads: &[Head])
    -> Result<HashMap<usize, NewestReaction>, StorageError> {
    let mut found = HashMap::new();
    let Some(oldest) = heads.iter().map(|head| head.at).min() else { return Ok(found) };
    if !super::state::available(tx)? {
        return Ok(found);
    }
    let (name, names) = match (super::directory::available(tx)?, super::nicknames::available(tx)?) {
        (true, true) => ("coalesce(n.name,c.name)", "LEFT JOIN inbox_contacts c ON c.contact_id=r.sender_id
            LEFT JOIN inbox_nicknames n ON n.thread_id=m.thread_id AND n.contact_id=r.sender_id"),
        (true, false) => ("c.name", "LEFT JOIN inbox_contacts c ON c.contact_id=r.sender_id"),
        _ => ("NULL", ""),
    };
    let (first, firsts) = first_name_sql(tx, "r.sender_id")?;
    let by_thread: HashMap<&str, &Head> = heads.iter().map(|head| (head.thread.as_str(), head)).collect();
    let mut query = tx.prepare(&format!(
        "SELECT m.thread_id,m.id,r.timestamp_ms,r.emoji,{name},coalesce(s.kind,0),{first}
         FROM inbox_reactions r JOIN inbox_messages m ON m.id=r.message_id
         LEFT JOIN inbox_message_state s ON s.message_id=m.id {names} {firsts}
         WHERE r.timestamp_ms>=?2 AND m.sender_id=?1 AND r.sender_id<>?1 AND r.emoji<>'' AND coalesce(s.unsent,0)=0
         ORDER BY r.timestamp_ms,r.sender_id"))?;
    let mut rows = query.query(rusqlite::params![account, oldest])?;
    while let Some(row) = rows.next()? {
        let Some(head) = by_thread.get(row.get::<_, String>(0)?.as_str()) else { continue };
        if row.get::<_, String>(1)? != head.id && row.get::<_, i64>(2)? <= head.at {
            continue;
        }
        found.insert(head.row, NewestReaction {
            emoji: row.get(3)?,
            sender_name: match row.get::<_, Option<String>>(4)?.filter(|s| !s.is_empty() && s.len() <= super::MAX_NAME_BYTES) {
                Some(full) => Some(called(full, row.get(6)?, head.title.as_deref())),
                None => None,
            },
            kind: MessageKind::from_code(row.get(5)?).unwrap_or_default(),
        });
    }
    Ok(found)
}

/// The first name of a person without a nickname in this chat, and the join it needs beside the names'.
fn first_name_sql(tx: &rusqlite::Transaction<'_>, person: &str) -> Result<(&'static str, String), StorageError> {
    if !super::directory::available(tx)? || !super::first_names::available(tx)? {
        return Ok(("NULL", String::new()));
    }
    let field = if super::nicknames::available(tx)? { "CASE WHEN n.name IS NULL THEN f.name END" } else { "f.name" };
    Ok((field, format!("LEFT JOIN inbox_first_names f ON f.contact_id={person}")))
}

/// Who a line of the list names. Beside typed words the person a chat is titled after keeps the whole name, by
/// which the list knows not to repeat it.
fn called(full: String, first: Option<String>, title: Option<&str>) -> String {
    if title.is_some_and(|title| title.trim() == full.trim()) { full } else { super::first_names::shorter(full, first) }
}

struct CheckedRead<T> {
    value: T,
    db: Connection,
    watch: Option<fs::File>,
    header: [u8; 100],
}

struct Validated {
    account: String,
    file: DatabaseFile,
    header: [u8; 100],
    watch: fs::File,
    // Idle: no transaction or lock. Mutex only keeps the reader Sync.
    db: Mutex<Connection>,
}

#[derive(Clone, PartialEq)]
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

    #[cfg(unix)]
    fn links_once(&self) -> bool { self.links == 1 }
    // Nothing tells there whether it is still the same file.
    #[cfg(not(unix))]
    fn links_once(&self) -> bool { false }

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
        #[cfg(test)]
        OPENS.set(OPENS.get() + 1);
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

/// How long a passed quick_check speaks for a file that only SQLite has written since.
const SCAN_HOLDS: Duration = Duration::from_secs(10 * 60);
/// Few apps have more than one inbox open. A file that is not remembered is only scanned again.
const SCANS_KEPT: usize = 8;

/// The files whose pages passed quick_check in this process. A commit moves the change counter in the header,
/// and SQLite wrote only whole, checked pages with it. So the scan, which reads all of the file, is not made
/// again for each new message, but it is for a file written in any other way, replaced, or not scanned for a
/// while, and after every failed read.
static SCANNED: Mutex<Vec<Scanned>> = Mutex::new(Vec::new());

struct Scanned { file: DatabaseFile, counter: u32, at: Instant }

impl Scanned {
    fn speaks_for(&self, file: &DatabaseFile, counter: u32, now: Instant) -> bool {
        file.links_once() && self.file.same_file(file).is_ok() && now.duration_since(self.at) < SCAN_HOLDS
            && match counter.wrapping_sub(self.counter) { 0 => self.file == *file, ahead => ahead < u32::MAX / 2 }
    }
}

/// The number that every commit of SQLite's moves on.
fn counter(header: &[u8; 100]) -> u32 { u32::from_be_bytes([header[24], header[25], header[26], header[27]]) }

fn scans() -> std::sync::MutexGuard<'static, Vec<Scanned>> {
    SCANNED.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether the pages of this file have to be scanned before they are believed.
fn needs_scan(file: &DatabaseFile, header: &[u8; 100]) -> bool {
    let now = Instant::now();
    !scans().iter().any(|one| one.speaks_for(file, counter(header), now))
}

/// The file was read as it is now, after a scan or with one that still speaks for it.
fn note_scan(file: DatabaseFile, header: &[u8; 100], scanned: bool) {
    let mut all = scans();
    let before = all.iter().position(|one| one.file.path == file.path).map(|at| all.remove(at));
    let at = if scanned { Instant::now() } else if let Some(before) = before { before.at } else { return };
    if all.len() == SCANS_KEPT { all.remove(0); }
    all.push(Scanned { file, counter: counter(header), at });
}

fn forget_scan(path: &Path) { scans().retain(|one| one.file.path != path); }

/// Whether a writer that just opened the file at `path` has to scan it, and what it then leaves for the next.
pub(super) struct WriterScan { file: DatabaseFile, header: [u8; 100], pub(super) needed: bool }

impl WriterScan {
    pub(super) fn of(path: &Path, db: &Connection) -> Result<Self, StorageError> {
        // The header first: a commit between the two then only costs a scan.
        let header = rollback_header(db)?;
        let file = DatabaseFile::inspect(path)?;
        let needed = needs_scan(&file, &header);
        Ok(Self { file, header, needed })
    }

    pub(super) fn passed(self) { note_scan(self.file, &self.header, self.needed); }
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

/// Has SQLite deal with the rollback journal beside a database of ours. One whose writer is gone, because the
/// process was killed, is undone and removed: read-only access cannot do that, and would be refused for as long
/// as nothing else opens the file to write. A writer at work is waited for, up to two seconds, and never
/// disturbed: its lock tells SQLite that the journal is in use. A file that is no journal of SQLite's is refused
/// and left as it is, as is a database in another mode.
pub(super) fn finish_write(existing: &Path) -> Result<(), StorageError> {
    if !fs::symlink_metadata(existing).is_ok_and(|file| file.is_file()) {
        return Err(recovery_required());
    }
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    let db = Connection::open_with_flags(existing, flags)?;
    db.busy_timeout(Duration::from_secs(2))?;
    rollback_header(&db)?;
    let mut journal = existing.as_os_str().to_os_string();
    journal.push("-journal");
    match fs::File::open(&journal) {
        Ok(file) => {
            // SQLite writes zeros first and its mark once the journal is safely stored.
            let mut start = Vec::new();
            file.take(8).read_to_end(&mut start)?;
            if start != *b"\xd9\xd5\x05\xf9\x20\xa1\x63\xd7" && start.iter().any(|byte| *byte != 0) {
                return Err(recovery_required());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    db.pragma_update(None, "synchronous", "FULL")?;
    db.execute_batch("BEGIN IMMEDIATE")?;
    if rollback_pending(existing)? {
        // Still there with the lock ours: a journal without its mark, of a write that never reached the
        // database. SQLite ignores that one, and clears it away with the next write, which this is.
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        db.pragma_update(None, "user_version", version)?;
    }
    db.execute_batch("COMMIT")?;
    Ok(())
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
        let needle = filter.map(super::matching::Needle::new);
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
        let (first, firsts) = first_name_sql(tx, "m.sender_id")?;
        let mut head = tx.prepare(&format!(
            "SELECT m.sender_id,substr(m.body,1,161),{fields},{name},m.id,m.timestamp_ms,{first} FROM inbox_messages m {join} {contacts} {firsts}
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
        let now_ms = super::expiry::now_ms() as i64;
        let mut heads: Vec<Head> = Vec::new();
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
            let mut newest = None;
            let mut first = None;
            let mut latest = if thread.has_messages {
                let latest = head.query_row([&thread.thread_id], |row| {
                    let unsent = row.get(4)?;
                    first = row.get(8)?;
                    let excerpt = if unsent { String::new() } else { row.get(1)? };
                    Ok((row.get::<_, String>(6)?, row.get::<_, i64>(7)?, ThreadPreview {
                        sender_id: row.get(0)?,
                        sender_name: row.get::<_, Option<String>>(5)?
                            .filter(|s| !s.is_empty() && s.len() <= super::MAX_NAME_BYTES),
                        excerpt,
                        kind: MessageKind::from_code(row.get(2)?).unwrap_or_default(),
                        edited: row.get(3)?,
                        unsent,
                        shown: false,
                        card: false,
                        reached: None,
                        reaction: None,
                    }))
                }).optional()?;
                match latest {
                    Some((id, at, mut latest)) => {
                        latest.shown = !latest.unsent
                            && super::readable::line(tx, &id, latest.kind)?.is_some();
                        // A message that is only a card shows the card's label.
                        if latest.excerpt.is_empty() && !latest.unsent && latest.kind == MessageKind::Text {
                            if let Some(label) = super::cards::label_of(tx, &id)? {
                                latest.excerpt = label;
                                latest.card = true;
                            }
                        }
                        latest.excerpt = super::compose::excerpt(&super::mentions::named(
                            tx, account, &thread.thread_id, &id, latest.excerpt)?);
                        newest = Some((id, at));
                        Some(latest)
                    }
                    None => None,
                }
            } else {
                None
            };
            if let Some(needle) = &needle {
                let contains = |value: &str| needle.matches(value);
                let mut found = contains(&thread.thread_id) || thread.name.as_deref().is_some_and(contains)
                    // Our own name would find every chat we wrote in last.
                    || latest.as_ref().is_some_and(|p| p.sender_id != account && (contains(&p.sender_id)
                        || p.sender_name.as_deref().is_some_and(contains))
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
                // Only now: a search looks through the whole name.
                if let Some(latest) = &mut latest {
                    // "Alex sent a photo." names the person in a chat of two as well; typed words do not.
                    let told = latest.unsent || latest.card || latest.excerpt.is_empty() && !matches!(latest.kind,
                        MessageKind::Text | MessageKind::Audio | MessageKind::Poll | MessageKind::Contact
                        | MessageKind::Invite | MessageKind::Camera | MessageKind::ViewOnce);
                    let title = thread.name.as_deref().filter(|_| !told);
                    latest.sender_name = latest.sender_name.take().map(|full| called(full, first, title));
                }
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
                let muted = super::manage::muted_at(super::manage::mute_of(tx, &thread.thread_id)?, now_ms);
                heads.extend(newest.map(|(id, at)| Head { id, thread: thread.thread_id.clone(), title: thread.name.clone(), at, row: rows.len() }));
                rows.push(ThreadSummary { thread, latest, first_unread, marked, pinned, muted });
            }
            Ok(true)
        })?;
        let ids: Vec<String> = heads.iter()
            .filter(|head| rows[head.row].latest.as_ref().is_some_and(|p| p.sender_id == account && !p.unsent))
            .map(|head| head.id.clone()).collect();
        let mut found = HashMap::new();
        super::receipts::fill(tx, account, &ids, &mut found)?;
        let mut reactions = newest_reactions(tx, account, &heads)?;
        for head in &heads {
            if let Some(latest) = rows[head.row].latest.as_mut() {
                latest.reached = found.remove(&head.id).map(Box::new);
                latest.reaction = reactions.remove(&head.row);
            }
        }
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
        // At the first read of a start a journal is as likely left over as in use. A write is mostly done by the
        // second look; else SQLite tells which it is, without the wait below.
        if self.validated.is_none() && let Ok(existing) = resolve_existing_path(path) && rollback_pending(&existing)? {
            std::thread::sleep(Duration::from_millis(20));
            if rollback_pending(&existing)? { let _ = finish_write(&existing); }
        }
        let mut read = self.read_with_backoff(path, account, &fresh, std::thread::sleep);
        if read.as_ref().is_err_and(|e| e.code() == "storage_recovery_required")
            && let Ok(existing) = resolve_existing_path(path) && rollback_pending(&existing)? && finish_write(&existing).is_ok() {
            read = self.read_with_backoff(path, account, &fresh, std::thread::sleep);
        }
        let read = match read {
            Err(e) if super::expiry::is_due_signal(&e) => {
                drop(InboxStore::open_existing(path, account)?);
                self.read_with_backoff(path, account, &fresh, std::thread::sleep)
            }
            other => other,
        };
        if read.is_err() && let Ok(existing) = resolve_existing_path(path) { forget_scan(&existing); }
        read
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
                    db,
                    watch,
                    header,
                }) = Self::read_once(path, account, &file, previous.take(), &query)?
                {
                    self.validated = watch.map(|watch| Validated {
                        account: account.to_owned(),
                        file,
                        header,
                        watch,
                        db: Mutex::new(db),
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
        // Take back the idle connection only if everything the fresh path would
        // test still holds, and its own header read agrees. Else open a new one.
        let held = previous.and_then(|v| {
            if v.account != account || v.file != *file || !unchanged(&v.watch) {
                return None;
            }
            let db = v.db.into_inner().unwrap_or_else(|e| e.into_inner());
            (rollback_header(&db).ok()? == v.header).then_some((db, v.header, v.watch))
        });
        let (mut db, header, validated) = match held {
            Some((db, header, watch)) => (db, header, Some(watch)),
            None => {
                let (db, header) = file.open()?;
                (db, header, None)
            }
        };
        let fresh = validated.is_none();
        let check_integrity = fresh && needs_scan(file, &header);
        let watch = validated.or_else(|| file.watch());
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
        if fresh { note_scan(file.clone(), &header, check_integrity); }
        Ok(Some(CheckedRead {
            value,
            db,
            watch,
            header,
        }))
    }
}

#[cfg(test)]
thread_local! {
    static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
    assert_eq!(INTEGRITY_SCANS.get(), 0, "the writer scanned it as it opened it");
    writer.apply_participants("owner", &[add("third")]).unwrap();
    assert_eq!(reader.thread_route(&file, "owner", "10").unwrap().peer, ThreadPeer::NotOneToOne);
    assert_eq!(INTEGRITY_SCANS.get(), 0, "a commit needs no other scan");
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
    read(&mut InboxReader::default());
    assert_eq!(INTEGRITY_SCANS.get(), 0, "the writer scanned it as it opened it");
    // A mode change and a no-op both commit without adding a message.
    writer.initialize_sequence("owner", 7).unwrap();
    read(&mut reader);
    writer
        .apply_record("owner", 8, super::InboxRecord::NoOp { count: None })
        .unwrap();
    read(&mut reader);
    drop(InboxStore::open_existing(&file, "owner").unwrap());
    assert_eq!(INTEGRITY_SCANS.get(), 0, "commits need no other scan");
    // A failed read is a reason to look again, once.
    assert!(reader.threads_page(&file, "wrong", None, 1).is_err());
    assert!(reader.validated.is_none());
    let scans = INTEGRITY_SCANS.get();
    read(&mut reader);
    read(&mut InboxReader::default());
    assert_eq!(INTEGRITY_SCANS.get(), scans + 1);
    // So is a file that was written without a commit, and a scan from long ago.
    let bytes = fs::read(&file).unwrap();
    std::thread::sleep(Duration::from_millis(20));
    fs::write(&file, bytes).unwrap();
    read(&mut reader);
    assert_eq!(INTEGRITY_SCANS.get(), scans + 2);
    #[cfg(unix)]
    {
        let now = DatabaseFile::inspect(&file).unwrap();
        let one = Scanned { file: now.clone(), counter: 7, at: Instant::now() };
        assert!(one.speaks_for(&now, 7, one.at) && one.speaks_for(&now, 8, one.at));
        assert!(!one.speaks_for(&now, 6, one.at), "an older file");
        assert!(!one.speaks_for(&now, 7, one.at + SCAN_HOLDS));
        fs::hard_link(&file, path.join("alias")).unwrap();
        read(&mut reader);
        read(&mut reader);
        assert_eq!(INTEGRITY_SCANS.get(), scans + 4);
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
    assert_eq!(INTEGRITY_SCANS.get(), 0);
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
    assert_eq!(INTEGRITY_SCANS.get(), 0);
    fs::remove_dir_all(dir).unwrap();
}

/// Leaves at `to` what a process killed in the middle of a write leaves: its journal and, when the write had
/// `reached` the file, some of its pages.
#[cfg(test)]
pub(super) fn killed_mid_write(from: &Path, to: &Path, change: &str, reached: bool) {
    let db = Connection::open(from).unwrap();
    let before = fs::metadata(from).unwrap().len();
    db.execute_batch(&format!("PRAGMA cache_size={}; PRAGMA cache_spill={}; BEGIN IMMEDIATE; {change};
        CREATE TABLE half_written(x); INSERT INTO half_written
        WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<{}) SELECT randomblob(4000) FROM n",
        if reached { 1 } else { 1_000 }, u8::from(reached), if reached { 200 } else { 1 })).unwrap();
    let journal = |path: &Path| PathBuf::from(format!("{}-journal", path.display()));
    fs::copy(from, to).unwrap();
    fs::copy(journal(from), journal(to)).unwrap();
    assert_eq!(fs::metadata(to).unwrap().len() > before, reached);
    assert_eq!(fs::read(journal(to)).unwrap()[0] != 0, reached, "SQLite's mark");
    db.execute_batch("ROLLBACK").unwrap();
}

#[cfg(test)]
mod reuse_tests {
    use super::*;
    use crate::sqlite::inbox::InboxMessage;

    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "messenger-reader-reuse-{name}-{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir(&dir).unwrap();
            Self(dir)
        }
        fn db(&self) -> PathBuf {
            self.0.join("inbox.sqlite")
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn seed(path: &Path, account: &str, tag: &str, count: usize) -> InboxStore {
        let mut store = InboxStore::open(path, account).unwrap();
        add(&mut store, account, tag, 0, count);
        store
    }

    fn add(store: &mut InboxStore, account: &str, tag: &str, from: usize, count: usize) {
        let messages = (from..from + count)
            .map(|k| InboxMessage {
                id: format!("{tag}-{k}"),
                thread_id: "chat".into(),
                sender_id: if k % 2 == 0 {
                    "friend".into()
                } else {
                    account.into()
                },
                body: format!("{tag} message {k}"),
                timestamp_ms: if tag == "a" { 1_000 } else { 100_000 } + k as u64,
            })
            .collect();
        let expected_checkpoint = store.checkpoint().unwrap();
        store
            .apply_batch(&crate::sqlite::inbox::InboxBatch {
                account: account.into(),
                expected_checkpoint,
                next_checkpoint: format!("{tag}-{from}"),
                messages,
            })
            .unwrap();
    }

    /// Everything a person reads, or the error code.
    type Seen = Result<(InboxPage, InboxPage, ThreadMetaPage), &'static str>;

    fn seen(reader: &mut InboxReader, path: &Path, account: &str) -> Seen {
        let all = (|| {
            Ok((
                reader.threads_page(path, account, None, 20)?,
                reader.history_page(path, account, "chat", None, 20)?,
                reader.thread_metas_page(path, account, None, 20)?,
            ))
        })();
        all.map_err(|e: StorageError| e.code())
    }

    /// The reused reader must answer exactly like a reader that has nothing cached.
    fn assert_fresh_agrees(reader: &mut InboxReader, path: &Path, account: &str) -> Seen {
        let reused = seen(reader, path, account);
        let fresh = seen(&mut InboxReader::default(), path, account);
        assert_eq!(reused, fresh);
        reused
    }

    #[test]
    fn a_reused_connection_is_opened_once_and_agrees_with_fresh_reads() {
        let dir = Dir::new("agree");
        let _store = seed(&dir.db(), "owner", "a", 30);
        let mut reader = InboxReader::default();
        OPENS.set(0);
        let first = assert_fresh_agrees(&mut reader, &dir.db(), "owner");
        let (heads, history, _) = first.unwrap();
        assert_eq!(history.messages.len(), 20);
        assert!(!heads.messages.is_empty());
        let watching = reader.validated.is_some();
        #[cfg(all(
            target_os = "linux",
            any(target_arch = "x86_64", target_arch = "aarch64")
        ))]
        assert!(watching);
        OPENS.set(0);
        for _ in 0..8 {
            assert_eq!(
                reader
                    .history_page(&dir.db(), "owner", "chat", None, 20)
                    .unwrap(),
                history
            );
            assert_eq!(
                reader.threads_page(&dir.db(), "owner", None, 20).unwrap(),
                heads
            );
        }
        // Without a watch nothing is held, so every read still opens its own connection.
        assert_eq!(OPENS.get(), if watching { 0 } else { 16 });
        assert_eq!(reader.validated.is_some(), watching);
    }

    #[test]
    fn a_reused_connection_sees_every_commit_of_a_separate_writer() {
        let dir = Dir::new("writer");
        let mut writer = seed(&dir.db(), "owner", "a", 3);
        let mut reader = InboxReader::default();
        assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        for round in 0..5 {
            OPENS.set(0);
            add(&mut writer, "owner", "b", round * 2, 2);
            let (_, history, _) = assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
            assert_eq!(history.messages[0].id, format!("b-{}", round * 2 + 1));
            assert_eq!(history.messages.len(), 3 + (round + 1) * 2);
            // A write ends the old watch, so the change is read on a new connection.
            if reader.validated.is_some() {
                assert!(OPENS.get() >= 1);
            }
            // The next unchanged reads reuse it again.
            OPENS.set(0);
            assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
            assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        }
    }

    #[test]
    fn a_write_cut_short_is_undone_and_the_inbox_read() {
        let dir = Dir::new("killed");
        drop(seed(&dir.db(), "owner", "a", 3));
        for reached in [true, false] {
            let left = dir.0.join(format!("left-{reached}.sqlite"));
            killed_mid_write(&dir.db(), &left, "DELETE FROM inbox_messages", reached);
            let start = Instant::now();
            let page = InboxReader::default().threads_page(&left, "owner", None, 5).unwrap();
            assert!(!page.messages.is_empty(), "what was saved before is there");
            assert!(start.elapsed() < Duration::from_millis(700), "without waiting for a writer that is gone");
            assert!(!dir.0.join(format!("left-{reached}.sqlite-journal")).exists());
            assert!(InboxStore::open_existing(&left, "owner").is_ok());
        }
    }

    #[test]
    fn a_write_still_under_way_is_left_alone() {
        let dir = Dir::new("writing");
        drop(seed(&dir.db(), "owner", "a", 3));
        let db = Connection::open(dir.db()).unwrap();
        db.execute_batch("BEGIN IMMEDIATE; DELETE FROM inbox_messages").unwrap();
        assert!(dir.0.join("inbox.sqlite-journal").exists());
        let path = dir.db();
        let reading = std::thread::spawn(move || InboxReader::default().threads_page(&path, "owner", None, 5).map(|p| p.messages.len()));
        std::thread::sleep(Duration::from_millis(300));
        db.execute_batch("COMMIT").unwrap();
        assert_eq!(reading.join().unwrap().unwrap(), 0, "it is waited for, and what it wrote is read");
    }

    #[test]
    fn an_unknown_journal_or_wal_file_still_blocks_a_reused_connection() {
        let dir = Dir::new("journal");
        let _store = seed(&dir.db(), "owner", "a", 3);
        let mut reader = InboxReader::default();
        assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        for name in [
            "inbox.sqlite-journal",
            "inbox.sqlite-wal",
            "inbox.sqlite-shm",
        ] {
            let side = dir.0.join(name);
            fs::write(&side, b"preserve").unwrap();
            let blocked = assert_fresh_agrees(&mut reader, &dir.db(), "owner");
            assert_eq!(blocked.unwrap_err(), "storage_recovery_required");
            assert_eq!(fs::read(&side).unwrap(), b"preserve");
            fs::remove_file(&side).unwrap();
            assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_replaced_at_the_same_path_is_read_as_the_fresh_path_reads_it() {
        let dir = Dir::new("replaced");
        let store = seed(&dir.db(), "owner", "old", 5);
        let mut reader = InboxReader::default();
        let (_, before, _) = assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        assert_eq!(before.messages.len(), 5);
        drop(store);
        // Another inbox of the same account, renamed over the first.
        let other_path = dir.0.join("other.sqlite");
        drop(seed(&other_path, "owner", "new", 9));
        fs::rename(&other_path, dir.db()).unwrap();
        let (_, after, _) = assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        assert_eq!(after.messages.len(), 9);
        assert!(after.messages[0].id.starts_with("new-"));
        // Another account's inbox is refused exactly as a fresh reader refuses it.
        let stranger = dir.0.join("stranger.sqlite");
        drop(seed(&stranger, "stranger", "x", 2));
        fs::rename(&stranger, dir.db()).unwrap();
        let refused = assert_fresh_agrees(&mut reader, &dir.db(), "owner");
        assert_eq!(refused.unwrap_err(), "owner_mismatch");
        assert!(reader.validated.is_none());
        // A deleted file is an error, then a new one is read.
        fs::remove_file(dir.db()).unwrap();
        assert!(seen(&mut reader, &dir.db(), "owner").is_err());
        drop(seed(&dir.db(), "owner", "again", 4));
        let (_, last, _) = assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        assert_eq!(last.messages.len(), 4);
    }

    #[test]
    fn another_account_is_refused_on_a_reused_connection() {
        let dir = Dir::new("account");
        let _store = seed(&dir.db(), "owner", "a", 3);
        let mut reader = InboxReader::default();
        assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        let wrong = assert_fresh_agrees(&mut reader, &dir.db(), "someone");
        assert_eq!(wrong.unwrap_err(), "owner_mismatch");
        assert!(reader.validated.is_none());
        assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
    }

    #[test]
    fn a_schema_change_is_seen_on_the_next_read() {
        let dir = Dir::new("schema");
        let _store = seed(&dir.db(), "owner", "a", 4);
        let mut reader = InboxReader::default();
        assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        let schema = |db: &Connection| -> i64 {
            db.pragma_query_value(None, "schema_version", |r| r.get(0))
                .unwrap()
        };
        let raw = Connection::open(dir.db()).unwrap();
        let version = schema(&raw);
        // A table the reader's queries use is dropped: the reused statements must be rebuilt.
        raw.execute_batch("DROP TABLE inbox_message_state").unwrap();
        assert_ne!(schema(&raw), version);
        let changed = assert_fresh_agrees(&mut reader, &dir.db(), "owner");
        assert!(changed.is_ok());
        // An unsupported thread table definition is refused, as a fresh reader refuses it.
        raw.execute_batch("DROP TABLE inbox_threads; CREATE TABLE inbox_threads(thread_id TEXT)")
            .unwrap();
        let refused = assert_fresh_agrees(&mut reader, &dir.db(), "owner");
        assert_eq!(refused.unwrap_err(), "schema_unsupported");
        // A renamed message table is refused as well.
        raw.execute_batch("ALTER TABLE inbox_messages RENAME TO moved_messages")
            .unwrap();
        let refused = assert_fresh_agrees(&mut reader, &dir.db(), "owner");
        assert!(refused.is_err());
    }

    #[test]
    fn corruption_is_found_even_when_a_connection_was_held() {
        let dir = Dir::new("corrupt");
        let mut store = seed(&dir.db(), "owner", "a", 200);
        add(&mut store, "owner", "b", 0, 200);
        drop(store);
        let mut reader = InboxReader::default();
        assert_fresh_agrees(&mut reader, &dir.db(), "owner").unwrap();
        // A raw in-place write after the header: same size, same change counter.
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut file = fs::OpenOptions::new().write(true).open(dir.db()).unwrap();
            file.seek(SeekFrom::Start(100)).unwrap();
            file.write_all(&[0xFF; 100]).unwrap();
        }
        let found = assert_fresh_agrees(&mut reader, &dir.db(), "owner");
        assert!(found.is_err());
        assert!(reader.validated.is_none());
    }
}
