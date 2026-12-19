//! The binary node codec: WhatsApp-style "binary XML".
//!
//! # Wire format
//!
//! A stanza is one flag byte (bit `0x02` set means the rest is
//! zlib-compressed; other bits are ignored) followed by one node.
//!
//! A node is a list whose first element is the tag, followed by attribute
//! key/value pairs, followed by an optional content element. The list header
//! is `248, n:u8` or `249, n:u16` (`0` for an empty list), and `n` counts the
//! tag, two items per attribute, and the content if present, so an even `n`
//! means the node has content.
//!
//! Every other value starts with a type byte:
//!
//! | byte | meaning |
//! |---|---|
//! | `0` | empty list (no value) |
//! | `1..=235` | single-byte dictionary token |
//! | `236..=239` | double-byte token, next byte indexes dictionary 0..=3 |
//! | `245` | interop JID: user, device `u16`, integrator `u16`, server |
//! | `246` | Messenger JID: user, device `u16`, server (must be `msgr`) |
//! | `247` | agent+device JID: agent `u8`, device `u8`, user |
//! | `248`, `249` | list of nodes, size `u8` / `u16` |
//! | `250` | JID pair: user (`0` if empty), server |
//! | `251` | hex-packed string: count byte (`0x80` = odd), nibbles `0-9A-F` |
//! | `252`, `253`, `254` | bytes, length `u8` / `u20` / `u32` |
//! | `255` | nibble-packed string: nibbles `0-9`, `-`=10, `.`=11, `15`=pad |
//!
//! Bytes that appear as an attribute key/value or tag are read as UTF-8
//! strings; as node content they stay bytes.
//!
//! # Limits
//!
//! Decoding runs under [`Limits`]: nesting depth, total nodes, attributes
//! per node, children per list, and decompressed size. Every length is
//! checked against the input that is actually left before anything is
//! allocated.

use crate::{
    frame::MAX_FRAME_PAYLOAD,
    jid::{INTEROP_SERVER, Jid, MESSENGER_SERVER},
    noise::TAG_LEN,
    tokens::{DOUBLE_BYTE, SINGLE_BYTE},
};
use std::{collections::HashMap, fmt, io::Read, sync::OnceLock};

const LIST_EMPTY: u8 = 0;
const DICTIONARY_0: u8 = 236;
const INTEROP_JID: u8 = 245;
const FB_JID: u8 = 246;
const AD_JID: u8 = 247;
const LIST_8: u8 = 248;
const LIST_16: u8 = 249;
const JID_PAIR: u8 = 250;
const HEX_8: u8 = 251;
const BINARY_8: u8 = 252;
const BINARY_20: u8 = 253;
const BINARY_32: u8 = 254;
const NIBBLE_8: u8 = 255;
/// Longest string the packed encodings can hold.
const PACKED_MAX: usize = 127;
/// Flag bit meaning "zlib compressed".
const FLAG_COMPRESSED: u8 = 2;

/// An attribute value: a string, or a JID in its dedicated encoding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Str(String),
    Jid(Jid),
}

impl From<&str> for Value {
    fn from(value: &str) -> Self {
        Self::Str(value.to_owned())
    }
}

impl From<String> for Value {
    fn from(value: String) -> Self {
        Self::Str(value)
    }
}

impl From<Jid> for Value {
    fn from(value: Jid) -> Self {
        Self::Jid(value)
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Str(text) => f.write_str(text),
            Self::Jid(jid) => jid.fmt(f),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Content {
    #[default]
    None,
    /// Content that arrived as a dictionary token or packed string. Text
    /// that is not a token or packable is encoded as bytes and decodes as
    /// [`Content::Bytes`].
    Text(String),
    Bytes(Vec<u8>),
    Jid(Jid),
    Children(Vec<Node>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Node {
    pub tag: String,
    /// Attributes in wire order. Empty-string values are not encoded.
    pub attrs: Vec<(String, Value)>,
    pub content: Content,
}

impl Node {
    pub fn new(tag: impl Into<String>) -> Self {
        Self {
            tag: tag.into(),
            attrs: Vec::new(),
            content: Content::None,
        }
    }

    pub fn with_attr(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.attrs.push((key.into(), value.into()));
        self
    }

    pub fn with_children(mut self, children: Vec<Node>) -> Self {
        self.content = Content::Children(children);
        self
    }

    pub fn with_bytes(mut self, bytes: impl Into<Vec<u8>>) -> Self {
        self.content = Content::Bytes(bytes.into());
        self
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.content = Content::Text(text.into());
        self
    }

    pub fn attr(&self, key: &str) -> Option<&Value> {
        self.attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// The attribute as text, rendering a JID value in its string form.
    pub fn attr_string(&self, key: &str) -> Option<String> {
        self.attr(key).map(ToString::to_string)
    }

    /// The attribute as a JID, parsing it when it arrived as a string.
    pub fn attr_jid(&self, key: &str) -> Option<Jid> {
        match self.attr(key)? {
            Value::Jid(jid) => Some(jid.clone()),
            Value::Str(text) => Jid::parse(text).ok(),
        }
    }

    pub fn children(&self) -> &[Node] {
        match &self.content {
            Content::Children(children) => children,
            _ => &[],
        }
    }

    pub fn child(&self, tag: &str) -> Option<&Node> {
        self.children().iter().find(|child| child.tag == tag)
    }

    /// Content as bytes, whether it arrived as bytes or as text.
    pub fn content_bytes(&self) -> Option<&[u8]> {
        match &self.content {
            Content::Bytes(bytes) => Some(bytes),
            Content::Text(text) => Some(text.as_bytes()),
            _ => None,
        }
    }
}

/// Resource limits for decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_depth: usize,
    pub max_nodes: usize,
    pub max_attrs: usize,
    pub max_children: usize,
    /// Cap on the size of a stanza after decompression.
    pub max_decompressed: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_nodes: 200_000,
            max_attrs: 512,
            max_children: 65_535,
            max_decompressed: MAX_FRAME_PAYLOAD,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The input ended inside a value.
    Truncated,
    /// A stanza with no bytes at all.
    Empty,
    /// Bytes left over after the node.
    TrailingBytes {
        left: usize,
    },
    InvalidToken {
        token: u8,
    },
    /// A token that exists in the framing but not in the dictionary (never
    /// happens with the shipped tables; kept for safety).
    UnknownDictionaryEntry,
    InvalidUtf8,
    InvalidPackedString,
    /// A list with no elements where a node is required, or an empty tag.
    InvalidNode,
    /// An attribute key that is not a string, or a value that is neither a
    /// string nor a JID.
    InvalidAttribute,
    InvalidJid(&'static str),
    /// A list header where a string or bytes were needed, or the reverse.
    UnexpectedType {
        token: u8,
    },
    LimitExceeded(&'static str),
    Decompress,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("binary node is truncated"),
            Self::Empty => f.write_str("empty stanza"),
            Self::TrailingBytes { left } => write!(f, "{left} unexpected bytes after the node"),
            Self::InvalidToken { token } => write!(f, "invalid token {token}"),
            Self::UnknownDictionaryEntry => f.write_str("unknown dictionary entry"),
            Self::InvalidUtf8 => f.write_str("string is not valid UTF-8"),
            Self::InvalidPackedString => f.write_str("invalid nibble or hex packed string"),
            Self::InvalidNode => f.write_str("invalid node"),
            Self::InvalidAttribute => f.write_str("invalid attribute"),
            Self::InvalidJid(why) => write!(f, "invalid JID: {why}"),
            Self::UnexpectedType { token } => write!(f, "unexpected value type {token}"),
            Self::LimitExceeded(what) => write!(f, "decoding limit exceeded: {what}"),
            Self::Decompress => f.write_str("failed to decompress stanza"),
        }
    }
}

impl std::error::Error for DecodeError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// Empty tag.
    EmptyTag,
    TooManyItems,
    /// A string is too long for its encoding.
    StringTooLong,
    JidDeviceOutOfRange,
    InvalidJid(&'static str),
    /// The encoded stanza would not fit one encrypted frame.
    TooLarge,
}

impl fmt::Display for EncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyTag => "node tag is empty",
            Self::TooManyItems => "too many attributes or children for one list",
            Self::StringTooLong => "string is too long to encode",
            Self::JidDeviceOutOfRange => "JID device does not fit its encoding",
            Self::InvalidJid(why) => why,
            Self::TooLarge => "encoded stanza does not fit one frame",
        })
    }
}

impl std::error::Error for EncodeError {}

fn single_tokens() -> &'static HashMap<&'static str, u8> {
    static MAP: OnceLock<HashMap<&'static str, u8>> = OnceLock::new();
    MAP.get_or_init(|| {
        SINGLE_BYTE
            .iter()
            .enumerate()
            .filter(|(_, token)| !token.is_empty())
            .map(|(index, token)| (*token, index as u8))
            .collect()
    })
}

fn double_tokens() -> &'static HashMap<&'static str, (u8, u8)> {
    static MAP: OnceLock<HashMap<&'static str, (u8, u8)>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut map = HashMap::new();
        for (dict, tokens) in DOUBLE_BYTE.iter().enumerate() {
            for (index, token) in tokens.iter().enumerate() {
                map.insert(*token, (dict as u8, index as u8));
            }
        }
        map
    })
}

// ---------------------------------------------------------------- encoding

struct Encoder {
    out: Vec<u8>,
}

impl Encoder {
    fn byte_length(&mut self, len: usize) -> Result<(), EncodeError> {
        if len < 256 {
            self.out.extend([BINARY_8, len as u8]);
        } else if len < (1 << 20) {
            self.out.extend([
                BINARY_20,
                (len >> 16) as u8 & 0x0F,
                (len >> 8) as u8,
                len as u8,
            ]);
        } else if len <= MAX_FRAME_PAYLOAD {
            self.out.push(BINARY_32);
            self.out.extend((len as u32).to_be_bytes());
        } else {
            return Err(EncodeError::TooLarge);
        }
        Ok(())
    }

    fn list_start(&mut self, size: usize) -> Result<(), EncodeError> {
        match size {
            0 => self.out.push(LIST_EMPTY),
            1..=255 => self.out.extend([LIST_8, size as u8]),
            256..=65535 => {
                self.out.push(LIST_16);
                self.out.extend((size as u16).to_be_bytes());
            }
            _ => return Err(EncodeError::TooManyItems),
        }
        Ok(())
    }

    fn pack(&mut self, text: &str, kind: u8) {
        let bytes = text.as_bytes();
        let value = |byte: u8| match (kind, byte) {
            (_, b'0'..=b'9') => byte - b'0',
            (NIBBLE_8, b'-') => 10,
            (NIBBLE_8, b'.') => 11,
            (HEX_8, b'A'..=b'F') => byte - b'A' + 10,
            _ => unreachable!("validated before packing"),
        };
        self.out.push(kind);
        let pairs = bytes.len().div_ceil(2);
        self.out
            .push(pairs as u8 | if bytes.len() % 2 == 1 { 0x80 } else { 0 });
        for chunk in bytes.chunks(2) {
            let high = value(chunk[0]);
            let low = chunk.get(1).map_or(15, |b| value(*b));
            self.out.push(high << 4 | low);
        }
    }

    fn string(&mut self, text: &str) -> Result<(), EncodeError> {
        if let Some(index) = single_tokens().get(text) {
            self.out.push(*index);
        } else if let Some((dict, index)) = double_tokens().get(text) {
            self.out.extend([DICTIONARY_0 + dict, *index]);
        } else if !text.is_empty()
            && text.len() <= PACKED_MAX
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
        {
            self.pack(text, NIBBLE_8);
        } else if !text.is_empty()
            && text.len() <= PACKED_MAX
            && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F'))
        {
            self.pack(text, HEX_8);
        } else {
            self.byte_length(text.len())?;
            self.out.extend_from_slice(text.as_bytes());
        }
        Ok(())
    }

    fn jid(&mut self, jid: &Jid) -> Result<(), EncodeError> {
        let server = jid.server.as_str();
        use crate::jid::{
            DEFAULT_USER_SERVER, HIDDEN_USER_SERVER, HOSTED_LID_SERVER, HOSTED_SERVER,
        };
        if ((server == DEFAULT_USER_SERVER || server == HIDDEN_USER_SERVER) && jid.device > 0)
            || server == HOSTED_SERVER
            || server == HOSTED_LID_SERVER
        {
            let device = u8::try_from(jid.device).map_err(|_| EncodeError::JidDeviceOutOfRange)?;
            self.out.extend([AD_JID, jid.actual_agent(), device]);
            self.string(&jid.user)
        } else if server == MESSENGER_SERVER {
            self.out.push(FB_JID);
            self.string(&jid.user)?;
            self.out.extend(jid.device.to_be_bytes());
            self.string(server)
        } else if server == INTEROP_SERVER {
            self.out.push(INTEROP_JID);
            self.string(&jid.user)?;
            self.out.extend(jid.device.to_be_bytes());
            self.out.extend(jid.integrator.to_be_bytes());
            self.string(server)
        } else if server.is_empty() {
            Err(EncodeError::InvalidJid("JID has no server"))
        } else {
            self.out.push(JID_PAIR);
            if jid.user.is_empty() {
                self.out.push(LIST_EMPTY);
            } else {
                self.string(&jid.user)?;
            }
            self.string(server)
        }
    }

    fn value(&mut self, value: &Value) -> Result<(), EncodeError> {
        match value {
            Value::Str(text) => self.string(text),
            Value::Jid(jid) => self.jid(jid),
        }
    }

    fn node(&mut self, node: &Node, depth: usize) -> Result<(), EncodeError> {
        if node.tag.is_empty() {
            return Err(EncodeError::EmptyTag);
        }
        if depth > Limits::default().max_depth {
            return Err(EncodeError::TooManyItems);
        }
        let attrs = node
            .attrs
            .iter()
            .filter(|(_, value)| !matches!(value, Value::Str(text) if text.is_empty()));
        let attr_count = attrs.clone().count();
        let has_content = match &node.content {
            Content::None => false,
            Content::Children(children) => !children.is_empty(),
            _ => true,
        };
        self.list_start(2 * attr_count + 1 + usize::from(has_content))?;
        self.string(&node.tag)?;
        for (key, value) in attrs {
            self.string(key)?;
            self.value(value)?;
        }
        match &node.content {
            Content::None => {}
            Content::Text(text) => self.string(text)?,
            Content::Bytes(bytes) => {
                self.byte_length(bytes.len())?;
                self.out.extend_from_slice(bytes);
            }
            Content::Jid(jid) => self.jid(jid)?,
            Content::Children(children) => {
                if !children.is_empty() {
                    self.list_start(children.len())?;
                    for child in children {
                        self.node(child, depth + 1)?;
                    }
                }
            }
        }
        if self.out.len() > MAX_FRAME_PAYLOAD - TAG_LEN {
            return Err(EncodeError::TooLarge);
        }
        Ok(())
    }
}

/// Encodes a node as an uncompressed stanza: a zero flag byte, then the node.
pub fn encode(node: &Node) -> Result<Vec<u8>, EncodeError> {
    let mut encoder = Encoder { out: vec![0] };
    encoder.node(node, 0)?;
    Ok(encoder.out)
}

// ---------------------------------------------------------------- decoding

/// Decodes a stanza as received: handles the flag byte and decompression.
pub fn decode(stanza: &[u8], limits: &Limits) -> Result<Node, DecodeError> {
    let (&flags, rest) = stanza.split_first().ok_or(DecodeError::Empty)?;
    if flags & FLAG_COMPRESSED != 0 {
        let mut inflated = Vec::new();
        let cap = limits.max_decompressed as u64;
        flate2::read::ZlibDecoder::new(rest)
            .take(cap + 1)
            .read_to_end(&mut inflated)
            .map_err(|_| DecodeError::Decompress)?;
        if inflated.len() as u64 > cap {
            return Err(DecodeError::LimitExceeded("decompressed size"));
        }
        decode_node(&inflated, limits)
    } else {
        decode_node(rest, limits)
    }
}

/// Decodes one node with no flag byte, rejecting trailing bytes.
pub fn decode_node(data: &[u8], limits: &Limits) -> Result<Node, DecodeError> {
    let mut decoder = Decoder {
        data,
        pos: 0,
        limits,
        nodes: 0,
    };
    let node = decoder.node(0)?;
    match data.len() - decoder.pos {
        0 => Ok(node),
        left => Err(DecodeError::TrailingBytes { left }),
    }
}

enum Item {
    Empty,
    Str(String),
    Bytes(Vec<u8>),
    Jid(Jid),
    List(Vec<Node>),
}

struct Decoder<'a> {
    data: &'a [u8],
    pos: usize,
    limits: &'a Limits,
    nodes: usize,
}

impl Decoder<'_> {
    fn left(&self) -> usize {
        self.data.len() - self.pos
    }

    fn take(&mut self, len: usize) -> Result<&[u8], DecodeError> {
        if len > self.left() {
            return Err(DecodeError::Truncated);
        }
        let bytes = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn list_size(&mut self, token: u8) -> Result<usize, DecodeError> {
        match token {
            LIST_EMPTY => Ok(0),
            LIST_8 => Ok(usize::from(self.u8()?)),
            LIST_16 => Ok(usize::from(self.u16()?)),
            token => Err(DecodeError::UnexpectedType { token }),
        }
    }

    fn packed(&mut self, kind: u8) -> Result<String, DecodeError> {
        let head = self.u8()?;
        let odd = head & 0x80 != 0;
        let pairs = usize::from(head & 0x7F);
        let bytes = self.take(pairs)?;
        let mut text = String::with_capacity(pairs * 2);
        for (index, byte) in bytes.iter().enumerate() {
            let last = index + 1 == pairs;
            for (half, nibble) in [byte >> 4, byte & 0x0F].into_iter().enumerate() {
                let pad = last && odd && half == 1;
                let ch = match (kind, nibble) {
                    (_, 0..=9) => char::from(b'0' + nibble),
                    (NIBBLE_8, 10) => '-',
                    (NIBBLE_8, 11) => '.',
                    (HEX_8, 10..=15) => char::from(b'A' + nibble - 10),
                    // Padding nibble of an odd-length nibble string.
                    (NIBBLE_8, 15) if pad => continue,
                    _ => return Err(DecodeError::InvalidPackedString),
                };
                if pad && kind == HEX_8 {
                    // Hex padding is also 15 ('F') and is dropped.
                    if nibble != 15 {
                        return Err(DecodeError::InvalidPackedString);
                    }
                    continue;
                }
                text.push(ch);
            }
        }
        if odd && pairs == 0 {
            return Err(DecodeError::InvalidPackedString);
        }
        Ok(text)
    }

    fn string_from(&mut self, len: usize) -> Result<String, DecodeError> {
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| DecodeError::InvalidUtf8)
    }

    /// Reads one value. `as_string` controls whether binary blobs become
    /// strings (attributes, tags, JID parts) or stay bytes (node content).
    fn item(&mut self, as_string: bool, depth: usize) -> Result<Item, DecodeError> {
        let token = self.u8()?;
        match token {
            LIST_EMPTY => Ok(Item::Empty),
            LIST_8 | LIST_16 => {
                let size = self.list_size(token)?;
                if size > self.limits.max_children {
                    return Err(DecodeError::LimitExceeded("children in one list"));
                }
                // Each child needs at least two bytes; reject absurd sizes
                // before reserving memory.
                if size > self.left() {
                    return Err(DecodeError::Truncated);
                }
                let mut nodes = Vec::with_capacity(size);
                for _ in 0..size {
                    nodes.push(self.node(depth + 1)?);
                }
                Ok(Item::List(nodes))
            }
            BINARY_8 | BINARY_20 | BINARY_32 => {
                let len = match token {
                    BINARY_8 => usize::from(self.u8()?),
                    BINARY_20 => {
                        let b = self.take(3)?;
                        (usize::from(b[0] & 0x0F) << 16)
                            | (usize::from(b[1]) << 8)
                            | usize::from(b[2])
                    }
                    _ => {
                        let b = self.take(4)?;
                        u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize
                    }
                };
                if as_string {
                    self.string_from(len).map(Item::Str)
                } else {
                    self.take(len).map(|bytes| Item::Bytes(bytes.to_vec()))
                }
            }
            DICTIONARY_0..=239 => {
                let index = usize::from(self.u8()?);
                DOUBLE_BYTE[usize::from(token - DICTIONARY_0)]
                    .get(index)
                    .map(|text| Item::Str((*text).to_owned()))
                    .ok_or(DecodeError::UnknownDictionaryEntry)
            }
            NIBBLE_8 | HEX_8 => self.packed(token).map(Item::Str),
            JID_PAIR => {
                let user = self.jid_part()?;
                let server = self
                    .jid_part()?
                    .ok_or(DecodeError::InvalidJid("pair without server"))?;
                Ok(Item::Jid(Jid::new(user.unwrap_or_default(), server)))
            }
            FB_JID => {
                let user = self
                    .jid_part()?
                    .ok_or(DecodeError::InvalidJid("missing user"))?;
                let device = self.u16()?;
                let server = self.jid_part()?;
                if server.as_deref() != Some(MESSENGER_SERVER) {
                    return Err(DecodeError::InvalidJid("Messenger JID without msgr server"));
                }
                Ok(Item::Jid(Jid::messenger(user, device)))
            }
            INTEROP_JID => {
                let user = self
                    .jid_part()?
                    .ok_or(DecodeError::InvalidJid("missing user"))?;
                let device = self.u16()?;
                let integrator = self.u16()?;
                let server = self.jid_part()?;
                if server.as_deref() != Some(INTEROP_SERVER) {
                    return Err(DecodeError::InvalidJid(
                        "interop JID without interop server",
                    ));
                }
                Ok(Item::Jid(Jid {
                    integrator,
                    device,
                    ..Jid::new(user, INTEROP_SERVER)
                }))
            }
            AD_JID => {
                let agent = self.u8()?;
                let device = self.u8()?;
                let user = self
                    .jid_part()?
                    .ok_or(DecodeError::InvalidJid("missing user"))?;
                Ok(Item::Jid(Jid::from_agent_device(user, agent, device)))
            }
            1..=235 => Ok(Item::Str(SINGLE_BYTE[usize::from(token)].to_owned())),
            token => Err(DecodeError::InvalidToken { token }),
        }
    }

    /// A string part of a JID: `None` for the empty-list marker.
    fn jid_part(&mut self) -> Result<Option<String>, DecodeError> {
        match self.item(true, 0)? {
            Item::Str(text) => Ok(Some(text)),
            Item::Empty => Ok(None),
            _ => Err(DecodeError::InvalidJid("part is not a string")),
        }
    }

    fn node(&mut self, depth: usize) -> Result<Node, DecodeError> {
        if depth > self.limits.max_depth {
            return Err(DecodeError::LimitExceeded("nesting depth"));
        }
        self.nodes += 1;
        if self.nodes > self.limits.max_nodes {
            return Err(DecodeError::LimitExceeded("node count"));
        }
        let header = self.u8()?;
        let size = self.list_size(header)?;
        if size == 0 {
            return Err(DecodeError::InvalidNode);
        }
        let attr_count = (size - 1) / 2;
        if attr_count > self.limits.max_attrs {
            return Err(DecodeError::LimitExceeded("attributes in one node"));
        }
        let tag = match self.item(true, depth)? {
            Item::Str(tag) if !tag.is_empty() => tag,
            _ => return Err(DecodeError::InvalidNode),
        };
        let mut attrs = Vec::with_capacity(attr_count.min(self.left() / 2));
        for _ in 0..attr_count {
            let key = match self.item(true, depth)? {
                Item::Str(key) => key,
                _ => return Err(DecodeError::InvalidAttribute),
            };
            let value = match self.item(true, depth)? {
                Item::Str(text) => Value::Str(text),
                Item::Jid(jid) => Value::Jid(jid),
                _ => return Err(DecodeError::InvalidAttribute),
            };
            attrs.push((key, value));
        }
        let content = if size % 2 == 0 {
            match self.item(false, depth)? {
                Item::Empty => Content::None,
                Item::Str(text) => Content::Text(text),
                Item::Bytes(bytes) => Content::Bytes(bytes),
                Item::Jid(jid) => Content::Jid(jid),
                Item::List(children) => Content::Children(children),
            }
        } else {
            Content::None
        };
        Ok(Node {
            tag,
            attrs,
            content,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits::default()
    }

    fn roundtrip(node: &Node) -> Node {
        let wire = encode(node).unwrap();
        assert_eq!(wire[0], 0);
        decode(&wire, &limits()).unwrap()
    }

    #[test]
    fn known_bytes_for_a_receipt() {
        // Tokens: receipt = 7, id = 8, from = 6, s.whatsapp.net = 3.
        let node = Node::new("receipt")
            .with_attr("id", "98765")
            .with_attr("from", Jid::new("1234", "s.whatsapp.net"));
        let wire = encode(&node).unwrap();
        assert_eq!(
            wire,
            [
                0, LIST_8, 5, 7, 8, NIBBLE_8, 0x83, 0x98, 0x76, 0x5F, 6, JID_PAIR, NIBBLE_8, 2,
                0x12, 0x34, 3
            ]
        );
        assert_eq!(decode(&wire, &limits()).unwrap(), node);
    }

    #[test]
    fn packed_strings_round_trip_including_odd_lengths() {
        for text in [
            "1",
            "12",
            "123",
            "-1.5",
            "0123456789.-",
            "ABC",
            "DEADBEEF",
            "A",
            "F0F",
        ] {
            let node = Node::new("x").with_attr("k", text);
            assert_eq!(roundtrip(&node), node, "{text}");
        }
        // Hex "ABC" is hex-packed: head 0x82 (two bytes, odd), pad nibble F.
        let mut enc = Encoder { out: Vec::new() };
        enc.string("ABC").unwrap();
        assert_eq!(enc.out, [HEX_8, 0x82, 0xAB, 0xCF]);
        let mut enc = Encoder { out: Vec::new() };
        enc.string("1-.").unwrap();
        assert_eq!(enc.out, [NIBBLE_8, 0x82, 0x1A, 0xBF]);
    }

    #[test]
    fn long_strings_and_unicode_use_binary_forms() {
        let long = "ü".repeat(200);
        let node = Node::new("x")
            .with_attr("k", long.as_str())
            .with_bytes(vec![7; 70_000]);
        let wire = encode(&node).unwrap();
        assert!(wire.contains(&BINARY_20));
        assert_eq!(decode(&wire, &limits()).unwrap(), node);
        let digits = "1".repeat(128);
        let node = Node::new("x").with_attr("k", digits.as_str());
        assert_eq!(roundtrip(&node), node);
    }

    #[test]
    fn jid_forms_round_trip() {
        for jid in [
            Jid::messenger("100012345678901", 0),
            Jid::messenger("100012345678901", 42),
            Jid::new("1234", "s.whatsapp.net"),
            Jid::parse("1234:7@s.whatsapp.net").unwrap(),
            Jid::parse("1234:7@lid").unwrap(),
            Jid::new("", "s.whatsapp.net"),
            Jid::new("group-id", "g.us"),
            Jid {
                user: "55".into(),
                device: 3,
                integrator: 9,
                server: "interop".into(),
                agent: 0,
            },
            Jid::new("77", "hosted"),
        ] {
            let node = Node::new("iq").with_attr("to", jid.clone());
            let back = roundtrip(&node);
            assert_eq!(back.attr("to"), Some(&Value::Jid(jid.clone())), "{jid}");
        }
        // The Messenger form is the dedicated 246 encoding.
        let wire = encode(&Node::new("iq").with_attr("to", Jid::messenger("100", 5))).unwrap();
        assert!(wire.contains(&FB_JID));
    }

    #[test]
    fn jid_value_in_a_string_attribute_is_still_parseable() {
        let node = roundtrip(&Node::new("m").with_attr("from", "100:2@msgr"));
        assert_eq!(node.attr_jid("from"), Some(Jid::messenger("100", 2)));
        assert_eq!(node.attr_string("from").as_deref(), Some("100:2@msgr"));
    }

    #[test]
    fn tree_with_every_content_kind() {
        let tree = Node::new("message")
            .with_attr("id", "3EB0AB")
            .with_attr("type", "text")
            .with_children(vec![
                Node::new("enc")
                    .with_attr("v", "3")
                    .with_bytes(vec![1, 2, 3, 0, 255]),
                Node::new("participants").with_children(vec![
                    Node::new("to").with_attr("jid", Jid::messenger("1", 2)),
                    Node::new("to").with_attr("jid", Jid::messenger("1", 3)),
                ]),
                Node::new("franking")
                    .with_children(vec![Node::new("franking_tag").with_bytes(vec![9; 32])]),
                Node::new("ping"),
                Node::new("body").with_text(SINGLE_BYTE[4]),
            ]);
        assert_eq!(roundtrip(&tree), tree);
    }

    #[test]
    fn empty_string_attributes_are_skipped_and_empty_children_collapse() {
        let node = Node::new("a")
            .with_attr("gone", "")
            .with_attr("kept", "x")
            .with_children(vec![]);
        let back = roundtrip(&node);
        assert_eq!(back.attrs.len(), 1);
        assert_eq!(back.content, Content::None);
    }

    #[test]
    fn dictionary_tokens_cover_both_tables() {
        let single = SINGLE_BYTE[4];
        let double = DOUBLE_BYTE[2][100];
        let node = Node::new(single).with_attr(double, single);
        let wire = encode(&node).unwrap();
        assert!(wire.contains(&(DICTIONARY_0 + 2)));
        assert_eq!(decode(&wire, &limits()).unwrap(), node);
    }

    #[test]
    fn compressed_stanzas_are_inflated_and_bounded() {
        use flate2::{Compression, write::ZlibEncoder};
        use std::io::Write;
        let node = Node::new("big").with_bytes(vec![0u8; 5000]);
        let raw = encode(&node).unwrap();
        let mut z = ZlibEncoder::new(Vec::new(), Compression::default());
        z.write_all(&raw[1..]).unwrap();
        let mut wire = vec![FLAG_COMPRESSED];
        wire.extend(z.finish().unwrap());
        assert!(wire.len() < 200);
        assert_eq!(decode(&wire, &limits()).unwrap(), node);
        let tight = Limits {
            max_decompressed: 1000,
            ..limits()
        };
        assert_eq!(
            decode(&wire, &tight),
            Err(DecodeError::LimitExceeded("decompressed size"))
        );
        assert_eq!(
            decode(&[FLAG_COMPRESSED, 1, 2, 3], &limits()),
            Err(DecodeError::Decompress)
        );
    }

    #[test]
    fn structural_errors_are_typed() {
        let l = limits();
        assert_eq!(decode(&[], &l), Err(DecodeError::Empty));
        assert_eq!(decode(&[0], &l), Err(DecodeError::Truncated));
        assert_eq!(decode(&[0, LIST_EMPTY], &l), Err(DecodeError::InvalidNode));
        assert_eq!(decode(&[0, LIST_8, 0], &l), Err(DecodeError::InvalidNode));
        // Tag is a list, not a string.
        assert_eq!(
            decode(&[0, LIST_8, 1, LIST_EMPTY], &l),
            Err(DecodeError::InvalidNode)
        );
        // Trailing byte after a complete node.
        assert_eq!(
            decode(&[0, LIST_8, 1, 7, 99], &l),
            Err(DecodeError::TrailingBytes { left: 1 })
        );
        // Reserved token range.
        assert_eq!(
            decode(&[0, LIST_8, 1, 240], &l),
            Err(DecodeError::InvalidToken { token: 240 })
        );
        // Attribute key must be a string.
        assert_eq!(
            decode(&[0, LIST_8, 3, 7, JID_PAIR, 3, 3, 8], &l),
            Err(DecodeError::InvalidAttribute)
        );
        // Invalid UTF-8 in a raw string tag.
        assert_eq!(
            decode(&[0, LIST_8, 1, BINARY_8, 1, 0xFF], &l),
            Err(DecodeError::InvalidUtf8)
        );
        // Messenger JID with the wrong server.
        assert!(matches!(
            decode(
                &[0, LIST_8, 3, 7, 8, FB_JID, NIBBLE_8, 0x81, 0x1F, 0, 0, 3],
                &l
            ),
            Err(DecodeError::InvalidJid(_))
        ));
        // Bad packed strings: nibble 12/13/14, stray pad, odd with zero bytes.
        for bad in [
            [NIBBLE_8, 1, 0xC0],
            [NIBBLE_8, 1, 0xF1],
            [NIBBLE_8, 0x80, 0],
            [HEX_8, 0x81, 0xFA],
        ] {
            let mut data = vec![0, LIST_8, 3, 7, 8];
            data.extend(bad);
            let r = decode(&data, &l);
            assert!(r.is_err(), "{bad:?} -> {r:?}");
        }
    }

    #[test]
    fn declared_lengths_cannot_exceed_the_input() {
        let l = limits();
        // Binary32 announcing 4 GiB.
        assert_eq!(
            decode(&[0, LIST_8, 2, 7, BINARY_32, 0xFF, 0xFF, 0xFF, 0xFF], &l),
            Err(DecodeError::Truncated)
        );
        // A list of 65535 children with no bytes behind it.
        assert_eq!(
            decode(&[0, LIST_8, 2, 7, LIST_16, 0xFF, 0xFF], &l),
            Err(DecodeError::Truncated)
        );
        // 255 attributes and nothing else.
        assert_eq!(
            decode(&[0, LIST_8, 255, 7], &l),
            Err(DecodeError::Truncated)
        );
    }

    #[test]
    fn depth_node_and_attribute_limits() {
        let mut deep = Node::new("a");
        for _ in 0..70 {
            deep = Node::new("a").with_children(vec![deep]);
        }
        assert!(matches!(encode(&deep), Err(EncodeError::TooManyItems)));
        // Hand-build a deep stanza to test the decoder alone.
        let mut data = vec![0];
        for _ in 0..70 {
            data.extend([LIST_8, 2, 7, LIST_8, 1]);
        }
        data.extend([LIST_8, 1, 7]);
        assert_eq!(
            decode(&data, &limits()),
            Err(DecodeError::LimitExceeded("nesting depth"))
        );
        let tight = Limits {
            max_nodes: 3,
            ..limits()
        };
        let wide = Node::new("a").with_children(vec![Node::new("b"); 5]);
        assert_eq!(
            decode(&encode(&wide).unwrap(), &tight),
            Err(DecodeError::LimitExceeded("node count"))
        );
        let few = Limits {
            max_attrs: 1,
            ..limits()
        };
        let node = Node::new("a").with_attr("x", "1").with_attr("y", "2");
        assert_eq!(
            decode(&encode(&node).unwrap(), &few),
            Err(DecodeError::LimitExceeded("attributes in one node"))
        );
    }

    #[test]
    fn encoder_rejects_unencodable_nodes() {
        assert_eq!(encode(&Node::new("")), Err(EncodeError::EmptyTag));
        let jid = Jid {
            device: 300,
            ..Jid::new("1", "s.whatsapp.net")
        };
        assert_eq!(
            encode(&Node::new("a").with_attr("to", jid)),
            Err(EncodeError::JidDeviceOutOfRange)
        );
        assert!(encode(&Node::new("a").with_attr("to", Jid::default())).is_err());
        let huge = Node::new("a").with_bytes(vec![0; MAX_FRAME_PAYLOAD]);
        assert_eq!(encode(&huge), Err(EncodeError::TooLarge));
        let many = Node::new("a").with_children(vec![Node::new("b"); 70_000]);
        assert_eq!(encode(&many), Err(EncodeError::TooManyItems));
    }

    /// Deterministic fuzz: random bytes and mutated valid stanzas must decode
    /// to a node or a typed error, never panic or balloon.
    #[test]
    fn fuzz_never_panics() {
        let mut state = 0x9E37_79B9u32;
        let mut rng = move || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        let seeds = [
            encode(
                &Node::new("message")
                    .with_attr("id", "12")
                    .with_attr("to", Jid::messenger("100", 2))
                    .with_children(vec![
                        Node::new("enc").with_attr("v", "3").with_bytes(vec![5; 40]),
                        Node::new("x").with_text("ABC"),
                    ]),
            )
            .unwrap(),
            encode(
                &Node::new("ib").with_children(vec![Node::new("offline").with_attr("count", "10")]),
            )
            .unwrap(),
        ];
        let tight = Limits {
            max_nodes: 500,
            max_decompressed: 1 << 16,
            ..limits()
        };
        for _ in 0..3000 {
            let mut data = if rng() % 3 == 0 {
                (0..rng() % 64).map(|_| rng() as u8).collect::<Vec<_>>()
            } else {
                seeds[(rng() % 2) as usize].clone()
            };
            for _ in 0..rng() % 4 {
                if data.is_empty() {
                    break;
                }
                let at = (rng() as usize) % data.len();
                match rng() % 3 {
                    0 => data[at] = rng() as u8,
                    1 => data.truncate(at),
                    _ => data.insert(at, rng() as u8),
                }
            }
            if let Ok(node) = decode(&data, &tight) {
                // Whatever decodes must re-encode and decode to itself.
                if let Ok(wire) = encode(&node) {
                    assert_eq!(decode(&wire, &tight).unwrap(), normalize(node));
                }
            }
        }
    }

    /// Re-encoding drops what the encoder drops: empty-string attributes
    /// and empty child lists.
    fn normalize(mut node: Node) -> Node {
        node.attrs
            .retain(|(_, v)| !matches!(v, Value::Str(s) if s.is_empty()));
        node.content = match node.content {
            Content::Children(children) if children.is_empty() => Content::None,
            Content::Children(children) => {
                Content::Children(children.into_iter().map(normalize).collect())
            }
            other => other,
        };
        node
    }
}
