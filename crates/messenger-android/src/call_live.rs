//! JNI bridge to a call that goes on in this process: there is one at a time. What it is about stays in
//! `messenger-call`; from here on it is only numbers and samples.

use crate::{
    call_open::{Between, enter, open},
    inbox_jni::{identifier, read_path},
};
use jni::{
    JNIEnv,
    objects::{JByteArray, JClass, JLongArray, JObject, JObjectArray, JShortArray, JString},
    sys::{jboolean, jint, jlong, jobjectArray},
};
use messenger_call::{
    live::Live,
    session::{End, News, Person},
    talk::PICTURE_CLOCK,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    ptr,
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
        News::People => 9,
        News::Over(End::Ended | End::Left) => 10,
        News::Over(End::Elsewhere) => 11,
        News::Over(End::Lost) => 12,
        News::Over(End::Unproven) => 13,
        News::Over(End::Failed) => 14,
        News::Over(End::Unanswered) => 15,
    }
}

/// So many people can be rung for one call.
const MOST_RUNG: jint = 50;

/// Opens a call with what Java gave, and keeps it as the one there is. False when this device cannot.
fn keep(
    env: &mut JNIEnv<'_>,
    directory: &JString<'_>,
    account: &JString<'_>,
    data_key: &JByteArray<'_>,
    cookies: &JString<'_>,
    peer: &JString<'_>,
    opened: impl FnOnce(&Between<'_>) -> Option<Live>,
) -> jboolean {
    catch_unwind(AssertUnwindSafe(|| {
        let directory = read_path(env, directory).ok()?;
        let account = identifier(env, account).ok()?;
        let peer = identifier(env, peer).ok()?;
        let data_key = Zeroizing::new(env.convert_byte_array(data_key).ok()?);
        let cookies = Zeroizing::new(String::from(env.get_string(cookies).ok()?));
        let between = Between { directory: Path::new(&directory), account: &account, data_key: &data_key, cookies: &cookies, peer: &peer };
        let live = opened(&between)?;
        *LIVE.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(live));
        Some(())
    }))
    .ok()
    .flatten()
    .is_some()
    .into()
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
    keep(&mut env, &directory, &account, &data_key, &cookies, &peer, |between| open(between, (calls != 0).then_some(video != 0)))
}

/// Goes into the call of a `group`, or begins one where there is none. Nobody is rung. Otherwise as `openNative`.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_enterNative(
    mut env: JNIEnv<'_>,
    _class: JClass<'_>,
    directory: JString<'_>,
    account: JString<'_>,
    data_key: JByteArray<'_>,
    cookies: JString<'_>,
    group: JString<'_>,
    video: jboolean,
) -> jboolean {
    keep(&mut env, &directory, &account, &data_key, &cookies, &group, |between| enter(between, video != 0))
}

/// An id and how they are, for each: "2" is only rung so far, "1" is muted, "0" can be heard.
fn pairs(people: Vec<Person>) -> Vec<String> {
    let one = |person: Person| {
        let is = if person.ringing { "2" } else if person.muted { "1" } else { "0" };
        [person.id, is.to_owned()]
    };
    people.into_iter().flat_map(one).collect()
}

/// Rings these people of the group.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_inviteNative(mut env: JNIEnv<'_>, _class: JClass<'_>, people: JObjectArray<'_>) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let mut all = Vec::new();
        for at in 0..env.get_array_length(&people).ok()?.min(MOST_RUNG) {
            let id = JString::from(env.get_object_array_element(&people, at).ok()?);
            all.push(identifier(&mut env, &id).ok()?);
            env.delete_local_ref(id).ok()?;
        }
        live()?.invite(all);
        Some(())
    }));
}

/// Who is in the call of a group now, without this side, as [`pairs`] has them. Null when there is no call.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_peopleNative(mut env: JNIEnv<'_>, _class: JClass<'_>) -> jobjectArray {
    catch_unwind(AssertUnwindSafe(|| {
        let all = pairs(live()?.people());
        let array = env.new_object_array(jint::try_from(all.len()).ok()?, "java/lang/String", JObject::null()).ok()?;
        for (index, value) in (0..).zip(&all) {
            let text = env.auto_local(env.new_string(value).ok()?);
            env.set_object_array_element(&array, index, &text).ok()?;
        }
        Some(array.into_raw())
    }))
    .ok()
    .flatten()
    .unwrap_or(ptr::null_mut())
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
        live.refresh(&Arc::default());
    }
}

/// This device is in another network now.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeCallLine_movedNative(_env: JNIEnv<'_>, _class: JClass<'_>) {
    if let Some(live) = live() {
        live.moved();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_are_an_id_and_how_they_are() {
        let person = |id: &str, ringing, muted| Person { id: id.into(), ringing, muted, shows: Vec::new() };
        assert_eq!(pairs(vec![person("31", false, true), person("32", true, false), person("33", false, false)]), ["31", "1", "32", "2", "33", "0"]);
        assert!(pairs(Vec::new()).is_empty());
    }
}
