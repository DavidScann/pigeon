//! How many emoji a text is made of. A message of a few and nothing else is shown large.
//!
//! The rules are an implementation choice, a compact subset of Unicode's emoji sequences: a picture, then any of the
//! sign that asks for the picture, a skin tone, a keycap mark or tag characters, joined to further pictures; a flag is
//! two regional indicators; a keycap is a digit, `#` or `*` with its mark. Anything else, including letters, digits and a
//! bare symbol such as a copyright sign, is not an emoji. Whether Messenger itself enlarges the same set is not
//! established.

const JOINER: char = '\u{200d}';
/// Asks for the picture of a symbol.
const PICTURE: char = '\u{fe0f}';
const KEYCAP: char = '\u{20e3}';
/// How much larger an emoji is that was held to this size, 1 to 3. The same on Android.
pub fn grown(size: u8) -> f32 { 1. + 0.3 * f32::from(size.min(3)) }

/// A held emoji swells like a balloon for this long, and then pops.
pub const GROWS_MS: f32 = 5_000.;

/// How much larger it is after this part of that time, 0 to 1: fast at first, then slower.
pub fn swelled(part: f32) -> f32 { 1. + 1.05 * (1. - (1. - part.clamp(0., 1.)).powi(2)) }

/// The size it is sent in from there.
pub fn held(part: f32) -> u8 { ((swelled(part) - 1.) / 0.3).round().clamp(1., 3.) as u8 }

/// Its small shake, from -1 to 1 near the pop and less before.
pub fn shake(ms: f32) -> f32 { (0.2 + 0.8 * (ms / GROWS_MS).powi(2)) * (ms * std::f32::consts::TAU / 130.).sin() }

/// A message of at most this many, and nothing else, is shown large.
const LARGE: usize = 3;
/// Longest quick reaction, in bytes.
const SINGLE: usize = 64;

/// The number of emoji, or nothing when anything in the text is not an emoji or a space.
pub fn count(text: &str) -> Option<usize> {
    let mut left = text;
    let mut count = 0;
    loop {
        left = left.trim_start_matches(|sign: char| sign.is_whitespace() && sign != '\u{85}' || matches!(sign, '\u{1c}'..='\u{1f}'));
        if left.is_empty() { return Some(count); }
        left = &left[first(left)?..];
        count += 1;
    }
}

/// One to three emoji and nothing else, but for spaces between them.
pub fn large(text: &str) -> bool { count(text).is_some_and(|count| (1..=LARGE).contains(&count)) }

/// One complete emoji without anything beside it, as a quick reaction is.
pub fn single(text: &str) -> bool { !text.is_empty() && text.len() <= SINGLE && first(text) == Some(text.len()) }

/// The bytes of the emoji that a text starts with.
fn first(text: &str) -> Option<usize> {
    let mut signs = text.char_indices().peekable();
    let end = |next: Option<&(usize, char)>| next.map_or(text.len(), |next| next.0);
    let (_, mut sign) = signs.next()?;
    if regional(sign) {
        signs.next_if(|next| regional(next.1))?;
        return Some(end(signs.peek()));
    }
    if matches!(sign, '#' | '*' | '0'..='9') {
        signs.next_if(|next| next.1 == PICTURE);
        signs.next_if(|next| next.1 == KEYCAP)?;
        return Some(end(signs.peek()));
    }
    loop {
        // A symbol that is text by default counts only with the sign that asks for the picture.
        if !pictured(sign) && !(symbol(sign) && signs.peek().is_some_and(|next| next.1 == PICTURE)) { return None; }
        while signs.next_if(|next| matches!(next.1, PICTURE | KEYCAP) || tone(next.1) || matches!(next.1, '\u{e0020}'..='\u{e007f}')).is_some() {}
        if signs.next_if(|next| next.1 == JOINER).is_none() { return Some(end(signs.peek())); }
        sign = signs.next()?.1;
    }
}

fn regional(sign: char) -> bool { matches!(sign, '\u{1f1e6}'..='\u{1f1ff}') }

fn tone(sign: char) -> bool { matches!(sign, '\u{1f3fb}'..='\u{1f3ff}') }

/// Shown as a picture unless asked otherwise.
fn pictured(sign: char) -> bool {
    !tone(sign) && !regional(sign) && matches!(sign, '\u{1f000}'..='\u{1f2ff}' | '\u{1f300}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{2300}'..='\u{23ff}' | '\u{2b00}'..='\u{2bff}'
        | '\u{25fd}' | '\u{25fe}' | '\u{2934}' | '\u{2935}' | '\u{3030}' | '\u{303d}' | '\u{3297}' | '\u{3299}')
}

/// Text unless the sign that asks for the picture follows.
fn symbol(sign: char) -> bool {
    matches!(sign, '\u{a9}' | '\u{ae}' | '\u{203c}' | '\u{2049}' | '\u{2122}' | '\u{2139}' | '\u{2194}'..='\u{21aa}' | '\u{24c2}' | '\u{25aa}' | '\u{25ab}' | '\u{25b6}' | '\u{25c0}' | '\u{25fb}' | '\u{25fc}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_emoji_is_larger() {
        assert_eq!([0, 1, 3, 9].map(|size| (super::grown(size) * 10.).round()), [10., 13., 19., 19.]);
        assert_eq!([0., 0.2, 0.3, 0.6, 1.].map(super::held), [1, 1, 2, 3, 3]);
    }

    #[test]
    fn a_few_emoji_alone_are_large() {
        for (text, large) in [("🐮", true), ("❤️👍🏽👨‍👩‍👧", true), ("1️⃣", true), (" 🐮 🇻🇳\n", true), ("🐮🐮🐮🐮", false), ("ok 👍", false), ("12", false), ("", false), ("đồ", false), ("©", false), ("©️", true)] {
            assert_eq!(super::large(text), large, "{text}");
        }
    }

    #[test]
    fn an_emoji_is_whole_or_none() {
        assert_eq!([count("🇻🇳🇻🇳"), count("🇻🇳🇻"), count("7\u{fe0f}"), count("👨\u{200d}"), count("👨\u{200d}x"), count("\u{1f3fb}")], [Some(2), None, None, None, None, None]);
        assert!(single("👍🏽") && !single("👍👍") && !single("👍 ") && !single("") && !single(&format!("👍{}", "\u{fe0f}".repeat(30))));
    }
}
