//! Emoticons such as `:)`, which become emoji as they are typed, and `:3`, which stays text and is only drawn as a face.
//!
//! The table is Messenger Web's own, less what is more often meant as it stands: `8)` and `B)` end a list, `-3-` is a
//! number, `ToT` a word. Messenger has a face for `:3` on the web only, and Unicode has none.

const FACES: &[(&str, &[&str])] = &[
    ("🙂", &[":)", ":-)", ":]", "(:"]), ("😊", &["=)", "^_^", "^~^"]), ("🙁", &[":(", ":-(", ":[", "=("]),
    ("😜", &[";P", ";-P", ";p", ";-p"]), ("😛", &[":P", ":-P", ":p", ":-p", "=P", "=p"]), ("😀", &[":D", ":-D"]), ("😃", &["=D"]),
    ("😮", &[":o", ":-o", ":O", ":-O"]), ("😉", &[";)", ";-)"]), ("😎", &["8-)", "B-)"]), ("😠", &[">:(", ">:-("]),
    ("😡", &[">:o", ">:-o", ">:O", ">:-O"]), ("😕", &[":/", ":-/", ":\\", ":-\\", "=/", "=\\"]), ("😢", &[":'(", ":'-("]),
    ("😈", &["3:)", "3:-)"]), ("😇", &["O:)", "O:-)", "0:)", "0:-)"]), ("😗", &[":*", ":-*"]), ("😘", &[";*", ";-*"]),
    ("❤️", &["<3"]), ("😑", &["-_-"]), ("😐", &[":|", ":-|"]), ("😣", &[">_<", ">.<"]), ("🐧", &["<(\")"]),
    ("😳", &["O_O", "o_o", "0_0"]), ("😭", &["T_T", "T-T"]), ("😓", &["'-_-"]), ("💩", &[":poop:"]),
    ("👍", &["(y)", "(Y)", ":like:"]), ("👎", &["(n)", "(N)"]),
];

/// The one that stays text.
pub const CAT: &str = ":3";

/// An emoticon stands by itself, so that an address, a time or a word is none.
fn opens(before: &str) -> bool { before.chars().next_back().is_none_or(|sign| sign.is_whitespace() || matches!(sign, '\'' | '"' | '.')) }
fn closes(sign: char) -> bool { sign.is_whitespace() || matches!(sign, '.' | ',' | '!' | '?') }

/// The emoticon that a text ends with, and its emoji.
pub fn last(text: &str) -> Option<(&'static str, &'static str)> {
    FACES.iter().flat_map(|(emoji, signs)| signs.iter().map(move |signs| (*signs, *emoji)))
        .filter(|(signs, _)| text.strip_suffix(signs).is_some_and(opens)).max_by_key(|found| found.0.len())
}

/// The same once the space or the sign after it was typed, which is when it turns.
pub fn closed(before: &str) -> Option<(&'static str, &'static str)> {
    let sign = before.chars().next_back().filter(|sign| closes(*sign))?;
    last(&before[..before.len() - sign.len_utf8()])
}

/// Where each `:3` starts, in bytes.
pub fn cats(text: &str) -> Vec<usize> {
    let ends = |rest: &str| rest.chars().next().is_none_or(|sign| closes(sign) || matches!(sign, '\'' | '"'));
    text.match_indices(CAT).filter(|(at, _)| opens(&text[..*at]) && ends(&text[at + CAT.len()..])).map(|found| found.0).collect()
}

/// The same in UTF-16 units, as Java and Swift count.
pub fn cats_in_units(text: &str) -> Vec<usize> { cats(text).into_iter().map(|at| text[..at].encode_utf16().count()).collect() }

/// `:3` and nothing else, which is shown as large as one emoji.
pub fn cat(text: &str) -> bool { text.trim() == CAT }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_one_turns_into_one_emoji() {
        for (emoji, all) in FACES {
            assert!(crate::emoji::single(emoji), "{emoji}");
            for signs in *all { assert_eq!(last(signs), Some((*signs, *emoji))); }
        }
        assert_eq!(last("so :)"), Some((":)", "🙂")));
        assert_eq!(last("no >:("), Some((">:(", "😠")), "not the shorter one in it");
        assert_eq!(last("ừ '-_-"), Some(("'-_-", "😓")));
    }

    #[test]
    fn it_turns_when_the_next_sign_is_typed() {
        assert_eq!(closed("hi :) "), Some((":)", "🙂")));
        assert_eq!(closed(":D!"), Some((":D", "😀")));
        assert_eq!(closed("chào <3\n"), Some(("<3", "❤️")));
        for none in ["", " ", "hi :)", ":))", ":)  ", ":3 ", "http:/ ", "a:) ", "(1, 8) ", "10:) ", "at 5:3 "] { assert_eq!(closed(none), None, "{none}"); }
    }

    #[test]
    fn a_cat_stands_by_itself() {
        assert_eq!(cats(":3 chào :3, \":3\""), [0, 9, 14]);
        for none in ["5:3", ":30", "a:3", ":3:", "https://a.b/:3", ""] { assert!(cats(none).is_empty(), "{none}"); }
        assert!(cat(" :3\n") && !cat(":3 :3"));
        assert_eq!(last(":3"), None, "it stays text");
        assert_eq!(cats_in_units("🙂 :3"), [3]);
    }
}
