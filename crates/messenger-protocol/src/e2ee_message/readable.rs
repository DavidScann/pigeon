//! What a shared location or a poll says, kept only when every part passes its bound.
//!
//! Field numbers mirror `WAConsumerApplication.proto` (whatsmeow) and the Armadillo location
//! share as public definitions describe it; neither is confirmed against a live account. A
//! value that is missing, out of range or too long leaves the message as a line that only says
//! what came. All limits are implementation choices.
//!
//! `Debug` hides every string and both coordinates.

use core::fmt;

use super::wire::{Reader, WireError};
use crate::link_card::clean;

/// Most options of a poll that are shown. A poll with more is left as a line: part of a
/// question's choices would mislead.
pub const MAX_POLL_OPTIONS: usize = 32;
pub const MAX_QUESTION_CHARS: usize = 300;
pub const MAX_OPTION_CHARS: usize = 200;
pub const MAX_PLACE_NAME_CHARS: usize = 200;
pub const MAX_ADDRESS_CHARS: usize = 300;
/// Most numbers and addresses of one contact card that are shown.
pub const MAX_CONTACT_DETAILS: usize = 8;
pub const MAX_CONTACT_NAME_CHARS: usize = 200;
/// Longest phone number as written, and longest mail address.
const MAX_PHONE_BYTES: usize = 40;
const MAX_EMAIL_BYTES: usize = 254;
/// The scheme and host of an Armadillo location button, with its query.
const LOCATION_LINK: &str = "messenger://location_share?";
const MAX_LINK_BYTES: usize = 512;

/// Somewhere someone sent. The coordinates are in ten-millionths of a degree and in range.
#[derive(Clone, PartialEq, Eq)]
pub struct Place {
    pub latitude_e7: i32,
    pub longitude_e7: i32,
    /// What the sender's app called it, or empty.
    pub name: String,
    pub address: String,
    /// A live location. It was true when sent and is never updated here.
    pub live: bool,
    /// What the sender typed with a shared place. It stays the message's own text.
    pub typed: Option<String>,
}

impl fmt::Debug for Place {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Place").field("live", &self.live).finish_non_exhaustive()
    }
}

/// Where the sender is now, as it is sent: millionths of a degree, in range and not 0, 0 (which
/// is what a phone without a fix tends to say). `Debug` hides both numbers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Point {
    latitude_micro: i32,
    longitude_micro: i32,
}

impl fmt::Debug for Point {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Point(..)")
    }
}

impl Point {
    pub fn new(latitude: f64, longitude: f64) -> Option<Self> {
        let micro = |value: f64, limit: f64| {
            (value.is_finite() && value.abs() <= limit).then(|| (value * 1e6).round() as i32)
        };
        let point = Self { latitude_micro: micro(latitude, 90.0)?, longitude_micro: micro(longitude, 180.0)? };
        (point.latitude_micro != 0 || point.longitude_micro != 0).then_some(point)
    }

    /// Ten-millionths of a degree, as a received place keeps them.
    pub fn latitude_e7(self) -> i32 {
        self.latitude_micro * 10
    }

    pub fn longitude_e7(self) -> i32 {
        self.longitude_micro * 10
    }

    /// The address the share's button states. At most six decimals and always a point, as
    /// integers are written the same in every language.
    pub(super) fn link(self) -> String {
        format!("{LOCATION_LINK}lat={}&long={}", degrees_text(self.latitude_micro), degrees_text(self.longitude_micro))
    }
}

fn degrees_text(micro: i32) -> String {
    let (sign, value) = (if micro < 0 { "-" } else { "" }, micro.unsigned_abs());
    let mut out = format!("{sign}{}.{:06}", value / 1_000_000, value % 1_000_000);
    while out.ends_with('0') {
        out.pop();
    }
    if out.ends_with('.') {
        out.pop();
    }
    out
}

/// A poll's question and choices. Votes are sealed to the poll and are not read.
#[derive(Clone, PartialEq, Eq)]
pub struct PollText {
    pub question: String,
    pub options: Vec<String>,
}

impl fmt::Debug for PollText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PollText").field("options", &self.options.len()).finish_non_exhaustive()
    }
}

/// A way to reach the person on a contact card.
#[derive(Clone, PartialEq, Eq)]
pub enum ContactDetail {
    /// A phone number as written: digits, spaces and `-.()`, with at most one leading `+`.
    Phone(String),
    /// A plain ASCII mail address.
    Email(String),
}

impl fmt::Debug for ContactDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Phone(_) => "Phone",
            Self::Email(_) => "Email",
        })
    }
}

/// Somebody's contact details, as a message carries them.
#[derive(Clone, PartialEq, Eq)]
pub struct Contact {
    /// Empty when the card gives none.
    pub name: String,
    /// At least one, each once.
    pub details: Vec<ContactDetail>,
    /// What the sender typed with the card. It stays the message's own text.
    pub typed: Option<String>,
}

impl fmt::Debug for Contact {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Contact").field("details", &self.details.len()).finish_non_exhaustive()
    }
}

/// Whether the whole of `text` is a phone number that can be dialled: 5 to 15 digits (E.164
/// allows 15), and nothing that a dialler reads as a command (`*`, `#`, `,`, `;`).
pub fn phone(text: &str) -> bool {
    let body = text.strip_prefix('+').unwrap_or(text);
    let digits = body.bytes().filter(u8::is_ascii_digit).count();
    text.len() <= MAX_PHONE_BYTES
        && (5..=15).contains(&digits)
        && body.bytes().all(|b| b.is_ascii_digit() || matches!(b, b' ' | b'-' | b'.' | b'(' | b')'))
}

/// Whether the whole of `text` is a plain mail address. Nothing that could add a recipient, a
/// subject or a parameter to a `mailto:` address.
pub fn email(text: &str) -> bool {
    let plain = |s: &str, extra: &[u8]| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || extra.contains(&b));
    let Some((local, domain)) = text.split_once('@') else { return false };
    text.len() <= MAX_EMAIL_BYTES
        && plain(local, b"._+-")
        && domain.contains('.')
        && domain.split('.').all(|label| plain(label, b"-"))
}

impl Contact {
    /// Takes from `texts` every part that is wholly a number or an address, and from `links`
    /// those of `tel:` and `mailto:` buttons. `None` without any: then nothing says this can be
    /// read, and the message stays as it was.
    pub fn new<'a>(name: &str, texts: impl IntoIterator<Item = &'a str>, links: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        let mut details: Vec<ContactDetail> = Vec::new();
        let mut add = |value: &str, wanted: Option<bool>| {
            let value = value.trim();
            let detail = if wanted != Some(false) && email(value) {
                ContactDetail::Email(value.to_owned())
            } else if wanted != Some(true) && phone(value) {
                ContactDetail::Phone(value.to_owned())
            } else {
                return;
            };
            // One number written two ways is one number.
            let same = |other: &ContactDetail| match (other, &detail) {
                (ContactDetail::Phone(a), ContactDetail::Phone(b)) => a.chars().filter(char::is_ascii_digit).eq(b.chars().filter(char::is_ascii_digit)),
                (a, b) => a == b,
            };
            if details.len() < MAX_CONTACT_DETAILS && !details.iter().any(same) {
                details.push(detail);
            }
        };
        for text in texts {
            for part in text.split(['\n', ',', ';', '·', '•']) {
                add(part, None);
            }
        }
        for link in links {
            if let Some(number) = link.strip_prefix("tel:") {
                add(number, Some(false));
            } else if let Some(address) = link.strip_prefix("mailto:") {
                add(address, Some(true));
            }
        }
        (!details.is_empty()).then(|| Self { name: clean(name, MAX_CONTACT_NAME_CHARS), details, typed: None })
    }
}

/// Degrees as ten-millionths, or `None` when not finite or outside `limit` either way.
pub fn degrees_e7(value: f64, limit: f64) -> Option<i32> {
    // Within ±180 the scaled value always fits an i32.
    (value.is_finite() && value.abs() <= limit).then(|| (value * 1e7).round() as i32)
}

impl Place {
    pub fn new(latitude: f64, longitude: f64, name: &str, address: &str, live: bool) -> Option<Self> {
        Some(Self {
            latitude_e7: degrees_e7(latitude, 90.0)?,
            longitude_e7: degrees_e7(longitude, 180.0)?,
            name: clean(name, MAX_PLACE_NAME_CHARS),
            address: clean(address, MAX_ADDRESS_CHARS),
            live,
            typed: None,
        })
    }

    /// A place from a `messenger://location_share` address, or `None` for any other address.
    pub fn from_link(url: &str, name: &str, address: &str, live: bool) -> Option<Self> {
        let (latitude, longitude) = linked(url)?;
        Self::new(latitude, longitude, name, address, live)
    }
}

/// `ConsumerApplication.LocationMessage { location = 1, address = 2 }`, or with `live` set
/// `LiveLocationMessage { location = 1 }`, whose other fields are not read. `None` unless
/// there is a location with both coordinates in range.
pub(super) fn location(r: &mut Reader<'_>, live: bool) -> Option<Place> {
    read_location(r, live).ok().flatten()
}

fn read_location(r: &mut Reader<'_>, live: bool) -> Result<Option<Place>, WireError> {
    let (mut point, mut address) = (None, "");
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => {
                // `Location { degreesLatitude = 1, degreesLongitude = 2, name = 3 }`.
                let mut location = f.nested(r)?;
                let (mut latitude, mut longitude, mut name) = (None, None, "");
                while let Some(l) = location.next_field()? {
                    match l.number {
                        1 => latitude = Some(l.double()?),
                        2 => longitude = Some(l.double()?),
                        3 => name = l.string()?,
                        _ => {}
                    }
                }
                point = latitude.zip(longitude).map(|(a, b)| (a, b, name));
            }
            2 if !live => address = f.string()?,
            _ => {}
        }
    }
    Ok(point.and_then(|(latitude, longitude, name)| Place::new(latitude, longitude, name, address, live)))
}

/// `ConsumerApplication.PollCreationMessage { encKey = 1, name = 2, options = 3 { optionName = 1 },
/// selectableOptionsCount = 4 }`. The key is not read. `None` for a poll without a question,
/// without options, with too many, or with an empty one.
pub(super) fn poll(r: &mut Reader<'_>) -> Option<PollText> {
    read_poll(r).ok().flatten()
}

fn read_poll(r: &mut Reader<'_>) -> Result<Option<PollText>, WireError> {
    let (mut question, mut options) = (String::new(), Vec::new());
    while let Some(f) = r.next_field()? {
        match f.number {
            2 => question = clean(f.string()?, MAX_QUESTION_CHARS),
            3 => {
                if options.len() == MAX_POLL_OPTIONS {
                    return Ok(None);
                }
                let mut option = f.nested(r)?;
                let mut name = String::new();
                while let Some(o) = option.next_field()? {
                    if o.number == 1 {
                        name = clean(o.string()?, MAX_OPTION_CHARS);
                    }
                }
                if name.is_empty() {
                    return Ok(None);
                }
                options.push(name);
            }
            _ => {}
        }
    }
    Ok((!question.is_empty() && !options.is_empty()).then_some(PollText { question, options }))
}

/// A decimal number of degrees as an address writes it: a sign, digits and at most one point.
/// Nothing else, so no `NaN`, `inf`, exponent or space gets through.
fn decimal(text: &str) -> Option<f64> {
    let body = text.strip_prefix('-').unwrap_or(text);
    let (whole, part) = body.split_once('.').map_or((body, None), |(a, b)| (a, Some(b)));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if text.len() > 32 || !digits(whole) || part.is_some_and(|p| !digits(p)) {
        return None;
    }
    text.parse().ok()
}

/// The coordinates of a `messenger://location_share?lat=…&long=…` button, each given once.
pub(super) fn linked(url: &str) -> Option<(f64, f64)> {
    if url.len() > MAX_LINK_BYTES {
        return None;
    }
    let (mut latitude, mut longitude) = (None, None);
    for pair in url.strip_prefix(LOCATION_LINK)?.split('&') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let slot = match key {
            "lat" => &mut latitude,
            "long" => &mut longitude,
            _ => continue,
        };
        if slot.replace(decimal(value)?).is_some() {
            return None;
        }
    }
    latitude.zip(longitude)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e2ee_message::wire::{Limits, Writer};

    fn read<T>(body: &Writer, with: impl FnOnce(&mut Reader<'_>) -> T) -> T {
        with(&mut Reader::new(body.as_slice(), Limits::default()).unwrap())
    }

    fn point(latitude: f64, longitude: f64, name: &str) -> Writer {
        let mut w = Writer::new();
        w.fixed64(1, latitude.to_bits()).fixed64(2, longitude.to_bits()).string(3, name);
        w
    }

    fn message(location: &Writer, address: &str) -> Writer {
        let mut w = Writer::new();
        w.message(1, location).string(2, address);
        w
    }

    #[test]
    fn a_place_keeps_its_point_name_and_address() {
        let body = message(&point(10.7769, -106.7009, "  Synthetic\ncafé \u{202e}"), "1 Example Street");
        let place = read(&body, |r| location(r, false)).unwrap();
        assert_eq!((place.latitude_e7, place.longitude_e7), (107_769_000, -1_067_009_000));
        assert_eq!((place.name.as_str(), place.address.as_str(), place.live), ("Synthetic café", "1 Example Street", false));
        assert!(!format!("{place:?}").contains("Synthetic") && !format!("{place:?}").contains("1077"));
        // A live one has no address field: field 2 is its accuracy there.
        let mut live = Writer::new();
        live.message(1, &point(1.0, 2.0, "")).uint64(2, 30);
        let place = read(&live, |r| location(r, true)).unwrap();
        assert_eq!((place.live, place.address.as_str()), (true, ""));
    }

    #[test]
    fn coordinates_out_of_range_or_missing_are_refused() {
        for (latitude, longitude) in [(90.000_001, 0.0), (-90.1, 0.0), (0.0, 180.5), (0.0, -181.0),
            (f64::NAN, 0.0), (0.0, f64::INFINITY), (f64::NEG_INFINITY, 0.0), (1e300, 1.0)]
        {
            assert_eq!(read(&message(&point(latitude, longitude, ""), ""), |r| location(r, false)), None,
                "{latitude} {longitude}");
        }
        for (latitude, longitude) in [(90.0, 180.0), (-90.0, -180.0), (0.0, 0.0)] {
            assert!(read(&message(&point(latitude, longitude, ""), ""), |r| location(r, false)).is_some());
        }
        // One coordinate alone, no location, and the wrong wire type.
        let mut one = Writer::new();
        one.fixed64(1, 1.0f64.to_bits());
        assert_eq!(read(&message(&one, "somewhere"), |r| location(r, false)), None);
        let mut none = Writer::new();
        none.string(2, "somewhere");
        assert_eq!(read(&none, |r| location(r, false)), None);
        let mut wrong = Writer::new();
        wrong.uint64(1, 10).uint64(2, 20);
        assert_eq!(read(&message(&wrong, ""), |r| location(r, false)), None);
    }

    #[test]
    fn long_text_is_cut_at_a_bound() {
        let long = "é".repeat(5_000);
        let place = read(&message(&point(0.0, 0.0, &long), &long), |r| location(r, false)).unwrap();
        assert_eq!(place.name.chars().count(), MAX_PLACE_NAME_CHARS + 1);
        assert_eq!(place.address.chars().count(), MAX_ADDRESS_CHARS + 1);
    }

    fn poll_body(question: &str, options: &[&str]) -> Writer {
        let mut w = Writer::new();
        w.bytes(1, b"synthetic-key").string(2, question);
        for name in options {
            let mut option = Writer::new();
            option.string(1, name);
            w.message(3, &option);
        }
        w.uint64(4, 1);
        w
    }

    #[test]
    fn a_poll_keeps_its_question_and_options_and_nothing_of_its_key() {
        let found = read(&poll_body("Which day?", &["Monday", "Tuesday"]), poll).unwrap();
        assert_eq!((found.question.as_str(), found.options.len()), ("Which day?", 2));
        assert_eq!(found.options, ["Monday", "Tuesday"]);
        let shown = format!("{found:?}");
        assert!(!shown.contains("Monday") && !shown.contains("day?") && !shown.contains("synthetic"));
    }

    #[test]
    fn a_broken_or_oversized_poll_is_refused() {
        let many: Vec<String> = (0..MAX_POLL_OPTIONS + 1).map(|n| format!("choice {n}")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert!(read(&poll_body("q", &many[..MAX_POLL_OPTIONS]), poll).is_some());
        assert_eq!(read(&poll_body("q", &many), poll), None);
        for body in [poll_body("", &["a"]), poll_body("  \u{0}", &["a"]), poll_body("q", &[]),
            poll_body("q", &["a", "  "])]
        {
            assert_eq!(read(&body, poll), None);
        }
        let mut wrong = Writer::new();
        wrong.uint64(2, 4);
        assert_eq!(read(&wrong, poll), None);
    }

    #[test]
    fn a_contact_keeps_only_whole_numbers_and_addresses() {
        for good in ["+1 (555) 010-0199", "555.0100", "0901234567"] { assert!(phone(good), "{good}"); }
        for bad in ["1234", "1234567890123456", "555-0100#", "*555-0100", "555,0100", "call 5550100", "55+50100", "++5550100",
            "555\u{202e}0100", "555\n0100"] { assert!(!phone(bad), "{bad}"); }
        for good in ["a@example.org", "first.last+tag@mail.example.co"] { assert!(email(good), "{good}"); }
        for bad in ["a@example", "@example.org", "a@", "a b@example.org", "a@example.org?subject=x", "a@example.org,b@example.org",
            "a%40b@example.org", "a@ex@ample.org", "a@example..org", "a\u{200b}@example.org"] { assert!(!email(bad), "{bad}"); }
        let found = Contact::new("  Sample\nPerson \u{202e}", ["+1 555 010 0199, a@example.org", "Works at Sample", "15550100199"],
            ["tel:+15550100199", "mailto:b@example.org", "https://example.org/5550100"]).unwrap();
        assert_eq!(found.name, "Sample Person");
        assert_eq!(found.details, [ContactDetail::Phone("+1 555 010 0199".into()), ContactDetail::Email("a@example.org".into()),
            ContactDetail::Email("b@example.org".into())]);
        assert!(!format!("{found:?}").contains("Sample") && !format!("{found:?}").contains("555"));
        // A button's scheme says what it is, and a name alone is not a readable contact.
        assert_eq!(Contact::new("Sample", ["no number here"], ["tel:a@example.org", "mailto:5550100"]), None);
        let many: Vec<String> = (0..20).map(|n| format!("55501{n:03}")).collect();
        let found = Contact::new("x", many.iter().map(String::as_str), []).unwrap();
        assert_eq!(found.details.len(), MAX_CONTACT_DETAILS);
        assert_eq!(Contact::new(&"é".repeat(5_000), ["55501000"], []).unwrap().name.chars().count(), MAX_CONTACT_NAME_CHARS + 1);
    }

    #[test]
    fn a_sent_point_is_written_with_a_point_and_read_back_the_same() {
        let link = |latitude, longitude| Point::new(latitude, longitude).map(Point::link);
        for (latitude, longitude, text) in [
            (10.5, -106.25, "lat=10.5&long=-106.25"),
            (-0.5, 0.000_001, "lat=-0.5&long=0.000001"),
            (12.0, 180.0, "lat=12&long=180"),
            (-90.0, -180.0, "lat=-90&long=-180"),
            (1.234_567_89, 100.000_000_4, "lat=1.234568&long=100"),
            (0.0, 3.0, "lat=0&long=3"),
        ] {
            let sent = link(latitude, longitude).unwrap();
            assert_eq!(sent, format!("{LOCATION_LINK}{text}"));
            let point = Point::new(latitude, longitude).unwrap();
            let (lat, long) = linked(&sent).unwrap();
            assert_eq!(degrees_e7(lat, 90.0), Some(point.latitude_e7()));
            assert_eq!(degrees_e7(long, 180.0), Some(point.longitude_e7()));
        }
        for (latitude, longitude) in [
            (f64::NAN, 1.0), (1.0, f64::NAN), (f64::INFINITY, 1.0), (1.0, f64::NEG_INFINITY),
            (90.000_001, 0.0), (-90.5, 0.0), (0.0, 180.000_001), (0.0, -181.0),
            (0.0, 0.0), (-0.0, -0.0), (0.000_000_4, -0.000_000_4),
        ] {
            assert_eq!(link(latitude, longitude), None, "{latitude} {longitude}");
        }
        assert_eq!(format!("{:?}", Point::new(10.5, -106.25).unwrap()), "Point(..)");
    }

    #[test]
    fn only_a_location_button_with_plain_numbers_is_a_point() {
        assert_eq!(linked("messenger://location_share?lat=10.5&long=-106.25&z=1"), Some((10.5, -106.25)));
        assert_eq!(linked("messenger://location_share?long=2&lat=1"), Some((1.0, 2.0)));
        for url in ["https://example.org/?lat=1&long=2", "messenger://other?lat=1&long=2",
            "messenger://location_share?lat=1", "messenger://location_share?lat=NaN&long=2",
            "messenger://location_share?lat=inf&long=2", "messenger://location_share?lat=1e1&long=2",
            "messenger://location_share?lat=+1&long=2", "messenger://location_share?lat=1.&long=2",
            "messenger://location_share?lat=1&long=2&lat=3", "messenger://location_share?lat=%31&long=2",
            "messenger://location_share?lat= 1&long=2"]
        {
            assert_eq!(linked(url), None, "{url}");
        }
        let long = format!("messenger://location_share?lat=1&long=2&x={}", "a".repeat(MAX_LINK_BYTES));
        assert_eq!(linked(&long), None);
    }
}
