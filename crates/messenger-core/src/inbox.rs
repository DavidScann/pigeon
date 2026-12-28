//! Offline application boundary for already-normalized received messages.
//!
//! This is Pigeon's own storage policy, not a Messenger wire
//! reducer. IDs and checkpoints are opaque UTF-8 strings: they convey neither
//! authentication nor numeric ordering. A pristine store can instead opt into
//! signed per-record progress with a caller-supplied baseline. These modes are
//! mutually exclusive. This module performs no network or demo-store mapping.

use super::StorageError;
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{collections::HashSet, fmt::Write, fs, path::Path, time::Duration};

#[path = "inbox_local.rs"]
mod local;

#[path = "inbox_activity.rs"]
mod activity;
pub use activity::{ActivityChange, ActivityPage, ConversationPage, ActivityResult, LocalActivity, LocalReaction, ReadState};

#[path = "inbox_compose.rs"]
mod compose;
pub use compose::{ComposeAction, ComposePreview, ComposeSnapshot, PendingText, ReplyTarget, SavedDraft, ThreadPage};

#[path = "inbox_reader.rs"]
mod reader;
pub use reader::{InboxReader, ThreadPreview, ThreadSummary, ThreadSummaryPage};

#[path = "inbox_match.rs"]
mod matching;
#[path = "inbox_search.rs"]
mod search;

#[path = "inbox_gallery.rs"]
mod gallery;
pub use gallery::{GALLERY_CHECK_MAX, GALLERY_PAGE_MAX, GalleryItem, GalleryPage, GalleryTab, has_web_address};

#[path = "inbox_state.rs"]
mod state;
pub use state::{
    ChangeOutcome, InboxChange, MAX_CHANGES, MAX_DETAIL_LOOKUPS, MAX_EMOJI_BYTES, MessageDetail, MessageKind, ReactionCount, ReplyLink, ThreadReaction, PlainEdit,
};

#[path = "inbox_withdrawals.rs"]
mod withdrawals;

#[path = "inbox_removals.rs"]
mod removals;
pub use removals::PlainRemoval;

#[path = "inbox_sealed.rs"]
mod sealed;
pub use sealed::{SealedChat, SealedDeletion, SealedName};

#[path = "inbox_people.rs"]
mod people;
pub use people::{MAX_SHARED_GROUPS, MAX_SUGGESTED, Person, SuggestedPerson};

#[path = "inbox_stickers.rs"]
mod stickers;
pub use stickers::StickerRef;

#[path = "inbox_media.rs"]
mod media;
pub use media::{MediaOutcome, PlainMedia};

#[path = "inbox_reactions.rs"]
mod reactions;
pub use reactions::{ReactionCounts, ReactionPerson, MAX_REACTION_FILTERS, REACTION_PAGE};

#[path = "inbox_manage.rs"]
mod manage;
pub use manage::{ChatInfo, ChatMember, MAX_LISTED_MEMBERS, MAX_MUTE_UPDATES, muted_at};

#[path = "inbox_blocks.rs"]
mod blocks;
pub use blocks::{MAX_BLOCK_UPDATES, MAX_LISTED_BLOCKED};

#[path = "inbox_restrictions.rs"]
mod restrictions;
pub use restrictions::{MAX_LISTED_RESTRICTED, RestrictedPerson};

#[path = "inbox_directory.rs"]
mod directory;
pub use directory::{CallTarget, ContactName, MAX_ADOPTED_KEYS, MAX_DIRECTORY_UPDATES, MAX_NAME_LOOKUPS, ParticipantChange, ThreadPeer, ThreadRoute};

#[path = "inbox_pictures.rs"]
mod pictures;
pub use pictures::{MAX_PICTURE_ROWS, MAX_PICTURE_UPDATES, MAX_PICTURE_URL_BYTES, PictureOwner, PictureUpdate, StoredPictures};

#[path = "inbox_folders.rs"]
mod folders;
pub use folders::{ThreadFolder, ThreadList};

#[path = "inbox_admins.rs"]
mod admins;
#[path = "inbox_chat_facts.rs"]
mod chat_facts;
pub use chat_facts::{FactUpdate, MAX_FACT_UPDATES};
pub use admins::{AdminUpdate, MAX_ADMIN_UPDATES};
#[path = "inbox_marks.rs"]
mod marks;
#[path = "inbox_pinned_chats.rs"]
mod pinned_chats;
#[path = "inbox_receipts_off.rs"]
mod receipts_off;
#[path = "inbox_reaction_news.rs"]
mod reaction_news;
pub use reaction_news::{MAX_REACTION_NEWS, ReactionNotice, ReactionSnapshot};

#[path = "inbox_receipts.rs"]
mod receipts;
pub use receipts::{GroupRead, Receipt, SeenReader, VisibleHead};

#[path = "inbox_history.rs"]
mod history;
pub use history::{HistoryEdges, HistorySpan, MAX_HISTORY_SPANS, OlderHistory};

#[path = "inbox_search_hits.rs"]
mod search_hits;
pub use search_hits::{MAX_SEARCH_HITS, SearchHit};

#[path = "inbox_quick_emoji.rs"]
mod quick_emoji;
pub use quick_emoji::valid_quick_emoji;

#[path = "inbox_themes.rs"]
mod themes;
#[path = "inbox_theme_choices.rs"]
mod theme_choices;
pub use theme_choices::MAX_THEME_CHOICES;
#[path = "inbox_nicknames.rs"]
mod nicknames;
#[path = "inbox_expiry.rs"]
mod expiry;
pub use expiry::{ChatTimer, Ephemeral, ExpiryPeek, MAX_LIFETIME_SECS, MessageTimer, SEEN_ONCE_SECS};
#[path = "inbox_events.rs"]
mod events;
#[path = "inbox_mentions.rs"]
mod mentions;
pub use mentions::{MAX_MENTION_UPDATES, MAX_MENTIONS, MentionSpan, MessageMentions};
#[path = "inbox_hot_emoji.rs"]
mod hot_emoji;
pub use hot_emoji::{HotEmoji, MAX_HOT_EMOJI_BYTES, MAX_HOT_EMOJI_SIZE, MAX_HOT_EMOJI_UPDATES};
#[path = "inbox_extras.rs"]
mod extras;
pub use extras::{EarlierUpdate, MAX_EXTRAS, ReplyExtra, SetPlace};
#[path = "inbox_cards.rs"]
mod cards;
pub use cards::{MAX_CARDS_PER_MESSAGE, MessageCard, PlainCard};
pub use events::MAX_EVENTS;
#[path = "inbox_polls.rs"]
mod polls;
pub use polls::{MAX_POLL_OPTIONS, MAX_POLL_ROWS, MAX_POLL_TEXT_BYTES, Poll, PollChange, PollChoice, PollSelection, PollUpdate};
#[path = "inbox_pins.rs"]
mod pins;
#[path = "inbox_autosave.rs"]
mod autosave;

#[path = "inbox_readable.rs"]
mod readable;
pub use readable::{EarlierText, MAX_CONTACT_DETAILS, MAX_EARLIER_PER_MESSAGE, Readable, StoredContact, StoredPlace,
    StoredPoll};
#[path = "inbox_sealed_votes.rs"]
mod sealed_votes;
pub use sealed_votes::{HeldVote, MAX_HELD_PER_VOTER, MAX_HELD_VOTES, SealedPoll};
#[path = "inbox_first_names.rs"]
mod first_names;
#[path = "inbox_usernames.rs"]
mod usernames;
pub use usernames::MAX_USERNAME_BYTES;
pub use pins::{MAX_PIN_UPDATES, MAX_PINS_PER_CHAT, Pin, PinUpdate, PinnedMessage, is_sealed_pin_id};
pub use themes::{MAX_THEME_ROWS, MAX_THEME_UPDATES, ThemeUpdate};

#[path = "inbox_notify.rs"]
mod notify;
pub use notify::{AfterMessage, AfterRow, IncomingNotice, MAX_INCOMING, MAX_POSTED, NoticeSnapshot};

const APPLICATION_ID: i64 = 0x4d47494e;
const VERSION: i64 = 1;
const SEQUENCE_VERSION: i64 = 2;
const INBOX_SCHEMA: &str = "CREATE TABLE inbox_meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),account TEXT NOT NULL,checkpoint TEXT,revision INTEGER NOT NULL CHECK(revision>=0),last_expected TEXT,last_ids TEXT NOT NULL) STRICT;
CREATE TABLE inbox_messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,sender_id TEXT NOT NULL,body TEXT NOT NULL,timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0)) STRICT;
CREATE TABLE inbox_checkpoints(cursor TEXT PRIMARY KEY) STRICT;
CREATE INDEX inbox_thread_messages ON inbox_messages(thread_id,timestamp_ms,id);";
const SEQUENCE_SCHEMA: &str = "CREATE TABLE inbox_sequence(singleton INTEGER PRIMARY KEY CHECK(singleton=1),last_applied INTEGER NOT NULL) STRICT";
const THREADS_TABLE: &str = "CREATE TABLE inbox_threads(thread_id TEXT PRIMARY KEY,name TEXT,kind INTEGER NOT NULL,encrypted INTEGER NOT NULL CHECK(encrypted IN (0,1)),last_activity_ms INTEGER NOT NULL CHECK(last_activity_ms>=0),unread_count INTEGER CHECK(unread_count IS NULL OR unread_count>=0),updated_at_revision INTEGER) STRICT";
const THREADS_INDEX: &str = "CREATE INDEX inbox_thread_activity ON inbox_threads(last_activity_ms,thread_id)";
const MAX_THREAD_UPSERTS: usize = 1_000;
/// Longest thread or contact name stored, in bytes.
pub const MAX_NAME_BYTES: usize = 512;
const MAX_BATCH_MESSAGES: usize = 1_000;
const MAX_BATCH_BYTES: usize = 2 * 1024 * 1024;
const MAX_BODY_BYTES: usize = 64 * 1024;
const MAX_CURSOR_BYTES: usize = 4_096;
const MAX_ID_BYTES: usize = 512;
const MAX_QUERY_BYTES: usize = 512;

/// A decoded message. No server delivery/status semantics are implied. Its ID, thread, sender and
/// time never change; only its text can, by an edit or an unsend (see [`InboxChange`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboxMessage {
    pub id: String,
    pub thread_id: String,
    pub sender_id: String,
    pub body: String,
    pub timestamp_ms: u64,
}

/// Newest first, with ties broken by descending opaque message ID. Cursors
/// are valid only for this account and query while the boundary row survives.
#[derive(Debug, PartialEq, Eq)]
pub struct InboxPage {
    pub messages: Vec<InboxMessage>,
    /// Continue toward older results, appending to the current list.
    pub next_cursor: Option<String>,
    /// Continue toward newer messages from an exact match, prepending each page.
    pub newer_cursor: Option<String>,
}

/// Durable remote conversation metadata. `kind` is the raw server thread type.
/// Activity is monotonic: an older update cannot move it backwards.
#[derive(Clone, Debug, PartialEq)]
pub struct ThreadMeta {
    pub thread_id: String,
    pub name: Option<String>,
    pub kind: i64,
    pub encrypted: bool,
    pub last_activity_ms: u64,
    pub unread_count: Option<u32>,
    /// Whether any message of this thread is stored. Only the reader that lists threads with their
    /// messages sets it; it is never written, and writers should leave it `false`.
    pub has_messages: bool,
}

/// Newest activity first, with ties broken by descending ID. Cursors are valid
/// only for this account and thread metadata; they are keyset boundaries, so
/// later upserts may move rows between pages.
#[derive(Debug, PartialEq)]
pub struct ThreadMetaPage {
    pub threads: Vec<ThreadMeta>,
    pub next_cursor: Option<String>,
}

#[derive(serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct ThreadMetaScope {
    thread_meta: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    chat_query_hex: Option<String>,
    /// Absent for the main list. A cursor of one list is refused by another.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<i64>,
    /// The unread chats of the main list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    unread: bool,
    /// The page ended among the pinned chats, which come first; `time` is then when the last
    /// one was pinned. Otherwise it is that chat's newest activity, as everywhere.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pinned: bool,
}

/// Which received rows to include in a local activity projection.
#[derive(Clone, Copy, Debug)]
pub enum PageRequest<'a> {
    Threads,
    History(&'a str),
    FromMessage { thread: &'a str, id: &'a str },
    Newer(&'a str),
    Search(&'a str),
    ThreadSearch { thread: &'a str, query: &'a str },
}

// Existing cursors use null for the thread list and a string for history.
// Distinct object keys separate search and newer history from both.
#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
enum CursorScope {
    Threads,
    History(String),
    Search { query_hex: String },
    // The globally unique, immutable anchor already identifies the thread.
    // The read also checks its exact thread before accepting a continuation.
    ThreadSearch { within_query_hex: String },
    Newer { newer_thread: String },
}

impl PageRequest<'_> {
    fn scope(&self) -> Result<CursorScope, StorageError> {
        match *self {
            Self::Threads => Ok(CursorScope::Threads),
            Self::History(thread) | Self::FromMessage { thread, .. } => {
                valid_id(thread)?;
                Ok(CursorScope::History(thread.to_owned()))
            }
            Self::Newer(thread) => {
                valid_id(thread)?;
                Ok(CursorScope::Newer { newer_thread: thread.to_owned() })
            }
            Self::Search(query) | Self::ThreadSearch { query, .. } => {
                if query.len() > MAX_QUERY_BYTES || query.trim().is_empty() {
                    return Err(error("input_invalid", "Invalid inbox search query"));
                }
                // JSON escaping a control byte can take six bytes. Hex bounds
                // this field to 1024 bytes even with two maximally escaped IDs.
                let mut query_hex = String::with_capacity(query.len() * 2);
                for byte in query.bytes() {
                    write!(query_hex, "{byte:02x}").expect("writing to a String is infallible");
                }
                if let Self::ThreadSearch { thread, .. } = self {
                    valid_id(thread)?;
                    Ok(CursorScope::ThreadSearch { within_query_hex: query_hex })
                } else {
                    Ok(CursorScope::Search { query_hex })
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct InboxBatch {
    pub account: String,
    pub expected_checkpoint: Option<String>,
    pub next_checkpoint: String,
    pub messages: Vec<InboxMessage>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum BatchDisposition { Applied, AlreadyApplied }

#[derive(Debug, PartialEq, Eq)]
pub struct BatchCommit {
    pub disposition: BatchDisposition,
    pub revision: u64,
    pub inserted: usize,
    pub checkpoint: String,
}

/// A caller-normalized record. Only a no-op can span multiple positions.
pub enum InboxRecord<'a> {
    Text(&'a InboxMessage),
    NoOp { count: Option<i32> },
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecordDisposition {
    AlreadyProcessed,
    Gap { expected: i64, received: i64 },
    Applied { last_applied: i64, inserted: bool },
}

/// A distinct database owned by exactly one account. Account identity is a
/// partition supplied by the caller, not proof of authentication/authorization.
pub struct InboxStore { connection: Connection, account: String }

impl InboxStore {
    /// Creates only an absent file. Invalid existing databases are preserved.
    /// A failed first initialization can leave a refused, empty/incomplete file;
    /// callers must preserve it for recovery rather than silently reseeding.
    pub fn open(path: &Path, account: &str) -> Result<Self, StorageError> {
        Self::open_writer(path, account, true)
    }

    /// Reopen an existing inbox for writes in its current storage mode.
    /// Never create a file or initialize a schema or sequence baseline.
    /// Refuse recovery sidecars before SQLite can replay or remove them.
    /// This can temporarily refuse an open while another writer journals.
    pub fn open_existing(path: &Path, account: &str) -> Result<Self, StorageError> {
        Self::open_writer(path, account, false)
    }

    fn open_writer(path: &Path, account: &str, allow_create: bool) -> Result<Self, StorageError> {
        valid_id(account)?;
        let created = match fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_file() => false,
            Ok(_) => return Err(error("input_invalid", "Inbox database must be a regular file")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                for suffix in ["-journal", "-wal", "-shm"] {
                    let mut sidecar = path.as_os_str().to_os_string();
                    sidecar.push(suffix);
                    if fs::symlink_metadata(Path::new(&sidecar)).is_ok() {
                        return Err(error("storage_recovery_required", "Inbox journal exists without its database"));
                    }
                }
                if !allow_create { return Err(e.into()); }
                // Exclusive reservation avoids CREATE opening an unrelated race winner.
                fs::OpenOptions::new().write(true).create_new(true).open(path)?.sync_all()?;
                true
            }
            Err(e) => return Err(e.into()),
        };
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let mut connection = if allow_create {
            Connection::open_with_flags(path, flags)?
        } else {
            let existing = existing_path(path)?;
            Connection::open_with_flags(existing, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)?
        };
        // SQLite can silently fall back to a read-only handle for READ_WRITE.
        if !allow_create && connection.is_readonly(rusqlite::MAIN_DB)? {
            return Err(error("storage_error", "Inbox database is read-only"));
        }
        connection.busy_timeout(Duration::from_secs(2))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        if created {
            connection.pragma_update(None, "journal_mode", "DELETE")?;
            connection.pragma_update(None, "synchronous", "FULL")?;
            let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(INBOX_SCHEMA)?;
            tx.execute_batch(THREADS_TABLE)?;
            tx.execute_batch(THREADS_INDEX)?;
            directory::migrate(&tx)?;
            pictures::migrate(&tx)?;
            themes::migrate(&tx)?;
            theme_choices::migrate(&tx)?;
            quick_emoji::migrate(&tx)?;
            state::migrate(&tx)?;
            withdrawals::migrate(&tx)?;
            removals::migrate(&tx)?;
            receipts::migrate(&tx)?;
            history::migrate(&tx)?;
            folders::migrate(&tx)?;
            manage::migrate(&tx)?;
            blocks::migrate(&tx)?;
            restrictions::migrate(&tx)?;
            nicknames::migrate(&tx)?;
            events::migrate(&tx)?;
            mentions::migrate(&tx)?;
            expiry::migrate(&tx)?;
            polls::migrate(&tx)?;
            cards::migrate(&tx)?;
            hot_emoji::migrate(&tx)?;
            pins::migrate(&tx)?;
            marks::migrate(&tx)?;
            admins::migrate(&tx)?;
            chat_facts::migrate(&tx)?;
            receipts_off::migrate(&tx)?;
            reaction_news::migrate(&tx)?;
            readable::migrate(&tx)?;
            extras::migrate(&tx)?;
            sealed_votes::migrate(&tx)?;
            usernames::migrate(&tx)?;
            first_names::migrate(&tx)?;
            pinned_chats::migrate(&tx)?;
            tx.execute("INSERT INTO inbox_meta VALUES(1,?1,NULL,0,NULL,'[]')", [account])?;
            tx.pragma_update(None, "application_id", APPLICATION_ID)?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.commit()?;
            // SQLite synchronizes committed contents; also persist the new name.
            let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            fs::File::open(parent)?.sync_all()?;
        }
        connection.pragma_update(None, "synchronous", "FULL")?;
        // One that cannot be told apart is scanned, and refused for what the checks find.
        let scan = reader::WriterScan::of(path, &connection).ok();
        let mut store = Self::checked(connection, account, scan.as_ref().is_none_or(|scan| scan.needed))?;
        if let Some(scan) = scan { scan.passed(); }
        // Only a validated, owned store may be migrated.
        store.migrate_threads()?;
        // Whatever came due while nothing was running goes before anything is read.
        store.sweep_expired(account, expiry::now_ms())?;
        if !allow_create {
            // Batch receipts are required even when no checkpoint exists yet.
            store.connection.prepare("SELECT checkpoint,last_expected,last_ids FROM inbox_meta LIMIT 0")?;
            store.connection.prepare("SELECT cursor FROM inbox_checkpoints LIMIT 0")?;
        }
        Ok(store)
    }

    /// Open an existing inbox in either storage mode without creating or
    /// migrating it. SQLite itself enforces the read-only access mode. A
    /// rollback journal, even from an active writer, can temporarily block it.
    pub fn open_read_only(path: &Path, account: &str) -> Result<Self, StorageError> {
        valid_id(account)?;
        Self::checked(reader::open_read_only(path)?, account, true)
    }

    fn checked(connection: Connection, account: &str, check_integrity: bool) -> Result<Self, StorageError> {
        Self::validate(&connection, account, check_integrity)?;
        let store = Self { connection, account: account.to_owned() };
        store.sequence_progress(account)?;
        Ok(store)
    }

    fn validate(connection: &Connection, account: &str, check_integrity: bool) -> Result<(), StorageError> {
        let app: i64 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let journal: String = connection.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        if app != APPLICATION_ID || journal != "delete" {
            return Err(error("schema_unsupported", "Unsupported inbox database schema"));
        }
        if check_integrity {
            #[cfg(test)]
            reader::INTEGRITY_SCANS.set(reader::INTEGRITY_SCANS.get() + 1);
            let check: String = connection.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
            if check != "ok" { return Err(error("storage_corrupt", "Inbox integrity check failed")); }
        }
        let (stored, revision): (String, i64) = connection.query_row("SELECT account,revision FROM inbox_meta WHERE singleton=1", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if stored != account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if revision < 0 { return Err(error("storage_corrupt", "Invalid inbox revision")); }
        connection.prepare("SELECT rowid,id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages LIMIT 0")?;
        Ok(())
    }

    /// Additive migration: stores of either version gain the tables without a
    /// version bump, because every version check ignores unknown tables.
    fn migrate_threads(&mut self) -> Result<(), StorageError> {
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if threads_schema(&tx)?.is_none() {
            tx.execute_batch(THREADS_TABLE)?;
            tx.execute_batch(THREADS_INDEX)?;
        }
        directory::migrate(&tx)?;
        pictures::migrate(&tx)?;
        themes::migrate(&tx)?;
        theme_choices::migrate(&tx)?;
        quick_emoji::migrate(&tx)?;
        state::migrate(&tx)?;
        withdrawals::migrate(&tx)?;
        removals::migrate(&tx)?;
        receipts::migrate(&tx)?;
        history::migrate(&tx)?;
        folders::migrate(&tx)?;
        manage::migrate(&tx)?;
        blocks::migrate(&tx)?;
        restrictions::migrate(&tx)?;
        nicknames::migrate(&tx)?;
        events::migrate(&tx)?;
        mentions::migrate(&tx)?;
        expiry::migrate(&tx)?;
        polls::migrate(&tx)?;
        cards::migrate(&tx)?;
        hot_emoji::migrate(&tx)?;
        pins::migrate(&tx)?;
        marks::migrate(&tx)?;
        admins::migrate(&tx)?;
        chat_facts::migrate(&tx)?;
        receipts_off::migrate(&tx)?;
        reaction_news::migrate(&tx)?;
        readable::migrate(&tx)?;
        extras::migrate(&tx)?;
        sealed_votes::migrate(&tx)?;
        usernames::migrate(&tx)?;
        first_names::migrate(&tx)?;
        pinned_chats::migrate(&tx)?;
        tx.commit()?;
        Ok(())
    }

    /// Insert or merge remote thread metadata in one immediate transaction.
    /// Activity never moves backwards. An older update keeps the newer row's
    /// fields but may fill a missing name; a missing name never erases one.
    /// Returns how many rows were inserted or changed.
    pub fn upsert_threads(&mut self, account: &str, threads: &[ThreadMeta]) -> Result<usize, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        if threads.len() > MAX_THREAD_UPSERTS { return Err(error("input_invalid", "Too many inbox thread updates")); }
        for t in threads { validate_thread(t)?; }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        read_progress(&tx, account)?;
        if threads_schema(&tx)?.is_none() { return Err(error("schema_unsupported", "Inbox thread metadata is unavailable")); }
        let revision: i64 = tx.query_row("SELECT revision FROM inbox_meta WHERE singleton=1", [], |r| r.get(0))?;
        let mut changed = 0;
        if !removals::clears(&tx)? { return Err(error("schema_unsupported", "Missing chat clear state")); }
        for update in threads {
            let stored = read_thread(&tx, &update.thread_id)?;
            if stored.is_none() && !update.encrypted
                && removals::stale(&tx, &update.thread_id, update.last_activity_ms as i64)? { continue; }
            let merged = match stored.clone() {
                None => update.clone(),
                Some(old) if update.last_activity_ms >= old.last_activity_ms => ThreadMeta {
                    name: update.name.clone().or_else(|| old.name.clone()),
                    ..update.clone()
                },
                Some(old) => ThreadMeta { name: old.name.clone().or_else(|| update.name.clone()), ..old },
            };
            // Derived on read; a writer's value is ignored.
            let mut merged = ThreadMeta { has_messages: false, ..merged };
            // A delayed plain row must never downgrade a thread after an
            // encryption cutover, even with a newer activity timestamp.
            if let Some(old) = &stored {
                if old.encrypted && !update.encrypted {
                    merged.encrypted = true;
                    merged.kind = old.kind;
                } else if update.encrypted && (!old.encrypted || old.kind == 0 || update.kind == 0) {
                    merged.encrypted = true;
                    merged.kind = if update.kind==0 && old.encrypted { old.kind } else { update.kind };
                }
            }
            if merged.unread_count.is_some_and(|n| n>0) && receipts::covered(&tx,&merged.thread_id,merged.last_activity_ms)? {
                merged.unread_count = Some(0);
            }
            if stored.as_ref() == Some(&merged) { continue; }
            tx.execute(
                "INSERT INTO inbox_threads(thread_id,name,kind,encrypted,last_activity_ms,unread_count,updated_at_revision) VALUES(?1,?2,?3,?4,?5,?6,?7)
                 ON CONFLICT(thread_id) DO UPDATE SET name=?2,kind=?3,encrypted=?4,last_activity_ms=?5,unread_count=?6,updated_at_revision=?7",
                params![merged.thread_id, merged.name, merged.kind, merged.encrypted, merged.last_activity_ms as i64, merged.unread_count, revision],
            )?;
            changed += 1;
        }
        tx.commit()?;
        Ok(changed)
    }

    /// None for an unknown thread, and for any thread on a store that has not
    /// yet been migrated (read-only open of an older store).
    pub fn thread_meta(&self, id: &str) -> Result<Option<ThreadMeta>, StorageError> {
        valid_id(id)?;
        let tx = self.connection.unchecked_transaction()?;
        let found = if threads_schema(&tx)?.is_some() { read_thread(&tx, id)? } else { None };
        tx.commit()?;
        Ok(found)
    }

    /// Page the main list's thread metadata, newest activity first, then descending ID.
    pub fn thread_metas(&self, account: &str, cursor: Option<&str>, limit: usize) -> Result<ThreadMetaPage, StorageError> {
        self.thread_metas_in_list(account, ThreadList::Chats, cursor, limit)
    }

    /// Page one list's thread metadata in the same order.
    pub fn thread_metas_in_list(&self, account: &str, list: ThreadList, cursor: Option<&str>, limit: usize)
        -> Result<ThreadMetaPage, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.unchecked_transaction()?;
        let page = Self::thread_metas_in_transaction(&tx, account, list, cursor, limit, false)?;
        tx.commit()?;
        Ok(page)
    }

    /// With `with_messages`, a thread's activity is the newer of its saved metadata and its newest
    /// stored message, and a thread that has messages but no metadata row is listed (unnamed,
    /// not encrypted). Live pushes save messages without touching the thread row.
    pub(crate) fn thread_metas_in_transaction(
        tx: &rusqlite::Transaction<'_>, account: &str, list: ThreadList, cursor: Option<&str>, limit: usize,
        with_messages: bool,
    ) -> Result<ThreadMetaPage, StorageError> {
        let mut threads = Vec::new();
        let next_cursor = Self::visit_thread_metas(
            tx, account, list, cursor, limit, with_messages, None, false,
            |thread| { threads.push(thread); Ok(true) },
        )?;
        Ok(ThreadMetaPage { threads, next_cursor })
    }

    /// Scan the activity order once. The callback keeps a matching row and
    /// returns true. Only matched rows count against the page limit.
    #[allow(clippy::too_many_arguments)]
    fn visit_thread_metas(
        tx: &rusqlite::Transaction<'_>, account: &str, list: ThreadList, cursor: Option<&str>, limit: usize,
        with_messages: bool, filter: Option<&str>, pins_first: bool,
        mut visit: impl FnMut(ThreadMeta) -> Result<bool,StorageError>,
    ) -> Result<Option<String>, StorageError> {
        if !(1..=100).contains(&limit) { return Err(error("input_invalid", "Invalid inbox page size")); }
        let chat_query_hex = match filter {
            Some(query) => {
                let CursorScope::Search { query_hex } = PageRequest::Search(query).scope()? else { unreachable!() };
                Some(query_hex)
            }
            None => None,
        };
        let mut expected = ThreadMetaScope { thread_meta: true, chat_query_hex,
            folder: list.folder().and_then(ThreadFolder::code), unread: list == ThreadList::Unread, pinned: false };
        let invalid = || error("input_invalid", "Invalid inbox page cursor");
        // Set when the cursor stopped among the pinned chats.
        let mut among_pins = false;
        let after = match cursor {
            None => None,
            Some(token) => {
                if token.len() > MAX_CURSOR_BYTES { return Err(invalid()); }
                let (owner, mut scope, time, id): (String, ThreadMetaScope, i64, String) = serde_json::from_str(token).map_err(|_| invalid())?;
                among_pins = std::mem::take(&mut scope.pinned);
                if owner != account || scope != expected || time < 0 { return Err(invalid()); }
                valid_id(&id)?;
                Some((time, id))
            }
        };
        read_progress(tx, account)?;
        let mut matched = 0;
        let mut boundary = None;
        let derive_titles = with_messages && directory::available(tx)?;
        let has_threads = threads_schema(tx)?.is_some();
        let filed = folders::available(tx)?;
        // A restricted person's chat has left the main and unread lists. A search still finds it.
        let restricting = restrictions::available(tx)?
            && (list == ThreadList::Unread || list == ThreadList::Chats && filter.is_none());
        // A store without thread metadata has neither a count nor a mark.
        if list == ThreadList::Unread && !has_threads { return Ok(None); }
        // Only the whole main list puts pins first: filters, other lists and search keep theirs.
        let lifted = pins_first && with_messages && has_threads && list == ThreadList::Chats && filter.is_none()
            && pinned_chats::available(tx)? && (among_pins || pinned_chats::any(tx)?);
        if among_pins && !lifted { return Err(invalid()); }
        if has_threads || with_messages {
            let searching = filter.is_some();
            let markers = (derive_titles && has_threads && filed).then(directory::resolved_markers);
            let deletions = has_threads && sealed::available(tx)? && events::available(tx)?
                && sealed::any_gone(tx)?;
            let within_as = |thread: &str, shown: fn(&str) -> String| {
                let mut condition = list.condition(thread, searching, filed);
                if let Some(keys) = &markers {
                    condition.push_str(&format!(" AND {thread} NOT IN ({keys})"));
                }
                // A deleted encrypted chat stays away until something newer comes.
                if deletions {
                    condition.push_str(&format!(" AND NOT {}", sealed::gone(thread)));
                }
                if restricting { format!("{condition} AND NOT ({})", shown(thread)) } else { condition }
            };
            let within = |thread: &str| within_as(thread, restrictions::shown_among);
            let sql = if list == ThreadList::Unread {
                // Include a push that advanced a chat beyond its last known read position.
                let marked = if marks::available(tx)? { "UNION SELECT thread_id FROM inbox_unread_marks" } else { "" };
                let incoming = if with_messages && marks::incoming_available(tx)? {
                    marks::unread_sql()
                } else { String::new() };
                let condition = within("unread.id");
                format!("WITH unread(id) AS (
                   SELECT thread_id FROM inbox_threads WHERE unread_count>0 {marked} {incoming}
                 ), merged AS (
                   SELECT unread.id AS thread_id,t.name,coalesce(t.kind,0) AS kind,coalesce(t.encrypted,0) AS encrypted,
                          t.unread_count,EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=unread.id) AS has_messages,
                          max(coalesce(t.last_activity_ms,0),
                              coalesce((SELECT max(timestamp_ms) FROM inbox_messages m WHERE m.thread_id=unread.id),0)) AS activity
                     FROM unread LEFT JOIN inbox_threads t ON t.thread_id=unread.id
                    WHERE {condition}
                 )
                 SELECT thread_id,name,kind,encrypted,activity,unread_count,has_messages FROM merged
                 WHERE ?1 IS NULL OR (activity,thread_id)<(?1,?2)
                 ORDER BY activity DESC,thread_id DESC LIMIT ?3")
            } else if has_threads && !with_messages {
                format!("SELECT thread_id,name,kind,encrypted,last_activity_ms,unread_count,0 FROM inbox_threads
                 WHERE (?1 IS NULL OR (last_activity_ms,thread_id)<(?1,?2)) AND {}
                 ORDER BY last_activity_ms DESC,thread_id DESC LIMIT ?3",
                    within("inbox_threads.thread_id"))
            } else if has_threads {
                // Walk the (thread_id, timestamp_ms, id) index once per distinct conversation.
                // Checking membership for every message makes the list slow on long histories.
                format!("WITH RECURSIVE message_keys(id) AS (
                   SELECT min(thread_id) FROM inbox_messages
                   UNION ALL
                   SELECT (SELECT min(thread_id) FROM inbox_messages WHERE thread_id>message_keys.id)
                     FROM message_keys WHERE id IS NOT NULL
                 ), heads AS (
                   SELECT thread_id,name,kind,encrypted,last_activity_ms,unread_count,
                          EXISTS(SELECT 1 FROM inbox_messages m WHERE m.thread_id=inbox_threads.thread_id) AS has_messages FROM inbox_threads
                   UNION ALL
                   SELECT id,NULL,0,0,0,NULL,1 FROM message_keys
                    WHERE id IS NOT NULL AND id NOT IN (SELECT thread_id FROM inbox_threads)
                 ), merged AS (
                   SELECT thread_id,name,kind,encrypted,unread_count,has_messages,
                          max(last_activity_ms,coalesce((SELECT max(timestamp_ms) FROM inbox_messages m WHERE m.thread_id=heads.thread_id),0)) AS activity
                     FROM heads WHERE {}
                 )
                 SELECT thread_id,name,kind,encrypted,activity,unread_count,has_messages FROM merged
                 WHERE ?1 IS NULL OR (activity,thread_id)<(?1,?2)
                 ORDER BY activity DESC,thread_id DESC LIMIT ?3",
                    if lifted {
                        format!("{} AND {}", within("heads.thread_id"),
                            pinned_chats::unpinned("heads.thread_id"))
                    } else {
                        within("heads.thread_id")
                    })
            } else {
                format!("SELECT thread_id,NULL,0,0,max(timestamp_ms) AS activity,NULL,1 FROM inbox_messages
                 WHERE {}
                 GROUP BY thread_id
                 HAVING ?1 IS NULL OR (activity,thread_id)<(?1,?2)
                 ORDER BY activity DESC,thread_id DESC LIMIT ?3",
                    within("inbox_messages.thread_id"))
            };
            let scan_limit = if filter.is_some() { -1 } else { (limit + 1) as i64 };
            // Pinned chats, then the rest. A cursor past the pins reads the rest alone.
            let pins = (lifted && (after.is_none() || among_pins))
                .then(|| pinned_chats::section_sql(&within("p.thread_id")));
            let sections = [
                pins.map(|sql| (sql, after.as_ref(), true)),
                Some((sql, if among_pins { None } else { after.as_ref() }, false)),
            ];
            for (sql, after, pinned) in sections.into_iter().flatten() {
                let mut statement = tx.prepare(&sql)?;
                let mut rows = statement.query(params![after.map(|a| a.0), after.map(|a| a.1.as_str()), scan_limit])?;
                while let Some(row) = rows.next()? {
                    let mut thread = thread_from_row(row)?;
                    // The unfiltered reader needs no title or preview on the lookahead row.
                    if matched == limit && filter.is_none() { return Ok(boundary); }
                    if thread.kind == 0 && directory::waiting(tx, account, &thread.thread_id)?.is_some() {
                        (thread.kind, thread.encrypted) = (15, true);
                    }
                    if derive_titles {
                        thread.name = Self::thread_title(tx, account, &thread.thread_id, thread.kind, thread.name.take())?;
                    }
                    let candidate = if matched + 1 == limit {
                        let time = if pinned { row.get(7)? } else { thread.last_activity_ms as i64 };
                        Some((time, thread.thread_id.clone()))
                    } else { None };
                    if !visit(thread)? { continue; }
                    if matched == limit { return Ok(boundary); }
                    matched += 1;
                    if let Some((time, id)) = candidate {
                        expected.pinned = pinned;
                        boundary = Some(serde_json::to_string(&(account, &expected, time, id))
                            .map_err(|_| error("storage_corrupt", "Invalid inbox page boundary"))?);
                    }
                }
            }
        }
        Ok(None)
    }

    /// Opt a pristine inbox into sequence mode exactly once. The caller must
    /// provide the last applied position explicitly, even for an empty inbox.
    pub fn initialize_sequence(&mut self, account: &str, baseline: i64) -> Result<(), StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if read_progress(&tx, account)?.is_some() || !empty_receipt(&tx)?
            || tx.query_row("SELECT EXISTS(SELECT 1 FROM inbox_messages)", [], |r| r.get::<_, bool>(0))?
        {
            return Err(error("mode_conflict", "Sequence initialization requires a pristine inbox"));
        }
        tx.execute_batch(SEQUENCE_SCHEMA)?;
        tx.execute("INSERT INTO inbox_sequence VALUES(1,?1)", [baseline])?;
        tx.pragma_update(None, "user_version", SEQUENCE_VERSION)?;
        tx.commit()?;
        Ok(())
    }

    /// Returns None for a batch-mode inbox. Read version and progress from
    /// one snapshot even when a different handle is initializing the store.
    pub fn sequence_progress(&self, account: &str) -> Result<Option<i64>, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.unchecked_transaction()?;
        let progress = read_progress(&tx, account)?;
        tx.commit()?;
        Ok(progress)
    }

    /// Apply one record under the same write lock as the progress check.
    /// An earlier start skips the entire record, including overlapping spans.
    /// Local SQLite atomicity here is Pigeon's own policy.
    pub fn apply_record(
        &mut self, account: &str, sequence: i64, record: InboxRecord<'_>,
    ) -> Result<RecordDisposition, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let last = read_progress(&tx, account)?
            .ok_or_else(|| error("mode_conflict", "Sequence progress has not been initialized"))?;
        let expected = last.wrapping_add(1);
        if sequence < expected { return Ok(RecordDisposition::AlreadyProcessed); }
        if sequence > expected { return Ok(RecordDisposition::Gap { expected, received: sequence }); }
        let (last_applied, inserted) = match record {
            InboxRecord::Text(message) => {
                validate_message(message)?;
                (sequence, insert_message(&tx, message)?)
            }
            InboxRecord::NoOp { count } => {
                let extra = count.unwrap_or(1).max(1) - 1;
                (sequence.wrapping_add(i64::from(extra)), false)
            }
        };
        if tx.execute("UPDATE inbox_sequence SET last_applied=?1 WHERE singleton=1", [last_applied])? != 1 {
            return Err(error("storage_corrupt", "Inbox progress update failed"));
        }
        tx.commit()?;
        Ok(RecordDisposition::Applied { last_applied, inserted })
    }

    /// None in both a pristine batch inbox and a sequence inbox. Use
    /// sequence_progress to distinguish those cases.
    pub fn checkpoint(&self) -> Result<Option<String>, StorageError> {
        Ok(self.connection.query_row("SELECT checkpoint FROM inbox_meta WHERE singleton=1", [], |r| r.get(0))?)
    }

    /// None for a message that is due to disappear, removed yet or not.
    pub fn message(&self, id: &str) -> Result<Option<InboxMessage>, StorageError> {
        if expiry::is_due(&self.connection, id)? { return Ok(None); }
        self.message_even_if_due(id)
    }

    /// For a writer that compares a new copy with what is stored. Never for display.
    pub fn message_even_if_due(&self, id: &str) -> Result<Option<InboxMessage>, StorageError> {
        valid_id(id)?;
        let mut lookup = self.connection.prepare(MESSAGE_BY_ID)?;
        let mut rows = lookup.query([id])?;
        Ok(rows.next()?.map(MessageRef::checked_row).transpose()?.map(MessageRef::into_owned))
    }

    /// Latest exact message per thread. A fresh first page observes new arrivals.
    pub fn threads_page(&self, account: &str, cursor: Option<&str>, limit: usize) -> Result<InboxPage, StorageError> {
        self.page(account, PageRequest::Threads, cursor, limit)
    }

    /// Page through one conversation using a cursor returned for that thread.
    pub fn history_page(
        &self, account: &str, thread_id: &str, cursor: Option<&str>, limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(account, PageRequest::History(thread_id), cursor, limit)
    }

    /// Start at the exact message in this thread and include older messages.
    /// Continue from either end with [history_page](Self::history_page) or
    /// [newer_history_page](Self::newer_history_page) in the same snapshot.
    pub fn history_from_message(
        &self, account: &str, thread_id: &str, message_id: &str, limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(account, PageRequest::FromMessage { thread: thread_id, id: message_id }, None, limit)
    }

    /// Fetch the nearest newer messages, newest first. Keep the existing
    /// older cursor and prepend these messages to the displayed history.
    pub fn newer_history_page(
        &self, account: &str, thread_id: &str, cursor: &str, limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(account, PageRequest::Newer(thread_id), Some(cursor), limit)
    }

    /// Find the query's words in all message bodies, newest first, as
    /// `inbox_match.rs` reads them. Continuations require
    /// the original, untrimmed query (at most 512 UTF-8 bytes).
    pub fn search_page(
        &self, account: &str, query: &str, cursor: Option<&str>, limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(account, PageRequest::Search(query), cursor, limit)
    }

    /// Search received text within the exact thread, including unloaded history.
    pub fn search_thread_page(
        &self, account: &str, thread: &str, query: &str, cursor: Option<&str>, limit: usize,
    ) -> Result<InboxPage, StorageError> {
        self.page(account, PageRequest::ThreadSearch { thread, query }, cursor, limit)
    }

    fn page(
        &self, account: &str, request: PageRequest<'_>, cursor: Option<&str>, limit: usize,
    ) -> Result<InboxPage, StorageError> {
        if account != self.account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
        let tx = self.connection.unchecked_transaction()?;
        let page = Self::page_in_transaction(&tx, account, request, cursor, limit)?;
        tx.commit()?;
        Ok(page)
    }

    /// Messages only. Everything that acts on a row (reply, draft, read marker) reads this way.
    fn page_in_transaction(
        tx: &rusqlite::Transaction<'_>, account: &str, request: PageRequest<'_>, cursor: Option<&str>, limit: usize,
    ) -> Result<InboxPage, StorageError> {
        Self::rows_in_transaction(tx, account, request, cursor, limit, false)
    }

    /// With `lines`, one conversation's pages also carry its event lines, for showing only.
    fn rows_in_transaction(
        tx: &rusqlite::Transaction<'_>, account: &str, request: PageRequest<'_>, cursor: Option<&str>, limit: usize,
        lines: bool,
    ) -> Result<InboxPage, StorageError> {
        if !(1..=100).contains(&limit) { return Err(error("input_invalid", "Invalid inbox page size")); }
        let scope = request.scope()?;
        let needle = match request {
            PageRequest::Search(query) | PageRequest::ThreadSearch { query, .. } => Some(matching::Needle::new(query)),
            _ => None,
        };
        let thread = match request {
            PageRequest::History(id) | PageRequest::Newer(id) | PageRequest::FromMessage { thread: id, .. }
            | PageRequest::ThreadSearch { thread: id, .. } => Some(id),
            _ => None,
        };
        let newer = matches!(request, PageRequest::Newer(_));
        read_progress(tx, account)?;
        // A conversation search matches message text only.
        let lines = lines && needle.is_none() && thread.is_some() && events::available(tx)?;
        // Pin the high-water mark before selecting thread heads. Even a backfill
        // waits for refresh. Removal preserves the floor for existing cursors.
        let latest: i64 = tx.query_row("SELECT coalesce(max(rowid),0) FROM inbox_messages", [], |r| r.get(0))?;
        // A chat can hold event lines and no message, and its cursor still needs a ceiling.
        let latest = if lines { latest.max(1) } else { latest };
        let invalid = || error("input_invalid", "Invalid inbox page cursor");
        let (ceiling, anchor) = match (&request, cursor) {
            (PageRequest::FromMessage { id, .. }, None) => {
                valid_id(id)?;
                (latest, Some((*id).to_owned()))
            }
            (_, None) => (latest, None),
            (_, Some(token)) => {
                if token.len() > MAX_CURSOR_BYTES { return Err(invalid()); }
                let (owner, saved_scope, ceiling, id): (String, CursorScope, i64, String) =
                    serde_json::from_str(token).map_err(|_| invalid())?;
                if owner != account || saved_scope != scope || ceiling <= 0
                    || ceiling > latest && ceiling > removals::floor(tx)? {
                    return Err(invalid());
                }
                valid_id(&id)?;
                (ceiling, Some(id))
            }
        };
        let encode = |scope: &CursorScope, id: &str| {
            serde_json::to_string(&(account, scope, ceiling, id))
                .map_err(|_| error("storage_corrupt", "Invalid inbox page boundary"))
        };
        let mut messages = Vec::with_capacity(limit);
        // A message also matches through its card's title.
        let titled = match &needle {
            Some(needle) => cards::titled(tx, needle)?,
            None => Default::default(),
        };
        let mut anchor_time = None;
        let mut newer_cursor = None;
        if let Some(id) = &anchor {
            let mut lookup = tx.prepare(
                "SELECT id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages
                 WHERE id=?1 AND rowid<=?2 AND (?3 IS NULL OR thread_id=?3)",
            )?;
            let mut rows = lookup.query(params![id, ceiling, thread])?;
            let event;
            let message = match rows.next()? {
                Some(row) => MessageRef::checked_row(row)?,
                None => {
                    let found = match thread {
                        Some(thread) if lines => events::find(tx, thread, id)?,
                        _ => None,
                    };
                    event = found.ok_or_else(|| if cursor.is_some() { invalid() } else {
                        error("input_invalid", "Invalid inbox history anchor")
                    })?;
                    MessageRef::from(&event)
                }
            };
            if needle.as_ref().is_some_and(|q| !q.matches(message.body) && !titled.contains(message.id)) {
                return Err(invalid());
            }
            anchor_time = Some(message.timestamp_ms as i64);
            if let PageRequest::FromMessage { thread, .. } = request {
                let has_newer: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM inbox_messages
                     WHERE thread_id=?1 AND rowid<=?2 AND (timestamp_ms,id)>(?3,?4))",
                    params![thread, ceiling, anchor_time, id], |row| row.get(0),
                )?;
                if has_newer || lines
                    && !events::beside(tx, thread, Some((message.timestamp_ms as i64, message.id)), true, 1)?.is_empty()
                {
                    newer_cursor = Some(encode(&CursorScope::Newer { newer_thread: thread.to_owned() }, id)?);
                }
                messages.push(message.into_owned());
            }
        }
        // Validate the extra row as usual, but only copy messages we return.
        let mut has_more = false;
        let anchored = messages.len();
        if let (Some(needle), None) = (&needle, thread) {
            has_more = search::collect(tx, ceiling, anchor_time.zip(anchor.as_deref()), needle, &titled, limit, &mut messages)?;
        } else {
            let sql = match request {
                PageRequest::Threads => THREADS_PAGE,
                PageRequest::Newer(_) => NEWER_HISTORY_PAGE,
                PageRequest::History(_) | PageRequest::ThreadSearch { .. } if anchor.is_none() => LATEST_HISTORY_PAGE,
                _ => HISTORY_PAGE,
            };
            let mut statement = tx.prepare(sql)?;
            // A conversation search can skip arbitrarily many nonmatches.
            // Stream one indexed range through the extra matching row.
            let count = if needle.is_some() { -1 } else { (limit + 1 - messages.len()) as i64 };
            let mut rows = statement.query(params![ceiling, anchor_time, anchor, count, thread])?;
            while let Some(row) = rows.next()? {
                let message = MessageRef::checked_row(row)?;
                if needle.as_ref().is_some_and(|q| !q.matches(message.body) && !titled.contains(message.id)) { continue; }
                if messages.len() == limit {
                    has_more = true;
                    break;
                }
                messages.push(message.into_owned());
            }
        }
        if lines && let Some(thread) = thread {
            let boundary = anchor_time.zip(anchor.as_deref());
            let beside = events::beside(tx, thread, boundary, newer, limit + 1 - anchored)?;
            if !beside.is_empty() {
                // Both sources are in page order already; a stable sort merges them.
                let key = |m: &InboxMessage| (m.timestamp_ms, m.id.clone());
                let mut merged = messages.split_off(anchored);
                merged.extend(beside);
                if newer {
                    merged.sort_by_key(key);
                } else {
                    merged.sort_by_key(|m| std::cmp::Reverse(key(m)));
                }
                has_more |= merged.len() > limit - anchored;
                merged.truncate(limit - anchored);
                messages.extend(merged);
            }
        }
        let mut next_cursor = if has_more {
            Some(encode(&scope, &messages[limit - 1].id)?)
        } else { None };
        if newer {
            // The ascending scan ends at the newest included neighbor. Save
            // its boundary before reversing the bounded page for display.
            newer_cursor = next_cursor.take();
            messages.reverse();
        }
        Ok(InboxPage { messages, next_cursor, newer_cursor })
    }

    /// The expected checkpoint is compared under SQLite's write lock. Message
    /// inserts, replay receipt and next checkpoint commit together. Conflicting
    /// immutable IDs, reused checkpoints and SQL errors roll back the full batch.
    /// Only an exact replay of the latest batch is accepted as AlreadyApplied.
    pub fn apply_batch(&mut self, batch: &InboxBatch) -> Result<BatchCommit, StorageError> {
        self.apply_batch_expiring(batch, &[], 0)
    }

    /// [apply_batch](Self::apply_batch), saving each message's deadline with it.
    /// One that is past its deadline at `now_ms` is never stored.
    pub fn apply_batch_expiring(&mut self, batch: &InboxBatch, timers: &[MessageTimer], now_ms: u64)
        -> Result<BatchCommit, StorageError> {
        if batch.account != self.account { return Err(error("owner_mismatch", "Inbox batch belongs to another account")); }
        validate_batch(batch)?;
        let ids: Vec<&str> = batch.messages.iter().map(|m| m.id.as_str()).collect();
        let ids_json = serde_json::to_string(&ids).map_err(|_| error("input_invalid", "Invalid batch receipt"))?;
        let tx = self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if read_progress(&tx, &self.account)?.is_some() {
            return Err(error("mode_conflict", "Sequence inbox cannot accept batches"));
        }
        let (current, revision, previous, last_ids): (Option<String>, i64, Option<String>, String) = tx.query_row("SELECT checkpoint,revision,last_expected,last_ids FROM inbox_meta WHERE singleton=1 AND account=?1", [&self.account], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        if current.as_deref() == Some(batch.next_checkpoint.as_str()) {
            if previous != batch.expected_checkpoint || ids_json != last_ids {
                return Err(error("checkpoint_conflict", "Checkpoint replay differs from the committed batch"));
            }
            for message in &batch.messages {
                if !removals::removed_here(&tx, &message.id)? && !already_stored(&tx, message)? {
                    return Err(message_conflict());
                }
            }
            return Ok(BatchCommit { disposition: BatchDisposition::AlreadyApplied, revision: revision as u64, inserted: 0, checkpoint: batch.next_checkpoint.clone() });
        }
        if current != batch.expected_checkpoint { return Err(error("checkpoint_stale", "Inbox checkpoint changed; reload before applying")); }
        if tx.query_row("SELECT count(*) FROM inbox_checkpoints WHERE cursor=?1", [&batch.next_checkpoint], |r| r.get::<_, i64>(0))? != 0 {
            return Err(error("checkpoint_conflict", "A committed checkpoint cannot be reused"));
        }
        let next_revision = revision.checked_add(1).ok_or_else(|| error("storage_exhausted", "Inbox revision exhausted"))?;
        let mut inserted = 0;
        for message in &batch.messages {
            let timer = timers.iter().find(|t| t.message_id == message.id);
            if let Some(timer) = timer { expiry::arriving(&tx, &self.account, timer, now_ms)?; }
            if insert_message(&tx, message)? { inserted += 1; }
            if let Some(timer) = timer { expiry::record(&tx, timer)?; }
        }
        tx.execute("INSERT INTO inbox_checkpoints(cursor) VALUES(?1)", [&batch.next_checkpoint])?;
        tx.execute("UPDATE inbox_meta SET checkpoint=?1,revision=?2,last_expected=?3,last_ids=?4 WHERE singleton=1", params![batch.next_checkpoint, next_revision, batch.expected_checkpoint, ids_json])?;
        tx.commit()?;
        Ok(BatchCommit { disposition: BatchDisposition::Applied, revision: next_revision as u64, inserted, checkpoint: batch.next_checkpoint.clone() })
    }
}

fn error(code: &'static str, message: &'static str) -> StorageError { StorageError::new(code, message) }

fn existing_path(path: &Path) -> Result<std::path::PathBuf, StorageError> {
    let existing = resolve_existing_path(path)?;
    if rollback_pending(&existing)? { return Err(recovery_required()); }
    Ok(existing)
}

fn resolve_existing_path(path: &Path) -> Result<std::path::PathBuf, StorageError> {
    // App data directories may be aliases. Resolve only the parent so
    // SQLite still refuses a symlink substituted for the database.
    let name = path.file_name().ok_or_else(|| error("input_invalid", "Invalid inbox filename"))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    Ok(parent.canonicalize()?.join(name))
}

fn recovery_required() -> StorageError {
    error("storage_recovery_required", "Inbox journal or WAL is present")
}

fn rollback_pending(existing: &Path) -> Result<bool, StorageError> {
    // Even a query can trigger rollback recovery or create WAL sidecars
    // before the owner or journal mode has been checked.
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut sidecar = existing.as_os_str().to_os_string();
        sidecar.push(suffix);
        match fs::symlink_metadata(&sidecar) {
            Ok(file) if suffix == "-journal" && file.is_file() => return Ok(true),
            Ok(_) => return Err(recovery_required()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(false)
}

/// The exact stored table definition, or None when absent. Any other
/// definition is refused rather than trusted.
fn threads_schema(connection: &Connection) -> Result<Option<()>, StorageError> {
    let schema: Option<String> = connection.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='inbox_threads' COLLATE NOCASE AND type IN ('table','view')",
        [], |r| r.get(0),
    ).optional()?;
    match schema.as_deref() {
        None => Ok(None),
        Some(THREADS_TABLE) => Ok(Some(())),
        Some(_) => Err(error("schema_unsupported", "Unsupported inbox database schema")),
    }
}

fn validate_thread(t: &ThreadMeta) -> Result<(), StorageError> {
    valid_id(&t.thread_id)?;
    if t.name.as_ref().is_some_and(|n| n.len() > MAX_NAME_BYTES) || t.last_activity_ms > i64::MAX as u64 {
        return Err(error("input_invalid", "Invalid inbox thread metadata"));
    }
    Ok(())
}

fn thread_from_row(row: &rusqlite::Row<'_>) -> Result<ThreadMeta, StorageError> {
    let bad = || error("storage_corrupt", "Invalid stored inbox thread metadata");
    let meta = ThreadMeta {
        thread_id: row.get(0)?, name: row.get(1)?, kind: row.get(2)?, encrypted: row.get(3)?,
        last_activity_ms: u64::try_from(row.get::<_, i64>(4)?).map_err(|_| bad())?,
        unread_count: row.get::<_, Option<i64>>(5)?.map(u32::try_from).transpose().map_err(|_| bad())?,
        // Queries that do not ask for it return six columns.
        has_messages: if row.as_ref().column_count() > 6 { row.get::<_, i64>(6)? != 0 } else { false },
    };
    validate_thread(&meta).map_err(|_| bad())?;
    Ok(meta)
}

fn read_thread(connection: &Connection, id: &str) -> Result<Option<ThreadMeta>, StorageError> {
    let mut statement = connection.prepare_cached("SELECT thread_id,name,kind,encrypted,last_activity_ms,unread_count FROM inbox_threads WHERE thread_id=?1")?;
    let mut rows = statement.query([id])?;
    rows.next()?.map(thread_from_row).transpose()
}

fn valid_id(id: &str) -> Result<(), StorageError> {
    if id.is_empty() || id.len() > MAX_ID_BYTES || id.chars().any(char::is_control) { return Err(error("input_invalid", "Invalid opaque inbox identifier")); }
    Ok(())
}
fn empty_receipt(connection: &Connection) -> Result<bool, StorageError> {
    Ok(connection.query_row(
        "SELECT revision=0 AND checkpoint IS NULL AND last_expected IS NULL AND last_ids='[]'
         AND NOT EXISTS(SELECT 1 FROM inbox_checkpoints) FROM inbox_meta WHERE singleton=1",
        [], |r| r.get(0),
    )?)
}

fn read_progress(connection: &Connection, account: &str) -> Result<Option<i64>, StorageError> {
    let owner: String = connection.query_row("SELECT account FROM inbox_meta WHERE singleton=1", [], |r| r.get(0))?;
    if owner != account { return Err(error("owner_mismatch", "Inbox belongs to another account")); }
    let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
    // Require both the version marker and the exact table created by this
    // store. Losing the table or its row must never enable batch writes.
    let schema: Option<String> = connection.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='inbox_sequence' COLLATE NOCASE AND type IN ('table','view')",
        [], |r| r.get(0),
    ).optional()?;
    match (version, schema.as_deref()) {
        (VERSION, None) => Ok(None),
        (SEQUENCE_VERSION, Some(SEQUENCE_SCHEMA)) if empty_receipt(connection)? => {
            let last = connection.query_row("SELECT last_applied FROM inbox_sequence WHERE singleton=1", [], |r| r.get(0))?;
            Ok(Some(last))
        }
        _ => Err(error("schema_unsupported", "Unsupported inbox database schema")),
    }
}

fn validate_message(m: &InboxMessage) -> Result<(), StorageError> {
    MessageRef::from(m).validate()
}

fn insert_message(connection: &Connection, message: &InboxMessage) -> Result<bool, StorageError> {
    if removals::removed_here(connection, &message.id)?
        || sealed::cleared(connection, &message.thread_id, &message.id, message.timestamp_ms as i64)?
        || already_stored(connection, message)? { return Ok(false); }
    let inserted = connection.prepare_cached(
        "INSERT INTO inbox_messages(rowid,id,thread_id,sender_id,body,timestamp_ms)
         VALUES((SELECT max(coalesce(max(rowid),0),coalesce((SELECT last_row FROM inbox_message_floor WHERE singleton=1),0))+1
                 FROM inbox_messages),?1,?2,?3,?4,?5)")?.execute(
        params![message.id, message.thread_id, message.sender_id, message.body, message.timestamp_ms as i64],
    )?;
    if inserted != 1 { return Err(error("storage_corrupt", "Inbox message insert failed")); }
    receipts::answered(connection, &message.thread_id, Some(&message.id))?;
    Ok(true)
}

fn validate_batch(batch: &InboxBatch) -> Result<(), StorageError> {
    valid_id(&batch.account)?;
    for cursor in batch.expected_checkpoint.iter().chain(std::iter::once(&batch.next_checkpoint)) {
        if cursor.is_empty() || cursor.len() > MAX_CURSOR_BYTES { return Err(error("input_invalid", "Invalid opaque inbox checkpoint")); }
    }
    if batch.expected_checkpoint.as_deref() == Some(batch.next_checkpoint.as_str()) { return Err(error("input_invalid", "Batch must advance to a distinct opaque checkpoint")); }
    if batch.messages.len() > MAX_BATCH_MESSAGES { return Err(error("input_invalid", "Inbox batch has too many messages")); }
    let mut ids = HashSet::new();
    let mut bytes = 0usize;
    for m in &batch.messages {
        validate_message(m)?;
        if !ids.insert(&m.id) { return Err(error("input_invalid", "Invalid normalized inbox message")); }
        bytes = bytes.checked_add(m.id.len() + m.thread_id.len() + m.sender_id.len() + m.body.len()).ok_or_else(|| error("input_invalid", "Inbox batch is too large"))?;
        if bytes > MAX_BATCH_BYTES { return Err(error("input_invalid", "Inbox batch is too large")); }
    }
    Ok(())
}
// A nullable anchor OR makes SQLite walk the thread from its newest row on
// every page. Give continuations a range on the full thread/time/ID index.
const LATEST_HISTORY_PAGE: &str = "
    SELECT id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages
    WHERE thread_id=?5 AND rowid<=?1
    ORDER BY timestamp_ms DESC,id DESC LIMIT ?4";

const HISTORY_PAGE: &str = "
    SELECT id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages
    WHERE thread_id=?5 AND rowid<=?1 AND (timestamp_ms,id)<(?2,?3)
    ORDER BY timestamp_ms DESC,id DESC LIMIT ?4";

const NEWER_HISTORY_PAGE: &str = "
    SELECT id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages
    WHERE thread_id=?5 AND rowid<=?1 AND (timestamp_ms,id)>(?2,?3)
    ORDER BY timestamp_ms ASC,id ASC LIMIT ?4";

// Walk the covering index for thread IDs, then seek backwards once per thread.
// Checking for a newer sibling per message can rescan every timestamp tie.
// IS lets even a malformed NULL thread ID reach row validation.
// Apply the cursor only after selecting the visible head, or a thread could
// reappear on later pages. Keep bodies out of the unbounded input to the sort.
const THREADS_PAGE: &str = "
    WITH threads AS (
        SELECT DISTINCT thread_id FROM inbox_messages WHERE rowid<=?1
    ), heads AS MATERIALIZED (
        SELECT m.rowid AS rid,m.id,m.timestamp_ms FROM threads AS t
        JOIN inbox_messages AS m ON m.rowid=(
            SELECT n.rowid FROM inbox_messages AS n
            WHERE n.thread_id IS t.thread_id AND n.rowid<=?1
            ORDER BY n.timestamp_ms DESC,n.id DESC LIMIT 1
        )
        WHERE ?5 IS NULL AND (?2 IS NULL OR (m.timestamp_ms,m.id)<(?2,?3))
        ORDER BY m.timestamp_ms DESC,m.id DESC LIMIT ?4
    )
    SELECT m.id,m.thread_id,m.sender_id,m.body,m.timestamp_ms
    FROM heads JOIN inbox_messages AS m ON m.rowid=heads.rid
    ORDER BY heads.timestamp_ms DESC,heads.id DESC";

const MESSAGE_BY_ID: &str = "SELECT id,thread_id,sender_id,body,timestamp_ms FROM inbox_messages WHERE id=?1";

// SQLite may still materialize an entire cell and allocate query/sort buffers.
// Borrow its UTF-8 bytes, including embedded NULs, until all fields are checked.
#[derive(PartialEq)]
struct MessageRef<'a> {
    id: &'a str,
    thread_id: &'a str,
    sender_id: &'a str,
    body: &'a str,
    timestamp_ms: u64,
}

impl<'a> From<&'a InboxMessage> for MessageRef<'a> {
    fn from(m: &'a InboxMessage) -> Self {
        Self { id: &m.id, thread_id: &m.thread_id, sender_id: &m.sender_id, body: &m.body, timestamp_ms: m.timestamp_ms }
    }
}

impl<'a> MessageRef<'a> {
    fn from_row(row: &'a rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get_ref(0)?.as_str()?,
            thread_id: row.get_ref(1)?.as_str()?,
            sender_id: row.get_ref(2)?.as_str()?,
            body: row.get_ref(3)?.as_str()?,
            timestamp_ms: row.get::<_, i64>(4)? as u64,
        })
    }

    fn validate(&self) -> Result<(), StorageError> {
        valid_id(self.id)?;
        valid_id(self.thread_id)?;
        valid_id(self.sender_id)?;
        if self.body.len() > MAX_BODY_BYTES || self.timestamp_ms > i64::MAX as u64 {
            return Err(error("input_invalid", "Invalid normalized inbox message"));
        }
        Ok(())
    }

    fn checked_row(row: &'a rusqlite::Row<'_>) -> Result<Self, StorageError> {
        let message = Self::from_row(row)?;
        message.validate()?;
        Ok(message)
    }

    fn into_owned(self) -> InboxMessage {
        InboxMessage {
            id: self.id.into(), thread_id: self.thread_id.into(), sender_id: self.sender_id.into(),
            body: self.body.into(), timestamp_ms: self.timestamp_ms,
        }
    }
}

fn message_conflict() -> StorageError {
    error("message_conflict", "An immutable inbox message ID has different content")
}

fn already_stored(connection: &Connection, message: &InboxMessage) -> Result<bool, StorageError> {
    // Compare directly with the validated input. A damaged stored value still
    // conflicts with the immutable message, without ever needing a Rust copy.
    let same = connection.query_row(MESSAGE_BY_ID, [&message.id], |row| {
        Ok(MessageRef::from_row(row)? == MessageRef::from(message))
    }).optional()?;
    match same {
        None => Ok(false),
        Some(true) => Ok(true),
        // An edit or unsend changed the stored text; the original delivery again is not a conflict.
        Some(false) if state::text_replaced(connection, message)? => Ok(true),
        Some(false) => Err(message_conflict()),
    }
}

#[cfg(test)]
#[test]
fn thread_head_work_stays_linear_across_ties_and_late_inserts() {
    use rusqlite::StatementStatus;

    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch(INBOX_SCHEMA).unwrap();
    connection
        .execute_batch(
            "INSERT INTO inbox_messages VALUES('z','other','sender','body',1);
             WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<1024)
             INSERT INTO inbox_messages SELECT printf('%04d',i),'thread','sender','body',1 FROM seq",
        )
        .unwrap();
    // On continuation, half the tied messages were appended after the first
    // page. Skipping them again for each visible sibling is also quadratic.
    for (ceiling, anchor, expected) in [
        (1025, None, vec!["z", "1024"]),
        (513, Some("z"), vec!["0512"]),
    ] {
        let mut statement = connection.prepare(THREADS_PAGE).unwrap();
        let ids = statement
            .query_map(
                params![ceiling, anchor.map(|_| 1), anchor, 2, None::<&str>],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(ids, expected);
        let steps = statement.get_status(StatementStatus::VmStep);
        // Leave ample room for the index scan and two head lookups.
        assert!(steps > 0 && steps < 50 * 1024, "{steps} steps at {ceiling}");
    }
}

#[cfg(test)]
#[test]
fn history_seeks_inside_timestamp_ties_in_both_directions() {
    use rusqlite::StatementStatus;

    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch(INBOX_SCHEMA).unwrap();
    connection
        .execute_batch(
            "WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<4096)
             INSERT INTO inbox_messages SELECT printf('%04d',i),'thread','sender','body',1 FROM seq",
        )
        .unwrap();
    let steps = |sql, anchor| {
        let mut statement = connection.prepare(sql).unwrap();
        let mut rows = statement
            .query(params![4096, 1, anchor, 21, "thread"])
            .unwrap();
        for _ in 0..21 {
            assert!(rows.next().unwrap().is_some());
        }
        assert!(rows.next().unwrap().is_none());
        drop(rows);
        assert_eq!(statement.get_status(StatementStatus::Sort), 0);
        statement.get_status(StatementStatus::VmStep)
    };
    // Allow variation in SQLite's instructions per row, but catch a scan
    // through thousands of already seen messages before a deep page.
    for (sql, early, deep) in [
        (HISTORY_PAGE, "4096", "0022"),
        (NEWER_HISTORY_PAGE, "0001", "4075"),
    ] {
        let early = steps(sql, early);
        let deep = steps(sql, deep);
        assert!(
            early > 0 && deep <= 2 * early,
            "{sql} took {early} vs {deep} steps"
        );
    }
}
