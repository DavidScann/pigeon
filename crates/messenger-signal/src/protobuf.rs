//! Minimal protobuf codec: varint (wire type 0) and length-delimited (wire type 2)
//! fields, per the protobuf encoding guide. Fixed-width fields (wire types 1, 5)
//! are skipped when reading so unknown fields do not break parsing; groups are rejected.

use crate::error::{Result, SignalError};

const WIRE_VARINT: u8 = 0;
const WIRE_FIXED64: u8 = 1;
const WIRE_LEN: u8 = 2;
const WIRE_FIXED32: u8 = 5;

/// Append-only field writer.
#[derive(Default)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    /// Empty writer.
    pub fn new() -> Self {
        Self::default()
    }

    fn put_varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.buf.push((v as u8 & 0x7f) | 0x80);
            v >>= 7;
        }
        self.buf.push(v as u8);
    }

    /// Write a varint field.
    pub fn varint(&mut self, field: u32, value: u64) -> &mut Self {
        self.put_varint(u64::from(field) << 3 | u64::from(WIRE_VARINT));
        self.put_varint(value);
        self
    }

    /// Write a length-delimited field.
    pub fn bytes(&mut self, field: u32, value: &[u8]) -> &mut Self {
        self.put_varint(u64::from(field) << 3 | u64::from(WIRE_LEN));
        self.put_varint(value.len() as u64);
        self.buf.extend_from_slice(value);
        self
    }

    /// Finish and take the bytes.
    pub fn finish(self) -> Vec<u8> {
        self.buf
    }
}

/// A decoded field value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    /// Varint payload.
    Varint(u64),
    /// Length-delimited payload.
    Bytes(&'a [u8]),
}

impl<'a> Value<'a> {
    /// The value as `u32`, or an error if it is not a varint that fits.
    pub fn as_u32(&self) -> Result<u32> {
        match self {
            Value::Varint(v) => u32::try_from(*v).map_err(|_| SignalError::InvalidMessage("varint exceeds u32")),
            Value::Bytes(_) => Err(SignalError::InvalidMessage("expected varint field")),
        }
    }

    /// The value as bytes, or an error if it is not length-delimited.
    pub fn as_bytes(&self) -> Result<&'a [u8]> {
        match self {
            Value::Bytes(b) => Ok(b),
            Value::Varint(_) => Err(SignalError::InvalidMessage("expected bytes field")),
        }
    }
}

/// Sequential field reader over a protobuf message body.
pub struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    /// Read from `data`.
    pub fn new(data: &'a [u8]) -> Self {
        Self { data }
    }

    fn varint(&mut self) -> Result<u64> {
        let mut v = 0u64;
        for i in 0..10 {
            let b = *self.data.get(i).ok_or(SignalError::InvalidMessage("truncated varint"))?;
            if i == 9 && b > 1 {
                return Err(SignalError::InvalidMessage("varint overflow"));
            }
            v |= u64::from(b & 0x7f) << (7 * i);
            if b & 0x80 == 0 {
                self.data = &self.data[i + 1..];
                return Ok(v);
            }
        }
        Err(SignalError::InvalidMessage("varint too long"))
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        if self.data.len() < n {
            return Err(SignalError::InvalidMessage("truncated field"));
        }
        let (head, tail) = self.data.split_at(n);
        self.data = tail;
        Ok(head)
    }

    /// Next `(field number, value)`, or `None` at the end. Fixed-width fields are skipped.
    pub fn next_field(&mut self) -> Result<Option<(u32, Value<'a>)>> {
        loop {
            if self.data.is_empty() {
                return Ok(None);
            }
            let key = self.varint()?;
            let field = u32::try_from(key >> 3).map_err(|_| SignalError::InvalidMessage("field number too large"))?;
            if field == 0 {
                return Err(SignalError::InvalidMessage("field number zero"));
            }
            match (key & 7) as u8 {
                WIRE_VARINT => return Ok(Some((field, Value::Varint(self.varint()?)))),
                WIRE_LEN => {
                    let len = usize::try_from(self.varint()?).map_err(|_| SignalError::InvalidMessage("length too large"))?;
                    return Ok(Some((field, Value::Bytes(self.take(len)?))));
                }
                WIRE_FIXED64 => {
                    self.take(8)?;
                }
                WIRE_FIXED32 => {
                    self.take(4)?;
                }
                _ => return Err(SignalError::InvalidMessage("unsupported wire type")),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_protobuf_guide_examples() {
        // Guide: field 1 = 150 encodes as 08 96 01.
        let mut w = Writer::new();
        w.varint(1, 150);
        assert_eq!(w.finish(), [0x08, 0x96, 0x01]);
        // Guide: field 2 = "testing" encodes as 12 07 74 65 73 74 69 6e 67.
        let mut w = Writer::new();
        w.bytes(2, b"testing");
        assert_eq!(w.finish(), [0x12, 0x07, 0x74, 0x65, 0x73, 0x74, 0x69, 0x6e, 0x67]);
        // 300 = ac 02.
        let mut w = Writer::new();
        w.varint(1, 300);
        assert_eq!(w.finish(), [0x08, 0xac, 0x02]);
    }

    #[test]
    fn round_trip_including_zero_and_max() {
        let mut w = Writer::new();
        w.varint(1, 0).varint(2, u64::MAX).bytes(3, b"").bytes(4, &[7u8; 200]).varint(1000, 5);
        let buf = w.finish();
        let mut r = Reader::new(&buf);
        assert_eq!(r.next_field().unwrap(), Some((1, Value::Varint(0))));
        assert_eq!(r.next_field().unwrap(), Some((2, Value::Varint(u64::MAX))));
        assert_eq!(r.next_field().unwrap(), Some((3, Value::Bytes(&[]))));
        assert_eq!(r.next_field().unwrap(), Some((4, Value::Bytes(&[7u8; 200][..]))));
        assert_eq!(r.next_field().unwrap(), Some((1000, Value::Varint(5))));
        assert_eq!(r.next_field().unwrap(), None);
    }

    #[test]
    fn rejects_malformed_input() {
        for bad in [
            &[0x08u8][..],                    // missing value
            &[0x12, 0x05, 1, 2][..],          // length beyond data
            &[0x08, 0x80][..],                // unterminated varint
            &[0x0b][..],                      // start-group wire type
            &[0x00, 0x01][..],                // field number zero
            &[0x08, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f][..], // overflow
        ] {
            let mut r = Reader::new(bad);
            assert!(r.next_field().is_err(), "{bad:02x?}");
        }
    }

    #[test]
    fn fixed_width_fields_are_skipped() {
        let mut buf = vec![0x0d, 1, 2, 3, 4]; // field 1 fixed32
        buf.extend([0x11, 1, 2, 3, 4, 5, 6, 7, 8]); // field 2 fixed64
        buf.extend([0x18, 0x07]); // field 3 varint
        let mut r = Reader::new(&buf);
        assert_eq!(r.next_field().unwrap(), Some((3, Value::Varint(7))));
    }

    #[test]
    fn u32_conversion_checks_range_and_type() {
        assert_eq!(Value::Varint(7).as_u32().unwrap(), 7);
        assert!(Value::Varint(1 << 32).as_u32().is_err());
        assert!(Value::Bytes(b"x").as_u32().is_err());
        assert!(Value::Varint(1).as_bytes().is_err());
    }
}
