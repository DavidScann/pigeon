//! GIF search, as the composer's GIF button asks for it on the web: one read.
//!
//! The document ID, name, variables and answer paths were answered over this
//! app's own GraphQL route on a signed-in account (`cat` as the search words).
//! The empty search, which the web client sends as `TRENDING`, has not been
//! tried live. The server rotates document IDs. This module builds the query
//! and reads its answer; it sends nothing and downloads nothing.
//!
//! An answer is read tolerantly: an entry without an ID, or without a link
//! that is `https`, of a kind this app can show or send and of a size it
//! accepts, is left out. An answer that does not have the expected shape reads
//! as nothing, so that a caller keeps what it already had.

use serde_json::{Value, json};

use super::catalog::{MAX_QUERY_CHARS, Query, data, label, search_text};

/// The web client's `CometAnimatedImagePickerSearchResultsRootQuery`.
pub const GIF_DOC_ID: &str = "23910503388569859";
/// Edge, in pixels, of the previews asked for.
const GIF_EDGE: u32 = 200;
/// Most GIFs one answer may give.
pub const MAX_GIFS: usize = 60;
/// Most files kept for one GIF.
pub const MAX_GIF_FILES: usize = 8;
/// Largest file kept, which is also the largest attachment this app sends.
pub const MAX_GIF_BYTES: u64 = 8 * 1024 * 1024;
/// Largest file shown as a preview in the grid.
pub const MAX_PREVIEW_BYTES: u64 = 3 * 1024 * 1024;
/// Largest side of a file, in pixels, that is believed.
const MAX_SIDE: u64 = 8192;
const MAX_URL_BYTES: usize = 2048;
const MAX_ID_BYTES: usize = 128;

/// The search for `text`. Blank words ask for the trending ones, as the web
/// client does. `None` for words that carry a control character or are too long
/// (the limit is [`MAX_QUERY_CHARS`] characters).
pub fn gif_search(text: &str) -> Option<Query> {
    let trending = text.trim().is_empty();
    let words = if trending { "" } else { search_text(text)? };
    debug_assert!(words.chars().count() <= MAX_QUERY_CHARS);
    Some(Query::new(
        GIF_DOC_ID,
        "CometAnimatedImagePickerSearchResultsRootQuery",
        json!({
            "media_height": GIF_EDGE,
            "media_width": GIF_EDGE,
            "query_type": if trending { "TRENDING" } else { "SEARCH" },
            "result_types": ["ANIMATION"],
            "scale": 1,
            "search_interface": "MESSENGER_INTERFACE",
            "search_query": words,
        }),
    ))
}

/// What a file is, as far as the answer says. The bytes are looked at again
/// before anything is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GifKind {
    Gif,
    Mp4,
    Webp,
}

impl GifKind {
    /// Whether an image view can play it.
    pub fn plays_as_picture(self) -> bool {
        matches!(self, Self::Gif | Self::Webp)
    }

    /// Whether it can be sent as an attachment.
    pub fn sendable(self) -> bool {
        matches!(self, Self::Gif | Self::Mp4)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GifFile {
    pub kind: GifKind,
    /// An `https` link. Not checked against the download rules here.
    pub url: String,
    pub width: u32,
    pub height: u32,
    /// Its size as the answer states it, or 0 when it did not.
    pub bytes: u64,
}

impl GifFile {
    /// Smaller first; a size that is not known counts as the largest.
    fn rank(&self) -> (u64, u64) {
        let size = if self.bytes == 0 { u64::MAX } else { self.bytes };
        (size, u64::from(self.width) * u64::from(self.height))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Gif {
    pub id: String,
    /// One line of plain text, or empty.
    pub title: String,
    pub files: Vec<GifFile>,
}

impl Gif {
    /// The smallest moving file an image view can play, and no larger than a
    /// preview may be.
    pub fn preview(&self) -> Option<&GifFile> {
        self.files
            .iter()
            .filter(|file| file.kind.plays_as_picture() && file.bytes <= MAX_PREVIEW_BYTES)
            .min_by_key(|file| file.rank())
    }

    /// The smallest file of the kind a route prefers, else of the other. An
    /// encrypted chat takes a video that plays as a GIF, so it prefers an MP4;
    /// a plain one takes a GIF as it is.
    pub fn for_sending(&self, prefer_video: bool) -> Option<&GifFile> {
        let wanted = if prefer_video { GifKind::Mp4 } else { GifKind::Gif };
        let smallest = |kind: GifKind| {
            self.files
                .iter()
                .filter(|file| file.kind == kind)
                .min_by_key(|file| file.rank())
        };
        smallest(wanted).or_else(|| {
            smallest(match wanted {
                GifKind::Mp4 => GifKind::Gif,
                _ => GifKind::Mp4,
            })
        })
    }
}

/// A number written as a number or as a string.
fn whole(value: Option<&Value>) -> Option<u64> {
    match value? {
        Value::Number(number) => number.as_u64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

fn identifier(value: Option<&Value>) -> Option<String> {
    let text = match value? {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    (!text.is_empty()
        && text.len() <= MAX_ID_BYTES
        && text.chars().all(|c| !c.is_control() && !c.is_whitespace()))
    .then_some(text)
}

fn https(value: Option<&Value>) -> Option<String> {
    value?
        .as_str()
        .filter(|url| {
            url.len() <= MAX_URL_BYTES
                && url.starts_with("https://")
                && !url.chars().any(|c| c.is_control() || c.is_whitespace())
        })
        .map(str::to_owned)
}

/// The kind a word names: a format such as `GIF`, a type such as `image/gif`.
fn named(text: &str) -> Option<GifKind> {
    let text = text.to_ascii_lowercase();
    if text.contains("mp4") {
        Some(GifKind::Mp4)
    } else if text.contains("webp") {
        Some(GifKind::Webp)
    } else if text.contains("gif") {
        Some(GifKind::Gif)
    } else {
        None
    }
}

fn from_link(url: &str) -> Option<GifKind> {
    let path = url.split(['?', '#']).next()?;
    let (_, extension) = path.rsplit_once('.')?;
    match extension.to_ascii_lowercase().as_str() {
        "gif" => Some(GifKind::Gif),
        "mp4" => Some(GifKind::Mp4),
        "webp" => Some(GifKind::Webp),
        _ => None,
    }
}

/// One file of the answer: `format` and `mime_type` are what the two shapes
/// call their kind.
fn file(value: &Value) -> Option<GifFile> {
    let url = https(value.get("url"))?;
    let kind = value
        .get("format")
        .and_then(Value::as_str)
        .and_then(named)
        .or_else(|| value.get("mime_type").and_then(Value::as_str).and_then(named))
        .or_else(|| from_link(&url))?;
    let side = |name: &str| match whole(value.get(name)) {
        None => Some(0),
        Some(side) if side <= MAX_SIDE => Some(side as u32),
        Some(_) => None,
    };
    let bytes = whole(value.get("size_bytes")).unwrap_or(0);
    (bytes <= MAX_GIF_BYTES).then_some(GifFile {
        kind,
        url,
        width: side("width")?,
        height: side("height")?,
        bytes,
    })
}

fn entry(result: &Value) -> Option<Gif> {
    let id = identifier(result.get("result_id")).or_else(|| identifier(result.get("app_fbid")))?;
    let source = result.get("source");
    let mut files: Vec<GifFile> = Vec::new();
    let listed = result.get("media").and_then(Value::as_array).into_iter().flatten();
    for value in listed.chain(source) {
        if let Some(found) = file(value)
            && files.len() < MAX_GIF_FILES
            && !files.iter().any(|known| known.url == found.url)
        {
            files.push(found);
        }
    }
    let gif = Gif {
        id,
        title: label(source.and_then(|source| source.get("title"))),
        files,
    };
    // One that cannot be shown, or cannot be sent, is no use to a person.
    (gif.preview().is_some() && gif.for_sending(true).is_some()).then_some(gif)
}

/// The GIFs of an answer, each once, in the order given. `None` when the
/// answer is not one.
pub fn parse_gif_search(body: &[u8]) -> Option<Vec<Gif>> {
    let data = data(body)?;
    let groups = data.0.get("comet_external_media")?.get("result_group")?;
    let single = std::slice::from_ref(groups);
    let groups = match groups {
        Value::Array(list) => list.as_slice(),
        Value::Object(_) => single,
        _ => return None,
    };
    let mut seen = std::collections::HashSet::new();
    Some(
        groups
            .iter()
            .filter_map(|group| group.get("results")?.as_array())
            .flatten()
            .filter_map(entry)
            .filter(|gif| seen.insert(gif.id.clone()))
            .take(MAX_GIFS)
            .collect(),
    )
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

    fn media(format: &str, url: &str, bytes: u64) -> Value {
        json!({"format": format, "width": 200, "height": 150, "size_bytes": bytes,
            "duration_ms": 900, "url": url, "label": "x"})
    }

    fn result(id: &str, title: &str, files: Vec<Value>) -> Value {
        json!({"app_fbid": "991", "result_id": id, "result_type": "ANIMATION",
            "source": {"mime_type": "image/gif", "width": 480, "height": 360, "size_bytes": 2_000_000,
                "duration_ms": 900, "url": format!("https://media1.giphy.com/{id}/giphy.gif"),
                "tags": ["cat"], "title": title, "gif_source": "GIPHY"},
            "media": files, "result_next_cursor": "c"})
    }

    fn group(results: Vec<Value>) -> Vec<u8> {
        answer(json!({"comet_external_media": {"result_group": [{"results": results}]}}))
    }

    #[test]
    fn the_query_is_the_web_clients_and_blank_words_ask_for_the_trending() {
        let search = gif_search("  a \"quoted\" word ").unwrap();
        assert_eq!(search.doc_id, "23910503388569859");
        assert_eq!(
            search.friendly_name,
            "CometAnimatedImagePickerSearchResultsRootQuery"
        );
        assert_eq!(
            variables(&search),
            json!({"media_height": 200, "media_width": 200, "query_type": "SEARCH",
                "result_types": ["ANIMATION"], "scale": 1,
                "search_interface": "MESSENGER_INTERFACE", "search_query": "a \"quoted\" word"})
        );
        for blank in ["", "   ", "\t "] {
            let trending = variables(&gif_search(blank).unwrap());
            assert_eq!(trending["query_type"], "TRENDING");
            assert_eq!(trending["search_query"], "");
            assert_eq!(trending["search_interface"], "MESSENGER_INTERFACE");
        }
        for refused in ["a\nb", "a\u{7}", &"x".repeat(MAX_QUERY_CHARS + 1)] {
            assert!(gif_search(refused).is_none(), "{refused:?}");
        }
        assert!(gif_search(&"x".repeat(MAX_QUERY_CHARS)).is_some());
    }

    #[test]
    fn an_answer_gives_each_gif_with_its_title_and_files() {
        let body = group(vec![
            result(
                "g1",
                "Cat\nloaf\t",
                vec![
                    media("GIF", "https://media2.giphy.com/g1/200.gif", 400_000),
                    media("MP4", "https://media2.giphy.com/g1/200.mp4", 90_000),
                    media("WEBP", "https://media2.giphy.com/g1/200.webp", 150_000),
                ],
            ),
            result("g2", "", vec![media("GIF", "https://scontent.xx.fbcdn.net/g2.gif", 10)]),
        ]);
        let found = parse_gif_search(&body).unwrap();
        assert_eq!(found.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["g1", "g2"]);
        assert_eq!(found[0].title, "Cat loaf");
        assert_eq!(found[1].title, "");
        // Three listed files and the source, each with its kind.
        assert_eq!(found[0].files.len(), 4);
        assert_eq!(found[0].files[1].kind, GifKind::Mp4);
        assert_eq!(found[0].files[3].kind, GifKind::Gif);
        assert_eq!((found[0].files[0].width, found[0].files[0].height), (200, 150));
        // The smallest file that plays as a picture, and the smallest of each kind to send.
        assert_eq!(found[0].preview().unwrap().url, "https://media2.giphy.com/g1/200.webp");
        assert_eq!(found[0].for_sending(true).unwrap().url, "https://media2.giphy.com/g1/200.mp4");
        assert_eq!(found[0].for_sending(false).unwrap().url, "https://media2.giphy.com/g1/200.gif");
    }

    #[test]
    fn a_route_falls_back_to_the_other_kind_of_file() {
        let only_gif = result("a", "", vec![]);
        let found = parse_gif_search(&group(vec![only_gif])).unwrap();
        assert_eq!(found[0].files.len(), 1);
        assert_eq!(found[0].for_sending(true).unwrap().kind, GifKind::Gif);
        let video_and_picture = result(
            "b",
            "",
            vec![media("MP4", "https://i.giphy.com/b.mp4", 5), media("WEBP", "https://i.giphy.com/b.webp", 9)],
        );
        let mut value = video_and_picture;
        value["source"] = Value::Null;
        let found = parse_gif_search(&group(vec![value])).unwrap();
        assert_eq!(found[0].for_sending(false).unwrap().kind, GifKind::Mp4);
        assert_eq!(found[0].preview().unwrap().kind, GifKind::Webp);
    }

    #[test]
    fn kinds_come_from_the_format_then_the_type_then_the_link() {
        let kind = |value: Value| file(&value).map(|f| f.kind);
        assert_eq!(kind(json!({"format": "mp4", "url": "https://a.test/x.gif"})), Some(GifKind::Mp4));
        assert_eq!(kind(json!({"mime_type": "image/webp", "url": "https://a.test/x"})), Some(GifKind::Webp));
        assert_eq!(kind(json!({"url": "https://a.test/x.GIF?sig=1#f"})), Some(GifKind::Gif));
        assert_eq!(kind(json!({"format": "WEBM", "url": "https://a.test/x.webm"})), None);
        assert_eq!(kind(json!({"url": "https://a.test/x"})), None);
    }

    #[test]
    fn entries_without_an_id_a_safe_link_or_a_usable_file_are_left_out() {
        let good = media("GIF", "https://media1.giphy.com/ok.gif", 1000);
        let mut no_id = result("n", "", vec![good.clone()]);
        no_id["result_id"] = Value::Null;
        no_id["app_fbid"] = json!({"x": 1});
        let mut numeric = result("n", "", vec![good.clone()]);
        numeric["result_id"] = Value::Null;
        numeric["app_fbid"] = json!(4242);
        let mut spaced = result("two words", "", vec![good.clone()]);
        spaced["app_fbid"] = Value::Null;
        let mut plain_source = result("p", "", vec![media("GIF", "http://media1.giphy.com/p.gif", 5)]);
        plain_source["source"]["url"] = json!("http://media1.giphy.com/p/source.gif");
        let mut scheme = result("s", "", vec![media("GIF", "ftp://a.test/s.gif", 5)]);
        scheme["source"] = Value::Null;
        let mut blank = result("w", "", vec![media("GIF", "https://a.test/w .gif", 5)]);
        blank["source"] = Value::Null;
        let mut long = result("l", "", vec![media("GIF", &format!("https://a.test/{}.gif", "x".repeat(2100)), 5)]);
        long["source"] = Value::Null;
        let mut huge = result("h", "", vec![media("GIF", "https://a.test/h.gif", MAX_GIF_BYTES + 1)]);
        huge["source"] = Value::Null;
        let mut wide = result("d", "", vec![json!({"format": "GIF", "width": 99999, "url": "https://a.test/d.gif"})]);
        wide["source"] = Value::Null;
        let mut stills = result("t", "", vec![media("PNG", "https://a.test/t.png", 5)]);
        stills["source"] = Value::Null;
        let mut only_video = result("v", "", vec![media("MP4", "https://a.test/v.mp4", 5)]);
        only_video["source"] = Value::Null;
        let body = group(vec![
            no_id, numeric, spaced, plain_source, scheme, blank, long, huge, wide, stills, only_video,
            json!(null), json!("text"), json!({"result_id": "e"}),
        ]);
        let found = parse_gif_search(&body).unwrap();
        assert_eq!(found.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["4242"]);
    }

    #[test]
    fn a_missing_field_costs_only_what_it_says() {
        let bare = json!({"result_id": "m", "media": [{"format": "GIF", "url": "https://a.test/m.gif"}]});
        let found = parse_gif_search(&group(vec![bare])).unwrap();
        assert_eq!(found[0].title, "");
        assert_eq!(found[0].files[0].bytes, 0);
        assert_eq!((found[0].files[0].width, found[0].files[0].height), (0, 0));
        // Sizes and sides written as strings are read; a size that is not known ranks last.
        let strings = json!({"result_id": "k", "media": [
            {"format": "GIF", "url": "https://a.test/unknown.gif"},
            {"format": "GIF", "url": "https://a.test/k.gif", "size_bytes": "700", "width": "20", "height": 10}]});
        let found = parse_gif_search(&group(vec![strings])).unwrap();
        assert_eq!(found[0].preview().unwrap().url, "https://a.test/k.gif");
        assert_eq!(found[0].preview().unwrap().width, 20);
    }

    #[test]
    fn a_preview_larger_than_the_grid_takes_is_not_one() {
        let big = json!({"result_id": "b", "media": [
            {"format": "GIF", "url": "https://a.test/b.gif", "size_bytes": MAX_PREVIEW_BYTES + 1},
            {"format": "MP4", "url": "https://a.test/b.mp4", "size_bytes": 5}]});
        assert!(parse_gif_search(&group(vec![big])).unwrap().is_empty());
    }

    #[test]
    fn counts_are_bounded_and_each_gif_comes_once() {
        let many: Vec<Value> = (0..MAX_GIFS + 25)
            .map(|n| {
                let mut one = result(&format!("id{n}"), "", vec![]);
                one["source"]["url"] = json!(format!("https://a.test/{n}.gif"));
                one
            })
            .collect();
        let found = parse_gif_search(&group(many)).unwrap();
        assert_eq!(found.len(), MAX_GIFS);
        let twice = result("same", "", vec![]);
        let found = parse_gif_search(&group(vec![twice.clone(), twice])).unwrap();
        assert_eq!(found.len(), 1);
        // Files of one GIF are bounded too, and a link is kept once.
        let files: Vec<Value> = (0..MAX_GIF_FILES + 5)
            .map(|n| media("GIF", &format!("https://a.test/{n}.gif"), 10 + n as u64))
            .chain([media("MP4", "https://a.test/0.gif", 1)])
            .collect();
        let found = parse_gif_search(&group(vec![result("f", "", files)])).unwrap();
        assert_eq!(found[0].files.len(), MAX_GIF_FILES);
        let long = "t".repeat(500);
        let found = parse_gif_search(&group(vec![result("t", &long, vec![])])).unwrap();
        assert!(found[0].title.chars().count() <= 80);
        let long_id = "i".repeat(MAX_ID_BYTES + 1);
        let mut named = result(&long_id, "", vec![]);
        named["app_fbid"] = Value::Null;
        assert!(parse_gif_search(&group(vec![named])).unwrap().is_empty());
    }

    #[test]
    fn groups_may_be_several_or_one_and_may_be_empty() {
        let two = answer(json!({"comet_external_media": {"result_group": [
            {"results": [result("a", "", vec![])]}, {"results": null}, {"x": 1},
            {"results": [result("b", "", vec![])]}]}}));
        assert_eq!(parse_gif_search(&two).unwrap().len(), 2);
        let one = answer(json!({"comet_external_media": {"result_group": {"results": [result("c", "", vec![])]}}}));
        assert_eq!(parse_gif_search(&one).unwrap().len(), 1);
        let none = answer(json!({"comet_external_media": {"result_group": []}}));
        assert_eq!(parse_gif_search(&none), Some(Vec::new()));
        let empty = answer(json!({"comet_external_media": {"result_group": [{"results": []}]}}));
        assert_eq!(parse_gif_search(&empty), Some(Vec::new()));
    }

    #[test]
    fn a_streamed_answer_is_read_from_its_first_line() {
        let mut body = group(vec![result("a", "", vec![])]);
        body.extend_from_slice(b"\n{\"label\":\"later\"}");
        assert_eq!(parse_gif_search(&body).unwrap().len(), 1);
    }

    #[test]
    fn an_answer_of_another_shape_or_an_error_reads_as_nothing() {
        let errors = json!({"errors": [{"message": "no", "code": 1675030}], "data": null});
        for body in [
            answer(json!({})),
            answer(json!(null)),
            answer(json!({"comet_external_media": null})),
            answer(json!({"comet_external_media": {}})),
            answer(json!({"comet_external_media": {"result_group": "x"}})),
            answer(json!({"sticker_search": {"sticker_results": {"edges": []}}})),
            b"<html>".to_vec(),
            b"for (;;);{}".to_vec(),
            errors.to_string().into_bytes(),
            Vec::new(),
        ] {
            assert!(parse_gif_search(&body).is_none(), "{:?}", String::from_utf8_lossy(&body));
        }
        assert!(parse_gif_search(&vec![b' '; super::super::catalog::MAX_ANSWER_BYTES + 1]).is_none());
    }
}
