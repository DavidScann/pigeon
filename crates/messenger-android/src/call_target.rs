//! JNI bridge that tells the screen who a one-to-one conversation is with, so a call can be handed
//! to Meta's Messenger. The reply holds an account id and a name: the caller uses them at once and
//! keeps neither. Nothing here logs them, places a call or touches the network.

use messenger_core::sqlite::inbox::{InboxStore, ThreadPeer};
use serde_json::json;
use std::path::Path;

/// `{"ok":true,"peer":"<id>"|null,"encrypted":bool,"title":"<name>"|null,"itself":bool}` or `{"ok":false,"error":"<code>"}`.
/// `itself` is the encrypted chat with yourself, which has no peer. `peer` is null when the thread is a group, is not known yet, or does not exist.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn target_json(inbox: &Path, account: &str, thread_id: &str) -> String {
    let Ok(store) = InboxStore::open_read_only(inbox, account) else {
        return json!({"ok": false, "error": "unavailable"}).to_string();
    };
    let itself = matches!(store.encrypted_peer(account, thread_id), Ok(ThreadPeer::Itself));
    match store.call_target(account, thread_id) {
        Ok(Some(target)) => json!({"ok": true, "peer": target.peer, "encrypted": target.encrypted, "title": target.title, "itself": itself}).to_string(),
        Ok(None) => json!({"ok": true, "peer": null, "encrypted": false, "title": null, "itself": itself}).to_string(),
        Err(error) => json!({"ok": false, "error": error.code()}).to_string(),
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use crate::inbox_jni::{identifier, read_path};
    use jni::{JNIEnv, objects::{JClass, JString}, sys::jstring};
    use std::{panic::{AssertUnwindSafe, catch_unwind}, path::Path, ptr};

    const FAILED: &str = "{\"ok\":false,\"error\":\"input_invalid\"}";

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCalls_targetNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
    ) -> jstring {
        let reply = catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            Some(super::target_json(Path::new(&path), &account, &thread))
        }));
        let text = match reply { Ok(Some(text)) => text, _ => FAILED.to_owned() };
        if env.exception_check().unwrap_or(true) { return ptr::null_mut(); }
        env.new_string(text).map(|value| value.into_raw()).unwrap_or(ptr::null_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_core::sqlite::inbox::{ParticipantChange, ThreadMeta};

    #[test]
    fn reports_the_peer_of_a_one_to_one_chat_and_nothing_for_a_group() {
        let dir = std::env::temp_dir().join(format!("messenger-android-call-target-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "100").unwrap();
        let thread = |id: &str| ThreadMeta { thread_id: id.into(), name: Some("Pat".into()), kind: 1, encrypted: false,
            last_activity_ms: 1, unread_count: None, has_messages: false };
        store.upsert_threads("100", &[thread("one"), thread("group"), ThreadMeta { kind: 15, encrypted: true, ..thread("mine") }]).unwrap();
        let add = |t: &str, who: &str| ParticipantChange::Add { thread_id: t.into(), contact_id: who.into() };
        store.apply_participants("100", &[add("one", "100"), add("one", "200"), add("group", "100"), add("group", "200"), add("group", "300"), add("mine", "100")]).unwrap();
        drop(store);
        let one: serde_json::Value = serde_json::from_str(&target_json(&path, "100", "one")).unwrap();
        assert_eq!((one["ok"].as_bool(), one["peer"].as_str(), one["title"].as_str()), (Some(true), Some("200"), Some("Pat")));
        let group: serde_json::Value = serde_json::from_str(&target_json(&path, "100", "group")).unwrap();
        assert!(group["ok"] == true && group["peer"].is_null() && group["itself"] == false && one["itself"] == false);
        let mine: serde_json::Value = serde_json::from_str(&target_json(&path, "100", "mine")).unwrap();
        assert!(mine["peer"].is_null() && mine["itself"] == true);
        let wrong: serde_json::Value = serde_json::from_str(&target_json(&path, "999", "one")).unwrap();
        assert_eq!(wrong["ok"], false);
        let _ = std::fs::remove_dir_all(dir);
    }
}
