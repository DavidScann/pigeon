//! The shape of server answers, for one read-only check. Built only with `shape-recorder`.
//!
//! A [`Table`] counts, per procedure and argument position, which **kind** of value occurred.
//! No number, text, id, name or time from an answer is kept: the only server text is a
//! procedure's name, and only if [`plain_name`] accepts it. Everything else that is written out
//! is from the fixed words below, and counts.

use super::{DecodeError, ProcedureCall, Record, Value};
use std::{
    collections::BTreeMap,
    fmt::{self, Write as _},
    sync::{Mutex, MutexGuard},
};

/// The first line of the table. `tools/native-android-build/verify.py` refuses a library that
/// holds it, and `tools/live-check/shape_report.py` refuses a file without it.
pub const HEADING: &str = "messengpui shape table v1";

/// Local bounds. Calls beyond them are counted in the `dropped` line.
pub const MAX_ENTRIES: usize = 400;
pub const MAX_POSITIONS: usize = 200;
/// No count grows past this, so no count column can hold an id or a time.
const MAX_COUNT: u32 = 999_999_999;
const MAX_NAME: usize = 80;
/// A longer run of digits in a name is taken for an id that a hostile server put there.
const MAX_DIGIT_RUN: usize = 4;
pub const UNREADABLE_NAME: &str = "unreadable name";

/// The kinds counted at a position. The report script holds the same list.
const KINDS: [&str; 33] = [
    "absent",
    "false",
    "true",
    "double",
    "blob",
    "array",
    "map",
    "unknown",
    "string empty",
    "string digits <=8",
    "string digits <=32",
    "string digits <=128",
    "string digits >128",
    "string https <=8",
    "string https <=32",
    "string https <=128",
    "string https >128",
    "string other <=8",
    "string other <=32",
    "string other <=128",
    "string other >128",
    "int 0",
    "int 1",
    "int 2",
    "int -1",
    "int small",
    "int date ms",
    "int date s",
    "int id",
    "int other",
    // Counted apart, beside the kind above: integers from 0 to below 2^31.
    "int below 2^31",
    "int below 2^31 with bit 14",
    // Never counted; keeps the list's length when a kind is added.
    "none",
];
const BELOW: usize = 30;
const BIT_14: usize = 31;

/// Which request an answer answered, as far as the connector knows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Source {
    List,
    Chat,
    OlderMedia,
    Search,
    Presence,
    Other,
}

impl Source {
    fn word(self) -> &'static str {
        match self {
            Source::List => "list",
            Source::Chat => "chat",
            Source::OlderMedia => "older media",
            Source::Search => "search",
            Source::Presence => "presence",
            Source::Other => "other",
        }
    }

    /// From the label of the task a request carried.
    pub fn of_task(label: &str) -> Self {
        match label {
            "145" => Source::List,
            "228" => Source::Chat,
            "105" => Source::OlderMedia,
            "30" | "107" => Source::Search,
            "184" => Source::Presence,
            _ => Source::Other,
        }
    }
}

/// Where an answer stopped being readable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    Page,
    Envelope,
    Payload,
    Record,
}

impl Stage {
    fn word(self) -> &'static str {
        match self {
            Stage::Page => "page",
            Stage::Envelope => "envelope",
            Stage::Payload => "payload",
            Stage::Record => "record",
        }
    }
}

/// The variant of a decode error, without what it holds: an undeclared procedure's error
/// carries a name the server chose.
pub fn decode_error_name(error: &DecodeError) -> &'static str {
    use DecodeError as E;
    match error {
        E::Json => "Json",
        E::NotAnObject => "NotAnObject",
        E::MissingStep => "MissingStep",
        E::InvalidEnvelope(_) => "InvalidEnvelope",
        E::InvalidDeclarations => "InvalidDeclarations",
        E::MalformedStep => "MalformedStep",
        E::UnexpectedObject => "UnexpectedObject",
        E::UnsupportedOpcode(_) => "UnsupportedOpcode",
        E::OperandCount { .. } => "OperandCount",
        E::OperandType { .. } => "OperandType",
        E::InvalidI64 => "InvalidI64",
        E::InvalidBlob => "InvalidBlob",
        E::I64Overflow => "I64Overflow",
        E::InvalidCondition => "InvalidCondition",
        E::UnsetSlot(_) => "UnsetSlot",
        E::InvalidProcedureName => "InvalidProcedureName",
        E::UndeclaredProcedure(_) => "UndeclaredProcedure",
        E::HiddenProcedureCall { .. } => "HiddenProcedureCall",
        E::ResourceLimit(_) => "ResourceLimit",
    }
}

/// A procedure name as it may be written: it starts with a letter, holds only ASCII letters,
/// digits and `_`, is at most 80 bytes and holds no long run of digits.
pub fn plain_name(name: &str) -> &str {
    let mut digits = 0;
    let plain = name.len() <= MAX_NAME
        && name.bytes().next().is_some_and(|b| b.is_ascii_alphabetic())
        && name.bytes().all(|b| {
            digits = if b.is_ascii_digit() { digits + 1 } else { 0 };
            digits <= MAX_DIGIT_RUN && (b.is_ascii_alphanumeric() || b == b'_')
        });
    if plain { name } else { UNREADABLE_NAME }
}

/// Plausible dates, from 2004 to 2100.
const DATE_S: std::ops::Range<i64> = 1_072_915_200..4_102_444_800;
const DATE_MS: std::ops::Range<i64> = 1_072_915_200_000..4_102_444_800_000;

/// The kind of a value, as an index into [`KINDS`].
fn kind(value: &Value) -> usize {
    let length = |text: &str| match text.len() {
        0..=8 => 0,
        9..=32 => 1,
        33..=128 => 2,
        _ => 3,
    };
    match value {
        Value::Undefined | Value::Null => 0,
        Value::Bool(false) => 1,
        Value::Bool(true) => 2,
        Value::F64(_) => 3,
        Value::Blob(_) => 4,
        Value::Array(_) => 5,
        Value::Map(_) => 6,
        Value::Unknown => 7,
        Value::String(text) if text.is_empty() => 8,
        Value::String(text) => {
            let first = if text.bytes().all(|b| b.is_ascii_digit()) {
                9
            } else if text.starts_with("https://") {
                13
            } else {
                17
            };
            first + length(text)
        }
        Value::I64(number) => match *number {
            0 => 21,
            1 => 22,
            2 => 23,
            -1 => 24,
            3..=999 => 25,
            n if DATE_MS.contains(&n) => 26,
            n if DATE_S.contains(&n) => 27,
            n if n > 1_000_000_000_000 => 28,
            _ => 29,
        },
    }
}

/// Byte length class of an answer that could not be read.
fn size(bytes: usize) -> &'static str {
    match bytes {
        0..=128 => "<=128",
        129..=1024 => "<=1024",
        1025..=16384 => "<=16384",
        _ => ">16384",
    }
}

fn add(count: &mut u32) {
    *count = (*count + 1).min(MAX_COUNT);
}

struct Entry {
    known: bool,
    calls: u32,
    positions: Vec<[u32; KINDS.len()]>,
}

/// The counts. `Debug` shows only how many entries there are.
pub struct Table {
    entries: BTreeMap<(Source, String, usize), Entry>,
    unreadable: BTreeMap<(Source, Stage, &'static str, &'static str), u32>,
    dropped: u32,
    changes: u64,
}

impl Default for Table {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for Table {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Table")
            .field("entries", &self.entries.len())
            .field("unreadable", &self.unreadable.len())
            .finish()
    }
}

impl Table {
    pub const fn new() -> Self {
        Self { entries: BTreeMap::new(), unreadable: BTreeMap::new(), dropped: 0, changes: 0 }
    }

    /// Grows with everything added, so that a writer can tell whether there is news.
    pub fn changes(&self) -> u64 {
        self.changes
    }

    pub fn calls(&mut self, source: Source, calls: &[ProcedureCall]) {
        for call in calls {
            self.changes += 1;
            let key = (source, plain_name(&call.name).to_owned(), call.args.len());
            if !self.entries.contains_key(&key) && self.entries.len() >= MAX_ENTRIES {
                add(&mut self.dropped);
                continue;
            }
            let entry = self.entries.entry(key).or_insert_with(|| Entry {
                known: !matches!(Record::from_call(call), Ok(Record::Unhandled { .. })),
                calls: 0,
                positions: vec![[0; KINDS.len()]; call.args.len().min(MAX_POSITIONS)],
            });
            if entry.calls == MAX_COUNT {
                continue;
            }
            entry.calls += 1;
            for (counts, value) in entry.positions.iter_mut().zip(&call.args) {
                add(&mut counts[kind(value)]);
                if let Value::I64(number @ 0..=0x7fff_ffff) = value {
                    add(&mut counts[BELOW]);
                    if number & 16_384 != 0 {
                        add(&mut counts[BIT_14]);
                    }
                }
            }
        }
    }

    /// An answer that could not be read: its length class and the error's name, nothing else.
    pub fn unreadable(&mut self, source: Source, stage: Stage, error: &'static str, bytes: usize) {
        self.changes += 1;
        add(self.unreadable.entry((source, stage, error, size(bytes))).or_default());
    }

    /// The table as tab-separated lines.
    pub fn render(&self) -> String {
        let mut out = String::new();
        out.push_str(HEADING);
        out.push('\n');
        let _ = writeln!(out, "dropped\t{}", self.dropped);
        for ((source, name, arguments), entry) in &self.entries {
            let source = source.word();
            let known = if entry.known { "known" } else { "unknown" };
            let _ = writeln!(out, "entry\t{source}\t{name}\t{arguments}\t{known}\t{}", entry.calls);
            for (position, counts) in entry.positions.iter().enumerate() {
                for (kind, count) in KINDS.iter().zip(counts) {
                    if *count > 0 {
                        let _ = writeln!(out, "pos\t{source}\t{name}\t{arguments}\t{position}\t{kind}\t{count}");
                    }
                }
            }
        }
        for ((source, stage, error, size), count) in &self.unreadable {
            let _ = writeln!(out, "unreadable\t{}\t{}\t{error}\t{size}\t{count}", source.word(), stage.word());
        }
        out
    }
}

/// The one table of the process, which the connector fills and the app writes out.
static TABLE: Mutex<Table> = Mutex::new(Table::new());

pub fn table() -> MutexGuard<'static, Table> {
    TABLE.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests;

/// Addresses of the public script files a signed-in messages page names, for one read-only
/// check: only `https://static.xx.fbcdn.net/rsrc.php/...js` addresses made of plain address
/// characters are kept, never anything else of the page.
static SCRIPTS: Mutex<std::collections::BTreeSet<String>> = Mutex::new(std::collections::BTreeSet::new());
const MAX_SCRIPTS: usize = 20_000;

/// Note the script addresses in a page.
pub fn note_scripts(html: &[u8]) {
    const HOST: &[u8] = b"static.xx.fbcdn.net";
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = html[at..].windows(HOST.len()).position(|w| w == HOST) {
        let start = at + offset;
        let mut end = start;
        let mut address = String::from("https://");
        while end < html.len() && address.len() < 300 {
            match html[end] {
                b'\\' if html.get(end + 1) == Some(&b'/') => {
                    address.push('/');
                    end += 2;
                }
                byte @ (b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'/' | b'_' | b'-') => {
                    address.push(byte as char);
                    end += 1;
                }
                _ => break,
            }
        }
        if address.starts_with("https://static.xx.fbcdn.net/rsrc.php/") && address.ends_with(".js") {
            found.push(address);
        }
        at = end.max(start + 1);
    }
    let mut scripts = SCRIPTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for address in found {
        if scripts.len() >= MAX_SCRIPTS {
            break;
        }
        scripts.insert(address);
    }
}

/// The noted addresses, one per line.
pub fn scripts() -> String {
    let scripts = SCRIPTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    scripts.iter().map(|s| format!("{s}\n")).collect()
}

#[cfg(test)]
mod script_tests {
    #[test]
    fn only_public_script_addresses_are_kept() {
        super::note_scripts(br#"{"src":"https:\/\/static.xx.fbcdn.net\/rsrc.php\/v4\/yA\/r\/Abc-_1.js?_nc_x=SECRET","c_user":"12345","x":"https://static.xx.fbcdn.net/rsrc.php/v4/y1/r/Img.png","y":"https://static.xx.fbcdn.net/rsrc.php/v4i/yB/l/en_US/Def.js"}"#);
        let all = super::scripts();
        assert!(all.contains("https://static.xx.fbcdn.net/rsrc.php/v4/yA/r/Abc-_1.js\n"));
        assert!(all.contains("https://static.xx.fbcdn.net/rsrc.php/v4i/yB/l/en_US/Def.js\n"));
        assert!(!all.contains("SECRET") && !all.contains("12345") && !all.contains(".png"));
    }
}
