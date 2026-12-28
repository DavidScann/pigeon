//! JNI bridge to a call that goes on in this process: there is one at a time. What it is about stays in
//! `messenger-call`; from here on it is only numbers and samples.

use crate::{
    e2ee_connector::load_state,
    e2ee_store::EncryptedFileStore,
    inbox_jni::{identifier, read_path},
};
use jni::{
    JNIEnv,
    objects::{JByteArray, JClass, JLongArray, JShortArray, JString},
    sys::{jboolean, jint, jlong},
};
use messenger_call::{
    live::Live,
    session::{End, Myself, News},
    talk::PICTURE_CLOCK,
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

/// Waits for `peer`, who calls already, or `calls` them, with the camera on or not. False when this device cannot. Reads a file.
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
    video: jboolean,
) -> jboolean {
    catch_unwind(AssertUnwindSafe(|| {
        let directory = read_path(&mut env, &directory).ok()?;
        let account = identifier(&mut env, &account).ok()?;
        let peer = identifier(&mut env, &peer).ok()?;
        let data_key = Zeroizing::new(env.convert_byte_array(&data_key).ok()?);
        let cookies = Zeroizing::new(String::from(env.get_string(&cookies).ok()?));
        let me = myself(Path::new(&directory), &account, &data_key, &peer)?;
        let live = if calls != 0 { Live::call(&cookies, me, peer, video != 0) } else { Live::listen(&cookies, me, peer) }.ok()?;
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

/// Whether the camera is on.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_cameraNative(_env: JNIEnv<'_>, _class: JClass<'_>, on: jboolean) {
    if let Some(live) = live() {
        live.camera(on != 0);
    }
}

/// No encoded picture is larger. The other side could otherwise name any size.
const LARGEST: usize = 1 << 20;

/// Takes the first `size` bytes, a picture of the camera, so many microseconds after the first one.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_showNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    picture: JByteArray<'_>,
    size: jint,
    micros: jlong,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let live = live()?;
        let mut all = vec![0; usize::try_from(size).ok()?.min(LARGEST)];
        env.get_byte_array_region(&picture, 0, &mut all).ok()?;
        let all: Vec<u8> = all.into_iter().map(i8::cast_unsigned).collect();
        live.show(&all, u64::try_from(micros).ok()?.checked_mul(u64::from(PICTURE_CLOCK))? / 1_000_000);
        Some(())
    }));
}

/// Whether the camera's next picture has to need none before it. Said once.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_wantsFreshNative(_env: JNIEnv<'_>, _class: JClass<'_>) -> jboolean {
    live().is_some_and(|live| live.wants_refresh()).into()
}

/// How many bits a second the camera's pictures may have, or 0 while that is not known.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_rateNative(_env: JNIEnv<'_>, _class: JClass<'_>) -> jint {
    live().map_or(0, |live| jint::try_from(live.rate()).unwrap_or(jint::MAX))
}

/// Waits so many milliseconds for the other side's next picture, and gives its size. 0 when there is none, and -1
/// when it is too large for `picture`. `about` is told when it is from, in microseconds, whether it needs none
/// before it, and whether nothing before it was lost.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_pictureNative(
    env: JNIEnv<'_>,
    _class: JClass<'_>,
    picture: JByteArray<'_>,
    about: JLongArray<'_>,
    wait: jint,
) -> jint {
    let wait = Duration::from_millis(wait.clamp(0, 10_000) as u64);
    catch_unwind(AssertUnwindSafe(|| {
        let seen = live()?.seen(wait)?;
        if seen.picture.len() > usize::try_from(env.get_array_length(&picture).ok()?).ok()? {
            return Some(-1);
        }
        let bytes: Vec<i8> = seen.picture.iter().copied().map(u8::cast_signed).collect();
        env.set_byte_array_region(&picture, 0, &bytes).ok()?;
        let micros = u128::from(seen.at) * 1_000_000 / u128::from(PICTURE_CLOCK);
        env.set_long_array_region(&about, 0, &[jlong::try_from(micros).ok()?, seen.fresh.into(), seen.whole.into()]).ok()?;
        jint::try_from(bytes.len()).ok()
    }))
    .ok()
    .flatten()
    .unwrap_or(0)
}

/// The other side's pictures can't be read before one that needs none before it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_refreshNative(_env: JNIEnv<'_>, _class: JClass<'_>) {
    if let Some(live) = live() {
        live.refresh();
    }
}

/// This device is in another network now.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_movedNative(_env: JNIEnv<'_>, _class: JClass<'_>) {
    if let Some(live) = live() {
        live.moved();
    }
}
