//! Values produced while evaluating a LightSpeed step tree.

use std::collections::BTreeMap;
use std::fmt;

/// One evaluated argument or intermediate result.
///
/// A 64-bit integer travels as decimal text inside step 19 and becomes
/// [`Value::I64`]. A bare JSON number is a JavaScript double and stays
/// [`Value::F64`]. It is never converted to an integer behind the caller's
/// back.
///
/// `Debug` prints numbers and booleans, but only the byte length of strings,
/// blobs and map keys. Arguments carry message text, names and opaque tokens.
#[derive(Clone, PartialEq)]
pub enum Value {
    /// Step 9, or an argument position past the end of a call.
    Undefined,
    /// A JSON `null` literal.
    Null,
    Bool(bool),
    I64(i64),
    F64(f64),
    String(String),
    /// Bytes from step 16.
    Blob(Vec<u8>),
    /// Built by the array steps (50 and 51).
    Array(Vec<Value>),
    /// Built by the map steps (53 and 55).
    Map(BTreeMap<String, Value>),
    /// Depends on state that only the official client holds, such as a
    /// stored procedure's return value or the device clock. An offline
    /// decoder cannot know it.
    Unknown,
}

/// The variant of a [`Value`], without its contents. Used in errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
    Undefined,
    Null,
    Bool,
    I64,
    F64,
    String,
    Blob,
    Array,
    Map,
    Unknown,
}

impl Value {
    pub fn kind(&self) -> ValueKind {
        match self {
            Value::Undefined => ValueKind::Undefined,
            Value::Null => ValueKind::Null,
            Value::Bool(_) => ValueKind::Bool,
            Value::I64(_) => ValueKind::I64,
            Value::F64(_) => ValueKind::F64,
            Value::String(_) => ValueKind::String,
            Value::Blob(_) => ValueKind::Blob,
            Value::Array(_) => ValueKind::Array,
            Value::Map(_) => ValueKind::Map,
            Value::Unknown => ValueKind::Unknown,
        }
    }

    /// True for `undefined` and `null`, which both mean "no value here".
    pub fn is_absent(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::I64(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(value) => Some(value),
            _ => None,
        }
    }

    /// Work units charged for copying this value. Long strings cost more,
    /// so repeated loads cannot multiply a large payload without limit.
    pub(super) fn cost(&self) -> usize {
        match self {
            Value::String(text) => 1 + text.len() / 64,
            Value::Blob(bytes) => 1 + bytes.len() / 64,
            Value::Array(items) => 1 + items.iter().map(Value::cost).sum::<usize>(),
            Value::Map(members) => {
                1 + members
                    .iter()
                    .map(|(key, value)| 1 + key.len() / 64 + value.cost())
                    .sum::<usize>()
            }
            _ => 1,
        }
    }

    /// How many collections deep this value is. Scalars are 0.
    pub(super) fn nesting(&self) -> usize {
        match self {
            Value::Array(items) => 1 + items.iter().map(Value::nesting).max().unwrap_or(0),
            Value::Map(members) => 1 + members.values().map(Value::nesting).max().unwrap_or(0),
            _ => 0,
        }
    }
}

/// Debug stand-in that shows a string's byte length and nothing else.
pub(super) struct ByteLen<'a>(pub(super) Option<&'a str>);

impl fmt::Debug for ByteLen<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(text) => write!(f, "<{} bytes>", text.len()),
            None => f.write_str("None"),
        }
    }
}

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Undefined => f.write_str("Undefined"),
            Value::Null => f.write_str("Null"),
            Value::Bool(value) => write!(f, "Bool({value})"),
            Value::I64(value) => write!(f, "I64({value})"),
            Value::F64(value) => write!(f, "F64({value})"),
            Value::String(text) => write!(f, "String(<{} bytes>)", text.len()),
            Value::Blob(bytes) => write!(f, "Blob(<{} bytes>)", bytes.len()),
            Value::Array(items) => {
                f.write_str("Array")?;
                f.debug_list().entries(items).finish()
            }
            Value::Map(members) => {
                f.write_str("Map")?;
                f.debug_map()
                    .entries(
                        members
                            .iter()
                            .map(|(key, value)| (ByteLen(Some(key)), value)),
                    )
                    .finish()
            }
            Value::Unknown => f.write_str("Unknown"),
        }
    }
}
