//! Attachment transfer. Descriptors stay inside the encrypted message. CDN requests
//! carry no account cookies and never follow redirects. No filenames or URLs in errors.
use aes::Aes256;
use base64::{Engine, engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD}};
use cbc::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, block_padding::Pkcs7};
use messenger_protocol::e2ee_message::{
    MediaKind, MediaStub,
    wire::{self, Limits, Reader, Writer},
};
use messenger_signal::kdf::{hkdf_sha256, hmac_sha256};
use rand::{RngCore, rngs::OsRng};
use reqwest::{
    Url,
    blocking::{Body, Client, Response},
    redirect::Policy,
};
use sha2::{Digest, Sha256};
use std::{io::{Read, Seek}, path::Path, sync::Arc, time::{Duration, Instant}};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

mod kept;
mod stream;
mod transfer;
pub use kept::{forget as forget_kept, keep_in};
pub use stream::{PIECE, VIDEO_PIECE, piece, streams, video_piece};
pub use transfer::{Received, Counted, MAX_LARGE_BYTES, MAX_LARGE_SEND, Progress, Refusal, Staged, Target};

/// What is held whole in memory: previews, tiles and whatever loads by itself. Larger files go
/// through [`Target`], up to [`MAX_LARGE_BYTES`].
pub const MAX_BYTES: usize = 8 * 1024 * 1024;
/// What a view-once file may weigh: it is only ever held in memory.
pub const MAX_ONCE_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_DESCRIPTOR: usize = 256 * 1024;

pub struct Connection {
    pub(crate) hosts: Vec<String>,
    pub(crate) auth: String,
    pub(crate) ttl: Option<u64>,
}

/// Only the validated hostname goes to the download worker. Upload credentials
/// are never part of a cached host or shared between requests.
#[derive(Clone)]
pub struct DownloadHost(String);

/// Owned by one live socket. A missing TTL permits one use. Even a longer
/// server TTL never keeps the host around for more than a minute.
#[derive(Default)]
pub struct DownloadHosts(Option<(Instant, DownloadHost)>);

impl DownloadHosts {
    pub fn get(&mut self, now: Instant, fetch: impl FnOnce() -> Option<Connection>) -> Option<DownloadHost> {
        if let Some((expires, host)) = &self.0
            && *expires > now {
            return Some(host.clone());
        }
        self.0 = None;
        let conn = fetch()?;
        let host = conn.download_host()?;
        if let Some(ttl) = conn.ttl.filter(|ttl| *ttl > 0) {
            self.0 = Some((now + Duration::from_secs(ttl.min(60)), host.clone()));
        }
        Some(host)
    }
}

pub struct Upload {
    pub kind: MediaKind,
    pub mime: String,
    pub name: String,
    pub bytes: Zeroizing<Vec<u8>>,
    pub width: u32,
    pub height: u32,
    /// A small JPEG. For audio what it sounds like instead: four bytes of seconds, high first, then a
    /// byte from 0 to 100 for each bar. Empty states nothing.
    pub thumbnail: Zeroizing<Vec<u8>>,
    /// Marks an MP4 video as a looping GIF (gifPlayback). Set explicitly by the caller, never
    /// inferred from the mime type: the uploaded bytes of a GIF are always H.264 MP4.
    pub gif: bool,
    /// Marks an audio upload as a push-to-talk voice note. Set explicitly by the caller.
    pub voice_note: bool,
    /// How long a video runs, for the label receivers draw on it. 0 states nothing.
    pub seconds: u32,
    /// A picture or video to be opened once. Its message is built in that form.
    pub view_once: bool,
    /// The pictures it is sent together with.
    pub set: Option<messenger_protocol::e2ee_message::PhotoSet>,
}

/// Maps a picked file to the attachment kind. `None` refuses it: the Android layer converts every
/// GIF to MP4 before upload, so a raw `image/gif` is never sent, and `gif` is valid only for MP4.
/// A sound that is no voice note goes as a file, as Messenger sends it, and so keeps its name.
pub fn kind_for(mime: &str, sticker: bool, gif: bool, voice_note: bool) -> Option<MediaKind> {
    if voice_note {
        return (!sticker
            && !gif
            && matches!(mime, "audio/ogg; codecs=opus" | "audio/mp4"))
        .then_some(MediaKind::Audio);
    }
    if gif {
        return (mime == "video/mp4" && !sticker).then_some(MediaKind::Video);
    }
    match mime {
        "image/gif" => None,
        "image/webp" if sticker => Some(MediaKind::Sticker),
        "image/jpeg" | "image/png" | "image/webp" => Some(MediaKind::Image),
        "video/mp4" => Some(MediaKind::Video),
        _ => Some(MediaKind::Document),
    }
}

pub fn label(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image => "image",
        MediaKind::Sticker => "sticker",
        MediaKind::Video => "video",
        MediaKind::Audio => "audio",
        MediaKind::Document => "document",
    }
}

/// What the keys of a video's still are derived for, whatever the still belongs to.
const POSTER_KEYS: &str = "Messenger Preview Keys";

fn key_info(kind: MediaKind) -> &'static str {
    match kind {
        MediaKind::Image | MediaKind::Sticker => "WhatsApp Image Keys",
        MediaKind::Audio => "WhatsApp Audio Keys",
        MediaKind::Video => "WhatsApp Video Keys",
        MediaKind::Document => "WhatsApp Document Keys",
    }
}

fn keys(kind: MediaKind, key: &[u8]) -> Option<Zeroizing<[u8; 112]>> {
    derived(key_info(kind), key)
}

/// The keys of every type but the one `info` is for. Senders do seal a file with the keys of another type than
/// their message states, and Messenger's own web client then tries them all (December 2026). Which are right is
/// shown by the file's tag alone, and that still takes the key the sender stated.
fn other_keys<'a>(info: &'a str, key: &'a [u8]) -> impl Iterator<Item = Zeroizing<[u8; 112]>> + 'a {
    [MediaKind::Image, MediaKind::Video, MediaKind::Document, MediaKind::Audio]
        .map(key_info)
        .into_iter()
        .chain([POSTER_KEYS])
        .filter(move |other| *other != info)
        .filter_map(move |other| derived(other, key))
}

fn derived(info: &str, key: &[u8]) -> Option<Zeroizing<[u8; 112]>> {
    let mut out = Zeroizing::new([0; 112]);
    hkdf_sha256(None, key, info.as_bytes(), &mut out[..]).ok()?;
    Some(out)
}

fn seal(info: &str, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let k = derived(info, key)?;
    let mut encrypted = cbc::Encryptor::<Aes256>::new_from_slices(&k[16..48], &k[..16])
        .ok()?
        .encrypt_padded_vec::<Pkcs7>(data);
    let tag = hmac_sha256(&k[48..80], &[&k[..16], &encrypted]);
    encrypted.extend_from_slice(&tag[..10]);
    Some(encrypted)
}

struct Descriptor<'a> {
    key: &'a [u8],
    hash: &'a [u8],
    encrypted_hash: &'a [u8],
    path: &'a str,
}

pub(crate) fn field(data: &[u8], number: u32) -> Option<&[u8]> {
    let mut reader = Reader::new(data, Limits::default()).ok()?;
    let mut found = None;
    while let Some(f) = reader.next_field().ok()? {
        if f.number == number {
            if found.is_some() {
                return None;
            }
            found = Some(f.bytes().ok()?);
        }
    }
    found
}

/// The still of a video, which Messenger uploads as a file of its own: the thumbnail's field 2.
fn poster(payload: &[u8]) -> Option<Descriptor<'_>> {
    if payload.len() > MAX_DESCRIPTOR {
        return None;
    }
    let still = field(field(field(field(field(payload, 1)?, 1)?, 2)?, 3)?, 2)?;
    let (hash, encrypted_hash, key) = (field(still, 1)?, field(still, 2)?, field(still, 4)?);
    let path = std::str::from_utf8(field(still, 3)?).ok()?;
    if [hash, key, encrypted_hash].iter().any(|v| v.len() != 32) || !valid_path(path) {
        return None;
    }
    Some(Descriptor { key, hash, encrypted_hash, path })
}

/// The same descriptor with the path of a newer address of its file. `None` when the
/// descriptor or the address is not one that could be fetched.
pub fn with_address(payload: &[u8], address: &str) -> Option<Vec<u8>> {
    with_path(payload, false, &address_path(address)?)
}

fn address_path(address: &str) -> Option<String> {
    let url = Url::parse(address).ok().filter(|url| url.scheme() == "https" && url.host_str().is_some_and(cdn))?;
    Some(match url.query() {
        Some(query) => format!("{}?{query}", url.path()),
        None => url.path().to_owned(),
    })
}

/// The same descriptor with a newer path of its file, or of the still of its video.
pub fn with_path(payload: &[u8], still: bool, path: &str) -> Option<Vec<u8>> {
    let read = if still { poster } else { descriptor };
    read(payload)?;
    fn put(data: &[u8], way: &[u32], path: &str) -> Option<Vec<u8>> {
        let mut reader = Reader::new(data, Limits::default()).ok()?;
        let mut out = Writer::new();
        while let Some(f) = reader.next_field().ok()? {
            match (f.value, way) {
                (wire::Value::Bytes(_), [last]) if f.number == *last => { out.string(f.number, path); }
                (wire::Value::Bytes(inner), [first, rest @ ..]) if f.number == *first => { out.bytes(f.number, &put(inner, rest, path)?); }
                (wire::Value::Bytes(bytes), _) => { out.bytes(f.number, bytes); }
                (wire::Value::Varint(v), _) => { out.uint64(f.number, v); }
                (wire::Value::Fixed64(v), _) => { out.fixed64(f.number, v); }
                (wire::Value::Fixed32(v), _) => { out.fixed32(f.number, v); }
            }
        }
        Some(out.finish())
    }
    let way: &[u32] = if still { &[1, 1, 2, 3, 2, 3] } else { &[1, 1, 1, 4] };
    let fresh = put(payload, way, path)?;
    read(&fresh).is_some().then_some(fresh)
}

/// The server's name of the file, or of the still of a video.
pub fn object_id(payload: &[u8], still: bool) -> Option<String> {
    let info = field(field(field(payload, 1)?, 1)?, 2)?;
    let id = if still { field(field(field(info, 3)?, 2)?, 6)? } else { field(info, 4)? };
    std::str::from_utf8(id).ok().filter(|id| !id.is_empty() && id.len() <= 512).map(str::to_owned)
}

std::thread_local! {
    static ANSWERED: std::cell::Cell<u16> = const { std::cell::Cell::new(0) };
    static TROUBLE: std::cell::Cell<Option<(&'static str, u64)>> = const { std::cell::Cell::new(None) };
}

/// Before a file is asked for, so that [`last_status`] speaks of this one: a descriptor that
/// names no file makes no request at all.
pub fn clear_status() {
    ANSWERED.set(0);
    TROUBLE.set(None);
}

/// Why what this thread's last request brought could not be used: the check it failed, and how many bytes had
/// come. Nothing of the file itself.
pub fn last_trouble() -> Option<(&'static str, u64)> {
    TROUBLE.get()
}

/// Notes the check that failed.
fn trouble<T>(check: &'static str, came: u64) -> Option<T> {
    TROUBLE.set(Some((check, came)));
    None
}

/// The status a download host gave this thread's last request, and 0 when it gave none.
pub fn last_status() -> u16 {
    ANSWERED.get()
}

/// The picture, sticker or short clip a descriptor names, when it was kept on this phone. Asks nobody.
pub fn kept_file(payload: &[u8]) -> Option<Vec<u8>> {
    let d = descriptor(payload)?;
    [MediaKind::Image, MediaKind::Video].into_iter().find_map(|kind| kept::sealed(key_info(kind), &d))
}

/// Opens what was fetched, and keeps it as it came for the next time.
fn open_and_keep(info: &str, d: &Descriptor<'_>, data: Vec<u8>) -> Option<Vec<u8>> {
    // Opening is done in place, and only what opens is worth keeping.
    let came = kept::fits(data.len()).then(|| data.clone());
    let out = open(info, d, data, MAX_BYTES)?;
    if let Some(came) = came {
        kept::keep_sealed(d, &came);
    }
    Some(out)
}

/// Whether a saved descriptor names a file of its own that can be fetched.
pub fn has_file(payload: &[u8]) -> bool {
    descriptor(payload).is_some()
}

/// Whether a saved video descriptor points at a still that can be fetched.
pub fn has_poster(payload: &[u8]) -> bool {
    poster(payload).is_some()
}

fn descriptor(payload: &[u8]) -> Option<Descriptor<'_>> {
    if payload.len() > MAX_DESCRIPTOR {
        return None;
    }
    // WAMediaTransport.proto: <kind>.integral.transport.integral.
    let integral = field(field(field(payload, 1)?, 1)?, 1)?;
    let hash = field(integral, 1)?;
    let key = field(integral, 2)?;
    let encrypted_hash = field(integral, 3)?;
    let path = std::str::from_utf8(field(integral, 4)?).ok()?;
    if [hash, key, encrypted_hash].iter().any(|v| v.len() != 32) || !valid_path(path) {
        return None;
    }
    Some(Descriptor {
        key,
        hash,
        encrypted_hash,
        path,
    })
}

/// The caller must first establish that this is a video. Other media types
/// use field 3 for unrelated data, including sticker width.
pub fn gif_playback(payload: &[u8]) -> bool {
    fn flag(payload: &[u8]) -> Option<bool> {
        if payload.len() > MAX_DESCRIPTOR { return None; }
        let mut fields = Reader::new(field(payload, 2)?, Limits::default()).ok()?;
        let mut value = None;
        while let Some(f) = fields.next_field().ok()? {
            if f.number == 3 {
                if value.is_some() { return None; }
                value = Some(f.uint64().ok()? == 1);
            }
        }
        value
    }
    flag(payload) == Some(true)
}

/// Whether a descriptor states a picture's file type. Messenger sends some pictures as a video that plays as a GIF, and
/// then only this tells (its web client calls them legacy GIFs, December 2026).
pub fn states_picture(payload: &[u8]) -> bool {
    fn mime(payload: &[u8]) -> Option<&[u8]> {
        if payload.len() > MAX_DESCRIPTOR { return None; }
        field(field(field(field(payload, 1)?, 1)?, 2)?, 2)
    }
    mime(payload).is_some_and(|mime| mime.starts_with(b"image"))
}

/// Whether a file begins as a JPEG, PNG, GIF or WebP does.
pub fn is_picture(head: &[u8]) -> bool {
    head.starts_with(&[0xff, 0xd8, 0xff]) || head.starts_with(b"\x89PNG") || head.starts_with(b"GIF8")
        || head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WEBP")
}

/// The file size the sender stated in a saved descriptor, when it is one we would download. Nothing is fetched.
pub fn file_length(payload: &[u8]) -> Option<u64> {
    if payload.len() > MAX_DESCRIPTOR {
        return None;
    }
    let info = field(field(field(payload, 1)?, 1)?, 2)?;
    let mut fields = Reader::new(info, Limits::default()).ok()?;
    let mut length = None;
    while let Some(f) = fields.next_field().ok()? {
        if f.number == 1 {
            if length.is_some() {
                return None;
            }
            length = Some(f.uint64().ok()?);
        }
    }
    length.filter(|n| (1..=MAX_LARGE_BYTES as u64).contains(n))
}

/// The length a saved video descriptor states: `VideoTransport.Ancillary` field 1. The caller must first
/// establish that this is a video.
pub fn video_seconds(payload: &[u8]) -> Option<u32> {
    if payload.len() > MAX_DESCRIPTOR {
        return None;
    }
    let mut fields = Reader::new(field(payload, 2)?, Limits::default()).ok()?;
    let mut seconds = None;
    while let Some(f) = fields.next_field().ok()? {
        if f.number == 1 {
            if seconds.is_some() {
                return None;
            }
            seconds = Some(u32::try_from(f.uint64().ok()?).ok()?);
        }
    }
    seconds.filter(|n| (1..=24 * 60 * 60).contains(n))
}

/// How long an MP4 of `length` bytes says it runs, in whole seconds and at least one; 0 when it does not say.
/// `read` fills the buffer from a position. Only box headers and the movie header are read.
pub fn mp4_seconds(length: u64, mut read: impl FnMut(u64, &mut [u8]) -> bool) -> u32 {
    fn number(bytes: &[u8]) -> u64 {
        bytes.iter().fold(0, |n, b| n << 8 | u64::from(*b))
    }
    let (mut at, mut end) = (0, length);
    // A file we would send has a handful of boxes here; more is not worth following.
    for _ in 0..256 {
        let mut head = [0; 16];
        if end.saturating_sub(at) < 8 || !read(at, &mut head[..8]) {
            return 0;
        }
        let (mut size, mut start) = (number(&head[..4]), 8);
        if size == 1 {
            if end - at < 16 || !read(at + 8, &mut head[8..]) {
                return 0;
            }
            (size, start) = (number(&head[8..]), 16);
        } else if size == 0 {
            size = end - at;
        }
        if size < start || size > end - at {
            return 0;
        }
        match &head[4..8] {
            b"moov" => (at, end) = (at + start, at + size),
            b"mvhd" => {
                let mut body = [0; 32];
                let room = (size - start).min(32) as usize;
                if room < 20 || !read(at + start, &mut body[..room]) {
                    return 0;
                }
                let (scale, ticks) = match body[0] {
                    0 => (number(&body[12..16]), number(&body[16..20])),
                    1 if room == 32 => (number(&body[20..24]), number(&body[24..32])),
                    _ => return 0,
                };
                // All ones means the length is not known.
                if scale == 0 || ticks == 0 || ticks == u64::from(u32::MAX) || ticks == u64::MAX {
                    return 0;
                }
                let seconds = (ticks / scale).saturating_add(u64::from(ticks % scale * 2 >= scale)).max(1);
                return u32::try_from(seconds).ok().filter(|n| *n <= 24 * 60 * 60).unwrap_or(0);
            }
            _ => at += size,
        }
    }
    0
}

/// Bars kept of a voice note's shape. Senders are seen to state a few dozen.
pub const MAX_WAVEFORM: usize = 256;

/// The length in seconds and the loudness bars a saved audio descriptor states: `AudioTransport.Ancillary`
/// fields 1 and 4. Either can be missing, giving 0 or no bars. Unverified live.
pub fn voice_shape(payload: &[u8]) -> Option<(u32, &[u8])> {
    if payload.len() > MAX_DESCRIPTOR {
        return None;
    }
    let mut fields = Reader::new(field(payload, 2)?, Limits::default()).ok()?;
    let (mut seconds, mut bars) = (None, None);
    while let Some(f) = fields.next_field().ok()? {
        match f.number {
            1 if seconds.is_none() => seconds = Some(u32::try_from(f.uint64().ok()?).ok()?),
            4 if bars.is_none() => bars = Some(f.bytes().ok()?),
            1 | 4 => return None,
            _ => {}
        }
    }
    let seconds = seconds.filter(|n| *n <= 24 * 60 * 60).unwrap_or(0);
    let bars = bars.filter(|bars| bars.len() <= MAX_WAVEFORM).unwrap_or_default();
    (seconds > 0 || !bars.is_empty()).then_some((seconds, bars))
}

pub const MAX_THUMBNAIL: usize = 64 * 1024;

/// Dimensions of a baseline or progressive JPEG, read from its start-of-frame marker.
fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 4 || data[..2] != [0xff, 0xd8] {
        return None;
    }
    let mut at = 2;
    while at + 4 <= data.len() {
        if data[at] != 0xff {
            return None;
        }
        let marker = data[at + 1];
        if marker == 0xff {
            at += 1;
            continue;
        }
        let standalone = marker == 0x01 || (0xd0..=0xd8).contains(&marker);
        if standalone {
            at += 2;
            continue;
        }
        let len = u16::from_be_bytes([data[at + 2], data[at + 3]]) as usize;
        if len < 2 {
            return None;
        }
        let start_of_frame = (0xc0..=0xcf).contains(&marker) && ![0xc4, 0xc8, 0xcc].contains(&marker);
        if start_of_frame {
            let body = data.get(at + 4..at + 2 + len)?;
            if body.len() < 6 {
                return None;
            }
            let h = u16::from_be_bytes([body[1], body[2]]) as u32;
            let w = u16::from_be_bytes([body[3], body[4]]) as u32;
            return (w > 0 && h > 0).then_some((w, h));
        }
        if marker == 0xd9 || marker == 0xda {
            return None;
        }
        at += 2 + len;
    }
    None
}

/// The JPEG preview that travels inside a received descriptor, with its pixel size. Nothing is
/// fetched. The bytes are bounded and must parse as a JPEG header, or the result is `None`.
pub fn thumbnail(payload: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    if payload.len() > MAX_DESCRIPTOR {
        return None;
    }
    let info = field(field(field(payload, 1)?, 1)?, 2)?;
    let thumb = field(info, 3)?;
    let bytes = field(thumb, 1)?;
    if bytes.is_empty() || bytes.len() > MAX_THUMBNAIL {
        return None;
    }
    // Trust the JPEG header over the sender-declared size.
    let (w, h) = jpeg_size(bytes)?;
    if w > 4096 || h > 4096 {
        return None;
    }
    Some((bytes.to_vec(), w, h))
}

fn valid_path(path: &str) -> bool {
    path.starts_with('/')
        && !path.starts_with("//")
        && path.len() <= 8192
        && !path.contains(['#', '\\'])
        && !path.chars().any(char::is_control)
}

fn open(info: &str, d: &Descriptor<'_>, mut data: Vec<u8>, max: usize) -> Option<Vec<u8>> {
    let came = data.len() as u64;
    if data.len() < 26 || data.len() > max + 26 {
        return trouble("length", came);
    }
    if Sha256::digest(&data)[..] != *d.encrypted_hash {
        return trouble("not the file that was sent", came);
    }
    let len = data.len() - 10;
    let fits = |k: &[u8; 112]| {
        let tag = hmac_sha256(&k[48..80], &[&k[..16], &data[..len]]);
        bool::from(tag[..10].ct_eq(&data[len..]))
    };
    let mut k = derived(info, d.key)?;
    if !fits(&k) {
        let Some(other) = other_keys(info, d.key).find(|k| fits(k)) else {
            return trouble("key", came);
        };
        k = other;
    }
    let Ok(plain) = cbc::Decryptor::<Aes256>::new_from_slices(&k[16..48], &k[..16])
        .ok()?
        .decrypt_padded::<Pkcs7>(&mut data[..len])
    else {
        return trouble("end", came);
    };
    if plain.is_empty() || plain.len() > max || Sha256::digest(&*plain)[..] != *d.hash {
        return trouble("content", came);
    }
    let size = plain.len();
    data.truncate(size);
    Some(data)
}

/// Why the last upload was not taken, in one line: the step, the server's status and its own name for
/// the error. Never a host, an address, a token or a hash.
static UPLOAD_TROUBLE: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

fn upload_trouble<T>(said: impl Into<String>) -> Option<T> {
    *UPLOAD_TROUBLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(said.into());
    None
}

/// The line about the last failed upload, once.
pub fn take_upload_trouble() -> Option<String> {
    UPLOAD_TROUBLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).take()
}

/// The server's own words for an upload error, with every run that could be a token, a hash or an ID
/// taken out: words of at most 24 characters with no more than three digits stay.
fn refusal_words(answer: &[u8]) -> String {
    let text = String::from_utf8_lossy(&answer[..answer.len().min(600)]).into_owned();
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| !word.is_empty())
        .map(|word| if word.len() > 24 || word.bytes().filter(u8::is_ascii_digit).count() > 3 { "*" } else { word })
        .take(20)
        .collect();
    words.join(" ")
}

fn network() -> Option<Client> {
    settings().build().ok()
}

fn settings() -> reqwest::blocking::ClientBuilder {
    Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .retry(reqwest::retry::never())
        .no_gzip()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(20))
}

/// The client all downloads share, so that a screen of pictures does not open a connection for each.
static DOWNLOADS: std::sync::Mutex<Option<Client>> = std::sync::Mutex::new(None);

/// The client uploads share, so that several photos in a row go up one connection. An upload cannot be
/// asked for again as a download can, so a connection is let go of soon, before its network changes.
fn uploads() -> Option<Client> {
    static UPLOADS: std::sync::Mutex<Option<Client>> = std::sync::Mutex::new(None);
    let mut kept = UPLOADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if kept.is_none() {
        *kept = settings().pool_idle_timeout(Duration::from_secs(10)).build().ok();
    }
    kept.clone()
}

/// One GET over a kept connection. One that was kept may have died with the network it was opened on:
/// then, and only then, it is asked once more over a new one. No cookie is kept or sent.
fn download(url: &Url, dress: impl Fn(reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder) -> Option<Response> {
    ANSWERED.set(0);
    let response = send(url, dress)?;
    ANSWERED.set(response.status().as_u16());
    Some(response)
}

fn send(url: &Url, dress: impl Fn(reqwest::blocking::RequestBuilder) -> reqwest::blocking::RequestBuilder) -> Option<Response> {
    let shared = || DOWNLOADS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let kept = shared().clone();
    let again = kept.is_some();
    let client = match kept {
        Some(client) => client,
        None => shared().get_or_insert(network()?).clone(),
    };
    match dress(client.get(url.clone())).send() {
        Ok(response) => Some(response),
        Err(trouble) if again && !trouble.is_timeout() => {
            let client = network()?;
            *shared() = Some(client.clone());
            dress(client.get(url.clone())).send().ok()
        }
        Err(_) => None,
    }
}

/// Hand a sealed request to its relay, without anything that says whose it is. A relay that
/// could not be reached is tried once more; the request only reads.
pub fn through_relay(sealed: &crate::unlinked::Sealed) -> Result<Vec<u8>, crate::unlinked::Trouble> {
    use crate::unlinked::{MAX_ANSWER, RELAY, Trouble};
    let send = || network()?.post(RELAY).header("Content-Type", "message/ohttp-req")
        .header("Origin", "https://www.facebook.com").body(sealed.bytes.clone()).send().ok();
    let response = send().or_else(send).ok_or(Trouble::Relay(0))?;
    let status = response.status().as_u16();
    bounded(response, MAX_ANSWER).ok_or(Trouble::Relay(status))
}

fn bounded(response: Response, max: usize) -> Option<Vec<u8>> {
    if response.status().as_u16() != 200 {
        return None;
    }
    if let Some(stated) = response.content_length().filter(|n| *n > max as u64) {
        return trouble("too long", stated);
    }
    let mut out = Vec::with_capacity(response.content_length().unwrap_or(0) as usize);
    if response.take(max as u64 + 1).read_to_end(&mut out).is_err() {
        return trouble("broke off", out.len() as u64);
    }
    if out.is_empty() || out.len() > max {
        return trouble("length", out.len() as u64);
    }
    Some(out)
}

pub fn avatar_url(raw: &str) -> Option<Url> {
    if raw.len() > 8192 {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let host = url.host_str()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && (host.ends_with(".fbcdn.net")
            || host.ends_with(".fbsbx.com")
            || host == "platform-lookaside.fbsbx.com"))
        .then_some(url)
}

pub fn avatar(raw: &str) -> Option<Vec<u8>> {
    match avatar_fetch(raw) {
        Fetched::Image(bytes) => Some(bytes),
        _ => None,
    }
}

/// How a profile-picture request ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Fetched {
    Image(Vec<u8>),
    /// The link is unusable or the CDN refused it (expired signature, removed picture). Retrying
    /// the same link cannot help; wait for a fresh one.
    Expired,
    /// No answer, a server error or an oversized reply. The link may still be good.
    Failed,
}

const MAX_AVATAR_HOPS: usize = 3;

/// The next hop of a redirect, only when it is itself an allowed picture host.
pub(crate) fn redirect_target(from: &Url, location: &str) -> Option<Url> {
    avatar_url(from.join(location).ok()?.as_str())
}

/// One request per hop, so every redirect target passes the same host check as the first link.
/// Platform lookaside links answer with a redirect to the CDN.
pub fn avatar_fetch(raw: &str) -> Fetched {
    let Some(mut url) = avatar_url(raw) else { return Fetched::Expired };
    for _ in 0..=MAX_AVATAR_HOPS {
        let Some(response) = download(&url, |get| get) else { return Fetched::Failed };
        let code = response.status().as_u16();
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            let next = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .and_then(|location| redirect_target(&url, location));
            match next {
                Some(next) => {
                    url = next;
                    continue;
                }
                None => return Fetched::Expired,
            }
        }
        if matches!(code, 400 | 401 | 403 | 404 | 410) {
            return Fetched::Expired;
        }
        return bounded(response, 1024 * 1024).map_or(Fetched::Failed, Fetched::Image);
    }
    Fetched::Failed
}

pub fn plain_attachment(raw: &str) -> Option<Vec<u8>> {
    let url = avatar_url(raw)?;
    if let Some(data) = kept::plain(&url) {
        return Some(data);
    }
    let data = bounded(download(&url, |get| get)?, MAX_BYTES)?;
    kept::keep_plain(&url, &data);
    Some(data)
}

/// GIPHY's own hosts: `i.giphy.com`, `media.giphy.com` and the numbered `media0` to `media99`.
fn giphy_host(host: &str) -> bool {
    let Some(name) = host.strip_suffix(".giphy.com") else { return false };
    name == "i"
        || name == "media"
        || name
            .strip_prefix("media")
            .is_some_and(|n| (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Where a GIF may be fetched from: the picture hosts of [`avatar_url`], and GIPHY's hosts, which
/// Messenger's GIF search points at. Nothing else uses the wider rule; every picture but a GIF
/// still goes through [`avatar_url`].
pub fn gif_url(raw: &str) -> Option<Url> {
    if let Some(url) = avatar_url(raw) {
        return Some(url);
    }
    if raw.len() > 8192 {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(giphy_host))
    .then_some(url)
}

/// One GIF file of at most `max` bytes (and never more than [`MAX_BYTES`]). Every redirect target
/// passes the same host check as the first link, and no cookie is sent.
pub fn gif_attachment(raw: &str, max: usize) -> Option<Vec<u8>> {
    let mut url = gif_url(raw)?;
    for _ in 0..=MAX_AVATAR_HOPS {
        let response = download(&url, |get| get)?;
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            let location = response.headers().get(reqwest::header::LOCATION)?.to_str().ok()?;
            url = gif_url(url.join(location).ok()?.as_str())?;
            continue;
        }
        return bounded(response, max.min(MAX_BYTES));
    }
    None
}

/// The photo or video of a story, held in memory like a view-once file.
pub fn story_file(raw: &str) -> Option<Vec<u8>> {
    bounded(download(&avatar_url(raw)?, |get| get)?, MAX_ONCE_BYTES)
}

/// A plain attachment of any size up to [`MAX_LARGE_BYTES`], for one the person asked for.
pub fn plain_fetch(raw: &str, target: &Target<'_>) -> Result<Received, Refusal> {
    let response = avatar_url(raw)
        .and_then(|url| download(&url, |get| get))
        .ok_or(Refusal::Failed)?;
    if response.status().as_u16() != 200 {
        return Err(Refusal::Failed);
    }
    let stated = response.content_length();
    transfer::plain(response, stated, target)
}

pub(crate) fn cdn(host: &str) -> bool {
    host.len() <= 253
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
        && (host.ends_with(".fbcdn.net")
            || host.ends_with(".fbsbx.com")
            || host.ends_with(".whatsapp.net")
            || host == "rupload.facebook.com"
            || host == "mmg.facebook.com")
}

impl DownloadHost {
    fn request(&self, kind: MediaKind, d: &Descriptor<'_>) -> Option<Response> {
        self.ask(if kind == MediaKind::Sticker { "image" } else { label(kind) }, d)
    }

    /// The still a video's descriptor points at.
    pub fn poster(&self, payload: &[u8]) -> Option<Vec<u8>> {
        let d = poster(payload)?;
        if let Some(still) = kept::sealed(POSTER_KEYS, &d) {
            return Some(still);
        }
        let data = bounded(self.ask(POSTER_TYPE, &d)?, MAX_POSTER + 26)?;
        open_and_keep(POSTER_KEYS, &d, data)
    }

    fn ask(&self, media_type: &str, d: &Descriptor<'_>) -> Option<Response> { self.ask_part(media_type, d, None) }

    /// `range` as the header has it, for less than the whole.
    fn ask_part(&self, media_type: &str, d: &Descriptor<'_>, range: Option<&str>) -> Option<Response> {
        let host = &self.0;
        let sep = if d.path.contains('?') { '&' } else { '?' };
        let url = Url::parse(&format!(
            "https://{host}{}{sep}hash={}&mms-type={media_type}&__wa-mms=",
            d.path,
            URL_SAFE.encode(d.encrypted_hash)
        ))
        .ok()?;
        if url.host_str() != Some(host.as_str()) {
            return None;
        }
        download(&url, |get| {
            let get = get.header("Origin", "https://www.facebook.com").header("Referer", "https://www.facebook.com/");
            match range {
                Some(range) => get.header("Range", range),
                None => get,
            }
        })
    }

    pub fn download(&self, kind: MediaKind, payload: &[u8]) -> Option<Vec<u8>> {
        let d = descriptor(payload)?;
        if let Some(data) = kept::sealed(key_info(kind), &d) {
            return Some(data);
        }
        open_and_keep(key_info(kind), &d, bounded(self.request(kind, &d)?, MAX_BYTES + 26)?)
    }

    /// [`download`](Self::download) with room for `max` bytes, all of it in memory and never kept on disk.
    pub fn download_up_to(&self, kind: MediaKind, payload: &[u8], max: usize) -> Option<Vec<u8>> {
        let d = descriptor(payload)?;
        open(key_info(kind), &d, bounded(self.request(kind, &d)?, max + 26)?, max)
    }

    /// Like [`download`](Self::download), up to [`MAX_LARGE_BYTES`], through a private file when large.
    pub fn fetch(&self, kind: MediaKind, payload: &[u8], target: &Target<'_>) -> Result<Received, Refusal> {
        let d = descriptor(payload).ok_or(Refusal::Failed)?;
        let response = self.request(kind, &d).ok_or(Refusal::Failed)?;
        if response.status().as_u16() != 200 {
            return Err(Refusal::Failed);
        }
        let stated = response.content_length();
        transfer::sealed(response, stated, kind, &d, target)
    }
}

/// The one host that takes uploads. The server names it too, but last in a list of more than eight, after
/// download hosts that say they take uploads and answer them with a web page and status 400.
const UPLOAD_HOST: &str = "rupload.facebook.com";

/// The server's name for the still of a video.
const POSTER_TYPE: &str = "preview";
/// A still is a small picture; more than this is not one.
const MAX_POSTER: usize = 1024 * 1024;

/// Where the still of a video was put, for the message that names it.
struct Poster {
    hash: [u8; 32],
    encrypted_hash: [u8; 32],
    key: Zeroizing<[u8; 32]>,
    path: String,
    object_id: Option<String>,
}

fn now_seconds() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// The server's name for what is uploaded. A GIF and a sticker have their own, as the web client sends them.
fn upload_kind(file: &Upload) -> &'static str {
    match file.kind {
        MediaKind::Audio => "ptt",
        MediaKind::Video if file.gif => "gif",
        other => label(other),
    }
}

/// Where one upload goes, as the web client writes it: the hash and the token without padding.
fn upload_url(kind: &str, hash: &[u8], token: &[u8], auth: &str) -> Option<Url> {
    let mut url = Url::parse(&format!("https://{UPLOAD_HOST}/wa-msgr/mms/{kind}/{}", URL_SAFE_NO_PAD.encode(hash))).ok()?;
    url.query_pairs_mut().append_pair("auth", auth).append_pair("token", &URL_SAFE_NO_PAD.encode(token));
    Some(url)
}

impl Connection {
    fn download_host(&self) -> Option<DownloadHost> {
        self.hosts.iter().find(|h| cdn(h) && *h != "rupload.facebook.com").cloned().map(DownloadHost)
    }

    pub fn download(&self, kind: MediaKind, payload: &[u8]) -> Option<Vec<u8>> {
        self.download_host()?.download(kind, payload)
    }

    pub fn upload(&self, file: &Upload) -> Option<MediaStub> {
        if file.bytes.is_empty() || file.bytes.len() > MAX_BYTES {
            return None;
        }
        let mut key = Zeroizing::new([0; 32]);
        OsRng.fill_bytes(&mut key[..]);
        let data = seal(key_info(file.kind), &key[..], &file.bytes)?;
        let hash = Sha256::digest(&data);
        let tags = if file.kind == MediaKind::Video {
            let mut tags = stream::Tags::new(&*keys(file.kind, &key[..])?);
            tags.feed(&data);
            tags.finish()
        } else { Vec::new() };
        // Our own picture is shown from what was sent, not fetched back.
        let sent = (!file.view_once && data.len() <= kept::LARGEST).then(|| data.clone());
        let (path, object_id) = self.post(upload_kind(file), &hash, data.into(), None)?;
        if let Some(sent) = sent {
            kept::keep_own(&hash, &sent);
        }
        Some(file.stub(
            &Sha256::digest(&*file.bytes),
            file.bytes.len() as u64,
            &key[..],
            &hash,
            &path,
            object_id.as_deref(),
            self.put_poster(file).as_ref(),
            &tags,
        ))
    }

    /// Like [`upload`](Self::upload) for `length` bytes of `source`, up to [`MAX_LARGE_SEND`], without
    /// holding them: `meta.bytes` is not used. The cipher text waits in an unnamed file in `directory`,
    /// and `progress` counts it as it leaves.
    pub fn upload_from(
        &self,
        meta: &Upload,
        source: impl Read,
        length: u64,
        directory: &Path,
        progress: &Arc<Progress>,
    ) -> Option<MediaStub> {
        if !(1..=MAX_LARGE_SEND).contains(&length) || self.auth.is_empty() {
            return None;
        }
        let mut key = Zeroizing::new([0; 32]);
        OsRng.fill_bytes(&mut key[..]);
        std::fs::create_dir_all(directory).ok()?;
        let (mut cipher, name) = transfer::create_private(directory).ok()?;
        // Never needed by name: it goes with this request, or with the process.
        drop(name);
        let sealed = transfer::seal_to(meta.kind, &key[..], source, length, &mut cipher, progress)?;
        cipher.rewind().ok()?;
        progress.begin(sealed.length);
        let body = Body::sized(Counted::new(cipher, Arc::clone(progress)), sealed.length);
        // A slow line must be able to finish: at least 50 kB a second.
        let wait = Duration::from_secs(60 + sealed.length / 50_000);
        let (path, object_id) = self.post(upload_kind(meta), &sealed.hash, body, Some(wait))?;
        Some(meta.stub(
            &sealed.plain_hash,
            length,
            &key[..],
            &sealed.hash,
            &path,
            object_id.as_deref(),
            self.put_poster(meta).as_ref(),
            &sealed.tags,
        ))
    }

    /// Uploads the still of a video for receivers that take none from the message itself. The video is sent
    /// without it when this fails.
    fn put_poster(&self, file: &Upload) -> Option<Poster> {
        if file.kind != MediaKind::Video || file.gif || file.thumbnail.is_empty() {
            return None;
        }
        let mut key = Zeroizing::new([0; 32]);
        OsRng.fill_bytes(&mut key[..]);
        let data = seal(POSTER_KEYS, &key[..], &file.thumbnail)?;
        let encrypted_hash: [u8; 32] = Sha256::digest(&data).into();
        let (path, object_id) = self.post(POSTER_TYPE, &encrypted_hash, data.into(), None)?;
        Some(Poster { hash: Sha256::digest(&*file.thumbnail).into(), encrypted_hash, key, path, object_id })
    }

    /// One upload of cipher text to the media host. Gives where it was put.
    fn post(
        &self,
        kind: &str,
        hash: &[u8],
        body: Body,
        wait: Option<Duration>,
    ) -> Option<(String, Option<String>)> {
        if self.auth.is_empty() {
            return upload_trouble("no upload token");
        }
        // A value of its own for each upload, not the hash.
        let mut token = [0; 32];
        OsRng.fill_bytes(&mut token);
        let url = upload_url(kind, hash, &token, &self.auth)?;
        let mut request = uploads()?
            .post(url)
            .header("Origin", "https://www.facebook.com")
            .header("Referer", "https://www.facebook.com/")
            .header("Content-Type", "text/plain")
            .body(body);
        if let Some(wait) = wait {
            request = request.timeout(wait);
        }
        let response = match request.send() {
            Ok(response) => response,
            Err(error) => {
                return upload_trouble(if error.is_timeout() { "timed out" } else if error.is_connect() { "no connection" }
                    else { "request broke off" });
            }
        };
        let status = response.status().as_u16();
        if status != 200 {
            let mut answer = Vec::new();
            let _ = response.take(65536).read_to_end(&mut answer);
            return upload_trouble(format!("status {status} {}", refusal_words(&answer)));
        }
        let reply = bounded(response, 65536).and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        let Some(reply) = reply else { return upload_trouble("unreadable answer") };
        let path = reply.get("direct_path").and_then(|path| path.as_str()).filter(|path| valid_path(path));
        let Some(path) = path else { return upload_trouble("answer without a path") };
        let object_id = reply.get("object_id").and_then(|id| id.as_str());
        Some((path.to_owned(), object_id.map(str::to_owned)))
    }
}

impl Upload {
    fn stub(
        &self,
        plain_hash: &[u8],
        length: u64,
        key: &[u8],
        enc_hash: &[u8],
        path: &str,
        object_id: Option<&str>,
        poster: Option<&Poster>,
        tags: &[u8],
    ) -> MediaStub {
        let mut inner = Writer::new();
        inner
            .bytes(1, plain_hash)
            .bytes(2, key)
            .bytes(3, enc_hash)
            .string(4, path)
            .uint64(5, now_seconds());
        let mut thumb = Writer::new();
        if !self.thumbnail.is_empty() && self.kind != MediaKind::Audio {
            thumb.bytes(1, &self.thumbnail);
        }
        if let Some(poster) = poster {
            let mut still = Writer::new();
            still
                .bytes(1, &poster.hash)
                .bytes(2, &poster.encrypted_hash)
                .string(3, &poster.path)
                .bytes(4, &poster.key[..])
                .uint64(5, now_seconds());
            if let Some(id) = poster.object_id.as_deref().filter(|id| id.len() <= 512) {
                still.string(6, id);
            }
            thumb.message(2, &still);
        }
        let w = self.width.max(1) as u64;
        let h = self.height.max(1) as u64;
        let scale = w.max(h).max(400);
        thumb
            .uint64(3, (w * 400 / scale).max(1))
            .uint64(4, (h * 400 / scale).max(1));
        let mut info = Writer::new();
        if self.mime != "video/mp4" {
            info.uint64(1, length);
        }
        info.string(2, &self.mime).message(3, &thumb);
        if let Some(id) = object_id.filter(|id| id.len() <= 512) {
            info.string(4, id);
        }
        let mut media = Writer::new();
        media.message(1, &inner).message(2, &info);
        let mut integral = Writer::new();
        integral.message(1, &media);
        let mut transport = Writer::new();
        let mut extra = Writer::new();
        match self.kind {
            MediaKind::Image => {
                extra.uint64(1, h).uint64(2, w);
            }
            MediaKind::Sticker => {
                extra.uint64(2, h).uint64(3, w);
            }
            MediaKind::Video => {
                if self.seconds > 0 {
                    extra.uint64(1, self.seconds.into());
                }
                extra
                    .boolean(3, self.gif)
                    .uint64(4, h)
                    .uint64(5, w);
                // With these the other side can play it while it comes.
                if !tags.is_empty() {
                    extra.bytes(6, tags);
                }
            }
            MediaKind::Audio => {
                if let Some((seconds, bars)) = self.thumbnail.split_first_chunk::<4>() {
                    extra.uint64(1, u32::from_be_bytes(*seconds).into());
                    if !bars.is_empty() && bars.len() <= MAX_WAVEFORM {
                        extra.bytes(4, bars);
                    }
                }
            }
            _ => {}
        }
        transport.message(1, &integral).message(2, &extra);
        MediaStub {
            kind: Some(self.kind),
            view_once: self.view_once,
            voice_note: (self.kind == MediaKind::Audio).then_some(self.voice_note),
            transport_version: Some(1),
            transport_payload: transport.finish(),
            file_name: (self.kind == MediaKind::Document).then(|| self.name.clone()),
            set: self.set.clone(),
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_protocol::e2ee_message::{
        Content, decode_message,
        encode::{encode_media_application, encode_transport},
    };
    #[test]
    fn a_refused_upload_says_only_the_servers_words_for_it() {
        assert_eq!(refusal_words(br#"{"debug_info":{"type":"AUTH_FAILURE","message":"Not this"}}"#),
            "debug_info type AUTH_FAILURE message Not this");
        assert_eq!(refusal_words(b"token abcdefghijklmnopqrstuvwxyz0 of 61550000000001"), "token * of *");
        assert_eq!(refusal_words(b""), "");
    }

    #[test]
    fn an_upload_goes_where_the_web_client_puts_it() {
        let to = |file: &Upload| {
            let url = upload_url(upload_kind(file), &[0xff; 32], &[0xfb; 32], "a+b/c=&d").unwrap();
            assert_eq!(url.host_str(), Some("rupload.facebook.com"));
            let pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
            assert_eq!(pairs.len(), 2);
            assert_eq!((pairs[0].0.as_str(), pairs[0].1.as_str()), ("auth", "a+b/c=&d"));
            assert_eq!((pairs[1].0.as_str(), pairs[1].1.len()), ("token", 43));
            assert!(!url.path().contains('=') && !pairs[1].1.contains('='), "no padding");
            url.path().trim_end_matches(&URL_SAFE_NO_PAD.encode([0xff; 32])).to_owned()
        };
        let video = |gif| gif_upload("video/mp4", gif, 10, 10);
        assert_eq!(to(&video(true)), "/wa-msgr/mms/gif/");
        assert_eq!(to(&video(false)), "/wa-msgr/mms/video/");
        for (kind, name) in [(MediaKind::Image, "image"), (MediaKind::Sticker, "sticker"), (MediaKind::Audio, "ptt"),
            (MediaKind::Document, "document")] {
            assert_eq!(to(&Upload { kind, ..video(false) }), format!("/wa-msgr/mms/{name}/"));
        }
    }

    #[test]
    fn connection_scoped_download_hosts_respect_expiry_and_never_cache_upload_auth() {
        let mut cache = DownloadHosts::default();
        let now = Instant::now();
        let conn = |ttl| Some(Connection {
            hosts: vec!["rupload.facebook.com".into(), "invalid.example".into(), "mmg.facebook.com".into()],
            auth: "upload-only".into(),
            ttl,
        });
        let first = cache.get(now, || conn(Some(12))).unwrap();
        assert_eq!(first.0, "mmg.facebook.com");
        let later = |n| now + Duration::from_secs(n);
        assert_eq!(cache.get(later(11), || panic!("unexpected query")).unwrap().0, first.0);
        assert!(cache.get(later(12), || None).is_none());
        for ttl in [None, Some(0)] {
            assert!(cache.get(later(15), || conn(ttl)).is_some());
            assert!(cache.get(later(15), || None).is_none());
        }
        assert!(cache.get(later(17), || conn(Some(u64::MAX))).is_some());
        assert!(cache.get(later(76), || None).is_some());
        assert!(cache.get(later(77), || None).is_none());
        assert!(cache.get(later(78), || Some(Connection {
            hosts: vec!["rupload.facebook.com".into(), "invalid.example".into()], auth: String::new(), ttl: Some(4),
        })).is_none());
    }

    #[test]
    fn authenticated_media_roundtrip() {
        for kind in [
            MediaKind::Image,
            MediaKind::Video,
            MediaKind::Document,
            MediaKind::Audio,
            MediaKind::Sticker,
        ] {
            let file = Upload {
                kind,
                mime: "application/octet-stream".into(),
                name: "file".into(),
                bytes: Zeroizing::new(vec![7; 99]),
                width: 400,
                height: 300,
                thumbnail: Zeroizing::new(Vec::new()),
                gif: false,
                seconds: 0,
                voice_note: kind == MediaKind::Audio,
                view_once: false,
            set: None,
            };
            let key = [42; 32];
            let data = seal(key_info(kind), &key, &file.bytes).unwrap();
            let stub = stub_of(&file, &key, &Sha256::digest(&data), "/v1/file?sig=fake", None);
            let app = encode_media_application(&stub, &[1; 32], None).unwrap();
            let msg = decode_message(&encode_transport(&app, 5, None).unwrap()).unwrap();
            let Content::Media(decoded) = msg.content else {
                panic!("expected attachment")
            };
            assert_eq!(decoded.kind, Some(kind));
            let d = descriptor(&decoded.transport_payload).unwrap();
            assert_eq!(open(key_info(kind), &d, data.clone(), MAX_BYTES).unwrap(), *file.bytes);
            let mut altered = data;
            altered[3] ^= 1;
            assert!(open(key_info(kind), &d, altered.clone(), MAX_BYTES).is_none());
            let digest = Sha256::digest(&altered);
            let bad = Descriptor {
                encrypted_hash: &digest,
                ..d
            };
            assert!(open(key_info(kind), &bad, altered, MAX_BYTES).is_none());
        }
    }

    /// Hashes of what `seal` made before large files were added, for a fixed key: small files still
    /// encrypt to the same bytes.
    #[test]
    fn sealed_bytes_have_not_changed() {
        for (kind, size, sealed, hash) in [
            (MediaKind::Image, 99usize, 122, "b67598f95d00122f5f3fec60fd0a1de9b2873ae4d9c611a5690d3e234f97a747"),
            (MediaKind::Video, 65_536, 65_562, "cfb6f0903a25fc14f8a4c6f959b5675e179a82a96464b1b676f600c9b128ab96"),
            (MediaKind::Document, 1_000_003, 1_000_026, "55aa59f354bdf10dade240afa0f381832b12e4a03809d846976c57734e092ab9"),
            (MediaKind::Audio, 16, 42, "648d1c60ec6578126bee3700f75e43235516c34ff51ae0179164fe134e82a81b"),
        ] {
            let plain: Vec<u8> = (0..size).map(|i| (i * 31 % 251) as u8).collect();
            let data = seal(key_info(kind), &[42; 32], &plain).unwrap();
            assert_eq!(data.len(), sealed);
            let digest: String = Sha256::digest(&data).iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(digest, hash, "{size}");
        }
    }

    /// The stub of an upload whose bytes are in memory.
    fn stub_of(file: &Upload, key: &[u8], hash: &[u8], path: &str, object: Option<&str>) -> MediaStub {
        let plain = Sha256::digest(&*file.bytes);
        file.stub(&plain, file.bytes.len() as u64, key, hash, path, object, None, &[])
    }

    fn varint(data: &[u8], number: u32) -> Option<u64> {
        let mut reader = Reader::new(data, Limits::default()).ok()?;
        while let Some(f) = reader.next_field().ok()? {
            if f.number == number {
                return f.uint64().ok();
            }
        }
        None
    }

    fn gif_upload(mime: &str, gif: bool, width: u32, height: u32) -> Upload {
        Upload {
            kind: MediaKind::Video,
            mime: mime.into(),
            name: "loop.mp4".into(),
            bytes: Zeroizing::new(vec![1; 64]),
            width,
            height,
            thumbnail: Zeroizing::new(vec![9; 8]),
            gif,
            voice_note: false,
            view_once: false,
            set: None,
            seconds: 0,
        }
    }

    fn boxed(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&(body.len() as u32 + 8).to_be_bytes()[..], name, body].concat()
    }

    fn runs(file: &[u8]) -> u32 {
        mp4_seconds(file.len() as u64, |at, buffer| {
            file.get(at as usize..at as usize + buffer.len()).map(|part| buffer.copy_from_slice(part)).is_some()
        })
    }

    #[test]
    fn a_video_states_how_long_it_runs() {
        let header = |scale: u32, ticks: u32| {
            [&[0; 12][..], &scale.to_be_bytes(), &ticks.to_be_bytes(), &[0; 80]].concat()
        };
        let file = |body: &[u8]| {
            [boxed(b"ftyp", b"isom"), boxed(b"mdat", &[7; 900]), boxed(b"moov", &[boxed(b"free", b""), boxed(b"mvhd", body)].concat())]
                .concat()
        };
        assert_eq!(runs(&file(&header(1000, 4010))), 4);
        assert_eq!(runs(&file(&header(600, 900))), 2);
        assert_eq!(runs(&file(&header(1000, 20))), 1, "a moment is not nothing");
        // Version 1 has longer numbers.
        let long = [&[1, 0, 0, 0][..], &[0; 16], &1000u32.to_be_bytes(), &61_000u64.to_be_bytes(), &[0; 80]].concat();
        assert_eq!(runs(&file(&long)), 61);
        // A box with a 64-bit size before it.
        let wide = [&1u32.to_be_bytes()[..], b"mdat", &24u64.to_be_bytes(), &[7; 8]].concat();
        assert_eq!(runs(&[wide, boxed(b"moov", &boxed(b"mvhd", &header(10, 50)))].concat()), 5);
        for wrong in [header(0, 9), header(9, 0), header(1, u32::MAX), header(1, 90_000), vec![2; 100], vec![0; 12]] {
            assert_eq!(runs(&file(&wrong)), 0);
        }
        // Damaged files end the search without a panic.
        let whole = file(&header(1000, 4010));
        for cut in 0..whole.len() {
            assert!(matches!(runs(&whole[..cut]), 0 | 4));
        }
        assert_eq!(runs(&[&3u32.to_be_bytes()[..], b"moov"].concat()), 0);
        assert_eq!(runs(b""), 0);

        let stated = |seconds| stub_of(&Upload { seconds, ..gif_upload("video/mp4", false, 480, 270) }, &[1; 32], &[2; 32], "/v1/f", None);
        assert_eq!(video_seconds(&stated(4).transport_payload), Some(4));
        assert_eq!(varint(field(&stated(4).transport_payload, 2).unwrap(), 4), Some(270));
        assert_eq!(video_seconds(&stated(0).transport_payload), None);
        assert_eq!(video_seconds(&stated(90_000).transport_payload), None);
        assert_eq!(video_seconds(&[0x12, 4, 0x08, 1, 0x08, 2]), None);
        assert_eq!(video_seconds(&[]), None);
    }

    #[test]
    fn a_video_names_its_still() {
        let file = gif_upload("video/mp4", false, 640, 360);
        let picture = b"a still";
        let sealed = seal(POSTER_KEYS, &[5; 32], picture).unwrap();
        let still = Poster {
            hash: Sha256::digest(picture).into(),
            encrypted_hash: Sha256::digest(&sealed).into(),
            key: Zeroizing::new([5; 32]),
            path: "/v1/still?sig=fake".into(),
            object_id: Some("synthetic".into()),
        };
        let stub = file.stub(&[1; 32], 64, &[2; 32], &[3; 32], "/v1/f", None, Some(&still), &[]);
        let payload = &stub.transport_payload;
        assert!(has_poster(payload));
        let d = poster(payload).unwrap();
        assert_eq!(d.path, "/v1/still?sig=fake");
        assert_eq!(open(POSTER_KEYS, &d, sealed.clone(), MAX_BYTES).unwrap(), picture);
        // Its keys are its own, not the video's.
        assert!(derived(POSTER_KEYS, &[5; 32]) != keys(MediaKind::Video, &[5; 32]));
        // The video itself is found as before, and one without a still names none.
        assert_eq!(descriptor(payload).unwrap().path, "/v1/f");
        assert!(!has_poster(&stub_of(&file, &[1; 32], &[2; 32], "/v1/f", None).transport_payload));
        assert!(!has_poster(b""));
        let odd = Poster { path: "https://example.org/x".into(), ..still };
        assert!(!has_poster(&file.stub(&[1; 32], 64, &[2; 32], &[3; 32], "/v1/f", None, Some(&odd), &[]).transport_payload));
        let url = upload_url(POSTER_TYPE, &[0xff; 32], &[1; 32], "a").unwrap();
        assert!(url.path().starts_with("/wa-msgr/mms/preview/"));
    }

    #[test]
    fn gif_stub_flag_mime_and_dimensions() {
        let stub = |u: &Upload| stub_of(u, &[1; 32], &[2; 32], "/v1/f", None);
        let on = stub(&gif_upload("video/mp4", true, 480, 270));
        let off = stub(&gif_upload("video/mp4", false, 480, 270));
        assert!(gif_playback(&on.transport_payload));
        assert!(!gif_playback(&off.transport_payload));
        assert!(!gif_playback(&[]));
        assert!(!gif_playback(&[0x12, 4, 0x18, 1, 0x18, 1]));
        assert!(!gif_playback(&[0x12, 2, 0x18, 2]));
        assert!(!gif_playback(&[0x12, 3, 0x18, 1, 0xff]));
        // transport -> extra (field 2): gifPlayback = 3, height = 4, width = 5.
        let extra = field(&on.transport_payload, 2).unwrap();
        assert_eq!(varint(extra, 3), Some(1));
        assert_eq!((varint(extra, 4), varint(extra, 5)), (Some(270), Some(480)));
        assert_eq!(varint(field(&off.transport_payload, 2).unwrap(), 3), Some(0));
        // The flag, not the mime string, decides: an `image/gif` mime alone never sets it.
        let by_mime = stub(&gif_upload("image/gif", false, 4, 4));
        assert_eq!(varint(field(&by_mime.transport_payload, 2).unwrap(), 3), Some(0));
        // transport -> integral -> media -> info (field 2): mime string; video has no length field.
        let info = field(field(field(&on.transport_payload, 1).unwrap(), 1).unwrap(), 2).unwrap();
        assert_eq!(field(info, 2), Some(&b"video/mp4"[..]));
        assert_eq!(varint(info, 1), None);
        assert_eq!(on.kind, Some(MediaKind::Video));
    }

    #[test]
    fn a_picture_is_known_by_its_stated_type_and_by_its_first_bytes() {
        let stub = |mime: &str| {
            let file = gif_upload(mime, true, 4, 4);
            stub_of(&file, &[1; 32], &[2; 32], "/v1/f", None).transport_payload
        };
        assert!(states_picture(&stub("image/jpeg")) && states_picture(&stub("image/gif")));
        assert!(!states_picture(&stub("video/mp4")) && !states_picture(&[]) && !states_picture(b"synthetic"));
        assert!(gif_playback(&stub("image/jpeg")));
        assert!([&b"\xff\xd8\xff\xe0"[..], b"\x89PNG\r\n", b"GIF89a", b"RIFF\0\0\0\0WEBPVP8 "].iter().all(|head| is_picture(head)));
        assert!([&b"\0\0\0\x20ftypisom"[..], b"RIFF\0\0\0\0WAVE", b"\xff\xd8", b""].iter().all(|head| !is_picture(head)));
    }

    #[test]
    fn kind_for_requires_converted_gifs() {
        assert_eq!(kind_for("video/mp4", false, true, false), Some(MediaKind::Video));
        assert_eq!(kind_for("video/mp4", false, false, false), Some(MediaKind::Video));
        assert_eq!(kind_for("image/gif", false, false, false), None);
        assert_eq!(kind_for("image/gif", false, true, false), None);
        assert_eq!(kind_for("image/png", false, true, false), None);
        assert_eq!(kind_for("video/mp4", true, true, false), None);
        assert_eq!(kind_for("image/webp", true, false, false), Some(MediaKind::Sticker));
        assert_eq!(kind_for("image/webp", false, false, false), Some(MediaKind::Image));
        for sound in ["audio/mpeg", "audio/mp4", "audio/ogg", "audio/wav", "audio/aac"] {
            assert_eq!(kind_for(sound, false, false, false), Some(MediaKind::Document));
        }
        assert_eq!(kind_for("audio/mpeg", false, false, true), None);
        assert_eq!(kind_for("audio/mpeg", false, true, false), None);
        assert_eq!(kind_for("audio/ogg; codecs=opus", false, false, true), Some(MediaKind::Audio));
        assert_eq!(kind_for("audio/mp4", false, false, true), Some(MediaKind::Audio));
        assert_eq!(kind_for("audio/ogg", false, false, true), None);
        assert_eq!(kind_for("audio/ogg; codecs=opus", true, false, true), None);
        assert_eq!(kind_for("audio/ogg; codecs=opus", false, true, true), None);
        assert_eq!(kind_for("application/pdf", false, false, false), Some(MediaKind::Document));
    }

    #[test]
    fn a_voice_note_states_its_length_and_shape() {
        let descriptor = |seconds: Option<u64>, bars: Option<&[u8]>| {
            let mut extra = Writer::new();
            if let Some(seconds) = seconds {
                extra.uint64(1, seconds);
            }
            if let Some(bars) = bars {
                extra.bytes(4, bars);
            }
            let mut transport = Writer::new();
            transport.message(2, &extra);
            transport.finish()
        };
        let full = descriptor(Some(7), Some(&[0, 50, 100]));
        assert_eq!(voice_shape(&full), Some((7, &[0u8, 50, 100][..])));
        assert_eq!(voice_shape(&descriptor(Some(7), None)), Some((7, &[][..])));
        assert_eq!(voice_shape(&descriptor(None, Some(&[1]))), Some((0, &[1u8][..])));
        // Nothing stated, a length no recording has and more bars than are kept.
        assert_eq!(voice_shape(&descriptor(None, None)), None);
        assert_eq!(voice_shape(&descriptor(Some(u64::from(u32::MAX) + 1), Some(&[1]))), None);
        assert_eq!(voice_shape(&descriptor(Some(90_000), None)), None);
        assert_eq!(voice_shape(&descriptor(Some(3), Some(&[1; MAX_WAVEFORM + 1]))), Some((3, &[][..])));
        assert_eq!(voice_shape(b"not a descriptor"), None);
        assert_eq!(voice_shape(&[]), None);
    }

    #[test]
    fn voice_note_upload_sets_ptt_on_the_encoded_audio_message() {
        let file = Upload {
            kind: MediaKind::Audio,
            mime: "audio/ogg; codecs=opus".into(),
            name: "voice-note.ogg".into(),
            bytes: Zeroizing::new(vec![7; 99]),
            width: 0,
            height: 0,
            thumbnail: Zeroizing::new(vec![0, 0, 1, 4, 0, 40, 100]),
            gif: false,
            seconds: 0,
            voice_note: true,
            view_once: false,
        set: None,
        };
        let stub = stub_of(&file, &[42; 32], &[8; 32], "/v1/audio", None);
        // What it states of its sound is what a reader of it gets, and is not sent as a picture too.
        assert_eq!(voice_shape(&stub.transport_payload), Some((260, &[0u8, 40, 100][..])));
        assert!(thumbnail(&stub.transport_payload).is_none());
        let silent = Upload { thumbnail: Zeroizing::new(Vec::new()), ..file };
        assert_eq!(voice_shape(&stub_of(&silent, &[42; 32], &[8; 32], "/v1/audio", None).transport_payload), None);
        assert_eq!(stub.voice_note, Some(true));
        let application = encode_media_application(&stub, &[1; 32], None).unwrap();
        let decoded = decode_message(&encode_transport(&application, 5, None).unwrap()).unwrap();
        let Content::Media(decoded) = decoded.content else { panic!("expected audio message") };
        assert_eq!(decoded.kind, Some(MediaKind::Audio));
        assert_eq!(decoded.voice_note, Some(true));
    }

    #[test]
    fn a_newer_address_replaces_only_the_path() {
        let wrap = |integral: &[u8]| {
            let mut payload = integral.to_vec();
            for _ in 0..3 {
                let mut outer = Writer::new();
                outer.bytes(1, &payload);
                payload = outer.finish();
            }
            payload
        };
        let made = |path: &str| {
            let mut integral = Writer::new();
            integral.bytes(1, &[1; 32]);
            integral.bytes(2, &[2; 32]);
            integral.bytes(3, &[3; 32]);
            integral.string(4, path);
            integral.uint64(5, 1_700_000_000);
            wrap(&integral.finish())
        };
        let old = made("/v/old.enc?oh=1");
        assert_eq!(with_address(&old, "https://a.fbcdn.net/v/new.enc?oh=2&oe=3"), Some(made("/v/new.enc?oh=2&oe=3")));
        assert_eq!(with_address(&old, "https://a.fbcdn.net/v/new.enc"), Some(made("/v/new.enc")));
        for bad in ["", "/v/new.enc", "http://a.fbcdn.net/v/new.enc", "https://a.fbcdn.net.evil.test/v/new.enc"] {
            assert_eq!(with_address(&old, bad), None, "{bad}");
        }
        assert_eq!(with_address(b"not a descriptor", "https://a.fbcdn.net/v/new.enc"), None);
    }

    #[test]
    fn thumbnail_comes_from_the_descriptor_without_network() {
        // Minimal JPEG header: SOI, SOF0 (8-bit, 30 high, 40 wide, 1 component), EOI.
        let jpeg = [
            0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x1e, 0x00, 0x28, 0x01, 0x01, 0x11, 0x00, 0xff, 0xd9,
        ];
        let file = Upload {
            kind: MediaKind::Image,
            mime: "image/jpeg".into(),
            name: "file".into(),
            bytes: Zeroizing::new(vec![7; 9]),
            width: 40,
            height: 30,
            thumbnail: Zeroizing::new(jpeg.to_vec()),
            gif: false,
            seconds: 0,
            voice_note: false,
            view_once: false,
        set: None,
        };
        let stub = stub_of(&file, &[1; 32], &[2; 32], "/v1/file", None);
        let (bytes, w, h) = thumbnail(&stub.transport_payload).unwrap();
        assert_eq!((bytes.as_slice(), w, h), (&jpeg[..], 40, 30));
        assert_eq!(file_length(&stub.transport_payload), Some(9));
        assert_eq!(file_length(b"junk"), None);
        let none = Upload { thumbnail: Zeroizing::new(Vec::new()), ..file };
        assert!(thumbnail(&stub_of(&none, &[1; 32], &[2; 32], "/v1/file", None).transport_payload).is_none());
    }

    #[test]
    fn thumbnail_rejects_bad_or_oversized_data() {
        let mk = |bytes: &[u8]| {
            let mut thumb = Writer::new();
            thumb.bytes(1, bytes);
            let mut info = Writer::new();
            info.message(3, &thumb);
            let mut media = Writer::new();
            media.message(2, &info);
            let mut integral = Writer::new();
            integral.message(1, &media);
            let mut top = Writer::new();
            top.message(1, &integral);
            top.finish()
        };
        assert!(thumbnail(&mk(b"not a jpeg")).is_none());
        assert!(thumbnail(&mk(&[0xff, 0xd8, 0xff, 0xd9])).is_none());
        let mut big = vec![0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x1e, 0x00, 0x28, 0x01, 0x01, 0x11, 0x00];
        assert!(thumbnail(&mk(&big)).is_some());
        big.resize(MAX_THUMBNAIL + 1, 0);
        assert!(thumbnail(&mk(&big)).is_none());
        assert!(thumbnail(&[1, 2]).is_none());
        assert!(thumbnail(&[]).is_none());
        // Declared dimensions beyond 4096 are refused.
        let wide = [0xff, 0xd8, 0xff, 0xc0, 0x00, 0x0b, 0x08, 0x00, 0x1e, 0xff, 0xff, 0x01, 0x01, 0x11, 0x00];
        assert!(thumbnail(&mk(&wide)).is_none());
    }

    #[test]
    fn avatar_redirects_stay_on_picture_hosts() {
        let from = Url::parse("https://platform-lookaside.fbsbx.com/platform/profilepic/?asid=1").unwrap();
        let ok = redirect_target(&from, "https://scontent-a.xx.fbcdn.net/v/t1/a.jpg?oh=1").unwrap();
        assert_eq!(ok.host_str(), Some("scontent-a.xx.fbcdn.net"));
        assert!(redirect_target(&from, "/platform/profilepic/?asid=2").is_some());
        for bad in ["https://evil.test/a.jpg", "http://a.fbcdn.net/a.jpg", "https://a.fbcdn.net:8443/a", "//evil.test/x"] {
            assert!(redirect_target(&from, bad).is_none(), "{bad}");
        }
        assert_eq!(avatar_fetch("https://evil.test/a"), Fetched::Expired);
    }

    #[test]
    fn gifs_may_come_from_giphy_and_nothing_else_widens() {
        for ok in [
            "https://i.giphy.com/abc/200.gif",
            "https://media.giphy.com/media/abc/200.gif",
            "https://media0.giphy.com/media/abc/200.mp4?cid=1",
            "https://media4.giphy.com/media/abc/200.webp",
            "https://media12.giphy.com/media/abc/200.gif",
            "https://scontent.xx.fbcdn.net/v/a.gif",
            "https://platform-lookaside.fbsbx.com/a.gif",
        ] {
            assert!(gif_url(ok).is_some(), "{ok}");
        }
        for bad in [
            "http://i.giphy.com/a.gif",
            "https://i.giphy.com:8443/a.gif",
            "https://user@i.giphy.com/a.gif",
            "https://giphy.com/a.gif",
            "https://www.giphy.com/a.gif",
            "https://evil.test/i.giphy.com/a.gif",
            "https://i.giphy.com.evil.test/a.gif",
            "https://evilgiphy.com/a.gif",
            "https://x.i.giphy.com/a.gif",
            "https://mediax.giphy.com/a.gif",
            "https://media123.giphy.com/a.gif",
            "https://media.giphy.com@evil.test/a.gif",
            "https://evil.test/a.gif",
            "//i.giphy.com/a.gif",
            "",
        ] {
            assert!(gif_url(bad).is_none(), "{bad}");
        }
        assert!(gif_url(&format!("https://i.giphy.com/{}", "a".repeat(9000))).is_none());
        // Avatars, themes and other pictures keep the narrower rule.
        assert!(avatar_url("https://i.giphy.com/a.gif").is_none());
        assert!(avatar_url("https://media1.giphy.com/a.gif").is_none());
        assert!(gif_attachment("https://evil.test/a.gif", 10).is_none());
        assert!(gif_attachment("http://i.giphy.com/a.gif", 10).is_none());
    }

    #[test]
    fn reject_untrusted_destinations() {
        for raw in [
            "https://evil.test/a",
            "https://x.fbcdn.net.evil.test/a",
            "http://a.fbcdn.net/b",
            "https://a.fbcdn.net:123/b",
        ] {
            assert!(avatar_url(raw).is_none());
        }
        assert!(avatar_url("https://a.fbcdn.net/b").is_some());
        assert!(!cdn("evil.test/a.fbcdn.net"));
        assert!(!valid_path("//evil.test/path"));
        assert!(descriptor(&[1, 2]).is_none());
    }
}
