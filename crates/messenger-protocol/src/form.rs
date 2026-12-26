//! `application/x-www-form-urlencoded`: pairs in the order given, repeated names kept.

use std::fmt;

/// The bytes can hold what belongs to a session, so Debug never shows them.
pub struct FormBody(Vec<u8>);

impl FormBody {
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

impl fmt::Debug for FormBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FormBody")
            .field("bytes", &self.0.len())
            .field("content", &"[REDACTED]")
            .finish()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormEncodeError {
    EmptyName,
}

impl fmt::Display for FormEncodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyName => f.write_str("form parameter name must not be empty"),
        }
    }
}

impl std::error::Error for FormEncodeError {}

fn escape(value: &str, output: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &byte in value.as_bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                output.push(byte);
            }
            b' ' => output.push(b'+'),
            _ => {
                output.push(b'%');
                output.push(HEX[usize::from(byte >> 4)]);
                output.push(HEX[usize::from(byte & 0x0f)]);
            }
        }
    }
}

/// Writes the pairs in order. No value is written as an empty one, `name=`. Raw text only: what is
/// escaped already is escaped again.
pub fn encode_pairs<'name, 'value>(
    pairs: impl IntoIterator<Item = (&'name str, Option<&'value str>)>,
) -> Result<FormBody, FormEncodeError> {
    let mut output = Vec::new();
    let mut first = true;
    for (name, value) in pairs {
        if name.is_empty() {
            return Err(FormEncodeError::EmptyName);
        }
        if !first {
            output.push(b'&');
        }
        first = false;
        escape(name, &mut output);
        output.push(b'=');
        if let Some(value) = value {
            escape(value, &mut output);
        }
    }
    Ok(FormBody(output))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_and_repeats_and_escapes_bytes() {
        let pairs = [("b", Some("1 2")), ("a", None), ("b", Some("")), ("é", Some("&=+%~*-._")), ("z", Some("🙂"))];
        assert_eq!(encode_pairs(pairs).unwrap().as_bytes(),
            b"b=1+2&a=&b=&%C3%A9=%26%3D%2B%25%7E*-._&z=%F0%9F%99%82");
        assert_eq!(encode_pairs([]).unwrap().as_bytes(), b"");
        assert_eq!(encode_pairs([("a", Some("secret")), ("", None)]).unwrap_err(), FormEncodeError::EmptyName);
        assert!(!format!("{:?}", encode_pairs([("a", Some("secret"))]).unwrap()).contains("secret"));
    }
}
