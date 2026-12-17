//! Opaque, process-local ChatStore handles for repetitive Android reads and drafts.
//! Durable snapshot storage remains owned by Java's OrderedCoreCoordinator.
use messenger_core::{ChatStore, CoreError, MAX_MESSAGE_CHARS};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_QUERY_CHARS: usize = 2_000;
static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
static NEXT_TRANSACTION: AtomicU64 = AtomicU64::new(1);
static SESSIONS: OnceLock<Mutex<HashMap<u64, Session>>> = OnceLock::new();

struct PendingDraft {
    transaction: u64,
    generation: u64,
    thread_id: u64,
    old_draft: String,
    new_draft: String,
}

struct Session {
    store: ChatStore,
    generation: u64,
    pending: Option<PendingDraft>,
    snapshot_exports: u64,
}

#[derive(Debug)]
pub(crate) struct BridgeError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

impl BridgeError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

fn lock_sessions() -> MutexGuard<'static, HashMap<u64, Session>> {
    SESSIONS.get_or_init(|| Mutex::new(HashMap::new()))
        .lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn allocate(counter: &AtomicU64, label: &'static str) -> Result<u64, BridgeError> {
    counter.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |current| current.checked_add(1))
        .map_err(|_| BridgeError::new("handle_exhausted", format!("{label} space exhausted")))
}

fn session_mut<'a>(sessions: &'a mut HashMap<u64, Session>, handle: u64) -> Result<&'a mut Session, BridgeError> {
    if handle == 0 {
        return Err(BridgeError::new("handle_invalid", "Session handle must be nonzero"));
    }
    let session = sessions.get_mut(&handle)
        .ok_or_else(|| BridgeError::new("handle_invalid", "Unknown or closed session handle"))?;
    if session.pending.is_some() {
        return Err(BridgeError::new("transaction_pending", "A draft transaction is awaiting commit or abort"));
    }
    Ok(session)
}

pub(crate) fn json_error(error: BridgeError) -> String {
    serde_json::to_string(&json!({
        "version": 1, "ok": false,
        "error": {"code": error.code, "message": error.message}
    })).expect("bridge error serializes")
}

fn core_error(code: &'static str, error: CoreError) -> BridgeError {
    BridgeError::new(code, error.to_string())
}

/// Open one handle from the durable source snapshot. Empty means the existing local demo seed.
/// No handle stores an Activity/JVM reference or escapes through a pointer.
pub(crate) fn open(snapshot: &str) -> Result<u64, BridgeError> {
    if snapshot.len() > crate::MAX_SNAPSHOT_BYTES {
        return Err(BridgeError::new("snapshot_too_large", "Snapshot exceeds 8 MiB"));
    }
    let store = if snapshot.is_empty() {
        ChatStore::demo()
    } else {
        ChatStore::from_snapshot_json(snapshot.as_bytes())
            .map_err(|error| core_error("snapshot_invalid", error))?
    };
    // Validate canonical output size at load, but do not return/store a serialized copy.
    let canonical = store.to_snapshot_json()
        .map_err(|error| core_error("snapshot_invalid", error))?;
    if canonical.len() > crate::MAX_SNAPSHOT_BYTES {
        return Err(BridgeError::new("snapshot_too_large", "Canonical snapshot exceeds 8 MiB"));
    }
    let handle = allocate(&NEXT_HANDLE, "Session handle")?;
    lock_sessions().insert(handle, Session { store, generation: 0, pending: None, snapshot_exports: 0 });
    Ok(handle)
}

/// Search uses the core's existing filter and ordering but returns only IDs.
pub(crate) fn search(handle: u64, generation: u64, query: &str) -> Result<String, BridgeError> {
    let mut sessions = lock_sessions();
    let session = session_mut(&mut sessions, handle)?;
    if session.generation != generation {
        return Err(BridgeError::new("generation_stale", "Session generation changed"));
    }
    if query.len() > crate::MAX_ACTION_BYTES || query.chars().count() > MAX_QUERY_CHARS {
        return Err(BridgeError::new("input_invalid", "Search exceeds 2000 characters"));
    }
    let visible: Vec<u64> = session.store.filtered_threads(query).iter().map(|thread| thread.id).collect();
    Ok(serde_json::to_string(&json!({"version":1,"ok":true,"generation":session.generation,
                                     "visible_thread_ids":visible}))
        .expect("search response serializes"))
}

/// Prepare a draft on a clone. Java must persist its single canonical snapshot before commit.
/// The committed handle is unchanged until the matching transaction is committed.
pub(crate) fn prepare_draft(
    handle: u64,
    generation: u64,
    thread_id: u64,
    text: &str,
) -> Result<String, BridgeError> {
    let mut sessions = lock_sessions();
    let session = session_mut(&mut sessions, handle)?;
    if session.generation != generation {
        return Err(BridgeError::new("generation_stale", "Session generation changed"));
    }
    if text.len() > crate::MAX_ACTION_BYTES || text.chars().count() > MAX_MESSAGE_CHARS {
        return Err(BridgeError::new("input_invalid", "Draft exceeds 20000 characters"));
    }
    let old_draft = session.store.thread(thread_id)
        .ok_or_else(|| BridgeError::new("core_error", CoreError::UnknownThread(thread_id).to_string()))?
        .draft.clone();
    if old_draft == text {
        return Ok(serde_json::to_string(&json!({"version":1,"ok":true,"changed":false,
            "generation":session.generation,"thread_id":thread_id,"draft":text}))
            .expect("no-op draft response serializes"));
    }
    let transaction = allocate(&NEXT_TRANSACTION, "Draft transaction")?;
    let next_exports = session.snapshot_exports.checked_add(1)
        .ok_or_else(|| BridgeError::new("counter_exhausted", "Snapshot export counter exhausted"))?;
    // Temporarily apply only this delta while the session mutex excludes readers. Serialize the
    // canonical durable snapshot once, then restore the committed in-memory value before return.
    session.store.set_draft(thread_id, text.to_owned())
        .map_err(|error| core_error("core_error", error))?;
    let serialized = session.store.to_snapshot_json();
    let rollback = session.store.set_draft(thread_id, old_draft.clone());
    if let Err(error) = rollback {
        return Err(core_error("draft_rollback_failed", error));
    }
    let bytes = serialized.map_err(|error| core_error("snapshot_invalid", error))?;
    if bytes.len() > crate::MAX_SNAPSHOT_BYTES {
        return Err(BridgeError::new("snapshot_too_large", "Draft would exceed 8 MiB"));
    }
    let canonical = String::from_utf8(bytes).map_err(|error| BridgeError::new("snapshot_invalid", error.to_string()))?;
    let delta = json!({"thread_id":thread_id,"draft":text});
    session.snapshot_exports = next_exports;
    session.pending = Some(PendingDraft { transaction, generation, thread_id,
        old_draft, new_draft: text.to_owned() });
    Ok(serde_json::to_string(&json!({"version":1,"ok":true,"changed":true,
        "generation":generation,"transaction":transaction,"thread_id":thread_id,
        "draft":text,"snapshot":canonical,"projection_delta":delta})).expect("prepared draft response serializes"))
}

/// Commit is infallible for the current matching transaction except explicit stale/closed IDs.
pub(crate) fn commit_draft(handle: u64, transaction: u64, generation: u64) -> Result<u64, BridgeError> {
    let mut sessions = lock_sessions();
    let session = sessions.get_mut(&handle)
        .ok_or_else(|| BridgeError::new("handle_invalid", "Unknown or closed session handle"))?;
    let next_generation = session.generation.checked_add(1)
        .ok_or_else(|| BridgeError::new("generation_exhausted", "Session generation exhausted"))?;
    let pending = session.pending.as_ref()
        .ok_or_else(|| BridgeError::new("transaction_stale", "No prepared draft transaction"))?;
    if pending.transaction != transaction || pending.generation != generation || session.generation != generation {
        return Err(BridgeError::new("transaction_stale", "Draft transaction is stale"));
    }
    let thread_id=pending.thread_id;let old_draft=pending.old_draft.clone();let new_draft=pending.new_draft.clone();
    let current=session.store.thread(thread_id)
        .ok_or_else(|| BridgeError::new("transaction_stale", "Draft thread disappeared before commit"))?;
    if current.draft!=old_draft{return Err(BridgeError::new("transaction_stale", "Committed draft changed while staged"));}
    session.store.set_draft(thread_id,new_draft)
        .map_err(|error|core_error("transaction_stale",error))?;
    session.pending=None;
    session.generation = next_generation;
    Ok(next_generation)
}

pub(crate) fn abort_draft(handle: u64, transaction: u64, generation: u64) -> Result<(), BridgeError> {
    let mut sessions = lock_sessions();
    let session = sessions.get_mut(&handle)
        .ok_or_else(|| BridgeError::new("handle_invalid", "Unknown or closed session handle"))?;
    let pending = session.pending.as_ref()
        .ok_or_else(|| BridgeError::new("transaction_stale", "No prepared draft transaction"))?;
    if pending.transaction != transaction || pending.generation != generation || session.generation != generation {
        return Err(BridgeError::new("transaction_stale", "Draft transaction is stale"));
    }
    let thread_id=pending.thread_id;let old_draft=pending.old_draft.clone();
    let current=session.store.thread(thread_id)
        .ok_or_else(|| BridgeError::new("transaction_stale", "Draft thread disappeared while staged"))?;
    if current.draft!=old_draft{return Err(BridgeError::new("transaction_stale", "Committed draft changed while staged"));}
    session.pending = None;
    Ok(())
}

pub(crate) fn close(handle: u64) -> Result<(), BridgeError> {
    let mut sessions = lock_sessions();
    let session = sessions.get(&handle)
        .ok_or_else(|| BridgeError::new("handle_invalid", "Unknown or closed session handle"))?;
    if session.pending.is_some() {
        return Err(BridgeError::new("transaction_pending", "Cannot close with a prepared draft"));
    }
    sessions.remove(&handle);
    Ok(())
}

/// Destructive fail-stop cleanup after Java has durably written a snapshot that this handle could not commit.
/// Unlike close, this deliberately discards any staged transaction; reopening must use durable storage.
pub(crate) fn discard(handle: u64) -> Result<(), BridgeError> {
    lock_sessions().remove(&handle)
        .map(|_| ())
        .ok_or_else(|| BridgeError::new("handle_invalid", "Unknown or closed session handle"))
}

#[cfg(test)]
fn snapshot_exports(handle: u64) -> Option<u64> {
    lock_sessions().get(&handle).map(|session| session.snapshot_exports)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_are_nonzero_unique_and_closed_ids_never_alias() {
        let first = open("").unwrap();
        let second = open("").unwrap();
        assert_ne!(first, 0);
        assert_ne!(first, second);
        close(first).unwrap();
        let third = open("").unwrap();
        assert_ne!(first, third);
        assert!(search(first, 0, "").unwrap_err().message.contains("Unknown or closed"));
        close(second).unwrap();
        close(third).unwrap();
    }

    #[test]
    fn search_returns_core_ordered_ids_without_snapshot_or_state_and_keeps_generation() {
        let handle = open("").unwrap();
        let before = snapshot_exports(handle).unwrap();
        let result: serde_json::Value = serde_json::from_str(&search(handle, 0, "  mEsSeNgEr  ").unwrap()).unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(result["generation"], 0);
        assert!(result.get("snapshot").is_none());
        assert!(result.get("state").is_none());
        let store = ChatStore::demo();
        let expected: Vec<u64> = store.filtered_threads("  mEsSeNgEr  ").iter().map(|thread| thread.id).collect();
        assert_eq!(result["visible_thread_ids"], serde_json::to_value(expected).unwrap());
        assert_eq!(snapshot_exports(handle).unwrap(), before);
        assert!(search(handle, 1, "").unwrap_err().message.contains("generation changed"));
        close(handle).unwrap();
    }

    #[test]
    fn draft_prepare_has_one_snapshot_and_abort_preserves_committed_store() {
        let handle = open("").unwrap();
        let original = ChatStore::demo();
        let thread = original.threads[0].id;
        let before = snapshot_exports(handle).unwrap();
        let prepared: serde_json::Value = serde_json::from_str(&prepare_draft(handle, 0, thread, "typed locally").unwrap()).unwrap();
        assert_eq!(prepared["changed"], true);
        assert_eq!(prepared["projection_delta"]["thread_id"], thread);
        assert_eq!(snapshot_exports(handle).unwrap(), before + 1);
        assert!(prepare_draft(handle, 0, thread, "overlap").unwrap_err().message.contains("awaiting"));
        abort_draft(handle, prepared["transaction"].as_u64().unwrap(), 0).unwrap();
        let next: serde_json::Value = serde_json::from_str(&prepare_draft(handle, 0, thread, "").unwrap()).unwrap();
        assert_eq!(next["changed"], false); // Abort left the committed empty draft unchanged.
        assert_eq!(snapshot_exports(handle).unwrap(), before + 1);
        close(handle).unwrap();
        assert!(search(handle, 0, "").is_err());
    }

    #[test]
    fn discard_invalidates_a_handle_even_with_staged_transaction() {
        let handle=open("").unwrap();let thread=ChatStore::demo().threads[0].id;
        let prepared:serde_json::Value=serde_json::from_str(&prepare_draft(handle,0,thread,"unique pending transaction draft").unwrap()).unwrap();
        assert_eq!(prepared["changed"],true);
        assert!(close(handle).unwrap_err().message.contains("prepared draft"));
        discard(handle).unwrap();
        assert!(abort_draft(handle,prepared["transaction"].as_u64().unwrap(),0).is_err());
        assert!(search(handle,0,"").is_err());
    }

    #[test]
    fn commit_advances_generation_and_rejects_stale_transactions() {
        let handle = open("").unwrap();
        let thread = ChatStore::demo().threads[0].id;
        let prepared: serde_json::Value = serde_json::from_str(&prepare_draft(handle, 0, thread, "committed").unwrap()).unwrap();
        let tx = prepared["transaction"].as_u64().unwrap();
        assert!(commit_draft(handle, tx + 1, 0).is_err());
        assert_eq!(commit_draft(handle, tx, 0).unwrap(), 1);
        assert!(search(handle, 0, "").is_err());
        let found: serde_json::Value = serde_json::from_str(&prepare_draft(handle, 1, thread, "committed").unwrap()).unwrap();
        assert_eq!(found["changed"], false);
        assert_eq!(found["generation"], 1);
        close(handle).unwrap();
    }
}
