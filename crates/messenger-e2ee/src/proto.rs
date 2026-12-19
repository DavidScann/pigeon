//! Just enough protobuf wire format for the handshake messages, the
//! certificate chain and the client payload: varints, length-delimited
//! fields and fixed-width words. Every read is bounds-checked.

use std::fmt;

/// Largest field number protobuf allows (2^29 - 1).
const MAX_FIELD_NUMBER: u64 = (1 << 29) - 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtoError {
    Truncated,
    VarintOverflow,
    BadWireType(u8),
    BadFieldNumber,
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("protobuf message is truncated"),
            Self::VarintOverflow => f.write_str("protobuf varint is longer than 10 bytes"),
            Self::BadWireType(wire) => write!(f, "unsupported protobuf wire type {wire}"),
            Self::BadFieldNumber => f.write_str("invalid protobuf field number"),
        }
    }
}

impl std::error::Error for ProtoError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WireValue<'a> {
    Varint(u64),
    Fixed64(u64),
    Bytes(&'a [u8]),
    Fixed32(u32),
}

impl<'a> WireValue<'a> {
    pub fn bytes(self) -> Option<&'a [u8]> {
        match self {
            Self::Bytes(bytes) => Some(bytes),
            _ => None,
        }
    }

    pub fn varint(self) -> Option<u64> {
        match self {
            Self::Varint(value) => Some(value),
            _ => None,
        }
    }
}

/// Walks the top-level fields of one message.
pub struct Fields<'a> {
    data: &'a [u8],
    pos: usize,
    failed: bool,
}

impl<'a> Fields<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            failed: false,
        }
    }

    fn varint(&mut self) -> Result<u64, ProtoError> {
        let mut value = 0u64;
        for index in 0..10 {
            let byte = *self.data.get(self.pos).ok_or(ProtoError::Truncated)?;
            self.pos += 1;
            let bits = u64::from(byte & 0x7F);
            if index == 9 && bits > 1 {
                return Err(ProtoError::VarintOverflow);
            }
            value |= bits << (7 * index);
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(ProtoError::VarintOverflow)
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8], ProtoError> {
        let end = self.pos.checked_add(len).ok_or(ProtoError::Truncated)?;
        let bytes = self.data.get(self.pos..end).ok_or(ProtoError::Truncated)?;
        self.pos = end;
        Ok(bytes)
    }

    fn read_field(&mut self) -> Result<(u32, WireValue<'a>), ProtoError> {
        let key = self.varint()?;
        let number = key >> 3;
        if number == 0 || number > MAX_FIELD_NUMBER {
            return Err(ProtoError::BadFieldNumber);
        }
        let value = match (key & 7) as u8 {
            0 => WireValue::Varint(self.varint()?),
            1 => WireValue::Fixed64(u64::from_le_bytes(
                self.take(8)?
                    .try_into()
                    .map_err(|_| ProtoError::Truncated)?,
            )),
            2 => {
                let len = self.varint()?;
                let len = usize::try_from(len).map_err(|_| ProtoError::Truncated)?;
                WireValue::Bytes(self.take(len)?)
            }
            5 => WireValue::Fixed32(u32::from_le_bytes(
                self.take(4)?
                    .try_into()
                    .map_err(|_| ProtoError::Truncated)?,
            )),
            wire => return Err(ProtoError::BadWireType(wire)),
        };
        Ok((number as u32, value))
    }
}

impl<'a> Iterator for Fields<'a> {
    type Item = Result<(u32, WireValue<'a>), ProtoError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.pos >= self.data.len() {
            return None;
        }
        let item = self.read_field();
        self.failed = item.is_err();
        Some(item)
    }
}

/// Finds the last occurrence of a length-delimited field (protobuf keeps the
/// last value of a repeated scalar). Unknown fields are skipped.
pub fn last_bytes(data: &[u8], field: u32) -> Result<Option<&[u8]>, ProtoError> {
    let mut found = None;
    for item in Fields::new(data) {
        let (number, value) = item?;
        if number == field
            && let Some(bytes) = value.bytes()
        {
            found = Some(bytes);
        }
    }
    Ok(found)
}

/// Finds the last occurrence of a varint field.
pub fn last_varint(data: &[u8], field: u32) -> Result<Option<u64>, ProtoError> {
    let mut found = None;
    for item in Fields::new(data) {
        let (number, value) = item?;
        if number == field
            && let Some(varint) = value.varint()
        {
            found = Some(varint);
        }
    }
    Ok(found)
}

#[derive(Debug, Default, Clone)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    fn raw_varint(&mut self, mut value: u64) {
        while value >= 0x80 {
            self.buf.push((value as u8 & 0x7F) | 0x80);
            value >>= 7;
        }
        self.buf.push(value as u8);
    }

    fn key(&mut self, field: u32, wire: u8) {
        self.raw_varint(u64::from(field) << 3 | u64::from(wire));
    }

    pub fn varint(&mut self, field: u32, value: u64) -> &mut Self {
        self.key(field, 0);
        self.raw_varint(value);
        self
    }

    pub fn boolean(&mut self, field: u32, value: bool) -> &mut Self {
        self.varint(field, u64::from(value))
    }

    pub fn bytes(&mut self, field: u32, value: &[u8]) -> &mut Self {
        self.key(field, 2);
        self.raw_varint(value.len() as u64);
        self.buf.extend_from_slice(value);
        self
    }

    pub fn string(&mut self, field: u32, value: &str) -> &mut Self {
        self.bytes(field, value.as_bytes())
    }

    pub fn message(&mut self, field: u32, value: &Writer) -> &mut Self {
        self.bytes(field, &value.buf)
    }

    pub fn finish(self) -> Vec<u8> {
        self.buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writer_matches_known_encodings() {
        let mut w = Writer::new();
        w.varint(1, 150).bytes(2, b"hi").boolean(3, true);
        assert_eq!(w.finish(), [0x08, 0x96, 0x01, 0x12, 2, b'h', b'i', 0x18, 1]);
    }

    #[test]
    fn reader_round_trips() {
        let mut w = Writer::new();
        w.varint(1, u64::MAX).bytes(2, &[7; 300]).string(5, "x");
        let data = w.finish();
        let items: Vec<_> = Fields::new(&data).collect::<Result<_, _>>().unwrap();
        assert_eq!(items[0], (1, WireValue::Varint(u64::MAX)));
        assert_eq!(items[1].1.bytes().unwrap().len(), 300);
        assert_eq!(last_bytes(&data, 5).unwrap(), Some(&b"x"[..]));
        assert_eq!(last_bytes(&data, 9).unwrap(), None);
    }

    #[test]
    fn malformed_input_is_rejected() {
        // Length runs past the end.
        assert_eq!(
            Fields::new(&[0x12, 5, 1]).next().unwrap(),
            Err(ProtoError::Truncated)
        );
        // Eleven-byte varint.
        let long = [
            0x08, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x01,
        ];
        assert_eq!(
            Fields::new(&long).next().unwrap(),
            Err(ProtoError::VarintOverflow)
        );
        // Tenth byte may only carry one bit.
        let big = [
            0x08, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x02,
        ];
        assert_eq!(
            Fields::new(&big).next().unwrap(),
            Err(ProtoError::VarintOverflow)
        );
        // Field number 0, group wire types, unknown wire types.
        assert_eq!(
            Fields::new(&[0x00, 1]).next().unwrap(),
            Err(ProtoError::BadFieldNumber)
        );
        assert_eq!(
            Fields::new(&[0x0B]).next().unwrap(),
            Err(ProtoError::BadWireType(3))
        );
        assert_eq!(
            Fields::new(&[0x0F]).next().unwrap(),
            Err(ProtoError::BadWireType(7))
        );
        // Truncated fixed words.
        assert_eq!(
            Fields::new(&[0x0D, 1, 2]).next().unwrap(),
            Err(ProtoError::Truncated)
        );
        // The iterator stops after the first error.
        let mut it = Fields::new(&[0x12, 9]);
        assert!(it.next().unwrap().is_err());
        assert!(it.next().is_none());
    }

    #[test]
    fn every_truncation_of_a_valid_message_fails_or_parses_cleanly() {
        let mut w = Writer::new();
        w.varint(1, 300).bytes(2, b"abcdef").varint(3, 1);
        let data = w.finish();
        for cut in 0..data.len() {
            // Must never panic; an error or a shorter parse are both fine.
            let _ = Fields::new(&data[..cut]).collect::<Vec<_>>();
        }
    }
}
