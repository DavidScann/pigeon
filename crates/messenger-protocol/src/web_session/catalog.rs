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

    fn new(doc_id: &'static str, friendly_name: &'static str, variables: Value) -> Self {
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

pub fn sticker_tray() -> Query {
    Query::new(
        "28475074195489368",
        "CometStickerPickerCardQuery",
        json!({"feedbackID": null, "scale": 1, "stickerInterface": "MESSAGES"}),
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
            "scale": 1,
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
}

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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub id: i64,
    pub name: String,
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
fn data(body: &[u8]) -> Option<Scrubbed> {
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

/// One line of plain text, or empty.
fn label(value: Option<&Value>) -> String {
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
    let text = value?.as_str()?;
    let text = text.strip_prefix('#').unwrap_or(text);
    if !matches!(text.len(), 6 | 8) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let raw = u32::from_str_radix(text, 16).ok()?;
    if text.len() == 8 && raw >> 24 == 0 {
        return None;
    }
    Some((raw | 0xFF00_0000) as i32)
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
                picture: "https://scontent.xx.fbcdn.net/5.png".into()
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
        let packs = json!({"edges": [{"node": {"id": "21", "name": "Cats"}}],
            "page_info": {"has_next_page": true, "end_cursor": "c1"}});
        let first = parse_sticker_tray(&answer(json!({"picker_plugins": {"sticker_picker":
            {"sticker_store": {"id": "900", "tray_packs": packs}}}})))
        .unwrap();
        assert_eq!(first.store, 900);
        assert_eq!(first.packs, [Pack { id: 21, name: "Cats".into() }]);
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
}
