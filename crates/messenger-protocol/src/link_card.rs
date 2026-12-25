//! Rules for the addresses and text of link cards. Both come from whoever sent the message, so
//! they are hostile input: an address is kept only when it is plain `http` or `https` without
//! credentials or hidden characters, and the host shown for it is read from the address that will
//! be opened, never from what the sender says the source is.
//!
//! Nothing here contacts anything. All limits are implementation choices.

use core::fmt;

use reqwest::Url;

/// Longest address kept, after normalising.
pub const MAX_URL_BYTES: usize = 4_096;
/// Longest address looked at. A redirector wraps the real one, percent-encoded.
const MAX_RAW_URL_BYTES: usize = 8_192;
pub const MAX_TITLE_CHARS: usize = 200;
pub const MAX_SUBTITLE_CHARS: usize = 300;
/// Longest card content read.
pub const MAX_CONTENT_BYTES: usize = 256 * 1024;
/// Most parts of a card content looked at.
const MAX_PARTS: usize = 2_000;
/// How many redirectors are peeled off one inside another.
const MAX_REDIRECTS: usize = 3;

/// Hosts whose `/l.php?u=` page only forwards to another address.
const REDIRECT_HOSTS: [&str; 8] = [
    "l.facebook.com",
    "lm.facebook.com",
    "www.facebook.com",
    "m.facebook.com",
    "facebook.com",
    "l.messenger.com",
    "www.messenger.com",
    "l.instagram.com",
];

/// An address that may be opened, and the host it leads to.
#[derive(Clone, PartialEq, Eq)]
pub struct Address {
    /// Normalised: ASCII, with an international host name as punycode.
    pub url: String,
    pub host: String,
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Address").finish_non_exhaustive()
    }
}

/// What a card shows. `url` and `host` are both empty for a card without a usable address.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Card {
    /// A shared post, reel or story rather than a link.
    pub shared: bool,
    pub title: String,
    pub subtitle: String,
    pub url: String,
    pub host: String,
}

impl fmt::Debug for Card {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Card").field("shared", &self.shared).finish_non_exhaustive()
    }
}

/// Characters that break a line, hide, or reorder what is around them.
fn hidden(c: char) -> bool {
    c.is_control()
        || c.is_whitespace()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{2069}' | '\u{feff}')
}

/// One address as the sender wrote it, checked but with any redirector still around it.
fn parse(raw: &str) -> Option<Url> {
    if raw.len() > MAX_RAW_URL_BYTES || raw.chars().any(hidden) {
        return None;
    }
    // The parser also accepts "http:host" and "https:\\host". Only the ordinary spelling is taken.
    let start = raw.get(..8).unwrap_or(raw).to_ascii_lowercase();
    if !start.starts_with("http://") && !start.starts_with("https://") {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    let usable = matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| !host.is_empty())
        && url.as_str().len() <= MAX_URL_BYTES;
    usable.then_some(url)
}

/// The address a redirector forwards to, when it is one and names an acceptable address.
fn forwarded(url: &Url) -> Option<Url> {
    let host = url.host_str()?;
    if url.path() != "/l.php" || !REDIRECT_HOSTS.contains(&host) || url.port().is_some() {
        return None;
    }
    let mut targets = url.query_pairs().filter(|(name, _)| name == "u");
    let (_, target) = targets.next()?;
    // Two targets are not a well-formed redirect.
    if targets.next().is_some() {
        return None;
    }
    parse(&target)
}

/// The address to open for `raw`, with Facebook's redirector taken off when it is well formed.
/// `None` for anything that must not be opened.
pub fn address(raw: &str) -> Option<Address> {
    let mut url = if raw.starts_with("/l.php?") {
        parse(&format!("https://www.facebook.com{raw}"))?
    } else {
        parse(raw)?
    };
    for _ in 0..MAX_REDIRECTS {
        match forwarded(&url) {
            Some(next) => url = next,
            None => break,
        }
    }
    let host = url.host_str()?.to_owned();
    Some(Address { url: url.into(), host })
}

/// Card text: no control or bidirectional override characters, single spaces, a bounded length.
pub fn clean(raw: &str, limit: usize) -> String {
    let mut out = String::new();
    let mut length = 0;
    let mut space = false;
    // Marks and joiners stay: they are part of ordinary right-to-left text and emoji.
    for c in raw.chars().filter(|c| !matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        if c.is_whitespace() || c.is_control() {
            space = length > 0;
            continue;
        }
        if length + usize::from(space) >= limit {
            out.push('…');
            break;
        }
        if space {
            out.push(' ');
            length += 1;
            space = false;
        }
        out.push(c);
        length += 1;
    }
    out
}

/// Builds a card from the sender's fields. Each list is in order of preference. `None` when
/// nothing is left to show: no title, no subtitle and no address that may be opened.
pub fn card(shared: bool, titles: &[Option<&str>], subtitles: &[Option<&str>], urls: &[Option<&str>]) -> Option<Card> {
    let pick = |values: &[Option<&str>], limit: usize, not: &str| {
        values.iter().flatten().map(|value| clean(value, limit)).find(|value| !value.is_empty() && value != not)
    };
    let title = pick(titles, MAX_TITLE_CHARS, "").unwrap_or_default();
    let subtitle = pick(subtitles, MAX_SUBTITLE_CHARS, &title).unwrap_or_default();
    let target = urls.iter().flatten().find_map(|value| address(value));
    if title.is_empty() && subtitle.is_empty() && target.is_none() {
        return None;
    }
    let (url, host) = target.map(|a| (a.url, a.host)).unwrap_or_default();
    Some(Card { shared, title, subtitle, url, host })
}

/// Reads the JSON that says what a card shows: its text, the address it opens and the address of
/// its picture, which is empty when there is none. The names are those the web client reads when
/// it exports a chat. Parts nearer the top are taken first. `None` when nothing can be shown.
pub fn content(raw: &str) -> Option<(Card, String)> {
    use serde_json::Value;
    if raw.len() > MAX_CONTENT_BYTES {
        return None;
    }
    let root: Value = serde_json::from_str(raw).ok()?;
    let mut parts = std::collections::VecDeque::from([&root]);
    let mut found: [Vec<&str>; 6] = Default::default();
    let (mut urls, mut picture, mut seen) = (Vec::new(), "", 0);
    while let Some(part) = parts.pop_front() {
        seen += 1;
        if seen > MAX_PARTS {
            break;
        }
        match part {
            Value::Array(items) => parts.extend(items),
            Value::Object(fields) => {
                let text = |name: &str| fields.get(name).and_then(Value::as_str).map(str::trim).filter(|text| !text.is_empty());
                let names = ["title", "subtitle", "caption_body_text", "source_text", "footer_title", "preheader_text"];
                for (list, name) in found.iter_mut().zip(names) {
                    list.extend(text(name));
                }
                urls.extend(text("action_url"));
                let image = text("mime_type").is_none_or(|kind| kind.starts_with("image/"));
                if picture.is_empty() && image {
                    picture = text("url").or_else(|| text("url_fallback")).unwrap_or_default();
                }
                // The sharing site's own mark is not the card's picture.
                parts.extend(fields.iter().filter(|(name, _)| *name != "favicon").map(|(_, value)| value));
            }
            _ => {}
        }
    }
    let [titles, under @ ..] = found;
    let titles: Vec<_> = titles.into_iter().map(Some).collect();
    let under: Vec<_> = under.into_iter().flatten().map(Some).collect();
    let urls: Vec<_> = urls.into_iter().map(Some).collect();
    let picture = if picture.starts_with("https://") && picture.len() <= MAX_URL_BYTES { picture } else { "" };
    match card(true, &titles, &under, &urls) {
        Some(card) => Some((card, picture.to_owned())),
        None => (!picture.is_empty()).then(|| (Card { shared: true, ..Card::default() }, picture.to_owned())),
    }
}

/// What the server is asked with for a shared post's content: the parameters inside the
/// reference, or all of it when it names none, exactly as they were written.
pub fn asked_with(reference: &str) -> Option<String> {
    use serde_json::value::RawValue;
    let whole: &RawValue = serde_json::from_str(reference).ok()?;
    let fields: std::collections::HashMap<String, &RawValue> = serde_json::from_str(reference).unwrap_or_default();
    let inner = fields.get("fetch_params").copied().filter(|value| value.get() != "null");
    Some(inner.unwrap_or(whole).get().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_web_addresses_are_kept_and_the_host_is_the_real_one() {
        // (sent, opened, shown host)
        let kept = [
            ("https://example.org/a?b=1#c", "https://example.org/a?b=1#c", "example.org"),
            ("HTTP://Example.ORG", "http://example.org/", "example.org"),
            // Look-alikes are shown for what they are.
            ("https://example.org.evil.example/x", "https://example.org.evil.example/x", "example.org.evil.example"),
            ("https://evil.example/https://example.org", "https://evil.example/https://example.org", "evil.example"),
            // A Cyrillic "а" becomes punycode.
            ("https://ex\u{430}mple.org/", "https://xn--exmple-4nf.org/", "xn--exmple-4nf.org"),
            // A backslash is a slash to the parser, so the host is the first name.
            ("https://example.org\\@evil.example/", "https://example.org/@evil.example/", "example.org"),
            ("https://example.org:8443/p", "https://example.org:8443/p", "example.org"),
        ];
        for (sent, opened, host) in kept {
            let found = address(sent).unwrap_or_else(|| panic!("{sent}"));
            assert_eq!((found.url.as_str(), found.host.as_str()), (opened, host), "{sent}");
        }
        let long = format!("https://example.org/{}", "a".repeat(MAX_URL_BYTES));
        let refused = [
            "", "example.org", "//example.org/a", "/reel/1", "javascript:alert(1)", "file:///etc/passwd",
            "intent://example.org#Intent;end", "fb://profile/1", "mailto:a@example.org", "data:text/html,x",
            "https:example.org", "https:\\\\example.org", " https://example.org", "https://example.org/a b",
            "https://user@example.org/", "https://example.org@evil.example/", "https://user:secret@example.org/",
            "https://example.org/\n", "https://example.org/\u{0}", "https://example.org/\u{202e}gpj.exe",
            "https://exam\u{200b}ple.org/", "https://example.org/\u{2066}x", "https://",
            long.as_str(),
        ];
        for sent in refused {
            assert_eq!(address(sent), None, "{sent:?}");
        }
    }

    #[test]
    fn the_redirector_is_removed_only_when_it_is_well_formed() {
        let wrapped = "https://l.facebook.com/l.php?u=https%3A%2F%2Fexample.org%2Fpage%3Fa%3D1%26b%3D2&h=synthetic";
        let target = "https://example.org/page?a=1&b=2";
        assert_eq!(address(wrapped).unwrap().url, target);
        assert_eq!(address("/l.php?u=https%3A%2F%2Fexample.org%2F&h=x").unwrap().url, "https://example.org/");
        // One redirector inside another.
        let nested = "https://lm.facebook.com/l.php?u=https%3A%2F%2Fl.messenger.com%2Fl.php%3Fu%3Dhttps%253A%252F%252Fexample.org%252F";
        assert_eq!(address(nested).unwrap().url, "https://example.org/");
        // Beyond the depth limit the last redirector is kept, and is the host that shows.
        let mut deep = "https://example.org/".to_owned();
        for _ in 0..5 {
            let mut url = Url::parse("https://l.facebook.com/l.php").unwrap();
            url.query_pairs_mut().append_pair("u", &deep);
            deep = url.into();
        }
        assert_eq!(address(&deep).unwrap().host, "l.facebook.com");
        // Anything else keeps the address as sent.
        let kept = [
            "https://l.facebook.com/l.php?h=x",
            "https://l.facebook.com/l.php?u=javascript%3Aalert(1)",
            "https://l.facebook.com/l.php?u=https%3A%2F%2Fuser%40example.org%2F",
            "https://l.facebook.com/l.php?u=https%3A%2F%2Fexample.org%2F%0Ax",
            "https://l.facebook.com/l.php?u=https%3A%2F%2Fa.example%2F&u=https%3A%2F%2Fb.example%2F",
            "https://l.facebook.com/other?u=https%3A%2F%2Fexample.org%2F",
            "https://l.facebook.com.evil.example/l.php?u=https%3A%2F%2Fexample.org%2F",
            "https://evil.example/l.php?u=https%3A%2F%2Fexample.org%2F",
        ];
        for sent in kept {
            let found = address(sent).unwrap_or_else(|| panic!("{sent}"));
            assert_eq!(found.url, sent);
            assert_eq!(found.host, Url::parse(sent).unwrap().host_str().unwrap());
        }
    }

    #[test]
    fn text_loses_overrides_and_line_breaks_and_is_bounded() {
        let built = card(false, &[Some("  "), Some("a\u{202e}b\n\tc\u{0}  ")], &[Some("abc"), Some("مرحبا \u{200f}👩\u{200d}💻")], &[]).unwrap();
        assert_eq!(built.title, "ab c");
        assert_eq!(built.subtitle, "abc");
        let built = card(false, &[Some("same")], &[Some("same"), Some("مرحبا \u{200f}👩\u{200d}💻")], &[]).unwrap();
        assert_eq!(built.subtitle, "مرحبا \u{200f}👩\u{200d}💻");
        let built = card(true, &[Some(&"é".repeat(500))], &[Some(&"w ".repeat(500))], &[]).unwrap();
        assert_eq!(built.title.chars().count(), MAX_TITLE_CHARS + 1);
        assert!(built.title.ends_with('…'));
        assert!(built.subtitle.chars().count() <= MAX_SUBTITLE_CHARS + 1);
        assert!(built.url.is_empty() && built.host.is_empty() && built.shared);
    }

    #[test]
    fn a_card_needs_text_or_a_usable_address() {
        assert_eq!(card(true, &[None, Some("\u{202e}")], &[Some("\n")], &[Some("fb://x")]), None);
        let only_address = card(false, &[], &[], &[Some("fb://x"), Some("https://example.org/")]).unwrap();
        assert_eq!(only_address.host, "example.org");
        assert!(!format!("{:?}", card(false, &[Some("private")], &[], &[])).contains("private"));
    }

    #[test]
    fn a_cards_content_gives_its_words_address_and_picture() {
        let raw = r#"{"templates":[{"header":{"title":"Synthetic Page","image":{"url":"https://scontent.xx.fbcdn.net/small.jpg"}},
            "favicon":{"url":"https://example.org/mark.png","mime_type":"image/png"},"title":"  A\nreel ",
            "media":[{"url":"https://scontent.xx.fbcdn.net/v.mp4","mime_type":"video/mp4"},{"url":"https://scontent.xx.fbcdn.net/p.jpg","mime_type":"image/jpeg"}],
            "caption_body_text":"Words","default_cta":{"action_url":"https://www.facebook.com/reel/1/"},
            "ctas":[{"action_url":"https://example.org/later"}]}]}"#;
        let (card, picture) = content(raw).unwrap();
        assert!(card.shared);
        assert_eq!((card.title.as_str(), card.subtitle.as_str(), card.url.as_str()), ("A reel", "Words", "https://www.facebook.com/reel/1/"));
        assert!(picture.ends_with(".jpg"));
        let (card, picture) = content(r#"{"image":{"url":"http://example.org/p.jpg"},"title":"Only"}"#).unwrap();
        assert_eq!((card.title.as_str(), picture.as_str()), ("Only", ""));
        let (card, picture) = content(r#"{"url":"https://scontent.xx.fbcdn.net/p.jpg"}"#).unwrap();
        assert_eq!((card, picture.is_empty()), (Card { shared: true, ..Card::default() }, false));
        for nothing in ["", "no", "{}", "[]", r#"{"title":" ","action_url":"javascript:x"}"#, r#"{"favicon":{"title":"x"}}"#] {
            assert_eq!(content(nothing), None, "{nothing}");
        }
        assert_eq!(content(&format!("\"{}\"", "x".repeat(MAX_CONTENT_BYTES))), None);
    }

    #[test]
    fn the_server_is_asked_with_the_parameters_as_written() {
        let asked = |raw| asked_with(raw);
        assert_eq!(asked(r#"{"v":1,"fetch_params":{"b":12345678901234567890123,"a":"x"}}"#).as_deref(), Some(r#"{"b":12345678901234567890123,"a":"x"}"#));
        assert_eq!(asked(r#"{"b":1,"a":2}"#).as_deref(), Some(r#"{"b":1,"a":2}"#));
        assert_eq!(asked(r#"{"fetch_params":null,"a":2}"#).as_deref(), Some(r#"{"fetch_params":null,"a":2}"#));
        assert_eq!(asked("not json"), None);
    }
}
