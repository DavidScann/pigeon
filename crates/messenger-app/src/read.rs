//! Reading what the core answers.

use serde_json::Value;

/// Why a question was refused, as the core names it.
pub type Refused = String;
pub type Answer = Result<Value, Refused>;

/// Reading answers without a word about what is missing.
pub trait Read {
    fn text(&self, key: &str) -> &str;
    fn flag(&self, key: &str) -> bool;
    fn number(&self, key: &str) -> i64;
    fn rows(&self, key: &str) -> &[Value];
    fn row(&self, key: &str) -> Option<&Value>;
    /// Nothing when it is missing or empty.
    fn words(&self, key: &str) -> Option<String> { Some(self.text(key)).filter(|text| !text.is_empty()).map(str::to_owned) }
}

impl Read for Value {
    fn text(&self, key: &str) -> &str { self[key].as_str().unwrap_or_default() }
    fn flag(&self, key: &str) -> bool { self[key].as_bool().unwrap_or_default() }
    fn number(&self, key: &str) -> i64 { self[key].as_i64().or_else(|| self[key].as_f64().map(|n| n as i64)).unwrap_or_default() }
    fn rows(&self, key: &str) -> &[Value] { self[key].as_array().map_or(&[], Vec::as_slice) }
    fn row(&self, key: &str) -> Option<&Value> { Some(&self[key]).filter(|value| value.is_object()) }
}
