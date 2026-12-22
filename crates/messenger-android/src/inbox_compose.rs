//! Worker-only local drafts and unsent replies. No remote delivery is implied.

use crate::inbox_jni::{INVALID_REQUEST, READER, identifier, read_path, read_text};
use jni::{
    JNIEnv,
    objects::{JClass, JObject, JString, JValue},
    sys::{jint, jlong, jobject},
};
use messenger_core::{
    MAX_MESSAGE_CHARS,
    sqlite::inbox::{ComposeAction, ComposeSnapshot, ReplyTarget},
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    ptr,
};

const STORAGE_FAILED: jint = 2;
const CONFLICT: jint = 3;
const FULL: jint = 4;
const SAVE_REUSE_PENDING: jint = 4;
const MAX_UTF16: i32 = (MAX_MESSAGE_CHARS * 2) as i32;

pub(crate) fn reply<'local>(
    env: &mut JNIEnv<'local>,
    target: Option<&ReplyTarget>,
) -> jni::errors::Result<JObject<'local>> {
    let Some(target) = target else {
        return Ok(JObject::null());
    };
    let id = env.auto_local(env.new_string(&target.message_id)?);
    let sender = env.auto_local(env.new_string(&target.sender_id)?);
    let excerpt = env.auto_local(env.new_string(&target.excerpt)?);
    let name: JObject = match &target.sender_name {
        Some(name) => env.new_string(name)?.into(),
        None => JObject::null(),
    };
    let name = env.auto_local(name);
    env.new_object(
        "org/messengpui/nativeapp/NativeInboxCompose$Reply",
        "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
        &[
            JValue::Object(&id),
            JValue::Object(&sender),
            JValue::Object(&excerpt),
            JValue::Object(&name),
        ],
    )
}

fn snapshot(
    env: &mut JNIEnv<'_>,
    value: &ComposeSnapshot,
    code: jint,
) -> jni::errors::Result<jobject> {
    let class = env.find_class("org/messengpui/nativeapp/NativeInboxCompose$Pending")?;
    let pending = env.new_object_array(value.pending.len() as i32, &class, JObject::null())?;
    for (index, text) in value.pending.iter().enumerate() {
        let id = env.auto_local(env.new_string(&text.client_id)?);
        let body = env.auto_local(env.new_string(&text.body)?);
        let target = reply(env, text.reply.as_ref())?;
        let target = env.auto_local(target);
        let item = env.new_object(
            &class,
            "(Ljava/lang/String;Ljava/lang/String;JLorg/messengpui/nativeapp/NativeInboxCompose$Reply;)V",
            &[
                JValue::Object(&id),
                JValue::Object(&body),
                JValue::Long(text.timestamp_ms as jlong),
                JValue::Object(&target),
            ],
        )?;
        env.set_object_array_element(&pending, index as i32, &item)?;
        env.delete_local_ref(item)?;
    }
    let draft = env.new_string(&value.draft)?;
    let target = reply(env, value.reply.as_ref())?;
    env.new_object(
        "org/messengpui/nativeapp/NativeInboxCompose$Snapshot",
        "(JLjava/lang/String;Lorg/messengpui/nativeapp/NativeInboxCompose$Reply;[Lorg/messengpui/nativeapp/NativeInboxCompose$Pending;I)V",
        &[
            JValue::Long(value.revision as jlong),
            JValue::Object(&draft),
            JValue::Object(&target),
            JValue::Object(&pending),
            JValue::Int(code),
        ],
    )
    .map(JObject::into_raw)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeInboxCompose_applyNative(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    path: JString<'_>,
    account: JString<'_>,
    thread: JString<'_>,
    operation: jint,
    revision: jlong,
    client_id: JString<'_>,
    text: JString<'_>,
    timestamp: jlong,
    reply_id: JString<'_>,
) -> jobject {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let path = read_path(&mut env, &path)?;
        let account = identifier(&mut env, &account)?;
        let thread = identifier(&mut env, &thread)?;
        let expected = u64::try_from(revision).map_err(|_| INVALID_REQUEST)?;
        let timestamp_ms = u64::try_from(timestamp).map_err(|_| INVALID_REQUEST)?;
        let reply = if reply_id.is_null() {
            None
        } else {
            Some(identifier(&mut env, &reply_id)?)
        };
        let body;
        let id;
        let action = match operation {
            0 if expected == 0 && client_id.is_null() && text.is_null() && timestamp == 0 => {
                ComposeAction::Load
            }
            1 | SAVE_REUSE_PENDING if client_id.is_null() && timestamp == 0 => {
                body = read_text(&mut env, &text, MAX_UTF16)?;
                ComposeAction::Save {
                    expected,
                    draft: &body,
                }
            }
            2 => {
                id = read_text(&mut env, &client_id, 128)?;
                body = read_text(&mut env, &text, MAX_UTF16)?;
                ComposeAction::Queue {
                    expected,
                    client_id: &id,
                    body: &body,
                    timestamp_ms,
                }
            }
            3 if text.is_null() && timestamp == 0 => {
                id = read_text(&mut env, &client_id, 128)?;
                ComposeAction::Remove {
                    expected,
                    client_id: &id,
                }
            }
            _ => return Err(INVALID_REQUEST),
        };
        READER
            .with_borrow_mut(|reader| {
                if let (SAVE_REUSE_PENDING, ComposeAction::Save { expected, draft }) =
                    (operation, action)
                {
                    let saved = reader.save_draft(
                        Path::new(&path),
                        &account,
                        &thread,
                        expected,
                        draft,
                        reply.as_deref(),
                    )?;
                    return Ok(ComposeSnapshot {
                        revision: saved.revision,
                        draft: saved.draft,
                        reply: saved.reply,
                        pending: Vec::new(),
                    });
                }
                reader.compose_with_reply(
                    Path::new(&path),
                    &account,
                    &thread,
                    action,
                    reply.as_deref(),
                )
            })
            .map_err(|error| match error.code() {
                "input_invalid" => INVALID_REQUEST,
                "compose_conflict" => CONFLICT,
                "compose_full" => FULL,
                _ => STORAGE_FAILED,
            })
    }));
    let (value, code) = match result {
        Ok(Ok(value)) => (value, 0),
        Ok(Err(code)) => (ComposeSnapshot::default(), code),
        Err(_) => (ComposeSnapshot::default(), STORAGE_FAILED),
    };
    if env.exception_check().unwrap_or(true) {
        return ptr::null_mut();
    }
    snapshot(&mut env, &value, code).unwrap_or(ptr::null_mut())
}
