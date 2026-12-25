//! What a web page says of itself, for the card sent along with a link in an encrypted chat.
//!
//! No server can make that card there, so the phone opens the page, as Messenger's own app does
//! while the link is still in the message box. The site sees what any visit shows it. Nothing of
//! the account goes along: no cookie, no referrer, no name.
//!
//! The page is hostile input. Only public addresses are visited, checked again at every redirect
//! and on what a name resolves to, so a page cannot have this phone knock on its own network.
//! Limits are implementation choices.

use reqwest::{
    Url,
    blocking::{Client, Response},
    dns::{Addrs, Name, Resolve, Resolving},
    header::{ACCEPT, ACCEPT_LANGUAGE, CONTENT_TYPE},
    redirect::Policy,
};
use std::{
    io::{self, Read},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs},
    sync::Arc,
    time::Duration,
};

/// Most of a page read. What describes it stands in its head.
const MAX_PAGE: usize = 2 * 1024 * 1024;
pub const MAX_PICTURE: usize = 8 * 1024 * 1024;
const MAX_REDIRECTS: usize = 6;
const TIMEOUT: Duration = Duration::from_secs(10);
/// Longest text taken from one tag, before it is cleaned and cut for the card.
const MAX_VALUE: usize = 4096;
/// Says what this is, and not whose. Video, music and photo sites describe their pages to such a
/// reader and send a browser a program instead (compared on 2026-12-26).
const AGENT: &str = "Mozilla/5.0 (compatible; LinkPreview/1.0)";

/// What a page says of itself. Any of these may be empty.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Page {
    pub title: String,
    pub description: String,
    /// Where its picture is.
    pub picture: String,
}

impl std::fmt::Debug for Page {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Page").finish_non_exhaustive()
    }
}

fn public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, c, _] = ip.octets();
    !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_multicast() || ip.is_broadcast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || a == 100 && (64..128).contains(&b)
        || a == 198 && (b == 18 || b == 19)
        || a == 192 && b == 0 && c == 0)
}

fn public_v6(ip: Ipv6Addr) -> bool {
    let part = ip.segments();
    let tail = Ipv4Addr::from((u32::from(part[6]) << 16) | u32::from(part[7]));
    if let Some(v4) = ip.to_ipv4_mapped() {
        return public_v4(v4);
    }
    match part[0] {
        // A mobile network without IPv4 reaches it through this prefix.
        0x64 => part[1] == 0xff9b && part[2..6] == [0; 4] && public_v4(tail),
        // 6to4 and Teredo carry an IPv4 address inside.
        0x2002 => public_v4(Ipv4Addr::from((u32::from(part[1]) << 16) | u32::from(part[2]))),
        0x2001 if part[1] == 0 || part[1] == 0xdb8 => false,
        first => first & 0xe000 == 0x2000,
    }
}

/// Whether an address is on the open internet rather than this phone or its network.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        IpAddr::V6(ip) => public_v6(ip),
    }
}

/// Names of nothing but public addresses.
struct PublicNames;

impl Resolve for PublicNames {
    fn resolve(&self, name: Name) -> Resolving {
        let found = (name.as_str(), 0).to_socket_addrs().map(|all| all.filter(|at| public(at.ip())).collect::<Vec<SocketAddr>>());
        Box::pin(std::future::ready(match found {
            Ok(all) if !all.is_empty() => Ok(Box::new(all.into_iter()) as Addrs),
            Ok(_) => Err(io::Error::other("not a public address").into()),
            Err(error) => Err(error.into()),
        }))
    }
}

/// A page's own address may be visited: ordinary web, no login in it, not a private number.
/// Names are looked at when they are resolved.
fn visitable(url: &Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.username().is_empty()
        && url.password().is_none()
        && url.host_str().is_some_and(|host| match host.trim_matches(['[', ']']).parse() {
            // Every other way to write a number was already turned into this one.
            Ok(ip) => public(ip),
            Err(_) => host.trim_end_matches('.').contains('.'),
        })
}

fn client() -> Option<Client> {
    Client::builder()
        .user_agent(AGENT)
        .no_proxy()
        .referer(false)
        .retry(reqwest::retry::never())
        .dns_resolver(Arc::new(PublicNames))
        .redirect(Policy::custom(|next| {
            if next.previous().len() > MAX_REDIRECTS || !visitable(next.url()) { next.stop() } else { next.follow() }
        }))
        .connect_timeout(Duration::from_secs(5))
        .timeout(TIMEOUT)
        .build()
        .ok()
}

fn open(url: &Url, accept: &'static str) -> Option<Response> {
    if !visitable(url) {
        return None;
    }
    let answer = client()?.get(url.clone()).header(ACCEPT, accept).header(ACCEPT_LANGUAGE, "en;q=0.8, *;q=0.5").send().ok()?;
    (answer.status().as_u16() == 200).then_some(answer)
}

fn address(raw: &str) -> Option<Url> {
    Url::parse(&messenger_protocol::link_card::address(raw)?.url).ok()
}

/// Opens the page at `raw` and reads how it describes itself. A link to a picture is described by
/// that picture alone. `None` when there is nothing to show. Blocks.
pub fn read(raw: &str) -> Option<Page> {
    let url = address(raw)?;
    let answer = open(&url, "text/html,application/xhtml+xml,image/*;q=0.8")?;
    let kind = answer.headers().get(CONTENT_TYPE).and_then(|kind| kind.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    if kind.starts_with("image/") {
        return Some(Page { picture: answer.url().to_string(), ..Page::default() });
    }
    if !kind.is_empty() && !kind.starts_with("text/html") && !kind.starts_with("application/xhtml") {
        return None;
    }
    let base = answer.url().clone();
    let page = describe(&head_of(answer), &kind, &base);
    (page != Page::default()).then_some(page)
}

/// The picture a page named. Its bytes are not looked at here. Blocks.
pub fn picture(raw: &str) -> Option<Vec<u8>> {
    let answer = open(&address(raw)?, "image/webp,image/png,image/jpeg,image/*;q=0.8")?;
    if answer.content_length().is_some_and(|size| size > MAX_PICTURE as u64) {
        return None;
    }
    let mut bytes = Vec::new();
    answer.take(MAX_PICTURE as u64 + 1).read_to_end(&mut bytes).ok()?;
    (!bytes.is_empty() && bytes.len() <= MAX_PICTURE).then_some(bytes)
}

/// The start of a page, up to the end of its head. What arrived before a break counts.
fn head_of(mut from: impl Read) -> Vec<u8> {
    let (mut page, mut part) = (Vec::new(), [0; 16 * 1024]);
    while page.len() < MAX_PAGE {
        let Ok(count) = from.read(&mut part) else { break };
        if count == 0 {
            break;
        }
        // The mark may straddle two parts.
        let seen = page.len().saturating_sub(8);
        page.extend_from_slice(&part[..count]);
        if page[seen..].windows(6).any(|at| at.eq_ignore_ascii_case(b"</head")) {
            break;
        }
    }
    page.truncate(MAX_PAGE);
    page
}

/// Text of the two encodings most of the web uses. Another one loses what is not plain ASCII, and
/// a title that lost something is not used.
fn text_of(page: &[u8], kind: &str) -> String {
    if let Ok(text) = std::str::from_utf8(page) {
        return text.to_owned();
    }
    let start = String::from_utf8_lossy(&page[..page.len().min(4096)]).to_ascii_lowercase();
    let western = |words: &str| words.contains("iso-8859-1") || words.contains("windows-1252");
    if western(kind) || !kind.contains("charset") && western(&start) {
        const HIGH: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
            '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ'];
        return page.iter().map(|b| if (0x80..0xa0).contains(b) { HIGH[usize::from(b - 0x80)] } else { char::from(*b) }).collect();
    }
    String::from_utf8_lossy(page).into_owned()
}

/// Reads the tags that describe a page: Open Graph first, then the plainer ones.
fn describe(page: &[u8], kind: &str, base: &Url) -> Page {
    let page = text_of(page, kind);
    let mut found: [Option<String>; NAMES.len()] = Default::default();
    let mut title = None;
    let mut rest = page.as_str();
    while let Some(at) = rest.find('<') {
        rest = &rest[at + 1..];
        if let Some(comment) = rest.strip_prefix("!--") {
            rest = comment.find("-->").map_or("", |end| &comment[end + 3..]);
            continue;
        }
        let name: String = rest.chars().take_while(char::is_ascii_alphanumeric).take(10).collect::<String>().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        let (attributes, after) = attributes(&rest[name.len()..]);
        rest = after;
        match name.as_str() {
            "meta" => {
                let get = |wanted: &str| attributes.iter().find(|(name, _)| name == wanted).map(|(_, value)| value.as_str());
                let Some(content) = get("content").filter(|content| !content.trim().is_empty()) else { continue };
                for named in [get("property"), get("name")].into_iter().flatten() {
                    if let Some(slot) = NAMES.iter().position(|known| known.eq_ignore_ascii_case(named.trim())) {
                        found[slot].get_or_insert_with(|| content.to_owned());
                    }
                }
            }
            // Their content is text, whatever it looks like.
            "title" | "script" | "style" | "noscript" | "template" | "svg" => {
                let end = closing(rest, &name);
                if name == "title" && title.is_none() {
                    title = Some(unescape(cut(&rest[..end])));
                }
                rest = &rest[end..];
            }
            _ => {}
        }
    }
    let readable = |text: &String| !text.trim().is_empty() && !text.contains('\u{fffd}');
    let mut take = |slots: std::ops::Range<usize>| slots.filter_map(|slot| found[slot].take()).find(readable);
    let named = take(0..2);
    let description = take(2..5).unwrap_or_default();
    let picture = take(5..9)
        .and_then(|raw| base.join(raw.trim()).ok())
        .filter(|url| visitable(url) && url.as_str().len() <= messenger_protocol::link_card::MAX_URL_BYTES)
        .map(String::from)
        .unwrap_or_default();
    Page { title: named.or(title.filter(readable)).unwrap_or_default(), description, picture }
}

/// Titles, then descriptions, then pictures, each in order of preference.
const NAMES: [&str; 9] = ["og:title", "twitter:title", "og:description", "twitter:description", "description",
    "og:image:secure_url", "og:image", "og:image:url", "twitter:image"];

/// Where `</name` begins, or the end.
fn closing(text: &str, name: &str) -> usize {
    let (bytes, name) = (text.as_bytes(), name.as_bytes());
    let mut from = 0;
    while let Some(at) = text[from..].find("</") {
        let start = from + at;
        if bytes.get(start + 2..start + 2 + name.len()).is_some_and(|found| found.eq_ignore_ascii_case(name)) {
            return start;
        }
        from = start + 2;
    }
    text.len()
}

fn cut(text: &str) -> &str {
    let mut end = text.len().min(MAX_VALUE);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// The attributes of a tag, from after its name, and what follows the tag.
fn attributes(text: &str) -> (Vec<(String, String)>, &str) {
    let mut found = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == '/');
        if rest.is_empty() {
            return (found, "");
        }
        if let Some(after) = rest.strip_prefix('>') {
            return (found, after);
        }
        let end = rest.char_indices().skip(1).find(|(_, c)| c.is_ascii_whitespace() || matches!(c, '=' | '>' | '/'))
            .map_or(rest.len(), |(at, _)| at);
        let name = cut(&rest[..end]).to_ascii_lowercase();
        rest = rest[end..].trim_start();
        let mut value = "";
        if let Some(after) = rest.strip_prefix('=') {
            rest = after.trim_start();
            let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
            let ends = match quote {
                Some(quote) => {
                    rest = &rest[1..];
                    rest.find(quote)
                }
                None => rest.find(|c: char| c.is_ascii_whitespace() || c == '>'),
            }
            .unwrap_or(rest.len());
            value = &rest[..ends];
            rest = rest[ends..].strip_prefix(|c| Some(c) == quote).unwrap_or(&rest[ends..]);
        }
        if found.len() < 32 {
            found.push((name, unescape(cut(value))));
        }
    }
}

/// Replaces the character references that titles use. Others stay as they are written.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest.as_bytes().iter().take(12).position(|b| *b == b';');
        match end.and_then(|end| Some((end, reference(&rest[1..end])?))) {
            Some((end, c)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn reference(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => number.parse(),
        };
        return char::from_u32(code.ok()?).filter(|c| *c != '\0');
    }
    Some(match name {
        "amp" => '&', "lt" => '<', "gt" => '>', "quot" => '"', "apos" => '\'', "nbsp" => ' ',
        "hellip" => '…', "ndash" => '–', "mdash" => '—', "lsquo" => '‘', "rsquo" => '’', "ldquo" => '“', "rdquo" => '”',
        "laquo" => '«', "raquo" => '»', "middot" => '·', "bull" => '•', "copy" => '©', "reg" => '®', "trade" => '™',
        "euro" => '€', "deg" => '°', "times" => '×', "eacute" => 'é', "egrave" => 'è', "agrave" => 'à', "ccedil" => 'ç',
        "auml" => 'ä', "ouml" => 'ö', "uuml" => 'ü', "szlig" => 'ß', "ntilde" => 'ñ',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(html: &str) -> Page {
        describe(html.as_bytes(), "text/html", &Url::parse("https://example.org/a/b").unwrap())
    }

    #[test]
    fn open_graph_wins_over_the_plainer_tags() {
        let found = page(r#"<!DOCTYPE html><html><head><!-- <meta property="og:title" content="No"> -->
            <title>Plain &amp; simple</title><script>var a = '<meta property="og:title" content="No">';</script>
            <meta name=description content='Plain words'><META content="It&#39;s &#x201C;here&rdquo;" property="og:title" />
            <meta property="og:description" content="Open > words"><meta property="og:image" content="/p.png?a=1&amp;b=2"></head>"#);
        assert_eq!((found.title.as_str(), found.description.as_str(), found.picture.as_str()),
            ("It's “here”", "Open > words", "https://example.org/p.png?a=1&b=2"));
        let plain = page("<TITLE lang=en>\n Plain &amp; simple &nope; </TITLE><meta name=description content=word>");
        assert_eq!((plain.title.trim(), plain.description.as_str(), plain.picture.as_str()), ("Plain & simple &nope;", "word", ""));
        assert_eq!(page("<p>nothing"), Page::default());
        // An empty tag does not hide the title, and a picture must be on the open web.
        let found = page(r#"<meta property="og:title" content=" "><title>T</title><meta property="og:image" content="http://192.168.1.1/x">"#);
        assert_eq!((found.title.as_str(), found.picture.as_str()), ("T", ""));
    }

    #[test]
    fn broken_pages_end_quietly() {
        for html in ["<", "<meta", "<meta content", "<meta content=", "<meta content=\"", "<title>", "<title", "<!--", "<é>", "<meta é=é ü>",
            "<meta \u{1f600}", "<script", "</title", "<title></titl", "<meta =\"x\">", "& &; &#; &#x; &#xffffffff; &#0;"] {
            page(html);
            unescape(html);
        }
        assert_eq!(page(&format!("<title>{}", "é".repeat(9000))).title.len(), MAX_VALUE);
    }

    #[test]
    fn older_encodings() {
        let base = Url::parse("https://example.org/").unwrap();
        assert_eq!(describe(b"<title>Caf\xe9 \x93x\x94</title>", "text/html; charset=iso-8859-1", &base).title, "Café “x”");
        assert_eq!(describe(b"<meta charset=windows-1252><title>Caf\xe9</title>", "text/html", &base).title, "Café");
        // Unknown bytes make no title of question marks.
        assert_eq!(describe(b"<title>\x83\x65\x83</title>", "text/html; charset=shift_jis", &base).title, "");
    }

    #[test]
    fn only_the_open_internet_is_visited() {
        for private in ["127.0.0.1", "10.1.2.3", "192.168.0.1", "172.16.0.1", "169.254.1.1", "100.64.0.1", "0.0.0.0", "255.255.255.255",
            "224.0.0.1", "198.18.0.1", "::1", "::", "fe80::1", "fc00::1", "ff02::1", "::ffff:10.0.0.1", "64:ff9b::a00:1", "2002:a00:1::",
            "2001:db8::1", "2001::1"] {
            assert!(!public(private.parse().unwrap()), "{private}");
        }
        for open in ["1.1.1.1", "2606:4700::1111", "64:ff9b::101:101", "::ffff:1.1.1.1"] {
            assert!(public(open.parse().unwrap()), "{open}");
        }
        for refused in ["http://localhost/", "http://printer/", "http://127.1/", "http://2130706433/", "http://[::1]/", "https://u:p@example.org/",
            "ftp://example.org/", "file:///etc/passwd"] {
            assert!(!Url::parse(refused).is_ok_and(|url| visitable(&url)), "{refused}");
            assert_eq!(read(refused), None);
        }
        assert!(visitable(&Url::parse("http://example.org/").unwrap()));
        // A public name for a private address.
        let name: Name = "localhost".parse().unwrap();
        struct Quiet;
        impl std::task::Wake for Quiet { fn wake(self: Arc<Self>) {} }
        let waker = Arc::new(Quiet).into();
        let mut answer = PublicNames.resolve(name);
        assert!(matches!(answer.as_mut().poll(&mut std::task::Context::from_waker(&waker)), std::task::Poll::Ready(Err(_))));
    }

    #[test]
    fn reading_stops_after_the_head() {
        struct Parts(Vec<&'static [u8]>);
        impl Read for Parts {
            fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
                assert!(!self.0.is_empty(), "read past the head");
                let part = self.0.remove(0);
                into[..part.len()].copy_from_slice(part);
                Ok(part.len())
            }
        }
        assert_eq!(head_of(Parts(vec![b"<title>a</title></he", b"AD><body>"])), b"<title>a</title></heAD><body>");
        assert_eq!(head_of(io::repeat(b'a')).len(), MAX_PAGE);
    }

    /// Needs the internet: `cargo test -p messenger-e2ee --lib link_page -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_pages() {
        for url in ["https://www.rust-lang.org/", "https://www.youtube.com/watch?v=dQw4w9WgXcQ", "https://github.com/rust-lang/rust", "https://open.spotify.com/track/4cOdK2wGLETKBW3PvgPWqT",
            "https://en.wikipedia.org/wiki/Pigeon", "https://vnexpress.net/", "https://www.rust-lang.org/static/images/rust-logo-blk.svg"] {
            let found = read(url);
            let size = found.as_ref().and_then(|page| picture(&page.picture)).map(|bytes| bytes.len());
            println!("{url}: {:?} {size:?}", found.map(|p| (p.title, p.description, p.picture)));
        }
    }
}
