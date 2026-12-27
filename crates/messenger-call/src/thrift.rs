//! Thrift's compact protocol, as far as structs go: fields are told apart by number only, and one
//! that is not known is kept or skipped like any other.

use std::fmt;

/// No message of a call comes near these.
const DEEPEST: usize = 32;
const MOST_VALUES: usize = 100_000;

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Bool(bool),
    Byte(i8),
    I16(i16),
    I32(i32),
    I64(i64),
    Double(f64),
    /// Text or bytes: the protocol does not say which.
    Binary(Vec<u8>),
    List(Vec<Value>),
    Set(Vec<Value>),
    Map(Vec<(Value, Value)>),
    Struct(Struct),
}

impl Value {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Binary(text.into().into_bytes())
    }

    fn kind(&self) -> u8 {
        match self {
            Self::Bool(true) => 1,
            Self::Bool(false) => 2,
            Self::Byte(_) => 3,
            Self::I16(_) => 4,
            Self::I32(_) => 5,
            Self::I64(_) => 6,
            Self::Double(_) => 7,
            Self::Binary(_) => 8,
            Self::List(_) => 9,
            Self::Set(_) => 10,
            Self::Map(_) => 11,
            Self::Struct(_) => 12,
        }
    }
}

/// The fields of a struct by number, in ascending order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Struct(Vec<(i16, Value)>);

impl Struct {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets a field, in place of what it held.
    #[must_use]
    pub fn with(mut self, field: i16, value: Value) -> Self {
        self.set(field, value);
        self
    }

    pub fn set(&mut self, field: i16, value: Value) {
        match self.0.binary_search_by_key(&field, |(number, _)| *number) {
            Ok(at) => self.0[at].1 = value,
            Err(at) => self.0.insert(at, (field, value)),
        }
    }

    pub fn get(&self, field: i16) -> Option<&Value> {
        let at = self.0.binary_search_by_key(&field, |(number, _)| *number).ok()?;
        Some(&self.0[at].1)
    }

    /// Any whole number, whatever its width.
    pub fn number(&self, field: i16) -> Option<i64> {
        match self.get(field)? {
            Value::Byte(number) => Some(i64::from(*number)),
            Value::I16(number) => Some(i64::from(*number)),
            Value::I32(number) => Some(i64::from(*number)),
            Value::I64(number) => Some(*number),
            _ => None,
        }
    }

    pub fn bytes(&self, field: i16) -> Option<&[u8]> {
        match self.get(field)? {
            Value::Binary(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub fn text(&self, field: i16) -> Option<&str> {
        std::str::from_utf8(self.bytes(field)?).ok()
    }

    pub fn flag(&self, field: i16) -> Option<bool> {
        match self.get(field)? {
            Value::Bool(flag) => Some(*flag),
            _ => None,
        }
    }

    pub fn inner(&self, field: i16) -> Option<&Struct> {
        match self.get(field)? {
            Value::Struct(inner) => Some(inner),
            _ => None,
        }
    }

    /// What a list or a set holds; nothing for any other field.
    pub fn each(&self, field: i16) -> &[Value] {
        match self.get(field) {
            Some(Value::List(values) | Value::Set(values)) => values,
            _ => &[],
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out);
        out
    }

    fn write(&self, out: &mut Vec<u8>) {
        let mut last = 0_i16;
        for (field, value) in &self.0 {
            match field.checked_sub(last) {
                Some(step @ 1..=15) => out.push((step as u8) << 4 | value.kind()),
                _ => {
                    out.push(value.kind());
                    varint(out, zigzag(i64::from(*field)));
                }
            }
            last = *field;
            // The kind of the field has said it already.
            if !matches!(value, Value::Bool(_)) {
                write(value, out);
            }
        }
        out.push(0);
    }

    /// Reads one struct from the start of `bytes` and tells how long it was.
    pub fn decode(bytes: &[u8]) -> Result<(Self, usize), Malformed> {
        let mut reader = Reader { bytes, at: 0, values: 0 };
        let read = reader.fields(0)?;
        Ok((read, reader.at))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Malformed;

impl fmt::Display for Malformed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a message in Thrift's compact protocol")
    }
}

impl std::error::Error for Malformed {}

fn zigzag(number: i64) -> u64 {
    ((number << 1) ^ (number >> 63)) as u64
}

fn varint(out: &mut Vec<u8>, mut number: u64) {
    while number >= 0x80 {
        out.push(number as u8 | 0x80);
        number >>= 7;
    }
    out.push(number as u8);
}

fn write_all(values: &[Value], out: &mut Vec<u8>) {
    let kind = values.first().map_or(8, element);
    if values.len() < 15 {
        out.push((values.len() as u8) << 4 | kind);
    } else {
        out.push(0xf0 | kind);
        varint(out, values.len() as u64);
    }
    for value in values {
        write(value, out);
    }
}

/// In a collection both truths are of one kind.
fn element(value: &Value) -> u8 {
    if matches!(value, Value::Bool(_)) { 1 } else { value.kind() }
}

fn write(value: &Value, out: &mut Vec<u8>) {
    match value {
        Value::Bool(flag) => out.push(if *flag { 1 } else { 2 }),
        Value::Byte(number) => out.push(*number as u8),
        Value::I16(number) => varint(out, zigzag(i64::from(*number))),
        Value::I32(number) => varint(out, zigzag(i64::from(*number))),
        Value::I64(number) => varint(out, zigzag(*number)),
        Value::Double(number) => out.extend(number.to_le_bytes()),
        Value::Binary(bytes) => {
            varint(out, bytes.len() as u64);
            out.extend(bytes);
        }
        Value::List(values) | Value::Set(values) => write_all(values, out),
        Value::Map(pairs) => {
            varint(out, pairs.len() as u64);
            if let Some((key, value)) = pairs.first() {
                out.push(element(key) << 4 | element(value));
            }
            for (key, value) in pairs {
                write(key, out);
                write(value, out);
            }
        }
        Value::Struct(inner) => inner.write(out),
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    values: usize,
}

impl Reader<'_> {
    fn byte(&mut self) -> Result<u8, Malformed> {
        let byte = *self.bytes.get(self.at).ok_or(Malformed)?;
        self.at += 1;
        Ok(byte)
    }

    fn varint(&mut self) -> Result<u64, Malformed> {
        let mut number = 0_u64;
        for shift in (0..64).step_by(7) {
            let byte = self.byte()?;
            number |= u64::from(byte & 0x7f) << shift;
            if byte < 0x80 {
                return Ok(number);
            }
        }
        Err(Malformed)
    }

    fn number(&mut self) -> Result<i64, Malformed> {
        let raw = self.varint()?;
        Ok((raw >> 1) as i64 ^ -((raw & 1) as i64))
    }

    fn take(&mut self, length: usize) -> Result<&[u8], Malformed> {
        let end = self.at.checked_add(length).ok_or(Malformed)?;
        let taken = self.bytes.get(self.at..end).ok_or(Malformed)?;
        self.at = end;
        Ok(taken)
    }

    /// A length that the rest of the message could hold.
    fn length(&mut self) -> Result<usize, Malformed> {
        let length = usize::try_from(self.varint()?).map_err(|_| Malformed)?;
        if length > self.bytes.len() - self.at { Err(Malformed) } else { Ok(length) }
    }

    fn fields(&mut self, depth: usize) -> Result<Struct, Malformed> {
        if depth > DEEPEST {
            return Err(Malformed);
        }
        let mut read = Struct::new();
        let mut last = 0_i16;
        loop {
            let head = self.byte()?;
            if head == 0 {
                return Ok(read);
            }
            let field = match head >> 4 {
                0 => i16::try_from(self.number()?).map_err(|_| Malformed)?,
                step => last.checked_add(i16::from(step)).ok_or(Malformed)?,
            };
            last = field;
            let value = match head & 15 {
                1 => Value::Bool(true),
                2 => Value::Bool(false),
                kind => self.value(kind, depth)?,
            };
            read.set(field, value);
        }
    }

    fn value(&mut self, kind: u8, depth: usize) -> Result<Value, Malformed> {
        self.values += 1;
        if self.values > MOST_VALUES || depth > DEEPEST {
            return Err(Malformed);
        }
        Ok(match kind {
            1 | 2 => Value::Bool(self.byte()? == 1),
            3 => Value::Byte(self.byte()? as i8),
            4 => Value::I16(i16::try_from(self.number()?).map_err(|_| Malformed)?),
            5 => Value::I32(i32::try_from(self.number()?).map_err(|_| Malformed)?),
            6 => Value::I64(self.number()?),
            7 => Value::Double(f64::from_le_bytes(self.take(8)?.try_into().map_err(|_| Malformed)?)),
            8 => {
                let length = self.length()?;
                Value::Binary(self.take(length)?.to_vec())
            }
            9 => Value::List(self.values(depth)?),
            10 => Value::Set(self.values(depth)?),
            11 => {
                let length = self.length()?;
                let mut pairs = Vec::new();
                if length > 0 {
                    let kinds = self.byte()?;
                    for _ in 0..length {
                        pairs.push((self.value(kinds >> 4, depth + 1)?, self.value(kinds & 15, depth + 1)?));
                    }
                }
                Value::Map(pairs)
            }
            12 => Value::Struct(self.fields(depth + 1)?),
            _ => return Err(Malformed),
        })
    }

    fn values(&mut self, depth: usize) -> Result<Vec<Value>, Malformed> {
        let head = self.byte()?;
        let length = match head >> 4 {
            15 => self.length()?,
            short => usize::from(short),
        };
        let mut values = Vec::new();
        for _ in 0..length {
            values.push(self.value(head & 15, depth + 1)?);
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_struct_is_written_byte_for_byte() {
        let inner = Struct::new().with(1, Value::I16(2)).with(2, Value::I32(154));
        let whole = Struct::new()
            .with(3, Value::Binary(vec![9, 8]))
            .with(1, Value::I32(1))
            .with(2, Value::Struct(inner))
            .with(4, Value::Bool(false))
            .with(20, Value::Set(vec![Value::text("ab")]));
        let bytes = [
            0x15, 0x02, 0x1c, 0x14, 0x04, 0x15, 0xb4, 0x02, 0x00, 0x18, 0x02, 9, 8, 0x12, 0x0a, 0x28, 0x18, 0x02, b'a', b'b', 0,
        ];
        assert_eq!(whole.encode(), bytes);
        assert_eq!(Struct::decode(&bytes), Ok((whole, bytes.len())));
    }

    #[test]
    fn every_kind_comes_back() {
        let many: Vec<Value> = (0..20).map(Value::I64).collect();
        let whole = Struct::new()
            .with(1, Value::Bool(true))
            .with(2, Value::Byte(-3))
            .with(3, Value::I16(i16::MIN))
            .with(4, Value::I32(i32::MIN))
            .with(5, Value::I64(i64::MIN))
            .with(6, Value::Double(1.5))
            .with(7, Value::List(many))
            .with(8, Value::Map(vec![(Value::text("k"), Value::Bool(false)), (Value::text("l"), Value::Bool(true))]))
            .with(9, Value::Map(Vec::new()))
            .with(10, Value::List(vec![Value::Struct(Struct::new().with(1, Value::text("x")))]))
            .with(300, Value::Set(Vec::new()));
        let mut bytes = whole.encode();
        let length = bytes.len();
        bytes.extend([1, 2, 3]);
        assert_eq!(Struct::decode(&bytes), Ok((whole, length)));
    }

    #[test]
    fn what_is_cut_off_or_absurd_is_refused() {
        let whole = Struct::new()
            .with(1, Value::text("name"))
            .with(2, Value::List(vec![Value::I32(5)]))
            .with(3, Value::Map(vec![(Value::I32(1), Value::Double(2.0))]))
            .encode();
        for cut in 0..whole.len() {
            assert_eq!(Struct::decode(&whole[..cut]), Err(Malformed), "cut at {cut}");
        }
        assert_eq!(Struct::decode(&[0x18, 0xff, 0xff, 0xff, 0xff, 0x0f, 0]), Err(Malformed), "longer than the message");
        assert_eq!(Struct::decode(&[0x1c; 200]), Err(Malformed), "a struct in a struct without end");
        assert_eq!(Struct::decode(&[0x19; 200]), Err(Malformed), "a list in a list without end");
        assert_eq!(Struct::decode(&[0x1d, 0]), Err(Malformed), "no such kind");
    }

    #[test]
    fn a_field_of_another_kind_is_none() {
        let read = Struct::new().with(1, Value::text("7")).with(2, Value::I16(7)).with(3, Value::Binary(vec![0xff]));
        assert_eq!((read.number(1), read.number(2), read.text(1), read.text(2)), (None, Some(7), Some("7"), None));
        assert_eq!((read.text(3), read.flag(1), read.inner(1), read.each(1).len()), (None, None, None, 0));
    }
}
