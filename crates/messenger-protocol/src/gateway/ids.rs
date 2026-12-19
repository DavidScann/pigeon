//! Client-side identifiers carried in LightSpeed requests.
//!
//! Facts taken from the protocol reference (see `docs/web-session-connector.md`):
//!
//! - The `request_id` in a request envelope is a 16-bit counter that starts at
//!   1 and never uses 0, even after wrapping.
//! - Each task in a batch has an `i64` `task_id` drawn from a per-client counter
//!   that starts at 0.
//! - `epoch_id` and the send task's `otid` come from the same time-ordered
//!   generator: Unix milliseconds shifted left by 22 bits, a per-millisecond
//!   sequence number in bits 12 to 21, and the constant 42 in bits 0 to 11.
//!   The reference adds no random bits.
//!
//! This generator keeps that bit layout but differs in two local policies.
//! It never goes backwards when the wall clock does, and when more than 1024
//! identifiers are requested within one millisecond it borrows the next
//! millisecond rather than letting the sequence spill into the time bits.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use std::{
    fmt,
    time::{SystemTime, UNIX_EPOCH},
};

/// Low 12 bits of every time-ordered identifier, as in the reference.
pub const TIME_ID_TAG: i64 = 42;
const SEQUENCE_BITS: u32 = 10;
const SEQUENCE_SHIFT: u32 = 12;
const TIME_SHIFT: u32 = 22;
const MAX_SEQUENCE: u16 = (1 << SEQUENCE_BITS) - 1;
/// Milliseconds must fit in the 41 bits left below the sign bit.
const MAX_MILLIS: u64 = (1 << 41) - 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdError {
    /// The clock is before 1970 or past the year 2039 limit of the layout.
    ClockOutOfRange,
}
impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("clock outside the range of time-ordered identifiers")
    }
}
impl std::error::Error for IdError {}

/// Milliseconds since the Unix epoch for an explicit wall-clock reading.
pub fn unix_millis(now: SystemTime) -> Result<u64, IdError> {
    let millis = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| IdError::ClockOutOfRange)?
        .as_millis();
    u64::try_from(millis)
        .ok()
        .filter(|ms| *ms <= MAX_MILLIS)
        .ok_or(IdError::ClockOutOfRange)
}

/// Allocates envelope `request_id` values: 1, 2, ..., 65535, 1, ...
#[derive(Clone, Debug, Default)]
pub struct RequestIdAllocator {
    last: u16,
}

impl RequestIdAllocator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resume after a previously used value, for example from saved state.
    pub fn resume_after(last: u16) -> Self {
        Self { last }
    }

    pub fn next_id(&mut self) -> u16 {
        self.last = self.last.wrapping_add(1).max(1);
        self.last
    }
}

/// Allocates task `task_id` values: 0, 1, 2, ...
#[derive(Clone, Debug, Default)]
pub struct TaskIdAllocator {
    next: i64,
}

impl TaskIdAllocator {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn next_id(&mut self) -> i64 {
        let id = self.next;
        // Unreachable in practice; restart rather than go negative.
        self.next = self.next.checked_add(1).unwrap_or(0);
        id
    }
}

/// Produces `epoch_id` and `otid` values. Share one instance per client so the
/// two kinds of identifier never collide.
#[derive(Clone, Debug, Default)]
pub struct TimeIdGenerator {
    last_millis: u64,
    sequence: u16,
}

impl TimeIdGenerator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Next identifier for an explicit clock reading in Unix milliseconds.
    /// Results strictly increase across calls.
    pub fn next_id(&mut self, unix_millis: u64) -> Result<i64, IdError> {
        if unix_millis == 0 || unix_millis > MAX_MILLIS {
            return Err(IdError::ClockOutOfRange);
        }
        let (millis, sequence) = if unix_millis > self.last_millis {
            (unix_millis, 0)
        } else if self.sequence < MAX_SEQUENCE {
            (self.last_millis, self.sequence + 1)
        } else {
            (self.last_millis + 1, 0)
        };
        if millis > MAX_MILLIS {
            return Err(IdError::ClockOutOfRange);
        }
        self.last_millis = millis;
        self.sequence = sequence;
        Ok(compose_time_id(millis, sequence))
    }

    /// Convenience wrapper reading the system clock.
    pub fn next_now(&mut self) -> Result<i64, IdError> {
        self.next_id(unix_millis(SystemTime::now())?)
    }
}

fn compose_time_id(millis: u64, sequence: u16) -> i64 {
    // Both inputs are range-checked, so the result is positive.
    ((millis as i64) << TIME_SHIFT) | (i64::from(sequence) << SEQUENCE_SHIFT) | TIME_ID_TAG
}

/// Split a time-ordered identifier into milliseconds and sequence number.
/// Returns `None` if the value does not have the expected shape.
pub fn split_time_id(id: i64) -> Option<(u64, u16)> {
    if id <= 0 || id & 0xFFF != TIME_ID_TAG {
        return None;
    }
    let millis = (id >> TIME_SHIFT) as u64;
    let sequence = ((id >> SEQUENCE_SHIFT) & i64::from(MAX_SEQUENCE)) as u16;
    Some((millis, sequence))
}

/// A random version-4 UUID in lowercase hyphenated form. The gateway URL uses
/// one for `x-dgw-loggingid`, and for `x-dgw-deviceid` when none is known.
pub fn new_uuid_v4(rng: &mut impl RngCore) -> String {
    let mut bytes = [0u8; 16];
    rng.fill_bytes(&mut bytes);
    bytes[6] = (bytes[6] & 0x0F) | 0x40;
    bytes[8] = (bytes[8] & 0x3F) | 0x80;
    let mut out = String::with_capacity(36);
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            out.push('-');
        }
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// A `data_trace_id` value: `#` followed by 16 random bytes in unpadded
/// URL-safe base64. The reference can build one but does not send it.
pub fn new_data_trace_id(rng: &mut impl RngCore) -> String {
    let mut bytes = [0u8; 16];
    rng.fill_bytes(&mut bytes);
    format!("#{}", URL_SAFE_NO_PAD.encode(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{SeedableRng, rngs::StdRng};
    use std::time::Duration;

    // 2026-12-19T00:00:00Z, a synthetic clock reading.
    const T: u64 = 1_797_638_400_000;

    #[test]
    fn gateway_request_ids_skip_zero_when_wrapping() {
        let mut ids = RequestIdAllocator::new();
        assert_eq!((ids.next_id(), ids.next_id()), (1, 2));
        let mut ids = RequestIdAllocator::resume_after(u16::MAX - 1);
        assert_eq!(ids.next_id(), u16::MAX);
        assert_eq!(ids.next_id(), 1);
    }

    #[test]
    fn gateway_task_ids_start_at_zero() {
        let mut ids = TaskIdAllocator::new();
        assert_eq!([ids.next_id(), ids.next_id(), ids.next_id()], [0, 1, 2]);
    }

    #[test]
    fn gateway_otid_shape_matches_reference_layout() {
        let mut ids = TimeIdGenerator::new();
        let first = ids.next_id(T).unwrap();
        assert_eq!(first, ((T as i64) << 22) | 42);
        assert_eq!(first >> 22, T as i64);
        assert_eq!(first & 0xFFF, 42);
        assert_eq!(split_time_id(first), Some((T, 0)));
        // Same millisecond: the sequence in bits 12..22 counts up.
        let second = ids.next_id(T).unwrap();
        assert_eq!(second - first, 1 << 12);
        assert_eq!(split_time_id(second), Some((T, 1)));
        // A new millisecond resets the sequence.
        let third = ids.next_id(T + 5).unwrap();
        assert_eq!(split_time_id(third), Some((T + 5, 0)));
        // Today's values are 19 decimal digits and positive.
        assert_eq!(first.to_string().len(), 19);
        assert!(first > 0);
    }

    #[test]
    fn gateway_otids_strictly_increase_under_bursts_and_clock_steps() {
        let mut ids = TimeIdGenerator::new();
        let mut previous = 0;
        for _ in 0..3000 {
            let id = ids.next_id(T).unwrap();
            assert!(id > previous);
            assert_eq!(id & 0xFFF, 42);
            previous = id;
        }
        // 3000 ids in one millisecond borrowed two future milliseconds.
        assert_eq!(split_time_id(previous), Some((T + 2, 3000 - 2 * 1024 - 1)));
        // The wall clock stepping back does not make ids go backwards.
        let after_step = ids.next_id(T - 10_000).unwrap();
        assert!(after_step > previous);
    }

    #[test]
    fn gateway_time_ids_reject_out_of_range_clocks() {
        let mut ids = TimeIdGenerator::new();
        assert_eq!(ids.next_id(0), Err(IdError::ClockOutOfRange));
        assert_eq!(ids.next_id(1 << 41), Err(IdError::ClockOutOfRange));
        assert!(ids.next_id((1 << 41) - 1).unwrap() > 0);
        assert_eq!(unix_millis(UNIX_EPOCH + Duration::from_millis(T)), Ok(T));
        assert_eq!(
            unix_millis(UNIX_EPOCH - Duration::from_secs(1)),
            Err(IdError::ClockOutOfRange)
        );
        assert_eq!(split_time_id(-1), None);
        assert_eq!(split_time_id((T as i64) << 22), None);
    }

    #[test]
    fn gateway_uuid_and_trace_id_shapes() {
        let mut rng = StdRng::seed_from_u64(7);
        let uuid = new_uuid_v4(&mut rng);
        assert_eq!(uuid.len(), 36);
        let groups: Vec<_> = uuid.split('-').map(str::len).collect();
        assert_eq!(groups, [8, 4, 4, 4, 12]);
        assert_eq!(&uuid[14..15], "4");
        assert!(matches!(&uuid[19..20], "8" | "9" | "a" | "b"));
        assert!(
            uuid.bytes()
                .all(|b| b == b'-' || b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        );
        assert_ne!(uuid, new_uuid_v4(&mut rng));
        let trace = new_data_trace_id(&mut rng);
        assert_eq!(trace.len(), 1 + 22);
        assert!(trace.starts_with('#'));
    }
}
