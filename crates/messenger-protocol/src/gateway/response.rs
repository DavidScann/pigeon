//! The published-response envelope that carries LightSpeed results.
//!
//! Facts taken from the protocol reference (see `docs/web-session-connector.md`):
//! a one-off response, and every push on a sync-database stream, is a JSON
//! object with an optional numeric `request_id`, an optional `payload` string
//! (itself the JSON of the LightSpeed step tree), an optional `sp` list of
//! stored-procedure names the steps depend on, and an optional numeric
//! `target`. A push whose `request_id` matches a pending sync query is that
//! query's answer; any other push is a live update.
//!
//! This parser stops at the envelope. The payload string goes unparsed to
//! the separate step-tree decoder.

use serde::de::{self, Deserializer as _, IgnoredAny, MapAccess, SeqAccess, Visitor};
use std::{cell::Cell, fmt};

/// Local caps, not protocol limits.
pub const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_DEPENDENCIES: usize = 4096;
pub const MAX_DEPENDENCY_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResponseError {
    TooLarge,
    InvalidJson,
    NotAnObject,
    DuplicateField(&'static str),
    InvalidField(&'static str),
    TooManyDependencies,
}

impl fmt::Display for ResponseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "LightSpeed response envelope rejected: {self:?}")
    }
}
impl std::error::Error for ResponseError {}

/// The parsed envelope. The payload holds message content, so `Debug` shows
/// only sizes.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PublishResponse {
    request_id: Option<i64>,
    payload: Option<String>,
    dependencies: Vec<String>,
    target: Option<i64>,
}

impl PublishResponse {
    pub fn request_id(&self) -> Option<i64> {
        self.request_id
    }
    /// The raw step-tree JSON for the LightSpeed decoder.
    pub fn payload(&self) -> Option<&str> {
        self.payload.as_deref()
    }
    pub fn into_payload(self) -> Option<String> {
        self.payload
    }
    /// The `sp` list, in wire order.
    pub fn dependencies(&self) -> &[String] {
        &self.dependencies
    }
    pub fn target(&self) -> Option<i64> {
        self.target
    }
    /// Whether this answers the request with the given envelope ID.
    pub fn answers(&self, request_id: u16) -> bool {
        self.request_id == Some(i64::from(request_id))
    }
}

impl fmt::Debug for PublishResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PublishResponse")
            .field("request_id", &self.request_id)
            .field("payload_bytes", &self.payload.as_ref().map(String::len))
            .field("dependencies", &self.dependencies.len())
            .field("target", &self.target)
            .finish()
    }
}

/// Parse one envelope. Unknown keys are skipped; a repeated known key, a
/// wrong type or trailing bytes are errors. JSON null counts as absent.
pub fn parse_publish_response(bytes: &[u8]) -> Result<PublishResponse, ResponseError> {
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(ResponseError::TooLarge);
    }
    if exceeds_depth(bytes, MAX_JSON_DEPTH) {
        return Err(ResponseError::InvalidJson);
    }
    let detail = Cell::new(None);
    let mut deserializer = serde_json::Deserializer::from_slice(bytes);
    let parsed = deserializer
        .deserialize_any(EnvelopeVisitor { detail: &detail })
        .and_then(|response| deserializer.end().map(|()| response));
    parsed.map_err(|_| detail.get().unwrap_or(ResponseError::InvalidJson))
}

/// Nesting limit enforced here because another crate in the build may switch
/// serde_json's own recursion limit off.
const MAX_JSON_DEPTH: usize = 64;

/// Whether brackets nest deeper than `limit`, ignoring bracket bytes inside
/// strings. Malformed input is left for the real parser to reject.
fn exceeds_depth(bytes: &[u8], limit: usize) -> bool {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for &byte in bytes {
        if in_string {
            match (escaped, byte) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
        } else {
            match byte {
                b'"' => in_string = true,
                b'[' | b'{' => {
                    depth += 1;
                    if depth > limit {
                        return true;
                    }
                }
                b']' | b'}' => depth = depth.saturating_sub(1),
                _ => {}
            }
        }
    }
    false
}

struct EnvelopeVisitor<'a> {
    detail: &'a Cell<Option<ResponseError>>,
}

impl EnvelopeVisitor<'_> {
    fn fail<E: de::Error>(&self, error: ResponseError) -> E {
        self.detail.set(Some(error));
        E::custom("envelope rejected")
    }
}

impl<'de> Visitor<'de> for EnvelopeVisitor<'_> {
    type Value = PublishResponse;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a published response object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<PublishResponse, A::Error> {
        let mut response = PublishResponse::default();
        let mut seen = [false; 4];
        while let Some(key) = map.next_key::<String>()? {
            let (index, name) = match key.as_str() {
                "request_id" => (0, "request_id"),
                "payload" => (1, "payload"),
                "sp" => (2, "sp"),
                "target" => (3, "target"),
                _ => {
                    map.next_value::<IgnoredAny>()?;
                    continue;
                }
            };
            if std::mem::replace(&mut seen[index], true) {
                return Err(self.fail(ResponseError::DuplicateField(name)));
            }
            match index {
                0 => response.request_id = self.integer(&mut map, name)?,
                1 => {
                    let value: serde_json::Value = map.next_value()?;
                    response.payload = match value {
                        serde_json::Value::Null => None,
                        serde_json::Value::String(text) => Some(text),
                        _ => return Err(self.fail(ResponseError::InvalidField(name))),
                    };
                }
                2 => {
                    response.dependencies = map.next_value_seed(DependencySeed {
                        detail: self.detail,
                    })?
                }
                _ => response.target = self.integer(&mut map, name)?,
            }
        }
        Ok(response)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, _: A) -> Result<PublishResponse, A::Error> {
        Err(self.fail(ResponseError::NotAnObject))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<PublishResponse, E> {
        Err(self.fail(ResponseError::NotAnObject))
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<PublishResponse, E> {
        Err(self.fail(ResponseError::NotAnObject))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<PublishResponse, E> {
        Err(self.fail(ResponseError::NotAnObject))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<PublishResponse, E> {
        Err(self.fail(ResponseError::NotAnObject))
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<PublishResponse, E> {
        Err(self.fail(ResponseError::NotAnObject))
    }
    fn visit_unit<E: de::Error>(self) -> Result<PublishResponse, E> {
        Err(self.fail(ResponseError::NotAnObject))
    }
}

impl EnvelopeVisitor<'_> {
    /// Integer fields: a whole JSON number within `i64`, or null.
    fn integer<'de, A: MapAccess<'de>>(
        &self,
        map: &mut A,
        name: &'static str,
    ) -> Result<Option<i64>, A::Error> {
        match map.next_value::<serde_json::Value>()? {
            serde_json::Value::Null => Ok(None),
            serde_json::Value::Number(number) => number
                .as_i64()
                .map(Some)
                .ok_or_else(|| self.fail(ResponseError::InvalidField(name))),
            _ => Err(self.fail(ResponseError::InvalidField(name))),
        }
    }
}

struct DependencySeed<'a> {
    detail: &'a Cell<Option<ResponseError>>,
}

impl<'de> de::DeserializeSeed<'de> for DependencySeed<'_> {
    type Value = Vec<String>;

    fn deserialize<D: de::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Vec<String>, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for DependencySeed<'_> {
    type Value = Vec<String>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of stored procedure names")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Vec<String>, E> {
        Ok(Vec::new())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Vec<String>, A::Error> {
        let fail = |error| {
            self.detail.set(Some(error));
            de::Error::custom("envelope rejected")
        };
        let mut names = Vec::new();
        while let Some(value) = seq.next_element::<serde_json::Value>()? {
            if names.len() >= MAX_DEPENDENCIES {
                return Err(fail(ResponseError::TooManyDependencies));
            }
            match value {
                serde_json::Value::String(name) if name.len() <= MAX_DEPENDENCY_BYTES => {
                    names.push(name)
                }
                _ => return Err(fail(ResponseError::InvalidField("sp"))),
            }
        }
        Ok(names)
    }

    fn visit_map<A: MapAccess<'de>>(self, _: A) -> Result<Vec<String>, A::Error> {
        self.detail.set(Some(ResponseError::InvalidField("sp")));
        Err(de::Error::custom("envelope rejected"))
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<Vec<String>, E> {
        self.detail.set(Some(ResponseError::InvalidField("sp")));
        Err(E::custom("envelope rejected"))
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<Vec<String>, E> {
        self.detail.set(Some(ResponseError::InvalidField("sp")));
        Err(E::custom("envelope rejected"))
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<Vec<String>, E> {
        self.detail.set(Some(ResponseError::InvalidField("sp")));
        Err(E::custom("envelope rejected"))
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<Vec<String>, E> {
        self.detail.set(Some(ResponseError::InvalidField("sp")));
        Err(E::custom("envelope rejected"))
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<Vec<String>, E> {
        self.detail.set(Some(ResponseError::InvalidField("sp")));
        Err(E::custom("envelope rejected"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_response_envelope_returns_raw_payload_and_sp() {
        let bytes = br#"{"request_id":12,"payload":"{\"name\":null,\"step\":[1,[5,\"x\"]]}","sp":["upsertMessage","deleteThenInsertThread"],"target":3,"extra":{"a":[1]}}"#;
        let response = parse_publish_response(bytes).unwrap();
        assert_eq!(response.request_id(), Some(12));
        assert!(response.answers(12));
        assert!(!response.answers(13));
        assert_eq!(
            response.payload(),
            Some(r#"{"name":null,"step":[1,[5,"x"]]}"#)
        );
        assert_eq!(
            response.dependencies(),
            ["upsertMessage", "deleteThenInsertThread"]
        );
        assert_eq!(response.target(), Some(3));
        assert!(!format!("{response:?}").contains("step"));
    }

    #[test]
    fn gateway_response_fields_are_optional_and_null_is_absent() {
        let response = parse_publish_response(br#"{"payload":"{}"}"#).unwrap();
        assert_eq!(
            (response.request_id(), response.dependencies().len()),
            (None, 0)
        );
        let response = parse_publish_response(
            br#"{"request_id":null,"payload":null,"sp":null,"target":null}"#,
        )
        .unwrap();
        assert_eq!(response, PublishResponse::default());
        assert_eq!(
            parse_publish_response(b" {} ").unwrap(),
            PublishResponse::default()
        );
    }

    #[test]
    fn gateway_response_rejects_malformed_envelopes() {
        let cases: [(&[u8], ResponseError); 14] = [
            (b"", ResponseError::InvalidJson),
            (b"{", ResponseError::InvalidJson),
            (b"{} {}", ResponseError::InvalidJson),
            (b"[]", ResponseError::NotAnObject),
            (b"\"x\"", ResponseError::NotAnObject),
            (b"7", ResponseError::NotAnObject),
            (b"null", ResponseError::NotAnObject),
            (
                br#"{"request_id":1,"request_id":2}"#,
                ResponseError::DuplicateField("request_id"),
            ),
            (
                br#"{"payload":"a","payload":"b"}"#,
                ResponseError::DuplicateField("payload"),
            ),
            (
                br#"{"request_id":"1"}"#,
                ResponseError::InvalidField("request_id"),
            ),
            (
                br#"{"request_id":1.5}"#,
                ResponseError::InvalidField("request_id"),
            ),
            (
                br#"{"payload":{"a":1}}"#,
                ResponseError::InvalidField("payload"),
            ),
            (br#"{"sp":["a",1]}"#, ResponseError::InvalidField("sp")),
            (br#"{"sp":"a"}"#, ResponseError::InvalidField("sp")),
        ];
        for (bytes, expected) in cases {
            assert_eq!(
                parse_publish_response(bytes),
                Err(expected),
                "{}",
                String::from_utf8_lossy(bytes)
            );
        }
    }

    #[test]
    fn gateway_response_bounds() {
        let names: Vec<String> = (0..=MAX_DEPENDENCIES)
            .map(|i| format!("\"p{i}\""))
            .collect();
        let many = format!("{{\"sp\":[{}]}}", names.join(","));
        assert_eq!(
            parse_publish_response(many.as_bytes()),
            Err(ResponseError::TooManyDependencies)
        );
        let long = format!("{{\"sp\":[\"{}\"]}}", "a".repeat(MAX_DEPENDENCY_BYTES + 1));
        assert_eq!(
            parse_publish_response(long.as_bytes()),
            Err(ResponseError::InvalidField("sp"))
        );
        let huge = vec![b' '; MAX_RESPONSE_BYTES + 1];
        assert_eq!(parse_publish_response(&huge), Err(ResponseError::TooLarge));
        let deep = format!("{{\"extra\":{}{}}}", "[".repeat(200), "]".repeat(200));
        assert_eq!(
            parse_publish_response(deep.as_bytes()),
            Err(ResponseError::InvalidJson)
        );
    }
}
