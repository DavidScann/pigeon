//! Stateless JSON contract plus opaque stateful handles for the Android local conversation core.
//! No Java object, raw store pointer, or JVM reference is retained by native handles.

#[cfg(any(target_os = "android", test))]
pub(crate) mod stateful;
mod database;
#[cfg(any(target_os = "android", feature = "host-jni"))]
mod inbox_activity;
#[cfg(any(target_os = "android", feature = "host-jni"))]
mod inbox_compose;
#[cfg(any(target_os = "android", feature = "host-jni"))]
mod inbox_gallery;
#[cfg(any(target_os = "android", feature = "host-jni"))]
mod inbox_jni;
mod inbox_reader;
mod inbox_notify;
mod call_target;
#[cfg(any(target_os = "android", feature = "host-jni"))]
mod inbox_writer;
mod authentication;
mod session;
pub mod incoming_message;
mod web_connector;
mod e2ee_store;
#[cfg(any(target_os = "android", feature = "host-jni", test))]
mod chat_drafts;
#[cfg(any(target_os = "android", feature = "host-jni", test))]
mod compare_keys;
mod e2ee_connector;
#[cfg(any(feature = "app-bridge", test))]
pub mod app_bridge;
mod e2ee_group_lines;
mod e2ee_poll_votes;

/// Compatibility exports of shared protocol code, independent of local JSON/JNI commands.
pub use messenger_protocol::{auth_codec, auth_form, auth_request};

use messenger_core::{ChatStore, CoreError, MAX_MESSAGE_CHARS};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const CONTRACT_VERSION: u32 = 1;
pub const MAX_SNAPSHOT_BYTES: usize = 8 * 1024 * 1024;
pub const MAX_ACTION_BYTES: usize = 128 * 1024;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Init {},
    Search {
        query: String,
    },
    OpenThread {
        thread_id: u64,
    },
    CloseThread {},
    SetDraft {
        thread_id: u64,
        text: String,
    },
    SendMessage {
        thread_id: u64,
        text: String,
        now_ms: u64,
    },
    ToggleReaction {
        thread_id: u64,
        message_id: u64,
        emoji: String,
    },
}

#[derive(Debug, Serialize)]
struct ErrorInfo {
    code: &'static str,
    message: String,
}

#[derive(Debug, Serialize)]
struct Response {
    version: u32,
    ok: bool,
    snapshot: Option<String>,
    state: Option<Value>,
    visible_thread_ids: Vec<u64>,
    result: Value,
    error: Option<ErrorInfo>,
}

fn response(
    store: Option<&ChatStore>,
    query: &str,
    result: Value,
    error: Option<ErrorInfo>,
) -> String {
    let snapshot = match store.map(ChatStore::to_snapshot_json).transpose() {
        Ok(bytes) => bytes.map(|bytes| String::from_utf8(bytes).expect("JSON is UTF-8")),
        Err(error) => {
            return response(
                None,
                "",
                Value::Null,
                Some(ErrorInfo {
                    code: "snapshot_invalid",
                    message: error.to_string(),
                }),
            );
        }
    };
    let value = Response {
        version: CONTRACT_VERSION,
        ok: error.is_none(),
        snapshot,
        state: store.map(|store| {
            json!({
                "threads": store.threads,
                "selected_thread": store.selected_thread,
            })
        }),
        visible_thread_ids: store.map_or_else(Vec::new, |store| {
            store
                .filtered_threads(query)
                .iter()
                .map(|thread| thread.id)
                .collect()
        }),
        result,
        error,
    };
    // Serialization contains no user-defined serializer or non-finite numbers.
    serde_json::to_string(&value).expect("Response has only JSON values")
}

fn failure(store: Option<&ChatStore>, code: &'static str, message: impl Into<String>) -> String {
    response(
        store,
        "",
        Value::Null,
        Some(ErrorInfo {
            code,
            message: message.into(),
        }),
    )
}

/// Dispatch one action atomically. Empty snapshot explicitly starts the invented
/// local fixture. Invalid snapshots are errors and are never silently replaced.
/// On action failure, the validated input state is returned unchanged.
pub fn dispatch(snapshot: &str, action: &str) -> String {
    if snapshot.len() > MAX_SNAPSHOT_BYTES {
        return failure(None, "snapshot_too_large", "Snapshot exceeds 8 MiB");
    }
    let mut store = if snapshot.is_empty() {
        ChatStore::demo()
    } else {
        match ChatStore::from_snapshot_json(snapshot.as_bytes()) {
            Ok(store) => store,
            Err(error) => return failure(None, "snapshot_invalid", error.to_string()),
        }
    };
    // A compact input can grow when the core serializes its canonical snapshot.
    // Reject unrepresentable input before any response can emit an unreadable state.
    match store.to_snapshot_json() {
        Ok(bytes) if bytes.len() > MAX_SNAPSHOT_BYTES => {
            return failure(
                None,
                "snapshot_too_large",
                "Canonical snapshot exceeds 8 MiB",
            );
        }
        Ok(_) => {}
        Err(error) => return failure(None, "snapshot_invalid", error.to_string()),
    }
    if action.len() > MAX_ACTION_BYTES {
        return failure(Some(&store), "action_too_large", "Action exceeds 128 KiB");
    }
    let action: Action = match serde_json::from_str(action) {
        Ok(action) => action,
        Err(error) => return failure(Some(&store), "action_invalid", error.to_string()),
    };
    let original = store.clone();
    let mut query = String::new();
    let mut result = json!({});
    let applied: Result<(), CoreError> = match action {
        Action::Init {} => Ok(()),
        Action::Search { query: input } => {
            if input.chars().count() > 2_000 {
                return failure(
                    Some(&original),
                    "input_invalid",
                    "Search exceeds 2000 characters",
                );
            }
            query = input;
            Ok(())
        }
        Action::OpenThread { thread_id } => store.open_thread(thread_id),
        Action::CloseThread {} => {
            store.selected_thread = None;
            Ok(())
        }
        Action::SetDraft { thread_id, text } => {
            if text.chars().count() > MAX_MESSAGE_CHARS {
                return failure(
                    Some(&original),
                    "input_invalid",
                    "Draft exceeds 20000 characters",
                );
            }
            store.set_draft(thread_id, text)
        }
        Action::SendMessage {
            thread_id,
            text,
            now_ms,
        } => store
            .send_message(thread_id, text, now_ms)
            .map(|message_id| {
                result = json!({"message_id": message_id});
            }),
        Action::ToggleReaction {
            thread_id,
            message_id,
            emoji,
        } => store.toggle_reaction(thread_id, message_id, emoji),
    };
    match applied {
        Ok(()) => match store.to_snapshot_json() {
            Ok(bytes) if bytes.len() > MAX_SNAPSHOT_BYTES => failure(
                Some(&original),
                "snapshot_too_large",
                "Action would make snapshot exceed 8 MiB",
            ),
            Ok(_) => response(Some(&store), &query, result, None),
            Err(error) => failure(Some(&original), "snapshot_invalid", error.to_string()),
        },
        Err(error) => failure(Some(&original), "core_error", error.to_string()),
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod candidate_jni {
    use jni::{
        JNIEnv,
        objects::{JByteArray, JClass, JString},
        sys::{JNI_FALSE, JNI_TRUE, jboolean},
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use zeroize::Zeroizing;

    /// The host recovery test needs the same local check as Android. Login and
    /// access to the native candidate registry remain Android-only JNI calls.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_authValidateCandidate(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        account: JString<'_>,
        bytes: JByteArray<'_>,
    ) -> jboolean {
        let valid = catch_unwind(AssertUnwindSafe(|| {
            if account.is_null() || bytes.is_null()
                || !env.get_array_length(&bytes)
                    .is_ok_and(|len| len > 0 && len as usize <= super::session::MAX_BYTES)
            {
                return false;
            }
            let Ok(account) = env.get_string(&account) else { return false };
            let account: String = account.into();
            let Ok(bytes) = env.convert_byte_array(&bytes).map(Zeroizing::new) else { return false };
            super::session::validate(&account, &bytes)
        }));
        match valid {
            Ok(true) => JNI_TRUE,
            _ => JNI_FALSE,
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use serde_json::json;
    use jni::{
        JNIEnv,
        objects::{JClass, JString},
        sys::{jboolean, jbyteArray, jlong, jlongArray, jstring, JNI_FALSE, JNI_TRUE},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        ptr,
    };

    fn input_text(env: &mut JNIEnv<'_>, input: JString<'_>) -> Result<String, String> {
        if input.is_null() { return Err("Input string must be non-null".into()); }
        env.get_string(&input).map(Into::into).map_err(|_| "Cannot read input string".into())
    }

    fn output_text(env: &mut JNIEnv<'_>, output: String) -> jstring {
        match env.new_string(output) { Ok(value) => value.into_raw(), Err(_) => ptr::null_mut() }
    }

    /// Bounded blocking authentication transport. Java owns background/lifecycle delivery policy.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_authLogin(
        mut env: JNIEnv<'_>, _class: JClass<'_>, identifier: JString<'_>, password: JString<'_>, configuration_path: JString<'_>,
    ) -> jstring {
        let result = catch_unwind(AssertUnwindSafe(|| {
            let identifier = zeroize::Zeroizing::new(input_text(&mut env, identifier).map_err(|_| ())?);
            let password = zeroize::Zeroizing::new(input_text(&mut env, password).map_err(|_| ())?);
            let path = input_text(&mut env, configuration_path).map_err(|_| ())?;
            Ok::<_, ()>(super::authentication::login(&identifier, &password, std::path::Path::new(&path)))
        }));
        let output = match result { Ok(Ok(value)) => value, _ => super::authentication::Outcome::RequestFailed.json() };
        output_text(&mut env, output)
    }

    /// V2 returns only [version, fixed status, opaque single-use candidate handle].
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_authPrepareLogin(
        mut env: JNIEnv<'_>, _class:JClass<'_>,identifier:JString<'_>,password:JString<'_>,path:JString<'_>,user_agent:JString<'_>,
    )->jlongArray {
        use super::authentication::Outcome;
        let outcome=catch_unwind(AssertUnwindSafe(|| {
            let id=zeroize::Zeroizing::new(input_text(&mut env,identifier).map_err(|_|())?);
            let password=zeroize::Zeroizing::new(input_text(&mut env,password).map_err(|_|())?);
            let path=input_text(&mut env,path).map_err(|_|())?;
            let user_agent=input_text(&mut env,user_agent).map_err(|_|())?;
            Ok::<_,()>(super::authentication::prepare_login_with_user_agent(&id,&password,std::path::Path::new(&path),&user_agent))
        }));
        let (status,handle)=match outcome {Ok(Ok(Outcome::Candidate(id)))=>(0,id),Ok(Ok(Outcome::MissingConfiguration))=>(1,0),Ok(Ok(Outcome::InvalidConfiguration))=>(2,0),Ok(Ok(Outcome::InvalidInput))=>(3,0),Ok(Ok(Outcome::ServerRejected))=>(5,0),Ok(Ok(Outcome::UnsupportedChallenge))=>(6,0),Ok(Ok(Outcome::UnvalidatedResponse))=>(7,0),_=>(4,0)};
        let array=env.new_long_array(3).ok();
        match array {Some(array) if env.set_long_array_region(&array,0,&[2,status,handle as jlong]).is_ok()=>array.into_raw(),_=>{if handle!=0{super::session::discard(handle);}ptr::null_mut()}}
    }
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_authCandidateAccount(mut env:JNIEnv<'_>,_class:JClass<'_>,handle:jlong)->jstring {
        let account=catch_unwind(AssertUnwindSafe(||u64::try_from(handle).ok().and_then(super::session::account_for)));
        match account {Ok(Some(value))=>output_text(&mut env,value.to_string()),_=>ptr::null_mut()}
    }
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_authTakeCandidate(env:JNIEnv<'_>,_class:JClass<'_>,handle:jlong)->jbyteArray {
        let candidate=catch_unwind(AssertUnwindSafe(||u64::try_from(handle).ok().and_then(super::session::take)));
        match candidate {Ok(Some(value))=>env.byte_array_from_slice(&value.bytes).map(|v|v.into_raw()).unwrap_or(ptr::null_mut()),_=>ptr::null_mut()}
    }
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_authDiscardCandidate(_env:JNIEnv<'_>,_class:JClass<'_>,handle:jlong)->jboolean {
        match catch_unwind(AssertUnwindSafe(||u64::try_from(handle).ok().is_some_and(super::session::discard))){Ok(true)=>JNI_TRUE,_=>JNI_FALSE}
    }

    /// Legacy snapshot-in/snapshot-out contract retained for compatibility; this JNI call owns no handle.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_dispatch(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        snapshot: JString<'_>,
        action: JString<'_>,
    ) -> jstring {
        // Null is invalid input, rather than an implicit state reset.
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            if snapshot.is_null() || action.is_null() {
                return super::failure(
                    None,
                    "input_invalid",
                    "Snapshot and action must be non-null strings",
                );
            }
            let snapshot: String = match env.get_string(&snapshot) {
                Ok(text) => text.into(),
                Err(_) => {
                    return super::failure(None, "input_invalid", "Cannot read snapshot string");
                }
            };
            let action: String = match env.get_string(&action) {
                Ok(text) => text.into(),
                Err(_) => {
                    return super::failure(None, "input_invalid", "Cannot read action string");
                }
            };
            super::dispatch(&snapshot, &action)
        }));
        let output = outcome.unwrap_or_else(|_| {
            super::failure(None, "internal_error", "Native action failed safely")
        });
        output_text(&mut env, output) // JVM exception remains pending on allocation failure.
    }

    /// Open one opaque handle from the already loaded durable snapshot. The handle owns Rust state only.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_openSession(
        mut env: JNIEnv<'_>, _class: JClass<'_>, snapshot: JString<'_>,
    ) -> jstring {
        let outcome = catch_unwind(AssertUnwindSafe(|| match input_text(&mut env, snapshot) {
            Ok(snapshot) => match super::stateful::open(&snapshot) {
                Ok(handle) => serde_json::to_string(&json!({"version":1,"ok":true,"handle":handle,"generation":0}))
                    .unwrap_or_else(|_| super::stateful::json_error(super::stateful::BridgeError::new("internal_error", "Cannot encode session"))),
                Err(error) => super::stateful::json_error(error),
            },
            Err(message) => super::stateful::json_error(super::stateful::BridgeError::new("input_invalid", message)),
        }));
        let output = outcome.unwrap_or_else(|_| super::stateful::json_error(super::stateful::BridgeError::new("internal_error", "Cannot open native session safely")));
        output_text(&mut env, output)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_searchSession(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, generation: jlong, query: JString<'_>,
    ) -> jstring {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let (Ok(handle), Ok(generation), Ok(query)) = (u64::try_from(handle), u64::try_from(generation), input_text(&mut env, query)) else {
                return super::stateful::json_error(super::stateful::BridgeError::new("input_invalid", "Invalid handle, generation, or query"));
            };
            match super::stateful::search(handle, generation, &query) {
                Ok(result) => result,
                Err(error) => super::stateful::json_error(error),
            }
        }));
        let output = outcome.unwrap_or_else(|_| super::stateful::json_error(super::stateful::BridgeError::new("internal_error", "Native search failed safely")));
        output_text(&mut env, output)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_prepareDraft(
        mut env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, generation: jlong, thread: jlong, text: JString<'_>,
    ) -> jstring {
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let (Ok(handle), Ok(generation), Ok(thread), Ok(text)) =
                (u64::try_from(handle), u64::try_from(generation), u64::try_from(thread), input_text(&mut env, text)) else {
                return super::stateful::json_error(super::stateful::BridgeError::new("input_invalid", "Invalid handle, generation, thread, or draft"));
            };
            match super::stateful::prepare_draft(handle, generation, thread, &text) {
                Ok(result) => result,
                Err(error) => super::stateful::json_error(error),
            }
        }));
        let output = outcome.unwrap_or_else(|_| super::stateful::json_error(super::stateful::BridgeError::new("internal_error", "Native draft preparation failed safely")));
        output_text(&mut env, output)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_commitDraft(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, transaction: jlong, generation: jlong,
    ) -> jboolean {
        match catch_unwind(AssertUnwindSafe(|| {
            match (u64::try_from(handle), u64::try_from(transaction), u64::try_from(generation)) {
                (Ok(handle), Ok(transaction), Ok(generation)) => super::stateful::commit_draft(handle, transaction, generation).is_ok(),
                _ => false,
            }
        })) { Ok(true) => JNI_TRUE, _ => JNI_FALSE }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_abortDraft(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong, transaction: jlong, generation: jlong,
    ) -> jboolean {
        match catch_unwind(AssertUnwindSafe(|| {
            match (u64::try_from(handle), u64::try_from(transaction), u64::try_from(generation)) {
                (Ok(handle), Ok(transaction), Ok(generation)) => super::stateful::abort_draft(handle, transaction, generation).is_ok(),
                _ => false,
            }
        })) { Ok(true) => JNI_TRUE, _ => JNI_FALSE }
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_closeSession(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jboolean {
        match catch_unwind(AssertUnwindSafe(|| u64::try_from(handle).ok().and_then(|handle| super::stateful::close(handle).ok()).is_some())) {
            Ok(true) => JNI_TRUE, _ => JNI_FALSE,
        }
    }

    /// Destructive cleanup used only after a durable Java snapshot cannot be committed to its matching handle.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCore_discardSession(
        _env: JNIEnv<'_>, _class: JClass<'_>, handle: jlong,
    ) -> jboolean {
        match catch_unwind(AssertUnwindSafe(|| u64::try_from(handle).ok().and_then(|handle| super::stateful::discard(handle).ok()).is_some())) {
            Ok(true) => JNI_TRUE, _ => JNI_FALSE,
        }
    }
}
