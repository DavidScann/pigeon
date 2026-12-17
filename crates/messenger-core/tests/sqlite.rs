#![cfg(feature = "sqlite")]
use messenger_core::{ChatStore, MessageStatus, MAX_MESSAGE_CHARS, sqlite::{Mutation, SqliteStore}};
use rusqlite::Connection;
use std::{fs,path::{Path,PathBuf},sync::atomic::{AtomicU64,Ordering}};
static NEXT:AtomicU64=AtomicU64::new(1);
struct Directory(PathBuf);
impl Directory{fn new()->Self{let p=std::env::temp_dir().join(format!("messengpui-sqlite-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));fs::create_dir(&p).unwrap();Self(p)}fn path(&self)->PathBuf{self.0.join("chat.sqlite")}}
impl Drop for Directory{fn drop(&mut self){let _=fs::remove_dir_all(&self.0);}}
fn open(path:&Path)->SqliteStore{SqliteStore::open(path,"local-demo",None,true).unwrap()}
fn json(store:&ChatStore)->Vec<u8>{store.to_snapshot_json().unwrap()}

#[test]
fn legacy_import_preserves_every_domain_field_search_and_insertion_order(){
 let dir=Directory::new();let path=dir.path();let mut fixture=ChatStore::demo();
 fixture.threads[0].title="İSTANBUL ÉCLAIR".into();fixture.threads[0].draft="unsent\n text".into();fixture.open_thread(1).unwrap();
 fixture.toggle_reaction(1,1,"☕").unwrap();fixture.threads[0].messages[0].reactions[0].count=4;
 // IDs intentionally differ from insertion order and timestamps tie.
 let time=fixture.threads[0].messages[2].timestamp_ms;
 fixture.threads[0].messages.swap(0,2);for m in &mut fixture.threads[0].messages{m.timestamp_ms=time;}
 let bytes=json(&fixture);let legacy=dir.0.join("legacy.json");fs::write(&legacy,&bytes).unwrap();
 let db=SqliteStore::open(&path,"local-demo",Some(&bytes),false).unwrap();
 assert_eq!(fs::read(legacy).unwrap(),bytes);
 let page=db.threads("",None,100).unwrap();assert_eq!(page.selected_thread,Some(1));
 assert_eq!(page.items.iter().map(|t|t.id).collect::<Vec<_>>(),fixture.filtered_threads("").iter().map(|t|t.id).collect::<Vec<_>>());
 for source in &fixture.threads{let actual=db.messages(source.id,None,100).unwrap();assert_eq!(actual.items,source.messages);assert_eq!(actual.thread.draft,source.draft);assert_eq!(actual.thread.title,source.title);assert_eq!(actual.thread.initials,source.initials);assert_eq!(actual.thread.color,source.color);assert_eq!(actual.thread.online,source.online);assert_eq!(actual.thread.unread_count,source.unread_count);assert_eq!(actual.thread.preview,source.preview());}
 for query in [" i\u{307}stanbul ","ÉCLAIR","coffee","TRACK FOUR","%","_"]{assert_eq!(db.threads(query,None,100).unwrap().items.iter().map(|t|t.id).collect::<Vec<_>>(),fixture.filtered_threads(query).iter().map(|t|t.id).collect::<Vec<_>>());}
 drop(db);let db=SqliteStore::open(&path,"local-demo",Some(b"corrupt ignored once imported"),false).unwrap();assert_eq!(db.messages(1,None,100).unwrap().items,fixture.threads[0].messages);
}

#[test]
fn stable_cursor_pages_cover_ties_without_duplicates_and_reject_staleness(){
 let dir=Directory::new();let mut fixture=ChatStore::demo();for thread in &mut fixture.threads{for m in &mut thread.messages{m.timestamp_ms=10;}}
 let mut db=SqliteStore::open(&dir.path(),"owner",Some(&json(&fixture)),false).unwrap();let first=db.threads("",None,2).unwrap();let cursor=first.next_cursor.clone().unwrap();
 let mut ids=first.items.iter().map(|t|t.id).collect::<Vec<_>>();let mut next=first.next_cursor;
 while let Some(cursor)=next{let page=db.threads("",Some(&cursor),2).unwrap();ids.extend(page.items.iter().map(|t|t.id));next=page.next_cursor;}
 assert_eq!(ids,vec![1,2,3,4,5,6,7]);
 assert_eq!(db.threads("other",Some(&cursor),2).unwrap_err().code(),"cursor_invalid");
 let messages=db.messages(1,None,2).unwrap();assert_eq!(messages.items.iter().map(|m|m.id).collect::<Vec<_>>(),vec![2,3]);let mc=messages.next_cursor.unwrap();assert_eq!(db.messages(1,Some(&mc),2).unwrap().items[0].id,1);
 assert_eq!(db.messages(2,Some(&mc),2).unwrap_err().code(),"cursor_invalid");
 db.apply(1,Mutation::SetDraft{thread:1,text:"draft".into()}).unwrap();assert_eq!(db.threads("",Some(&cursor),2).unwrap_err().code(),"revision_stale");assert_eq!(db.messages(1,Some(&mc),2).unwrap_err().code(),"revision_stale");
 assert_eq!(db.apply(1,Mutation::CloseThread).unwrap_err().code(),"revision_stale");
 for n in [0,101]{assert_eq!(db.threads("",None,n).unwrap_err().code(),"input_invalid");assert_eq!(db.messages(1,None,n).unwrap_err().code(),"input_invalid");}
 assert_eq!(db.threads(&"x".repeat(2_001),None,10).unwrap_err().code(),"input_invalid");
}

#[test]
fn all_mutations_commit_incrementally_and_survive_reopen(){
 let dir=Directory::new();let path=dir.path();let mut db=open(&path);
 let first=db.apply(1,Mutation::Select{thread:1}).unwrap();assert_eq!(first.revision,2);assert_eq!(first.selected_thread,Some(1));assert_eq!(first.thread.unwrap().unread_count,0);
 db.apply(2,Mutation::SetDraft{thread:1,text:" draft ".into()}).unwrap();
 let sent=db.apply(3,Mutation::Send{thread:1,text:"  local message\nnow  ".into(),now_ms:1}).unwrap();assert_eq!(sent.revision,4);let sent=sent.message.unwrap();assert_eq!(sent.body,"local message\nnow");assert_eq!(sent.status,MessageStatus::LocalOnly);assert!(sent.outgoing);assert_eq!(sent.timestamp_ms,ChatStore::demo().thread(1).unwrap().last_message().unwrap().timestamp_ms);
 assert_eq!(db.messages(1,None,100).unwrap().thread.draft,"");
 let liked=db.apply(4,Mutation::ToggleReaction{thread:1,message:sent.id,emoji:"☕".into()}).unwrap();assert_eq!(liked.message.unwrap().reactions[0].count,1);
 let unlike=db.apply(5,Mutation::ToggleReaction{thread:1,message:sent.id,emoji:"☕".into()}).unwrap();assert!(unlike.message.unwrap().reactions.is_empty());
 db.apply(6,Mutation::CloseThread).unwrap();drop(db);
 let db=SqliteStore::open(&path,"local-demo",None,false).unwrap();assert_eq!(db.revision().unwrap(),7);assert_eq!(db.threads("local message",None,10).unwrap().items[0].id,1);assert_eq!(db.threads("",None,10).unwrap().selected_thread,None);assert_eq!(db.messages(1,None,1).unwrap().items[0],sent);
 // Durable source contains relational data only, not serialized snapshots.
 let raw=Connection::open(path).unwrap();assert_eq!(raw.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0)).unwrap(),19);assert_eq!(raw.query_row("SELECT count(*) FROM sqlite_schema WHERE type='table'",[],|r|r.get::<_,i64>(0)).unwrap(),4);
}

#[test]
fn rejected_actions_and_sql_failure_roll_back_every_row_and_revision(){
 let dir=Directory::new();let path=dir.path();let mut db=open(&path);db.apply(1,Mutation::SetDraft{thread:1,text:"keep".into()}).unwrap();
 for mutation in [Mutation::Send{thread:1,text:" \n".into(),now_ms:2},Mutation::Send{thread:1,text:"x".repeat(MAX_MESSAGE_CHARS+1),now_ms:2},Mutation::ToggleReaction{thread:1,message:1,emoji:"bad emoji".into()},Mutation::Select{thread:999}]{assert_eq!(db.apply(2,mutation).unwrap_err().code(),"action_rejected");assert_eq!(db.revision().unwrap(),2);assert_eq!(db.messages(1,None,100).unwrap().thread.draft,"keep");}
 let raw=Connection::open(&path).unwrap();raw.execute_batch("CREATE TRIGGER fail_revision BEFORE UPDATE OF revision ON meta BEGIN SELECT RAISE(ABORT,'injected commit barrier'); END;").unwrap();
 assert_eq!(db.apply(2,Mutation::Send{thread:1,text:"must roll back".into(),now_ms:2}).unwrap_err().code(),"storage_error");
 assert_eq!(db.revision().unwrap(),2);let page=db.messages(1,None,100).unwrap();assert_eq!(page.items.len(),3);assert_eq!(page.thread.draft,"keep");assert!(db.threads("must roll back",None,10).unwrap().items.is_empty());
 raw.execute_batch("DROP TRIGGER fail_revision").unwrap();drop(raw);drop(db);let mut db=SqliteStore::open(&path,"local-demo",None,false).unwrap();assert_eq!(db.apply(2,Mutation::Send{thread:1,text:"retry succeeds".into(),now_ms:2}).unwrap().message.unwrap().id,19);
}

#[test]
fn database_ownership_concurrent_revision_and_reset_incarnation_are_enforced(){
 let dir=Directory::new();let path=dir.path();let mut first=open(&path);let mut second=SqliteStore::open(&path,"local-demo",None,false).unwrap();
 assert_eq!(SqliteStore::open(&path,"another-owner",None,true).err().unwrap().code(),"owner_mismatch");assert_eq!(SqliteStore::reset(&path,"another-owner").err().unwrap().code(),"owner_mismatch");
 let cursor=first.threads("",None,2).unwrap().next_cursor.unwrap();first.apply(1,Mutation::SetDraft{thread:1,text:"newer".into()}).unwrap();assert_eq!(second.apply(1,Mutation::Send{thread:1,text:"stale".into(),now_ms:4}).unwrap_err().code(),"revision_stale");assert_eq!(second.revision().unwrap(),2);
 drop(first);drop(second);let db=SqliteStore::reset(&path,"local-demo").unwrap();assert_eq!(db.revision().unwrap(),1);assert_eq!(db.threads("",Some(&cursor),2).unwrap_err().code(),"cursor_invalid");assert!(fs::read_dir(&dir.0).unwrap().any(|p|p.unwrap().file_name().to_string_lossy().contains(".recovery.")));
}

#[test]
fn import_corruption_schema_and_disk_errors_never_seed_or_replace_bytes(){
 let dir=Directory::new();let path=dir.path();let bad=b"broken snapshot";assert_eq!(SqliteStore::open(&path,"owner",Some(bad),true).err().unwrap().code(),"import_invalid");assert!(!path.exists());
 assert_eq!(SqliteStore::open(&path,"owner",None,false).err().unwrap().code(),"storage_missing");
 fs::write(&path,b"broken database bytes").unwrap();let bytes=fs::read(&path).unwrap();assert!(SqliteStore::open(&path,"owner",None,true).is_err());assert_eq!(fs::read(&path).unwrap(),bytes);
 let db=SqliteStore::reset(&path,"owner").unwrap();drop(db);let backup=fs::read_dir(&dir.0).unwrap().map(|p|p.unwrap().path()).find(|p|p.to_string_lossy().contains(".recovery.")).unwrap();assert_eq!(fs::read(backup).unwrap(),bytes);
 let raw=Connection::open(&path).unwrap();raw.pragma_update(None,"user_version",999).unwrap();drop(raw);let bytes=fs::read(&path).unwrap();assert_eq!(SqliteStore::open(&path,"owner",None,true).err().unwrap().code(),"schema_unsupported");assert_eq!(fs::read(&path).unwrap(),bytes);
 let missing=dir.0.join("missing").join("db");assert!(SqliteStore::open(&missing,"owner",None,true).is_err());assert!(!missing.exists());
 let obstruction=dir.0.join("directory.sqlite");fs::create_dir(&obstruction).unwrap();assert!(SqliteStore::reset(&obstruction,"owner").is_err());assert!(obstruction.is_dir());
}

#[test]
fn invalid_integer_import_and_reset_sidecars_preserve_recovery_material(){
 let dir=Directory::new();let path=dir.path();let mut value=serde_json::to_value(ChatStore::demo()).unwrap();value["threads"][0]["id"]=serde_json::json!(u64::MAX);let bytes=serde_json::to_vec(&serde_json::json!({"version":1,"store":value})).unwrap();assert_eq!(SqliteStore::open(&path,"owner",Some(&bytes),false).err().unwrap().code(),"input_invalid");assert!(!path.exists());
 let db=open(&path);drop(db);let original=fs::read(&path).unwrap();let sidecar=PathBuf::from(format!("{}-journal",path.display()));fs::write(&sidecar,b"hot recovery bytes").unwrap();let db=SqliteStore::reset(&path,"local-demo").unwrap();assert_eq!(db.revision().unwrap(),1);drop(db);assert!(!sidecar.exists());let recovery=fs::read_dir(&dir.0).unwrap().map(|p|p.unwrap().path()).find(|p|p.to_string_lossy().contains(".recovery.")&&!p.to_string_lossy().ends_with("-journal")).unwrap();assert_eq!(fs::read(&recovery).unwrap(),original);assert_eq!(fs::read(PathBuf::from(format!("{}-journal",recovery.display()))).unwrap(),b"hot recovery bytes");
 let marker=PathBuf::from(format!("{}.reset-pending",path.display()));fs::write(&marker,b"").unwrap();let current=fs::read(&path).unwrap();assert_eq!(SqliteStore::open(&path,"local-demo",None,true).err().unwrap().code(),"storage_recovery_required");assert_eq!(fs::read(&path).unwrap(),current);let db=SqliteStore::reset(&path,"local-demo").unwrap();assert_eq!(db.revision().unwrap(),1);assert!(!marker.exists());
}
