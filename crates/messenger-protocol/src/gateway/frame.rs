//! Binary frame codec for the Meta gateway ("DGW") LightSpeed socket.
//!
//! The layouts here were worked out by reading the protocol reference named in
//! `docs/web-session-connector.md`. They are restated below in our own words;
//! no reference code was translated.
//!
//! Every frame begins with a one-byte frame type. All multi-byte integers are
//! little-endian. Frames that belong to a stream put a 16-bit stream number
//! right after the type byte. Frames with a variable body then carry a 24-bit
//! body length. That length counts only the bytes after the length field, so
//! the whole frame is `header + length` bytes.
//!
//! | Type | Name | Bytes on the wire |
//! | --- | --- | --- |
//! | 3 | drain | `03`, `len:u24 = 1`, `reason:u8` (5 bytes) |
//! | 4 | deauth | `04` (1 byte) |
//! | 9 | ping | `09` (1 byte) |
//! | 10 | pong | `0A` (1 byte) |
//! | 12 | ack | `0C`, `stream:u16`, `len:u24 = 2`, `ack_id:u16` (8 bytes) |
//! | 13 | data | `0D`, `stream:u16`, `len:u24 = 2 + n`, `ack:u16`, `payload[n]` |
//! | 14 | end of data | `0E`, `stream:u16` (3 bytes) |
//! | 15 | establish stream | `0F`, `stream:u16`, `len:u24 = n`, `parameters[n]` |
//! | 16 | end of data with reason | `10`, `stream:u16`, `len:u24 >= 1`, `reason:u8`, then `len - 1` ignored bytes |
//! | 17 | extended data | `11`, `stream:u16`, `len:u24 = 3 + n`, `ack:u16`, `content_type:u8`, `payload[n]` |
//!
//! In both data layouts the 16-bit `ack` word packs two values: the low 15
//! bits are the acknowledgement number, and the top bit (bit 7 of the second
//! byte) asks the receiver to send an ack frame back.
//!
//! The reference also assigns numbers to empty (2), deprecated establish
//! stream (5), deprecated data (6), small ack (7) and deprecated end of data
//! (8), but it never gives them a layout. It routes them, and any number it
//! does not know, to an "unsupported" path that swallows the rest of the
//! websocket message. This codec does the same: such frames decode to
//! [`Frame::Unsupported`] holding every remaining byte, and decoding stops.
//!
//! Establish-stream parameters are kept as raw bytes. The client sends an
//! empty body for persistent streams, so JSON validity is checked one layer
//! up, where the server's reply is interpreted.

use std::{fmt, iter::FusedIterator, ops::Deref};

/// Largest value a 24-bit body length can hold.
pub const MAX_BODY_LEN: usize = 0xFF_FFFF;
/// Acknowledgement numbers in data frames have 15 usable bits.
pub const MAX_ACK_ID: u16 = 0x7FFF;
const ACK_REQUEST_BIT: u16 = 0x8000;
/// Type byte, stream number and body length.
const STREAM_HEADER: usize = 6;

/// Every frame type number the reference names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FrameType {
    Empty,
    Drain,
    Deauth,
    DeprecatedEstablishStream,
    DeprecatedData,
    SmallAck,
    DeprecatedEndOfData,
    Ping,
    Pong,
    Ack,
    Data,
    EndOfData,
    EstablishStream,
    EndOfDataWithReason,
    ExtendedData,
}

impl FrameType {
    pub fn from_byte(byte: u8) -> Option<Self> {
        Some(match byte {
            2 => Self::Empty,
            3 => Self::Drain,
            4 => Self::Deauth,
            5 => Self::DeprecatedEstablishStream,
            6 => Self::DeprecatedData,
            7 => Self::SmallAck,
            8 => Self::DeprecatedEndOfData,
            9 => Self::Ping,
            10 => Self::Pong,
            12 => Self::Ack,
            13 => Self::Data,
            14 => Self::EndOfData,
            15 => Self::EstablishStream,
            16 => Self::EndOfDataWithReason,
            17 => Self::ExtendedData,
            _ => return None,
        })
    }

    pub fn byte(self) -> u8 {
        match self {
            Self::Empty => 2,
            Self::Drain => 3,
            Self::Deauth => 4,
            Self::DeprecatedEstablishStream => 5,
            Self::DeprecatedData => 6,
            Self::SmallAck => 7,
            Self::DeprecatedEndOfData => 8,
            Self::Ping => 9,
            Self::Pong => 10,
            Self::Ack => 12,
            Self::Data => 13,
            Self::EndOfData => 14,
            Self::EstablishStream => 15,
            Self::EndOfDataWithReason => 16,
            Self::ExtendedData => 17,
        }
    }

    /// False for the five numbers the reference names without a layout.
    pub fn has_known_layout(self) -> bool {
        !matches!(
            self,
            Self::Empty
                | Self::DeprecatedEstablishStream
                | Self::DeprecatedData
                | Self::SmallAck
                | Self::DeprecatedEndOfData
        )
    }
}

/// A gateway stream number. Both peers use the same number space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StreamId(pub u16);

impl fmt::Display for StreamId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Why the server is draining the connection. Unknown values are preserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainReason {
    Elb,
    Slb,
    AppServerPush,
    GracePeriodExpired,
    Unknown,
    MaxConnectionAgeExceeded,
    Other(u8),
}

impl DrainReason {
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Elb,
            1 => Self::Slb,
            2 => Self::AppServerPush,
            3 => Self::GracePeriodExpired,
            4 => Self::Unknown,
            5 => Self::MaxConnectionAgeExceeded,
            other => Self::Other(other),
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            Self::Elb => 0,
            Self::Slb => 1,
            Self::AppServerPush => 2,
            Self::GracePeriodExpired => 3,
            Self::Unknown => 4,
            Self::MaxConnectionAgeExceeded => 5,
            Self::Other(other) => other,
        }
    }
}

/// Why a stream ended. Unknown values are preserved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndOfDataReason {
    Unknown,
    UpstreamTermination,
    ClientHasFinishedSending,
    StreamError,
    AuthError,
    ParsingError,
    ClientPubackError,
    UpstreamException,
    Draining,
    EndpointRegistrationFailed,
    Other(u8),
}

impl EndOfDataReason {
    pub fn from_byte(byte: u8) -> Self {
        match byte {
            0 => Self::Unknown,
            1 => Self::UpstreamTermination,
            2 => Self::ClientHasFinishedSending,
            3 => Self::StreamError,
            4 => Self::AuthError,
            5 => Self::ParsingError,
            6 => Self::ClientPubackError,
            7 => Self::UpstreamException,
            8 => Self::Draining,
            9 => Self::EndpointRegistrationFailed,
            other => Self::Other(other),
        }
    }

    pub fn byte(self) -> u8 {
        match self {
            Self::Unknown => 0,
            Self::UpstreamTermination => 1,
            Self::ClientHasFinishedSending => 2,
            Self::StreamError => 3,
            Self::AuthError => 4,
            Self::ParsingError => 5,
            Self::ClientPubackError => 6,
            Self::UpstreamException => 7,
            Self::Draining => 8,
            Self::EndpointRegistrationFailed => 9,
            Self::Other(other) => other,
        }
    }
}

/// Opaque frame bytes. They can hold message text, cursors or identifiers,
/// so `Debug` prints only the length.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FramePayload(Vec<u8>);

impl FramePayload {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }
}
impl Deref for FramePayload {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}
impl AsRef<[u8]> for FramePayload {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}
impl From<Vec<u8>> for FramePayload {
    fn from(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }
}
impl From<&[u8]> for FramePayload {
    fn from(bytes: &[u8]) -> Self {
        Self(bytes.to_vec())
    }
}
impl fmt::Debug for FramePayload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "FramePayload({} bytes)", self.0.len())
    }
}

/// A data frame. `content_type: Some(_)` selects the extended layout (17).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DataFrame {
    pub stream: StreamId,
    pub ack_id: u16,
    pub requires_ack: bool,
    pub content_type: Option<u8>,
    pub payload: FramePayload,
}

/// A frame whose layout is unknown. `body` is every byte after the type byte
/// up to the end of the websocket message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnsupportedFrame {
    pub type_byte: u8,
    pub body: FramePayload,
}

impl UnsupportedFrame {
    /// `Some` when the number is one the reference names without a layout.
    pub fn frame_type(&self) -> Option<FrameType> {
        FrameType::from_byte(self.type_byte)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Frame {
    Drain {
        reason: DrainReason,
    },
    Deauth,
    Ping,
    Pong,
    Ack {
        stream: StreamId,
        ack_id: u16,
    },
    Data(DataFrame),
    EndOfData {
        stream: StreamId,
    },
    EndOfDataWithReason {
        stream: StreamId,
        reason: EndOfDataReason,
    },
    EstablishStream {
        stream: StreamId,
        parameters: FramePayload,
    },
    Unsupported(UnsupportedFrame),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// Decoding was asked to read a frame from zero bytes.
    Empty,
    /// The input ends before the frame does.
    Truncated {
        frame_type: u8,
        needed: usize,
        available: usize,
    },
    /// A fixed-size frame declared a body length it cannot have.
    BadLength { frame_type: u8, length: usize },
    /// The body would not fit the 24-bit length field.
    BodyTooLarge { length: usize },
    /// Data-frame ack numbers have only 15 bits.
    AckIdOutOfRange { ack_id: u16 },
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "gateway frame rejected: {self:?}")
    }
}
impl std::error::Error for FrameError {}

impl Frame {
    /// The type byte this frame is written with.
    pub fn type_byte(&self) -> u8 {
        match self {
            Self::Drain { .. } => FrameType::Drain.byte(),
            Self::Deauth => FrameType::Deauth.byte(),
            Self::Ping => FrameType::Ping.byte(),
            Self::Pong => FrameType::Pong.byte(),
            Self::Ack { .. } => FrameType::Ack.byte(),
            Self::Data(data) if data.content_type.is_some() => FrameType::ExtendedData.byte(),
            Self::Data(_) => FrameType::Data.byte(),
            Self::EndOfData { .. } => FrameType::EndOfData.byte(),
            Self::EndOfDataWithReason { .. } => FrameType::EndOfDataWithReason.byte(),
            Self::EstablishStream { .. } => FrameType::EstablishStream.byte(),
            Self::Unsupported(frame) => frame.type_byte,
        }
    }

    pub fn stream(&self) -> Option<StreamId> {
        match self {
            Self::Ack { stream, .. }
            | Self::EndOfData { stream }
            | Self::EndOfDataWithReason { stream, .. }
            | Self::EstablishStream { stream, .. } => Some(*stream),
            Self::Data(data) => Some(data.stream),
            _ => None,
        }
    }

    /// Encoded size in bytes, before the encoder checks its limits.
    pub fn encoded_len(&self) -> usize {
        match self {
            Self::Deauth | Self::Ping | Self::Pong => 1,
            Self::EndOfData { .. } => 3,
            Self::Drain { .. } => 5,
            Self::EndOfDataWithReason { .. } => STREAM_HEADER + 1,
            Self::Ack { .. } => STREAM_HEADER + 2,
            Self::Data(data) => data_body_len(data).saturating_add(STREAM_HEADER),
            Self::EstablishStream { parameters, .. } => {
                STREAM_HEADER.saturating_add(parameters.len())
            }
            Self::Unsupported(frame) => frame.body.len().saturating_add(1),
        }
    }

    /// Append the wire form. On error nothing is appended.
    pub fn encode_into(&self, out: &mut Vec<u8>) -> Result<(), FrameError> {
        match self {
            Self::Data(data) => {
                if data.ack_id > MAX_ACK_ID {
                    return Err(FrameError::AckIdOutOfRange {
                        ack_id: data.ack_id,
                    });
                }
                let length = data_body_len(data);
                check_body(length)?;
                out.reserve(STREAM_HEADER + length);
                out.push(self.type_byte());
                out.extend_from_slice(&data.stream.0.to_le_bytes());
                push_u24(out, length);
                let flag = if data.requires_ack {
                    ACK_REQUEST_BIT
                } else {
                    0
                };
                out.extend_from_slice(&(data.ack_id | flag).to_le_bytes());
                if let Some(content_type) = data.content_type {
                    out.push(content_type);
                }
                out.extend_from_slice(&data.payload);
            }
            Self::EstablishStream { stream, parameters } => {
                check_body(parameters.len())?;
                out.reserve(STREAM_HEADER + parameters.len());
                out.push(self.type_byte());
                out.extend_from_slice(&stream.0.to_le_bytes());
                push_u24(out, parameters.len());
                out.extend_from_slice(parameters);
            }
            Self::Drain { reason } => {
                out.push(self.type_byte());
                push_u24(out, 1);
                out.push(reason.byte());
            }
            Self::Deauth | Self::Ping | Self::Pong => out.push(self.type_byte()),
            Self::Ack { stream, ack_id } => {
                out.push(self.type_byte());
                out.extend_from_slice(&stream.0.to_le_bytes());
                push_u24(out, 2);
                out.extend_from_slice(&ack_id.to_le_bytes());
            }
            Self::EndOfData { stream } => {
                out.push(self.type_byte());
                out.extend_from_slice(&stream.0.to_le_bytes());
            }
            Self::EndOfDataWithReason { stream, reason } => {
                out.push(self.type_byte());
                out.extend_from_slice(&stream.0.to_le_bytes());
                push_u24(out, 1);
                out.push(reason.byte());
            }
            Self::Unsupported(frame) => {
                out.push(frame.type_byte);
                out.extend_from_slice(&frame.body);
            }
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>, FrameError> {
        let mut out = Vec::with_capacity(self.encoded_len().min(64 * 1024));
        self.encode_into(&mut out)?;
        Ok(out)
    }

    /// Decode the first frame in `input`, returning it and the bytes it used.
    pub fn decode(input: &[u8]) -> Result<(Frame, usize), FrameError> {
        let Some(&type_byte) = input.first() else {
            return Err(FrameError::Empty);
        };
        let Some(kind) = FrameType::from_byte(type_byte).filter(|kind| kind.has_known_layout())
        else {
            let frame = UnsupportedFrame {
                type_byte,
                body: FramePayload::from(&input[1..]),
            };
            return Ok((Frame::Unsupported(frame), input.len()));
        };
        match kind {
            FrameType::Deauth => Ok((Frame::Deauth, 1)),
            FrameType::Ping => Ok((Frame::Ping, 1)),
            FrameType::Pong => Ok((Frame::Pong, 1)),
            FrameType::EndOfData => {
                require(input, 3)?;
                Ok((
                    Frame::EndOfData {
                        stream: stream_at(input),
                    },
                    3,
                ))
            }
            FrameType::Drain => {
                require(input, 4)?;
                let length = u24_at(input, 1);
                if length != 1 {
                    return Err(FrameError::BadLength {
                        frame_type: type_byte,
                        length,
                    });
                }
                require(input, 5)?;
                Ok((
                    Frame::Drain {
                        reason: DrainReason::from_byte(input[4]),
                    },
                    5,
                ))
            }
            FrameType::Ack => {
                let length = stream_body_len(input)?;
                if length != 2 {
                    return Err(FrameError::BadLength {
                        frame_type: type_byte,
                        length,
                    });
                }
                require(input, STREAM_HEADER + 2)?;
                let ack_id = u16::from_le_bytes([input[6], input[7]]);
                Ok((
                    Frame::Ack {
                        stream: stream_at(input),
                        ack_id,
                    },
                    STREAM_HEADER + 2,
                ))
            }
            FrameType::Data | FrameType::ExtendedData => {
                let extended = kind == FrameType::ExtendedData;
                let fixed = if extended { 3 } else { 2 };
                let length = stream_body_len(input)?;
                if length < fixed {
                    return Err(FrameError::BadLength {
                        frame_type: type_byte,
                        length,
                    });
                }
                let end = STREAM_HEADER + length;
                require(input, end)?;
                let word = u16::from_le_bytes([input[6], input[7]]);
                let data = DataFrame {
                    stream: stream_at(input),
                    ack_id: word & MAX_ACK_ID,
                    requires_ack: word & ACK_REQUEST_BIT != 0,
                    content_type: extended.then(|| input[8]),
                    payload: FramePayload::from(&input[STREAM_HEADER + fixed..end]),
                };
                Ok((Frame::Data(data), end))
            }
            FrameType::EstablishStream => {
                let length = stream_body_len(input)?;
                let end = STREAM_HEADER + length;
                require(input, end)?;
                let parameters = FramePayload::from(&input[STREAM_HEADER..end]);
                Ok((
                    Frame::EstablishStream {
                        stream: stream_at(input),
                        parameters,
                    },
                    end,
                ))
            }
            FrameType::EndOfDataWithReason => {
                let length = stream_body_len(input)?;
                if length < 1 {
                    return Err(FrameError::BadLength {
                        frame_type: type_byte,
                        length,
                    });
                }
                let end = STREAM_HEADER + length;
                require(input, end)?;
                let reason = EndOfDataReason::from_byte(input[STREAM_HEADER]);
                Ok((
                    Frame::EndOfDataWithReason {
                        stream: stream_at(input),
                        reason,
                    },
                    end,
                ))
            }
            // Layoutless numbers were filtered out above; keep them opaque.
            FrameType::Empty
            | FrameType::DeprecatedEstablishStream
            | FrameType::DeprecatedData
            | FrameType::SmallAck
            | FrameType::DeprecatedEndOfData => {
                let frame = UnsupportedFrame {
                    type_byte,
                    body: FramePayload::from(&input[1..]),
                };
                Ok((Frame::Unsupported(frame), input.len()))
            }
        }
    }
}

/// Encode several frames into one websocket message.
pub fn encode_frames<'a>(
    frames: impl IntoIterator<Item = &'a Frame>,
) -> Result<Vec<u8>, FrameError> {
    let mut out = Vec::new();
    for frame in frames {
        frame.encode_into(&mut out)?;
    }
    Ok(out)
}

/// Decode every frame in one websocket message, or fail on the first bad one.
pub fn decode_frames(message: &[u8]) -> Result<Vec<Frame>, FrameError> {
    FrameDecoder::new(message).collect()
}

/// Iterates over the frames packed into one websocket binary message. After
/// an error it yields nothing more; the rest of that message is discarded,
/// because without a trustworthy length the next boundary is unknown.
pub struct FrameDecoder<'a> {
    rest: &'a [u8],
    failed: bool,
}

impl<'a> FrameDecoder<'a> {
    pub fn new(message: &'a [u8]) -> Self {
        Self {
            rest: message,
            failed: false,
        }
    }

    /// Bytes not yet consumed. After an error these are the dropped bytes.
    pub fn remaining(&self) -> usize {
        self.rest.len()
    }
}

impl Iterator for FrameDecoder<'_> {
    type Item = Result<Frame, FrameError>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed || self.rest.is_empty() {
            return None;
        }
        match Frame::decode(self.rest) {
            Ok((frame, used)) => {
                self.rest = &self.rest[used..];
                Some(Ok(frame))
            }
            Err(error) => {
                self.failed = true;
                Some(Err(error))
            }
        }
    }
}

impl FusedIterator for FrameDecoder<'_> {}

fn data_body_len(data: &DataFrame) -> usize {
    let fixed = if data.content_type.is_some() { 3 } else { 2 };
    data.payload.len().saturating_add(fixed)
}

fn check_body(length: usize) -> Result<(), FrameError> {
    if length > MAX_BODY_LEN {
        return Err(FrameError::BodyTooLarge { length });
    }
    Ok(())
}

fn push_u24(out: &mut Vec<u8>, value: usize) {
    debug_assert!(value <= MAX_BODY_LEN);
    out.extend_from_slice(&[value as u8, (value >> 8) as u8, (value >> 16) as u8]);
}

fn require(input: &[u8], needed: usize) -> Result<(), FrameError> {
    if input.len() < needed {
        return Err(FrameError::Truncated {
            frame_type: input[0],
            needed,
            available: input.len(),
        });
    }
    Ok(())
}

/// Callers check that at least three bytes are present first.
fn stream_at(input: &[u8]) -> StreamId {
    StreamId(u16::from_le_bytes([input[1], input[2]]))
}

fn u24_at(input: &[u8], at: usize) -> usize {
    usize::from(input[at]) | usize::from(input[at + 1]) << 8 | usize::from(input[at + 2]) << 16
}

/// Read the body length of a stream-scoped frame after checking its header.
fn stream_body_len(input: &[u8]) -> Result<usize, FrameError> {
    require(input, STREAM_HEADER)?;
    Ok(u24_at(input, 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(
        stream: u16,
        ack_id: u16,
        requires_ack: bool,
        content_type: Option<u8>,
        payload: &[u8],
    ) -> Frame {
        Frame::Data(DataFrame {
            stream: StreamId(stream),
            ack_id,
            requires_ack,
            content_type,
            payload: FramePayload::from(payload),
        })
    }

    /// Byte-exact vectors derived from the layout table in the module docs.
    fn vectors() -> Vec<(Frame, Vec<u8>)> {
        vec![
            (
                Frame::Drain {
                    reason: DrainReason::AppServerPush,
                },
                vec![0x03, 0x01, 0x00, 0x00, 0x02],
            ),
            (
                Frame::Drain {
                    reason: DrainReason::Other(0xEE),
                },
                vec![0x03, 0x01, 0x00, 0x00, 0xEE],
            ),
            (Frame::Deauth, vec![0x04]),
            (Frame::Ping, vec![0x09]),
            (Frame::Pong, vec![0x0A]),
            (
                Frame::Ack {
                    stream: StreamId(0x0102),
                    ack_id: 0x0304,
                },
                vec![0x0C, 0x02, 0x01, 0x02, 0x00, 0x00, 0x04, 0x03],
            ),
            (
                data(1, 0, true, None, b"{}"),
                vec![0x0D, 0x01, 0x00, 0x04, 0x00, 0x00, 0x00, 0x80, b'{', b'}'],
            ),
            (
                data(0x0203, 0x1234, false, None, b"abc"),
                vec![
                    0x0D, 0x03, 0x02, 0x05, 0x00, 0x00, 0x34, 0x12, b'a', b'b', b'c',
                ],
            ),
            (
                data(9, MAX_ACK_ID, true, None, b""),
                vec![0x0D, 0x09, 0x00, 0x02, 0x00, 0x00, 0xFF, 0xFF],
            ),
            (
                data(1, 5, true, Some(0), b"x"),
                vec![0x11, 0x01, 0x00, 0x04, 0x00, 0x00, 0x05, 0x80, 0x00, b'x'],
            ),
            (
                Frame::EndOfData {
                    stream: StreamId(0x0A0B),
                },
                vec![0x0E, 0x0B, 0x0A],
            ),
            (
                Frame::EndOfDataWithReason {
                    stream: StreamId(1),
                    reason: EndOfDataReason::Draining,
                },
                vec![0x10, 0x01, 0x00, 0x01, 0x00, 0x00, 0x08],
            ),
            (
                Frame::EstablishStream {
                    stream: StreamId(7),
                    parameters: FramePayload::from(&b"{}"[..]),
                },
                vec![0x0F, 0x07, 0x00, 0x02, 0x00, 0x00, b'{', b'}'],
            ),
            (
                Frame::EstablishStream {
                    stream: StreamId(0xFFFF),
                    parameters: FramePayload::default(),
                },
                vec![0x0F, 0xFF, 0xFF, 0x00, 0x00, 0x00],
            ),
        ]
    }

    #[test]
    fn gateway_frames_encode_byte_exact_and_round_trip() {
        for (frame, bytes) in vectors() {
            assert_eq!(frame.encode().unwrap(), bytes, "{frame:?}");
            assert_eq!(frame.encoded_len(), bytes.len(), "{frame:?}");
            assert_eq!(Frame::decode(&bytes).unwrap(), (frame.clone(), bytes.len()));
            assert_eq!(decode_frames(&bytes).unwrap(), vec![frame]);
        }
    }

    #[test]
    fn gateway_layoutless_and_unknown_types_take_the_rest_of_the_message() {
        for type_byte in [0u8, 1, 2, 5, 6, 7, 8, 11, 18, 0xFF] {
            let message = [type_byte, 0x09, 0x0A, 0x0B];
            let frames = decode_frames(&message).unwrap();
            let expected = UnsupportedFrame {
                type_byte,
                body: FramePayload::from(&message[1..]),
            };
            assert_eq!(frames, vec![Frame::Unsupported(expected.clone())]);
            assert_eq!(
                expected.frame_type().is_some(),
                matches!(type_byte, 2 | 5..=8)
            );
            assert_eq!(Frame::Unsupported(expected).encode().unwrap(), message);
        }
        // A trailing unsupported frame swallows bytes that look like frames.
        let frames = decode_frames(&[0x09, 0x07, 0x09, 0x0A]).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], Frame::Ping);
    }

    #[test]
    fn gateway_frame_type_numbers_match_reference() {
        let named = [2u8, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 14, 15, 16, 17];
        for byte in 0..=u8::MAX {
            let kind = FrameType::from_byte(byte);
            assert_eq!(kind.is_some(), named.contains(&byte), "{byte}");
            if let Some(kind) = kind {
                assert_eq!(kind.byte(), byte);
            }
        }
    }

    #[test]
    fn gateway_reason_bytes_round_trip() {
        for byte in 0..=u8::MAX {
            assert_eq!(DrainReason::from_byte(byte).byte(), byte);
            assert_eq!(EndOfDataReason::from_byte(byte).byte(), byte);
        }
        assert_eq!(DrainReason::from_byte(6), DrainReason::Other(6));
        assert_eq!(
            EndOfDataReason::from_byte(9),
            EndOfDataReason::EndpointRegistrationFailed
        );
    }

    #[test]
    fn gateway_multiple_frames_in_one_message() {
        let frames = vec![
            Frame::EstablishStream {
                stream: StreamId(3),
                parameters: FramePayload::from(&b"{}"[..]),
            },
            data(3, 0, true, None, b"{\"a\":1}"),
            Frame::Ping,
            Frame::Ack {
                stream: StreamId(3),
                ack_id: 0,
            },
            Frame::EndOfData {
                stream: StreamId(3),
            },
            Frame::Drain {
                reason: DrainReason::Slb,
            },
        ];
        let message = encode_frames(&frames).unwrap();
        assert_eq!(
            message.len(),
            frames.iter().map(Frame::encoded_len).sum::<usize>()
        );
        let mut decoder = FrameDecoder::new(&message);
        for expected in &frames {
            assert_eq!(decoder.next().unwrap().unwrap(), *expected);
        }
        assert!(decoder.next().is_none());
        assert_eq!(decoder.remaining(), 0);
    }

    #[test]
    fn gateway_every_truncation_is_a_typed_error() {
        for (frame, bytes) in vectors() {
            for cut in 1..bytes.len() {
                let error = Frame::decode(&bytes[..cut]).unwrap_err();
                assert!(
                    matches!(error, FrameError::Truncated { .. }),
                    "{frame:?} cut at {cut}: {error:?}"
                );
            }
        }
        assert_eq!(Frame::decode(&[]).unwrap_err(), FrameError::Empty);
        // A declared length far beyond the buffer is truncation, not a panic.
        let error = Frame::decode(&[0x0D, 0x01, 0x00, 0xFF, 0xFF, 0xFF, 0x00, 0x00]).unwrap_err();
        assert_eq!(
            error,
            FrameError::Truncated {
                frame_type: 0x0D,
                needed: 6 + MAX_BODY_LEN,
                available: 8
            }
        );
    }

    #[test]
    fn gateway_bad_fixed_lengths_are_rejected() {
        let cases: [(&[u8], usize); 6] = [
            (&[0x03, 0x02, 0x00, 0x00, 0x00, 0x00], 2),
            (&[0x03, 0x00, 0x00, 0x00, 0x00], 0),
            (&[0x0C, 0x01, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00], 3),
            (&[0x0D, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00], 1),
            (&[0x11, 0x01, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00], 2),
            (&[0x10, 0x01, 0x00, 0x00, 0x00, 0x00], 0),
        ];
        for (bytes, length) in cases {
            assert_eq!(
                Frame::decode(bytes).unwrap_err(),
                FrameError::BadLength {
                    frame_type: bytes[0],
                    length
                }
            );
        }
    }

    #[test]
    fn gateway_end_of_data_with_reason_skips_extra_declared_bytes() {
        let bytes = [0x10, 0x02, 0x00, 0x03, 0x00, 0x00, 0x04, 0xAA, 0xBB, 0x09];
        let frames = decode_frames(&bytes).unwrap();
        assert_eq!(
            frames,
            vec![
                Frame::EndOfDataWithReason {
                    stream: StreamId(2),
                    reason: EndOfDataReason::AuthError
                },
                Frame::Ping
            ]
        );
    }

    #[test]
    fn gateway_decoder_stops_after_error_and_keeps_earlier_frames() {
        let mut message = Frame::Ping.encode().unwrap();
        message.extend_from_slice(&[0x0C, 0x01, 0x00, 0x02]);
        let mut decoder = FrameDecoder::new(&message);
        assert_eq!(decoder.next(), Some(Ok(Frame::Ping)));
        assert!(matches!(
            decoder.next(),
            Some(Err(FrameError::Truncated { .. }))
        ));
        assert_eq!(decoder.next(), None);
        assert_eq!(decoder.remaining(), 4);
        assert!(decode_frames(&message).is_err());
    }

    #[test]
    fn gateway_oversized_bodies_and_ack_ids_are_refused_without_output() {
        let mut out = vec![0xAB];
        let too_big = data(1, 0, false, None, &vec![0; MAX_BODY_LEN - 1]);
        assert_eq!(
            too_big.encode_into(&mut out).unwrap_err(),
            FrameError::BodyTooLarge {
                length: MAX_BODY_LEN + 1
            }
        );
        let fits = data(1, 0, false, None, &vec![0; MAX_BODY_LEN - 2]);
        assert_eq!(fits.encode().unwrap().len(), 6 + MAX_BODY_LEN);
        let extended = data(1, 0, false, Some(0), &vec![0; MAX_BODY_LEN - 2]);
        assert!(matches!(
            extended.encode(),
            Err(FrameError::BodyTooLarge { .. })
        ));
        let establish = Frame::EstablishStream {
            stream: StreamId(1),
            parameters: vec![b' '; MAX_BODY_LEN + 1].into(),
        };
        assert!(matches!(
            establish.encode_into(&mut out),
            Err(FrameError::BodyTooLarge { .. })
        ));
        let bad_ack = data(1, MAX_ACK_ID + 1, true, None, b"");
        assert_eq!(
            bad_ack.encode_into(&mut out).unwrap_err(),
            FrameError::AckIdOutOfRange { ack_id: 0x8000 }
        );
        assert_eq!(out, vec![0xAB]);
    }

    #[test]
    fn gateway_payload_debug_is_redacted() {
        let frame = data(1, 0, false, None, b"secret text");
        let shown = format!("{frame:?}");
        assert!(!shown.contains("secret"));
        assert!(shown.contains("11 bytes"));
    }
}
