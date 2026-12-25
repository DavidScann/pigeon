//! The row above the chats: who has a note or a story up, and what it is.
//!
//! Reads, one request each and never repeated: the tray at most once in [`TRAY_EVERY`], then up to
//! five people's cards at a time. No address crosses into Java; a picture is named by the story or
//! person it belongs to. Seeing a story is told to its owner by one request, only for one a person
//! opened, and only while sending and "Share activity" are both on, as read receipts are.

use super::*;
use messenger_protocol::web_session::stories::{self, Card, Person};
use std::{collections::HashMap, time::{Duration, Instant}};

/// How soon the tray may be asked for again; until then the last one is given.
const TRAY_EVERY: Duration = Duration::from_secs(60);
/// Most stories remembered; a long session starts over.
const MAX_FILES: usize = 2_000;

#[derive(Default)]
pub(super) struct Memory {
    tray: Option<(Instant, Option<Vec<Person>>)>,
    /// By story ID: the bucket it is in, its file, and the still of a video.
    files: HashMap<String, (String, Option<String>, Option<String>)>,
}

impl Shared {
    /// A person a line: ID, name, whether something is up, whether it was seen.
    pub(super) fn story_tray(&self, now: Instant) -> Option<Vec<String>> {
        if let Some((at, last)) = &lock(&self.stories).tray
            && now.saturating_duration_since(*at) < TRAY_EVERY {
            return last.as_deref().map(people);
        }
        let found = self.ask(&stories::tray()).and_then(|body| stories::parse_tray(&body));
        if self.stop.load(Ordering::Acquire) { return None; }
        let lines = found.as_deref().map(people);
        lock(&self.stories).tray = Some((now, found));
        lines
    }

    /// The cards of up to five people of the tray, a card a line: person, story, seconds, seen, kind,
    /// then the title and artist of a note's song, then its text.
    pub(super) fn story_cards(&self, asked: &[&str]) -> Option<Vec<String>> {
        let owners: HashMap<String, String> = {
            let memory = lock(&self.stories);
            let (_, tray) = memory.tray.as_ref()?;
            tray.as_ref()?.iter().filter(|p| p.up && asked.contains(&p.id.as_str()))
                .map(|p| (p.bucket.clone(), p.id.clone())).collect()
        };
        let query = stories::buckets(&owners.keys().cloned().collect::<Vec<_>>())?;
        let found = stories::parse_buckets(&self.ask(&query)?)?;
        if self.stop.load(Ordering::Acquire) { return None; }
        let mut memory = lock(&self.stories);
        if memory.files.len() > MAX_FILES { memory.files.clear(); }
        let mut lines = Vec::new();
        for (bucket, cards) in found {
            let Some(owner) = owners.get(&bucket) else { continue };
            for story in cards {
                let (kind, title, artist, text, file, still) = match story.card {
                    Card::Note { text, song } => {
                        let (title, artist) = song.unwrap_or_default();
                        ("note", title, artist, text, None, None)
                    }
                    Card::Photo { address } => ("photo", String::new(), String::new(), String::new(), Some(address), None),
                    Card::Video { address, still } =>
                        ("video", String::new(), String::new(), String::new(), Some(address), Some(still).filter(|s| !s.is_empty())),
                };
                lines.push(format!("{owner}\t{}\t{}\t{}\t{kind}\t{title}\t{artist}\t{text}", story.id, story.at, u8::from(story.seen)));
                memory.files.insert(story.id, (bucket.clone(), file, still));
            }
        }
        Some(lines)
    }

    /// The photo or video of a listed story, or the still of a video. One download.
    fn story_file(&self, story: &str, still: bool) -> Option<Vec<u8>> {
        let address = {
            let memory = lock(&self.stories);
            let (_, file, small) = memory.files.get(story)?;
            if still { small.clone() } else { file.clone() }?
        };
        messenger_e2ee::media::story_file(&address)
    }

    /// The picture of a person in the tray. One download.
    fn story_face(&self, person: &str) -> Option<Vec<u8>> {
        let address = lock(&self.stories).tray.as_ref()?.1.as_ref()?.iter().find(|p| p.id == person)?.picture.clone();
        messenger_e2ee::media::avatar(&address)
    }

    /// One request. False when nothing was told.
    pub(super) fn story_seen(&self, story: &str) -> bool {
        if !self.sending_allowed() || !self.share_activity.load(Ordering::Acquire) || !self.live() { return false; }
        let Some(bucket) = lock(&self.stories).files.get(story).map(|(bucket, ..)| bucket.clone()) else { return false };
        let told = stories::seen(&bucket, story).and_then(|query| self.ask(&query)).is_some_and(|body| stories::parse_seen(&body));
        // The next look at the row asks again, as its ring changed.
        if told { lock(&self.stories).tray_is_old(); }
        told
    }
}

impl Memory {
    fn tray_is_old(&mut self) {
        if let Some((at, _)) = &mut self.tray
            && let Some(old) = at.checked_sub(TRAY_EVERY) { *at = old; }
    }
}

fn people(tray: &[Person]) -> Vec<String> {
    tray.iter().map(|p| format!("{}\t{}\t{}\t{}", p.id, p.name, u8::from(p.up), u8::from(p.seen))).collect()
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use jni::{JNIEnv, objects::{JClass, JObject, JString}, sys::{JNI_FALSE, JNI_TRUE, jboolean, jbyteArray, jlong, jobjectArray}};
    use std::{panic::{AssertUnwindSafe, catch_unwind}, ptr, time::Instant};

    fn guarded<T>(work: impl FnOnce() -> Option<T>) -> Option<T> { catch_unwind(AssertUnwindSafe(work)).ok().flatten() }

    fn strings(env: &mut JNIEnv<'_>, lines: &[String]) -> Option<jobjectArray> {
        let array = env.new_object_array(lines.len() as i32, "java/lang/String", JObject::null()).ok()?;
        for (i, line) in lines.iter().enumerate() {
            let line = env.new_string(line).ok()?;
            env.set_object_array_element(&array, i as i32, &line).ok()?;
            env.delete_local_ref(line).ok()?;
        }
        Some(array.into_raw())
    }

    fn text(env: &mut JNIEnv<'_>, value: &JString<'_>) -> Option<String> {
        if value.is_null() { return None; }
        Some(String::from(env.get_string(value).ok()?)).filter(|text| text.len() <= 1_024)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_trayNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong) -> jobjectArray {
        guarded(|| { let lines = super::super::session(handle as u64)?.story_tray(Instant::now())?; strings(&mut env, &lines) }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_cardsNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        people: JString<'_>) -> jobjectArray {
        guarded(|| {
            let people = text(&mut env, &people)?;
            let lines = super::super::session(handle as u64)?.story_cards(&people.split(',').collect::<Vec<_>>())?;
            strings(&mut env, &lines)
        }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_fileNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        story: JString<'_>, still: jboolean) -> jbyteArray {
        guarded(|| {
            let story = text(&mut env, &story)?;
            let bytes = super::super::session(handle as u64)?.story_file(&story, still != JNI_FALSE)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_faceNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        person: JString<'_>) -> jbyteArray {
        guarded(|| {
            let person = text(&mut env, &person)?;
            let bytes = super::super::session(handle as u64)?.story_face(&person)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_seenNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        story: JString<'_>) -> jboolean {
        let told = guarded(|| { let story = text(&mut env, &story)?; Some(super::super::session(handle as u64)?.story_seen(&story)) });
        if told == Some(true) { JNI_TRUE } else { JNI_FALSE }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_connector::catalog::tests::fixture;
    use serde_json::json;

    fn tray(ids: &[(&str, bool)]) -> serde_json::Value {
        let people: Vec<_> = ids.iter().map(|(id, up)| json!({"contact": {"id": id, "name": format!("P{id}"),
            "story_bucket": {"nodes": [{"id": format!("9{id}"), "first_story_to_show": up.then(|| json!({"id": "YQ=="}))}]}}})).collect();
        json!({"viewer": {"actor": {"contacts_home_renderer": {"viewer": {"messenger_inbox_tray_contacts": people}}}}})
    }

    #[test]
    fn the_row_asks_once_a_minute_and_only_for_those_with_something_up() {
        fixture(|shared, server, _| {
            let start = Instant::now();
            assert!(shared.story_cards(&["1"]).is_none(), "nothing before a tray");
            server.answer(tray(&[("1", true), ("2", false)]));
            assert_eq!(shared.story_tray(start).unwrap(), ["1\tP1\t1\t0", "2\tP2\t0\t0"]);
            assert_eq!(shared.story_tray(start + Duration::from_secs(59)).unwrap().len(), 2);
            assert_eq!(server.asked().len(), 1);
            assert!(shared.story_cards(&["2", "3"]).is_none(), "nobody of these has anything");
            assert_eq!(server.asked().len(), 1);
            server.answer(json!({"nodes": [{"id": "91", "unified_stories_with_notes": {"edges": [
                {"node": {"id": "YQ==", "creation_time": 7, "story_overlays": [{"msgr_user_rich_status": {"description": "hi", "note_type": "TEXT_NOTE"}}]}},
                {"node": {"id": "Yg==", "creation_time": 8, "story_overlays": [], "attachments": [{"media": {"__typename": "Photo", "image": {"uri": "https://example.invalid/x"}}}]}}]}},
                {"id": "77", "unified_stories_with_notes": {"edges": []}}]}));
            assert_eq!(shared.story_cards(&["1", "2"]).unwrap(), ["1\tYQ==\t7\t0\tnote\t\t\thi", "1\tYg==\t8\t0\tphoto\t\t\t"]);
            assert!(shared.story_file("YQ==", false).is_none() && shared.story_file("Yg==", false).is_none(), "no picture, and no strange host");
            // Not live, not shared: its owner is told nothing.
            assert!(!shared.story_seen("Yg=="));
            assert_eq!(server.asked().len(), 2);
            assert!(shared.story_tray(start + Duration::from_secs(61)).is_none(), "a failure is not the old list");
        });
    }
}
