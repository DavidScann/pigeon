//! The cookie jar a browser holds after signing in to Meta's web site.
//!
//! `c_user`, `xs` and `datr` must all be present. `c_user` is the decimal
//! account ID; `xs` is the session secret; `datr` identifies the browser.
//! `fr` and `sb` are kept when supplied, and any other cookie is kept by name
//! so the jar can be replayed as the browser would send it.
//!
//! Values live in `Zeroizing` buffers and never appear in `Debug` output.
//! Copies made by an HTTP stack or by `serde_json` scratch space are outside
//! this type's control.

use std::{collections::BTreeMap, fmt};

use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};
use zeroize::Zeroizing;

/// Upper bound for a `Cookie:`-style input string.
pub const MAX_COOKIE_INPUT_BYTES: usize = 16 * 1024;
/// Upper bound for JSON input and stored records, which add quoting overhead.
pub const MAX_COOKIE_JSON_BYTES: usize = 2 * MAX_COOKIE_INPUT_BYTES;
/// Upper bound for the number of cookies in one jar, required ones included.
pub const MAX_COOKIES: usize = 64;
pub const MAX_COOKIE_NAME_BYTES: usize = 128;
pub const MAX_COOKIE_VALUE_BYTES: usize = 4096;
/// Version written by [`WebSessionCookies::to_storage_json`].
pub const STORAGE_SCHEMA_VERSION: u32 = 1;

const MAX_ACCOUNT_ID_DIGITS: usize = 20;

/// The three cookies without which a web session cannot be used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequiredCookie {
    CUser,
    Xs,
    Datr,
}

impl RequiredCookie {
    pub const ALL: [Self; 3] = [Self::CUser, Self::Xs, Self::Datr];

    pub const fn name(self) -> &'static str {
        match self {
            Self::CUser => "c_user",
            Self::Xs => "xs",
            Self::Datr => "datr",
        }
    }
}

/// Which cookie an error refers to. Names outside the known set are not
/// echoed, in case a value was pasted where a name belongs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CookieSlot {
    CUser,
    Xs,
    Datr,
    Fr,
    Sb,
    Other,
}

impl CookieSlot {
    fn of(name: &str) -> Self {
        match name {
            "c_user" => Self::CUser,
            "xs" => Self::Xs,
            "datr" => Self::Datr,
            "fr" => Self::Fr,
            "sb" => Self::Sb,
            _ => Self::Other,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::CUser => "c_user",
            Self::Xs => "xs",
            Self::Datr => "datr",
            Self::Fr => "fr",
            Self::Sb => "sb",
            Self::Other => "another cookie",
        }
    }
}

/// Cookie input failures. No variant carries a cookie value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CookieError {
    InputTooLarge,
    TooManyCookies,
    /// A segment had no `=` between name and value.
    MalformedPair,
    /// A name was empty, too long or not an HTTP token.
    InvalidName,
    EmptyValue(CookieSlot),
    /// A value was too long, or held whitespace, control bytes, `;` or non-ASCII.
    InvalidValue(CookieSlot),
    DuplicateName(CookieSlot),
    /// Every required cookie that was absent, in [`RequiredCookie::ALL`] order.
    MissingRequired(Vec<RequiredCookie>),
    /// `c_user` was not a canonical nonzero decimal that fits in `u64`.
    InvalidAccountId,
    MalformedJson,
    /// A stored record had an unknown version, a missing field or an extra field.
    UnsupportedStorageRecord,
}

impl fmt::Display for CookieError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLarge => f.write_str("cookie input exceeds local size limit"),
            Self::TooManyCookies => f.write_str("cookie input exceeds local count limit"),
            Self::MalformedPair => f.write_str("cookie segment is not a name=value pair"),
            Self::InvalidName => f.write_str("cookie name is not a valid token"),
            Self::EmptyValue(slot) => write!(f, "cookie {} has an empty value", slot.name()),
            Self::InvalidValue(slot) => write!(f, "cookie {} has an invalid value", slot.name()),
            Self::DuplicateName(slot) => write!(f, "cookie {} appears more than once", slot.name()),
            Self::MissingRequired(missing) => {
                f.write_str("missing required cookies:")?;
                for (index, cookie) in missing.iter().enumerate() {
                    f.write_str(if index == 0 { " " } else { ", " })?;
                    f.write_str(cookie.name())?;
                }
                Ok(())
            }
            Self::InvalidAccountId => f.write_str("cookie c_user is not a valid account ID"),
            Self::MalformedJson => f.write_str("cookie JSON is malformed"),
            Self::UnsupportedStorageRecord => f.write_str("stored cookie record is not supported"),
        }
    }
}

impl std::error::Error for CookieError {}

/// Numbers outside 2010 to 2100 are not a login time.
const MIN_LOGIN_TIME: i64 = 1_262_304_000;
const MAX_LOGIN_TIME: i64 = 4_102_444_800;

/// A validated Meta web session. Deliberately not `Clone`, `Display` or
/// `Serialize`; persistence goes through [`Self::to_storage_json`].
pub struct WebSessionCookies {
    account_id: u64,
    c_user: Zeroizing<String>,
    xs: Zeroizing<String>,
    datr: Zeroizing<String>,
    fr: Option<Zeroizing<String>>,
    sb: Option<Zeroizing<String>>,
    others: BTreeMap<String, Zeroizing<String>>,
}

impl WebSessionCookies {
    /// Parse the string Android's `CookieManager.getCookie()` returns, which
    /// has the same shape as a `Cookie:` header: `a=1; b=2`. Empty segments
    /// (such as a trailing `;`) are skipped; a value may itself contain `=`.
    pub fn from_cookie_header(input: &str) -> Result<Self, CookieError> {
        if input.len() > MAX_COOKIE_INPUT_BYTES {
            return Err(CookieError::InputTooLarge);
        }
        let mut jar = Jar::default();
        for segment in input.split(';') {
            let segment = segment.trim_matches([' ', '\t']);
            if segment.is_empty() {
                continue;
            }
            let (name, value) = segment.split_once('=').ok_or(CookieError::MalformedPair)?;
            jar.add(name, Zeroizing::new(value.to_owned()))?;
        }
        jar.finish()
    }

    /// When the person logged in, in Unix seconds: the fourth part of `xs`. `None` when the
    /// cookie does not say so in the known way.
    pub fn logged_in_at(&self) -> Option<i64> {
        let part = if self.xs.contains(':') { self.xs.split(":").nth(3) } else { self.xs.split("%3A").nth(3) };
        let at = part?.parse().ok()?;
        (MIN_LOGIN_TIME..MAX_LOGIN_TIME).contains(&at).then_some(at)
    }

    /// Parse a flat JSON object of string values: `{"c_user":"1","xs":"…"}`.
    pub fn from_json(input: &[u8]) -> Result<Self, CookieError> {
        if input.len() > MAX_COOKIE_JSON_BYTES {
            return Err(CookieError::InputTooLarge);
        }
        let pairs: PairList =
            serde_json::from_slice(input).map_err(|_| CookieError::MalformedJson)?;
        Self::from_owned_pairs(pairs.0)
    }

    /// Build from separate name/value pairs, applying the same checks.
    pub fn from_pairs<'a>(
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, CookieError> {
        let mut jar = Jar::default();
        let mut total = 0usize;
        for (name, value) in pairs {
            total = total.saturating_add(name.len()).saturating_add(value.len());
            if total > MAX_COOKIE_INPUT_BYTES {
                return Err(CookieError::InputTooLarge);
            }
            jar.add(name, Zeroizing::new(value.to_owned()))?;
        }
        jar.finish()
    }

    /// Restore a record written by [`Self::to_storage_json`]. The caller is
    /// responsible for decrypting it first.
    pub fn from_storage_json(input: &[u8]) -> Result<Self, CookieError> {
        if input.len() > MAX_COOKIE_JSON_BYTES {
            return Err(CookieError::InputTooLarge);
        }
        let record: StoredRecord =
            serde_json::from_slice(input).map_err(|_| CookieError::MalformedJson)?;
        if record.unexpected_field || record.schema_version != Some(STORAGE_SCHEMA_VERSION.into()) {
            return Err(CookieError::UnsupportedStorageRecord);
        }
        let pairs = record
            .cookies
            .ok_or(CookieError::UnsupportedStorageRecord)?;
        Self::from_owned_pairs(pairs)
    }

    /// Parse the record the Android app stores:
    /// `{"schema":1,"host":"facebook.com","account":"<c_user>","cookie":"<header>"}`.
    /// The host must be a Meta web host and `account` must equal `c_user`.
    pub fn from_android_record(input: &[u8]) -> Result<Self, CookieError> {
        if input.len() > MAX_COOKIE_JSON_BYTES {
            return Err(CookieError::InputTooLarge);
        }
        let mut record: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(input).map_err(|_| CookieError::MalformedJson)?;
        let cookie = match record.remove("cookie") {
            Some(serde_json::Value::String(value)) => Zeroizing::new(value),
            _ => return Err(CookieError::UnsupportedStorageRecord),
        };
        let schema_ok = record.remove("schema").and_then(|v| v.as_u64())
            == Some(u64::from(STORAGE_SCHEMA_VERSION));
        let host = record.remove("host");
        let host_ok = matches!(
            host.as_ref().and_then(|v| v.as_str()),
            Some("facebook.com" | "messenger.com")
        );
        let account = record.remove("account");
        let account = account.as_ref().and_then(|v| v.as_str());
        if !schema_ok || !host_ok || account.is_none() || !record.is_empty() {
            return Err(CookieError::UnsupportedStorageRecord);
        }
        let jar = Self::from_cookie_header(&cookie)?;
        if Some(jar.c_user()) != account {
            return Err(CookieError::UnsupportedStorageRecord);
        }
        Ok(jar)
    }

    /// Serialize for encrypted at-rest storage:
    /// `{"schema_version":1,"cookies":{"c_user":"…",…}}`.
    /// The buffer is sized up front so no partial copy is left by regrowth.
    pub fn to_storage_json(&self) -> Zeroizing<Vec<u8>> {
        let body: usize = self
            .entries()
            .map(|(name, value)| 2 * (name.len() + value.len()) + 6)
            .sum();
        let mut out = Zeroizing::new(Vec::with_capacity(body + 48));
        out.extend_from_slice(b"{\"schema_version\":");
        out.extend_from_slice(STORAGE_SCHEMA_VERSION.to_string().as_bytes());
        out.extend_from_slice(b",\"cookies\":{");
        for (index, (name, value)) in self.entries().enumerate() {
            if index > 0 {
                out.push(b',');
            }
            push_json_string(&mut out, name);
            out.push(b':');
            push_json_string(&mut out, value);
        }
        out.extend_from_slice(b"}}");
        out
    }

    /// The `Cookie:` header value: required cookies first, then `fr`, `sb`
    /// and the rest in name order.
    pub fn cookie_header(&self) -> Zeroizing<String> {
        let size: usize = self
            .entries()
            .map(|(name, value)| name.len() + value.len() + 3)
            .sum();
        let mut out = Zeroizing::new(String::with_capacity(size));
        for (index, (name, value)) in self.entries().enumerate() {
            if index > 0 {
                out.push_str("; ");
            }
            out.push_str(name);
            out.push('=');
            out.push_str(value);
        }
        out
    }

    /// The account ID carried by `c_user`.
    pub fn account_id(&self) -> u64 {
        self.account_id
    }

    pub fn c_user(&self) -> &str {
        &self.c_user
    }

    pub fn xs(&self) -> &str {
        &self.xs
    }

    pub fn datr(&self) -> &str {
        &self.datr
    }

    pub fn fr(&self) -> Option<&str> {
        self.fr.as_deref().map(String::as_str)
    }

    pub fn sb(&self) -> Option<&str> {
        self.sb.as_deref().map(String::as_str)
    }

    /// Any cookie by exact name, including the named ones above.
    pub fn get(&self, name: &str) -> Option<&str> {
        self.entries()
            .find(|(candidate, _)| *candidate == name)
            .map(|(_, value)| value)
    }

    /// Cookie names in header order. Names are not secret.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.entries().map(|(name, _)| name)
    }

    pub fn len(&self) -> usize {
        3 + usize::from(self.fr.is_some()) + usize::from(self.sb.is_some()) + self.others.len()
    }

    /// Always false: a valid jar holds at least the required cookies.
    pub fn is_empty(&self) -> bool {
        false
    }

    /// Width from the browser's `wd` cookie (`<width>x<height>`), if usable.
    pub(crate) fn viewport_width(&self) -> Option<&str> {
        let (width, height) = self.others.get("wd")?.split_once('x')?;
        let digits = |text: &str| {
            !text.is_empty() && text.len() <= 5 && text.bytes().all(|byte| byte.is_ascii_digit())
        };
        (digits(width) && digits(height)).then_some(width)
    }

    fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        [
            Some(("c_user", self.c_user.as_str())),
            Some(("xs", self.xs.as_str())),
            Some(("datr", self.datr.as_str())),
            self.fr.as_ref().map(|value| ("fr", value.as_str())),
            self.sb.as_ref().map(|value| ("sb", value.as_str())),
        ]
        .into_iter()
        .flatten()
        .chain(
            self.others
                .iter()
                .map(|(name, value)| (name.as_str(), value.as_str())),
        )
    }

    fn from_owned_pairs(pairs: Vec<(String, Zeroizing<String>)>) -> Result<Self, CookieError> {
        let mut jar = Jar::default();
        for (name, value) in pairs {
            jar.add(&name, value)?;
        }
        jar.finish()
    }
}

impl fmt::Debug for WebSessionCookies {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        struct Names<'a>(&'a WebSessionCookies);
        impl fmt::Debug for Names<'_> {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_list().entries(self.0.names()).finish()
            }
        }
        f.debug_struct("WebSessionCookies")
            .field("names", &Names(self))
            .field("values", &"[REDACTED]")
            .finish()
    }
}

/// Parse a canonical account ID: ASCII digits, no sign, no leading zero,
/// nonzero, within `u64`. Shared with the page parser for `USER_ID`.
pub(crate) fn parse_account_id(text: &str) -> Option<u64> {
    if text.is_empty()
        || text.len() > MAX_ACCOUNT_ID_DIGITS
        || text.starts_with('0')
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok().filter(|id| *id != 0)
}

/// RFC 9110 token characters.
fn is_token(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_COOKIE_NAME_BYTES
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&byte))
}

/// Visible ASCII other than `;`, so the value survives a `Cookie:` header.
fn is_header_safe_value(value: &str) -> bool {
    value.len() <= MAX_COOKIE_VALUE_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b';')
}

fn push_json_string(out: &mut Vec<u8>, text: &str) {
    // Names and values are validated as visible ASCII, so only the quote and
    // the backslash need escaping.
    out.push(b'"');
    for byte in text.bytes() {
        if byte == b'"' || byte == b'\\' {
            out.push(b'\\');
        }
        out.push(byte);
    }
    out.push(b'"');
}

#[derive(Default)]
struct Jar {
    c_user: Option<Zeroizing<String>>,
    xs: Option<Zeroizing<String>>,
    datr: Option<Zeroizing<String>>,
    fr: Option<Zeroizing<String>>,
    sb: Option<Zeroizing<String>>,
    others: BTreeMap<String, Zeroizing<String>>,
    count: usize,
}

impl Jar {
    fn add(&mut self, name: &str, value: Zeroizing<String>) -> Result<(), CookieError> {
        if !is_token(name) {
            return Err(CookieError::InvalidName);
        }
        let slot = CookieSlot::of(name);
        if value.is_empty() {
            return Err(CookieError::EmptyValue(slot));
        }
        if !is_header_safe_value(&value) {
            return Err(CookieError::InvalidValue(slot));
        }
        self.count += 1;
        if self.count > MAX_COOKIES {
            return Err(CookieError::TooManyCookies);
        }
        let target = match slot {
            CookieSlot::CUser => &mut self.c_user,
            CookieSlot::Xs => &mut self.xs,
            CookieSlot::Datr => &mut self.datr,
            CookieSlot::Fr => &mut self.fr,
            CookieSlot::Sb => &mut self.sb,
            CookieSlot::Other => {
                if self.others.contains_key(name) {
                    return Err(CookieError::DuplicateName(slot));
                }
                self.others.insert(name.to_owned(), value);
                return Ok(());
            }
        };
        if target.is_some() {
            return Err(CookieError::DuplicateName(slot));
        }
        *target = Some(value);
        Ok(())
    }

    fn finish(self) -> Result<WebSessionCookies, CookieError> {
        let missing: Vec<_> = RequiredCookie::ALL
            .into_iter()
            .filter(|cookie| match cookie {
                RequiredCookie::CUser => self.c_user.is_none(),
                RequiredCookie::Xs => self.xs.is_none(),
                RequiredCookie::Datr => self.datr.is_none(),
            })
            .collect();
        let (Some(c_user), Some(xs), Some(datr)) = (self.c_user, self.xs, self.datr) else {
            return Err(CookieError::MissingRequired(missing));
        };
        let account_id = parse_account_id(&c_user).ok_or(CookieError::InvalidAccountId)?;
        Ok(WebSessionCookies {
            account_id,
            c_user,
            xs,
            datr,
            fr: self.fr,
            sb: self.sb,
            others: self.others,
        })
    }
}

/// A JSON object read as ordered string pairs, keeping repeats so the jar
/// can report them by slot.
struct PairList(Vec<(String, Zeroizing<String>)>);

impl<'de> Deserialize<'de> for PairList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PairVisitor;
        impl<'de> Visitor<'de> for PairVisitor {
            type Value = PairList;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object of string cookie values")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<PairList, A::Error> {
                let mut pairs = Vec::new();
                while let Some(name) = entries.next_key::<String>()? {
                    if pairs.len() >= MAX_COOKIES {
                        return Err(de::Error::custom("too many cookies"));
                    }
                    let value = Zeroizing::new(entries.next_value::<String>()?);
                    pairs.push((name, value));
                }
                Ok(PairList(pairs))
            }
        }
        deserializer.deserialize_map(PairVisitor)
    }
}

struct StoredRecord {
    schema_version: Option<u64>,
    cookies: Option<Vec<(String, Zeroizing<String>)>>,
    unexpected_field: bool,
}

impl<'de> Deserialize<'de> for StoredRecord {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct RecordVisitor;
        impl<'de> Visitor<'de> for RecordVisitor {
            type Value = StoredRecord;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a stored web session record")
            }

            fn visit_map<A: MapAccess<'de>>(
                self,
                mut entries: A,
            ) -> Result<StoredRecord, A::Error> {
                let mut record = StoredRecord {
                    schema_version: None,
                    cookies: None,
                    unexpected_field: false,
                };
                while let Some(key) = entries.next_key::<String>()? {
                    match key.as_str() {
                        "schema_version" if record.schema_version.is_none() => {
                            record.schema_version = Some(entries.next_value()?);
                        }
                        "cookies" if record.cookies.is_none() => {
                            record.cookies = Some(entries.next_value::<PairList>()?.0);
                        }
                        _ => {
                            record.unexpected_field = true;
                            entries.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(record)
            }
        }
        deserializer.deserialize_map(RecordVisitor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: &str = "c_user=100000000000001; xs=12%3Asynthetic-xs%3A2%3A1700000000; \
                          datr=synthetic-datr; fr=synthetic-fr; sb=synthetic-sb; wd=1280x800";

    #[test]
    fn parses_android_record_and_rejects_mismatches() {
        let ok = format!(
            r#"{{"schema":1,"host":"facebook.com","account":"100000000000001","cookie":"{HEADER}"}}"#
        );
        let jar = WebSessionCookies::from_android_record(ok.as_bytes()).unwrap();
        assert_eq!(jar.account_id(), 100000000000001);
        let wrong_account = ok.replace("\"account\":\"1000", "\"account\":\"2000");
        let bad_host = ok.replace("facebook.com", "example.com");
        let bad_schema = ok.replace("\"schema\":1", "\"schema\":2");
        let extra = ok.replace("\"schema\":1,", "\"schema\":1,\"x\":1,");
        for bad in [wrong_account, bad_host, bad_schema, extra] {
            assert!(WebSessionCookies::from_android_record(bad.as_bytes()).is_err());
        }
        assert!(matches!(
            WebSessionCookies::from_android_record(b"nope"),
            Err(CookieError::MalformedJson)
        ));
    }

    #[test]
    fn parses_cookie_manager_string() {
        let jar = WebSessionCookies::from_cookie_header(HEADER).unwrap();
        assert_eq!(jar.account_id(), 100000000000001);
        assert_eq!(jar.c_user(), "100000000000001");
        assert_eq!(jar.xs(), "12%3Asynthetic-xs%3A2%3A1700000000");
        assert_eq!(jar.datr(), "synthetic-datr");
        assert_eq!(jar.fr(), Some("synthetic-fr"));
        assert_eq!(jar.sb(), Some("synthetic-sb"));
        assert_eq!(jar.get("wd"), Some("1280x800"));
        assert_eq!(jar.viewport_width(), Some("1280"));
        assert_eq!(jar.len(), 6);
        assert_eq!(
            jar.names().collect::<Vec<_>>(),
            ["c_user", "xs", "datr", "fr", "sb", "wd"]
        );
    }

    #[test]
    fn optional_cookies_may_be_absent_and_values_may_contain_equals() {
        let jar = WebSessionCookies::from_cookie_header(
            " datr=synthetic==; xs=synthetic-xs;c_user=100000000000001; ",
        )
        .unwrap();
        assert_eq!(jar.datr(), "synthetic==");
        assert_eq!(jar.fr(), None);
        assert_eq!(jar.sb(), None);
        assert_eq!(jar.viewport_width(), None);
        assert_eq!(
            jar.cookie_header().as_str(),
            "c_user=100000000000001; xs=synthetic-xs; datr=synthetic=="
        );
    }

    #[test]
    fn cookie_header_orders_required_then_optional_then_others() {
        let jar = WebSessionCookies::from_cookie_header(
            "zz=1; sb=s; presence=p; datr=d; fr=f; xs=x; c_user=100000000000001",
        )
        .unwrap();
        assert_eq!(
            jar.cookie_header().as_str(),
            "c_user=100000000000001; xs=x; datr=d; fr=f; sb=s; presence=p; zz=1"
        );
    }

    #[test]
    fn reports_every_missing_required_cookie() {
        let error = WebSessionCookies::from_cookie_header("xs=synthetic-xs; fr=f").unwrap_err();
        assert_eq!(
            error,
            CookieError::MissingRequired(vec![RequiredCookie::CUser, RequiredCookie::Datr])
        );
        assert_eq!(error.to_string(), "missing required cookies: c_user, datr");
        assert_eq!(
            WebSessionCookies::from_cookie_header("").unwrap_err(),
            CookieError::MissingRequired(RequiredCookie::ALL.to_vec())
        );
    }

    #[test]
    fn rejects_duplicates_by_slot_without_echoing_other_names() {
        let error =
            WebSessionCookies::from_cookie_header("c_user=100000000000001; xs=a; datr=d; xs=b")
                .unwrap_err();
        assert_eq!(error, CookieError::DuplicateName(CookieSlot::Xs));
        let error = WebSessionCookies::from_cookie_header(
            "c_user=100000000000001; xs=a; datr=d; secretish=1; secretish=2",
        )
        .unwrap_err();
        assert_eq!(error, CookieError::DuplicateName(CookieSlot::Other));
        assert!(!error.to_string().contains("secretish"));
    }

    #[test]
    fn rejects_empty_and_unsafe_values() {
        assert_eq!(
            WebSessionCookies::from_cookie_header("c_user=100000000000001; xs=; datr=d")
                .unwrap_err(),
            CookieError::EmptyValue(CookieSlot::Xs)
        );
        assert_eq!(
            WebSessionCookies::from_pairs([
                ("c_user", "100000000000001"),
                ("xs", "has space"),
                ("datr", "d"),
            ])
            .unwrap_err(),
            CookieError::InvalidValue(CookieSlot::Xs)
        );
        assert_eq!(
            WebSessionCookies::from_pairs([
                ("c_user", "100000000000001"),
                ("xs", "x"),
                ("datr", "d"),
                ("sb", "non-ascii-\u{e9}"),
            ])
            .unwrap_err(),
            CookieError::InvalidValue(CookieSlot::Sb)
        );
        let long = "v".repeat(MAX_COOKIE_VALUE_BYTES + 1);
        assert_eq!(
            WebSessionCookies::from_pairs([("c_user", "100000000000001"), ("xs", &long)])
                .unwrap_err(),
            CookieError::InvalidValue(CookieSlot::Xs)
        );
    }

    #[test]
    fn rejects_malformed_pairs_and_names() {
        assert_eq!(
            WebSessionCookies::from_cookie_header("c_user=100000000000001; xs").unwrap_err(),
            CookieError::MalformedPair
        );
        assert_eq!(
            WebSessionCookies::from_cookie_header("=value").unwrap_err(),
            CookieError::InvalidName
        );
        assert_eq!(
            WebSessionCookies::from_cookie_header("bad name=value").unwrap_err(),
            CookieError::InvalidName
        );
    }

    #[test]
    fn validates_c_user_as_canonical_nonzero_u64() {
        for bad in [
            "0",
            "00",
            "0100000000000001",
            "+1",
            "-1",
            "1a",
            "18446744073709551616",
        ] {
            let header = format!("c_user={bad}; xs=x; datr=d");
            assert_eq!(
                WebSessionCookies::from_cookie_header(&header).unwrap_err(),
                CookieError::InvalidAccountId,
                "{bad}"
            );
        }
        let jar =
            WebSessionCookies::from_cookie_header("c_user=18446744073709551615; xs=x; datr=d")
                .unwrap();
        assert_eq!(jar.account_id(), u64::MAX);
    }

    #[test]
    fn rejects_oversized_input_and_too_many_cookies() {
        let big = format!("c_user=1; xs={}", "x".repeat(MAX_COOKIE_INPUT_BYTES));
        assert_eq!(
            WebSessionCookies::from_cookie_header(&big).unwrap_err(),
            CookieError::InputTooLarge
        );
        let many: String = (0..=MAX_COOKIES).map(|n| format!("k{n}=v; ")).collect();
        assert_eq!(
            WebSessionCookies::from_cookie_header(&many).unwrap_err(),
            CookieError::TooManyCookies
        );
        let filler = "v".repeat(MAX_COOKIE_VALUE_BYTES);
        let names: Vec<String> = (0..5).map(|n| format!("k{n}")).collect();
        let pairs = names.iter().map(|name| (name.as_str(), filler.as_str()));
        assert_eq!(
            WebSessionCookies::from_pairs(pairs).unwrap_err(),
            CookieError::InputTooLarge
        );
        let json = vec![b' '; MAX_COOKIE_JSON_BYTES + 1];
        assert_eq!(
            WebSessionCookies::from_json(&json).unwrap_err(),
            CookieError::InputTooLarge
        );
        assert_eq!(
            WebSessionCookies::from_storage_json(&json).unwrap_err(),
            CookieError::InputTooLarge
        );
    }

    #[test]
    fn parses_json_object_and_detects_duplicates() {
        let jar = WebSessionCookies::from_json(
            br#"{"c_user":"100000000000001","xs":"synthetic-xs","datr":"synthetic-datr","sb":"s"}"#,
        )
        .unwrap();
        assert_eq!(jar.account_id(), 100000000000001);
        assert_eq!(jar.sb(), Some("s"));
        assert_eq!(
            WebSessionCookies::from_json(
                br#"{"c_user":"100000000000001","xs":"a","datr":"d","\u0078s":"b"}"#
            )
            .unwrap_err(),
            CookieError::DuplicateName(CookieSlot::Xs)
        );
        for bad in [
            &br#"{"c_user":100000000000001,"xs":"a","datr":"d"}"#[..],
            br#"["c_user","1"]"#,
            br#"{"c_user":"1""#,
            br#"{"c_user":{"nested":"x"}}"#,
        ] {
            assert_eq!(
                WebSessionCookies::from_json(bad).unwrap_err(),
                CookieError::MalformedJson
            );
        }
        assert_eq!(
            WebSessionCookies::from_json(br#"{"xs":"a"}"#).unwrap_err(),
            CookieError::MissingRequired(vec![RequiredCookie::CUser, RequiredCookie::Datr])
        );
    }

    #[test]
    fn storage_round_trip_keeps_every_cookie() {
        let jar = WebSessionCookies::from_cookie_header(
            "c_user=100000000000001; xs=a\"b\\c; datr=d; presence=p",
        )
        .unwrap();
        let stored = jar.to_storage_json();
        assert!(stored.starts_with(br#"{"schema_version":1,"cookies":{"c_user":"#));
        let restored = WebSessionCookies::from_storage_json(&stored).unwrap();
        assert_eq!(
            restored.cookie_header().as_str(),
            jar.cookie_header().as_str()
        );
        assert_eq!(restored.xs(), "a\"b\\c");
        assert_eq!(restored.get("presence"), Some("p"));
    }

    #[test]
    fn storage_rejects_unknown_versions_and_shapes() {
        let cookies = r#""cookies":{"c_user":"100000000000001","xs":"x","datr":"d"}"#;
        for bad in [
            format!(r#"{{"schema_version":2,{cookies}}}"#),
            format!(r#"{{{cookies}}}"#),
            r#"{"schema_version":1}"#.to_owned(),
            format!(r#"{{"schema_version":1,{cookies},"extra":true}}"#),
            format!(r#"{{"schema_version":1,"schema_version":1,{cookies}}}"#),
        ] {
            assert_eq!(
                WebSessionCookies::from_storage_json(bad.as_bytes()).unwrap_err(),
                CookieError::UnsupportedStorageRecord,
                "{bad}"
            );
        }
        assert_eq!(
            WebSessionCookies::from_storage_json(br#"{"schema_version":"1"}"#).unwrap_err(),
            CookieError::MalformedJson
        );
    }

    #[test]
    fn the_login_time_is_read_only_from_a_cookie_of_the_known_shape() {
        let at = |xs: &str| {
            WebSessionCookies::from_cookie_header(&format!("c_user=100000000000001; xs={xs}; datr=d"))
                .unwrap()
                .logged_in_at()
        };
        assert_eq!(at("12%3Asynthetic-xs%3A2%3A1700000000%3A-1%3A-1"), Some(1_700_000_000));
        assert_eq!(at("12:synthetic-xs:2:1700000000"), Some(1_700_000_000));
        for other in ["synthetic-xs", "12:synthetic-xs:2", "12:synthetic-xs:2:-1", "12:synthetic-xs:2:soon",
            "12:synthetic-xs:2:17", "12:synthetic-xs:2:1700000000000"] {
            assert_eq!(at(other), None, "{other}");
        }
    }

    #[test]
    fn debug_shows_names_only() {
        let jar = WebSessionCookies::from_cookie_header(HEADER).unwrap();
        let debug = format!("{jar:?}");
        assert!(debug.contains("\"c_user\"") && debug.contains("\"xs\""));
        for value in [
            "100000000000001",
            "synthetic-xs",
            "synthetic-datr",
            "synthetic-fr",
            "synthetic-sb",
            "1280x800",
        ] {
            assert!(!debug.contains(value), "{value} leaked into {debug}");
        }
        let error =
            WebSessionCookies::from_cookie_header("c_user=0; xs=synthetic-xs; datr=d").unwrap_err();
        assert!(!format!("{error:?} {error}").contains("synthetic-xs"));
    }
}
