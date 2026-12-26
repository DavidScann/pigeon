//! Read-only queries for the lists a picker shows: chat themes, sticker search,
//! the sticker tray's packs and one pack's stickers.
//!
//! **Unverified on a live account.** Operation names, document IDs, variables
//! and answer paths are facts read from public protocol sources; none has
//! crossed the wire from this project, and the server rotates document IDs.
//! Nothing here changes anything on the server. This module builds the query
//! and reads its answer; it sends nothing.
//!
//! An answer that does not have the expected shape reads as nothing at all, so
//! that a caller keeps what it already had.

use serde_json::{Value, json};

use super::{
    graphql::GraphqlOperation,
    json::{Scrubbed, decode_bounded},
};

/// Largest answer read.
pub const MAX_ANSWER_BYTES: usize = 4 * 1024 * 1024;
const ANSWER_DEPTH: usize = 48;
const ANTI_JSON_PREFIX: &[u8] = b"for (;;);";

pub const MAX_THEMES: usize = 300;
/// Most colors of one gradient.
pub const MAX_STOPS: usize = 16;
pub const MAX_STICKERS: usize = 200;
pub const MAX_PACKS: usize = 100;
/// The 589 app's query ID for the blocked list. Unverified here.
pub const BLOCKED_DOC_ID: &str = "2539302297";
/// People asked for in one page of the blocked list.
pub const BLOCKED_PAGE_SIZE: u32 = 100;
/// Most pages of the blocked list read.
pub const MAX_BLOCKED_PAGES: usize = 50;
/// Most people one page may hold, and most the whole list may hold.
pub const MAX_BLOCKED_PER_PAGE: usize = 500;
pub const MAX_BLOCKED: usize = MAX_BLOCKED_PAGES * BLOCKED_PAGE_SIZE as usize;
const MAX_LABEL_CHARS: usize = 80;
const MAX_URL_BYTES: usize = 2048;
const MAX_CURSOR_BYTES: usize = 1024;
pub const MAX_QUERY_CHARS: usize = 100;

/// The picker asks for thumbnails; a sticker is sent by ID, not by picture.
const STICKER_EDGE: u32 = 256;

/// One query: what to name in the request, and its variables.
pub struct Query {
    pub doc_id: &'static str,
    pub friendly_name: &'static str,
    pub variables: String,
}

impl Query {
    pub fn operation(&self) -> GraphqlOperation<'_> {
        GraphqlOperation {
            doc_id: self.doc_id,
            friendly_name: self.friendly_name,
            variables_json: &self.variables,
            caller_class: None,
        }
    }

    pub(super) fn new(doc_id: &'static str, friendly_name: &'static str, variables: Value) -> Self {
        Self {
            doc_id,
            friendly_name,
            variables: variables.to_string(),
        }
    }
}

pub fn theme_list() -> Query {
    Query::new(
        "24474714052117636",
        "MWPThreadThemeQuery_AllThemesQuery",
        json!({"version": "default"}),
    )
}

/// One theme by its ID, listed or not: one made for a chat, or one no longer offered, is in no list.
pub fn one_theme(id: i64) -> Query {
    Query::new(
        "9734829906576883",
        "MWPThreadThemeProviderQuery",
        json!({"id": id.to_string()}),
    )
}

/// The text of a sticker search: trimmed, without control characters, bounded.
pub fn search_text(text: &str) -> Option<&str> {
    let text = text.trim();
    (!text.is_empty()
        && text.chars().count() <= MAX_QUERY_CHARS
        && !text.chars().any(char::is_control))
    .then_some(text)
}

pub fn sticker_search(text: &str) -> Option<Query> {
    Some(Query::new(
        "24004987559125954",
        "CometStickerPickerSearchResultsRootQuery",
        json!({
            "search_query": search_text(text)?,
            "sticker_height": STICKER_EDGE,
            "sticker_width": STICKER_EDGE,
            "scale": 1,
            "stickerInterface": "MESSAGES",
        }),
    ))
}

/// Covers are asked for as 20 points; at this scale they are sharp on a phone.
const COVER_SCALE: u32 = 3;

pub fn sticker_tray() -> Query {
    Query::new(
        "28475074195489368",
        "CometStickerPickerCardQuery",
        json!({"feedbackID": null, "scale": COVER_SCALE, "stickerInterface": "MESSAGES"}),
    )
}

pub fn sticker_tray_page(store: i64, cursor: &str) -> Query {
    Query::new(
        "28388851920775024",
        "useCometStickerPickerTrayPacksPaginationQuery",
        json!({
            "after_cursor": cursor,
            "count": 20,
            "id": store.to_string(),
            "scale": COVER_SCALE,
            "stickerInterface": "MESSAGES",
            "thumbnailHeight": 20,
            "thumbnailWidth": 20,
        }),
    )
}

pub fn sticker_pack(pack: i64) -> Query {
    Query::new(
        "25236323532672635",
        "CometStickerPickerPackContentRootQuery",
        json!({
            "packID": pack.to_string(),
            "scale": 1,
            "stickerHeight": STICKER_EDGE,
            "stickerWidth": STICKER_EDGE,
        }),
    )
}

pub fn sticker_pack_page(pack: i64, cursor: &str) -> Query {
    Query::new(
        "32176334508681942",
        "CometStickerPickerPackContentPaginationQuery",
        json!({
            "after": cursor,
            "first": 40,
            "id": pack.to_string(),
            "scale": 1,
            "sticker_height": STICKER_EDGE,
            "sticker_width": STICKER_EDGE,
        }),
    )
}

/// The query the 589 app makes for the people the account blocked on Messenger:
/// `first` is the page size and `after` the cursor of the page before, or null.
/// `None` for a cursor that could not have come from an answer.
pub fn blocked_contacts(cursor: Option<&str>) -> Option<Query> {
    if cursor.is_some_and(|c| !cursor_fits(c)) {
        return None;
    }
    Some(Query::new(
        BLOCKED_DOC_ID,
        "FetchBlockedMessengerContactsQuery",
        json!({"first": BLOCKED_PAGE_SIZE, "after": cursor}),
    ))
}

fn cursor_fits(cursor: &str) -> bool {
    !cursor.is_empty() && cursor.len() <= MAX_CURSOR_BYTES && !cursor.chars().any(char::is_control)
}

/// The colors and picture of a theme in one of light and dark. Colors are
/// opaque ARGB.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ThemeColors {
    pub fallback: Option<i32>,
    /// Our own bubbles.
    pub gradient: Vec<i32>,
    /// The received bubbles.
    pub inbound: Vec<i32>,
    /// Behind the chat.
    pub background: Vec<i32>,
    /// The background picture's address, or empty. Not checked here.
    pub picture: String,
    /// What the header, the message box and the texts wear, in the order of
    /// [`THEME_PARTS`]. ARGB with the transparency it came with; 0 for none.
    pub parts: [i32; THEME_PARTS.len()],
}

/// The fields of a theme that color one part of the chat screen each.
pub const THEME_PARTS: [&str; 9] = [
    "title_bar_background_color",
    "title_bar_text_color",
    "title_bar_attribution_color",
    "title_bar_button_tint_color",
    "composer_background_color",
    "composer_tint_color",
    "composer_input_background_color",
    "message_text_color",
    "inbound_message_text_color",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Theme {
    pub id: i64,
    pub label: String,
    pub light: ThemeColors,
    pub dark: ThemeColors,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sticker {
    pub id: i64,
    pub label: String,
    /// Where its still picture is. Not checked here.
    pub picture: String,
    /// Where its moving picture is, or empty for one that stands still. Not checked here.
    pub moving: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub id: i64,
    pub name: String,
    /// The address of its cover, or empty.
    pub cover: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayPage {
    /// The store to page through. Zero in a later page that names none.
    pub store: i64,
    pub packs: Vec<Pack>,
    /// Where the next page starts, when there is one.
    pub next: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackPage {
    pub stickers: Vec<Sticker>,
    pub next: Option<String>,
}

/// The `data` member of an answer. A streamed answer is one document a line;
/// the first one holds what was asked for.
pub(super) fn data(body: &[u8]) -> Option<Scrubbed> {
    if body.len() > MAX_ANSWER_BYTES {
        return None;
    }
    let body = body.trim_ascii_start();
    let body = body.strip_prefix(ANTI_JSON_PREFIX).unwrap_or(body).trim_ascii();
    let document = decode_bounded(body, ANSWER_DEPTH).ok().or_else(|| {
        let end = body.iter().position(|byte| *byte == b'\n')?;
        decode_bounded(body[..end].trim_ascii(), ANSWER_DEPTH).ok()
    });
    let mut document = Scrubbed(document?);
    let data = document.0.as_object_mut()?.remove("data")?;
    data.is_object().then(|| Scrubbed(data))
}

/// The `data` of an answer whose reader is elsewhere.
pub fn answer_data(body: &[u8]) -> Option<Value> {
    data(body).map(|mut data| std::mem::take(&mut data.0))
}

/// What kind of answer a read got, for a log line: never a value of it.
pub fn answer_kind(body: &[u8]) -> &'static str {
    if body.len() > MAX_ANSWER_BYTES {
        return "too large";
    }
    let text = body.trim_ascii_start();
    let text = text.strip_prefix(ANTI_JSON_PREFIX).unwrap_or(text).trim_ascii();
    let document = decode_bounded(text, ANSWER_DEPTH).ok().or_else(|| {
        let end = text.iter().position(|byte| *byte == b'\n')?;
        decode_bounded(text[..end].trim_ascii(), ANSWER_DEPTH).ok()
    });
    let Some(document) = document.map(Scrubbed) else {
        return "not json";
    };
    match (document.0.get("data"), document.0.get("errors")) {
        (Some(data), _) if data.is_object() => "data",
        (_, Some(_)) => "errors",
        (Some(_), None) => "empty data",
        (None, None) => "no data",
    }
}

/// A positive number written as a string or a number.
fn id(value: Option<&Value>) -> Option<i64> {
    match value? {
        Value::String(text) => text
            .parse::<i64>()
            .ok()
            .filter(|id| id.to_string() == *text),
        other => other.as_i64(),
    }
    .filter(|id| *id > 0)
}

/// A theme's name as [`Theme::label`] holds it.
pub fn plain_label(text: &str) -> String {
    label(Some(&Value::String(text.to_owned())))
}

/// One line of plain text, or empty.
pub(super) fn label(value: Option<&Value>) -> String {
    let text: String = value
        .and_then(Value::as_str)
        .unwrap_or_default()
        .chars()
        .map(|c| if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .take(MAX_LABEL_CHARS)
        .collect();
    text.trim().to_owned()
}

fn address(value: Option<&Value>) -> String {
    let value = value.and_then(|value| match value {
        Value::Object(fields) => fields.get("uri").or_else(|| fields.get("url")),
        other => Some(other),
    });
    value
        .and_then(Value::as_str)
        .filter(|url| {
            url.len() <= MAX_URL_BYTES
                && url.starts_with("https://")
                && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        })
        .unwrap_or_default()
        .to_owned()
}

/// `RRGGBB` or `AARRGGBB`, with or without `#`, as an opaque ARGB value. A
/// fully transparent one is no color.
fn color(value: Option<&Value>) -> Option<i32> {
    shade(value).map(|raw| raw | 0xFF00_0000_u32 as i32)
}

/// As [`color`], with the transparency it came with.
fn shade(value: Option<&Value>) -> Option<i32> {
    let text = value?.as_str()?;
    let text = text.strip_prefix('#').unwrap_or(text);
    if !matches!(text.len(), 6 | 8) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let raw = u32::from_str_radix(text, 16).ok()?;
    if text.len() == 6 {
        return Some((raw | 0xFF00_0000) as i32);
    }
    (raw >> 24 != 0).then_some(raw as i32)
}

fn colors(value: Option<&Value>) -> Vec<i32> {
    value
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|item| color(Some(item)))
                .take(MAX_STOPS)
                .collect()
        })
        .unwrap_or_default()
}

fn theme_colors(theme: &Value) -> ThemeColors {
    let gradient = colors(theme.get("gradient_colors"));
    ThemeColors {
        fallback: color(theme.get("fallback_color")).or_else(|| gradient.first().copied()),
        gradient,
        inbound: colors(theme.get("inbound_message_gradient_colors")),
        background: colors(theme.get("background_gradient_colors")),
        picture: address(theme.get("background_asset").and_then(|a| a.get("image"))),
        parts: THEME_PARTS.map(|part| shade(theme.get(part)).unwrap_or(0)),
    }
}

fn mode_is_dark(theme: &Value) -> bool {
    theme
        .get("app_color_mode")
        .and_then(Value::as_str)
        .is_some_and(|mode| mode.to_ascii_uppercase().contains("DARK"))
}

fn theme(value: &Value) -> Option<Theme> {
    let id = id(value.get("id"))?;
    let variants: Vec<&Value> = std::iter::once(value)
        .chain(
            value
                .get("alternative_themes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten(),
        )
        .collect();
    // A variant with no color of its own is no variant.
    let pick = |dark: bool| {
        variants
            .iter()
            .filter(|v| mode_is_dark(v) == dark)
            .map(|v| theme_colors(v))
            .find(|c| c.fallback.is_some())
    };
    let own = theme_colors(value);
    let usable_own = own.fallback.is_some().then_some(own);
    let light = pick(false).or_else(|| usable_own.clone());
    let dark = pick(true).or_else(|| light.clone());
    let light = light.or_else(|| dark.clone())?;
    Some(Theme {
        id,
        label: label(value.get("accessibility_label")),
        dark: dark.unwrap_or_else(|| light.clone()),
        light,
    })
}

/// Every theme of the list that has an ID and a color, each ID once. `None`
/// when the answer is not a theme list or holds no usable theme.
pub fn parse_theme_list(body: &[u8]) -> Option<Vec<Theme>> {
    let data = data(body)?;
    let list = data.0.get("messenger_thread_themes")?.as_array()?;
    let mut seen = std::collections::HashSet::new();
    let themes: Vec<Theme> = list
        .iter()
        .filter_map(theme)
        .filter(|theme| seen.insert(theme.id))
        .take(MAX_THEMES)
        .collect();
    (!themes.is_empty()).then_some(themes)
}

/// The theme asked for with [`one_theme`]. `None` for another one, or one without a color.
pub fn parse_one_theme(body: &[u8], id: i64) -> Option<Theme> {
    theme(data(body)?.0.get("messenger_thread_theme")?).filter(|theme| theme.id == id)
}

/// The nodes of a connection's edges.
fn nodes(connection: &Value) -> Option<impl Iterator<Item = &Value>> {
    Some(
        connection
            .get("edges")?
            .as_array()?
            .iter()
            .filter_map(|edge| edge.get("node")),
    )
}

fn next(connection: &Value) -> Option<String> {
    let page = connection.get("page_info")?;
    if page.get("has_next_page")?.as_bool() != Some(true) {
        return None;
    }
    page.get("end_cursor")?
        .as_str()
        .filter(|c| !c.is_empty() && c.len() <= MAX_CURSOR_BYTES && !c.chars().any(char::is_control))
        .map(str::to_owned)
}

fn stickers(connection: &Value) -> Option<Vec<Sticker>> {
    let mut seen = std::collections::HashSet::new();
    Some(
        nodes(connection)?
            .filter_map(|node| {
                let id = id(node.get("id"))?;
                let picture = address(node.get("image"));
                let mut name = label(node.get("label"));
                if name.is_empty() {
                    name = label(node.get("accessibility_label"));
                }
                (!picture.is_empty()).then_some(Sticker {
                    id,
                    label: name,
                    picture,
                    moving: address(node.get("animated_image")),
                })
            })
            .filter(|sticker| seen.insert(sticker.id))
            .take(MAX_STICKERS)
            .collect(),
    )
}

/// The first page of matches; the sources name no way to ask for more. `None`
/// when the answer is not one.
pub fn parse_sticker_search(body: &[u8]) -> Option<Vec<Sticker>> {
    let data = data(body)?;
    stickers(data.0.get("sticker_search")?.get("sticker_results")?)
}

fn tray(store: &Value) -> Option<TrayPage> {
    let connection = store.get("tray_packs")?;
    let mut seen = std::collections::HashSet::new();
    let packs = nodes(connection)?
        .filter_map(|node| {
            Some(Pack {
                id: id(node.get("id"))?,
                name: label(node.get("name")),
                cover: address(node.get("thumbnail_image")),
            })
        })
        .filter(|pack| seen.insert(pack.id))
        .take(MAX_PACKS)
        .collect();
    Some(TrayPage {
        store: id(store.get("id")).unwrap_or(0),
        packs,
        next: next(connection),
    })
}

pub fn parse_sticker_tray(body: &[u8]) -> Option<TrayPage> {
    let data = data(body)?;
    tray(
        data.0
            .get("picker_plugins")?
            .get("sticker_picker")?
            .get("sticker_store")?,
    )
}

pub fn parse_sticker_tray_page(body: &[u8]) -> Option<TrayPage> {
    tray(data(body)?.0.get("fetch__StickerStore")?)
}

fn pack_page(value: &Value, pack: i64) -> Option<PackPage> {
    if id(value.get("id")) != Some(pack) {
        return None;
    }
    let connection = value.get("stickers")?;
    Some(PackPage {
        stickers: stickers(connection)?,
        next: next(connection),
    })
}

/// The first page of one pack. An answer for another pack is refused.
pub fn parse_sticker_pack(body: &[u8], pack: i64) -> Option<PackPage> {
    pack_page(data(body)?.0.get("sticker_pack")?, pack)
}

pub fn parse_sticker_pack_page(body: &[u8], pack: i64) -> Option<PackPage> {
    pack_page(data(body)?.0.get("node")?, pack)
}

/// A person the account blocked on Messenger. The ID is plain decimal; the name
/// may be empty. No picture address is kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedPerson {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockedPage {
    pub people: Vec<BlockedPerson>,
    /// Where the next page starts, when there is one.
    pub next: Option<String>,
}

/// The first non-empty one-line name of `names`.
fn first_label<'a>(names: impl IntoIterator<Item = Option<&'a Value>>) -> String {
    names
        .into_iter()
        .map(label)
        .find(|name| !name.is_empty())
        .unwrap_or_default()
}

fn blocked_person(node: &Value) -> Option<BlockedPerson> {
    let profile = node.get("messaging_profile");
    let id = id(node.get("id")).or_else(|| id(profile.and_then(|p| p.get("id"))))?;
    Some(BlockedPerson {
        id: id.to_string(),
        name: first_label([node.get("name"), profile.and_then(|p| p.get("name"))]),
    })
}

/// One page of the blocked list. The people are under
/// `blocked_messenger_contacts` as `edges[].node` or `nodes[]`; a node that has
/// no plain decimal ID (its own or its `messaging_profile`'s) is left out. `None`
/// when the answer is not a page of the list, an error answer among them.
pub fn parse_blocked_page(body: &[u8]) -> Option<BlockedPage> {
    let data = data(body)?;
    let connection = data.0.get("blocked_messenger_contacts")?;
    let edges = connection.get("edges").and_then(Value::as_array);
    let listed = connection.get("nodes").and_then(Value::as_array);
    if edges.is_none() && listed.is_none() {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let people = edges
        .into_iter()
        .flatten()
        .filter_map(|edge| edge.get("node"))
        .chain(listed.into_iter().flatten())
        .filter_map(blocked_person)
        .filter(|person| seen.insert(person.id.clone()))
        .take(MAX_BLOCKED_PER_PAGE)
        .collect();
    Some(BlockedPage {
        people,
        next: next(connection),
    })
}

/// The whole blocked list: `fetch` answers one query with its body, and is
/// asked for at most [`MAX_BLOCKED_PAGES`] pages, each after the cursor the page
/// before named. Each person once, in order. `None` when any page could not be
/// had or read, so that a caller never mistakes half a list for the whole.
pub fn collect_blocked<B: AsRef<[u8]>>(
    mut fetch: impl FnMut(&Query) -> Option<B>,
) -> Option<Vec<BlockedPerson>> {
    let mut people: Vec<BlockedPerson> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut cursor: Option<String> = None;
    for _ in 0..MAX_BLOCKED_PAGES {
        let body = fetch(&blocked_contacts(cursor.as_deref())?)?;
        let page = parse_blocked_page(body.as_ref())?;
        for person in page.people {
            if people.len() < MAX_BLOCKED && seen.insert(person.id.clone()) {
                people.push(person);
            }
        }
        match page.next {
            // The same cursor again would list the same page for ever.
            Some(next) if cursor.as_ref() != Some(&next) => cursor = Some(next),
            _ => break,
        }
    }
    Some(people)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(data: Value) -> Vec<u8> {
        format!("for (;;);{}", json!({"data": data, "extensions": {}})).into_bytes()
    }

    fn variables(query: &Query) -> Value {
        serde_json::from_str(&query.variables).unwrap()
    }

    #[test]
    fn queries_name_their_documents_and_carry_only_what_they_ask_for() {
        let theme = theme_list();
        assert_eq!(theme.doc_id, "24474714052117636");
        assert_eq!(variables(&theme), json!({"version": "default"}));
        let search = sticker_search("  a \"quoted\" word ").unwrap();
        assert_eq!(search.doc_id, "24004987559125954");
        assert_eq!(variables(&search)["search_query"], "a \"quoted\" word");
        assert_eq!(variables(&search)["stickerInterface"], "MESSAGES");
        for refused in ["", "   ", "a\nb", &"x".repeat(MAX_QUERY_CHARS + 1)] {
            assert!(sticker_search(refused).is_none());
        }
        assert_eq!(variables(&sticker_tray_page(7, "c"))["id"], "7");
        assert_eq!(variables(&sticker_pack(9))["packID"], "9");
        assert_eq!(variables(&sticker_pack_page(9, "c"))["after"], "c");
    }

    #[test]
    fn a_theme_keeps_its_light_and_dark_colors() {
        let body = answer(json!({"messenger_thread_themes": [
            {"id": "11", "accessibility_label": "Sun\nset\t", "app_color_mode": "LIGHT",
             "fallback_color": "FF0084FF", "gradient_colors": ["FF112233", "#445566", "00FFFFFF", "zz"],
             "inbound_message_gradient_colors": ["FFEEEEEE"],
             "background_gradient_colors": [],
             "title_bar_background_color": "FFEBF0A8", "composer_input_background_color": "33000000",
             "title_bar_text_color": "00FFFFFF", "message_text_color": null,
             "background_asset": {"id": "1", "image": {"uri": "https://scontent.xx.fbcdn.net/a.jpg"}},
             "alternative_themes": [
                {"id": "12", "app_color_mode": "DARK", "gradient_colors": ["FF000001"],
                 "background_asset": null}]},
            {"id": 13, "accessibility_label": "Plain", "app_color_mode": "DARK", "fallback_color": "808080"},
            {"id": "11", "fallback_color": "FF000000"},
            {"id": "-1", "fallback_color": "FF000000"},
            {"id": "14", "accessibility_label": "No color"},
        ]}));
        let themes = parse_theme_list(&body).unwrap();
        assert_eq!(themes.iter().map(|t| t.id).collect::<Vec<_>>(), [11, 13]);
        let first = &themes[0];
        assert_eq!(first.label, "Sun set");
        assert_eq!(first.light.fallback, Some(0xFF0084FF_u32 as i32));
        assert_eq!(first.light.gradient, [0xFF112233_u32 as i32, 0xFF445566_u32 as i32]);
        assert_eq!(first.light.inbound, [0xFFEEEEEE_u32 as i32]);
        assert_eq!(first.light.picture, "https://scontent.xx.fbcdn.net/a.jpg");
        // Each part keeps its transparency. A fully transparent or missing one is none.
        assert_eq!(first.light.parts, [0xFFEBF0A8_u32 as i32, 0, 0, 0, 0, 0, 0x3300_0000, 0, 0]);
        assert_eq!(first.dark.parts, [0; 9]);
        assert_eq!(first.dark.gradient, [0xFF000001_u32 as i32]);
        // The dark variant has its own lack of a picture, not the light one's.
        assert_eq!(first.dark.picture, "");
        assert_eq!(first.dark.fallback, Some(0xFF000001_u32 as i32));
        // A theme with one mode is used in both.
        assert_eq!(themes[1].light, themes[1].dark);
    }

    #[test]
    fn an_answer_of_another_shape_reads_as_nothing() {
        for body in [
            answer(json!({})),
            answer(json!({"messenger_thread_themes": []})),
            answer(json!({"messenger_thread_themes": [{"id": "x"}]})),
            answer(json!(null)),
            b"<html>".to_vec(),
            json!({"errors": [{"message": "no"}]}).to_string().into_bytes(),
        ] {
            assert!(parse_theme_list(&body).is_none());
            assert!(parse_sticker_search(&body).is_none());
            assert!(parse_sticker_tray(&body).is_none());
            assert!(parse_sticker_tray_page(&body).is_none());
            assert!(parse_sticker_pack(&body, 9).is_none());
            assert!(parse_sticker_pack_page(&body, 9).is_none());
        }
        assert!(parse_theme_list(&vec![b' '; MAX_ANSWER_BYTES + 1]).is_none());
    }

    fn node(id: &str, url: &str) -> Value {
        json!({"node": {"id": id, "label": "", "accessibility_label": "Wave", "image": {"uri": url}}})
    }

    #[test]
    fn search_results_need_a_numeric_id_and_a_picture() {
        let body = answer(json!({"sticker_search": {"sticker_results": {"edges": [
            node("5", "https://scontent.xx.fbcdn.net/5.png"),
            node("5", "https://scontent.xx.fbcdn.net/again.png"),
            node("abc", "https://scontent.xx.fbcdn.net/a.png"),
            node("6", "http://scontent.xx.fbcdn.net/6.png"),
            {"node": null},
        ]}}}));
        let found = parse_sticker_search(&body).unwrap();
        assert_eq!(
            found,
            [Sticker {
                id: 5,
                label: "Wave".into(),
                picture: "https://scontent.xx.fbcdn.net/5.png".into(),
                moving: String::new(),
            }]
        );
    }

    #[test]
    fn a_streamed_answer_is_read_from_its_first_line() {
        let mut body = answer(json!({"sticker_search": {"sticker_results": {"edges": []}}}));
        body.extend_from_slice(b"\n{\"label\":\"later\"}");
        assert_eq!(parse_sticker_search(&body), Some(Vec::new()));
    }

    #[test]
    fn tray_and_pack_pages_say_where_the_next_one_starts() {
        let packs = json!({"edges": [{"node": {"id": "21", "name": "Cats",
                "thumbnail_image": {"uri": "https://scontent.xx.fbcdn.net/21.png"}}},
                {"node": {"id": "22", "name": "Dogs", "thumbnail_image": {"uri": "http://a.example/b"}}}],
            "page_info": {"has_next_page": true, "end_cursor": "c1"}});
        let first = parse_sticker_tray(&answer(json!({"picker_plugins": {"sticker_picker":
            {"sticker_store": {"id": "900", "tray_packs": packs}}}})))
        .unwrap();
        assert_eq!(first.store, 900);
        assert_eq!(first.packs, [
            Pack { id: 21, name: "Cats".into(), cover: "https://scontent.xx.fbcdn.net/21.png".into() },
            Pack { id: 22, name: "Dogs".into(), cover: String::new() },
        ]);
        assert_eq!(first.next.as_deref(), Some("c1"));
        let done = json!({"edges": [], "page_info": {"has_next_page": false, "end_cursor": "c2"}});
        let second =
            parse_sticker_tray_page(&answer(json!({"fetch__StickerStore": {"tray_packs": done}})))
                .unwrap();
        assert_eq!((second.store, second.next), (0, None));
        let stickers = json!({"edges": [node("31", "https://scontent.xx.fbcdn.net/31.png")],
            "page_info": {"has_next_page": true, "end_cursor": "p1"}});
        let pack = answer(json!({"sticker_pack": {"id": "21", "stickers": stickers}}));
        assert_eq!(parse_sticker_pack(&pack, 21).unwrap().next.as_deref(), Some("p1"));
        assert!(parse_sticker_pack(&pack, 22).is_none());
        let page = answer(json!({"node": {"id": "21", "stickers": stickers}}));
        assert_eq!(parse_sticker_pack_page(&page, 21).unwrap().stickers.len(), 1);
        assert!(parse_sticker_pack_page(&page, 22).is_none());
    }

    fn blocked_answer(connection: Value) -> Vec<u8> {
        answer(json!({"blocked_messenger_contacts": connection}))
    }

    fn person(id: &str, name: &str) -> BlockedPerson {
        BlockedPerson { id: id.into(), name: name.into() }
    }

    #[test]
    fn the_blocked_query_names_the_apps_document() {
        let first = blocked_contacts(None).unwrap();
        assert_eq!(first.doc_id, "2539302297");
        assert_eq!(first.friendly_name, "FetchBlockedMessengerContactsQuery");
        assert_eq!(variables(&first), json!({"first": 100, "after": null}));
        let later = blocked_contacts(Some("cur1")).unwrap();
        assert_eq!(variables(&later), json!({"first": 100, "after": "cur1"}));
        for refused in ["", "a\nb", &"c".repeat(MAX_CURSOR_BYTES + 1)] {
            assert!(blocked_contacts(Some(refused)).is_none());
        }
    }

    #[test]
    fn blocked_people_are_read_from_edges_or_from_nodes() {
        let edges = parse_blocked_page(&blocked_answer(json!({
            "edges": [
                {"node": {"id": "101", "name": "Sam Sample", "blocked_by_viewer_status": "BLOCKED"}},
                {"node": {"id": 102, "name": "Alex\nSample"}},
                {"cursor": "no node here"},
            ],
            "page_info": {"has_next_page": true, "end_cursor": "c1"},
        })))
        .unwrap();
        assert_eq!(edges.people, [person("101", "Sam Sample"), person("102", "Alex Sample")]);
        assert_eq!(edges.next.as_deref(), Some("c1"));
        let nodes = parse_blocked_page(&blocked_answer(json!({
            "nodes": [{"id": "201", "name": "Kim Sample"}, {"id": "202"}],
            "page_info": {"has_next_page": false, "end_cursor": "c2"},
        })))
        .unwrap();
        assert_eq!(nodes.people, [person("201", "Kim Sample"), person("202", "")]);
        assert_eq!(nodes.next, None);
        // Both together, a person once.
        let both = parse_blocked_page(&blocked_answer(json!({
            "edges": [{"node": {"id": "301", "name": "A"}}],
            "nodes": [{"id": "301", "name": "B"}, {"id": "302", "name": "C"}],
        })))
        .unwrap();
        assert_eq!(both.people, [person("301", "A"), person("302", "C")]);
    }

    #[test]
    fn the_id_and_name_may_sit_in_the_messaging_profile() {
        let page = parse_blocked_page(&blocked_answer(json!({"edges": [
            {"node": {"messaging_profile": {"id": "401", "name": "Profile Sample"}}},
            {"node": {"id": "402", "name": "", "messaging_profile": {"name": "Named By Profile"}}},
            // An ID that is not plain decimal falls back to the profile's.
            {"node": {"id": "Y29udGFjdDo0", "messaging_profile": {"id": "403", "name": "Fallback"}}},
            {"node": {"id": "404", "name": "Own", "messaging_profile": {"id": "999", "name": "Other"}}},
        ]})))
        .unwrap();
        assert_eq!(
            page.people,
            [
                person("401", "Profile Sample"),
                person("402", "Named By Profile"),
                person("403", "Fallback"),
                person("404", "Own"),
            ]
        );
    }

    #[test]
    fn only_plain_decimal_ids_are_kept() {
        let bad = [
            json!({"id": ""}),
            json!({"id": "0"}),
            json!({"id": "-5"}),
            json!({"id": "+5"}),
            json!({"id": "007"}),
            json!({"id": " 8"}),
            json!({"id": "1e3"}),
            json!({"id": "12a"}),
            json!({"id": "\u{0663}"}),
            json!({"id": "99999999999999999999"}),
            json!({"id": 1.5}),
            json!({"id": null}),
            json!({"id": {"id": "5"}}),
            json!({"id": ["5"]}),
            json!({"name": "No id at all"}),
            json!({"messaging_profile": "5"}),
            json!(null),
            json!("501"),
        ];
        let mut edges: Vec<Value> = bad.iter().map(|node| json!({"node": node})).collect();
        edges.push(json!({"node": {"id": "500", "name": "Only One"}}));
        let page = parse_blocked_page(&blocked_answer(json!({"edges": edges}))).unwrap();
        assert_eq!(page.people, [person("500", "Only One")]);
    }

    #[test]
    fn a_page_says_where_the_next_one_starts() {
        let page = |info: Value| {
            parse_blocked_page(&blocked_answer(json!({"edges": [], "page_info": info}))).unwrap()
        };
        assert_eq!(page(json!({"has_next_page": true, "end_cursor": "n"})).next.as_deref(), Some("n"));
        for none in [
            json!({"has_next_page": false, "end_cursor": "n"}),
            json!({"has_next_page": true, "end_cursor": ""}),
            json!({"has_next_page": true, "end_cursor": null}),
            json!({"has_next_page": true}),
            json!({"has_next_page": "true", "end_cursor": "n"}),
            json!(null),
        ] {
            assert_eq!(page(none).next, None);
        }
        // An empty list is a list: nobody is blocked.
        let empty = parse_blocked_page(&blocked_answer(json!({"edges": []}))).unwrap();
        assert!(empty.people.is_empty());
        let many: Vec<Value> = (1..=MAX_BLOCKED_PER_PAGE + 5)
            .map(|n| json!({"node": {"id": n.to_string()}}))
            .collect();
        let capped = parse_blocked_page(&blocked_answer(json!({"edges": many}))).unwrap();
        assert_eq!(capped.people.len(), MAX_BLOCKED_PER_PAGE);
    }

    #[test]
    fn a_blocked_answer_of_another_shape_reads_as_nothing() {
        for body in [
            blocked_answer(json!({})),
            blocked_answer(json!(null)),
            blocked_answer(json!([])),
            blocked_answer(json!({"page_info": {"has_next_page": false}})),
            blocked_answer(json!({"edges": "x"})),
            blocked_answer(json!({"edges": null, "nodes": {"id": "1"}})),
            answer(json!({"blocked_contacts": {"edges": []}})),
            answer(json!({"viewer": {"blocked_messenger_contacts": {"edges": []}}})),
            answer(json!(null)),
            b"<html>".to_vec(),
            Vec::new(),
            json!({"errors": [{"message": "Rate limit", "code": 1675004}]}).to_string().into_bytes(),
            format!("for (;;);{}", json!({"error": 1357001, "errorSummary": "Not logged in"})).into_bytes(),
            json!({"data": null, "errors": [{"message": "no"}]}).to_string().into_bytes(),
        ] {
            assert!(parse_blocked_page(&body).is_none(), "{}", String::from_utf8_lossy(&body));
        }
        assert!(parse_blocked_page(&vec![b' '; MAX_ANSWER_BYTES + 1]).is_none());
    }

    /// Pages of a made-up list: page `n` holds the people `n*10+1..=n*10+10`.
    fn page_of(n: usize, last: usize) -> Vec<u8> {
        let edges: Vec<Value> = (1..=10)
            .map(|k| json!({"node": {"id": (n * 10 + k).to_string(), "name": format!("Person {}", n * 10 + k)}}))
            .collect();
        blocked_answer(json!({
            "edges": edges,
            "page_info": {"has_next_page": n < last, "end_cursor": format!("page-{}", n + 1)},
        }))
    }

    #[test]
    fn the_whole_list_is_read_page_by_page() {
        let mut asked = Vec::new();
        let people = collect_blocked(|query| {
            let after = variables(query)["after"].as_str().map(str::to_owned);
            let n = after.as_deref().map_or(0, |c| c.trim_start_matches("page-").parse().unwrap());
            asked.push(after);
            Some(page_of(n, 2))
        })
        .unwrap();
        assert_eq!(asked, [None, Some("page-1".to_string()), Some("page-2".to_string())]);
        assert_eq!(people.len(), 30);
        assert_eq!(people[0], person("1", "Person 1"));
        assert_eq!(people[29], person("30", "Person 30"));
    }

    #[test]
    fn at_most_fifty_pages_are_read() {
        let mut calls = 0;
        let people = collect_blocked(|_| {
            calls += 1;
            // Always another page, each with a cursor of its own and new people.
            Some(page_of(calls - 1, usize::MAX))
        })
        .unwrap();
        assert_eq!(calls, MAX_BLOCKED_PAGES);
        assert_eq!(people.len(), MAX_BLOCKED_PAGES * 10);
    }

    #[test]
    fn a_cursor_that_repeats_ends_the_list() {
        let mut calls = 0;
        let people = collect_blocked(|_| {
            calls += 1;
            Some(blocked_answer(json!({
                "edges": [{"node": {"id": "7", "name": "Same"}}],
                "page_info": {"has_next_page": true, "end_cursor": "stuck"},
            })))
        })
        .unwrap();
        // The first page names "stuck"; the second names it again.
        assert_eq!(calls, 2);
        assert_eq!(people, [person("7", "Same")]);
    }

    #[test]
    fn a_page_that_fails_loses_the_list_rather_than_half_of_it() {
        let mut calls = 0;
        assert!(collect_blocked(|_| {
            calls += 1;
            (calls == 1).then(|| page_of(0, 5))
        })
        .is_none());
        assert_eq!(calls, 2);
        let mut calls = 0;
        assert!(collect_blocked(|_| {
            calls += 1;
            Some(if calls == 1 {
                page_of(0, 5)
            } else {
                json!({"errors": [{"message": "no"}]}).to_string().into_bytes()
            })
        })
        .is_none());
        assert!(collect_blocked(|_| None::<Vec<u8>>).is_none());
    }
}
