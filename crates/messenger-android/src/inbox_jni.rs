//! Strict, bounded Java strings and worker state shared by local inbox bridges.

use jni::{
    JNIEnv,
    objects::{JCharArray, JString},
    sys::jint,
};
use messenger_core::sqlite::inbox::InboxReader;
use std::cell::RefCell;

// NativeInbox serializes database requests on one worker. Keep its integrity
// watch until idle retirement and never store Java references in native state.
thread_local! {
    pub(crate) static READER: RefCell<InboxReader> = RefCell::new(InboxReader::default());
}

pub(crate) const INVALID_REQUEST: jint = 1;
const PATH_UTF16_MAX: i32 = 4_096;

pub(crate) fn identifier(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Result<String, jint> {
    let text = read_text(env, value, 512)?;
    if text.is_empty() || text.len() > 512 {
        return Err(INVALID_REQUEST);
    }
    Ok(text)
}

/// The set a picture is sent with, as "ID size index", or null for none. The outer `None` is a refusal.
pub(crate) fn photo_set(env: &mut JNIEnv<'_>, value: &JString<'_>)
    -> Option<Option<messenger_protocol::e2ee_message::PhotoSet>> {
    if value.is_null() {
        return Some(None);
    }
    let text = read_text(env, value, 128).ok()?;
    let mut parts = text.split(' ');
    let (id, size, index) = (parts.next()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    messenger_protocol::e2ee_message::PhotoSet::new(id, size, index).filter(|_| parts.next().is_none()).map(Some)
}

pub(crate) fn read_path(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Result<String, jint> {
    let path = read_text(env, value, PATH_UTF16_MAX)?;
    if path.is_empty() || path.contains('\0') {
        return Err(INVALID_REQUEST);
    }
    Ok(path)
}

pub(crate) fn read_text(
    env: &mut JNIEnv<'_>,
    value: &JString<'_>,
    max_utf16: i32,
) -> Result<String, jint> {
    if value.is_null() {
        return Err(INVALID_REQUEST);
    }
    // Bound the copy before allocating and reject unpaired surrogates. A lossy
    // string conversion could turn distinct local identifiers into the same key.
    let length = env
        .call_method(value, "length", "()I", &[])
        .and_then(|v| v.i())
        .map_err(|_| INVALID_REQUEST)?;
    if !(0..=max_utf16).contains(&length) {
        return Err(INVALID_REQUEST);
    }
    let chars = env
        .call_method(value, "toCharArray", "()[C", &[])
        .and_then(|v| v.l())
        .map_err(|_| INVALID_REQUEST)?;
    let mut units = vec![0u16; length as usize];
    env.get_char_array_region(JCharArray::from(chars), 0, &mut units)
        .map_err(|_| INVALID_REQUEST)?;
    String::from_utf16(&units).map_err(|_| INVALID_REQUEST)
}
