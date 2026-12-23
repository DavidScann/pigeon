//! Minimal protobuf (proto2) wire reader and writer.
//!
//! Only what the Messenger end-to-end layers need: varint, fixed32/64 and
//! length-delimited fields. Unknown fields are skipped by simply not matching
//! their number. Group wire types are rejected. Every read is bounds-checked
//! and returns a typed error, never a panic.

use core::fmt;

/// Hard limits applied while decoding untrusted bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Largest accepted input for the outermost message.
    pub max_total: usize,
    /// Largest accepted single length-delimited field (string, bytes or nested message).
    pub max_field_len: usize,
    /// Deepest accepted message nesting, counted from the outermost message as 0.
    pub max_depth: usize,
    /// Most entries accepted in one repeated field.
    pub max_repeated: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_total: 1 << 20,
            max_field_len: 512 << 10,
            max_depth: 16,
            max_repeated: 1024,
        }
    }
}

/// Wire-level decode failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WireError {
    /// Input ended inside a tag, varint, fixed value or length-delimited body.
    Truncated,
    /// A varint ran past 10 bytes or overflowed 64 bits.
    VarintOverflow,
    /// A tag did not fit 32 bits.
    InvalidTag,
    /// Field number 0.
    InvalidFieldNumber,
    /// Wire type is a group (3, 4) or reserved (6, 7).
    UnsupportedWireType(u8),
    /// A known field arrived with the wrong wire type.
    UnexpectedWireType { field: u32 },
    /// A length-delimited field is longer than `Limits::max_field_len`.
    FieldTooLong { len: usize, max: usize },
    /// The outermost input is larger than `Limits::max_total`.
    InputTooLarge { len: usize, max: usize },
    /// Nesting is deeper than `Limits::max_depth`.
    DepthExceeded,
    /// A repeated field has more entries than `Limits::max_repeated`.
    TooManyRepeated { field: u32 },
    /// A string field is not valid UTF-8.
    InvalidUtf8 { field: u32 },
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => write!(f, "truncated protobuf input"),
            Self::VarintOverflow => write!(f, "varint overflow"),
            Self::InvalidTag => write!(f, "invalid protobuf tag"),
            Self::InvalidFieldNumber => write!(f, "field number 0"),
            Self::UnsupportedWireType(w) => write!(f, "unsupported wire type {w}"),
            Self::UnexpectedWireType { field } => write!(f, "unexpected wire type for field {field}"),
            Self::FieldTooLong { len, max } => write!(f, "field of {len} bytes exceeds limit {max}"),
            Self::InputTooLarge { len, max } => write!(f, "input of {len} bytes exceeds limit {max}"),
            Self::DepthExceeded => write!(f, "message nesting too deep"),
            Self::TooManyRepeated { field } => write!(f, "too many entries in repeated field {field}"),
            Self::InvalidUtf8 { field } => write!(f, "field {field} is not valid UTF-8"),
        }
    }
}

impl std::error::Error for WireError {}

/// A decoded field value, borrowing from the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value<'a> {
    Varint(u64),
    Fixed64(u64),
    Fixed32(u32),
    Bytes(&'a [u8]),
}

/// One field: its number and value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Field<'a> {
    pub number: u32,
    pub value: Value<'a>,
}

impl<'a> Field<'a> {
    fn mismatch(&self) -> WireError {
        WireError::UnexpectedWireType { field: self.number }
    }

    /// Raw length-delimited body.
    pub fn bytes(&self) -> Result<&'a [u8], WireError> {
        match self.value {
            Value::Bytes(b) => Ok(b),
            _ => Err(self.mismatch()),
        }
    }

    /// UTF-8 string body.
    pub fn string(&self) -> Result<&'a str, WireError> {
        core::str::from_utf8(self.bytes()?).map_err(|_| WireError::InvalidUtf8 { field: self.number })
    }

    /// Owned UTF-8 string body.
    pub fn owned_string(&self) -> Result<String, WireError> {
        self.string().map(str::to_owned)
    }

    pub fn uint64(&self) -> Result<u64, WireError> {
        match self.value {
            Value::Varint(v) => Ok(v),
            _ => Err(self.mismatch()),
        }
    }

    /// `double`: eight bytes, little endian.
    pub fn double(&self) -> Result<f64, WireError> {
        match self.value {
            Value::Fixed64(bits) => Ok(f64::from_bits(bits)),
            _ => Err(self.mismatch()),
        }
    }

    /// `uint32`: the low 32 bits of the varint, as protobuf decoders do.
    pub fn uint32(&self) -> Result<u32, WireError> {
        self.uint64().map(|v| v as u32)
    }

    pub fn int64(&self) -> Result<i64, WireError> {
        self.uint64().map(|v| v as i64)
    }

    /// `int32` / enum: the low 32 bits of the varint, reinterpreted as signed.
    pub fn int32(&self) -> Result<i32, WireError> {
        self.uint64().map(|v| v as u32 as i32)
    }

    pub fn boolean(&self) -> Result<bool, WireError> {
        self.uint64().map(|v| v != 0)
    }

    /// Open a reader over this field's body as a nested message.
    pub fn nested(&self, parent: &Reader<'a>) -> Result<Reader<'a>, WireError> {
        parent.child(self.bytes()?)
    }
}

/// Sequential field reader over one message body.
#[derive(Clone, Debug)]
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
    depth: usize,
    limits: Limits,
}

impl<'a> Reader<'a> {
    /// Reader for the outermost message. Fails if `buf` exceeds `limits.max_total`.
    pub fn new(buf: &'a [u8], limits: Limits) -> Result<Self, WireError> {
        if buf.len() > limits.max_total {
            return Err(WireError::InputTooLarge { len: buf.len(), max: limits.max_total });
        }
        Ok(Self { buf, pos: 0, depth: 0, limits })
    }

    /// Reader for a nested message body, one level deeper.
    pub fn child(&self, buf: &'a [u8]) -> Result<Reader<'a>, WireError> {
        if self.depth >= self.limits.max_depth {
            return Err(WireError::DepthExceeded);
        }
        Ok(Reader { buf, pos: 0, depth: self.depth + 1, limits: self.limits })
    }

    pub fn limits(&self) -> &Limits {
        &self.limits
    }

    /// Error if a repeated field already holds `max_repeated` entries.
    pub fn check_repeated(&self, field: u32, current_len: usize) -> Result<(), WireError> {
        if current_len >= self.limits.max_repeated {
            Err(WireError::TooManyRepeated { field })
        } else {
            Ok(())
        }
    }

    fn varint(&mut self) -> Result<u64, WireError> {
        let mut value = 0u64;
        for i in 0..10 {
            let byte = *self.buf.get(self.pos).ok_or(WireError::Truncated)?;
            self.pos += 1;
            if i == 9 && byte > 1 {
                return Err(WireError::VarintOverflow);
            }
            value |= u64::from(byte & 0x7f) << (7 * i);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(WireError::VarintOverflow)
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        let end = self.pos.checked_add(n).ok_or(WireError::Truncated)?;
        let slice = self.buf.get(self.pos..end).ok_or(WireError::Truncated)?;
        self.pos = end;
        Ok(slice)
    }

    /// Next field, or `None` at the clean end of the message.
    pub fn next_field(&mut self) -> Result<Option<Field<'a>>, WireError> {
        if self.pos >= self.buf.len() {
            return Ok(None);
        }
        let tag = self.varint()?;
        let tag = u32::try_from(tag).map_err(|_| WireError::InvalidTag)?;
        let number = tag >> 3;
        if number == 0 {
            return Err(WireError::InvalidFieldNumber);
        }
        let value = match tag & 7 {
            0 => Value::Varint(self.varint()?),
            1 => {
                let b = self.take(8)?;
                Value::Fixed64(u64::from_le_bytes(b.try_into().map_err(|_| WireError::Truncated)?))
            }
            2 => {
                let len = self.varint()?;
                let len = usize::try_from(len).map_err(|_| WireError::Truncated)?;
                if len > self.limits.max_field_len {
                    return Err(WireError::FieldTooLong { len, max: self.limits.max_field_len });
                }
                Value::Bytes(self.take(len)?)
            }
            5 => {
                let b = self.take(4)?;
                Value::Fixed32(u32::from_le_bytes(b.try_into().map_err(|_| WireError::Truncated)?))
            }
            w => return Err(WireError::UnsupportedWireType(w as u8)),
        };
        Ok(Some(Field { number, value }))
    }
}

/// Protobuf writer. Fields are appended in call order; callers emit them by number.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    fn raw_varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8 & 0x7f) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    fn tag(&mut self, field: u32, wire: u8) {
        self.raw_varint((u64::from(field) << 3) | u64::from(wire));
    }

    pub fn uint64(&mut self, field: u32, v: u64) -> &mut Self {
        self.tag(field, 0);
        self.raw_varint(v);
        self
    }

    /// `int32` / enum: negative values sign-extend to 10 bytes, as protobuf requires.
    pub fn int32(&mut self, field: u32, v: i32) -> &mut Self {
        self.uint64(field, i64::from(v) as u64)
    }

    pub fn boolean(&mut self, field: u32, v: bool) -> &mut Self {
        self.uint64(field, u64::from(v))
    }

    pub fn fixed32(&mut self, field: u32, v: u32) -> &mut Self {
        self.tag(field, 5);
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub fn fixed64(&mut self, field: u32, v: u64) -> &mut Self {
        self.tag(field, 1);
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    pub fn bytes(&mut self, field: u32, v: &[u8]) -> &mut Self {
        self.tag(field, 2);
        self.raw_varint(v.len() as u64);
        self.buf.extend_from_slice(v);
        self
    }

    pub fn string(&mut self, field: u32, v: &str) -> &mut Self {
        self.bytes(field, v.as_bytes())
    }

    /// Nested message body.
    pub fn message(&mut self, field: u32, body: &Writer) -> &mut Self {
        self.bytes(field, &body.buf)
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn finish(self) -> Vec<u8> {
        self.buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader(buf: &[u8]) -> Reader<'_> {
        Reader::new(buf, Limits::default()).unwrap()
    }

    #[test]
    fn varint_round_trip_edges() {
        for v in [0u64, 1, 127, 128, 300, u32::MAX as u64, u64::MAX] {
            let mut w = Writer::new();
            w.uint64(1, v);
            let bytes = w.finish();
            let f = reader(&bytes).next_field().unwrap().unwrap();
            assert_eq!(f.number, 1);
            assert_eq!(f.uint64().unwrap(), v);
        }
    }

    #[test]
    fn negative_int32_is_ten_bytes_and_round_trips() {
        let mut w = Writer::new();
        w.int32(2, -1);
        let bytes = w.finish();
        assert_eq!(bytes.len(), 1 + 10);
        let f = reader(&bytes).next_field().unwrap().unwrap();
        assert_eq!(f.int32().unwrap(), -1);
    }

    #[test]
    fn all_wire_types_round_trip() {
        let mut w = Writer::new();
        w.fixed32(1, 0xdead_beef).fixed64(2, 0x0102_0304_0506_0708).string(3, "héllo").boolean(4, true);
        let bytes = w.finish();
        let mut r = reader(&bytes);
        assert_eq!(r.next_field().unwrap().unwrap().value, Value::Fixed32(0xdead_beef));
        assert_eq!(r.next_field().unwrap().unwrap().value, Value::Fixed64(0x0102_0304_0506_0708));
        assert_eq!(r.next_field().unwrap().unwrap().string().unwrap(), "héllo");
        assert!(r.next_field().unwrap().unwrap().boolean().unwrap());
        assert!(r.next_field().unwrap().is_none());
    }

    #[test]
    fn rejects_malformed_input() {
        // field 1 length-delimited, claims 5 bytes, has 2
        assert_eq!(reader(&[0x0a, 0x05, 1, 2]).next_field(), Err(WireError::Truncated));
        // truncated varint
        assert_eq!(reader(&[0x08, 0x80]).next_field(), Err(WireError::Truncated));
        // 11-byte varint
        let mut over = vec![0x08];
        over.extend([0xff; 10]);
        over.push(0x01);
        assert_eq!(reader(&over).next_field(), Err(WireError::VarintOverflow));
        // 10th byte > 1 overflows 64 bits
        let mut over = vec![0x08];
        over.extend([0xff; 9]);
        over.push(0x02);
        assert_eq!(reader(&over).next_field(), Err(WireError::VarintOverflow));
        // field number 0
        assert_eq!(reader(&[0x00, 0x00]).next_field(), Err(WireError::InvalidFieldNumber));
        // group start (wire type 3) and reserved wire type 6
        assert_eq!(reader(&[0x0b]).next_field(), Err(WireError::UnsupportedWireType(3)));
        assert_eq!(reader(&[0x0e, 0x00]).next_field(), Err(WireError::UnsupportedWireType(6)));
        // truncated fixed values
        assert_eq!(reader(&[0x0d, 1, 2, 3]).next_field(), Err(WireError::Truncated));
        assert_eq!(reader(&[0x09, 1, 2, 3, 4, 5, 6, 7]).next_field(), Err(WireError::Truncated));
        // tag that does not fit 32 bits
        let mut big = Vec::new();
        big.extend([0xff, 0xff, 0xff, 0xff, 0x7f]);
        assert_eq!(reader(&big).next_field(), Err(WireError::InvalidTag));
    }

    #[test]
    fn huge_length_does_not_overflow() {
        let mut bytes = vec![0x0a];
        bytes.extend([0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]);
        let mut r = reader(&bytes);
        assert!(matches!(r.next_field(), Err(WireError::FieldTooLong { .. } | WireError::Truncated)));
    }

    #[test]
    fn enforces_limits() {
        let limits = Limits { max_total: 8, max_field_len: 4, max_depth: 1, max_repeated: 2 };
        assert!(matches!(Reader::new(&[0u8; 9], limits), Err(WireError::InputTooLarge { len: 9, max: 8 })));
        let mut w = Writer::new();
        w.bytes(1, &[0; 5]);
        let bytes = w.finish();
        assert_eq!(Reader::new(&bytes, limits).unwrap().next_field(), Err(WireError::FieldTooLong { len: 5, max: 4 }));
        let root = Reader::new(&[], limits).unwrap();
        let child = root.child(&[]).unwrap();
        assert_eq!(child.child(&[]).unwrap_err(), WireError::DepthExceeded);
        assert_eq!(root.check_repeated(1, 1), Ok(()));
        assert_eq!(root.check_repeated(1, 2), Err(WireError::TooManyRepeated { field: 1 }));
    }

    #[test]
    fn wrong_type_and_bad_utf8_are_typed_errors() {
        let mut w = Writer::new();
        w.uint64(1, 7).bytes(2, &[0xff, 0xfe]);
        let bytes = w.finish();
        let mut r = reader(&bytes);
        let a = r.next_field().unwrap().unwrap();
        assert_eq!(a.bytes(), Err(WireError::UnexpectedWireType { field: 1 }));
        let b = r.next_field().unwrap().unwrap();
        assert_eq!(b.string(), Err(WireError::InvalidUtf8 { field: 2 }));
        assert_eq!(b.uint64(), Err(WireError::UnexpectedWireType { field: 2 }));
    }

    #[test]
    fn unknown_fields_are_skippable() {
        let mut w = Writer::new();
        w.uint64(99, 1).fixed64(98, 2).fixed32(97, 3).bytes(96, b"x").string(1, "keep");
        let bytes = w.finish();
        let mut r = reader(&bytes);
        let mut found = None;
        while let Some(f) = r.next_field().unwrap() {
            if f.number == 1 {
                found = Some(f.string().unwrap().to_owned());
            }
        }
        assert_eq!(found.as_deref(), Some("keep"));
    }

    #[test]
    fn never_panics_on_prefix_truncation() {
        let mut inner = Writer::new();
        inner.string(1, "hello").uint64(2, 300).fixed32(3, 1);
        let mut w = Writer::new();
        w.message(1, &inner).fixed64(2, 5);
        let bytes = w.finish();
        for cut in 0..bytes.len() {
            let mut r = reader(&bytes[..cut]);
            while let Ok(Some(_)) = r.next_field() {}
        }
    }
}
