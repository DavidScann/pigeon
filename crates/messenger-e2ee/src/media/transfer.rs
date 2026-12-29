//! Attachments too large to hold in memory. A download is written to a private file in pieces; an
//! encrypted one is checked whole (length, cipher hash, MAC) **before** anything is decrypted, and the
//! plain file is handed out only after its own hash matched. A file that fails any check is removed.
//! What fits [`MAX_BYTES`] and states its length is still received in memory, as before.
//!
//! Implementation choices: the piece size, the size limit and the file layout.

use super::*;
use aes::cipher::Array;
use hmac::{Hmac, KeyInit, Mac};
use std::{
    fs::{File, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
};

/// The largest attachment sent from a file: Meta's stated 100 MB, in decimal.
pub const MAX_LARGE_SEND: u64 = 100 * 1000 * 1000;
/// The largest attachment handled at all. Meta states 100 MB for its app; this figure is ours.
pub const MAX_LARGE_BYTES: usize = 100 * 1024 * 1024;
/// Read, hashed, decrypted and written at a time. A multiple of the cipher block.
const PIECE: usize = 64 * 1024;
/// The tag after the cipher text, and the most padding the cipher adds.
const TAG: usize = 10;
const OVERHEAD: u64 = 16 + TAG as u64;

/// Why a transfer gave nothing. The numbers cross to Java.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The person, or the screen or session it was for, gave it up.
    Cancelled = 1,
    /// Longer than [`MAX_LARGE_BYTES`].
    TooLarge = 2,
    /// Longer than the caller has room for, or the disk filled.
    NoRoom = 3,
    Failed = 4,
}

/// What one transfer shares with whoever watches it: how far it is, a way to stop it and how it ended.
#[derive(Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
    refusal: AtomicU8,
}

impl Progress {
    /// Bytes moved, and the bytes there will be, or 0 while that is not known.
    pub fn read(&self) -> (u64, u64) {
        (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
    pub fn cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
    pub fn begin(&self, total: u64) {
        self.done.store(0, Ordering::Relaxed);
        self.total.store(total, Ordering::Relaxed);
    }
    pub fn moved(&self, bytes: usize) {
        self.done.fetch_add(bytes as u64, Ordering::Relaxed);
    }
    pub fn refuse(&self, why: Refusal) {
        self.refusal.store(why as u8, Ordering::Release);
    }
    /// The last refusal's number, or 0.
    pub fn refusal(&self) -> u8 {
        self.refusal.load(Ordering::Acquire)
    }
}

/// A file this module made. Dropping it removes the file; [`Staged::keep`] hands it over.
#[derive(Debug)]
pub struct Staged(Option<PathBuf>);

impl Staged {
    pub fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or(Path::new(""))
    }
    /// The file is the caller's to remove from now on.
    pub fn keep(mut self) -> PathBuf {
        self.0.take().unwrap_or_default()
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// A verified attachment: in memory when it is small, else in a private file.
#[derive(Debug)]
pub enum Received {
    Memory(Zeroizing<Vec<u8>>),
    File(Staged),
}

/// An upload's body: counted into `progress` as it is read, and failing once that is cancelled, which
/// ends the request.
pub struct Counted<R> {
    inner: R,
    progress: std::sync::Arc<Progress>,
}

impl<R> Counted<R> {
    pub fn new(inner: R, progress: std::sync::Arc<Progress>) -> Self {
        Self { inner, progress }
    }
}

impl<R: Read> Read for Counted<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.progress.cancelled() {
            return Err(io::Error::other("cancelled"));
        }
        let read = self.inner.read(buffer)?;
        self.progress.moved(read);
        Ok(read)
    }
}

/// Where a large download may go.
pub struct Target<'a> {
    /// One app-private directory.
    pub directory: &'a Path,
    /// The longest file the caller has room for.
    pub room: u64,
    pub progress: &'a Progress,
    /// True once the session that asked is over.
    pub stop: &'a dyn Fn() -> bool,
}

impl Target<'_> {
    fn halted(&self) -> bool {
        self.progress.cancelled() || (self.stop)()
    }

    /// The longest body accepted and why a longer one is not.
    fn limit(&self, overhead: u64) -> (u64, Refusal) {
        if self.room < MAX_LARGE_BYTES as u64 {
            (self.room + overhead, Refusal::NoRoom)
        } else {
            (MAX_LARGE_BYTES as u64 + overhead, Refusal::TooLarge)
        }
    }

    /// A file of a random name that only this app can read.
    fn create(&self) -> io::Result<(File, Staged)> {
        std::fs::create_dir_all(self.directory)?;
        create_private(self.directory)
    }
}

pub(crate) fn create_private(directory: &Path) -> io::Result<(File, Staged)> {
    let mut random = [0; 16];
    OsRng.fill_bytes(&mut random);
    let name: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let path = directory.join(name);
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(&path)?;
    Ok((file, Staged(Some(path))))
}

fn disk(error: io::Error) -> Refusal {
    // ENOSPC and EDQUOT on Linux and Android.
    match error.raw_os_error() {
        Some(28 | 122) => Refusal::NoRoom,
        _ => Refusal::Failed,
    }
}

fn failed<T>(check: &'static str, came: u64) -> Result<T, Refusal> {
    super::trouble(check, came).ok_or(Refusal::Failed)
}

/// Reads `body` to its end in pieces, never past `limit`.
fn pieces(
    mut body: impl Read,
    (limit, over): (u64, Refusal),
    target: &Target<'_>,
    mut each: impl FnMut(&[u8]) -> io::Result<()>,
) -> Result<u64, Refusal> {
    let mut buffer = Zeroizing::new(vec![0; PIECE]);
    let mut total = 0u64;
    loop {
        if target.halted() {
            return Err(Refusal::Cancelled);
        }
        let read = match body.read(&mut buffer) {
            Ok(0) => return Ok(total),
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return failed("broke off", total),
        };
        total += read as u64;
        if total > limit {
            return Err(over);
        }
        each(&buffer[..read]).map_err(disk)?;
        target.progress.moved(read);
    }
}

/// The old path: the whole body in one buffer, for what states a length within `max`.
fn memory(body: impl Read, stated: u64, max: usize, target: &Target<'_>) -> Result<Zeroizing<Vec<u8>>, Refusal> {
    let mut out = Zeroizing::new(Vec::with_capacity(stated as usize));
    pieces(body, (max as u64, Refusal::Failed), target, |piece| {
        out.extend_from_slice(piece);
        Ok(())
    })?;
    if out.is_empty() { failed("length", 0) } else { Ok(out) }
}

/// Refuses a stated length before a byte of the body is read.
fn admit(stated: Option<u64>, (limit, over): (u64, Refusal)) -> Result<(), Refusal> {
    match stated {
        Some(length) if length > limit => Err(over),
        _ => Ok(()),
    }
}

/// A plain attachment: nothing to verify but its length.
pub(super) fn plain(body: impl Read, stated: Option<u64>, target: &Target<'_>) -> Result<Received, Refusal> {
    target.progress.begin(stated.unwrap_or(0));
    if let Some(length) = stated.filter(|length| *length <= MAX_BYTES as u64) {
        return memory(body, length, MAX_BYTES, target).map(Received::Memory);
    }
    let limit = target.limit(0);
    admit(stated, limit)?;
    let (mut file, staged) = target.create().map_err(disk)?;
    let length = pieces(body, limit, target, |piece| file.write_all(piece))?;
    // A body cut short is not the file.
    if length == 0 || stated.is_some_and(|stated| stated != length) {
        return Err(Refusal::Failed);
    }
    Ok(Received::File(staged))
}

/// What [`seal_to`] wrote.
pub(super) struct Sealed {
    pub(super) plain_hash: Vec<u8>,
    pub(super) hash: Vec<u8>,
    pub(super) length: u64,
    /// For a video, so that it can be played while it comes: see [`stream`](super::stream).
    pub(super) tags: Vec<u8>,
}

/// Encrypts exactly `length` bytes of `source` into `out`, piece by piece, to the same bytes as
/// [`seal`] makes of them in memory. Stops when `progress` is cancelled.
pub(super) fn seal_to(
    kind: MediaKind,
    key: &[u8],
    mut source: impl Read,
    length: u64,
    mut out: impl Write,
    progress: &Progress,
) -> Option<Sealed> {
    if length == 0 {
        return None;
    }
    let k = keys(kind, key)?;
    let mut encryptor = cbc::Encryptor::<Aes256>::new_from_slices(&k[16..48], &k[..16]).ok()?;
    let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(&k[48..80]).ok()?;
    mac.update(&k[..16]);
    let (mut plain_hash, mut hash) = (Sha256::new(), Sha256::new());
    let mut tags = (kind == MediaKind::Video).then(|| super::stream::Tags::new(&k));
    let mut buffer = Zeroizing::new(vec![0u8; PIECE + 16]);
    let (mut left, mut sealed) = (length, 0u64);
    while left > 0 {
        if progress.cancelled() {
            return None;
        }
        let take = left.min(PIECE as u64) as usize;
        source.read_exact(&mut buffer[..take]).ok()?;
        plain_hash.update(&buffer[..take]);
        left -= take as u64;
        let mut size = take;
        if left == 0 {
            // PKCS7: the last piece is filled to the next whole block, always by at least one byte.
            let pad = 16 - take % 16;
            buffer[take..take + pad].fill(pad as u8);
            size += pad;
        }
        let (blocks, _) = Array::slice_as_chunks_mut(&mut buffer[..size]);
        encryptor.encrypt_blocks(blocks);
        mac.update(&buffer[..size]);
        hash.update(&buffer[..size]);
        if let Some(tags) = &mut tags {
            tags.feed(&buffer[..size]);
        }
        out.write_all(&buffer[..size]).ok()?;
        sealed += size as u64;
    }
    let tag = mac.finalize().into_bytes();
    hash.update(&tag[..TAG]);
    if let Some(tags) = &mut tags {
        tags.feed(&tag[..TAG]);
    }
    out.write_all(&tag[..TAG]).ok()?;
    Some(Sealed {
        plain_hash: plain_hash.finalize().to_vec(),
        hash: hash.finalize().to_vec(),
        length: sealed + TAG as u64,
        tags: tags.map(super::stream::Tags::finish).unwrap_or_default(),
    })
}

/// MAC input is everything but the last [`TAG`] bytes, which are only known at the end.
struct Sealing {
    mac: Hmac<Sha256>,
    held: Vec<u8>,
}

impl Sealing {
    fn new(key: &[u8], iv: &[u8]) -> Result<Self, Refusal> {
        let mut mac = <Hmac<Sha256> as KeyInit>::new_from_slice(key).map_err(|_| Refusal::Failed)?;
        mac.update(iv);
        Ok(Self { mac, held: Vec::with_capacity(TAG + PIECE) })
    }

    fn feed(&mut self, piece: &[u8]) {
        self.held.extend_from_slice(piece);
        let ready = self.held.len().saturating_sub(TAG);
        self.mac.update(&self.held[..ready]);
        self.held.drain(..ready);
    }

    /// Whether the bytes held back are the tag of all before them.
    fn matches(self) -> bool {
        let tag = self.mac.finalize().into_bytes();
        self.held.len() == TAG && bool::from(tag[..TAG].ct_eq(&self.held))
    }
}

/// The keys of another type that the tag of a whole received file fits, if any do. One reading for all of them.
fn other_fitting(info: &str, key: &[u8], cipher: &mut std::fs::File, target: &Target<'_>)
    -> Result<Option<Zeroizing<[u8; 112]>>, Refusal> {
    let mut tried = super::other_keys(info, key)
        .map(|keys| Ok((Sealing::new(&keys[48..80], &keys[..16])?, keys)))
        .collect::<Result<Vec<_>, Refusal>>()?;
    cipher.seek(SeekFrom::Start(0)).map_err(disk)?;
    let mut buffer = vec![0; PIECE];
    loop {
        if target.halted() {
            return Err(Refusal::Cancelled);
        }
        let read = cipher.read(&mut buffer).map_err(disk)?;
        if read == 0 {
            break;
        }
        tried.iter_mut().for_each(|(sealing, _)| sealing.feed(&buffer[..read]));
    }
    Ok(tried.into_iter().find_map(|(sealing, keys)| sealing.matches().then_some(keys)))
}

/// An encrypted attachment. The order is: length, cipher hash, MAC, and only then decryption into a
/// second file, whose own hash must match before anyone is told its name.
pub(super) fn sealed(
    body: impl Read,
    stated: Option<u64>,
    kind: MediaKind,
    descriptor: &Descriptor<'_>,
    target: &Target<'_>,
) -> Result<Received, Refusal> {
    target.progress.begin(stated.unwrap_or(0));
    // Cipher text of at most this length holds a plain file within the memory limit. Longer ones,
    // some of them a few bytes under it, take the file path.
    if let Some(length) = stated.filter(|length| *length <= (MAX_BYTES + TAG) as u64) {
        let mut data = memory(body, length, MAX_BYTES + TAG, target)?;
        return open(super::key_info(kind), descriptor, std::mem::take(&mut *data), super::MAX_BYTES)
            .map(|plain| Received::Memory(Zeroizing::new(plain)))
            .ok_or(Refusal::Failed);
    }
    let limit = target.limit(OVERHEAD);
    admit(stated, limit)?;
    let mut keys = keys(kind, descriptor.key).ok_or(Refusal::Failed)?;
    let (mut cipher_file, cipher_name) = target.create().map_err(disk)?;
    // Never needed by name: it goes with this function, or with the process.
    drop(cipher_name);
    let mut hash = Sha256::new();
    let mut sealing = Sealing::new(&keys[48..80], &keys[..16])?;
    let length = pieces(body, limit, target, |piece| {
        hash.update(piece);
        sealing.feed(piece);
        cipher_file.write_all(piece)
    })?;
    if length < OVERHEAD || !(length - TAG as u64).is_multiple_of(16) {
        return failed("length", length);
    }
    if hash.finalize()[..] != *descriptor.encrypted_hash {
        return failed("not the file that was sent", length);
    }
    if !sealing.matches() {
        match other_fitting(super::key_info(kind), descriptor.key, &mut cipher_file, target)? {
            Some(other) => keys = other,
            None => return failed("key", length),
        }
    }

    // Verified. Only now is anything decrypted.
    cipher_file.seek(SeekFrom::Start(0)).map_err(disk)?;
    let (mut plain_file, plain_name) = target.create().map_err(disk)?;
    let mut decryptor = cbc::Decryptor::<Aes256>::new_from_slices(&keys[16..48], &keys[..16])
        .map_err(|_| Refusal::Failed)?;
    let mut buffer = Zeroizing::new(vec![0; PIECE]);
    let mut left = length - TAG as u64;
    let mut hash = Sha256::new();
    let mut size = 0u64;
    while left > 0 {
        if target.halted() {
            return Err(Refusal::Cancelled);
        }
        let take = left.min(PIECE as u64) as usize;
        cipher_file.read_exact(&mut buffer[..take]).map_err(disk)?;
        let (blocks, _) = Array::slice_as_chunks_mut(&mut buffer[..take]);
        decryptor.decrypt_blocks(blocks);
        left -= take as u64;
        let mut keep = take;
        if left == 0 {
            let padding = buffer[take - 1] as usize;
            if !(1..=16).contains(&padding) || buffer[take - padding..take].iter().any(|b| *b as usize != padding) {
                return failed("end", length);
            }
            keep -= padding;
        }
        hash.update(&buffer[..keep]);
        plain_file.write_all(&buffer[..keep]).map_err(disk)?;
        size += keep as u64;
    }
    if size == 0 || size > MAX_LARGE_BYTES as u64 || hash.finalize()[..] != *descriptor.hash {
        return failed("content", length);
    }
    Ok(Received::File(plain_name))
}

#[cfg(test)]
#[path = "transfer_tests.rs"]
mod tests;
