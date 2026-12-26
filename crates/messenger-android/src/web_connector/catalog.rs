//! What the theme picker and the sticker panel list: themes, sticker search
//! matches, the tray's packs and a pack's stickers.
//!
//! **Unverified on a live account.** Every request here only reads, is made
//! because a person opened a picker, searched or asked for more, is made once
//! and is never repeated. It runs on the caller's thread, which must be a
//! worker. No picture address crosses into Java: a sticker is named by its ID,
//! and only an ID this session was given can be asked for or sent.
//!
//! The last theme list is kept in one file beside the inbox, so that the picker
//! opens at once and a chat's theme is drawn while offline.

use super::*;
use messenger_protocol::{
    connector::HttpResponse,
    lightspeed::ThemeRow,
    web_session::{
        GraphqlRequest, GraphqlSession,
        active_status,
        catalog::{self, Query, Sticker, Theme, ThemeColors},
        gif_search::{self, Gif, GifFile, GifKind},
    },
};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    io::Read,
    path::Path,
    sync::atomic::AtomicU32,
    time::{Duration, Instant},
};

/// Largest kept theme list.
const MAX_CACHE_BYTES: usize = 2 * 1024 * 1024;
/// Most sticker pictures remembered in one session; the oldest are let go.
const MAX_STICKERS_KNOWN: usize = 4_000;
/// Most GIFs remembered in one session; the oldest are let go.
const MAX_GIFS_KNOWN: usize = 600;
/// Most packs whose next page is remembered.
const MAX_PACKS_KNOWN: usize = 500;
/// The blocked list is asked for at most this often; a screen opened sooner is
/// given the answer of the last ask, or its failure.
const BLOCKED_EVERY: Duration = Duration::from_secs(60);
/// The account's own Active Status is read at most this often, bar the read after a change.
const ACTIVE_STATUS_EVERY: Duration = Duration::from_secs(60);

/// The session's way of asking: its page's fields and a client of its own.
/// One POST, once.
pub(super) type Post = dyn Fn(&GraphqlRequest) -> Option<HttpResponse> + Send + Sync;

pub(super) struct Reads {
    session: GraphqlSession,
    post: Box<Post>,
    counter: AtomicU32,
}

impl Reads {
    pub(super) fn new(session: GraphqlSession, post: Box<Post>) -> Self {
        Self {
            session,
            post,
            // Apart from the counts of other requests on this page load.
            counter: AtomicU32::new(1_000),
        }
    }
}

/// Where the lists a person is paging through stand.
#[derive(Default)]
pub(super) struct Memory {
    /// Of each sticker listed, where its still and its moving picture are; the second may be empty.
    pictures: HashMap<i64, (String, String)>,
    order: VecDeque<i64>,
    /// The tray's store and where its next page starts.
    tray: Option<(i64, String)>,
    packs: HashMap<i64, String>,
    /// The covers of the packs a tray listed. No address crosses into Java.
    covers: HashMap<i64, String>,
    /// When the blocked list was last asked for, and what that gave: an ID and a
    /// name for each person, or nothing when it failed. In memory only.
    blocked: Option<(Instant, Option<Vec<String>>)>,
    /// Why the last blocked list failed, as a kind; empty after a whole list.
    blocked_why: &'static str,
    /// When the account's own Active Status was last read, and what that gave: on or off, or nothing
    /// when it failed. In memory only.
    own_active: Option<(Instant, Option<bool>)>,
    /// The account's online policy as its settings page last named it. Sent back, as the web client
    /// does, when Active Status is turned on.
    own_policy: Option<String>,
    /// Whether its status on Messenger is apart from the one on Facebook, as that page said.
    own_apart: bool,
    /// A change of Active Status is on its way; no second one starts meanwhile.
    changing: bool,
    /// The GIFs a search listed, by the number Java was given for each; no link crosses into Java.
    gifs: HashMap<i64, Gif>,
    gif_order: VecDeque<i64>,
    next_gif: i64,
    /// Why the last GIF search failed, as a kind; empty after one that was read.
    gif_why: &'static str,
}

impl Memory {
    pub(super) fn learn(&mut self, stickers: &[Sticker]) -> Vec<String> {
        stickers
            .iter()
            .filter(|sticker| messenger_e2ee::media::avatar_url(&sticker.picture).is_some())
            .map(|sticker| {
                if self.pictures.insert(sticker.id, (sticker.picture.clone(), sticker.moving.clone())).is_none() {
                    self.order.push_back(sticker.id);
                }
                while self.order.len() > MAX_STICKERS_KNOWN {
                    if let Some(old) = self.order.pop_front() {
                        self.pictures.remove(&old);
                    }
                }
                format!("{}\t{}", sticker.id, sticker.label)
            })
            .collect()
    }
}

impl Memory {
    /// Remembers what can be shown and sent, and says it as a line each: a number, the size of the
    /// picture shown for it (0x0 when the answer named none), then the title.
    /// Links the GIF downloader would refuse are left out first.
    pub(super) fn learn_gifs(&mut self, found: Vec<Gif>) -> Vec<String> {
        let mut lines = Vec::new();
        for mut gif in found {
            gif.files.retain(|file| messenger_e2ee::media::gif_url(&file.url).is_some());
            let Some((width, height)) = gif.preview().map(|file| (file.width, file.height)) else {
                continue;
            };
            if gif.for_sending(true).is_none() {
                continue;
            }
            self.next_gif += 1;
            let token = self.next_gif;
            lines.push(format!("{token}\t{width}x{height}\t{}", gif.title));
            self.gifs.insert(token, gif);
            self.gif_order.push_back(token);
            while self.gif_order.len() > MAX_GIFS_KNOWN {
                if let Some(old) = self.gif_order.pop_front() {
                    self.gifs.remove(&old);
                }
            }
        }
        lines
    }
}

/// What a downloaded file is, by its own bytes and not by what was said of it.
pub(super) fn sniff(bytes: &[u8]) -> Option<GifKind> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some(GifKind::Gif)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(GifKind::Webp)
    } else if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        Some(GifKind::Mp4)
    } else {
        None
    }
}

/// One page of a list: whether there is more, then a line for each entry.
fn page(more: bool, lines: Vec<String>) -> Vec<String> {
    std::iter::once(String::from(if more { "1" } else { "0" }))
        .chain(lines)
        .collect()
}

fn numbers(colors: &[i32]) -> String {
    colors.iter().map(i32::to_string).collect::<Vec<_>>().join(",")
}

/// The six fields of one variant. A picture that the downloader would refuse
/// is left out.
fn variant(colors: &ThemeColors) -> String {
    let picture = messenger_e2ee::media::avatar_url(&colors.picture)
        .map_or("", |_| colors.picture.as_str());
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}",
        colors.fallback.unwrap_or(0),
        numbers(&colors.gradient),
        numbers(&colors.inbound),
        numbers(&colors.background),
        picture,
        numbers(&colors.parts),
    )
}

/// One theme as Java reads it: ID, name, then the light and the dark variant.
/// Names and addresses hold no tab or line break (the parser removes them).
fn line(theme: &Theme) -> String {
    format!(
        "{}\t{}\t{}\t{}",
        theme.id,
        theme.label,
        variant(&theme.light),
        variant(&theme.dark)
    )
}

/// The two files of themes kept: what the server lists, and those of chats that are in no list.
const LISTED: &str = "list";
const UNLISTED: &str = "worn";
/// Most themes kept that are in no list; the one read longest ago goes first.
const MAX_UNLISTED: usize = 64;
/// Most looks held of a session's sync: two for each theme.
const MAX_SYNCED_LOOKS: usize = 2 * MAX_UNLISTED;

fn cache_file(inbox: &Path, account: &str, which: &str) -> Option<PathBuf> {
    let digits = !account.is_empty() && account.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| inbox.parent().map(|dir| dir.join(format!("theme-{which}-{account}.tsv"))))?
}

fn line_id(line: &str) -> Option<i64> {
    line.split('\t').next()?.parse().ok().filter(|id| *id > 0)
}

fn keep(inbox: &Path, account: &str, which: &str, lines: &[String]) -> Option<()> {
    let file = cache_file(inbox, account, which)?;
    let mut text = String::new();
    for line in lines {
        if text.len() + line.len() >= MAX_CACHE_BYTES {
            break;
        }
        text.push_str(line);
        text.push('\n');
    }
    // Replaced whole, so that a reader never sees half of a list.
    let next = file.with_extension("tsv.next");
    std::fs::write(&next, text).ok()?;
    std::fs::rename(next, file).ok()
}

/// The kept theme list, or empty.
pub(super) fn cached(inbox: &Path, account: &str) -> Vec<String> {
    kept(inbox, account, LISTED)
}

/// The kept themes that chats wear and no list holds, or empty.
pub(super) fn cached_unlisted(inbox: &Path, account: &str) -> Vec<String> {
    kept(inbox, account, UNLISTED)
}

fn kept(inbox: &Path, account: &str, which: &str) -> Vec<String> {
    let mut text = String::new();
    cache_file(inbox, account, which)
        .and_then(|file| std::fs::File::open(file).ok())
        .and_then(|file| {
            file.take(MAX_CACHE_BYTES as u64)
                .read_to_string(&mut text)
                .ok()
        });
    text.lines().map(str::to_owned).collect()
}

/// The IDs of the themes the server listed for this account.
pub(super) fn listed_themes(inbox: &Path, account: &str) -> HashSet<i64> {
    cached(inbox, account)
        .iter()
        .filter_map(|line| line_id(line))
        .collect()
}

/// Themes made for one chat, as the sync brings them: a light and a dark look, and their gradients.
#[derive(Default)]
pub(super) struct SyncedThemes {
    looks: HashMap<i64, ThemeRow>,
    colors: HashMap<i64, BTreeMap<(i64, i64), i32>>,
    /// Finished lines by theme ID.
    made: HashMap<i64, String>,
}

impl SyncedThemes {
    /// Takes the rows in, and returns the lines that are new or changed.
    fn learn(&mut self, records: &[Record]) -> Vec<String> {
        let mut touched = std::collections::BTreeSet::new();
        for record in records {
            match record {
                Record::Theme(row) if self.looks.len() < MAX_SYNCED_LOOKS || self.looks.contains_key(&row.theme_id) => {
                    touched.insert(row.theme_id);
                    self.looks.insert(row.theme_id, row.clone());
                }
                Record::GradientColor(one) if self.colors.len() < MAX_SYNCED_LOOKS || self.colors.contains_key(&one.theme_id) => {
                    let known = self.colors.entry(one.theme_id).or_default();
                    if known.len() < 4 * catalog::MAX_STOPS || known.contains_key(&(one.kind, one.index)) {
                        known.insert((one.kind, one.index), one.color);
                        touched.insert(one.theme_id);
                    }
                }
                _ => {}
            }
        }
        let themes: std::collections::BTreeSet<i64> = touched
            .into_iter()
            .filter_map(|id| self.looks.get(&id).map(|row| row.normal_theme_id.unwrap_or(id)))
            .collect();
        let mut fresh = Vec::new();
        for id in themes {
            let Some(made) = self.theme(id).map(|theme| line(&theme)) else { continue };
            if self.made.get(&id) != Some(&made) {
                self.made.insert(id, made.clone());
                fresh.push(made);
            }
        }
        fresh
    }

    fn theme(&self, id: i64) -> Option<Theme> {
        let look = |dark: bool| {
            self.looks
                .values()
                .find(|row| row.dark == dark && row.normal_theme_id.unwrap_or(row.theme_id) == id)
        };
        let (light, dark) = (look(false), look(true));
        let light_colors = self.colors(light.or(dark)?);
        Some(Theme {
            id,
            label: catalog::plain_label(&light.or(dark)?.label),
            dark: dark.map_or_else(|| light_colors.clone(), |row| self.colors(row)),
            light: light_colors,
        })
    }

    fn colors(&self, row: &ThemeRow) -> ThemeColors {
        let stops = |kind: i64| -> Vec<i32> {
            self.colors
                .get(&row.theme_id)
                .into_iter()
                .flat_map(|all| all.range((kind, i64::MIN)..=(kind, i64::MAX)))
                .map(|(_, color)| color | 0xFF00_0000_u32 as i32)
                .take(catalog::MAX_STOPS)
                .collect()
        };
        let gradient = stops(0);
        ThemeColors {
            fallback: row
                .fallback_color
                .map(|raw| raw as i32 | 0xFF00_0000_u32 as i32)
                .or_else(|| gradient.first().copied()),
            gradient,
            inbound: stops(1),
            background: stops(2),
            picture: row.background_url.clone().filter(|url| !url.chars().any(|c| c.is_control() || c.is_whitespace())).unwrap_or_default(),
            parts: row.parts,
        }
    }
}

/// Puts these lines among the kept themes that no list holds, each theme once.
fn keep_unlisted(inbox: &Path, account: &str, made: &[String]) {
    let mut lines = cached_unlisted(inbox, account);
    lines.retain(|line| !made.iter().any(|new| line_id(new) == line_id(line)));
    lines.extend_from_slice(made);
    let over = lines.len().saturating_sub(MAX_UNLISTED);
    let _ = keep(inbox, account, UNLISTED, &lines[over..]);
}

impl Shared {
    /// Keeps the themes among these rows, and says whether one is new or changed. No request.
    pub(super) fn learn_themes(&self, records: &[Record]) -> bool {
        if !records.iter().any(|r| matches!(r, Record::Theme(_) | Record::GradientColor(_))) {
            return false;
        }
        let fresh = lock(&self.synced_themes).learn(records);
        if let (false, Some((inbox, account))) = (fresh.is_empty(), self.inbox.get()) {
            keep_unlisted(inbox, account, &fresh);
        }
        !fresh.is_empty()
    }

    /// One query, once. `None` when there is no session to ask through, the
    /// session ended, or the answer is not a plain success.
    pub(super) fn ask(&self, query: &Query) -> Option<Zeroizing<Vec<u8>>> {
        self.ask_why(query).ok()
    }

    /// As [`Self::ask`], with the kind of failure, for a log line.
    pub(super) fn ask_why(&self, query: &Query) -> Result<Zeroizing<Vec<u8>>, &'static str> {
        if self.stop.load(Ordering::Acquire) {
            return Err("stopped");
        }
        let reads = self.reads.get().ok_or("no session")?;
        let request = reads
            .session
            .request(reads.counter.fetch_add(1, Ordering::Relaxed), &query.operation())
            .map_err(|_| "request")?;
        let response = (reads.post)(&request).ok_or("transport")?;
        let body = Zeroizing::new(response.body);
        // A session that ended meanwhile keeps nothing of the answer.
        if self.stop.load(Ordering::Acquire) {
            return Err("stopped");
        }
        if response.final_url != request.url() {
            return Err("redirected");
        }
        match response.status {
            200 => Ok(body),
            300..=399 => Err("status 3xx"),
            400..=499 => Err("status 4xx"),
            500..=599 => Err("status 5xx"),
            _ => Err("status other"),
        }
    }

    /// The server's theme list, which is also kept. `None` keeps what was kept
    /// before.
    pub(super) fn fetch_themes(&self) -> Option<Vec<String>> {
        let (inbox, account) = self.inbox.get()?;
        let themes = catalog::parse_theme_list(&self.ask(&catalog::theme_list())?)?;
        let lines: Vec<String> = themes.iter().map(line).collect();
        let _ = keep(inbox, account, LISTED, &lines);
        Some(lines)
    }

    /// One theme by its ID, for a chat whose theme no list holds: the one the sync brought, else one
    /// request. It is kept apart from the list, so that the picker does not offer it.
    pub(super) fn fetch_theme(&self, id: i64) -> Option<String> {
        if id <= 0 {
            return None;
        }
        if let Some(made) = lock(&self.synced_themes).made.get(&id) {
            return Some(made.clone());
        }
        let (inbox, account) = self.inbox.get()?;
        let made = line(&catalog::parse_one_theme(&self.ask(&catalog::one_theme(id))?, id)?);
        keep_unlisted(inbox, account, std::slice::from_ref(&made));
        Some(made)
    }

    pub(super) fn search_stickers(&self, text: &str) -> Option<Vec<String>> {
        let found = catalog::parse_sticker_search(&self.ask(&catalog::sticker_search(text)?)?)?;
        Some(lock(&self.catalog).learn(&found))
    }

    /// The GIFs for some words, or the trending ones for none: a number, a size and a title
    /// each. A read,
    /// allowed whether or not sending is. Only a number this session was given can be asked for.
    pub(super) fn search_gifs(&self, text: &str) -> Option<Vec<String>> {
        let Some(query) = gif_search::gif_search(text) else {
            lock(&self.catalog).gif_why = "words refused";
            return None;
        };
        let mut why = "";
        let found = match self.ask_why(&query) {
            Ok(body) => gif_search::parse_gif_search(&body).or_else(|| {
                why = match catalog::answer_kind(&body) {
                    "data" => "no list in the answer",
                    other => other,
                };
                None
            }),
            Err(kind) => {
                why = kind;
                None
            }
        };
        // A session that ended meanwhile keeps nothing of the answer.
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let mut memory = lock(&self.catalog);
        memory.gif_why = why;
        Some(memory.learn_gifs(found?))
    }

    /// Why the last GIF search failed, as one kind and never a value; empty when it did not.
    pub(super) fn gif_why(&self) -> &'static str {
        lock(&self.catalog).gif_why
    }

    /// The moving picture to show for a listed GIF: its smallest file an image view plays.
    pub(super) fn gif_preview_file(&self, token: i64) -> Option<GifFile> {
        lock(&self.catalog).gifs.get(&token)?.preview().cloned()
    }

    /// The file to send for a listed GIF, and only while sending is allowed: an encrypted chat
    /// prefers a video that plays as a GIF, a plain one a GIF.
    pub(super) fn gif_send_file(&self, token: i64, prefer_video: bool) -> Option<GifFile> {
        if !self.sending_allowed() {
            return None;
        }
        lock(&self.catalog).gifs.get(&token)?.for_sending(prefer_video).cloned()
    }

    /// Worker only. One download, once, under the GIF host rules.
    pub(super) fn gif_preview(&self, token: i64) -> Option<Vec<u8>> {
        let file = self.gif_preview_file(token)?;
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let bytes = messenger_e2ee::media::gif_attachment(&file.url, gif_search::MAX_PREVIEW_BYTES as usize)?;
        sniff(&bytes).filter(|kind| kind.plays_as_picture())?;
        Some(bytes)
    }

    /// Worker only. One download, once, of the GIF's file for sending; nothing is asked while sending
    /// is off. The bytes are what they are named only if their own header says so.
    pub(super) fn gif_file(&self, token: i64, prefer_video: bool) -> Option<Vec<u8>> {
        let file = self.gif_send_file(token, prefer_video)?;
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let bytes = messenger_e2ee::media::gif_attachment(&file.url, gif_search::MAX_GIF_BYTES as usize)?;
        (sniff(&bytes)? == file.kind && file.kind.sendable()).then_some(bytes)
    }

    /// The first page of the tray's packs, or the one after the last given.
    pub(super) fn sticker_tray(&self, more: bool) -> Option<Vec<String>> {
        let found = if more {
            let Some((store, cursor)) = lock(&self.catalog).tray.clone() else {
                return Some(page(false, Vec::new()));
            };
            let mut found = catalog::parse_sticker_tray_page(
                &self.ask(&catalog::sticker_tray_page(store, &cursor))?,
            )?;
            found.store = store;
            // The same cursor again would list the same page for ever.
            found.next = found.next.filter(|next| *next != cursor);
            found
        } else {
            catalog::parse_sticker_tray(&self.ask(&catalog::sticker_tray())?)?
        };
        let next = found
            .next
            .filter(|_| found.store > 0)
            .map(|cursor| (found.store, cursor));
        let has_more = next.is_some();
        {
            let mut memory = lock(&self.catalog);
            memory.tray = next;
            for pack in &found.packs {
                if messenger_e2ee::media::avatar_url(&pack.cover).is_some()
                    && (memory.covers.len() < MAX_PACKS_KNOWN || memory.covers.contains_key(&pack.id))
                {
                    memory.covers.insert(pack.id, pack.cover.clone());
                }
            }
        }
        let lines = found
            .packs
            .iter()
            .map(|pack| format!("{}\t{}", pack.id, pack.name))
            .collect();
        Some(page(has_more, lines))
    }

    /// The first page of one pack's stickers, or the next one.
    pub(super) fn sticker_pack(&self, pack: i64, more: bool) -> Option<Vec<String>> {
        if pack <= 0 {
            return None;
        }
        let cursor = if more {
            let Some(cursor) = lock(&self.catalog).packs.get(&pack).cloned() else {
                return Some(page(false, Vec::new()));
            };
            Some(cursor)
        } else {
            None
        };
        let found = match &cursor {
            Some(cursor) => catalog::parse_sticker_pack_page(
                &self.ask(&catalog::sticker_pack_page(pack, cursor))?,
                pack,
            )?,
            None => catalog::parse_sticker_pack(&self.ask(&catalog::sticker_pack(pack))?, pack)?,
        };
        let mut memory = lock(&self.catalog);
        let next = found.next.filter(|next| Some(next) != cursor.as_ref());
        let has_more = match next {
            Some(next) if memory.packs.len() < MAX_PACKS_KNOWN || memory.packs.contains_key(&pack) => {
                memory.packs.insert(pack, next);
                true
            }
            _ => {
                memory.packs.remove(&pack);
                false
            }
        };
        let lines = memory.learn(&found.stickers);
        Some(page(has_more, lines))
    }

    /// The people the account blocked on Messenger, as an ID and a name (or
    /// empty) each; `None` when the list could not be read whole. Reads only.
    /// Asked for at most once in [`BLOCKED_EVERY`]: in between, the last answer,
    /// or its failure, is given again without a request.
    pub(super) fn fetch_blocked(&self) -> Option<Vec<String>> {
        self.fetch_blocked_at(Instant::now())
    }

    fn fetch_blocked_at(&self, now: Instant) -> Option<Vec<String>> {
        if self.stop.load(Ordering::Acquire) || self.reads.get().is_none() {
            return None;
        }
        if let Some((at, last)) = &lock(&self.catalog).blocked
            && now.saturating_duration_since(*at) < BLOCKED_EVERY
        {
            return last.clone();
        }
        #[cfg(all(feature = "shape-recorder", not(test)))]
        self.probe();
        let mut why = "";
        let found = catalog::collect_blocked(|query| match self.ask_why(query) {
            Ok(body) => {
                why = match catalog::answer_kind(&body) {
                    "data" => "no list in the answer",
                    other => other,
                };
                Some(body)
            }
            Err(kind) => {
                why = kind;
                None
            }
        })
        .map(|people| {
            people
                .into_iter()
                .flat_map(|person| [person.id, person.name])
                .collect::<Vec<String>>()
        });
        // A session that ended meanwhile keeps nothing of the answer.
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let mut memory = lock(&self.catalog);
        memory.blocked_why = if found.is_some() { "" } else { why };
        memory.blocked = Some((now, found.clone()));
        drop(memory);
        found
    }

    /// Recorder builds only: a few read-only queries of the web client, run when Blocked opens.
    /// `probe.txt` beside the inbox gets, per query, the failure kind or the answer's field
    /// names two levels deep and the first error's code and summary. No value is written.
    #[cfg(all(feature = "shape-recorder", not(test)))]
    fn probe(&self) {
        use serde_json::{Value, json};
        let Some((inbox, _)) = self.inbox.get() else { return };
        let gif = json!({"request": {"media_params": [{"animation_type": "PREVIEW", "type": ["GIF"]},
            {"animation_type": "FULL", "type": ["GIF"]}], "num": 40, "query": "cat", "query_type": "SEARCH",
            "result_types": ["ANIMATION"], "search_interface": "MESSENGER_INTERFACE"}});
        let queries = [
            ("28861422180223553", "MWPAnimatedImageFlyoutRootGiphyProxyResultsQuery", gif),
            ("29103741732595267", "useFBChatVisibility_PresenceStatusChatVisibilityQuery", json!({})),
            ("26468865619408173", "MWInboxSettingsPresenceMainPushPageQuery", json!({})),
            ("23910503388569859", "CometAnimatedImagePickerSearchResultsRootQuery", json!({"media_height": 200,
                "media_width": 200, "query_type": "SEARCH", "result_types": ["ANIMATION"], "scale": 1,
                "search_interface": "MESSENGER_INTERFACE", "search_query": "cat"})),
            ("23910503388569859", "CometAnimatedImagePickerSearchResultsRootQuery", json!({"media_height": 200,
                "media_width": 200, "query_type": "TRENDING", "result_types": ["ANIMATION"], "scale": 1,
                "search_interface": "COMMENTS_INTERFACE", "search_query": ""})),
        ];
        fn names(value: &Value, depth: usize, out: &mut String) {
            if let Some(map) = value.as_object() {
                out.push('{');
                for (key, inner) in map.iter().take(30) {
                    out.push_str(key);
                    if depth > 0 { names(inner, depth - 1, out); }
                    out.push(',');
                }
                out.push('}');
            } else if let Some(list) = value.as_array() {
                out.push_str(&format!("[{}", list.len()));
                if let Some(first) = list.first() { if depth > 0 { names(first, depth - 1, out); } }
                out.push(']');
            }
        }
        let mut text = String::new();
        for (doc_id, name, variables) in queries {
            let query = Query { doc_id, friendly_name: name, variables: variables.to_string() };
            text.push_str(name);
            text.push('\t');
            match self.ask_why(&query) {
                Err(kind) => text.push_str(kind),
                Ok(body) => {
                    let body = body.strip_prefix(b"for (;;);").unwrap_or(&body);
                    let first = body.split(|b| *b == b'\n').next().unwrap_or(&[]);
                    match serde_json::from_slice::<Value>(first) {
                        Err(_) => text.push_str("not json"),
                        Ok(document) => {
                            names(&document.get("data").cloned().unwrap_or(Value::Null), 5, &mut text);
                            if let Some(error) = document.get("errors").and_then(|e| e.get(0)) {
                                let code = error.get("code").map(Value::to_string).unwrap_or_default();
                                let summary: String = error.get("summary").or(error.get("message"))
                                    .and_then(Value::as_str).unwrap_or("").chars().take(160).collect();
                                text.push_str(&format!(" error {code} {summary}"));
                            }
                        }
                    }
                }
            }
            text.push('\n');
        }
        if let Some(directory) = Path::new(inbox).parent() {
            let _ = std::fs::write(directory.join("probe.txt"), text);
        }
    }

    /// The kind of the last blocked list failure, or empty.
    pub(super) fn blocked_why(&self) -> &'static str {
        lock(&self.catalog).blocked_why
    }

    /// Whether Messenger's last answered blocked list, of this session, has this person.
    pub(super) fn messenger_blocked(&self, contact: i64) -> bool {
        let id = contact.to_string();
        lock(&self.catalog).blocked.as_ref().and_then(|(_, last)| last.as_ref()).is_some_and(|last| {
            // Ids and names alternate; only ids are compared.
            last.iter().step_by(2).any(|listed| *listed == id)
        })
    }

    /// Whether the account shows as active on Messenger. `None` when that could not be read. A read:
    /// the visibility, then the settings page that names the online policy, so that turning Active
    /// Status on can send it back. At most once in [`ACTIVE_STATUS_EVERY`]: in between, the last
    /// answer, or its failure, is given again without a request.
    pub(super) fn fetch_active_status(&self) -> Option<bool> {
        self.fetch_active_status_at(Instant::now(), false)
    }

    /// `after_change` reads the visibility alone, whenever asked, for the read after a change.
    fn fetch_active_status_at(&self, now: Instant, after_change: bool) -> Option<bool> {
        if self.stop.load(Ordering::Acquire) || self.reads.get().is_none() {
            return None;
        }
        if !after_change
            && let Some((at, last)) = &lock(&self.catalog).own_active
            && now.saturating_duration_since(*at) < ACTIVE_STATUS_EVERY
        {
            return *last;
        }
        let found = self
            .ask(&active_status::visibility())
            .and_then(|body| active_status::parse_visibility(&body));
        // Only a read that gave the visibility goes on to ask for the policy.
        let page = (found.is_some() && !after_change)
            .then(|| self.ask(&active_status::settings()))
            .flatten()
            .and_then(|body| active_status::parse_settings(&body));
        // A session that ended meanwhile keeps nothing of the answer.
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        let mut memory = lock(&self.catalog);
        memory.own_active = Some((now, found));
        if let Some(page) = page {
            memory.own_apart = page.apart;
            if page.policy.is_some() {
                memory.own_policy = page.policy;
            }
        }
        found
    }

    /// Turns the account's Active Status on or off, as the web client does, and reads it back. One
    /// change, never repeated, and only while "Allow sending" is on and the session is live. Gives
    /// the outcome, then the state that was read back ("on", "off" or empty):
    /// - `refused`: nothing was asked, as sending is off, the session is not live or a change is on its way;
    /// - `unavailable`: nothing was asked, as turning on needs a policy that no read has named yet;
    /// - `failed`: the server did not confirm the change;
    /// - `done`: the server confirmed it and the read back did not say otherwise.
    pub(super) fn set_active_status(&self, on: bool) -> Vec<String> {
        self.set_active_status_at(on, Instant::now())
    }

    fn set_active_status_at(&self, on: bool, now: Instant) -> Vec<String> {
        let said = |outcome: &str, state: Option<bool>| {
            let state = state.map_or("", |on| if on { "on" } else { "off" });
            vec![outcome.to_owned(), state.to_owned()]
        };
        if !self.sending_allowed() || !self.live() || self.reads.get().is_none() {
            return said("refused", None);
        }
        let Some((_, account)) = self.inbox.get() else {
            return said("refused", None);
        };
        let query = {
            let mut memory = lock(&self.catalog);
            if memory.changing {
                return said("refused", None);
            }
            let Some(query) = active_status::update(account, on, memory.own_policy.as_deref(), memory.own_apart) else {
                return said("unavailable", None);
            };
            memory.changing = true;
            query
        };
        struct Done<'a>(&'a Mutex<Memory>);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                lock(self.0).changing = false;
            }
        }
        let _done = Done(&self.catalog);
        // One request, once. Whatever it gave, the account's own answer is read next.
        let answered = self
            .ask(&query)
            .and_then(|body| active_status::parse_update(&body));
        let read = self.fetch_active_status_at(now, true);
        if read.is_none() {
            // What the account says now is not known: the next read asks again.
            lock(&self.catalog).own_active = None;
        }
        // The change's own answer has only the general status; the read has Messenger's.
        let confirmed = read.or(answered) == Some(on);
        said(if confirmed { "done" } else { "failed" }, read.or(answered))
    }

    pub(super) fn sticker_address(&self, sticker: i64) -> Option<String> {
        lock(&self.catalog).pictures.get(&sticker).map(|(still, _)| still.clone())
    }

    /// Where the moving picture of a listed sticker is. Nothing for one that stands still.
    pub(super) fn moving_sticker_address(&self, sticker: i64) -> Option<String> {
        let memory = lock(&self.catalog);
        let (_, moving) = memory.pictures.get(&sticker)?;
        messenger_e2ee::media::avatar_url(moving).map(|_| moving.clone())
    }

    /// The cover of a pack this session listed.
    pub(super) fn pack_cover_address(&self, pack: i64) -> Option<String> {
        lock(&self.catalog).covers.get(&pack).cloned()
    }

    /// Whether this session was given the sticker by a search or a pack.
    pub(super) fn listed_sticker(&self, sticker: i64) -> bool {
        lock(&self.catalog).pictures.contains_key(&sticker)
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use jni::{
        JNIEnv,
        objects::{JClass, JObject, JString},
        sys::{JNI_FALSE, jboolean, jbyteArray, jlong, jobjectArray},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        path::Path,
        ptr,
    };

    use crate::inbox_jni::{identifier, read_path};

    fn strings(env: &mut JNIEnv<'_>, values: &[String]) -> Option<jobjectArray> {
        let array = env
            .new_object_array(values.len() as i32, "java/lang/String", JObject::null())
            .ok()?;
        for (index, value) in values.iter().enumerate() {
            let text = env.auto_local(env.new_string(value).ok()?);
            env.set_object_array_element(&array, index as i32, &text)
                .ok()?;
        }
        Some(array.into_raw())
    }

    fn lines(mut env: JNIEnv<'_>, read: impl FnOnce(&mut JNIEnv<'_>) -> Option<Vec<String>>) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let found = read(&mut env)?;
            strings(&mut env, &found)
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    fn bytes(env: JNIEnv<'_>, read: impl FnOnce() -> Option<Vec<u8>>) -> jbyteArray {
        catch_unwind(AssertUnwindSafe(|| {
            Some(env.byte_array_from_slice(&read()?).ok()?.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    fn session(handle: jlong) -> Option<std::sync::Arc<super::Shared>> {
        super::super::session(handle as u64)
    }

    /// The kept theme list. No request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_cachedThemesNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jobjectArray {
        lines(env, |env| {
            let path = read_path(env, &inbox).ok()?;
            let account = identifier(env, &account).ok()?;
            Some(super::cached(Path::new(&path), &account))
        })
    }

    /// The kept themes that no list holds. No request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_cachedWornThemesNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jobjectArray {
        lines(env, |env| {
            let path = read_path(env, &inbox).ok()?;
            let account = identifier(env, &account).ok()?;
            Some(super::cached_unlisted(Path::new(&path), &account))
        })
    }

    /// Worker only. At most one request: the one theme, or null.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_themeNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        id: jlong,
    ) -> jobjectArray {
        lines(env, |_| Some(vec![session(handle)?.fetch_theme(id)?]))
    }

    /// Worker only. One request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_themesNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jobjectArray {
        lines(env, |_| session(handle)?.fetch_themes())
    }

    /// Worker only. Up to fifty requests, at most once a minute: the people the
    /// account blocked on Messenger, as an ID and a name each; null when the
    /// list could not be read whole.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_blockedNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jobjectArray {
        lines(env, |_| session(handle)?.fetch_blocked())
    }

    /// Worker only. Up to two requests, at most once a minute: whether the account shows as active
    /// on Messenger, as one line, "on" or "off"; null when that could not be read.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_activeStatusNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jobjectArray {
        lines(env, |_| {
            let on = session(handle)?.fetch_active_status()?;
            Some(vec![String::from(if on { "on" } else { "off" })])
        })
    }

    /// Worker only. At most one change and then one read, and only while sending is allowed: the
    /// outcome (`refused`, `unavailable`, `failed` or `done`), then the state read back ("on",
    /// "off" or empty).
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_setActiveStatusNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        on: jboolean,
    ) -> jobjectArray {
        lines(env, |_| Some(session(handle)?.set_active_status(on != JNI_FALSE)))
    }

    /// Why the last blocked list failed, as one kind and never a value; empty when it did not.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_blockedWhyNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jobjectArray {
        lines(env, |_| Some(vec![session(handle)?.blocked_why().to_owned()]))
    }

    /// Worker only. A theme's background, under the rules of every other picture.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_themePictureNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        address: JString<'_>,
    ) -> jbyteArray {
        let address: Option<String> = env.get_string(&address).ok().map(Into::into);
        bytes(env, || messenger_e2ee::media::plain_attachment(&address?))
    }

    /// Worker only. One request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_searchStickersNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        text: JString<'_>,
    ) -> jobjectArray {
        lines(env, |env| {
            let text: String = env.get_string(&text).ok()?.into();
            session(handle)?.search_stickers(&text)
        })
    }

    /// Worker only. One request: the GIFs for some words, or the trending ones for none.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_searchGifsNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        text: JString<'_>,
    ) -> jobjectArray {
        lines(env, |env| {
            let text: String = env.get_string(&text).ok()?.into();
            session(handle)?.search_gifs(&text)
        })
    }

    /// Why the last GIF search failed, as one kind and never a value; empty when it did not.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_gifWhyNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
    ) -> jobjectArray {
        lines(env, |_| Some(vec![session(handle)?.gif_why().to_owned()]))
    }

    /// Worker only. One download: the moving picture of a GIF this session listed.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_gifPreviewNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        gif: jlong,
    ) -> jbyteArray {
        bytes(env, || session(handle)?.gif_preview(gif))
    }

    /// Worker only. One download, and only while sending is allowed: the file of a GIF this session
    /// listed, to send as an ordinary attachment. Null when it was refused or could not be had.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_gifFileNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        gif: jlong,
        prefer_video: jboolean,
    ) -> jbyteArray {
        bytes(env, || session(handle)?.gif_file(gif, prefer_video != JNI_FALSE))
    }

    /// Worker only. One request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_stickerTrayNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        more: jboolean,
    ) -> jobjectArray {
        lines(env, |_| session(handle)?.sticker_tray(more != JNI_FALSE))
    }

    /// Worker only. One request.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_stickerPackNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        pack: jlong,
        more: jboolean,
    ) -> jobjectArray {
        lines(env, |_| session(handle)?.sticker_pack(pack, more != JNI_FALSE))
    }

    /// Worker only. The picture of a sticker this session listed.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_stickerPictureNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sticker: jlong,
    ) -> jbyteArray {
        bytes(env, || {
            let address = session(handle)?.sticker_address(sticker)?;
            messenger_e2ee::media::avatar(&address)
        })
    }

    /// Worker only. The moving picture of a sticker this session listed, or null for one that stands still.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_movingStickerNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        sticker: jlong,
    ) -> jbyteArray {
        bytes(env, || {
            let address = session(handle)?.moving_sticker_address(sticker)?;
            messenger_e2ee::media::avatar(&address)
        })
    }

    /// Worker only. The cover of a pack this session listed.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_packCoverNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        pack: jlong,
    ) -> jbyteArray {
        bytes(env, || {
            let address = session(handle)?.pack_cover_address(pack)?;
            messenger_e2ee::media::avatar(&address)
        })
    }

    /// Queues one listed sticker for a plain chat; 0 means nothing was queued.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_sendStickerNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        sticker: jlong,
        reply: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let thread = identifier(&mut env, &thread).ok()?;
            let reply = if reply.is_null() { None } else { Some(identifier(&mut env, &reply).ok()?) };
            session(handle)?.queue_listed_sticker(&thread, sticker, reply)
        }))
        .ok()
        .flatten()
        .map_or(0, |id| id as jlong)
    }

    /// The theme the chat's row named: 0 when no row has said, -1 when its row
    /// named none. In memory only.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeCatalog_themeIdNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let thread = identifier(&mut env, &thread).ok()?;
            let key = thread.parse::<i64>().ok()?;
            Some(super::lock(&session(handle)?.themes).theme_id(key))
        }))
        .ok()
        .flatten()
        .unwrap_or(0)
    }
}

#[cfg(test)]
#[path = "catalog/tests.rs"]
pub(super) mod tests;
