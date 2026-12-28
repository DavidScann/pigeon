//! What `messenger-app` works out for every app, handed to Java's screens. Nothing here reads a file or the network, so
//! all of it may be called on the main thread.

use jni::{
    JNIEnv,
    objects::{JClass, JIntArray, JLongArray, JObject, JObjectArray, JString, JValue},
    sys::{jboolean, jfloat, jfloatArray, jint, jintArray, jlong, jobject, jstring},
};
use messenger_app::{data::Kind, emoji, emoticons, look::{self, Theme, Usual, WHITE, Worn}, names, paper, photos::{Photo, together}, rights::{Folder, Standing}, stories::{self, Place, Spot}, words::{self, Newest}};
use std::{panic::{AssertUnwindSafe, catch_unwind}, ptr};

/// Colors are opaque in Java, and have no such part here.
fn solid(color: u32) -> jint { (color & WHITE | 0xff00_0000) as jint }

/// The numbers of an array, as their bits.
fn numbers(env: &JNIEnv<'_>, array: &JIntArray<'_>) -> Option<Vec<u32>> {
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

/// How a chat looks in that theme, or without a line in one color, and with a photo of the person's own behind it when
/// `photo` names one.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_wornNative(mut env: JNIEnv<'_>, _: JClass<'_>, line: JString<'_>, color: jint, dark: jboolean, ground: jint, incoming: jint, photo: JString<'_>) -> jobject {
    made(|| {
        let usual = Usual { dark: dark != 0, ground: ground as u32 & WHITE, incoming: incoming as u32 & WHITE };
        let mut worn = if line.is_null() { Worn::plain(color as u32 & WHITE, usual) } else { Theme::read(&String::from(env.get_string(&line).ok()?))?.worn(usual) };
        if !photo.is_null() { worn = Worn { picture: env.get_string(&photo).ok()?.into(), ..worn.over_photo() }; }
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
    made(|| Some(look::reads_on(ink as u32, &numbers(&env, &back)?))).unwrap_or(false).into()
}

/// White or black, whichever reads better on this color.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_inkNative(_: JNIEnv<'_>, _: JClass<'_>, ground: jint) -> jint { solid(look::better(&[ground as u32])) }

/// A color this strong, of 255, over another.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_overNative(_: JNIEnv<'_>, _: JClass<'_>, color: jint, under: jint, strength: jint) -> jint {
    solid(look::over(color as u32, under as u32, strength.clamp(0, 255) as u32))
}

/// The folded paper behind a call: its ground and how many flaps a layer has, then of each layer its reach and of each
/// flap the shoulder, the tip, the crease and its two colors. A color is a whole number that a float holds exactly.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeLook_foldNative(
    env: JNIEnv<'_>, _: JClass<'_>, pixels: JIntArray<'_>, height: jfloat, x: jfloat, y: jfloat, radius: jfloat,
) -> jfloatArray {
    made(|| {
        let sheet = paper::fold(&numbers(&env, &pixels)?, height, [x, y], radius);
        let mut all: Vec<jfloat> = vec![sheet.ground as f32, sheet.layers.first()?.flaps.len() as f32];
        for layer in &sheet.layers {
            all.push(layer.reach);
            for flap in &layer.flaps {
                let [_, shoulder, tip] = flap.corners;
                all.extend([shoulder, tip, flap.crease].concat());
                all.extend([flap.near as f32, flap.far as f32]);
            }
        }
        let array = env.new_float_array(i32::try_from(all.len()).ok()?).ok()?;
        env.set_float_array_region(&array, 0, &all).ok()?;
        Some(array.into_raw())
    }).unwrap_or(ptr::null_mut())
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
        let (senders, sets, places) = (strings(&mut env, &senders)?, strings(&mut env, &sets)?, numbers(&env, &places)?);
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

/// Who stands in the row over the chats, and where. The people have one place in each array, the closest first: `flags`
/// from the lowest bit are the account itself, something up, a story not seen, a note, that note answered; `minutes` is
/// since when they are active or -1, and `notes` when the note came, in Unix seconds. Then the chats whose person is
/// active. Gives a person as their place, and a chat as -1 less its own.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeRows_storiesNative(
    mut env: JNIEnv<'_>, _: JClass<'_>, ids: JObjectArray<'_>, threads: JObjectArray<'_>, flags: JIntArray<'_>, minutes: JIntArray<'_>, notes: JLongArray<'_>,
    chats: JObjectArray<'_>, since: JIntArray<'_>, now: jlong,
) -> jintArray {
    made(|| {
        let (ids, threads, chats) = (strings(&mut env, &ids)?, strings(&mut env, &threads)?, strings(&mut env, &chats)?);
        let (flags, minutes, since) = (numbers(&env, &flags)?, numbers(&env, &minutes)?, numbers(&env, &since)?);
        let mut at = vec![0; ids.len()];
        env.get_long_array_region(&notes, 0, &mut at).ok()?;
        if [threads.len(), flags.len(), minutes.len()] != [at.len(); 3] || since.len() != chats.len() { return None; }
        let known = |minutes: u32| Some(i64::from(minutes as jint)).filter(|minutes| *minutes >= 0);
        let people: Vec<Place> = (0..at.len()).map(|n| {
            let flag = |bit: u32| flags[n] >> bit & 1 == 1;
            Place { id: ids[n].as_deref().unwrap_or_default(), thread: threads[n].as_deref(), own: flag(0), shown: flag(1), unseen: flag(2), note: flag(3).then_some((at[n], flag(4))), minutes: known(minutes[n]) }
        }).collect();
        let chats: Vec<_> = chats.iter().zip(since).map(|(chat, since)| (chat.as_deref().unwrap_or_default(), known(since))).collect();
        let row: Vec<jint> = stories::order(&people, &chats, now).into_iter().map(|spot| match spot { Spot::Person(at) => at as jint, Spot::Chat(at) => -1 - at as jint }).collect();
        Some(ints(&env, &row)?.into_raw())
    }).unwrap_or(ptr::null_mut())
}

/// The places of the people meant by the start of a name, each of whom has two.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeRows_meantNative(mut env: JNIEnv<'_>, _: JClass<'_>, shown: JObjectArray<'_>, others: JObjectArray<'_>, typed: JString<'_>) -> jintArray {
    made(|| {
        let (shown, others, typed) = (strings(&mut env, &shown)?, strings(&mut env, &others)?, text(&mut env, &typed)?);
        let people = shown.iter().zip(&others).map(|(shown, other)| [shown, other].map(|name| name.as_deref().unwrap_or_default()));
        let meant: Vec<jint> = names::meant(people, &typed).into_iter().map(|at| at as jint).collect();
        Some(ints(&env, &meant)?.into_raw())
    }).unwrap_or(ptr::null_mut())
}

/// Which of someone's two names to write for the one typed.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeRows_calledNative(env: JNIEnv<'_>, _: JClass<'_>, shown: JString<'_>, own: JString<'_>, typed: JString<'_>) -> jstring {
    said(env, |env| {
        let (shown, own, typed) = (text(env, &shown)?, text(env, &own)?, text(env, &typed)?);
        Some(names::called(&shown, &own, &typed).into())
    })
}

/// What a chat offers, or what stands `instead` of the field to write in. `flags` from the lowest bit are encrypted,
/// member, listed, admin, a known other person, blocked, restricted, a known approval, an invite link.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeRows_offersNative(env: JNIEnv<'_>, _: JClass<'_>, kind: jint, folder: jint, flags: jint, sealed: JIntArray<'_>, instead: jboolean) -> jintArray {
    made(|| {
        let flag = |bit: u32| flags >> bit & 1 == 1;
        let chat = Standing {
            encrypted: flag(0), kind: kind.into(), folder: Folder::numbered(folder.into()), member: flag(1), listed: flag(2), admin: flag(3), peer: flag(4), blocked: flag(5),
            restricted: flag(6), approval: flag(7), invite: flag(8), sealed: numbers(&env, &sealed)?.into_iter().map(i64::from).collect(),
        };
        let offers = if instead != 0 { chat.instead() } else { chat.offers() };
        Some(ints(&env, &offers.into_iter().map(|offer| offer as jint).collect::<Vec<_>>())?.into_raw())
    }).unwrap_or(ptr::null_mut())
}

/// An audience of a note as Messenger names it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_audienceNative(env: JNIEnv<'_>, _: JClass<'_>, code: JString<'_>) -> jstring {
    said(env, |env| Some(stories::audience(&text(env, &code)?).into()))
}

/// A text of Java's, empty for null.
fn text(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Option<String> {
    if value.is_null() { return Some(String::new()); }
    Some(env.get_string(value).ok()?.into())
}

/// A text for Java, or null for none.
fn said(env: JNIEnv<'_>, make: impl FnOnce(&mut JNIEnv<'_>) -> Option<String>) -> jstring {
    let mut env = env;
    made(|| { let words = make(&mut env)?; Some(env.new_string(words).ok()?.into_raw()) }).unwrap_or(ptr::null_mut())
}

/// The line that stands for an attachment, or null for text. `here` for one whose content is shown.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_labelNative(env: JNIEnv<'_>, _: JClass<'_>, kind: jint, here: jboolean) -> jstring {
    let kind = Kind::coded(kind.into());
    said(env, |_| if here != 0 { kind.shown_label() } else { kind.label() }.map(str::to_owned))
}

/// "Ada sent a photo.", or null where the label says it better. `who` is null where the title already names them.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_sentNative(env: JNIEnv<'_>, _: JClass<'_>, kind: jint, who: JString<'_>) -> jstring {
    said(env, |env| {
        let name = text(env, &who)?;
        Kind::coded(kind.into()).sent((!who.is_null()).then_some(name.as_str()))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_reactedNative(env: JNIEnv<'_>, _: JClass<'_>, emoji: JString<'_>, kind: jint) -> jstring {
    said(env, |env| Some(words::reacted(&text(env, &emoji)?, Kind::coded(kind.into()))))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_unsentNative(env: JNIEnv<'_>, _: JClass<'_>, name: JString<'_>, own: jboolean) -> jstring {
    said(env, |env| Some(words::unsent(&text(env, &name)?, own != 0)))
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_noticeNative(env: JNIEnv<'_>, _: JClass<'_>, kind: jint, body: JString<'_>) -> jstring {
    said(env, |env| Some(words::notice(Kind::coded(kind.into()), &text(env, &body)?)))
}

/// What the message says or is. `card` is what its link is called, or null.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_displayNative(env: JNIEnv<'_>, _: JClass<'_>, kind: jint, body: JString<'_>, here: jboolean, card: JString<'_>) -> jstring {
    said(env, |env| {
        let (body, link) = (text(env, &body)?, text(env, &card)?);
        Some(words::display(Kind::coded(kind.into()), &body, here != 0, (!card.is_null()).then_some(link.as_str())))
    })
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_typingNative(env: JNIEnv<'_>, _: JClass<'_>, names: JObjectArray<'_>) -> jstring {
    said(env, |env| Some(words::typing(&strings(env, &names)?.into_iter().map(Option::unwrap_or_default).collect::<Vec<_>>())))
}

/// The line under a chat's name. `flags`, from the lowest bit: ours, content shown here, only a card, edited, unsent.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_previewNative(
    env: JNIEnv<'_>, _: JClass<'_>, title: JString<'_>, sender: JString<'_>, kind: jint, body: JString<'_>, card: JString<'_>, flags: jint, unread: jint,
    emoji: JString<'_>, who: JString<'_>, target: jint,
) -> jstring {
    said(env, |env| {
        let [title, sender, body, link, face, name] = [&title, &sender, &body, &card, &emoji, &who].map(|value| text(env, value));
        let (title, sender, body, link, face, name) = (title?, sender?, body?, link?, face?, name?);
        let flag = |bit: u32| flags >> bit & 1 == 1;
        Some(words::preview(&Newest {
            title: &title, any: true, sender: &sender, own: flag(0), kind: Kind::coded(kind.into()), body: &body, here: flag(1), card: (!card.is_null()).then_some(link.as_str()),
            card_only: flag(2), edited: flag(3), unsent: flag(4), unread: unread.into(),
            reaction: (!emoji.is_null()).then(|| (face.as_str(), name.as_str(), Kind::coded(target.into()))),
        }))
    })
}

/// How many emoji a text is made of, or -1 when it holds anything else but spaces.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_emojiNative(mut env: JNIEnv<'_>, _: JClass<'_>, value: JString<'_>) -> jint {
    made(|| Some(emoji::count(&text(&mut env, &value)?)? as jint)).unwrap_or(-1)
}

/// The emoji for the emoticon a text ends with, or with `closed` for the one before its last sign: the length of the
/// emoticon as one character, then the emoji. Nothing where there is none.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_emoticonNative(env: JNIEnv<'_>, _: JClass<'_>, before: JString<'_>, closed: jboolean) -> jstring {
    said(env, |env| {
        let before = text(env, &before)?;
        let (signs, emoji) = if closed != 0 { emoticons::closed(&before) } else { emoticons::last(&before) }?;
        Some(format!("{}{emoji}", char::from(signs.len() as u8)))
    })
}

/// Where each `:3` and `:v` starts that is drawn as a face.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_drawnNative(mut env: JNIEnv<'_>, _: JClass<'_>, value: JString<'_>) -> jintArray {
    made(|| {
        let drawn: Vec<jint> = emoticons::drawn_in_units(&text(&mut env, &value)?).into_iter().map(|at| at as jint).collect();
        Some(ints(&env, &drawn)?.into_raw())
    }).unwrap_or(ptr::null_mut())
}

/// Whether it is one complete emoji without anything beside it.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_messengpui_nativeapp_NativeWords_singleEmojiNative(mut env: JNIEnv<'_>, _: JClass<'_>, value: JString<'_>) -> jboolean {
    made(|| Some(emoji::single(&text(&mut env, &value)?))).unwrap_or(false).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_core::sqlite::inbox::MessageKind;

    /// The core and the apps each name what came; a saved row, a notice and a list say one thing.
    #[test]
    fn the_core_and_the_apps_call_a_message_the_same() {
        for code in 0..64 {
            let kind = Kind::coded(code);
            let Some(saved) = MessageKind::from_code(code) else { assert!(matches!(kind, Kind::Text | Kind::Event), "{code}"); continue };
            assert_eq!(Kind::named(&format!("{saved:?}")), kind, "{saved:?}");
            assert_eq!(saved.unshown_line().is_some(), kind.unshown(), "{saved:?}");
            if let Some(line) = saved.unshown_line() { assert_eq!(kind.label(), Some(line)); }
            assert_eq!(saved.shown_line(), kind.shown_label(), "{saved:?}");
        }
    }
}
