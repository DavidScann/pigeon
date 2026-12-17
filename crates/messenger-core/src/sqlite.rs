//! Incremental local storage. The SQLite feature requires Rust 1.89.
//!
//! Snapshot JSON is accepted only during a one-time import. Routine reads and
//! mutations operate on rows; successful mutations are returned after COMMIT.

/// Separate received-message storage; no remote IDs are mapped into demo IDs.
#[path = "inbox.rs"]
pub mod inbox;

use crate::{ChatStore, CoreError, Message, MessageStatus, Reaction, MAX_MESSAGE_CHARS};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::{fmt, fs, path::{Path, PathBuf}, sync::atomic::{AtomicU64, Ordering}, time::{Duration, SystemTime, UNIX_EPOCH}};

const DATABASE_VERSION: i64 = 1;
const APPLICATION_ID: i64 = 0x4d475055;
const MAX_QUERY_CHARS: usize = 2_000;
static NEXT_FILE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug)]
pub struct StorageError { code: &'static str, message: String }
impl StorageError {
    pub fn code(&self) -> &'static str { self.code }
    fn new(code: &'static str, message: impl Into<String>) -> Self { Self { code, message: message.into() } }
}
impl fmt::Display for StorageError { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { write!(f, "{}", self.message) } }
impl std::error::Error for StorageError {}
impl From<rusqlite::Error> for StorageError { fn from(e: rusqlite::Error) -> Self { Self::new("storage_error", format!("Conversation database: {e}")) } }
impl From<std::io::Error> for StorageError { fn from(e: std::io::Error) -> Self { Self::new("storage_error", format!("Conversation storage: {e}")) } }

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThreadSummary {
    pub id: u64, pub title: String, pub initials: String, pub color: u32,
    pub online: bool, pub unread_count: u32, pub draft: String,
    pub preview: String, pub last_timestamp_ms: u64,
}
#[derive(Debug, Serialize)]
pub struct ThreadPage { pub revision: u64, pub selected_thread: Option<u64>, pub items: Vec<ThreadSummary>, pub next_cursor: Option<String> }
#[derive(Debug, Serialize)]
pub struct MessagePage { pub revision: u64, pub thread: ThreadSummary, pub items: Vec<Message>, pub next_cursor: Option<String> }
#[derive(Debug, Serialize)]
pub struct Commit { pub revision: u64, pub selected_thread: Option<u64>, pub thread: Option<ThreadSummary>, pub message: Option<Message> }
#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mutation {
    Select { thread: u64 }, SetDraft { thread: u64, text: String },
    Send { thread: u64, text: String, now_ms: u64 },
    ToggleReaction { thread: u64, message: u64, emoji: String }, CloseThread,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Cursor { owner: String, incarnation: String, revision: u64, kind: String, query: String, thread: u64, timestamp: u64, key: u64 }

pub struct SqliteStore { connection: Connection, owner: String, incarnation: String }

impl SqliteStore {
    /// Open an existing database, or import/create a complete database beside its
    /// destination and publish it only after transaction commit and file sync.
    /// The caller retains legacy bytes/files; this never rewrites them.
    pub fn open(path: &Path, owner: &str, legacy: Option<&[u8]>, create: bool) -> Result<Self, StorageError> {
        check_owner(owner)?;
        if sibling_suffix(path,".reset-pending").exists() { return Err(StorageError::new("storage_recovery_required", "A reset was interrupted; preserve recovery files and explicitly reset again")); }
        match fs::symlink_metadata(path) {
            Ok(metadata) => {
                if !metadata.file_type().is_file() { return Err(StorageError::new("storage_error", "Database path must be a regular file")); }
                Self::existing(path, owner)
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                let store = match legacy {
                    Some(bytes) => ChatStore::from_snapshot_json(bytes).map_err(|e| StorageError::new("import_invalid", e.to_string()))?,
                    None if create => ChatStore::demo(),
                    None => return Err(StorageError::new("storage_missing", "Conversation database does not exist")),
                };
                Self::publish(path, owner, &store, false)
            }
            Err(error) => Err(error.into()),
        }
    }

    /// Explicit reset. All connections to this path must be closed first.
    /// Previous main/journal bytes are retained as one `.recovery.*` set.
    /// A readable database's owner cannot be changed by reset. If corruption
    /// makes ownership unreadable, the caller must own the database directory.
    pub fn reset(path: &Path, owner: &str) -> Result<Self, StorageError> {
        check_owner(owner)?;
        if path.is_file() {
            // READ_ONLY cannot recover or alter an old journal. Even when later
            // schema validation fails, readable ownership must be respected.
            if let Ok(connection)=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY|OpenFlags::SQLITE_OPEN_NO_MUTEX) {
                if let Ok(stored)=connection.query_row("SELECT owner FROM meta WHERE singleton=1",[],|r|r.get::<_,String>(0)) {
                    if stored!=owner{return Err(StorageError::new("owner_mismatch","Conversation database belongs to another account"));}
                }
            }
        }
        Self::publish(path, owner, &ChatStore::demo(), true)
    }

    fn existing(path: &Path, owner: &str) -> Result<Self, StorageError> {
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        connection.busy_timeout(Duration::from_secs(2))?;
        connection.pragma_update(None, "foreign_keys", true)?;
        let check: String = connection.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
        if check != "ok" { return Err(StorageError::new("storage_corrupt", "Conversation database integrity check failed")); }
        let app: i64 = connection.pragma_query_value(None, "application_id", |r| r.get(0))?;
        let version: i64 = connection.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if app != APPLICATION_ID || version != DATABASE_VERSION { return Err(StorageError::new("schema_unsupported", "Unsupported conversation database schema")); }
        let journal: String = connection.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        if journal != "delete" { return Err(StorageError::new("schema_unsupported", "Conversation database requires DELETE journaling")); }
        let (stored_owner, incarnation, revision, next_id, selected): (String, String, i64, i64, Option<i64>) = connection.query_row("SELECT owner,incarnation,revision,next_message_id,selected_thread FROM meta WHERE singleton=1 AND complete=1", [], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?)))?;
        if stored_owner != owner { return Err(StorageError::new("owner_mismatch", "Conversation database belongs to another account")); }
        if incarnation.is_empty() || revision < 1 || next_id < 1 { return Err(StorageError::new("storage_corrupt", "Invalid database metadata")); }
        let count: i64 = connection.query_row("SELECT count(*) FROM meta", [], |r| r.get(0))?;
        let maximum: i64 = connection.query_row("SELECT coalesce(max(id),0) FROM messages", [], |r| r.get(0))?;
        let invalid_selected = selected.is_some_and(|id| connection.query_row("SELECT count(*) FROM threads WHERE id=?1", [id], |r| r.get::<_,i64>(0)).unwrap_or(0) != 1);
        let foreign_errors = connection.prepare("PRAGMA foreign_key_check")?.exists([])?;
        if count != 1 || next_id <= maximum || invalid_selected || foreign_errors { return Err(StorageError::new("storage_corrupt", "Conversation database relationships are invalid")); }
        connection.pragma_update(None, "synchronous", "FULL")?;
        Ok(Self { connection, owner: owner.to_owned(), incarnation })
    }

    fn publish(path: &Path, owner: &str, store: &ChatStore, replace: bool) -> Result<Self, StorageError> {
        Self::publish_with(path,owner,store,replace,&RealPublishIo)
    }

    fn publish_with(path: &Path, owner: &str, store: &ChatStore, replace: bool, io: &dyn PublishIo) -> Result<Self, StorageError> {
        store.validate().map_err(|e| StorageError::new("import_invalid",e.to_string()))?;
        check_sqlite_range(store)?;
        let directory = parent(path);
        if !directory.is_dir() { return Err(StorageError::new("storage_error", "Database directory does not exist")); }
        let sidecars=["-journal","-wal","-shm"];
        if !replace && sidecars.iter().any(|s|sibling_suffix(path,s).exists()) { return Err(StorageError::new("storage_recovery_required", "Database journal files exist without their database; explicit reset is required")); }
        let temp = unique_sibling(path,"import")?;
        let result = (|| {
            let file = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
            drop(file);
            let mut connection = Connection::open_with_flags(&temp, OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
            connection.pragma_update(None,"journal_mode","DELETE")?;
            connection.pragma_update(None,"synchronous","FULL")?;
            connection.pragma_update(None,"foreign_keys",true)?;
            let incarnation = format!("{}-{}-{}", std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos(), NEXT_FILE.fetch_add(1,Ordering::Relaxed));
            import(&mut connection, owner, &incarnation, store)?;
            drop(connection);
            fs::File::open(&temp)?.sync_all()?;
            // Validate before touching old data, then close the staged connection.
            // Reopen using the destination name so rollback journals always have
            // the canonical database filename after promotion.
            drop(Self::existing(&temp,owner)?);
            if !replace {
                // Android app SELinux forbids hard links, even inside filesDir.
                // Reserve an absent destination exclusively before atomic rename.
                // A crash leaves either a complete DB or an invalid reservation,
                // which open refuses rather than silently seeding over it.
                let reservation=io.reserve(path)?;
                let reserved=reservation.metadata()?;
                let promotion=(|| {
                    io.sync_directory(directory)?;
                    if !same_file(&reserved,&fs::symlink_metadata(path)?) {
                        return Err(StorageError::new("storage_error","Database destination changed during import"));
                    }
                    io.rename(&temp,path)?;
                    io.sync_directory(directory)?;
                    Self::existing(path,owner)
                })();
                drop(reservation);
                if promotion.is_err() {
                    // Never remove a different file that appeared at this name.
                    if let Ok(current)=fs::symlink_metadata(path) {
                        if same_file(&reserved,&current) {let _=fs::remove_file(path);let _=io.sync_directory(directory);}
                    }
                }
                return promotion;
            }
            let recovery=unique_sibling(path,"recovery")?;
            let mut retained=Vec::new();
            for suffix in ["","-journal","-wal","-shm"] {
                let original=sibling_suffix(path,suffix);
                match fs::symlink_metadata(&original) {
                    Ok(metadata)=>{
                        if !metadata.file_type().is_file(){return Err(StorageError::new("storage_error","Database and journals must be regular files"));}
                        let saved=sibling_suffix(&recovery,suffix);
                        io.copy_new(&original,&saved)?;
                        retained.push((original,saved));
                    }
                    Err(error) if error.kind()==std::io::ErrorKind::NotFound=>{},
                    Err(error)=>return Err(error.into()),
                }
            }
            io.sync_directory(directory)?;
            // This marker makes a crash between sidecar quarantine and database
            // promotion fail closed, including when the main file is absent.
            let marker=sibling_suffix(path,".reset-pending");
            match fs::OpenOptions::new().write(true).create_new(true).open(&marker){
                Ok(file)=>file.sync_all()?,
                Err(error) if error.kind()==std::io::ErrorKind::AlreadyExists=>{},
                Err(error)=>return Err(error.into()),
            }
            io.sync_directory(directory)?;
            let promotion=(||{
                for suffix in sidecars {let old=sibling_suffix(path,suffix);if old.exists(){fs::remove_file(old)?;}}
                io.rename(&temp,path)?;
                io.sync_directory(directory)?;
                let ready=Self::existing(path,owner)?;
                fs::remove_file(&marker)?;
                io.sync_directory(directory)?;
                Ok::<_,StorageError>(ready)
            })();
            let ready=match promotion{Ok(ready)=>ready,Err(error)=>{
                let mut restored=true;
                for (original,saved) in &retained{
                    let rollback=unique_sibling(original,"rollback")?;
                    if io.copy_new(saved,&rollback).and_then(|_|io.rename(&rollback,original)).is_err(){restored=false;let _=fs::remove_file(&rollback);}
                }
                if !retained.iter().any(|(p,_)|p==path){let _=fs::remove_file(path);}
                if restored && io.sync_directory(directory).is_ok(){let _=fs::remove_file(marker);let _=io.sync_directory(directory);}
                return Err(error);
            }};
            Ok(ready)
        })();
        if result.is_err() { let _=fs::remove_file(&temp); let _=fs::remove_file(sibling_suffix(&temp,"-journal")); }
        result
    }

    pub fn revision(&self) -> Result<u64, StorageError> { Ok(metadata(&self.connection)?.0 as u64) }

    pub fn threads(&self, query: &str, cursor: Option<&str>, limit: usize) -> Result<ThreadPage, StorageError> {
        check_page(limit)?;
        if query.chars().count()>MAX_QUERY_CHARS { return Err(StorageError::new("input_invalid","Search query is too long")); }
        let query=query.trim().to_lowercase();
        let tx=self.connection.unchecked_transaction()?;
        let (revision,selected,_)=metadata(&tx)?;
        let after=self.cursor(cursor,revision as u64,"threads",&query,0)?;
        let (stamp,key)=after.as_ref().map_or((i64::MAX,0),|c|(c.timestamp as i64,c.key as i64));
        let mut statement=tx.prepare("SELECT t.id,t.title,t.initials,t.color,t.online,t.unread_count,t.draft,t.preview,t.last_timestamp_ms FROM threads t WHERE (?1='' OR instr(t.search_title,?1)>0 OR EXISTS(SELECT 1 FROM messages m WHERE m.thread_id=t.id AND instr(m.search_body,?1)>0)) AND (?2=0 OR t.last_timestamp_ms<?3 OR (t.last_timestamp_ms=?3 AND t.id>?4)) ORDER BY t.last_timestamp_ms DESC,t.id ASC LIMIT ?5")?;
        let mut items=statement.query_map(params![query, i64::from(after.is_some()),stamp,key,(limit+1) as i64],summary_row)?.collect::<Result<Vec<_>,_>>()?;
        let more=items.len()>limit;
        items.truncate(limit);
        let next_cursor=if more { let last=items.last().expect("nonempty page"); Some(self.encode_cursor(revision as u64,"threads",&query,0,last.last_timestamp_ms,last.id)?) } else {None};
        Ok(ThreadPage {revision:revision as u64,selected_thread:selected.map(|v|v as u64),items,next_cursor})
    }

    pub fn messages(&self, thread: u64, cursor: Option<&str>, limit: usize) -> Result<MessagePage, StorageError> {
        check_page(limit)?; let thread_id=positive(thread)?;
        let tx=self.connection.unchecked_transaction()?;
        let (revision,_,_)=metadata(&tx)?;
        let summary=thread_summary(&tx,thread_id)?;
        let after=self.cursor(cursor,revision as u64,"messages","",thread)?;
        let before=after.as_ref().map_or(i64::MAX,|c|c.key as i64);
        let mut statement=tx.prepare("SELECT id,ordinal FROM messages WHERE thread_id=?1 AND ordinal<?2 ORDER BY ordinal DESC LIMIT ?3")?;
        let mut keys=statement.query_map(params![thread_id,before,(limit+1) as i64],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?.collect::<Result<Vec<_>,_>>()?;
        let more=keys.len()>limit; keys.truncate(limit);
        let next_cursor=if more {Some(self.encode_cursor(revision as u64,"messages","",thread,0,keys.last().expect("nonempty page").1 as u64)?)}else{None};
        let mut items=keys.iter().map(|(id,_)|message(&tx,thread_id,*id)).collect::<Result<Vec<_>,_>>()?; items.reverse();
        Ok(MessagePage{revision:revision as u64,thread:summary,items,next_cursor})
    }

    /// The IMMEDIATE transaction checks revision under the write lock. Errors
    /// roll back every row and metadata change; a Commit is exposed only after
    /// SQLite has durably committed it.
    pub fn apply(&mut self, expected_revision: u64, mutation: Mutation) -> Result<Commit, StorageError> {
        let expected=positive(expected_revision)?;
        let tx=self.connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (revision,_,next_id)=metadata(&tx)?;
        if expected!=revision {return Err(StorageError::new("revision_stale","Conversation revision changed; reload before retrying"));}
        let next_revision=revision.checked_add(1).ok_or_else(||StorageError::new("storage_exhausted","Conversation revision exhausted"))?;
        let mut changed_thread=None; let mut changed_message=None;
        match mutation {
            Mutation::Select{thread}=>{let id=positive(thread)?;thread_summary(&tx,id)?;tx.execute("UPDATE threads SET unread_count=0 WHERE id=?1",[id])?;tx.execute("UPDATE meta SET selected_thread=?1 WHERE singleton=1",[id])?;changed_thread=Some(id);}
            Mutation::CloseThread=>{tx.execute("UPDATE meta SET selected_thread=NULL WHERE singleton=1",[])?;}
            Mutation::SetDraft{thread,text}=>{let id=positive(thread)?;thread_summary(&tx,id)?;tx.execute("UPDATE threads SET draft=?1 WHERE id=?2",params![text,id])?;changed_thread=Some(id);}
            Mutation::Send{thread,text,now_ms}=>{
                let body=text.trim();if body.is_empty(){return Err(rejected(CoreError::EmptyMessage));}
                if body.chars().count()>MAX_MESSAGE_CHARS{return Err(rejected(CoreError::MessageTooLong{max_chars:MAX_MESSAGE_CHARS}));}
                let id=positive(thread)?;let summary=thread_summary(&tx,id)?;
                let now=integer(now_ms)?;let timestamp=now.max(summary.last_timestamp_ms as i64);
                let following=next_id.checked_add(1).ok_or_else(||StorageError::new("action_rejected","Message ID space exhausted"))?;
                let ordinal:i64=tx.query_row("SELECT coalesce(max(ordinal),0)+1 FROM messages WHERE thread_id=?1",[id],|r|r.get(0))?;
                tx.execute("INSERT INTO messages(id,thread_id,ordinal,body,search_body,outgoing,timestamp_ms,status) VALUES(?1,?2,?3,?4,?5,1,?6,1)",params![next_id,id,ordinal,body,body.to_lowercase(),timestamp])?;
                tx.execute("UPDATE threads SET draft='',preview=?1,last_timestamp_ms=?2 WHERE id=?3",params![body,timestamp,id])?;
                tx.execute("UPDATE meta SET next_message_id=?1 WHERE singleton=1",[following])?;
                changed_thread=Some(id);changed_message=Some(message(&tx,id,next_id)?);
            }
            Mutation::ToggleReaction{thread,message:message_id,emoji}=>{
                if emoji.is_empty()||emoji.chars().count()>16||emoji.chars().any(|c|c.is_whitespace()||c.is_control()){return Err(rejected(CoreError::InvalidReaction));}
                let id=positive(thread)?;let mid=positive(message_id)?;thread_summary(&tx,id)?;message(&tx,id,mid)?;
                let old:Option<(i64,bool)>=tx.query_row("SELECT count,reacted_by_me FROM reactions WHERE message_id=?1 AND emoji=?2",params![mid,emoji],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
                match old {
                    Some((1,true))=>{tx.execute("DELETE FROM reactions WHERE message_id=?1 AND emoji=?2",params![mid,emoji])?;}
                    Some((count,true))=>{tx.execute("UPDATE reactions SET count=?1,reacted_by_me=0 WHERE message_id=?2 AND emoji=?3",params![count-1,mid,emoji])?;}
                    Some((count,false))=>{if count>=u32::MAX as i64{return Err(StorageError::new("action_rejected","Reaction count exhausted"));}tx.execute("UPDATE reactions SET count=?1,reacted_by_me=1 WHERE message_id=?2 AND emoji=?3",params![count+1,mid,emoji])?;}
                    None=>{let ordinal:i64=tx.query_row("SELECT coalesce(max(ordinal),0)+1 FROM reactions WHERE message_id=?1",[mid],|r|r.get(0))?;tx.execute("INSERT INTO reactions(message_id,emoji,ordinal,count,reacted_by_me) VALUES(?1,?2,?3,1,1)",params![mid,emoji,ordinal])?;}
                }
                changed_thread=Some(id);changed_message=Some(message(&tx,id,mid)?);
            }
        }
        tx.execute("UPDATE meta SET revision=?1 WHERE singleton=1",[next_revision])?;
        let (_,selected,_)=metadata(&tx)?;
        let thread=changed_thread.map(|id|thread_summary(&tx,id)).transpose()?;
        let result=Commit{revision:next_revision as u64,selected_thread:selected.map(|v|v as u64),thread,message:changed_message};
        tx.commit()?;
        Ok(result)
    }

    fn cursor(&self,raw:Option<&str>,revision:u64,kind:&str,query:&str,thread:u64)->Result<Option<Cursor>,StorageError>{
        let Some(raw)=raw else{return Ok(None)};
        if raw.len()>16_384{return Err(StorageError::new("cursor_invalid","Invalid page cursor"));}
        let cursor:Cursor=serde_json::from_str(raw).map_err(|_|StorageError::new("cursor_invalid","Invalid page cursor"))?;
        if cursor.owner!=self.owner||cursor.incarnation!=self.incarnation||cursor.kind!=kind||cursor.query!=query||cursor.thread!=thread||cursor.key==0||cursor.key>i64::MAX as u64||cursor.timestamp>i64::MAX as u64{return Err(StorageError::new("cursor_invalid","Page cursor belongs to another query or database"));}
        if cursor.revision!=revision{return Err(StorageError::new("revision_stale","Page cursor is stale; reload the first page"));}
        Ok(Some(cursor))
    }
    fn encode_cursor(&self,revision:u64,kind:&str,query:&str,thread:u64,timestamp:u64,key:u64)->Result<String,StorageError>{serde_json::to_string(&Cursor{owner:self.owner.clone(),incarnation:self.incarnation.clone(),revision,kind:kind.into(),query:query.into(),thread,timestamp,key}).map_err(|e|StorageError::new("storage_error",e.to_string()))}
}

fn rejected(e:CoreError)->StorageError{StorageError::new("action_rejected",e.to_string())}
fn integer(value:u64)->Result<i64,StorageError>{i64::try_from(value).map_err(|_|StorageError::new("input_invalid","Value exceeds SQLite integer range"))}
fn positive(value:u64)->Result<i64,StorageError>{if value==0{return Err(StorageError::new("input_invalid","IDs and revisions must be nonzero"));}integer(value)}
fn check_page(limit:usize)->Result<(),StorageError>{if !(1..=100).contains(&limit){return Err(StorageError::new("input_invalid","Page size must be between 1 and 100"));}Ok(())}
fn check_owner(owner:&str)->Result<(),StorageError>{if owner.is_empty()||owner.chars().count()>128||owner.chars().any(char::is_control){return Err(StorageError::new("input_invalid","Invalid conversation owner"));}Ok(())}
fn metadata(c:&Connection)->Result<(i64,Option<i64>,i64),StorageError>{Ok(c.query_row("SELECT revision,selected_thread,next_message_id FROM meta WHERE singleton=1 AND complete=1",[],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?)}
fn summary_row(r:&rusqlite::Row<'_>)->rusqlite::Result<ThreadSummary>{Ok(ThreadSummary{id:r.get::<_,i64>(0)? as u64,title:r.get(1)?,initials:r.get(2)?,color:r.get(3)?,online:r.get(4)?,unread_count:r.get(5)?,draft:r.get(6)?,preview:r.get(7)?,last_timestamp_ms:r.get::<_,i64>(8)? as u64})}
fn thread_summary(c:&Connection,id:i64)->Result<ThreadSummary,StorageError>{c.query_row("SELECT id,title,initials,color,online,unread_count,draft,preview,last_timestamp_ms FROM threads WHERE id=?1",[id],summary_row).optional()?.ok_or_else(||rejected(CoreError::UnknownThread(id as u64)))}
fn message(c:&Connection,thread:i64,id:i64)->Result<Message,StorageError>{
    let mut value=c.query_row("SELECT id,body,outgoing,timestamp_ms,status FROM messages WHERE thread_id=?1 AND id=?2",params![thread,id],|r|Ok(Message{id:r.get::<_,i64>(0)? as u64,body:r.get(1)?,outgoing:r.get(2)?,timestamp_ms:r.get::<_,i64>(3)? as u64,status:if r.get::<_,i64>(4)?==1{MessageStatus::LocalOnly}else{MessageStatus::Received},reactions:Vec::new()})).optional()?.ok_or_else(||rejected(CoreError::UnknownMessage(id as u64)))?;
    value.reactions=c.prepare("SELECT emoji,count,reacted_by_me FROM reactions WHERE message_id=?1 ORDER BY ordinal")?.query_map([id],|r|Ok(Reaction{emoji:r.get(0)?,count:r.get(1)?,reacted_by_me:r.get(2)?}))?.collect::<Result<Vec<_>,_>>()?;Ok(value)
}
fn check_sqlite_range(store:&ChatStore)->Result<(),StorageError>{
    positive(store.next_message_id)?;if let Some(id)=store.selected_thread{positive(id)?;}
    for thread in &store.threads{positive(thread.id)?;integer(thread.messages.len() as u64)?;for message in &thread.messages{positive(message.id)?;integer(message.timestamp_ms)?;integer(message.reactions.len() as u64)?;}}
    Ok(())
}
fn import(connection:&mut Connection,owner:&str,incarnation:&str,store:&ChatStore)->Result<(),StorageError>{
    let tx=connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch("CREATE TABLE meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),owner TEXT NOT NULL,incarnation TEXT NOT NULL,revision INTEGER NOT NULL CHECK(revision>0),selected_thread INTEGER REFERENCES threads(id),next_message_id INTEGER NOT NULL CHECK(next_message_id>0),complete INTEGER NOT NULL CHECK(complete=1)) STRICT;
CREATE TABLE threads(id INTEGER PRIMARY KEY CHECK(id>0),title TEXT NOT NULL CHECK(length(trim(title))>0),search_title TEXT NOT NULL,initials TEXT NOT NULL,color INTEGER NOT NULL CHECK(color BETWEEN 0 AND 4294967295),online INTEGER NOT NULL CHECK(online IN(0,1)),unread_count INTEGER NOT NULL CHECK(unread_count BETWEEN 0 AND 4294967295),draft TEXT NOT NULL,preview TEXT NOT NULL,last_timestamp_ms INTEGER NOT NULL CHECK(last_timestamp_ms>=0)) STRICT;
CREATE TABLE messages(id INTEGER PRIMARY KEY CHECK(id>0),thread_id INTEGER NOT NULL REFERENCES threads(id),ordinal INTEGER NOT NULL CHECK(ordinal>0),body TEXT NOT NULL,search_body TEXT NOT NULL,outgoing INTEGER NOT NULL CHECK(outgoing IN(0,1)),timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0),status INTEGER NOT NULL CHECK(status IN(0,1) AND status=outgoing),UNIQUE(thread_id,ordinal)) STRICT;
CREATE TABLE reactions(message_id INTEGER NOT NULL REFERENCES messages(id),emoji TEXT NOT NULL,ordinal INTEGER NOT NULL CHECK(ordinal>0),count INTEGER NOT NULL CHECK(count BETWEEN 1 AND 4294967295),reacted_by_me INTEGER NOT NULL CHECK(reacted_by_me IN(0,1)),PRIMARY KEY(message_id,emoji),UNIQUE(message_id,ordinal)) STRICT;
CREATE INDEX thread_order ON threads(last_timestamp_ms DESC,id ASC);
CREATE INDEX message_page ON messages(thread_id,ordinal DESC);")?;
    for thread in &store.threads{
        tx.execute("INSERT INTO threads(id,title,search_title,initials,color,online,unread_count,draft,preview,last_timestamp_ms) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",params![thread.id as i64,thread.title,thread.title.to_lowercase(),thread.initials,thread.color,thread.online,thread.unread_count,thread.draft,thread.preview(),thread.last_message().map_or(0,|m|m.timestamp_ms) as i64])?;
        for (ordinal,message) in thread.messages.iter().enumerate(){
            tx.execute("INSERT INTO messages(id,thread_id,ordinal,body,search_body,outgoing,timestamp_ms,status) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",params![message.id as i64,thread.id as i64,(ordinal+1) as i64,message.body,message.body.to_lowercase(),message.outgoing,message.timestamp_ms as i64,i64::from(message.status==MessageStatus::LocalOnly)])?;
            for (ordinal,reaction) in message.reactions.iter().enumerate(){tx.execute("INSERT INTO reactions(message_id,emoji,ordinal,count,reacted_by_me) VALUES(?1,?2,?3,?4,?5)",params![message.id as i64,reaction.emoji,(ordinal+1) as i64,reaction.count,reaction.reacted_by_me])?;}
        }
    }
    tx.execute("INSERT INTO meta(singleton,owner,incarnation,revision,selected_thread,next_message_id,complete) VALUES(1,?1,?2,1,?3,?4,1)",params![owner,incarnation,store.selected_thread.map(|v|v as i64),store.next_message_id as i64])?;
    tx.pragma_update(None,"application_id",APPLICATION_ID)?;tx.pragma_update(None,"user_version",DATABASE_VERSION)?;
    tx.commit()?;Ok(())
}
fn parent(path:&Path)->&Path{path.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."))}
fn sibling_suffix(path:&Path,suffix:&str)->PathBuf{let mut name=path.as_os_str().to_os_string();name.push(suffix);PathBuf::from(name)}
fn unique_sibling(path:&Path,kind:&str)->Result<PathBuf,StorageError>{let file=path.file_name().ok_or_else(||StorageError::new("input_invalid","Database path must name a file"))?;let mut name=file.to_os_string();name.push(format!(".{kind}.{}.{}",std::process::id(),NEXT_FILE.fetch_add(1,Ordering::Relaxed)));Ok(parent(path).join(name))}
fn sync_directory(path:&Path)->Result<(),StorageError>{#[cfg(unix)]fs::File::open(path)?.sync_all()?;Ok(())}

/// Publish operations are injectable so failures exercise real rollback files.
trait PublishIo {
    fn reserve(&self,path:&Path)->Result<fs::File,StorageError>;
    fn copy_new(&self,source:&Path,destination:&Path)->Result<(),StorageError>;
    fn rename(&self,source:&Path,destination:&Path)->Result<(),StorageError>;
    fn sync_directory(&self,path:&Path)->Result<(),StorageError>;
}
struct RealPublishIo;
impl PublishIo for RealPublishIo {
    fn reserve(&self,path:&Path)->Result<fs::File,StorageError>{Ok(fs::OpenOptions::new().write(true).create_new(true).open(path)?)}
    fn copy_new(&self,source:&Path,destination:&Path)->Result<(),StorageError>{
        let mut input=fs::File::open(source)?;
        let mut output=self.reserve(destination)?;
        let copied=(||->std::io::Result<()>{std::io::copy(&mut input,&mut output)?;output.sync_all()})();
        if copied.is_err(){drop(output);let _=fs::remove_file(destination);}
        copied.map_err(Into::into)
    }
    fn rename(&self,source:&Path,destination:&Path)->Result<(),StorageError>{Ok(fs::rename(source,destination)?)}
    fn sync_directory(&self,path:&Path)->Result<(),StorageError>{sync_directory(path)}
}
#[cfg(unix)]
fn same_file(left:&fs::Metadata,right:&fs::Metadata)->bool{use std::os::unix::fs::MetadataExt;left.dev()==right.dev() && left.ino()==right.ino()}
#[cfg(not(unix))]
fn same_file(left:&fs::Metadata,right:&fs::Metadata)->bool{left.is_file() && right.is_file() && left.len()==right.len() && left.created().ok()==right.created().ok()}

#[cfg(test)]
mod failure_tests {
    use super::*;
    use std::cell::Cell;

    fn test_directory(label:&str)->PathBuf{
        let directory=std::env::temp_dir().join(format!("messengpui-{label}-{}-{}",std::process::id(),NEXT_FILE.fetch_add(1,Ordering::Relaxed)));
        fs::create_dir(&directory).unwrap();directory
    }
    struct FaultPublishIo { destination:PathBuf, conflict:bool, fail_copy:Cell<bool>, fail_rename:Cell<bool>, fail_sync:Cell<bool> }
    impl PublishIo for FaultPublishIo {
        fn reserve(&self,path:&Path)->Result<fs::File,StorageError>{
            if self.conflict && path==self.destination {fs::write(path,b"unrelated concurrent database")?;}
            RealPublishIo.reserve(path)
        }
        fn copy_new(&self,source:&Path,destination:&Path)->Result<(),StorageError>{
            if self.fail_copy.replace(false){return Err(std::io::Error::from_raw_os_error(13).into());}
            RealPublishIo.copy_new(source,destination)
        }
        fn rename(&self,source:&Path,destination:&Path)->Result<(),StorageError>{
            if destination==self.destination && self.fail_rename.replace(false){return Err(std::io::Error::from_raw_os_error(13).into());}
            RealPublishIo.rename(source,destination)
        }
        fn sync_directory(&self,path:&Path)->Result<(),StorageError>{
            if self.fail_sync.replace(false){return Err(std::io::Error::from_raw_os_error(13).into());}
            RealPublishIo.sync_directory(path)
        }
    }
    fn faults(path:&Path)->FaultPublishIo{FaultPublishIo{destination:path.to_owned(),conflict:false,fail_copy:Cell::new(false),fail_rename:Cell::new(false),fail_sync:Cell::new(false)}}

    #[test]
    fn exclusive_import_reservation_does_not_replace_a_concurrent_file_and_sync_failure_rolls_back(){
        let directory=test_directory("sqlite-reservation");let path=directory.join("chat.sqlite");
        let mut io=faults(&path);io.conflict=true;
        assert!(SqliteStore::publish_with(&path,"owner",&ChatStore::demo(),false,&io).is_err());
        assert_eq!(fs::read(&path).unwrap(),b"unrelated concurrent database");
        fs::remove_file(&path).unwrap();let io=faults(&path);io.fail_sync.set(true);
        assert!(SqliteStore::publish_with(&path,"owner",&ChatStore::demo(),false,&io).is_err());
        assert!(!path.exists());
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn recovery_copy_and_rename_failures_keep_previous_database_and_all_journal_bytes(){
        let directory=test_directory("sqlite-copy-rollback");let path=directory.join("chat.sqlite");
        let mut store=SqliteStore::open(&path,"owner",None,true).unwrap();
        store.apply(1,Mutation::SetDraft{thread:1,text:"retained".into()}).unwrap();drop(store);
        let original=fs::read(&path).unwrap();
        for suffix in ["-journal","-wal","-shm"]{fs::write(sibling_suffix(&path,suffix),format!("original {suffix}")).unwrap();}
        let io=faults(&path);io.fail_copy.set(true);
        assert!(SqliteStore::publish_with(&path,"owner",&ChatStore::demo(),true,&io).is_err());
        assert_eq!(fs::read(&path).unwrap(),original);
        assert!(!sibling_suffix(&path,".reset-pending").exists());
        let io=faults(&path);io.fail_rename.set(true);
        assert!(SqliteStore::publish_with(&path,"owner",&ChatStore::demo(),true,&io).is_err());
        assert_eq!(fs::read(&path).unwrap(),original);
        for suffix in ["-journal","-wal","-shm"]{assert_eq!(fs::read(sibling_suffix(&path,suffix)).unwrap(),format!("original {suffix}").as_bytes());}
        assert!(!sibling_suffix(&path,".reset-pending").exists());
        for suffix in ["-journal","-wal","-shm"]{fs::remove_file(sibling_suffix(&path,suffix)).unwrap();}
        let reopened=SqliteStore::open(&path,"owner",None,false).unwrap();assert_eq!(reopened.messages(1,None,2).unwrap().thread.draft,"retained");drop(reopened);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    #[cfg(all(target_os="linux",target_arch="x86_64"))]
    fn import_reset_and_rollback_work_when_the_kernel_denies_all_hard_links(){
        // Apply a per-thread seccomp policy matching Android's observed EACCES.
        // Prove the policy is active with real link/linkat syscalls, then exercise
        // the production filesystem code, including injected promotion rollback.
        std::thread::spawn(||{
            #[repr(C)]struct Filter{code:u16,jt:u8,jf:u8,k:u32}
            #[repr(C)]struct Program{len:u16,filter:*const Filter}
            unsafe extern "C"{fn prctl(option:i32,...)->i32;fn linkat(olddir:i32,old:*const std::ffi::c_char,newdir:i32,new:*const std::ffi::c_char,flags:i32)->i32;}
            let filters=[Filter{code:0x20,jt:0,jf:0,k:0},Filter{code:0x15,jt:0,jf:1,k:86},Filter{code:0x06,jt:0,jf:0,k:0x0005_0000|13},Filter{code:0x15,jt:0,jf:1,k:265},Filter{code:0x06,jt:0,jf:0,k:0x0005_0000|13},Filter{code:0x06,jt:0,jf:0,k:0x7fff_0000}];
            let program=Program{len:filters.len() as u16,filter:filters.as_ptr()};
            unsafe{assert_eq!(prctl(38,1u64,0u64,0u64,0u64),0);assert_eq!(prctl(22,2u64,&program as *const Program),0);}
            let directory=test_directory("sqlite-no-links");let source=directory.join("source");fs::write(&source,b"bytes").unwrap();let target=directory.join("link");
            assert_eq!(fs::hard_link(&source,&target).unwrap_err().raw_os_error(),Some(13));
            let old=std::ffi::CString::new(source.to_str().unwrap()).unwrap();let new=std::ffi::CString::new(target.to_str().unwrap()).unwrap();
            unsafe{assert_eq!(linkat(-100,old.as_ptr(),-100,new.as_ptr(),0),-1);}assert_eq!(std::io::Error::last_os_error().raw_os_error(),Some(13));
            let path=directory.join("chat.sqlite");let mut store=SqliteStore::open(&path,"owner",None,true).unwrap();
            store.apply(1,Mutation::SetDraft{thread:1,text:"before reset".into()}).unwrap();drop(store);
            let original=fs::read(&path).unwrap();let io=faults(&path);io.fail_rename.set(true);
            assert!(SqliteStore::publish_with(&path,"owner",&ChatStore::demo(),true,&io).is_err());assert_eq!(fs::read(&path).unwrap(),original);
            let store=SqliteStore::reset(&path,"owner").unwrap();assert_eq!(store.revision().unwrap(),1);drop(store);
            assert!(fs::read_dir(&directory).unwrap().any(|entry|entry.unwrap().file_name().to_string_lossy().contains("recovery")));
            fs::remove_dir_all(directory).unwrap();
        }).join().unwrap();
    }

    #[test]
    fn sqlite_full_rolls_back_draft_and_revision_and_keeps_database_readable() {
        let directory=std::env::temp_dir().join(format!("messengpui-sqlite-full-{}-{}",std::process::id(),NEXT_FILE.fetch_add(1,Ordering::Relaxed)));
        fs::create_dir(&directory).unwrap();
        let path=directory.join("chat.sqlite");
        let mut database=SqliteStore::open(&path,"test-owner",None,true).unwrap();
        database.apply(1,Mutation::SetDraft{thread:1,text:"keep this draft".into()}).unwrap();
        let pages:i64=database.connection.pragma_query_value(None,"page_count",|row|row.get(0)).unwrap();
        database.connection.pragma_update(None,"max_page_count",pages).unwrap();
        let error=database.apply(2,Mutation::SetDraft{thread:1,text:"x".repeat(1_000_000)}).unwrap_err();
        assert_eq!(error.code(),"storage_error");
        assert!(error.to_string().contains("full"));
        assert_eq!(database.revision().unwrap(),2);
        assert_eq!(database.messages(1,None,2).unwrap().thread.draft,"keep this draft");
        drop(database);
        let database=SqliteStore::open(&path,"test-owner",None,false).unwrap();
        assert_eq!(database.revision().unwrap(),2);
        assert_eq!(database.messages(1,None,2).unwrap().thread.draft,"keep this draft");
        drop(database);
        fs::remove_dir_all(directory).unwrap();
    }
}
