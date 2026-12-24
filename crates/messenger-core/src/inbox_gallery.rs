//! One chat's shared media, files and links, read from what is saved on this device. No schema of its own:
//! each page walks the existing thread/time index newest first, so nothing is written and nothing can fall out
//! of step with edits, unsends or removals.
//!
//! One call looks at a bounded number of messages and then hands back a cursor, so a chat with few attachments
//! among very many messages never holds the read lock for long. Such a page can be short, or empty, and
//! still continue. Bodies are cut to a bounded length and never logged.

use super::{InboxReader, MessageKind, StorageError, cards, error, read_progress, state, threads_schema, valid_id};
use rusqlite::{OptionalExtension, Row, params};
use std::{collections::HashMap, path::Path};

/// Most rows in one page.
pub const GALLERY_PAGE_MAX: usize = 100;
/// Most messages one page call looks at.
const SCAN_LIMIT: usize = 4_000;
/// Most messages re-read by one call of [`InboxReader::gallery_current`].
pub const GALLERY_CHECK_MAX: usize = 200;
const MAX_CURSOR_BYTES: usize = 4_096;
/// Characters of a body kept for a name or a caption, and for finding links.
const NAME_CHARS: i64 = 512;
const LINK_CHARS: i64 = 8_192;

/// Which list of the screen. The codes are what Java passes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum GalleryTab {
    /// Photos, videos and GIFs.
    Media,
    /// Documents, audio and voice notes.
    Files,
    /// Messages that hold a web address, captions included.
    Links,
}

impl GalleryTab {
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(Self::Media),
            1 => Some(Self::Files),
            2 => Some(Self::Links),
            _ => None,
        }
    }

    fn holds(self, kind: MessageKind, body: &str) -> bool {
        match self {
            Self::Media => matches!(kind, MessageKind::Image | MessageKind::Video | MessageKind::Gif),
            Self::Files => matches!(kind, MessageKind::Voice | MessageKind::Audio | MessageKind::Document),
            // A document's saved text is usually its file name, such as `notes.zip`.
            Self::Links => has_web_address(body) && (kind != MessageKind::Document || body.contains("://")),
        }
    }
}

/// Whether text may hold a web address: an `http` link, or a bare name with a dot such as `example.org`.
/// It only picks candidates. The screen applies the same link rules as chat text to them.
pub fn has_web_address(text: &str) -> bool {
    text.split(char::is_whitespace).any(|word| {
        let lower = word.to_ascii_lowercase();
        if lower.contains("http://") || lower.contains("https://") {
            return true;
        }
        // Mail addresses and other schemes are not web addresses.
        if lower.contains('@') || lower.contains("://") {
            return false;
        }
        let host = lower.split(['/', '?', '#']).next().unwrap_or("");
        let host = host.trim_matches(|c: char| !c.is_alphanumeric());
        let host = host.split(':').next().unwrap_or("");
        let mut labels = host.rsplit('.');
        let last = labels.next().unwrap_or("");
        last.chars().count() >= 2
            && last.chars().all(char::is_alphabetic)
            && labels.next().is_some_and(|label| label.chars().next_back().is_some_and(char::is_alphanumeric))
    })
}

/// A message listed on the screen.
#[derive(Clone, PartialEq, Eq)]
pub struct GalleryItem {
    pub id: String,
    pub sender_id: String,
    /// Caption, document name or message text, cut to a bounded length.
    pub body: String,
    pub timestamp_ms: u64,
    pub kind: MessageKind,
}

impl std::fmt::Debug for GalleryItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GalleryItem").field("kind", &self.kind).finish_non_exhaustive()
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct GalleryPage {
    /// Newest first, ties broken by descending ID.
    pub items: Vec<GalleryItem>,
    /// Present while older messages are left to look at.
    pub next_cursor: Option<String>,
    /// An encrypted document keeps its file name as its text; a plain one keeps a caption.
    pub encrypted: bool,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Cursor(String, String, GalleryTab, i64, String);

// Both statements are pinned by the query plan test. The ordered thread index serves the walk.
const PAGE: &str = "SELECT m.id,m.sender_id,m.timestamp_ms,coalesce(s.kind,0),coalesce(s.unsent,0),substr(m.body,1,?4)
    FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
    WHERE m.thread_id=?1 AND (m.timestamp_ms,m.id)<(?2,?3)
    ORDER BY m.timestamp_ms DESC,m.id DESC";
const ONE: &str = "SELECT m.id,m.sender_id,m.timestamp_ms,coalesce(s.kind,0),coalesce(s.unsent,0),substr(m.body,1,?3)
    FROM inbox_messages m LEFT JOIN inbox_message_state s ON s.message_id=m.id
    WHERE m.id=?2 AND m.thread_id=?1";

fn body_chars(tab: GalleryTab) -> i64 {
    if tab == GalleryTab::Links { LINK_CHARS } else { NAME_CHARS }
}

/// The addresses of a chat's cards, for the links tab only, read once per call.
fn card_links(
    tx: &rusqlite::Transaction<'_>,
    thread: &str,
    tab: GalleryTab,
) -> Result<HashMap<String, String>, StorageError> {
    let mut found = HashMap::new();
    if tab != GalleryTab::Links || !cards::available(tx)? {
        return Ok(found);
    }
    let mut statement = tx.prepare(
        "SELECT c.message_id,c.url FROM inbox_cards c JOIN inbox_messages m ON m.id=c.message_id
         WHERE m.thread_id=?1 AND c.url<>''",
    )?;
    let mut rows = statement.query([thread])?;
    while let Some(row) = rows.next()? {
        found.insert(row.get(0)?, row.get(1)?);
    }
    Ok(found)
}

/// The row, when it belongs on this tab and was not unsent. A removed message has no row at all.
/// A card's address counts as part of the text on the links tab.
fn item(row: &Row<'_>, tab: GalleryTab, links: &HashMap<String, String>) -> Result<Option<GalleryItem>, StorageError> {
    if row.get::<_, bool>(4)? {
        return Ok(None);
    }
    let kind = MessageKind::from_code(row.get(3)?).unwrap_or(MessageKind::Other);
    let id: String = row.get(0)?;
    let mut body: String = row.get(5)?;
    if let Some(url) = links.get(&id).filter(|url| !cards::holds(&body, url)) {
        if !body.is_empty() {
            body.push('\n');
        }
        body.push_str(url);
    }
    if !tab.holds(kind, &body) {
        return Ok(None);
    }
    Ok(Some(GalleryItem {
        id,
        sender_id: row.get(1)?,
        body,
        timestamp_ms: row.get::<_, i64>(2)?.max(0) as u64,
        kind,
    }))
}

/// None for a store that has not been migrated: it has no attachments or unsends to tell apart.
fn route(tx: &rusqlite::Transaction<'_>, account: &str, thread: &str) -> Result<Option<bool>, StorageError> {
    read_progress(tx, account)?;
    if !state::available(tx)? || threads_schema(tx)?.is_none() {
        return Ok(None);
    }
    let encrypted: Option<bool> = tx
        .query_row("SELECT encrypted FROM inbox_threads WHERE thread_id=?1", [thread], |r| r.get(0))
        .optional()?;
    Ok(Some(encrypted.unwrap_or(false)))
}

impl InboxReader {
    /// One page of a chat's `tab`, continuing from `cursor`. A cursor belongs to its account, chat and tab.
    /// It is a position in time order, so it stays good when the message it names is removed.
    pub fn gallery(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        tab: GalleryTab,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<GalleryPage, StorageError> {
        valid_id(thread)?;
        if !(1..=GALLERY_PAGE_MAX).contains(&limit) {
            return Err(error("input_invalid", "Invalid gallery page size"));
        }
        let invalid = || error("input_invalid", "Invalid gallery cursor");
        let before = match cursor {
            None => (i64::MAX, String::new()),
            Some(token) => {
                if token.len() > MAX_CURSOR_BYTES {
                    return Err(invalid());
                }
                let Cursor(owner, chat, saved, time, id) = serde_json::from_str(token).map_err(|_| invalid())?;
                if owner != account || chat != thread || saved != tab || time < 0 {
                    return Err(invalid());
                }
                valid_id(&id)?;
                (time, id)
            }
        };
        self.read_checked(path, account, |tx| {
            let Some(encrypted) = route(tx, account, thread)? else {
                return Ok(GalleryPage::default());
            };
            let mut page = GalleryPage { encrypted, ..GalleryPage::default() };
            let links = card_links(tx, thread, tab)?;
            let mut statement = tx.prepare(PAGE)?;
            let mut rows = statement.query(params![thread, before.0, before.1, body_chars(tab)])?;
            let mut looked = 0;
            // The position of the last message this page has dealt with.
            let mut last: Option<(i64, String)> = None;
            while let Some(row) = rows.next()? {
                let found = item(row, tab, &links)?;
                // Another match proves a full page has a successor, without repeating or skipping it.
                if looked == SCAN_LIMIT || found.is_some() && page.items.len() == limit {
                    let (time, id) = last.take().ok_or_else(invalid)?;
                    page.next_cursor = Some(
                        serde_json::to_string(&Cursor(account.to_owned(), thread.to_owned(), tab, time, id))
                            .map_err(|_| error("storage_corrupt", "Invalid gallery boundary"))?,
                    );
                    break;
                }
                looked += 1;
                last = Some((row.get(2)?, row.get(0)?));
                page.items.extend(found);
            }
            Ok(page)
        })
    }

    /// Which of the listed messages still belong on the tab, as they are now. An unsent or removed one is
    /// left out, as is a link that an edit took away.
    pub fn gallery_current(
        &mut self,
        path: &Path,
        account: &str,
        thread: &str,
        tab: GalleryTab,
        ids: &[String],
    ) -> Result<GalleryPage, StorageError> {
        valid_id(thread)?;
        if ids.len() > GALLERY_CHECK_MAX {
            return Err(error("input_invalid", "Too many gallery messages"));
        }
        for id in ids {
            valid_id(id)?;
        }
        self.read_checked(path, account, |tx| {
            let Some(encrypted) = route(tx, account, thread)? else {
                return Ok(GalleryPage::default());
            };
            let links = card_links(tx, thread, tab)?;
            let mut statement = tx.prepare(ONE)?;
            let mut kept = GalleryPage { encrypted, ..GalleryPage::default() };
            for id in ids {
                let mut rows = statement.query(params![thread, id, body_chars(tab)])?;
                if let Some(row) = rows.next()? {
                    kept.items.extend(item(row, tab, &links)?);
                }
            }
            Ok(kept)
        })
    }
}

#[cfg(test)]
#[path = "inbox_gallery_tests.rs"]
mod tests;
