//! Who is meant by the start of a name.

use icu_normalizer::DecomposingNormalizerBorrowed;
use icu_properties::{CodePointMapData, props::GeneralCategory as Sort};

/// The most people offered at once.
const OFFERED: usize = 5;
/// Signs past it, such as 𝓐, have no marks to take off and stand each for a word, so that a name in fancy letters is
/// found by any of them.
const PLAIN: char = '\u{ffff}';

/// Small letters without their marks, so that "nguyen" is Nguyễn.
fn plain(name: &str) -> Vec<char> {
    let sorts = CodePointMapData::<Sort>::new();
    DecomposingNormalizerBorrowed::new_nfd().normalize(name).to_lowercase().chars()
        .filter(|sign| *sign > PLAIN || !matches!(sorts.get(*sign), Sort::NonspacingMark | Sort::EnclosingMark))
        .map(|sign| if sign == 'đ' { 'd' } else { sign }).collect()
}

/// Whether any word of the name starts with that.
fn fits(name: &str, typed: &[char]) -> bool {
    let (name, sorts) = (plain(name), CodePointMapData::<Sort>::new());
    let inside = |sign: char| sign <= PLAIN && matches!(sorts.get(sign), Sort::UppercaseLetter | Sort::LowercaseLetter | Sort::TitlecaseLetter | Sort::ModifierLetter | Sort::OtherLetter | Sort::DecimalNumber);
    typed.is_empty() || (0..name.len()).any(|at| (at == 0 || !inside(name[at - 1])) && name[at..].starts_with(typed))
}

/// The places of those who may be meant, each by the names they go by.
pub fn meant<'a, Names: IntoIterator<Item = &'a str>>(people: impl IntoIterator<Item = Names>, typed: &str) -> Vec<usize> {
    let typed = plain(typed);
    people.into_iter().enumerate().filter_map(|(at, names)| names.into_iter().any(|name| fits(name, &typed)).then_some(at)).take(OFFERED).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_is_found_by_the_start_of_any_word_without_its_marks() {
        let people = [["Nguyễn Văn Đạt", "Dat"], ["Zoë O’Neil", ""], ["Anna-Lena", "Sam"]];
        assert_eq!(meant(people, "nguyen"), [0]);
        assert_eq!(meant(people, "ĐAT"), [0]);
        assert_eq!(meant(people, "neil"), [1]);
        assert_eq!(meant(people, "lena"), [2]);
        assert_eq!(meant(people, "sam"), [2], "by another name");
        assert_eq!(meant(people, "van dat"), [0]);
        assert_eq!(meant(people, "guyen"), [0_usize; 0]);
        assert_eq!(meant([["A"]; 9], "").len(), OFFERED);
    }
}
