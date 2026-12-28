//! Encrypted, atomically replaced file that holds the end-to-end chat device state.
//!
//! The file is `e2ee-device-<account>.bin` in the app's no-backup directory. Java owns a random
//! 32-byte data key in its own Keystore-backed namespace and passes it in when a session starts.
//! The bytes on disk are `magic | version | nonce | AES-256-GCM(state)`, with the header and the
//! account bound in as associated data, so a renamed or edited file fails to open.
//!
//! A wrong key, a damaged file and an unknown version are distinct typed errors. None of them
//! falls back to an empty state: a silent reset would register a second device.

use aes_gcm::{
    Aes256Gcm, Nonce,
    aead::{Aead, KeyInit, Payload},
};
use messenger_e2ee::device::{StateStore, StoreError};
use rand::{RngCore, rngs::OsRng};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
};
use zeroize::Zeroizing;

pub(crate) const KEY_BYTES: usize = 32;
const MAGIC: &[u8; 4] = b"ME2S";
const VERSION: u8 = 1;
const NONCE_BYTES: usize = 12;
const TAG_BYTES: usize = 16;
const HEADER_BYTES: usize = MAGIC.len() + 1 + NONCE_BYTES;
/// The state holds sessions and sender keys; this only guards against a runaway file.
const MAX_FILE_BYTES: u64 = 32 * 1024 * 1024;

/// Why the state could not be read or written. The codes carry no secrets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StoreFailure {
    /// The data key is not 32 bytes, or the account is not a decimal id.
    BadInput,
    /// The file is too short, has the wrong magic, or is far too large.
    Corrupt,
    /// The file was written by a newer format.
    UnsupportedVersion,
    /// The key does not open the file, or the file was changed. AES-GCM cannot tell them apart.
    AuthenticationFailed,
    /// The account was signed out.
    Closed,
    Io,
}

impl StoreFailure {
    pub(crate) fn code(self) -> &'static str {
        match self {
            Self::BadInput => "state_bad_input",
            Self::Corrupt => "state_corrupt",
            Self::UnsupportedVersion => "state_unsupported_version",
            Self::AuthenticationFailed => "state_wrong_key",
            Self::Closed => "state_closed",
            Self::Io => "state_io",
        }
    }
}

/// A cheap handle: clones share the key, so the client, the register call and sign-out use one file.
#[derive(Clone)]
pub(crate) struct EncryptedFileStore {
    path: PathBuf,
    account: String,
    key: Arc<Zeroizing<[u8; KEY_BYTES]>>,
    /// Set at sign-out. A thread that is still busy then cannot bring a file back.
    closed: Arc<Mutex<bool>>,
}

impl EncryptedFileStore {
    /// `directory` is the no-backup directory; `account` is the decimal account id.
    pub(crate) fn new(directory: &Path, account: &str, key: &[u8]) -> Result<Self, StoreFailure> {
        let key: [u8; KEY_BYTES] = key.try_into().map_err(|_| StoreFailure::BadInput)?;
        if account.is_empty() || account.len() > 32 || !account.bytes().all(|b| b.is_ascii_digit()) {
            return Err(StoreFailure::BadInput);
        }
        Ok(Self { path: directory.join(format!("e2ee-device-{account}.bin")), account: account.to_owned(),
            key: Arc::new(Zeroizing::new(key)), closed: Arc::default() })
    }

    #[cfg(test)]
    pub(crate) fn path(&self) -> &Path { &self.path }

    /// Descriptors have a separate authenticated namespace. The opaque message ID
    /// never becomes a file name, and moving a file to a different ID fails closed.
    pub(crate) fn media(&self, id: &str) -> Self {
        let name = Self::media_name(&self.account, id);
        Self { path: self.path.with_file_name(&name), account: name, key: self.key.clone(), closed: self.closed.clone() }
    }

    fn media_name(account: &str, id: &str) -> String {
        use sha2::{Digest, Sha256};
        let digest = Sha256::digest(id.as_bytes());
        use std::fmt::Write;
        let mut name = format!("media-{account}-");
        for byte in digest { let _ = write!(name, "{byte:02x}"); }
        name
    }

    /// Forgetting a local message must work while the account is disconnected.
    pub(crate) fn erase_media(directory: &Path, account: &str, id: &str) -> Result<(), StoreFailure> {
        if account.is_empty() || account.len() > 32 || !account.bytes().all(|b| b.is_ascii_digit()) {
            return Err(StoreFailure::BadInput);
        }
        let name = Self::media_name(account, id);
        let opened = Self::erase_opened(directory, id);
        Self::erase_files(&directory.join(&name), &directory.join(format!("{name}.tmp"))).and(opened)
    }

    /// The opened copy that the desktop and iPhone apps keep, with its smaller pictures: a folder of its
    /// own for each file. An encrypted message has one, numbered 0. They name it by the same hash, one in
    /// base 16 and the other in base 36.
    fn erase_opened(directory: &Path, id: &str) -> Result<(), StoreFailure> {
        let hash = format!("{id}/0").bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
        for name in [format!("{hash:016x}"), base36(hash)] {
            match fs::remove_dir_all(directory.join("media").join(name)) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(StoreFailure::Io),
                _ => {}
            }
        }
        Ok(())
    }

    /// Disjoint from the hex-only descriptor filenames, and erased with media on sign-out.
    pub(crate) fn plain_links(&self) -> Self {
        let name = format!("media-{}-plain-links-v1", self.account);
        Self {path:self.path.with_file_name(&name),account:name,key:self.key.clone(),closed:self.closed.clone()}
    }

    /// This phone's place in the account's secure storage, or the request to get one. Named so
    /// that signing out erases it with the media.
    pub(crate) fn history_device(&self) -> Self {
        let name = format!("media-{}-history-device-v1", self.account);
        Self { path: self.path.with_file_name(&name), account: name, key: self.key.clone(), closed: self.closed.clone() }
    }

    /// Says that what is saved of a chat was compared with the secure storage once. A higher
    /// `revision` has every chat compared again.
    pub(crate) fn history_compared(&self, revision: u32, thread: &str) -> Self {
        let name = format!("{}-compared-{revision}", Self::media_name(&self.account, thread));
        Self { path: self.path.with_file_name(&name), account: name, key: self.key.clone(), closed: self.closed.clone() }
    }

    /// Neither a thread ID nor the route becomes a path component. The name also
    /// binds the sealed contents to this specific account, route and conversation.
    #[cfg(any(target_os = "android", feature = "host-jni", test))]
    pub(crate) fn draft(&self, route: u8, thread: &str) -> Self {
        let name = Self::draft_name(&self.account, route, thread);
        Self { path: self.path.with_file_name(&name), account: name, key: self.key.clone(), closed: self.closed.clone() }
    }

    fn draft_name(account: &str, route: u8, thread: &str) -> String {
        use sha2::{Digest, Sha256};
        use std::fmt::Write;
        let digest = Sha256::new().chain_update([route]).chain_update(thread.as_bytes()).finalize();
        let mut name = format!("draft-{account}-v1-");
        for byte in digest { let _ = write!(name, "{byte:02x}"); }
        name
    }

    /// Removes a conversation's saved draft without opening it, so no key is needed.
    pub(crate) fn erase_draft(directory: &Path, account: &str, route: u8, thread: &str) -> Result<(), StoreFailure> {
        if account.is_empty() || account.len() > 32 || !account.bytes().all(|b| b.is_ascii_digit()) {
            return Err(StoreFailure::BadInput);
        }
        let name = Self::draft_name(account, route, thread);
        Self::erase_files(&directory.join(&name), &directory.join(format!("{name}.tmp")))
    }

    fn temporary(&self) -> PathBuf {
        let mut name = self.path.as_os_str().to_owned();
        name.push(".tmp");
        PathBuf::from(name)
    }

    fn cipher(&self) -> Aes256Gcm { Aes256Gcm::new_from_slice(&self.key[..]).expect("32-byte key") }

    fn associated_data(&self, header: &[u8]) -> Vec<u8> {
        let mut data = header[..MAGIC.len() + 1].to_vec();
        data.extend_from_slice(self.account.as_bytes());
        data
    }

    /// `Ok(None)` only when no file exists.
    pub(crate) fn read(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StoreFailure> {
        let mut file = match File::open(&self.path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err(StoreFailure::Io),
        };
        let length = file.metadata().map_err(|_| StoreFailure::Io)?.len();
        if length > MAX_FILE_BYTES || length < (HEADER_BYTES + TAG_BYTES) as u64 { return Err(StoreFailure::Corrupt); }
        let mut bytes = Zeroizing::new(Vec::with_capacity(length as usize));
        file.read_to_end(&mut bytes).map_err(|_| StoreFailure::Io)?;
        if bytes.len() as u64 != length || &bytes[..MAGIC.len()] != MAGIC { return Err(StoreFailure::Corrupt); }
        if bytes[MAGIC.len()] != VERSION { return Err(StoreFailure::UnsupportedVersion); }
        let (header, sealed) = bytes.split_at(HEADER_BYTES);
        let nonce = Nonce::from_slice(&header[MAGIC.len() + 1..]);
        let aad = self.associated_data(header);
        self.cipher().decrypt(nonce, Payload { msg: sealed, aad: &aad })
            .map(Zeroizing::new).map(Some).map_err(|_| StoreFailure::AuthenticationFailed)
    }

    /// Writes a temporary file beside the target, flushes it, renames it over the target and
    /// flushes the directory. A crash leaves the old file or the new one, never a mix.
    pub(crate) fn write(&self, plaintext: &[u8]) -> Result<(), StoreFailure> {
        let mut header = [0u8; HEADER_BYTES];
        header[..MAGIC.len()].copy_from_slice(MAGIC);
        header[MAGIC.len()] = VERSION;
        OsRng.fill_bytes(&mut header[MAGIC.len() + 1..]);
        let aad = self.associated_data(&header);
        let sealed = self.cipher().encrypt(Nonce::from_slice(&header[MAGIC.len() + 1..]), Payload { msg: plaintext, aad: &aad })
            .map_err(|_| StoreFailure::Io)?;
        let closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        if *closed { return Err(StoreFailure::Closed); }
        let temporary = self.temporary();
        let written = (|| -> std::io::Result<()> {
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut file = options.open(&temporary)?;
            file.write_all(&header)?;
            file.write_all(&sealed)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&temporary, &self.path)?;
            sync_directory(self.path.parent())
        })();
        if written.is_err() { let _ = fs::remove_file(&temporary); return Err(StoreFailure::Io); }
        Ok(())
    }

    /// Erases the file for good: nothing is written through this handle or one made from it after that.
    pub(crate) fn close(&self) -> Result<(), StoreFailure> {
        let mut closed = self.closed.lock().unwrap_or_else(PoisonError::into_inner);
        *closed = true;
        self.erase()
    }

    /// Removes the file and any leftover temporary. A missing file is not an error.
    pub(crate) fn erase(&self) -> Result<(), StoreFailure> {
        Self::erase_files(&self.path, &self.temporary())
    }

    fn erase_files(path: &Path, temporary: &Path) -> Result<(), StoreFailure> {
        for path in [path, temporary] {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(StoreFailure::Io),
            }
        }
        sync_directory(path.parent()).map_err(|_| StoreFailure::Io)
    }
}

fn base36(mut number: u64) -> String {
    let mut digits = Vec::new();
    loop {
        digits.push(b"0123456789abcdefghijklmnopqrstuvwxyz"[(number % 36) as usize]);
        number /= 36;
        if number == 0 { break; }
    }
    digits.iter().rev().map(|digit| char::from(*digit)).collect()
}

fn sync_directory(directory: Option<&Path>) -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(directory) = directory { return File::open(directory)?.sync_all(); }
    #[cfg(not(unix))]
    let _ = directory;
    Ok(())
}

impl StateStore for EncryptedFileStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>, StoreError> {
        self.read().map_err(|failure| StoreError::new(failure.code()))
    }

    fn save(&mut self, bytes: &[u8]) -> Result<(), StoreError> {
        self.write(bytes).map_err(|failure| StoreError::new(failure.code()))
    }

    fn clear(&mut self) -> Result<(), StoreError> {
        self.erase().map_err(|failure| StoreError::new(failure.code()))
    }
}

impl std::fmt::Debug for EncryptedFileStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EncryptedFileStore").field("key", &"[REDACTED]").finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ACCOUNT: &str = "100000000000001";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("messengpui-e2ee-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn store(dir: &Path, key: u8) -> EncryptedFileStore { EncryptedFileStore::new(dir, ACCOUNT, &[key; KEY_BYTES]).unwrap() }

    #[test]
    fn round_trips_and_keeps_plaintext_off_disk() {
        let dir = scratch("round-trip");
        let mut first = store(&dir, 7);
        assert!(first.load().unwrap().is_none());
        first.save(b"synthetic device state").unwrap();
        // A reopened handle with the same key reads it back.
        assert_eq!(&**store(&dir, 7).load().unwrap().unwrap(), b"synthetic device state");
        let raw = fs::read(first.path()).unwrap();
        assert_eq!(&raw[..4], MAGIC);
        assert_eq!(raw[4], VERSION);
        assert!(!raw.windows(9).any(|w| w == b"synthetic"));
        assert_eq!(raw.len(), HEADER_BYTES + "synthetic device state".len() + TAG_BYTES);
        // Each save uses a fresh nonce.
        first.save(b"synthetic device state").unwrap();
        assert_ne!(raw, fs::read(first.path()).unwrap());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(first.path()).unwrap().permissions().mode() & 0o777, 0o600);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_wrong_key_is_an_error_and_never_an_empty_state() {
        let dir = scratch("wrong-key");
        store(&dir, 1).write(b"synthetic").unwrap();
        assert_eq!(store(&dir, 2).read().unwrap_err(), StoreFailure::AuthenticationFailed);
        let mut other = store(&dir, 2);
        assert_eq!(other.load().unwrap_err().reason, "state_wrong_key");
        // The failed read changed nothing, and the file still opens with the right key.
        assert_eq!(&**store(&dir, 1).read().unwrap().unwrap(), b"synthetic");
        // Saving with the wrong key is possible by design (it replaces the file), so the caller
        // must never save after a failed load. The session code stops at the load error.
        let _ = other.clear();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corruption_is_typed() {
        let dir = scratch("corrupt");
        let handle = store(&dir, 3);
        handle.write(b"synthetic state").unwrap();
        let good = fs::read(handle.path()).unwrap();

        let mut flipped = good.clone();
        *flipped.last_mut().unwrap() ^= 1;
        fs::write(handle.path(), &flipped).unwrap();
        assert_eq!(handle.read().unwrap_err(), StoreFailure::AuthenticationFailed);

        let mut header_edit = good.clone();
        header_edit[6] ^= 1; // the nonce
        fs::write(handle.path(), &header_edit).unwrap();
        assert_eq!(handle.read().unwrap_err(), StoreFailure::AuthenticationFailed);

        fs::write(handle.path(), &good[..HEADER_BYTES + TAG_BYTES - 1]).unwrap();
        assert_eq!(handle.read().unwrap_err(), StoreFailure::Corrupt);
        fs::write(handle.path(), b"").unwrap();
        assert_eq!(handle.read().unwrap_err(), StoreFailure::Corrupt);

        let mut magic = good.clone();
        magic[0] = b'X';
        fs::write(handle.path(), &magic).unwrap();
        assert_eq!(handle.read().unwrap_err(), StoreFailure::Corrupt);

        let mut version = good.clone();
        version[4] = VERSION + 1;
        fs::write(handle.path(), &version).unwrap();
        assert_eq!(handle.read().unwrap_err(), StoreFailure::UnsupportedVersion);

        // A truncated tail past the header still fails authentication, not a silent reset.
        fs::write(handle.path(), &good[..good.len() - 1]).unwrap();
        assert_eq!(handle.read().unwrap_err(), StoreFailure::AuthenticationFailed);

        fs::write(handle.path(), &good).unwrap();
        assert_eq!(&**handle.read().unwrap().unwrap(), b"synthetic state");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_moved_to_another_account_does_not_open() {
        let dir = scratch("account");
        let mine = store(&dir, 4);
        mine.write(b"synthetic").unwrap();
        let other = EncryptedFileStore::new(&dir, "100000000000002", &[4; KEY_BYTES]).unwrap();
        fs::copy(mine.path(), other.path()).unwrap();
        assert_eq!(other.read().unwrap_err(), StoreFailure::AuthenticationFailed);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn replacement_is_atomic_and_leaves_no_temporary() {
        let dir = scratch("atomic");
        let mut handle = store(&dir, 5);
        handle.save(b"synthetic one").unwrap();
        // A crash before the rename leaves a stale temporary; the committed file is untouched
        // and the next save replaces the temporary.
        fs::write(handle.temporary(), b"half written").unwrap();
        assert_eq!(&**handle.load().unwrap().unwrap(), b"synthetic one");
        handle.save(b"synthetic two").unwrap();
        assert!(!handle.temporary().exists());
        assert_eq!(&**handle.load().unwrap().unwrap(), b"synthetic two");
        // A failed write (target directory is a file) reports the error and keeps the old state.
        let blocked = EncryptedFileStore { path: dir.join("missing-dir").join("state.bin"), ..handle.clone() };
        assert_eq!(blocked.write(b"synthetic").unwrap_err(), StoreFailure::Io);
        assert_eq!(&**handle.load().unwrap().unwrap(), b"synthetic two");
        let entries: Vec<_> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(entries.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_removes_state_and_is_repeatable() {
        let dir = scratch("clear");
        let mut handle = store(&dir, 6);
        handle.save(b"synthetic").unwrap();
        fs::write(handle.temporary(), b"leftover").unwrap();
        handle.clear().unwrap();
        handle.clear().unwrap();
        assert!(handle.load().unwrap().is_none());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_a_bad_key_length_and_a_bad_account_without_touching_disk() {
        let dir = scratch("input");
        assert_eq!(EncryptedFileStore::new(&dir, ACCOUNT, &[1; 31]).unwrap_err(), StoreFailure::BadInput);
        assert_eq!(EncryptedFileStore::new(&dir, ACCOUNT, &[1; 33]).unwrap_err(), StoreFailure::BadInput);
        for account in ["", "../etc", "10a", &"1".repeat(33)] {
            assert_eq!(EncryptedFileStore::new(&dir, account, &[1; KEY_BYTES]).unwrap_err(), StoreFailure::BadInput);
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        assert!(!format!("{:?}", store(&dir, 9)).contains("09"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_busy_thread_brings_nothing_back_after_sign_out() {
        let dir = scratch("closed");
        let busy = store(&dir, 1);
        let other = busy.clone();
        busy.write(b"synthetic").unwrap();
        other.close().unwrap();
        assert_eq!(busy.write(b"later"), Err(StoreFailure::Closed));
        assert_eq!(busy.media("m").write(b"later"), Err(StoreFailure::Closed));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 0);
        // The next login has a handle of its own.
        store(&dir, 1).write(b"synthetic").unwrap();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_opened_copy_of_a_message_goes_with_its_descriptor() {
        let dir = scratch("opened");
        // As `hashed("m/0")` of the desktop app and `home("m/0")` of the iPhone app name them.
        let hash = 0xcbf2_9ce4_8422_2325_u64;
        let hash = b"m/0".iter().fold(hash, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01b3));
        let mine = [format!("{hash:016x}"), base36(hash)];
        for name in mine.iter().map(String::as_str).chain(["another"]) {
            fs::create_dir_all(dir.join("media").join(name)).unwrap();
            fs::write(dir.join("media").join(name).join("photo.jpg"), b"synthetic").unwrap();
        }
        EncryptedFileStore::erase_media(&dir, ACCOUNT, "m").unwrap();
        for name in &mine { assert!(!dir.join("media").join(name).exists()); }
        assert!(dir.join("media/another/photo.jpg").exists());
        assert_eq!((base36(0), base36(35), base36(36), base36(u64::MAX)), ("0".into(), "z".into(), "10".into(), "3w5e11264sgsf".into()));
        let _ = fs::remove_dir_all(&dir);
    }
}
