//! Bounded JSON decoding for page data and stored session records.
//!
//! `serde_json::Value` on its own keeps the last of two equal object keys and
//! recurses as deep as its own limit allows. This decoder rejects repeated keys
//! and stops at a caller-chosen depth, so ambiguous or hostile documents fail
//! before any field is read.

use std::{cell::Cell, fmt};

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Number, Value};
use zeroize::Zeroize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JsonFault {
    Syntax,
    RepeatedKey,
    TooDeep,
}

/// Decode exactly one JSON document, rejecting repeated keys at any level and
/// nesting deeper than `max_depth` arrays and objects, the outermost included.
pub(crate) fn decode_bounded(bytes: &[u8], max_depth: usize) -> Result<Value, JsonFault> {
    let fault = Cell::new(None);
    let mut input = serde_json::Deserializer::from_slice(bytes);
    let seed = Limited {
        fault: &fault,
        remaining: max_depth,
    };
    let value = seed
        .deserialize(&mut input)
        .map_err(|_| fault.get().unwrap_or(JsonFault::Syntax))?;
    input.end().map_err(|_| JsonFault::Syntax)?;
    Ok(value)
}

/// Overwrite every string held in `value`. Object keys are left alone: page
/// keys are schema names, never secrets.
pub(crate) fn scrub(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(scrub),
        Value::Object(fields) => fields.values_mut().for_each(scrub),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// A decoded document whose strings are overwritten when it goes out of scope,
/// including on early returns.
pub(crate) struct Scrubbed(pub(crate) Value);

impl Drop for Scrubbed {
    fn drop(&mut self) {
        scrub(&mut self.0);
    }
}

#[derive(Clone, Copy)]
struct Limited<'a> {
    fault: &'a Cell<Option<JsonFault>>,
    remaining: usize,
}

impl Limited<'_> {
    fn nested(&self) -> Result<Limited<'_>, JsonFault> {
        match self.remaining.checked_sub(1) {
            Some(remaining) => Ok(Limited {
                fault: self.fault,
                remaining,
            }),
            None => {
                self.fault.set(Some(JsonFault::TooDeep));
                Err(JsonFault::TooDeep)
            }
        }
    }
}

impl<'de> DeserializeSeed<'de> for Limited<'_> {
    type Value = Value;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Value, D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Limited<'_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_unit<E: de::Error>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E: de::Error>(self, flag: bool) -> Result<Value, E> {
        Ok(Value::Bool(flag))
    }

    fn visit_i64<E: de::Error>(self, number: i64) -> Result<Value, E> {
        Ok(Value::from(number))
    }

    fn visit_u64<E: de::Error>(self, number: u64) -> Result<Value, E> {
        Ok(Value::from(number))
    }

    fn visit_f64<E: de::Error>(self, number: f64) -> Result<Value, E> {
        Number::from_f64(number)
            .map(Value::Number)
            .ok_or_else(|| E::custom("non-finite number"))
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<Value, E> {
        Ok(Value::String(text.to_owned()))
    }

    fn visit_string<E: de::Error>(self, text: String) -> Result<Value, E> {
        Ok(Value::String(text))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let child = self
            .nested()
            .map_err(|_| de::Error::custom("depth limit"))?;
        let mut out = Vec::new();
        while let Some(item) = items.next_element_seed(child)? {
            out.push(item);
        }
        Ok(Value::Array(out))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
        let child = self
            .nested()
            .map_err(|_| de::Error::custom("depth limit"))?;
        let mut out = Map::new();
        while let Some(key) = entries.next_key::<String>()? {
            // Keys are compared after unescaping, so "\u0061" and "a" collide.
            if out.contains_key(&key) {
                self.fault.set(Some(JsonFault::RepeatedKey));
                return Err(de::Error::custom("repeated key"));
            }
            let item = entries.next_value_seed(child)?;
            out.insert(key, item);
        }
        Ok(Value::Object(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_nested_values_within_limit() {
        let value = decode_bounded(br#"{"a":[1,{"b":"c"}],"d":null}"#, 3).unwrap();
        assert_eq!(value["a"][1]["b"], "c");
    }

    #[test]
    fn rejects_repeated_keys_even_when_escaped() {
        assert_eq!(
            decode_bounded(br#"{"a":1,"\u0061":2}"#, 4),
            Err(JsonFault::RepeatedKey)
        );
        assert_eq!(
            decode_bounded(br#"[{"x":{"k":1,"k":1}}]"#, 4),
            Err(JsonFault::RepeatedKey)
        );
    }

    #[test]
    fn enforces_depth_limit() {
        assert!(decode_bounded(b"[[[]]]", 3).is_ok());
        assert_eq!(decode_bounded(b"[[[[]]]]", 3), Err(JsonFault::TooDeep));
        assert_eq!(
            decode_bounded(br#"{"a":{"b":{"c":{}}}}"#, 3),
            Err(JsonFault::TooDeep)
        );
    }

    #[test]
    fn rejects_trailing_bytes_and_bad_syntax() {
        assert_eq!(decode_bounded(b"{} {}", 2), Err(JsonFault::Syntax));
        assert_eq!(decode_bounded(b"{\"a\":}", 2), Err(JsonFault::Syntax));
    }

    #[test]
    fn scrub_clears_nested_strings() {
        let mut value = decode_bounded(br#"{"a":["secret",{"b":"other"}]}"#, 4).unwrap();
        scrub(&mut value);
        assert_eq!(value["a"][0], "");
        assert_eq!(value["a"][1]["b"], "");
    }
}
