//! New addresses for files of plain chats. The one a file came with is good for a day or so, and after that
//! the file is refused although it is still there. The site is then asked for one of today, by the file's ID
//! (see [`file_address`]), and that is saved in place of the old one.

use super::{attachments::Link, *};
use messenger_core::sqlite::inbox::MessageKind;
use messenger_protocol::web_session::file_address::{self, FileKind};

/// A file the site gave nothing newer for is asked about again only after this. Implementation choice.
const REST: Duration = Duration::from_secs(10 * 60);
const MAX_RESTING: usize = 500;
/// An address about to end is not worth starting on.
const MARGIN: u64 = 60;

/// Gives where a page of the site sends its reader on to.
type Ask = dyn Fn(&str) -> Option<String> + Send + Sync;

#[derive(Default)]
pub(crate) struct Renewals {
    ask: OnceLock<Box<Ask>>,
    resting: Mutex<HashMap<String, Instant>>,
}

impl Renewals {
    pub(super) fn open(&self, ask: Box<Ask>) { let _ = self.ask.set(ask); }
}

/// Whether the host refused the address itself, rather than failing.
pub(super) fn refused() -> bool { matches!(messenger_e2ee::media::last_status(), 403 | 404 | 410) }

/// Whether the address says that its time is over: its `oe`, in seconds, is written in hex.
pub(super) fn over(address: &str, now: u64) -> bool {
    address.split_once('?').and_then(|(_, rest)| rest.split('&').find_map(|part| part.strip_prefix("oe=")))
        .and_then(|at| u64::from_str_radix(at, 16).ok()).is_some_and(|at| at < now.saturating_add(MARGIN))
}

/// What to ask the site for, one after the other, for a file as it is or for the still of it. A GIF looks like
/// a video here, so an older saved one is asked for as both.
fn pages(link: &Link, kind: MessageKind, still: bool) -> Vec<String> {
    if let Some(page) = link.fallback.as_ref().filter(|_| !still) {
        return vec![page.clone()];
    }
    let kinds: &[FileKind] = match kind {
        MessageKind::Image => &[FileKind::Photo],
        MessageKind::Video => &[FileKind::Video, FileKind::Moving],
        _ => &[],
    };
    let Some(id) = link.attachment_id.as_deref() else { return Vec::new() };
    kinds.iter().filter_map(|kind| file_address::page(id, *kind, still)).collect()
}

fn usual(id: &str, kind: MessageKind) -> Option<String> {
    let kind = match kind {
        MessageKind::Image => FileKind::Photo,
        MessageKind::Video => FileKind::Video,
        _ => return None,
    };
    file_address::page(id, kind, false)
}

/// The page a row named for its file, when that has to be kept: not one [`usual`] gives as well.
pub(super) fn kept_page(said: Option<&str>, id: Option<&str>, kind: MessageKind) -> Option<String> {
    said.filter(|said| file_address::valid(said) && id.and_then(|id| usual(id, kind)).as_deref() != Some(*said))
        .map(str::to_owned)
}

impl Shared {
    /// An address of today for this part of a message, saved in place of the one it has. Blocks a media worker.
    pub(super) fn renew_plain(&self, thread: &str, id: &str, link: &Link, kind: MessageKind, still: bool) -> Option<String> {
        let pages = pages(link, kind, still);
        let first = pages.first()?.clone();
        {
            let mut resting = lock(&self.renewals.resting);
            resting.retain(|_, since| since.elapsed() < REST);
            if !self.live() || resting.contains_key(&first) || resting.len() >= MAX_RESTING {
                return None;
            }
        }
        let fresh = self.renewals.ask.get().and_then(|ask| pages.iter()
            .find_map(|page| ask(page).filter(|address| messenger_e2ee::media::avatar_url(address).is_some())));
        match &fresh {
            Some(address) => lock(&self.pictures).attachments.renew(thread, id, link.token, address, still),
            None => { lock(&self.renewals.resting).insert(first, Instant::now()); }
        }
        fresh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_says_when_it_is_over() {
        let address = "https://a.fbcdn.net/v.mp4?_nc_cat=1&oe=64&oh=1";
        assert!(over(address, 100) && over(address, 41) && !over(address, 40));
        assert!(!over("https://a.fbcdn.net/v.mp4", 100) && !over("https://a.fbcdn.net/v.mp4?oe=zz", 100));
    }

    #[test]
    fn only_an_unusual_page_is_kept() {
        let video = file_address::page("7", FileKind::Video, false).unwrap();
        assert_eq!(kept_page(Some(&video), Some("7"), MessageKind::Video), None);
        assert_eq!(kept_page(Some(&video), Some("7"), MessageKind::Audio), Some(video));
        assert_eq!(kept_page(Some("/logout.php"), Some("7"), MessageKind::Audio), None);
    }
}
