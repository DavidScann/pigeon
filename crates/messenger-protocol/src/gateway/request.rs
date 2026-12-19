//! LightSpeed request envelopes sent as gateway data frames.
//!
//! Facts taken from the protocol reference (see `docs/web-session-connector.md`):
//! the envelope is a JSON object with keys `app_id` (a string, the bootstrap
//! `CurrentUserInitialData.APP_ID`), `payload` (the inner request serialised
//! as a JSON string inside the JSON), `request_id` (a number) and `type` (a
//! number). The type selects the inner payload:
//!
//! | `type` | Inner payload | Gateway stream |
//! | --- | --- | --- |
//! | 1 | sync-database query carrying `sync_params` | persistent, one per database |
//! | 2 | sync-database query carrying `last_applied_cursor` | persistent, one per database |
//! | 3 | task batch | one-off, with a response |
//! | 4 | single stateless task | one-off, no ack and no response |

use super::{json::JsonObject, machine::OneOffMode};
use std::fmt;

/// Local cap on the serialised inner payload. Not a protocol limit.
pub const MAX_PAYLOAD_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestType {
    SyncWithParams,
    SyncWithCursor,
    Tasks,
    StatelessTask,
}

impl RequestType {
    pub fn code(self) -> i64 {
        match self {
            Self::SyncWithParams => 1,
            Self::SyncWithCursor => 2,
            Self::Tasks => 3,
            Self::StatelessTask => 4,
        }
    }

    pub fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            1 => Self::SyncWithParams,
            2 => Self::SyncWithCursor,
            3 => Self::Tasks,
            4 => Self::StatelessTask,
            _ => return None,
        })
    }

    /// Sync queries go on persistent streams instead.
    pub fn one_off_mode(self) -> Option<OneOffMode> {
        match self {
            Self::Tasks => Some(OneOffMode::AwaitResponse),
            Self::StatelessTask => Some(OneOffMode::NoReply),
            Self::SyncWithParams | Self::SyncWithCursor => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestError {
    InvalidAppId,
    InvalidRequestId,
    PayloadTooLarge,
    EmptyBatch,
    TooManyTasks,
    InvalidThreadKey,
    InvalidOtid,
    EmptyText,
    TextTooLarge,
    InvalidField(&'static str),
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LightSpeed request rejected: {self:?}")
    }
}
impl std::error::Error for RequestError {}

/// A serialised envelope ready for a gateway data frame. It embeds message
/// text and cursors, so `Debug` shows only its shape.
#[derive(Clone, PartialEq, Eq)]
pub struct RequestEnvelope {
    request_id: u16,
    kind: RequestType,
    json: String,
}

impl RequestEnvelope {
    pub fn request_id(&self) -> u16 {
        self.request_id
    }
    pub fn kind(&self) -> RequestType {
        self.kind
    }
    pub fn as_str(&self) -> &str {
        &self.json
    }
    pub fn as_bytes(&self) -> &[u8] {
        self.json.as_bytes()
    }
}

impl fmt::Debug for RequestEnvelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RequestEnvelope")
            .field("request_id", &self.request_id)
            .field("kind", &self.kind)
            .field("bytes", &self.json.len())
            .finish()
    }
}

/// Wrap an inner payload. `request_id` comes from
/// [`super::ids::RequestIdAllocator`] and is never 0.
pub fn encode_request(
    app_id: &str,
    request_id: u16,
    kind: RequestType,
    payload: &str,
) -> Result<RequestEnvelope, RequestError> {
    if app_id.is_empty() || app_id.len() > 32 || !app_id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RequestError::InvalidAppId);
    }
    if request_id == 0 {
        return Err(RequestError::InvalidRequestId);
    }
    if payload.len() > MAX_PAYLOAD_BYTES {
        return Err(RequestError::PayloadTooLarge);
    }
    let json = JsonObject::new()
        .string("app_id", app_id)
        .string("payload", payload)
        .int("request_id", i64::from(request_id))
        .int("type", kind.code())
        .finish();
    Ok(RequestEnvelope {
        request_id,
        kind,
        json,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_envelope_nests_payload_as_string() {
        let envelope =
            encode_request("1000000000000001", 7, RequestType::Tasks, r#"{"a":"b"}"#).unwrap();
        assert_eq!(
            envelope.as_str(),
            r#"{"app_id":"1000000000000001","payload":"{\"a\":\"b\"}","request_id":7,"type":3}"#
        );
        let parsed: serde_json::Value = serde_json::from_slice(envelope.as_bytes()).unwrap();
        assert_eq!(parsed["payload"], r#"{"a":"b"}"#);
        assert!(!format!("{envelope:?}").contains("\\\"a\\\""));
    }

    #[test]
    fn gateway_envelope_validates_inputs() {
        assert_eq!(
            encode_request("", 1, RequestType::Tasks, "{}"),
            Err(RequestError::InvalidAppId)
        );
        assert_eq!(
            encode_request("12x", 1, RequestType::Tasks, "{}"),
            Err(RequestError::InvalidAppId)
        );
        assert_eq!(
            encode_request("1", 0, RequestType::Tasks, "{}"),
            Err(RequestError::InvalidRequestId)
        );
        let big = "x".repeat(MAX_PAYLOAD_BYTES + 1);
        assert_eq!(
            encode_request("1", 1, RequestType::Tasks, &big),
            Err(RequestError::PayloadTooLarge)
        );
    }

    #[test]
    fn gateway_request_types_map_to_stream_modes() {
        for code in 1..=4 {
            assert_eq!(RequestType::from_code(code).unwrap().code(), code);
        }
        assert_eq!(RequestType::from_code(5), None);
        assert_eq!(
            RequestType::Tasks.one_off_mode(),
            Some(OneOffMode::AwaitResponse)
        );
        assert_eq!(
            RequestType::StatelessTask.one_off_mode(),
            Some(OneOffMode::NoReply)
        );
        assert_eq!(RequestType::SyncWithCursor.one_off_mode(), None);
    }
}
