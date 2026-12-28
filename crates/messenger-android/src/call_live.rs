//! JNI bridge to a call that goes on in this process: there is one at a time. What it is about stays in
//! `messenger-call`; from here on it is only numbers and samples.

use crate::{
    e2ee_connector::load_state,
    e2ee_store::EncryptedFileStore,
    inbox_jni::{identifier, read_path},
};
use jni::{
    JNIEnv,
    objects::{JByteArray, JClass, JShortArray, JString},
    sys::{jboolean, jint},
};
use messenger_call::{
    live::Live,
    session::{End, Myself, News},
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};
use zeroize::Zeroizing;

static LIVE: Mutex<Option<Arc<Live>>> = Mutex::new(None);

fn live() -> Option<Arc<Live>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// As `NativeCallLine` names them.
fn number(news: News) -> jint {
    match news {
        News::Rings { video: false } => 1,
        News::Rings { video: true } => 2,
        News::NotForUs => 3,
        News::Connecting => 4,
        News::Talking => 5,
        News::Cut => 6,
        News::Shows(true) => 7,
        News::Shows(false) => 8,
        News::Over(End::Ended | End::Left) => 10,
        News::Over(End::Elsewhere) => 11,
        News::Over(End::Lost) => 12,
        News::Over(End::Unproven) => 13,
        News::Over(End::Failed) => 14,
        News::Over(End::Unanswered) => 15,
    }
}

/// This device as encrypted chats know it, with what they know of the caller's.
fn myself(directory: &Path, account: &str, data_key: &[u8], peer: &str) -> Option<Myself> {
    let store = EncryptedFileStore::new(directory, account, data_key).ok()?;
    let state = load_state(&store, account.parse().ok()?).ok()??;
    Some(Myself {
        account: account.to_owned(),
        device: state.wa_device_id()?.into(),
        identity: state.identity().clone(),
        known: state.remote_identities(peer),
    })
}

/// Waits for `peer`, who calls already, or calls them. False when this device cannot. Reads a file.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_openNative(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    directory: JString<'_>,
    account: JString<'_>,
    data_key: JByteArray<'_>,
    cookies: JString<'_>,
    peer: JString<'_>,
    calls: jboolean,
) -> jboolean {
    catch_unwind(AssertUnwindSafe(|| {
        let directory = read_path(&mut env, &directory).ok()?;
        let account = identifier(&mut env, &account).ok()?;
        let peer = identifier(&mut env, &peer).ok()?;
        let data_key = Zeroizing::new(env.convert_byte_array(&data_key).ok()?);
        let cookies = Zeroizing::new(String::from(env.get_string(&cookies).ok()?));
        let me = myself(Path::new(&directory), &account, &data_key, &peer)?;
        let live = if calls != 0 { Live::call(&cookies, me, peer, false) } else { Live::listen(&cookies, me, peer) }.ok()?;
        *LIVE.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(live));
        Some(())
    }))
    .ok()
    .flatten()
    .is_some()
    .into()
}

/// Waits so many milliseconds for something new; 0 when there is nothing.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_newsNative(_env: JNIEnv<'_>, _class: JClass<'_>, wait: jint) -> jint {
    let wait = Duration::from_millis(wait.clamp(0, 10_000) as u64);
    catch_unwind(|| live()?.news(wait).map(number)).ok().flatten().unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_answerNative(_env: JNIEnv<'_>, _class: JClass<'_>) {
    if let Some(live) = live() {
        live.answer();
    }
}

/// Declines or hangs up. The last words are still said.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_leaveNative(_env: JNIEnv<'_>, _class: JClass<'_>) {
    if let Some(live) = live() {
        live.leave();
    }
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_muteNative(_env: JNIEnv<'_>, _class: JClass<'_>, muted: jboolean) {
    if let Some(live) = live() {
        live.mute(muted != 0);
    }
}

/// How many samples one turn of the microphone or the speaker may have.
const MOST: usize = 48_000;

/// Takes the first `count` samples of the microphone.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_saidNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    samples: JShortArray<'_>,
    count: jint,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let live = live()?;
        let mut all = vec![0; usize::try_from(count).ok()?.min(MOST)];
        env.get_short_array_region(&samples, 0, &mut all).ok()?;
        live.said(&mut all);
        Some(())
    }));
}

/// Fills all of `samples` with what the speaker plays next.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_playNative(env: JNIEnv<'_>, _class: JClass<'_>, samples: JShortArray<'_>) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let live = live()?;
        let mut all = vec![0; usize::try_from(env.get_array_length(&samples).ok()?).ok()?.min(MOST)];
        live.play(&mut all);
        env.set_short_array_region(&samples, 0, &all).ok()
    }));
}
