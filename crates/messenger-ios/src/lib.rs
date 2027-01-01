//! The C boundary of the iOS app: `pigeon_ask` and `pigeon_free`, declared in `include/pigeon.h`.
//! What can be asked is in `messenger_android::app_bridge`.

use std::ffi::{CString, c_char};
use zeroize::Zeroize;

mod call;
mod sticker;

/// Longer than any question the app asks: a text message and its addresses.
const MAX_QUESTION: usize = 256 * 1024;

/// Answers a JSON question of `length` bytes with JSON, NUL-terminated. Give the answer to
/// `pigeon_free`. Null only for a null, empty or oversized question. Call it off the main thread.
///
/// # Safety
/// `question` must point to `length` readable bytes, or be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_ask(question: *const u8, length: usize) -> *mut c_char {
    if question.is_null() || length == 0 || length > MAX_QUESTION { return std::ptr::null_mut(); }
    // SAFETY: the caller promises `length` readable bytes, and they are only borrowed for this call.
    let question = unsafe { std::slice::from_raw_parts(question, length) };
    // JSON escapes a NUL, so the answer never contains one.
    CString::new(messenger_android::app_bridge::answer(question)).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Wipes and frees an answer. Null is fine.
///
/// # Safety
/// `answer` must come from `pigeon_ask` and not have been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_free(answer: *mut c_char) {
    if answer.is_null() { return; }
    // SAFETY: the caller promises that this is the pointer `pigeon_ask` gave away.
    unsafe { CString::from_raw(answer) }.into_bytes().zeroize();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn a_question_is_answered_and_freed() {
        let question = br#"{"op":"account","cookies":"c_user=1; xs=a; datr=c"}"#;
        unsafe {
            let answer = pigeon_ask(question.as_ptr(), question.len());
            assert_eq!(CStr::from_ptr(answer).to_str().unwrap(), r#"{"account":"1","ok":true}"#);
            pigeon_free(answer);
            assert!(pigeon_ask(std::ptr::null(), 4).is_null());
            assert!(pigeon_ask(question.as_ptr(), 0).is_null());
            pigeon_free(std::ptr::null_mut());
        }
    }
}
