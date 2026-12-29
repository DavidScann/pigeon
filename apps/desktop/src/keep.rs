//! What only this computer knows about the chats and the window: drafts, mutes, choices. One file beside
//! the inbox, replaced whole.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Saved {
    pub drafts: BTreeMap<String, String>,
    /// Until when, as Unix milliseconds; -1 until turned off.
    pub muted: BTreeMap<String, i64>,
    /// How chats look on this computer only.
    pub looks: BTreeMap<String, crate::look::Own>,
    /// Short chats of which every message is here.
    pub whole: BTreeSet<String>,
    /// Newest first.
    pub emoji: Vec<String>,
    /// Messages up to here were told of, or were there before there was anything to tell.
    pub told: Option<(i64, String)>,
    /// Nothing follows the system.
    pub dark: Option<bool>,
    pub notices: bool,
    /// Whether a notice shows who wrote and what.
    pub previews: bool,
    /// Others see when this account read, and types.
    pub receipts: bool,
    pub active: bool,
    /// The chat list is folded to its pictures.
    pub folded: bool,
    pub details: bool,
    /// Goes on without its window, so that messages are still told of.
    pub stays: bool,
    /// Notes and stories stand over the chats.
    pub stories: bool,
    /// The PIN of the older encrypted messages was asked for once.
    pub asked: bool,
    /// An emoticon such as ":)" becomes an emoji as it is typed.
    pub emoticons: bool,
    /// Nothing moves by itself.
    pub still: bool,
    /// How large everything is, in percent.
    pub zoom: u32,
    /// How loud videos are, in percent.
    pub volume: u32,
    /// The speaker, the microphone and the camera, and how loud they are.
    pub gear: crate::devices::Gear,
    /// How wide the chat list and the chat's information were dragged.
    pub list: Option<f32>,
    pub side: Option<f32>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            drafts: BTreeMap::new(), muted: BTreeMap::new(), looks: BTreeMap::new(), whole: BTreeSet::new(), emoji: Vec::new(), told: None, dark: None, notices: true, previews: true,
            receipts: true, active: true, folded: false, details: false, stays: false, stories: true, asked: false, emoticons: true, still: false, zoom: 100, volume: 100, gear: crate::devices::Gear::default(), list: None, side: None,
        }
    }
}

impl Saved {
    /// What another account on this computer was set to and is of the computer: how the window looks, sounds and stays.
    pub fn take_ways(&mut self, other: Self) {
        (self.dark, self.still, self.zoom, self.volume, self.gear) = (other.dark, other.still, other.zoom, other.volume, other.gear);
        (self.folded, self.list, self.side, self.stays, self.emoticons) = (other.folded, other.list, other.side, other.stays, other.emoticons);
    }
}

#[derive(Default)]
pub struct Keep {
    pub saved: Saved,
    file: Option<PathBuf>,
    /// The account was not open on this computer before.
    new: bool,
    /// A draft is not in the file yet.
    left: std::cell::Cell<bool>,
}

impl Keep {
    pub fn open(folder: &Path) -> Self {
        let file = folder.join("keep.json");
        let saved = std::fs::read(&file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default();
        Self { saved, new: !file.exists(), file: Some(file), left: Default::default() }
    }

    pub fn is_new(&self) -> bool { self.new }

    pub fn change(&mut self, edit: impl FnOnce(&mut Saved)) {
        let before = self.saved.clone();
        edit(&mut self.saved);
        if before != self.saved { self.write(); }
    }

    pub fn write(&self) {
        self.left.set(false);
        let Some(file) = &self.file else { return };
        let next = file.with_extension("next");
        let _ = serde_json::to_vec(&self.saved).map_err(std::io::Error::from)
            .and_then(|bytes| std::fs::write(&next, bytes)).and_then(|()| std::fs::rename(&next, file));
    }

    pub fn muted(&self, thread: &str, now_ms: i64) -> bool { self.saved.muted.get(thread).is_some_and(|until| *until < 0 || *until > now_ms) }

    /// Writes what was left for later.
    pub fn finish(&self) { if self.left.get() { self.write(); } }

    /// True when the file is to be written soon, once for many keys. A draft that is gone is gone at once: it was sent.
    pub fn draft(&mut self, thread: &str, text: &str) -> bool {
        if text.trim().is_empty() {
            if self.saved.drafts.remove(thread).is_some() { self.write(); }
            return false;
        }
        if self.saved.drafts.get(thread).is_some_and(|old| old == text) { return false; }
        self.saved.drafts.insert(thread.into(), text.into());
        !self.left.replace(true)
    }

    pub fn used_emoji(&mut self, emoji: &str) {
        self.change(|saved| {
            saved.emoji.retain(|one| one != emoji);
            saved.emoji.insert(0, emoji.into());
            saved.emoji.truncate(27);
        });
    }
}

/// Where the inbox of an account lies. Nobody else on this computer may look into it.
pub fn folder(account: &str) -> std::io::Result<PathBuf> {
    let folder = base()?.join(format!("account-{account}"));
    let mut maker = std::fs::DirBuilder::new();
    maker.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut maker, 0o700);
    for part in ["", "faces", "media", "outbox", "looks", "stories"] { maker.create(folder.join(part))?; }
    Ok(folder)
}

/// Whether an account was ever opened on this computer.
pub fn any() -> bool {
    base().and_then(std::fs::read_dir).is_ok_and(|mut found| found.any(|file| file.is_ok_and(|file| file.file_name().to_string_lossy().starts_with("account-"))))
}

pub fn base() -> std::io::Result<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from).ok_or(std::io::ErrorKind::NotFound);
    if cfg!(windows) {
        return Ok(std::env::var_os("LOCALAPPDATA").map(PathBuf::from).ok_or(std::io::ErrorKind::NotFound)?.join("Pigeon"));
    }
    if cfg!(target_os = "macos") { return Ok(home()?.join("Library/Application Support/Pigeon")); }
    match std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).filter(|path| path.is_absolute()) {
        Some(data) => Ok(data.join("pigeon")),
        None => Ok(home()?.join(".local/share/pigeon")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drafts_and_choices_are_there_again() {
        let folder = std::env::temp_dir().join(format!("pigeon-keep-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut keep = Keep::open(&folder);
        assert!(keep.is_new() && keep.saved.notices && keep.saved.drafts.is_empty());
        let written = || Keep::open(&folder).saved.drafts.get("1").cloned();
        assert!(keep.draft("1", "half"), "to be written soon");
        assert!(!keep.draft("1", "half a") && !keep.draft("1", "half a"), "with the one before");
        assert_eq!(written(), None);
        keep.finish();
        assert_eq!(written().as_deref(), Some("half a"));
        keep.draft("2", "x");
        keep.draft("2", "  ");
        assert!(!Keep::open(&folder).saved.drafts.contains_key("2"));
        keep.change(|saved| { saved.dark = Some(true); saved.muted.insert("1".into(), 50); saved.muted.insert("2".into(), -1); });
        let again = Keep::open(&folder);
        assert_eq!(again.saved, keep.saved);
        assert!(!again.is_new());
        let mut other = Saved::default();
        other.take_ways(again.saved.clone());
        assert!(other.dark == Some(true) && other.drafts.is_empty() && other.muted.is_empty(), "the look, and nothing of the chats");
        assert_eq!(again.saved.drafts.len(), 1);
        assert_eq!((again.muted("1", 49), again.muted("1", 50), again.muted("2", 99), again.muted("3", 0)), (true, false, true, false));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn a_new_folder_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let made = folder(&format!("test-{}", std::process::id())).unwrap();
        assert_eq!(std::fs::metadata(&made).unwrap().permissions().mode() & 0o777, 0o700);
        assert!(any());
        std::fs::remove_dir_all(made).unwrap();
    }
}
