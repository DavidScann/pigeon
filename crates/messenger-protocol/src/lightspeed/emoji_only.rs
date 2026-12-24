//! Whether a message is nothing but a few emoji, for a held quick reaction.
//!
//! The rules are those of the Android client's `EmojiText.isBig`, so the size a row asks for and
//! the text the view enlarges agree: one to three emoji, spaces between them allowed, and nothing
//! else. A grapheme is a pictographic base (or a text-default symbol followed by VS16), then
//! variation selectors, skin tones, keycap marks or tag characters, joined by ZWJ to further
//! bases; a flag is two regional indicators; a keycap is `#`, `*` or a digit with U+20E3.

/// Most emoji in a message that is still enlarged.
pub(super) const MAX_EMOJI: usize = 3;
const ZWJ: char = '\u{200D}';
const VS16: char = '\u{FE0F}';
const KEYCAP: char = '\u{20E3}';

/// One to [`MAX_EMOJI`] emoji and nothing else but whitespace.
pub(super) fn is_short_emoji_only(text: &str) -> bool {
    matches!(count(text), Some(1..=MAX_EMOJI))
}

fn count(text: &str) -> Option<usize> {
    let chars: Vec<char> = text.chars().collect();
    let (mut count, mut at) = (0, 0);
    while at < chars.len() {
        if chars[at].is_whitespace() {
            at += 1;
            continue;
        }
        at = cluster(&chars, at)?;
        count += 1;
    }
    Some(count)
}

fn cluster(s: &[char], from: usize) -> Option<usize> {
    let mut cp = s[from];
    let mut i = from + 1;
    if is_regional(cp) {
        return s.get(i).is_some_and(|c| is_regional(*c)).then_some(i + 1);
    }
    if is_keycap_base(cp) {
        if s.get(i) == Some(&VS16) {
            i += 1;
        }
        return (s.get(i) == Some(&KEYCAP)).then_some(i + 1);
    }
    loop {
        let always = is_pictographic(cp);
        if !always && !is_needs_vs16(cp) {
            return None;
        }
        // A symbol that is text by default counts only when VS16 asks for the picture.
        if !always && s.get(i) != Some(&VS16) {
            return None;
        }
        while let Some(&next) = s.get(i) {
            if next == VS16 || next == KEYCAP || is_skin_tone(next) || is_tag(next) {
                i += 1;
            } else {
                break;
            }
        }
        if s.get(i) == Some(&ZWJ) {
            let joined = *s.get(i + 1)?;
            if is_pictographic(joined) || is_needs_vs16(joined) {
                cp = joined;
                i += 2;
                continue;
            }
            return None;
        }
        return Some(i);
    }
}

fn is_regional(c: char) -> bool {
    ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)
}

fn is_skin_tone(c: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&c)
}

fn is_tag(c: char) -> bool {
    ('\u{E0020}'..='\u{E007F}').contains(&c)
}

fn is_keycap_base(c: char) -> bool {
    matches!(c, '#' | '*' | '0'..='9')
}

fn is_pictographic(c: char) -> bool {
    let cp = u32::from(c);
    if is_skin_tone(c) || is_regional(c) {
        return false;
    }
    (0x1F300..=0x1FAFF).contains(&cp)
        || (0x1F000..=0x1F2FF).contains(&cp)
        || (0x2600..=0x27BF).contains(&cp)
        || (0x2300..=0x23FF).contains(&cp)
        || (0x2B00..=0x2BFF).contains(&cp)
        || matches!(cp, 0x25FD | 0x25FE | 0x2934 | 0x2935 | 0x3030 | 0x303D | 0x3297 | 0x3299)
}

fn is_needs_vs16(c: char) -> bool {
    let cp = u32::from(c);
    matches!(cp, 0xA9 | 0xAE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x24C2 | 0x25AA | 0x25AB | 0x25B6 | 0x25C0 | 0x25FB | 0x25FC)
        || (0x2194..=0x21AA).contains(&cp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_to_three_emoji_are_enough_and_nothing_else_is() {
        for yes in ["👍", "👍🏽", "❤️", "👨‍👩‍👧", "🇫🇷", "1️⃣", "👍 👍", "🔥🔥🔥", " 😀 "] {
            assert!(is_short_emoji_only(yes), "{yes:?}");
        }
        for no in ["", "  ", "ok", "👍 ok", "ok 👍", "🔥🔥🔥🔥", "©", "7", "👍.", "\u{1F1EB}", "👍\u{200D}"] {
            assert!(!is_short_emoji_only(no), "{no:?}");
        }
        assert!(is_short_emoji_only("©\u{FE0F}"));
    }
}
