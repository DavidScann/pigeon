//! The row above the chats: who has a note or a story up, and what it is.
//!
//! Reads, one request each and never repeated: the tray at most once in [`TRAY_EVERY`], then up to
//! five people's cards at a time. No address crosses into Java; a picture is named by the story or
//! person it belongs to. Seeing a story is told to its owner by one request, only for one a person
//! opened, and only while sending and "Share activity" are both on, as read receipts are.
//!
//! Posting, answering and deleting need "Allow sending". Each is one request that is never repeated,
//! and says whether it was done, was not, or cannot be known ([`DONE`], [`NOT_DONE`], [`UNKNOWN`]).

use super::*;
use crate::e2ee_connector::{E2eeSend, Linked, NoteReply};
use messenger_e2ee::media::Upload;
use messenger_protocol::{e2ee_message::Share, web_session::{catalog::Query, stories::{self, Answer, Audience, Card, Person, Story}}};
use zeroize::Zeroizing;
use std::{collections::HashMap, time::{Duration, Instant}};

/// How soon the tray may be asked for again; until then the last one is given.
const TRAY_EVERY: Duration = Duration::from_secs(60);
/// Most stories remembered; a long session starts over.
const MAX_FILES: usize = 2_000;
/// How long an answer in an encrypted chat may take to settle: its picture and its one send.
const SETTLED_WITHIN: Duration = Duration::from_secs(60);

pub(super) const DONE: i32 = 0;
pub(super) const NOT_DONE: i32 = 1;
pub(super) const UNKNOWN: i32 = 2;

pub(super) type Uploader = dyn Fn(Zeroizing<Vec<u8>>) -> Option<String> + Send + Sync;

/// What is remembered of a listed card.
struct Kept {
    owner: String,
    bucket: String,
    file: Option<String>,
    /// The still of a video, or the cover of a note's song.
    still: Option<String>,
    answer: Option<Answer>,
    /// The number of a note, empty when it was not stated. `None` for a story.
    note: Option<String>,
    /// The song of a note whose cover was not stated: number, title and artist. Asked for once.
    uncovered: Option<(String, String, String)>,
}

#[derive(Default)]
pub(super) struct Memory {
    tray: Option<(Instant, Option<Vec<Person>>)>,
    /// The account itself, with its own bucket.
    own: Option<Person>,
    /// Its note, which its bucket does not list.
    own_note: Option<Story>,
    /// By story ID.
    files: HashMap<String, Kept>,
    /// Each song that was listed, by its number.
    songs: HashMap<String, stories::Song>,
}

impl Shared {
    /// A person a line: ID, name, whether something is up, whether it was seen.
    #[cfg(any(target_os = "android", feature = "host-jni", test))]
    pub(super) fn story_tray(&self, now: Instant) -> Option<Vec<String>> {
        self.story_tray_read(now, false)
    }

    /// Only an explicit retry can bypass a recent failure. Successful reads still coalesce.
    pub(super) fn story_tray_read(&self, now: Instant, retry: bool) -> Option<Vec<String>> {
        if let Some((at, last)) = &lock(&self.stories).tray
            && (!retry || last.is_some()) && now.saturating_duration_since(*at) < TRAY_EVERY {
            return last.as_deref().map(people);
        }
        let found = self.ask(&stories::tray()).and_then(|body| stories::parse_tray(&body));
        if self.stop.load(Ordering::Acquire) { return None; }
        let lines = found.as_deref().map(people);
        lock(&self.stories).tray = Some((now, found));
        lines
    }

    /// The account's tray line, plus independent note and story read results.
    pub(super) fn story_own(&self) -> Option<(String, bool, bool)> {
        let (_, account) = self.inbox.get()?;
        let own = self.ask(&stories::own(account)).and_then(|body| stories::parse_own(&body, account));
        if self.stop.load(Ordering::Acquire) { return None; }
        // Without an answer about the note the row keeps the one it had.
        let note = self.ask(&stories::note_audience()).and_then(|body| stories::parse_own_note(&body));
        let (notes_loaded, stories_loaded) = (note.is_some(), own.is_some());
        if self.stop.load(Ordering::Acquire) || (!notes_loaded && !stories_loaded) { return None; }
        let mut memory = lock(&self.stories);
        if let Some(note) = note { memory.own_note = note; }
        // A note can exist without a story bucket. The empty placeholder never enters
        // a bucket query (up is false), and a real bucket supersedes it on the next read.
        if let Some(own) = own { memory.own = Some(own); }
        let mut line = memory.own.get_or_insert_with(|| Person {
            id: account.clone(), name: String::new(), picture: String::new(), bucket: String::new(), up: false, seen: true,
        }).clone();
        line.up |= memory.own_note.is_some();
        Some((people(&[line]).pop()?, notes_loaded, stories_loaded))
    }

    /// The cards of up to five people of the tray, or of the account itself, a card a line: person,
    /// story, seconds, seen, whether it takes an answer, kind, then the title and artist of a
    /// note's song and where it starts in milliseconds, empty without a recording, then the note's text.
    #[cfg(any(target_os = "android", feature = "host-jni", test))]
    pub(super) fn story_cards(&self, asked: &[&str]) -> Option<Vec<String>> {
        let (lines, missing) = self.story_card_read(asked)?;
        missing.is_empty().then_some(lines)
    }

    /// Preserve other owners and an independently read own note when a bucket fails.
    pub(super) fn story_card_read(&self, asked: &[&str]) -> Option<(Vec<String>, Vec<String>)> {
        let owners: HashMap<String, String> = {
            let memory = lock(&self.stories);
            let tray = memory.tray.as_ref().and_then(|(_, tray)| tray.as_deref()).unwrap_or_default();
            tray.iter().chain(&memory.own).filter(|p| p.up && asked.contains(&p.id.as_str()))
                .map(|p| (p.bucket.clone(), p.id.clone())).collect()
        };
        let own = {
            let memory = lock(&self.stories);
            memory.own.as_ref().filter(|p| asked.contains(&p.id.as_str())).and_then(|p| Some((p.clone(), memory.own_note.clone()?)))
        };
        let mut found = if owners.is_empty() && own.is_some() { Vec::new() } else {
            let query = stories::buckets(&owners.keys().cloned().collect::<Vec<_>>())?;
            match self.ask(&query).and_then(|body| stories::parse_buckets(&body)) {
                Some(answer) => answer,
                None if own.is_some() => Vec::new(),
                None => return None,
            }
        };
        if self.stop.load(Ordering::Acquire) { return None; }
        let missing = owners.iter().filter(|(id, _)| !found.iter().any(|(bucket, _)| bucket == *id))
            .map(|(_, person)| person.clone()).collect();
        let mut owners = owners;
        if let Some((person, note)) = own {
            owners.insert(person.bucket.clone(), person.id);
            match found.iter_mut().find(|(bucket, _)| *bucket == person.bucket) {
                Some((_, cards)) => {
                    cards.retain(|card| !matches!(card.card, Card::Note { .. }));
                    cards.insert(0, note);
                }
                None => found.push((person.bucket, vec![note])),
            }
        }
        let mut memory = lock(&self.stories);
        if memory.files.len() > MAX_FILES { memory.files.clear(); }
        let mut lines = Vec::new();
        for (bucket, cards) in found {
            let Some(owner) = owners.get(&bucket) else { continue };
            for story in cards {
                let mut kept = Kept { owner: owner.clone(), bucket: bucket.clone(), file: None, still: None, answer: story.answer, note: None, uncovered: None };
                let mut from = String::new();
                let (kind, title, artist, text) = match story.card {
                    Card::Note { text, song, sound, number } => {
                        let (title, artist) = song.unwrap_or_default();
                        kept.note = Some(number);
                        if let Some(sound) = sound {
                            from = sound.from_ms.to_string();
                            kept.file = Some(sound.address);
                            kept.still = Some(sound.cover).filter(|cover| !cover.is_empty());
                            if kept.still.is_none() { kept.uncovered = Some((sound.track, title.clone(), artist.clone())); }
                        }
                        ("note", title, artist, text)
                    }
                    Card::Photo { address } => { kept.file = Some(address); ("photo", String::new(), String::new(), String::new()) }
                    Card::Video { address, still } => {
                        kept.file = Some(address);
                        kept.still = Some(still).filter(|s| !s.is_empty());
                        ("video", String::new(), String::new(), String::new())
                    }
                };
                lines.push(format!("{owner}\t{}\t{}\t{}\t{}\t{kind}\t{title}\t{artist}\t{from}\t{text}", story.id, story.at,
                    u8::from(story.seen), u8::from(kept.answer.is_some())));
                memory.files.insert(story.id, kept);
            }
        }
        Some((lines, missing))
    }

    /// The photo or video of a listed story, the still of a video, or the cover of a note's song. One download, and
    /// one request before it for a cover that was not stated.
    pub(super) fn story_file(&self, story: &str, still: bool) -> Option<Vec<u8>> {
        let address = {
            let mut memory = lock(&self.stories);
            let kept = memory.files.get_mut(story)?;
            if kept.note.is_some() {
                if !still { return None; }
                let (known, uncovered) = (kept.still.clone(), kept.uncovered.take());
                drop(memory);
                let cover = match uncovered {
                    Some((track, title, artist)) => {
                        let songs = stories::parse_songs(&self.ask(&stories::songs(&format!("{title} {artist}")))?)?;
                        let cover = stories::cover(&songs, &track, &title, &artist)?.to_owned();
                        if let Some(kept) = lock(&self.stories).files.get_mut(story) { kept.still = Some(cover.clone()); }
                        cover
                    }
                    None => known?,
                };
                return messenger_e2ee::media::plain_attachment(&cover);
            }
            if still { kept.still.clone() } else { kept.file.clone() }?
        };
        messenger_e2ee::media::story_file(&address)
    }

    /// The whole song of a listed note. One download.
    #[cfg_attr(not(feature = "app-bridge"), allow(dead_code))]
    pub(super) fn story_song(&self, story: &str) -> Option<Vec<u8>> {
        let address = lock(&self.stories).files.get(story).filter(|kept| kept.note.is_some())?.file.clone()?;
        messenger_e2ee::media::plain_attachment(&address)
    }

    /// The picture of a person in the tray. One download.
    pub(super) fn story_face(&self, person: &str) -> Option<Vec<u8>> {
        let address = {
            let memory = lock(&self.stories);
            let tray = memory.tray.as_ref().and_then(|(_, tray)| tray.as_deref()).unwrap_or_default();
            tray.iter().chain(&memory.own).find(|p| p.id == person)?.picture.clone()
        };
        messenger_e2ee::media::avatar(&address)
    }

    /// One request. False when nothing was told.
    pub(super) fn story_seen(&self, story: &str) -> bool {
        if !self.sending_allowed() || !self.share_activity.load(Ordering::Acquire) || !self.live() { return false; }
        let Some((bucket, owner)) = lock(&self.stories).files.get(story).map(|kept| (kept.bucket.clone(), kept.owner.clone())) else { return false };
        // Nobody is told about their own.
        if self.inbox.get().is_none_or(|(_, account)| *account == owner) { return false; }
        let told = stories::seen(&bucket, story).and_then(|query| self.ask(&query)).is_some_and(|body| stories::parse_seen(&body));
        // The next look at the row asks again, as its ring changed.
        if told { lock(&self.stories).tray_is_old(); }
        told
    }

    /// One change, never repeated.
    fn change(&self, query: impl FnOnce(&str) -> Option<Query>) -> i32 {
        let Some((_, account)) = self.inbox.get() else { return NOT_DONE };
        if !self.sending_allowed() || !self.live() { return NOT_DONE; }
        let Some(query) = query(account) else { return NOT_DONE };
        match self.ask_why(&query) {
            Ok(body) => match stories::parse_changed(&body) {
                Some(true) => DONE,
                // Refused, or errors and nothing else.
                Some(false) | None => NOT_DONE,
            },
            // It never left, or was turned away at the door.
            Err("no session" | "request" | "redirected" | "status 3xx" | "status 4xx") => NOT_DONE,
            Err(_) => UNKNOWN,
        }
    }

    /// Reacts to a story, not a note.
    pub(super) fn story_react(&self, story: &str, emoji: &str) -> i32 {
        let known = lock(&self.stories).files.get(story).is_some_and(|kept| kept.note.is_none() && kept.answer.is_some());
        if !known { return NOT_DONE; }
        self.change(|account| stories::react(account, story, emoji))
    }

    /// Answers a card in `thread`, the chat with its owner and with nobody else. In a plain chat the
    /// server writes the message; in an encrypted one it is sent as any other, `picture` with it.
    /// Waits until that is settled.
    pub(super) fn story_reply(&self, story: &str, thread: &str, text: &str, picture: Option<Upload>) -> i32 {
        let Some((inbox, account)) = self.inbox.get() else { return NOT_DONE };
        let (owner, answer, note) = {
            let memory = lock(&self.stories);
            let Some(kept) = memory.files.get(story) else { return NOT_DONE };
            let Some(answer) = kept.answer.clone() else { return NOT_DONE };
            (kept.owner.clone(), answer, kept.note.is_some())
        };
        if owner == *account || text.trim().is_empty() || !with(inbox, account, thread, &owner) { return NOT_DONE; }
        let request = match send_kind(inbox, account, thread) {
            SEND_PLAIN => return self.change(|account| stories::answer(account, story, text)),
            SEND_ENCRYPTED if note => {
                let ends_ms = u64::try_from(answer.expires).unwrap_or_default().saturating_mul(1_000);
                self.queue_e2ee_note_reply(thread, text, NoteReply { quoted: answer.quoted, ends_ms })
            }
            SEND_ENCRYPTED => {
                let actions = Some(answer.link).filter(|link| !link.is_empty()).map(|link| (Some(link), None));
                let card = Share { target_type: messenger_protocol::e2ee_message::share::STORY_REPLY, message_text: Some(text.to_owned()),
                    actions: actions.into_iter().collect(), story: Some(messenger_protocol::e2ee_message::share::Story { card: answer.card, expires: answer.expires, sent_with: uuid() }), ..Share::default() };
                self.queue_e2ee_linked(thread, text, Linked { card, picture, reply: None })
            }
            _ => None,
        };
        request.map_or(NOT_DONE, |request| self.settled(request, SETTLED_WITHIN))
    }

    fn settled(&self, request: u64, within: Duration) -> i32 {
        let until = Instant::now() + within;
        loop {
            match lock(&self.status).e2ee.send_state(request) {
                Some(E2eeSend::Confirmed) => return DONE,
                Some(E2eeSend::Rejected { .. } | E2eeSend::NotSent { .. }) => return NOT_DONE,
                Some(E2eeSend::Unconfirmed { .. }) | None => return UNKNOWN,
                Some(E2eeSend::Queued | E2eeSend::Sending) => {}
            }
            if Instant::now() >= until { return UNKNOWN; }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Whom a new note goes to unless something else is chosen. One request.
    pub(super) fn story_note_audience(&self) -> Option<&'static str> {
        Some(stories::parse_note_audience(&self.ask(&stories::note_audience())?)?.code())
    }

    /// Whom the account's stories go to: a name and what it means. One request.
    pub(super) fn story_audience(&self) -> Option<(String, String)> {
        stories::parse_story_audience(&self.ask(&stories::story_audience())?)
    }

    /// Songs for a note, one a line: number, length in milliseconds, what it is listed under, title,
    /// artist. One request.
    pub(super) fn story_songs(&self, search: &str) -> Option<Vec<String>> {
        let found = stories::parse_songs(&self.ask(&stories::songs(search))?)?;
        let mut memory = lock(&self.stories);
        if memory.songs.len() > MAX_FILES { memory.songs.clear(); }
        Some(found.into_iter().map(|song| {
            let line = format!("{}\t{}\t{}\t{}\t{}", song.id, song.lasts_ms, song.section, song.title, song.artist);
            memory.songs.insert(song.id.clone(), song);
            line
        }).collect())
    }

    /// Where the best parts of the listed songs start, a song a line: number, then milliseconds with
    /// commas between, the best first. The same search as before. One request.
    pub(super) fn story_highlights(&self, search: &str) -> Option<Vec<String>> {
        let found: HashMap<_, _> = stories::parse_highlights(&self.ask(&stories::highlights(search))?)?.into_iter().collect();
        Some(lock(&self.stories).songs.values().filter_map(|song| {
            let at: Vec<_> = found.get(&song.recording)?.iter().map(u32::to_string).collect();
            Some(format!("{}\t{}", song.id, at.join(",")))
        }).collect())
    }

    /// The cover of a listed song. One download, kept.
    pub(super) fn story_cover(&self, song: &str) -> Option<Vec<u8>> {
        let cover = lock(&self.stories).songs.get(song)?.cover.clone();
        messenger_e2ee::media::plain_attachment(&cover)
    }

    /// A piece of a listed song, of the song of a listed note, or of the video of a listed story: see
    /// [`messenger_e2ee::media::piece`] and `video_piece`.
    pub(super) fn story_piece(&self, id: &str, song: bool, index: u32) -> Option<Vec<u8>> {
        let (address, sound) = {
            let memory = lock(&self.stories);
            if song { (memory.songs.get(id)?.address.clone(), true) }
            else { let kept = memory.files.get(id)?; (kept.file.clone()?, kept.note.is_some()) }
        };
        if sound { messenger_e2ee::media::piece(&address, index) } else { messenger_e2ee::media::video_piece(&address, index) }
    }

    /// `song` is the number of one and where in it the note starts, in milliseconds.
    pub(super) fn story_new_note(&self, text: &str, audience: &str, song: Option<(&str, u32)>) -> i32 {
        let Some(audience) = Audience::from_code(audience) else { return NOT_DONE };
        self.change(|account| stories::new_note(account, text, audience, &uuid(), song))
    }

    /// Uploads a photo and puts it in the account's story. An upload alone is seen by nobody.
    pub(super) fn story_new_photo(&self, jpeg: Zeroizing<Vec<u8>>) -> i32 {
        if !self.sending_allowed() || !self.live() { return NOT_DONE; }
        let Some(photo) = self.story_photos.get().and_then(|upload| upload(jpeg)) else { return NOT_DONE };
        self.change(|account| stories::new_story(account, &photo, &uuid()))
    }

    /// Deletes a note or story of the account's own.
    pub(super) fn story_delete(&self, story: &str) -> i32 {
        let Some((_, account)) = self.inbox.get() else { return NOT_DONE };
        let Some(note) = lock(&self.stories).files.get(story).filter(|kept| kept.owner == *account).map(|kept| kept.note.clone())
            else { return NOT_DONE };
        self.change(|account| match &note {
            Some(number) => stories::delete_note(account, number),
            None => stories::delete_story(account, story),
        })
    }
}

fn uuid() -> String { messenger_protocol::gateway::ids::new_uuid_v4(&mut rand::thread_rng()) }

/// Whether `thread` is the one-to-one chat with `person`.
fn with(inbox: &std::path::Path, account: &str, thread: &str, person: &str) -> bool {
    use messenger_core::sqlite::inbox::{InboxReader, ThreadPeer};
    InboxReader::default().thread_route(inbox, account, thread).is_ok_and(|route| match route.peer {
        ThreadPeer::Peer(peer) => peer == person,
        // A plain one-to-one goes by its person's number.
        ThreadPeer::NotEncrypted => thread == person,
        _ => false,
    })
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
    use super::{NOT_DONE, UNKNOWN, Upload, Zeroizing};
    use jni::{JNIEnv, objects::{JByteArray, JClass, JObject, JString}, sys::{JNI_FALSE, JNI_TRUE, jboolean, jbyteArray, jint, jlong, jobjectArray, jstring}};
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

    /// Longest text taken from Java, in bytes.
    const MAX_ANSWER: usize = 8 * 1024;
    const MAX_PREVIEW: usize = 1024 * 1024;

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_ownNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong) -> jobjectArray {
        guarded(|| { let (line, _, _) = super::super::session(handle as u64)?.story_own()?; strings(&mut env, &[line]) }).unwrap_or(ptr::null_mut())
    }

    /// Nothing left when this gives up before its request; a panic after it is not known.
    fn changed(work: impl FnOnce() -> Option<i32>) -> jint {
        catch_unwind(AssertUnwindSafe(work)).map_or(UNKNOWN, |done| done.unwrap_or(NOT_DONE))
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_reactNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        story: JString<'_>, emoji: JString<'_>) -> jint {
        changed(|| {
            let (story, emoji) = (text(&mut env, &story)?, text(&mut env, &emoji)?);
            Some(super::super::session(handle as u64)?.story_react(&story, &emoji))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_replyNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        story: JString<'_>, thread: JString<'_>, answer: JString<'_>, jpeg: JByteArray<'_>, width: jint, height: jint) -> jint {
        changed(|| {
            let (story, thread) = (text(&mut env, &story)?, text(&mut env, &thread)?);
            if answer.is_null() { return None; }
            let answer = String::from(env.get_string(&answer).ok()?);
            if answer.len() > MAX_ANSWER { return None; }
            let picture = if jpeg.is_null() { None } else {
                let bytes = Zeroizing::new(env.convert_byte_array(&jpeg).ok()?);
                (!bytes.is_empty() && bytes.len() <= MAX_PREVIEW && width > 0 && height > 0).then(|| Upload {
                    kind: messenger_protocol::e2ee_message::MediaKind::Image, mime: "image/jpeg".into(), name: String::new(), bytes,
                    width: width as u32, height: height as u32, thumbnail: Zeroizing::default(),
                    gif: false, voice_note: false, seconds: 0, view_once: false, set: None,
                })
            };
            Some(super::super::session(handle as u64)?.story_reply(&story, &thread, &answer, picture))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_noteAudienceNative(env: JNIEnv<'_>, _: JClass<'_>, handle: jlong) -> jstring {
        guarded(|| Some(env.new_string(super::super::session(handle as u64)?.story_note_audience()?).ok()?.into_raw())).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_audienceNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong) -> jobjectArray {
        guarded(|| { let (name, about) = super::super::session(handle as u64)?.story_audience()?; strings(&mut env, &[name, about]) }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_newNoteNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        note: JString<'_>, audience: JString<'_>, song: JString<'_>, from: jint) -> jint {
        changed(|| {
            let (note, audience) = (text(&mut env, &note)?, text(&mut env, &audience)?);
            let song = if song.is_null() { None } else { Some((text(&mut env, &song)?, u32::try_from(from).ok()?)) };
            Some(super::super::session(handle as u64)?.story_new_note(&note, &audience, song.as_ref().map(|(id, from)| (id.as_str(), *from))))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_songsNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        search: JString<'_>) -> jobjectArray {
        guarded(|| {
            let search = text(&mut env, &search)?;
            let lines = super::super::session(handle as u64)?.story_songs(&search)?;
            strings(&mut env, &lines)
        }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_highlightsNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        search: JString<'_>) -> jobjectArray {
        guarded(|| {
            let search = text(&mut env, &search)?;
            let lines = super::super::session(handle as u64)?.story_highlights(&search)?;
            strings(&mut env, &lines)
        }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_coverNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        song: JString<'_>) -> jbyteArray {
        guarded(|| {
            let song = text(&mut env, &song)?;
            let bytes = super::super::session(handle as u64)?.story_cover(&song)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_pieceNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        id: JString<'_>, song: jboolean, index: jint) -> jbyteArray {
        guarded(|| {
            let id = text(&mut env, &id)?;
            let bytes = super::super::session(handle as u64)?.story_piece(&id, song != JNI_FALSE, u32::try_from(index).ok()?)?;
            Some(env.byte_array_from_slice(&bytes).ok()?.into_raw())
        }).unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_newPhotoNative(env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        jpeg: JByteArray<'_>) -> jint {
        changed(|| {
            if jpeg.is_null() { return None; }
            let jpeg = Zeroizing::new(env.convert_byte_array(&jpeg).ok()?);
            Some(super::super::session(handle as u64)?.story_new_photo(jpeg))
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeStories_deleteNative(mut env: JNIEnv<'_>, _: JClass<'_>, handle: jlong,
        story: JString<'_>) -> jint {
        changed(|| { let story = text(&mut env, &story)?; Some(super::super::session(handle as u64)?.story_delete(&story)) })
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
            assert_eq!(shared.story_cards(&["1", "2"]).unwrap(), ["1\tYQ==\t7\t0\t0\tnote\t\t\t\thi", "1\tYg==\t8\t0\t0\tphoto\t\t\t\t"]);
            assert!(shared.story_file("YQ==", false).is_none() && shared.story_file("Yg==", false).is_none(), "no picture, and no strange host");
            assert!(shared.story_song("YQ==").is_none() && shared.story_song("Yg==").is_none(), "no song");
            // Not live, not shared: its owner is told nothing.
            assert!(!shared.story_seen("Yg=="));
            assert_eq!(server.asked().len(), 2);
            assert!(shared.story_tray(start + Duration::from_secs(61)).is_none(), "a failure is not the old list");
            server.answer(tray(&[("1", false)]));
            assert!(shared.story_tray(start + Duration::from_secs(62)).is_none());
            assert_eq!(shared.story_tray_read(start + Duration::from_secs(63), true).unwrap(), ["1\tP1\t0\t0"]);
            assert!(shared.story_tray_read(start + Duration::from_secs(64), true).is_some());
            assert_eq!(server.asked().len(), 4);
        });
    }

    #[test]
    fn own_note_and_story_reads_can_succeed_independently() {
        fixture(|shared, server, _| {
            let account = &shared.inbox.get().unwrap().1;
            assert_eq!(shared.app_status().unwrap()["catalog_ready"], true);
            assert_eq!(shared.app_status().unwrap()["history_ready"], false);
            server.answer(json!({"node": null}));
            server.answer(json!({"viewer":{"actor":{"id":account, "msgr_user_rich_status":{
                "id":"77", "description":"hello", "note_type":"TEXT_NOTE", "expiration_time":86500
            }}}}));
            assert_eq!(shared.story_own().unwrap(), (format!("{account}\t\t1\t1"), true, false));
            assert_eq!(shared.story_cards(&[account]).unwrap(), [format!("{account}\tnote-77\t100\t1\t0\tnote\t\t\t\thello")]);
            assert_eq!(server.asked().len(), 2);
            let empty = json!({"node":{"unified_stories_buckets":{"edges":[{"node":{"id":"90",
                "story_bucket_owner":{"id":account,"name":"Me"}, "unified_stories_with_notes":{"edges":[]}}}]}}});
            server.answer(empty.clone());
            server.answer(json!({"viewer": null}));
            assert_eq!(shared.story_own().unwrap(), (format!("{account}\tMe\t1\t1"), false, true));
            assert_eq!(shared.story_cards(&[account]).unwrap().len(), 1);
            server.answer(json!({"node":{"unified_stories_buckets":{"edges":[{"node":{"id":"90",
                "story_bucket_owner":{"id":account,"name":"Me"}, "unified_stories_with_notes":{"edges":[{}]}}}]}}}));
            server.answer(json!({"viewer":{"actor":{"id":account, "msgr_user_rich_status":{
                "id":"77", "description":"hello", "note_type":"TEXT_NOTE", "expiration_time":86500
            }}}}));
            let (_, notes, stories) = shared.story_own().unwrap();
            assert!(notes && stories);
            let (cards, missing) = shared.story_card_read(&[account]).unwrap();
            assert_eq!(missing, [account.clone()]);
            assert_eq!(cards, [format!("{account}\tnote-77\t100\t1\t0\tnote\t\t\t\thello")]);
            server.answer(empty);
            server.answer(json!({"viewer":{"actor":{"id":account,"msgr_user_rich_status":null}}}));
            assert_eq!(shared.story_own().unwrap(), (format!("{account}\tMe\t0\t1"), true, true));
            assert!(shared.story_own().is_none());
        });
    }

    /// The account's own bucket with a note and a photo, and one of somebody else with a photo.
    fn listed(shared: &Shared, server: &crate::web_connector::catalog::tests::Server) {
        let account = shared.inbox.get().unwrap().1.clone();
        server.answer(json!({"node": {"unified_stories_buckets": {"edges": [{"node": {"id": "90", "story_bucket_owner": {"id": account, "name": "Me"},
            "unified_stories_with_notes": {"edges": [{}]}}}]}}}));
        assert_eq!(shared.story_own().unwrap(), (format!("{account}\tMe\t1\t1"), false, true));
        server.answer(tray(&[("1", true)]));
        shared.story_tray(Instant::now()).unwrap();
        let info = json!({"can_viewer_text_reply": true, "story_card_id": "55", "reply_thread_expiration_time": 900});
        let photo = json!([{"media": {"__typename": "Photo", "image": {"uri": "https://example.invalid/x"}}}]);
        server.answer(json!({"nodes": [
            {"id": "90", "unified_stories_with_notes": {"edges": [
                {"node": {"id": "bm90ZQ==", "story_overlays": [{"msgr_user_rich_status": {"id": "77", "description": "mine", "note_type": "TEXT_NOTE"}}]}},
                {"node": {"id": "cGhvdG8=", "attachments": photo}}]}},
            {"id": "91", "unified_stories_with_notes": {"edges": [{"node": {"id": "dGhlaXJz", "story_card_info": info, "attachments": photo}}]}}]}));
        assert_eq!(shared.story_cards(&["1", &account]).unwrap().len(), 3);
    }

    #[test]
    fn posting_answering_and_deleting_ask_once_and_only_while_sending_is_allowed() {
        fixture(|shared, server, _| {
            listed(shared, server);
            let before = server.asked().len();
            assert_eq!(shared.story_react("dGhlaXJz", stories::REACTIONS[0]), NOT_DONE, "not live");
            shared.set_phase(Phase::Live);
            shared.allow_send.store(false, Ordering::Release);
            assert_eq!(shared.story_new_note("x", "FRIENDS", None), NOT_DONE);
            assert_eq!((shared.story_delete("bm90ZQ=="), shared.story_new_photo(Zeroizing::new(vec![1]))), (NOT_DONE, NOT_DONE));
            shared.allow_send.store(true, Ordering::Release);
            assert_eq!(shared.story_delete("dGhlaXJz"), NOT_DONE, "somebody else's");
            assert_eq!(shared.story_react("cGhvdG8=", stories::REACTIONS[0]), NOT_DONE, "takes no answer");
            assert_eq!(shared.story_new_photo(Zeroizing::new(vec![1])), NOT_DONE, "no upload, no story");
            assert!(!shared.story_seen("cGhvdG8="), "nobody is told of their own");
            assert_eq!(server.asked().len(), before, "nothing left");

            server.answer(json!({"direct_message_reply": {"story": null}}));
            assert_eq!(shared.story_react("dGhlaXJz", stories::REACTIONS[0]), DONE);
            assert!(format!("{:?}", server.asked().last()).contains("dGhlaXJz"), "by the story, not the number of its card");
            server.answer(json!({"xfb_rich_status_create": {"status": null}}));
            assert_eq!(shared.story_new_note("x", "FRIENDS", None), NOT_DONE);
            assert_eq!(shared.story_new_note("x", "FRIENDS", None), UNKNOWN, "no answer at all");
            server.answer(json!({"xfb_rich_status_create": {"status": {"id": "5"}}}));
            assert_eq!(shared.story_new_note("", "FRIENDS", Some(("9", 1_000))), DONE, "a song says enough");
            server.answer(json!({"xfb_rich_status_delete": {"deleted_status_id": "77"}}));
            assert_eq!(shared.story_delete("bm90ZQ=="), DONE);
            server.answer(json!({"stories_delete": {"deleted_story_thread_ids": []}}));
            assert_eq!(shared.story_delete("cGhvdG8="), DONE);
            let _ = shared.story_photos.set(Box::new(|jpeg| (jpeg.len() == 1).then(|| "9".to_owned())));
            server.answer(json!({"story_create": {"story_id": "x"}}));
            assert_eq!(shared.story_new_photo(Zeroizing::new(vec![1])), DONE);
            assert_eq!(server.asked().len(), before + 7, "each once");
        });
    }

    #[test]
    fn an_answer_goes_to_the_owner_only_by_the_way_their_chat_takes() {
        use messenger_core::sqlite::inbox::{InboxStore, ParticipantChange, ThreadMeta};
        fixture(|shared, server, path| {
            let account = shared.inbox.get().unwrap().1.clone();
            let mut store = InboxStore::open(path, &account).unwrap();
            let thread = |id: &str, kind, encrypted| ThreadMeta { thread_id: id.into(), name: None, kind, encrypted, last_activity_ms: 1,
                unread_count: None, has_messages: false };
            store.upsert_threads(&account, &[thread("1", 1, false), thread("2", 1, false), thread("70", 15, true), thread("71", 15, true)]).unwrap();
            let add = |thread: &str, who: &str| ParticipantChange::Add { thread_id: thread.into(), contact_id: who.into() };
            store.apply_participants(&account, &[add("70", &account), add("70", "1"), add("71", &account), add("71", "2")]).unwrap();
            listed(shared, server);
            shared.set_phase(Phase::Live);
            lock(&shared.status).e2ee.phase = crate::e2ee_connector::E2eePhase::Online;
            let before = server.asked().len();
            for (story, thread, text) in [("dGhlaXJz", "2", "hi"), ("dGhlaXJz", "71", "hi"), ("dGhlaXJz", "1", " "), ("cGhvdG8=", "1", "hi"), ("none", "1", "hi")] {
                assert_eq!(shared.story_reply(story, thread, text, None), NOT_DONE, "{story} {thread}");
            }
            assert_eq!((server.asked().len(), shared.take_commands()), (before, 0), "nothing left");
            server.answer(json!({"direct_message_reply": {"story": null}}));
            assert_eq!(shared.story_reply("dGhlaXJz", "1", "hi", None), DONE);
            assert!(format!("{:?}", server.asked().last()).contains("dGhlaXJz"), "by the story, not the number of its card");
            assert_eq!((server.asked().len(), shared.take_commands()), (before + 1, 0));
            // In the encrypted chat it is queued as a message, and nothing is asked of the page.
            let done = std::thread::scope(|scope| {
                let waiting = scope.spawn(|| shared.story_reply("dGhlaXJz", "70", "hi", None));
                while shared.take_commands() == 0 { std::thread::sleep(Duration::from_millis(5)); }
                let request = shared.next_request.load(Ordering::Relaxed) - 1;
                lock(&shared.status).e2ee.track_send(request, E2eeSend::Confirmed);
                waiting.join().unwrap()
            });
            assert_eq!((done, server.asked().len()), (DONE, before + 1));
            assert_eq!(shared.settled(99_999, Duration::ZERO), UNKNOWN);
        });
    }
}
