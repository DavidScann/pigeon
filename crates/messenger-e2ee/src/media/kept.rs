//! Pictures and short clips kept on disk once fetched, so that scrolling back, opening a chat again or
//! starting the app asks nobody for them.
//!
//! No file here can be read by itself. What came sealed is kept as it came, and its key stands only in
//! the message's descriptor. What came open is sealed with a key made from its address, which stands only
//! in the saved message. An unsent, removed or expired message loses both, and its file means nothing.
//! Names are hashes. The folder is the system's cache folder, which the system may empty at any time.
use super::{Descriptor, MAX_BYTES, open, seal};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::SystemTime,
};

/// Everything kept, and the largest single file.
const MOST: u64 = 64 * 1024 * 1024;
pub(super) const LARGEST: usize = 3 * 1024 * 1024;
const PLAIN_KEYS: &str = "messengpui kept picture";

struct Folder {
    dir: PathBuf,
    most: u64,
    /// Written since the folder was last counted. `None` before the first count.
    added: Option<u64>,
}

static FOLDER: Mutex<Option<Folder>> = Mutex::new(None);

fn folder() -> std::sync::MutexGuard<'static, Option<Folder>> {
    FOLDER.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps files in `dir` from now on.
pub fn keep_in(dir: &Path) {
    let mut now = folder();
    if now.as_ref().is_none_or(|f| f.dir != dir) {
        *now = Some(Folder { dir: dir.to_owned(), most: MOST, added: None });
    }
}

/// Erases every kept file and keeps no more until [`keep_in`] is called again.
pub fn forget() {
    let mut now = folder();
    if let Some(old) = now.take() {
        let _ = fs::remove_dir_all(old.dir);
    }
}

fn place(name: &[u8]) -> Option<PathBuf> {
    let name: String = Sha256::digest(name).iter().map(|b| format!("{b:02x}")).collect();
    Some(folder().as_ref()?.dir.join(name))
}

fn read(name: &[u8]) -> Option<Vec<u8>> {
    let path = place(name)?;
    let file = fs::File::open(&path).ok()?;
    if file.metadata().ok()?.len() > LARGEST as u64 + 26 {
        return None;
    }
    // The one looked at longest ago goes first.
    let _ = file.set_modified(SystemTime::now());
    fs::read(&path).ok()
}

/// Whether a sealed file of this length is kept, its padding and tag included.
pub(super) fn fits(len: usize) -> bool {
    (1..=LARGEST + 26).contains(&len)
}

fn write(name: &[u8], data: &[u8]) {
    if !fits(data.len()) {
        return;
    }
    let Some(path) = place(name) else { return };
    let Some(dir) = path.parent() else { return };
    let part = dir.join(format!("{:016x}.part", rand::random::<u64>()));
    // Written whole before it has its name, so that half of one is never read.
    if fs::create_dir_all(dir).is_err() || fs::write(&part, data).is_err() || fs::rename(&part, &path).is_err() {
        let _ = fs::remove_file(&part);
        return;
    }
    let mut now = folder();
    let Some(folder) = now.as_mut().filter(|f| f.dir == dir) else {
        // Signed out meanwhile.
        drop(now);
        let _ = fs::remove_file(&path);
        return;
    };
    let added = folder.added.map(|n| n + data.len() as u64);
    if added.is_none_or(|n| n > folder.most / 8) {
        trim(&folder.dir, folder.most);
        folder.added = Some(0);
    } else {
        folder.added = added;
    }
}

fn trim(dir: &Path, most: u64) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut files: Vec<_> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let about = entry.metadata().ok()?;
            Some((about.modified().ok()?, about.len(), entry.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= most {
        return;
    }
    files.sort();
    for (_, size, path) in files {
        if total <= most / 4 * 3 {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

/// What a descriptor names, if it was kept and still is what the descriptor says.
pub(super) fn sealed(info: &str, d: &Descriptor<'_>) -> Option<Vec<u8>> {
    open(info, d, read(d.encrypted_hash)?, MAX_BYTES)
}

/// Only for bytes that [`open`] has accepted.
pub(super) fn keep_sealed(d: &Descriptor<'_>, data: &[u8]) {
    write(d.encrypted_hash, data);
}

/// What was just uploaded, by the hash its descriptor will state.
pub(super) fn keep_own(encrypted_hash: &[u8], data: &[u8]) {
    write(encrypted_hash, data);
}

/// An address without what changes each time it is given out: the signature and its end.
fn lasting(url: &reqwest::Url) -> Vec<u8> {
    let mut out = url.path().as_bytes().to_vec();
    if let Some((_, form)) = url.query_pairs().find(|(name, _)| name == "stp") {
        out.push(b'?');
        out.extend_from_slice(form.as_bytes());
    }
    out
}

/// A piece of a file goes under the file's name, how large its pieces are and its own number.
fn part_of(url: &reqwest::Url, index: u32, size: usize) -> Vec<u8> {
    let mut key = lasting(url);
    key.extend_from_slice(format!("#{size}#{index}").as_bytes());
    key
}

/// A piece of what came sealed goes under the file's own key, which stands only in the descriptor.
fn own_part(key: &[u8], index: u32) -> Vec<u8> { [key, format!("#{index}").as_bytes()].concat() }

pub(super) fn own_piece(key: &[u8], index: u32) -> Option<Vec<u8>> { opened(own_part(key, index)) }

/// Only for what was found to be as it was sent.
pub(super) fn keep_own_piece(key: &[u8], index: u32, data: &[u8]) { close(own_part(key, index), data) }

pub(super) fn plain(url: &reqwest::Url) -> Option<Vec<u8>> { opened(lasting(url)) }

pub(super) fn piece(url: &reqwest::Url, index: u32, size: usize) -> Option<Vec<u8>> { opened(part_of(url, index, size)) }

fn opened(key: Vec<u8>) -> Option<Vec<u8>> {
    let data = read(&key)?;
    let (hash, body) = data.split_at_checked(32)?;
    let encrypted_hash = Sha256::digest(body);
    open(PLAIN_KEYS, &Descriptor { key: &key, hash, encrypted_hash: &encrypted_hash, path: "" }, body.to_vec(), MAX_BYTES)
}

pub(super) fn keep_plain(url: &reqwest::Url, data: &[u8]) { close(lasting(url), data) }

pub(super) fn keep_piece(url: &reqwest::Url, index: u32, size: usize, data: &[u8]) {
    close(part_of(url, index, size), data)
}

fn close(key: Vec<u8>, data: &[u8]) {
    if data.len() > LARGEST - 64 {
        return;
    }
    // A short path would not be a secret.
    if key.len() < 24 {
        return;
    }
    if let Some(body) = seal(PLAIN_KEYS, &key, data) {
        write(&key, &[&Sha256::digest(data)[..], &body].concat());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The folder is one for the process, so its tests are one.
    #[test]
    fn kept_files_are_sealed_bounded_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("messengpui-kept-{:016x}", rand::random::<u64>()));
        let url = |rest: &str| reqwest::Url::parse(&format!("https://scontent.xx.fbcdn.net/v/t1.15752-9/synthetic_file_n.jpg?{rest}")).unwrap();
        keep_plain(&url("stp=a&oh=1"), b"synthetic picture");
        assert_eq!(plain(&url("stp=a&oh=1")), None, "nowhere to keep it");

        keep_in(&dir);
        keep_plain(&url("stp=a&oh=1"), b"synthetic picture");
        assert_eq!(plain(&url("stp=a&oh=2&oe=3")).as_deref(), Some(&b"synthetic picture"[..]), "a new signature");
        assert_eq!(plain(&url("stp=b&oh=1")), None, "another size is another picture");
        keep_piece(&url("oh=1"), 1, 9, b"synthetic piece");
        assert_eq!(piece(&url("oh=2"), 1, 9).as_deref(), Some(&b"synthetic piece"[..]));
        assert!(piece(&url("oh=2"), 2, 9).is_none() && piece(&url("oh=2"), 1, 8).is_none() && plain(&url("oh=2")).is_none(), "a piece is only itself");
        for entry in fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let data = fs::read(&path).unwrap();
            assert!(!data.windows(9).any(|w| w == b"synthetic"), "not readable by itself");
            assert!(!path.to_string_lossy().contains("synthetic_file"));
            fs::write(&path, &data[..data.len() - 1]).unwrap();
        }
        assert_eq!(plain(&url("stp=a&oh=1")), None, "a damaged one is no picture");

        let key = [7; 32];
        let body = seal("WhatsApp Image Keys", &key, b"sealed picture").unwrap();
        let (hash, encrypted_hash) = (Sha256::digest(b"sealed picture"), Sha256::digest(&body));
        let d = Descriptor { key: &key, hash: &hash, encrypted_hash: &encrypted_hash, path: "/a" };
        keep_sealed(&d, &body);
        assert_eq!(sealed("WhatsApp Image Keys", &d).as_deref(), Some(&b"sealed picture"[..]));
        let other = Descriptor { key: &[8; 32], ..d };
        assert_eq!(sealed("WhatsApp Image Keys", &other), None, "the name of the file does not open it");

        // The largest cacheable file and the next padded block must both open.
        for size in [LARGEST, LARGEST + 16, MAX_BYTES] {
            let plain = vec![7; size];
            let info = "WhatsApp Image Keys";
            let data = seal(info, &key, &plain).unwrap();
            let hash = Sha256::digest(&plain);
            let encrypted_hash = Sha256::digest(&data);
            let file = Descriptor { key: &key, hash: &hash, encrypted_hash: &encrypted_hash, path: "/b" };
            let (opened, extra) = crate::peak::measure(|| super::super::open_and_keep(info, &file, data));
            assert!(opened.as_ref() == Some(&plain));
            assert_eq!(read(&encrypted_hash).is_some(), size == LARGEST);
            if size > LARGEST { assert!(extra < 64 * 1024, "unexpected extra allocation of {extra} bytes"); }
        }

        folder().as_mut().unwrap().most = 40_000;
        for n in 0..20 {
            write(&[n], &[1; 5_000]);
        }
        let total: u64 = fs::read_dir(&dir).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum();
        assert!(total <= 50_000, "bounded: {total}");
        assert!(read(&[19]).is_some(), "the newest stays");
        write(&[99], &vec![1; LARGEST + 27]);
        assert!(read(&[99]).is_none(), "a large one is not kept");

        forget();
        assert!(!dir.exists());
        write(&[1], &[1; 10]);
        assert!(!dir.exists(), "nothing after signing out");
    }
}
