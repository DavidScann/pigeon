//! What a search finds. Every word must be there, in any order; text in double quotes must be there as
//! it stands. Capitals never count. A word typed without accents finds it with any ("pho" finds "phở"),
//! and one typed with accents finds only those. A word of one or two Latin letters or digits must begin
//! a word, since it is inside too many others.
//!
//! `SearchWords.java` marks the same words on the screen.

/// The letters under the accents of U+00C0..=U+024F and U+1E00..=U+1EFF, `.` where there is none.
const LATIN: &[u8] = b"aaaaaa.ceeeeiiii.nooooo.ouuuuy..aaaaaa.ceeeeiiii.nooooo.ouuuuy.yaaaaaaccccccccddddeeeeeeeeeegggg\
    gggghhhhiiiiiiiiii..jjkk.llllll..llnnnnnn...oooooo..rrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzz.\
    ................................oo.............uu............................aaiioouuuuuuuuuu.aa\
    aa....ggkkoooo..j...gg..nnaa....aaaaeeeeiiiioooorrrruuuusstt..hh......aaeeooooooooyy............\
    ................";
const LATIN_MORE: &[u8] = b"aabbbbbbccddddddddddeeeeeeeeeeffgghhhhhhhhhhiiiikkkkkkllllllllmmmmmmnnnnnnnnoooooooopppprrrrrrrr\
    ssssssssssttttttttuuuuuuuuuuvvvvwwwwwwwwwwxxxxyyzzzzzzhtwy......aaaaaaaaaaaaaaaaaaaaaaaaeeeeeeee\
    eeeeeeeeiiiioooooooooooooooooooooooouuuuuuuuuuuuuuyyyyyyyy......";

fn is_mark(c: char) -> bool {
    ('\u{300}'..='\u{36f}').contains(&c)
}

fn bare(c: char) -> char {
    let at = |table: &[u8], first: u32| match table.get((c as u32 - first) as usize) {
        Some(b'.') | None => c,
        Some(letter) => *letter as char,
    };
    match c {
        // The two forms of the Greek small sigma.
        'ς' => 'σ',
        '\u{c0}'..='\u{24f}' => at(LATIN, 0xc0),
        '\u{1e00}'..='\u{1eff}' => at(LATIN_MORE, 0x1e00),
        _ => c,
    }
}

/// Lower case without accents.
fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.chars().flat_map(char::to_lowercase).filter(|c| !is_mark(*c)).map(bare).collect()
}

struct Word {
    folded: String,
    /// As typed, in lower case, when it has accents of its own.
    accented: Option<String>,
    begins: bool,
}

impl Word {
    fn new(text: &str, quoted: bool) -> Self {
        let (folded, lower) = (fold(text), text.to_lowercase());
        let begins = !quoted && folded.len() <= 2 && folded.bytes().all(|b| b.is_ascii_alphanumeric());
        Self { accented: (folded != lower).then_some(lower), folded, begins }
    }

    fn within(&self, word: &str, text: &str) -> bool {
        text.match_indices(word)
            .any(|(at, _)| !self.begins || !text[..at].chars().next_back().is_some_and(char::is_alphanumeric))
    }
}

pub(super) struct Needle(Vec<Word>);

impl Needle {
    pub(super) fn new(query: &str) -> Self {
        let quote = |c: char| matches!(c, '"' | '\u{201c}' | '\u{201d}');
        let mut words = Vec::new();
        let mut rest = query.trim_start();
        while let Some(first) = rest.chars().next() {
            if quote(first) {
                // A quote still open is a phrase being typed.
                let inside = &rest[first.len_utf8()..];
                let (phrase, after) = inside.split_once(quote).unwrap_or((inside, ""));
                if !phrase.trim().is_empty() {
                    words.push(Word::new(phrase.trim(), true));
                }
                rest = after.trim_start();
            } else {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                words.push(Word::new(&rest[..end], false));
                rest = rest[end..].trim_start();
            }
        }
        if words.is_empty() {
            // Nothing but quotes: look for them.
            words.push(Word::new(query.trim(), true));
        }
        Self(words)
    }

    pub(super) fn matches(&self, text: &str) -> bool {
        let folded = fold(text);
        self.0.iter().all(|word| {
            word.within(&word.folded, &folded)
                && word.accented.as_ref().is_none_or(|accented| {
                    let lower = text.to_lowercase();
                    // Accents written apart cannot be compared letter by letter.
                    word.within(accented, &lower) || lower.chars().chain(accented.chars()).any(is_mark)
                })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::Needle;

    #[test]
    fn words_in_any_order_with_or_without_accents() {
        for (query, text, found) in [
            ("pho bo", "Bò viên và PHỞ", true),
            ("phở", "ăn phở không", true),
            ("phở", "ăn pho không", false),
            ("phở", "thành phố", false),
            ("phở", "pho\u{31b}\u{309} nha", true),
            ("duong", "Thái Dương", true),
            ("DUNG", "đúng rồi", true),
            ("cafe", "Café?", true),
            ("morning good", "good early morning", true),
            ("\"good morning\"", "good early morning", false),
            ("\"good morning\" sam", "Sam: Good Morning!", true),
            ("\u{201c}good mor", "good morning", true),
            ("ball", "football", true),
            ("an", "sang", false),
            ("an", "đi ăn", true),
            ("an", "(an)", true),
            ("東京", "明日東京へ", true),
            ("京", "明日東京へ", true),
            ("??", "what??", true),
            ("\"", "a \" b", true),
            ("a\"b", "xa\"b", true),
            ("one two", "only one", false),
        ] {
            assert_eq!(Needle::new(query).matches(text), found, "{query} in {text}");
        }
    }
}
