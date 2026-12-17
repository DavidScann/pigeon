//! SQLite handles own one durable partition. No snapshots cross JNI after import.
use messenger_core::sqlite::{Mutation, SqliteStore, StorageError};
use serde_json::{json, Value};
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Mutex, OnceLock, atomic::{AtomicU64, Ordering}}};

static NEXT: AtomicU64 = AtomicU64::new(1);
static DATABASES: OnceLock<Mutex<HashMap<u64, Database>>> = OnceLock::new();
struct Database { path: PathBuf, owner: String, store: SqliteStore }
fn databases() -> std::sync::MutexGuard<'static, HashMap<u64, Database>> {
    DATABASES.get_or_init(||Mutex::new(HashMap::new())).lock().unwrap_or_else(|p|p.into_inner())
}
fn failure(code:&str,message:impl ToString,committed:bool)->String {
    json!({"version":2,"ok":false,"committed":committed,"error":{"code":code,"message":message.to_string()}}).to_string()
}
fn storage(error:StorageError)->String {failure(error.code(),error,false)}
fn success(value:Value)->String {json!({"version":2,"ok":true,"result":value}).to_string()}
fn identity(path:&str,owner:&str)->Result<PathBuf,String> {
    if owner.is_empty() || owner.len()>128 || owner.chars().any(char::is_control) {return Err(failure("input_invalid","Invalid store owner",false));}
    let path=Path::new(path);
    if !path.is_absolute() || path.file_name().is_none() {return Err(failure("input_invalid","Database requires an absolute file path",false));}
    let parent=path.parent().unwrap().canonicalize().map_err(|e|failure("storage",e,false))?;
    Ok(parent.join(path.file_name().unwrap()))
}
pub(crate) fn open(path:&str,owner:&str,legacy:&str,create:bool,reset:bool)->String {
    let path=match identity(path,owner){Ok(p)=>p,Err(e)=>return e};
    let mut entries=databases();
    // Reset invalidates every same-file handle before replacing its inode.
    if reset {
        if entries.values().any(|entry|entry.path==path && entry.owner!=owner) {
            return failure("owner_mismatch","Reset owner does not match a live database session",false);
        }
        entries.retain(|_,entry|entry.path!=path);
    }
    let store=if reset {SqliteStore::reset(&path,owner)} else {
        SqliteStore::open(&path,owner,if legacy.is_empty(){None}else{Some(legacy.as_bytes())},create)
    };
    let store=match store {Ok(s)=>s,Err(e)=>return storage(e)};
    let revision=match store.revision(){Ok(r)=>r,Err(e)=>return storage(e)};
    #[allow(deprecated)] // Available on the declared Rust 1.89 minimum.
    let handle=match NEXT.fetch_update(Ordering::Relaxed,Ordering::Relaxed,|v|v.checked_add(1).filter(|n|*n<=i64::MAX as u64)) {
        Ok(v)=>v,Err(_)=>return failure("handle_exhausted","Database handle space exhausted",false)
    };
    entries.insert(handle,Database{path,owner:owner.to_owned(),store});
    success(json!({"handle":handle,"revision":revision,"owner":owner}))
}
pub(crate) fn close(handle:u64)->bool {databases().remove(&handle).is_some()}
pub(crate) fn request(handle:u64,expected:u64,input:&str)->String {
    if input.len()>crate::MAX_ACTION_BYTES {return failure("input_invalid","Database request exceeds limit",false);}
    let request:Value=match serde_json::from_str(input){Ok(v)=>v,Err(e)=>return failure("input_invalid",e,false)};
    let mut entries=databases();
    let entry=match entries.get_mut(&handle){Some(e)=>e,None=>return failure("handle_invalid","Unknown or closed database handle",false)};
    if request.get("owner").and_then(Value::as_str)!=Some(entry.owner.as_str()) {return failure("owner_mismatch","Request owner does not match handle",false);}
    let revision=match entry.store.revision(){Ok(r)=>r,Err(e)=>return storage(e)};
    if revision!=expected{return failure("revision_stale","Database changed; reload before continuing",false);}
    let kind=request.get("type").and_then(Value::as_str).unwrap_or("");
    if kind=="mutate" {
        let mutation:Mutation=match serde_json::from_value(request.get("mutation").cloned().unwrap_or(Value::Null)){
            Ok(v)=>v,Err(e)=>return failure("input_invalid",e,false)
        };
        if matches!(&mutation,Mutation::SetDraft{text,..} if text.chars().count()>messenger_core::MAX_MESSAGE_CHARS) {
            return failure("action_rejected","Draft exceeds 20000 characters",false);
        }
        return match entry.store.apply(expected,mutation){Ok(commit)=>match serde_json::to_value(commit){Ok(v)=>success(v),Err(e)=>failure("reload_required",e,true)},Err(e)=>storage(e)};
    }
    let limit=match usize::try_from(request.get("limit").and_then(Value::as_u64).unwrap_or(40)) {
        Ok(v) if (1..=100).contains(&v)=>v,_=>return failure("input_invalid","Page size must be between 1 and 100",false)
    };
    let cursor=|name:&str|request.get(name).and_then(Value::as_str).filter(|s|!s.is_empty());
    let query=request.get("query").and_then(Value::as_str).unwrap_or("");
    let result=(||->Result<Value,StorageError>{
        if kind=="threads" {
            return Ok(json!({"threads":entry.store.threads(query,cursor("cursor"),limit)?}));
        }
        if kind=="messages" {
            return Ok(json!({"messages":entry.store.messages(request.get("thread").and_then(Value::as_u64).unwrap_or(0),cursor("cursor"),limit)?}));
        }
        let threads=entry.store.threads(query,None,limit)?;
        let messages=match threads.selected_thread {Some(id)=>Some(entry.store.messages(id,None,limit)?),None=>None};
        Ok(json!({"threads":threads,"messages":messages}))
    })();
    match result {Ok(value)=>match entry.store.revision(){Ok(r) if r==expected=>success(value),Ok(_)=>failure("revision_stale","Database changed during query",false),Err(e)=>storage(e)},Err(e)=>storage(e)}
}

#[cfg(any(target_os="android",feature="host-jni"))]
mod jni_boundary {
    use super::*;
    use jni::{JNIEnv,objects::{JClass,JString},sys::{jboolean,jlong,jstring}};
    use std::panic::{catch_unwind,AssertUnwindSafe};
    fn text(env:&mut JNIEnv<'_>,value:JString<'_>)->Result<String,String>{
        if value.is_null(){return Err(failure("input_invalid","Null database input",false));}
        env.get_string(&value).map(Into::into).map_err(|e|failure("input_invalid",e,false))
    }
    fn output(env:&mut JNIEnv<'_>,value:String)->jstring{env.new_string(value).map(JString::into_raw).unwrap_or(std::ptr::null_mut())}
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeDatabase_open(mut env:JNIEnv<'_>,_:JClass<'_>,path:JString<'_>,owner:JString<'_>,legacy:JString<'_>,create:jboolean,reset:jboolean)->jstring {
        let result=catch_unwind(AssertUnwindSafe(||{
            let path=match text(&mut env,path){Ok(v)=>v,Err(e)=>return e};
            let owner=match text(&mut env,owner){Ok(v)=>v,Err(e)=>return e};
            let legacy=match text(&mut env,legacy){Ok(v)=>v,Err(e)=>return e};
            open(&path,&owner,&legacy,create!=0,reset!=0)
        })).unwrap_or_else(|_|failure("reload_required","Database open interrupted; reload required",false));
        output(&mut env,result)
    }
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeDatabase_request(mut env:JNIEnv<'_>,_:JClass<'_>,handle:jlong,revision:jlong,request_json:JString<'_>)->jstring {
        let result=catch_unwind(AssertUnwindSafe(||{
            let input=match text(&mut env,request_json){Ok(v)=>v,Err(e)=>return e};
            match (u64::try_from(handle),u64::try_from(revision)){(Ok(h),Ok(r))=>request(h,r,&input),_=>failure("input_invalid","Invalid database handle or revision",false)}
        })).unwrap_or_else(|_|failure("reload_required","Database operation interrupted; reload before retry",true));
        output(&mut env,result)
    }
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeDatabase_close(_:JNIEnv<'_>,_:JClass<'_>,handle:jlong)->jboolean {
        catch_unwind(AssertUnwindSafe(||u64::try_from(handle).is_ok_and(close))).unwrap_or(false) as jboolean
    }
}
