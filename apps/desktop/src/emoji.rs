//! Every emoji, from the list the Android app has: one list for both.

use std::sync::LazyLock;

pub struct Emoji { pub sign: &'static str, words: &'static str }

pub struct Section { pub name: &'static str, pub sign: &'static str, pub all: Vec<Emoji> }

const SOURCE: &str = include_str!("../../android-native/src/org/messengpui/nativeapp/EmojiCatalog.java");

pub static SECTIONS: LazyLock<Vec<Section>> = LazyLock::new(|| {
    let row = |name: &str| {
        let from = SOURCE.find(&format!("String[] {name} = {{")).unwrap_or(0);
        let line = SOURCE[from..].lines().next().unwrap_or_default();
        strings(line)
    };
    let (names, signs) = (row("NAMES"), row("ICONS"));
    let lists = SOURCE.split_once("LISTS = {").and_then(|(_, rest)| rest.split_once("\n    };")).map_or("", |found| found.0);
    lists.split("\n        { //").skip(1).zip(names.into_iter().zip(signs)).map(|(list, (name, sign))| Section {
        name, sign,
        all: list.lines().skip(1).flat_map(strings).flat_map(|part| part.split(';')).filter_map(|entry| {
            // The emoji, "~" when it takes a skin tone or else a space, its name, "|" and more words.
            let end = entry.find(['~', ' '])?;
            Some(Emoji { sign: &entry[..end], words: &entry[end + 1..] })
        }).collect(),
    }).collect()
});

/// What stands between the quotes of a line of Java. The lists have no quotes of their own.
fn strings(line: &'static str) -> Vec<&'static str> { line.split('"').skip(1).step_by(2).collect() }

/// The emoji with a word that starts like this one.
pub fn find(query: &str) -> Vec<&'static str> {
    let query = query.trim().to_lowercase();
    SECTIONS.iter().flat_map(|section| &section.all)
        .filter(|emoji| emoji.words.split([' ', '|', '-']).any(|word| word.to_lowercase().starts_with(&query)) || emoji.words.starts_with(&query))
        .map(|emoji| emoji.sign).take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_android_list_is_read_whole() {
        assert_eq!(SECTIONS.len(), 8);
        assert_eq!((SECTIONS[0].name, SECTIONS[0].sign, SECTIONS[0].all[0].sign), ("Smileys & people", "😀", "😀"));
        assert_eq!(SECTIONS[7].name, "Flags");
        assert!(SECTIONS.iter().all(|section| section.all.len() > 50), "{:?}", SECTIONS.iter().map(|s| s.all.len()).collect::<Vec<_>>());
        assert!(SECTIONS.iter().map(|section| section.all.len()).sum::<usize>() > 1_800);
        assert!(find("cow").contains(&"🐮") && find("nothing like this").is_empty());
    }
}
