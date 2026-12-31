//! Process-local call handles. Signalling, identity checks and media stay in messenger-call.

use messenger_call::{live::Live, session::{End, News, Person}, talk::Seen};
use messenger_protocol::web_session::WebSessionCookies;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{ffi::{CString, c_char}, panic::{AssertUnwindSafe, catch_unwind}, path::PathBuf,
    sync::{Arc, Mutex, PoisonError, atomic::{AtomicBool, Ordering}}, time::Duration};
use zeroize::Zeroizing;

const SAMPLES: usize = 48_000;
const PICTURE: usize = 1 << 20;
const HEADER: usize = 16;
const WAIT_MS: u32 = 1_000;

#[derive(Deserialize)]
#[serde(from = "String")]
struct Secret(Zeroizing<String>);
impl From<String> for Secret { fn from(value: String) -> Self { Self(Zeroizing::new(value)) } }

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Ask {
    Open { inbox: PathBuf, account: String, key: Secret, cookies: Secret, peer: String,
        calls: Option<bool>, #[serde(default)] consent: bool },
    Enter { account: String, cookies: Secret, group: String, #[serde(default)] video: bool,
        #[serde(default)] consent: bool },
    News { handle: u64, #[serde(default)] wait_ms: u32 },
    People { handle: u64 },
    Invite { handle: u64, people: Vec<String>, #[serde(default)] consent: bool },
    Answer { handle: u64, #[serde(default)] consent: bool },
    Mute { handle: u64, on: bool },
    Camera { handle: u64, on: bool },
    Moved { handle: u64 },
    Leave { handle: u64 },
}

/// A reservation prevents two concurrent opens. IDs never wrap or get reused.
struct Slot<T> { next: u64, opening: Option<u64>, active: Option<(u64, Arc<T>)> }
impl<T> Slot<T> {
    const fn new() -> Self { Self { next: 1, opening: None, active: None } }
    fn reserve(&mut self) -> Result<u64, &'static str> {
        if self.opening.is_some() || self.active.is_some() { return Err("busy"); }
        let handle = self.next;
        self.next = handle.checked_add(1).ok_or("handles_exhausted")?;
        self.opening = Some(handle);
        Ok(handle)
    }
    fn get(&self, handle: u64) -> Option<Arc<T>> {
        self.active.as_ref().filter(|(id, _)| *id == handle).map(|(_, call)| Arc::clone(call))
    }
    fn publish(&mut self, handle: u64, call: T) {
        self.opening = None;
        self.active = Some((handle, Arc::new(call)));
    }
    fn take(&mut self, handle: u64) -> Option<Arc<T>> {
        if self.active.as_ref().is_some_and(|(id, _)| *id == handle) {
            self.active.take().map(|(_, call)| call)
        } else { None }
    }
}

struct Call { live: Live, group: bool, consent: AtomicBool }
static CALL: Mutex<Slot<Call>> = Mutex::new(Slot::new());
fn slot() -> std::sync::MutexGuard<'static, Slot<Call>> { CALL.lock().unwrap_or_else(PoisonError::into_inner) }
fn call(handle: u64) -> Option<Arc<Call>> { slot().get(handle) }

struct Opening(u64);
impl Drop for Opening {
    fn drop(&mut self) {
        let mut slot = slot();
        if slot.opening == Some(self.0) { slot.opening = None; }
    }
}

fn begin(group: bool, consent: bool, open: impl FnOnce() -> Option<Live>) -> Result<Value, &'static str> {
    let opening = Opening(slot().reserve()?);
    let live = open().ok_or("unsupported")?;
    live.mute(!consent);
    slot().publish(opening.0, Call { live, group, consent: AtomicBool::new(consent) });
    Ok(json!({"handle": opening.0}))
}

fn identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 20 && value.bytes().all(|b| b.is_ascii_digit())
        && value.parse::<u64>().is_ok_and(|n| n != 0)
}

fn account_matches(account: &str, cookies: &str) -> bool {
    WebSessionCookies::from_cookie_header(cookies).is_ok_and(|cookies| cookies.c_user() == account)
}

fn number(news: News) -> u32 {
    match news {
        News::Rings { video: false } => 1, News::Rings { video: true } => 2,
        News::NotForUs => 3, News::Connecting => 4, News::Talking => 5, News::Cut => 6,
        News::Shows(true) => 7, News::Shows(false) => 8, News::People => 9,
        News::Over(End::Ended | End::Left) => 10, News::Over(End::Elsewhere) => 11,
        News::Over(End::Lost) => 12, News::Over(End::Unproven) => 13,
        News::Over(End::Failed) => 14, News::Over(End::Unanswered) => 15,
    }
}

fn people(all: Vec<Person>) -> Value {
    json!(all.into_iter().map(|p| json!({"id":p.id,"ringing":p.ringing,"muted":p.muted})).collect::<Vec<_>>())
}

fn run(ask: Ask) -> Result<Value, &'static str> {
    match ask {
        Ask::Open { inbox, account, key, cookies, peer, calls, consent } => {
            if calls.is_some() && !consent { return Err("consent_required"); }
            if !identifier(&account) || !identifier(&peer) || account == peer || !inbox.is_absolute() {
                return Err("input_invalid");
            }
            if !account_matches(&account, &cookies.0) { return Err("wrong_account"); }
            begin(false, calls.is_some(), || messenger_android::app_bridge::open_call(&inbox, &account, &key.0, &cookies.0, &peer, calls))
        }
        Ask::Enter { account, cookies, group, video, consent } => {
            if !consent { return Err("consent_required"); }
            if !identifier(&account) || !identifier(&group) { return Err("input_invalid"); }
            // Group video needs per-track rendering. The one-to-one video bridge cannot do that.
            if video { return Err("unsupported_group_video"); }
            if !account_matches(&account, &cookies.0) { return Err("wrong_account"); }
            begin(true, true, || messenger_android::app_bridge::enter_call(&account, &cookies.0, &group, false))
        }
        Ask::Leave { handle } => { pigeon_call_end(handle); Ok(json!({})) }
        ask => {
            let handle = match &ask {
                Ask::News { handle, .. } | Ask::People { handle } | Ask::Invite { handle, .. }
                | Ask::Answer { handle, .. } | Ask::Mute { handle, .. } | Ask::Camera { handle, .. }
                | Ask::Moved { handle } => *handle,
                _ => unreachable!(),
            };
            let call = call(handle).ok_or("no_call")?;
            match ask {
                Ask::News { wait_ms, .. } => return Ok(json!({"event":call.live.news(Duration::from_millis(u64::from(wait_ms.min(WAIT_MS)))).map_or(0, number)})),
                Ask::People { .. } => return Ok(json!({"people":people(call.live.people())})),
                Ask::Invite { people, consent, .. } => {
                    if !consent { return Err("consent_required"); }
                    if !call.group || !call.consent.load(Ordering::Acquire) { return Err("unsupported"); }
                    if people.len() > 50 || people.iter().any(|id| !identifier(id)) { return Err("input_invalid"); }
                    let mut people = people;
                    people.sort(); people.dedup();
                    call.live.invite(people);
                }
                Ask::Answer { consent, .. } => {
                    if !consent { return Err("consent_required"); }
                    call.consent.store(true, Ordering::Release);
                    call.live.answer(); call.live.mute(false);
                }
                Ask::Mute { on, .. } => {
                    if !on && !call.consent.load(Ordering::Acquire) { return Err("consent_required"); }
                    call.live.mute(on);
                }
                Ask::Camera { on, .. } => {
                    if on && (!call.consent.load(Ordering::Acquire) || call.group) { return Err("unsupported"); }
                    call.live.camera(on);
                }
                Ask::Moved { .. } => call.live.moved(),
                _ => unreachable!(),
            }
            Ok(json!({}))
        }
    }
}

fn answer(question: &[u8]) -> String {
    let result = catch_unwind(AssertUnwindSafe(|| {
        run(serde_json::from_slice(question).map_err(|_| "question")?)
    })).unwrap_or(Err("internal"));
    match result {
        Ok(mut value) => { value["ok"] = true.into(); value }
        Err(error) => json!({"ok":false,"error":error}),
    }.to_string()
}

/// JSON call controls. The returned string is freed with pigeon_free.
/// # Safety
/// question must have length readable bytes, or be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_call_ask(question: *const u8, length: usize) -> *mut c_char {
    if question.is_null() || length == 0 || length > super::MAX_QUESTION { return std::ptr::null_mut(); }
    // SAFETY: the caller supplies a readable buffer of the bounded size.
    let question = unsafe { std::slice::from_raw_parts(question, length) };
    CString::new(answer(question)).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// Ends and releases this handle, without affecting any newer call. Never waits for the network.
#[unsafe(no_mangle)]
pub extern "C" fn pigeon_call_end(handle: u64) {
    let _ = catch_unwind(|| {
        let old = slot().take(handle);
        if let Some(call) = old { call.consent.store(false, Ordering::Release); call.live.mute(true); call.live.leave(); }
    });
}

/// Takes and wipes microphone PCM at 48 kHz mono.
/// # Safety
/// samples must have count writable i16 values, exclusively borrowed until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_call_said(handle: u64, samples: *mut i16, count: usize) {
    if samples.is_null() || count == 0 || count > SAMPLES { return; }
    // SAFETY: the caller supplies an exclusive buffer of the bounded size.
    let samples = unsafe { std::slice::from_raw_parts_mut(samples, count) };
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if let Some(call) = call(handle).filter(|call| call.consent.load(Ordering::Acquire)) { call.live.said(samples); }
    }));
    samples.fill(0);
}

/// Always initializes valid output to silence, including for a stale handle.
/// # Safety
/// samples must have count writable i16 values, exclusively borrowed until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_call_play(handle: u64, samples: *mut i16, count: usize) {
    if samples.is_null() || count == 0 || count > SAMPLES { return; }
    // SAFETY: the caller supplies an exclusive buffer of the bounded size.
    let samples = unsafe { std::slice::from_raw_parts_mut(samples, count) };
    samples.fill(0);
    if catch_unwind(AssertUnwindSafe(|| {
        if let Some(call) = call(handle).filter(|call| call.consent.load(Ordering::Acquire)) { call.live.play(samples); }
    })).is_err() { samples.fill(0); }
}

/// Supplies one H.264 Annex B access unit, timestamped in 90 kHz ticks.
/// # Safety
/// bytes must have length readable bytes, exclusively borrowed until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_call_show(handle: u64, bytes: *const u8, length: usize, ticks90k: u64) {
    if bytes.is_null() || length == 0 || length > PICTURE { return; }
    let _ = catch_unwind(|| {
        if let Some(call) = call(handle).filter(|call| !call.group && call.consent.load(Ordering::Acquire)) {
            // SAFETY: the caller supplies a readable buffer of the bounded size.
            call.live.show(unsafe { std::slice::from_raw_parts(bytes, length) }, ticks90k);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn pigeon_call_rate(handle: u64) -> u32 {
    catch_unwind(|| call(handle).filter(|call| !call.group).map_or(0, |call| call.live.rate())).unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pigeon_call_wants_refresh(handle: u64) -> bool {
    catch_unwind(|| call(handle).filter(|call| !call.group).is_some_and(|call| call.live.wants_refresh())).unwrap_or(false)
}

/// Exact framing agreed with CallVideo: LE timestamp, flags, reserved zero, Annex B bytes.
/// An undersized buffer is untouched; its required size is returned and that unit is dropped.
fn frame(seen: &Seen, out: &mut [u8]) -> usize {
    if !seen.track.is_empty() { return 0; }
    let needed = HEADER.saturating_add(seen.picture.len());
    if needed > out.len() || seen.picture.len() > PICTURE { return needed; }
    out[..8].copy_from_slice(&seen.at.to_le_bytes());
    let flags = u32::from(seen.fresh) | (u32::from(seen.whole) << 1);
    out[8..12].copy_from_slice(&flags.to_le_bytes());
    out[12..HEADER].fill(0);
    out[HEADER..needed].copy_from_slice(&seen.picture);
    needed
}

/// Copies one framed incoming access unit. Waits at most one second, off the UI thread.
/// # Safety
/// out must have capacity writable bytes, exclusively borrowed until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pigeon_call_seen(handle: u64, out: *mut u8, capacity: usize, wait_ms: u32) -> usize {
    if out.is_null() || capacity < HEADER || capacity > PICTURE + HEADER { return 0; }
    catch_unwind(AssertUnwindSafe(|| {
        let call = call(handle).filter(|call| !call.group && call.consent.load(Ordering::Acquire))?;
        let seen = call.live.seen(Duration::from_millis(u64::from(wait_ms.min(WAIT_MS))))?;
        // SAFETY: the caller supplies an exclusive buffer of the bounded size.
        let size = frame(&seen, unsafe { std::slice::from_raw_parts_mut(out, capacity) });
        if size > capacity || !seen.whole { call.live.refresh(&Arc::default()); }
        Some(size)
    })).ok().flatten().unwrap_or(0)
}

#[unsafe(no_mangle)]
pub extern "C" fn pigeon_call_refresh(handle: u64) {
    let _ = catch_unwind(|| { if let Some(call) = call(handle).filter(|call| !call.group) { call.live.refresh(&Arc::default()); } });
}

#[cfg(test)]
mod tests;
