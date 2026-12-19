//! The frame layer under the Noise session.
//!
//! Every frame is a 3-byte big-endian length followed by that many payload
//! bytes. The first frame the client sends is additionally preceded by the
//! 4-byte connection header `'W' 'A' 6 <dict version>`, which doubles as the
//! Noise prologue. A websocket message may carry several frames, part of one,
//! or both, so the decoder reassembles across pushes.

use std::fmt;

/// Bytes in the length prefix.
pub const LENGTH_SIZE: usize = 3;
/// Largest payload a 3-byte length can describe. The reference refuses
/// payloads of 2^24 bytes or more.
pub const MAX_FRAME_PAYLOAD: usize = (1 << 24) - 1;
/// Magic bytes and protocol number at the start of the connection header.
pub const HEADER_MAGIC: [u8; 3] = [b'W', b'A', 6];

/// The connection header for a token dictionary version.
pub const fn connection_header(dict_version: u8) -> [u8; 4] {
    [
        HEADER_MAGIC[0],
        HEADER_MAGIC[1],
        HEADER_MAGIC[2],
        dict_version,
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameError {
    /// Outgoing payload does not fit a 3-byte length.
    PayloadTooLarge { len: usize },
    /// Incoming frame announces more than the configured maximum.
    FrameTooLarge { len: usize, max: usize },
    /// Pushing would buffer more than the decoder allows.
    BufferFull,
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge { len } => write!(f, "frame payload of {len} bytes is too large"),
            Self::FrameTooLarge { len, max } => {
                write!(
                    f,
                    "incoming frame of {len} bytes exceeds the {max} byte limit"
                )
            }
            Self::BufferFull => f.write_str("frame decoder buffer is full"),
        }
    }
}

impl std::error::Error for FrameError {}

/// Wraps payloads in frames, prepending the connection header once.
#[derive(Debug, Clone)]
pub struct FrameEncoder {
    header: Option<[u8; 4]>,
}

impl FrameEncoder {
    pub fn new(header: [u8; 4]) -> Self {
        Self {
            header: Some(header),
        }
    }

    /// Whether the next frame will carry the connection header.
    pub fn header_pending(&self) -> bool {
        self.header.is_some()
    }

    pub fn encode(&mut self, payload: &[u8]) -> Result<Vec<u8>, FrameError> {
        if payload.len() > MAX_FRAME_PAYLOAD {
            return Err(FrameError::PayloadTooLarge { len: payload.len() });
        }
        let header = self.header.take();
        let mut out =
            Vec::with_capacity(header.map_or(0, |h| h.len()) + LENGTH_SIZE + payload.len());
        if let Some(header) = header {
            out.extend_from_slice(&header);
        }
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
        out.extend_from_slice(payload);
        Ok(out)
    }
}

/// Reassembles frames from arbitrarily chunked input.
#[derive(Debug, Clone)]
pub struct FrameDecoder {
    buf: Vec<u8>,
    start: usize,
    max_frame: usize,
    max_buffered: usize,
}

impl Default for FrameDecoder {
    fn default() -> Self {
        Self::new(MAX_FRAME_PAYLOAD)
    }
}

impl FrameDecoder {
    /// `max_frame` caps a single payload. At most `2 * (max_frame + 3)`
    /// unconsumed bytes are buffered, so drain frames between pushes.
    pub fn new(max_frame: usize) -> Self {
        let max_frame = max_frame.min(MAX_FRAME_PAYLOAD);
        Self {
            buf: Vec::new(),
            start: 0,
            max_frame,
            max_buffered: 2 * (max_frame + LENGTH_SIZE),
        }
    }

    pub fn buffered(&self) -> usize {
        self.buf.len() - self.start
    }

    pub fn push(&mut self, data: &[u8]) -> Result<(), FrameError> {
        if self.buffered() + data.len() > self.max_buffered {
            return Err(FrameError::BufferFull);
        }
        if self.start > 0 && self.start >= self.buf.len() / 2 {
            self.buf.drain(..self.start);
            self.start = 0;
        }
        self.buf.extend_from_slice(data);
        Ok(())
    }

    /// The next complete frame payload, or `None` if more input is needed.
    pub fn next_frame(&mut self) -> Result<Option<Vec<u8>>, FrameError> {
        let pending = &self.buf[self.start..];
        let Some(prefix) = pending.get(..LENGTH_SIZE) else {
            return Ok(None);
        };
        let len =
            (usize::from(prefix[0]) << 16) | (usize::from(prefix[1]) << 8) | usize::from(prefix[2]);
        if len > self.max_frame {
            return Err(FrameError::FrameTooLarge {
                len,
                max: self.max_frame,
            });
        }
        let Some(payload) = pending.get(LENGTH_SIZE..LENGTH_SIZE + len) else {
            return Ok(None);
        };
        let payload = payload.to_vec();
        self.start += LENGTH_SIZE + len;
        if self.start == self.buf.len() {
            self.buf.clear();
            self.start = 0;
        }
        Ok(Some(payload))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEADER: [u8; 4] = connection_header(3);

    #[test]
    fn first_frame_carries_the_header_once() {
        let mut enc = FrameEncoder::new(HEADER);
        assert!(enc.header_pending());
        assert_eq!(
            enc.encode(b"abc").unwrap(),
            [b'W', b'A', 6, 3, 0, 0, 3, b'a', b'b', b'c']
        );
        assert!(!enc.header_pending());
        assert_eq!(enc.encode(b"").unwrap(), [0, 0, 0]);
    }

    #[test]
    fn lengths_are_big_endian_24_bit() {
        let mut enc = FrameEncoder::new(HEADER);
        let _ = enc.encode(b"").unwrap();
        let out = enc.encode(&vec![7u8; 0x01_02_03]).unwrap();
        assert_eq!(&out[..3], [0x01, 0x02, 0x03]);
        assert_eq!(out.len(), 3 + 0x01_02_03);
    }

    #[test]
    fn oversized_payload_is_refused_without_consuming_the_header() {
        let mut enc = FrameEncoder::new(HEADER);
        let big = vec![0u8; MAX_FRAME_PAYLOAD + 1];
        assert_eq!(
            enc.encode(&big),
            Err(FrameError::PayloadTooLarge {
                len: MAX_FRAME_PAYLOAD + 1
            })
        );
        assert!(enc.header_pending());
        // The maximum itself is fine.
        assert!(enc.encode(&big[..MAX_FRAME_PAYLOAD]).is_ok());
    }

    #[test]
    fn decoder_handles_split_and_coalesced_input() {
        let mut enc = FrameEncoder::new(HEADER);
        let _ = enc.encode(b"").unwrap();
        let mut wire = Vec::new();
        for payload in [&b"one"[..], b"", b"three!", &[9u8; 1000]] {
            wire.extend(enc.encode(payload).unwrap());
        }
        // One byte at a time.
        let mut dec = FrameDecoder::default();
        let mut got = Vec::new();
        for byte in &wire {
            dec.push(std::slice::from_ref(byte)).unwrap();
            while let Some(frame) = dec.next_frame().unwrap() {
                got.push(frame);
            }
        }
        assert_eq!(got.len(), 4);
        assert_eq!(got[0], b"one");
        assert_eq!(got[1], b"");
        assert_eq!(got[3], vec![9u8; 1000]);
        assert_eq!(dec.buffered(), 0);
        // All at once.
        let mut dec = FrameDecoder::default();
        dec.push(&wire).unwrap();
        let mut count = 0;
        while dec.next_frame().unwrap().is_some() {
            count += 1;
        }
        assert_eq!(count, 4);
    }

    #[test]
    fn decoder_enforces_limits() {
        let mut dec = FrameDecoder::new(10);
        dec.push(&[0, 0, 11]).unwrap();
        assert_eq!(
            dec.next_frame(),
            Err(FrameError::FrameTooLarge { len: 11, max: 10 })
        );
        let mut dec = FrameDecoder::new(10);
        assert_eq!(dec.push(&[0; 27]), Err(FrameError::BufferFull));
        dec.push(&[0; 26]).unwrap();
        // A max-size announcement that has not arrived yet just waits.
        let mut dec = FrameDecoder::default();
        dec.push(&[0xFF, 0xFF, 0xFF, 1, 2]).unwrap();
        assert_eq!(dec.next_frame(), Ok(None));
    }

    #[test]
    fn partial_prefix_waits() {
        let mut dec = FrameDecoder::default();
        dec.push(&[0, 0]).unwrap();
        assert_eq!(dec.next_frame(), Ok(None));
        dec.push(&[1, 0xAB]).unwrap();
        assert_eq!(dec.next_frame().unwrap().unwrap(), [0xAB]);
    }

    #[test]
    fn arbitrary_bytes_never_panic() {
        // A cheap deterministic fuzz: feed pseudo-random chunks.
        let mut state = 0x1234_5678u32;
        let mut next = || {
            state = state.wrapping_mul(1664525).wrapping_add(1013904223);
            (state >> 16) as u8
        };
        for _ in 0..200 {
            let mut dec = FrameDecoder::new(64);
            for _ in 0..20 {
                let chunk: Vec<u8> = (0..(next() % 16)).map(|_| next() % 4).collect();
                if dec.push(&chunk).is_err() {
                    break;
                }
                while let Ok(Some(_)) = dec.next_frame() {}
            }
        }
    }
}
