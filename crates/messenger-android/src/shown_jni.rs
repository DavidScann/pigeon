//! What `messenger-app` works out for every app, handed to Java's screens. Nothing here reads a file or the network, so
//! all of it may be called on the main thread.

use jni::{
    JNIEnv,
    objects::{JClass, JIntArray, JLongArray, JObject, JObjectArray, JString, JValue},
    sys::{jboolean, jint, jintArray, jobject},
};
use messenger_app::{look::{self, Theme, Usual, WHITE}, photos::{Photo, together}};
use std::{panic::{AssertUnwindSafe, catch_unwind}, ptr};

/// Colors are opaque in Java, and have no such part here.
fn solid(color: u32) -> jint { (color & WHITE | 0xff00_0000) as jint }

/// The numbers of an array, as their bits.
fn colors(env: &JNIEnv<'_>, array: &JIntArray<'_>) -> Option<Vec<u32>> {
    let mut read = vec![0; env.get_array_length(array).ok()? as usize];
    env.get_int_array_region(array, 0, &mut read).ok()?;
    Some(read.into_iter().map(|color| color as u32).collect())
}

fn ints<'local>(env: &JNIEnv<'local>, values: &[jint]) -> Option<JIntArray<'local>> {
    let array = env.new_int_array(values.len() as jint).ok()?;
    env.set_int_array_region(&array, 0, values).ok()?;
    Some(array)
}

fn stops<'local>(env: &JNIEnv<'local>, colors: &[u32]) -> Option<JIntArray<'local>> {
    ints(env, &colors.iter().copied().map(solid).collect::<Vec<_>>())
}

/// Nothing where it could not be made, after which Java has its exception, if there is one.
fn made<T>(make: impl FnOnce() -> Option<T>) -> Option<T> { catch_unwind(AssertUnwindSafe(make)).ok().flatten() }

/// A theme of the core's list, or null for a line that does not read.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_themeNative(mut env: JNIEnv<'_>, _: JClass<'_>, line: JString<'_>) -> jobject {
    made(|| {
        let said = String::from(env.get_string(&line).ok()?);
        let theme = Theme::read(&said)?;
        let name = env.new_string(&theme.name).ok()?;
        let theme = env.new_object("org/messengpui/nativeapp/ChatTheme", "(JLjava/lang/String;Ljava/lang/String;IIZ)V", &[
            JValue::Long(theme.id), JValue::Object(&name), JValue::Object(&line), JValue::Int(solid(theme.plain(false))), JValue::Int(solid(theme.plain(true))), JValue::Bool(theme.partial.into()),
        ]).ok()?;
        Some(theme.into_raw())
    }).unwrap_or(ptr::null_mut())
}

/// How a chat looks in that theme.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_wornNative(mut env: JNIEnv<'_>, _: JClass<'_>, line: JString<'_>, dark: jboolean, ground: jint, incoming: jint) -> jobject {
    made(|| {
        let said = String::from(env.get_string(&line).ok()?);
        let worn = Theme::read(&said)?.worn(Usual { dark: dark != 0, ground: ground as u32 & WHITE, incoming: incoming as u32 & WHITE });
        let single = [
            worn.accent, worn.accent_ink, worn.bar, worn.bar_ink, worn.bar_line, worn.bar_keys, worn.foot, worn.foot_ink, worn.foot_line, worn.foot_keys,
            worn.field, worn.field_ink, worn.field_hint, worn.ground_ink, worn.quote_ink, worn.own.ink, worn.other.as_ref().map_or(0, |other| other.ink),
        ].map(solid);
        let mut single = single.to_vec();
        single.push((worn.quote | look::QUOTED << 24) as jint);
        let (single, own, back) = (ints(&env, &single)?, stops(&env, &worn.own.stops)?, stops(&env, &worn.back)?);
        let other = match &worn.other { Some(other) => stops(&env, &other.stops)?.into(), None => JObject::null() };
        let picture = env.new_string(&worn.picture).ok()?;
        let look = env.new_object("org/messengpui/nativeapp/ThemeLook", "([I[I[I[ILjava/lang/String;)V", &[
            JValue::Object(&single), JValue::Object(&own), JValue::Object(&other), JValue::Object(&back), JValue::Object(&picture),
        ]).ok()?;
        Some(look.into_raw())
    }).unwrap_or(ptr::null_mut())
}

/// Whether words of this color read on all of a background gradient.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_readsNative(env: JNIEnv<'_>, _: JClass<'_>, ink: jint, back: JIntArray<'_>) -> jboolean {
    made(|| Some(look::reads_on(ink as u32, &colors(&env, &back)?))).unwrap_or(false).into()
}

/// White or black, whichever reads better on this color.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_inkNative(_: JNIEnv<'_>, _: JClass<'_>, ground: jint) -> jint { solid(look::better(&[ground as u32])) }

/// A color this strong, of 255, over another.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_overNative(_: JNIEnv<'_>, _: JClass<'_>, color: jint, under: jint, strength: jint) -> jint {
    solid(look::over(color as u32, under as u32, strength.clamp(0, 255) as u32))
}

/// A background gradient under the veil that words of this color need on it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_veiledNative(env: JNIEnv<'_>, _: JClass<'_>, ink: jint, back: JIntArray<'_>) -> jintArray {
    made(|| Some(stops(&env, &look::veiled(ink as u32, &colors(&env, &back)?))?.into_raw())).unwrap_or(ptr::null_mut())
}

/// The veil, with its strength, that words of this color need on a picture. Judges it in blocks of this many pixels.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_veilNative(env: JNIEnv<'_>, _: JClass<'_>, ink: jint, pixels: JIntArray<'_>, width: jint, block: jint) -> jint {
    made(|| {
        let (darkest, lightest) = look::extremes(&colors(&env, &pixels)?, usize::try_from(width).ok()?, usize::try_from(block).ok()?);
        Some((look::veil(ink as u32, darkest, lightest) << 24 | look::veil_of(ink as u32)) as jint)
    }).unwrap_or(0)
}

/// The strings of an array, each with nothing for null.
fn strings(env: &mut JNIEnv<'_>, array: &JObjectArray<'_>) -> Option<Vec<Option<String>>> {
    (0..env.get_array_length(array).ok()?).map(|at| {
        let one = env.get_object_array_element(array, at).ok()?;
        if one.is_null() { return Some(None); }
        // Of a long chat there are many, and Java keeps only so many at once.
        let one = env.auto_local(JString::from(one));
        let said = String::from(env.get_string(&one).ok()?);
        Some(Some(said))
    }).collect()
}

/// Which messages share a row. All of them have one place in each array, the oldest first: who sent a photo, or null
/// for a message that is none, the name of its set or null, its place in that, and its time. `starts` is the message
/// that begins a row of its own, or -1. Gives of each row how many it has, then those.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeRows_togetherNative(
    mut env: JNIEnv<'_>, _: JClass<'_>, senders: JObjectArray<'_>, sets: JObjectArray<'_>, places: JIntArray<'_>, times: JLongArray<'_>, starts: jint,
) -> jintArray {
    made(|| {
        let (senders, sets, places) = (strings(&mut env, &senders)?, strings(&mut env, &sets)?, colors(&env, &places)?);
        let mut at = vec![0; senders.len()];
        env.get_long_array_region(&times, 0, &mut at).ok()?;
        if sets.len() != at.len() || places.len() != at.len() { return None; }
        let photos: Vec<Photo> = (0..at.len()).map(|n| Photo {
            sender: senders[n].as_deref().unwrap_or_default(), set: sets[n].as_deref().map(|set| (set, i64::from(places[n] as jint))), at: at[n],
            may: senders[n].is_some(), starts: usize::try_from(starts) == Ok(n),
        }).collect();
        let rows: Vec<jint> = together(&photos).into_iter().flat_map(|(_, row)| std::iter::once(row.len()).chain(row)).map(|n| n as jint).collect();
        Some(ints(&env, &rows)?.into_raw())
    }).unwrap_or(ptr::null_mut())
}
