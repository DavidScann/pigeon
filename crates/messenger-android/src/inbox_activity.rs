//! JNI conversion of device-local reactions and read choices.

use crate::inbox_jni::{INVALID_REQUEST, READER, identifier, read_path};
use jni::{
    JNIEnv,
    objects::{JClass, JObject, JString, JValue},
    sys::{jint, jlong, jobject},
};
use messenger_core::sqlite::inbox::{ActivityChange, LocalActivity, LocalReaction};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    ptr,
};

const FAILED: jint = 2;
const CONFLICT: jint = 3;
const STALE: jint = 4;

pub(crate) fn activity<'local>(
    env: &mut JNIEnv<'local>,
    state: LocalActivity,
) -> jni::errors::Result<JObject<'local>> {
    env.new_object(
        "org/messengpui/nativeapp/NativeInbox$Activity",
        "(JIJI)V",
        &[
            JValue::Long(state.reaction_revision as jlong),
            JValue::Int(state.reaction as jint),
            JValue::Long(state.read_revision as jlong),
            JValue::Int(state.read as jint),
        ],
    )
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeInboxActivity_changeNative(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    path: JString<'_>,
    owner: JString<'_>,
    thread: JString<'_>,
    message: JString<'_>,
    revision: jlong,
    choice: jint,
) -> jobject {
    let result = catch_unwind(AssertUnwindSafe(|| {
        let expected = u64::try_from(revision).map_err(|_| INVALID_REQUEST)?;
        let change = match choice {
            7 => ActivityChange::MarkRead,
            8 => ActivityChange::MarkUnread,
            n => ActivityChange::React(
                LocalReaction::try_from(i64::from(n)).map_err(|_| INVALID_REQUEST)?,
            ),
        };
        let path = read_path(&mut env, &path)?;
        let owner = identifier(&mut env, &owner)?;
        let thread = identifier(&mut env, &thread)?;
        let message = identifier(&mut env, &message)?;
        READER
            .with_borrow_mut(|reader| {
                reader.change_activity(
                    Path::new(&path),
                    &owner,
                    &thread,
                    &message,
                    expected,
                    change,
                )
            })
            .map_err(|e| match e.code() {
                "input_invalid" => INVALID_REQUEST,
                "activity_stale" => STALE,
                _ => FAILED,
            })
    }));
    if env.exception_check().unwrap_or(true) {
        return ptr::null_mut();
    }
    let (status, current) = match result {
        Ok(Ok(reply)) => {
            let Ok(value) = activity(&mut env, reply.current) else {
                return ptr::null_mut();
            };
            (if reply.conflict { CONFLICT } else { 0 }, value)
        }
        Ok(Err(code)) => (code, JObject::null()),
        Err(_) => (FAILED, JObject::null()),
    };
    env.new_object(
        "org/messengpui/nativeapp/NativeInboxActivity$Result",
        "(ILorg/messengpui/nativeapp/NativeInbox$Activity;)V",
        &[JValue::Int(status), JValue::Object(&current)],
    )
    .map(JObject::into_raw)
    .unwrap_or(ptr::null_mut())
}
