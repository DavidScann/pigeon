//! JNI bridge for message notifications: incoming messages after a cursor, as JSON.
//!
//! The text and names in the reply are personal data. Java hands them straight to a
//! notification. Only a bounded preview crosses JNI. Nothing here logs them.

use messenger_core::sqlite::inbox::{AfterMessage, InboxReader, MAX_INCOMING};
use serde_json::{Value, json};
use std::path::Path;

/// Keep at most 400 Unicode scalar values, even for a 64 KiB caption.
fn preview(body: &str) -> std::borrow::Cow<'_, str> {
    match body.char_indices().nth(400) {
        Some((end, _)) => std::borrow::Cow::Owned(format!("{}…", &body[..end])),
        None => std::borrow::Cow::Borrowed(body),
    }
}

// Only the JNI boundary below calls it outside tests, and that exists on Android and host-jni builds.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni")), allow(dead_code))]
/// `{"ok":true,"messages":[...]}` oldest first, or `{"ok":false,"error":"<code>"}`.
pub(crate) fn incoming_json(
    reader: &mut InboxReader,
    path: &Path,
    account: &str,
    after_ms: i64,
    after_id: &str,
    exclude_sender: &str,
    limit: i32,
) -> String {
    let after = u64::try_from(after_ms).ok();
    let limit = usize::try_from(limit).ok().filter(|n| (1..=MAX_INCOMING).contains(n));
    let (Some(timestamp_ms), Some(limit)) = (after, limit) else {
        return json!({"ok": false, "error": "input_invalid"}).to_string();
    };
    match reader.incoming_after(path, account, AfterMessage { timestamp_ms, id: after_id }, exclude_sender, limit) {
        Ok(rows) => {
            messages_json(rows)
        }
        Err(error) => json!({"ok": false, "error": error.code()}).to_string(),
    }
}

fn messages_json(rows: Vec<messenger_core::sqlite::inbox::IncomingNotice>) -> String {
    let messages: Vec<Value> = rows
        .into_iter()
        .map(|m| json!({
            "id": m.id, "thread_id": m.thread_id, "sender_id": m.sender_id, "body": preview(&m.body),
            "kind": m.kind.code(),
            "timestamp_ms": m.timestamp_ms, "title": m.title, "sender_name": m.sender_name,
            "encrypted": m.encrypted, "expires_ms": m.expires_ms, "for_viewer": m.for_viewer,
        }))
        .collect();
    json!({"ok": true, "messages": messages}).to_string()
}

/// Borrow each field while encoding. Avoid building a second copy of every
/// posted preview as a JSON value tree. Private replies omit the keys entirely.
#[derive(serde::Serialize)]
struct Line<'a> {
    id: &'a str,
    thread_id: &'a str,
    sender_id: &'a str,
    timestamp_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    body: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sender_name: Option<&'a str>,
    /// Kept with previews off: it says nothing of who or what.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    for_viewer: bool,
}

fn snapshot_json(
    snapshot: messenger_core::sqlite::inbox::NoticeSnapshot,
    previews: bool,
) -> String {
    #[derive(serde::Serialize)]
    struct Reply<'a> {
        ok: bool,
        active: Vec<Line<'a>>,
        messages: Vec<Line<'a>>,
        head: u64,
    }
    fn lines(
        rows: &[messenger_core::sqlite::inbox::IncomingNotice],
        previews: bool,
    ) -> Vec<Line<'_>> {
        rows.iter()
            .map(|row| Line {
                id: &row.id,
                thread_id: &row.thread_id,
                sender_id: &row.sender_id,
                timestamp_ms: row.timestamp_ms,
                expires_ms: row.expires_ms,
                body: previews.then_some(row.body.as_str()),
                kind: previews.then_some(row.kind.code()),
                title: if previews { row.title.as_deref() } else { None },
                sender_name: if previews {
                    row.sender_name.as_deref()
                } else {
                    None
                },
                for_viewer: row.for_viewer,
            })
            .collect()
    }
    serde_json::to_string(&Reply {
        ok: true,
        active: lines(&snapshot.active, previews),
        messages: lines(&snapshot.incoming, previews),
        head: snapshot.head,
    })
    .unwrap_or_else(|_| r#"{"ok":false}"#.to_owned())
}

/// What `reactionsNative` answers. Java asks only while names may show, so both are here.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni")), allow(dead_code))]
fn reactions_json(snapshot: messenger_core::sqlite::inbox::ReactionSnapshot) -> String {
    let reactions: Vec<Value> = snapshot
        .fresh
        .into_iter()
        .map(|n| json!({
            "seq": n.seq, "message_id": n.message_id, "thread_id": n.thread_id, "sender_id": n.sender_id,
            "emoji": n.emoji, "timestamp_ms": n.timestamp_ms, "kind": n.kind.code(),
            "title": n.title, "sender_name": n.sender_name,
        }))
        .collect();
    json!({"ok": true, "head": snapshot.head, "reactions": reactions, "standing": snapshot.standing}).to_string()
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use crate::inbox_jni::{READER, identifier, read_path, read_text};
    use jni::{
        JNIEnv,
        objects::{JClass, JLongArray, JObjectArray, JString},
        sys::{jboolean, jint, jlong, jstring},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        path::Path,
        ptr,
    };

    const FAILED: &str = "{\"ok\":false,\"error\":\"input_invalid\"}";

    fn active_ids(env: &mut JNIEnv<'_>, ids: &JObjectArray<'_>, max: usize) -> Option<Vec<String>> {
        if ids.is_null() {
            return None;
        }
        let count = env.get_array_length(ids).ok()?;
        if count as usize > max {
            return None;
        }
        let mut keys = Vec::with_capacity(count as usize);
        for index in 0..count {
            let item = JString::from(env.get_object_array_element(ids, index).ok()?);
            keys.push(identifier(env, &item).ok()?);
            env.delete_local_ref(item).ok()?;
        }
        Some(keys)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeNotify_snapshotNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        ids: JObjectArray<'_>,
        after_row: jlong,
        since_ms: jlong,
        limit: jint,
        previews: jboolean,
    ) -> jstring {
        let reply = catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let keys = active_ids(&mut env, &ids, messenger_core::sqlite::inbox::MAX_POSTED)?;
            let after = messenger_core::sqlite::inbox::AfterRow {
                row: u64::try_from(after_row).ok()?,
                since_ms: u64::try_from(since_ms).ok()?,
            };
            let limit = usize::try_from(limit).ok()?;
            let previews = previews != 0;
            let result = READER
                .with_borrow_mut(|r| {
                    r.notice_snapshot(Path::new(&path), &account, &keys, after, limit, previews)
                })
                .ok()?;
            Some(super::snapshot_json(result, previews))
        }));
        if env.exception_check().unwrap_or(true) {
            return ptr::null_mut();
        }
        let value = reply.ok().flatten();
        env.new_string(value.as_deref().unwrap_or(FAILED))
            .map(|s| s.into_raw())
            .unwrap_or(ptr::null_mut())
    }

    /// The reactions saved after `after` (none when it is negative) and stamped from `since_ms`,
    /// and which of the `posted` numbers still stand.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeNotify_reactionsNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        after: jlong,
        since_ms: jlong,
        posted: JLongArray<'_>,
    ) -> jstring {
        let reply = catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            if posted.is_null() {
                return None;
            }
            let count = usize::try_from(env.get_array_length(&posted).ok()?).ok()?;
            if count > messenger_core::sqlite::inbox::MAX_POSTED {
                return None;
            }
            let mut numbers = vec![0; count];
            env.get_long_array_region(&posted, 0, &mut numbers).ok()?;
            let numbers = numbers.into_iter().map(u64::try_from).collect::<Result<Vec<_>, _>>().ok()?;
            let since = u64::try_from(since_ms).ok()?;
            let result = READER
                .with_borrow_mut(|r| {
                    r.reaction_snapshot(Path::new(&path), &account, u64::try_from(after).ok(), since, &numbers)
                })
                .ok()?;
            Some(super::reactions_json(result))
        }));
        if env.exception_check().unwrap_or(true) {
            return ptr::null_mut();
        }
        let value = reply.ok().flatten();
        env.new_string(value.as_deref().unwrap_or(FAILED))
            .map(|s| s.into_raw())
            .unwrap_or(ptr::null_mut())
    }

    /// A recheck never creates a cursor or advances a notification watermark.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeNotify_activeNative(
        mut env: JNIEnv<'_>, _class: JClass<'_>, path: JString<'_>, account: JString<'_>, ids: JObjectArray<'_>,
    ) -> jstring {
        let reply = catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let messages=active_ids(&mut env,&ids,super::MAX_INCOMING)?;
            let rows = READER.with_borrow_mut(|reader| {
                reader.active_incoming(Path::new(&path), &account, &messages)
            }).ok()?;
            Some(super::messages_json(rows))
        }));
        if env.exception_check().unwrap_or(true) { return ptr::null_mut(); }
        let value = reply.ok().flatten();
        env.new_string(value.as_deref().unwrap_or(FAILED)).map(|s| s.into_raw()).unwrap_or(ptr::null_mut())
    }

    /// Messages from anyone but `exclude` after (`after_ms`, `after_id`), newest `limit`, oldest first.
    /// `after_id` may be null or empty to start at a timestamp.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeNotify_incomingNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        path: JString<'_>,
        account: JString<'_>,
        after_ms: jlong,
        after_id: JString<'_>,
        exclude: JString<'_>,
        limit: jint,
    ) -> jstring {
        let reply = catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &path).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let exclude = identifier(&mut env, &exclude).ok()?;
            let after_id = if after_id.is_null() { String::new() } else { read_text(&mut env, &after_id, 512).ok()? };
            Some(READER.with_borrow_mut(|reader| {
                super::incoming_json(reader, Path::new(&path), &account, after_ms, &after_id, &exclude, limit)
            }))
        }));
        let text = match reply {
            Ok(Some(text)) => text,
            _ => FAILED.to_owned(),
        };
        if env.exception_check().unwrap_or(true) {
            return ptr::null_mut();
        }
        env.new_string(text).map(|value| value.into_raw()).unwrap_or(ptr::null_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_core::sqlite::inbox::{InboxBatch, InboxMessage, InboxStore};

    #[test]
    fn previews_do_not_split_utf8_or_forward_the_entire_message() {
        let allowed = "🍎".repeat(400);
        assert_eq!(preview(&allowed), allowed);
        assert_eq!(preview(&format!("{allowed}extra")), format!("{allowed}…"));
        assert_eq!(preview(""), "");
    }

    #[test]
    fn replies_with_json_and_reports_refusals_by_code() {
        let dir = std::env::temp_dir().join(format!("messenger-android-notify-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let mut store = InboxStore::open(&path, "100").unwrap();
        let message = |id: &str, sender: &str, at: u64| InboxMessage {
            id: id.into(), thread_id: "t1".into(), sender_id: sender.into(), body: format!("body {id}"), timestamp_ms: at,
        };
        store.apply_batch(&InboxBatch {
            account: "100".into(), expected_checkpoint: None, next_checkpoint: "c1".into(),
            messages: vec![message("a", "200", 5), message("b", "100", 6), message("c", "200", 7)],
        }).unwrap();
        let mut reader = InboxReader::default();
        let reply: Value = serde_json::from_str(&incoming_json(&mut reader, &path, "100", 0, "", "100", 10)).unwrap();
        assert_eq!(reply["ok"], true);
        let ids: Vec<&str> = reply["messages"].as_array().unwrap().iter().map(|m| m["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["a", "c"]);
        assert_eq!(reply["messages"][1]["body"], "body c");
        assert_eq!(reply["messages"][1]["timestamp_ms"], 7);
        assert!(reply["messages"][1]["title"].is_null());
        let after: Value = serde_json::from_str(&incoming_json(&mut reader, &path, "100", 5, "a", "100", 10)).unwrap();
        assert_eq!(after["messages"].as_array().unwrap().len(), 1);
        for (after_ms, limit, account) in [(-1, 5, "100"), (0, 0, "100"), (0, 51, "100"), (0, 5, "999")] {
            let bad: Value = serde_json::from_str(&incoming_json(&mut reader, &path, account, after_ms, "", account, limit)).unwrap();
            assert_eq!(bad["ok"], false);
        }
        let wrong: Value = serde_json::from_str(&incoming_json(&mut reader, &path, "999", 0, "", "999", 5)).unwrap();
        assert_eq!(wrong["error"], "owner_mismatch");
    }

    #[test]
    fn the_reaction_reply_and_the_mention_flag_reach_java_without_names_when_hidden() {
        use messenger_core::sqlite::inbox::{IncomingNotice, MessageKind, NoticeSnapshot, ReactionNotice, ReactionSnapshot};
        let reply: Value = serde_json::from_str(&reactions_json(ReactionSnapshot {
            head: 9,
            standing: vec![3, 4],
            fresh: vec![ReactionNotice { seq: 9, message_id: "m".into(), thread_id: "t".into(), sender_id: "200".into(),
                emoji: "a".into(), timestamp_ms: 7, kind: MessageKind::Image, title: Some("chat".into()), sender_name: None }],
        })).unwrap();
        assert_eq!(reply, json!({"ok": true, "head": 9, "standing": [3, 4], "reactions": [{
            "seq": 9, "message_id": "m", "thread_id": "t", "sender_id": "200", "emoji": "a", "timestamp_ms": 7,
            "kind": 1, "title": "chat", "sender_name": null }]}));
        let row = |for_viewer| IncomingNotice { id: "m".into(), thread_id: "t".into(), sender_id: "200".into(),
            body: "text".into(), timestamp_ms: 7, expires_ms: None, title: Some("chat".into()),
            sender_name: Some("name".into()), encrypted: false, kind: MessageKind::Text, for_viewer };
        let hidden: Value = serde_json::from_str(&snapshot_json(
            NoticeSnapshot { active: vec![row(true)], incoming: vec![row(false)], head: 3 }, false)).unwrap();
        assert_eq!(hidden["active"][0]["for_viewer"], true);
        assert!(hidden["messages"][0]["for_viewer"].is_null());
        assert!(hidden["active"][0]["title"].is_null() && hidden["active"][0]["body"].is_null());
    }
}
