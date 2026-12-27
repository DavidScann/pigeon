//! The letters of the window: the person's own fonts, and their emoji in color.
//!
//! On Linux, GPUI takes a font only when it has an "m", which emoji fonts do not, and then falls back to
//! emoji in black and white. So the system's emoji font is given one, in memory.

use gpui::{App, Font, FontFallbacks, SharedString};
use std::sync::OnceLock;

static FONT: OnceLock<Font> = OnceLock::new();

pub fn font() -> Font { FONT.get().cloned().unwrap_or_else(|| gpui::font(".SystemUIFont")) }

/// Asks the system for its fonts, before the window opens.
pub fn load(cx: &App) {
    if !cfg!(target_os = "linux") { return; }
    let Some(family) = asked("%{family[0]}", "system-ui") else { return };
    let mut font = gpui::font(SharedString::from(family));
    if let (Some(file), Some(emoji)) = (asked("%{file}", "emoji"), asked("%{family[0]}", "emoji"))
        && let Some(bytes) = std::fs::read(file).ok().and_then(with_m) && cx.text_system().add_fonts(vec![bytes.into()]).is_ok() {
        font.fallbacks = Some(FontFallbacks::from_fonts(vec![emoji]));
    }
    let _ = FONT.set(font);
}

fn asked(what: &str, name: &str) -> Option<String> {
    let found = std::process::Command::new("fc-match").args(["-f", what, name]).output().ok()?;
    String::from_utf8(found.stdout).ok().filter(|text| !text.is_empty())
}

fn short(bytes: &[u8], at: usize) -> Option<usize> { Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?).into()) }
fn long(bytes: &[u8], at: usize) -> Option<usize> { usize::try_from(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?)).ok() }

/// The same font whose table of characters also has an "m". Nothing when it is no single font or has no
/// table in the form that emoji need.
fn with_m(mut font: Vec<u8>) -> Option<Vec<u8>> {
    const M: usize = 'm' as usize;
    if font.starts_with(b"ttcf") { return None; }
    let entry = (0..short(&font, 4)?).map(|at| 12 + at * 16).find(|at| font.get(*at..*at + 4) == Some(b"cmap"))?;
    let (start, length) = (long(&font, entry + 8)?, long(&font, entry + 12)?);
    let mut table = font.get(start..start.checked_add(length)?)?.to_vec();
    // Every way in that leads to the long form, which is format 12, will lead to the new one.
    let ways: Vec<usize> = (0..short(&table, 2)?).map(|at| 4 + at * 8).filter(|way| long(&table, way + 4).and_then(|at| short(&table, at)) == Some(12)).collect();
    let old = long(&table, ways.first()? + 4)?;
    let mut groups: Vec<[usize; 3]> = (0..long(&table, old + 12)?).map(|at| old + 16 + at * 12)
        .map(|at| Some([long(&table, at)?, long(&table, at + 4)?, long(&table, at + 8)?])).collect::<Option<_>>()?;
    if groups.iter().any(|group| (group[0]..=group[1]).contains(&M)) { return Some(font); }
    let place = groups.iter().position(|group| group[0] > M).unwrap_or(groups.len());
    // Any picture will do: letters are never taken from this font.
    groups.insert(place, [M, M, 1]);
    while !table.len().is_multiple_of(4) { table.push(0); }
    let new = u32::try_from(table.len()).ok()?;
    let mut put = |number: usize| table.extend((number as u32).to_be_bytes());
    for number in [12 << 16, 16 + groups.len() * 12, 0, groups.len()] { put(number); }
    for number in groups.into_iter().flatten() { put(number); }
    for way in ways { table[way + 4..way + 8].copy_from_slice(&new.to_be_bytes()); }
    while !font.len().is_multiple_of(4) { font.push(0); }
    let at = u32::try_from(font.len()).ok()?;
    font[entry + 8..entry + 12].copy_from_slice(&at.to_be_bytes());
    font[entry + 12..entry + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    font.extend(table);
    Some(font)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file with nothing but a table of characters: this one group of them.
    fn font() -> Vec<u8> {
        let mut table: Vec<u8> = [0_u16, 1, 3, 10].iter().flat_map(|n| n.to_be_bytes()).collect();
        for number in [12_u32, 12 << 16, 28, 0, 1, 0x1f600, 0x1f610, 5] { table.extend(number.to_be_bytes()); }
        let mut font = vec![0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0];
        font.extend(b"cmap");
        for number in [0_u32, 28, table.len() as u32] { font.extend(number.to_be_bytes()); }
        font.extend(table);
        font
    }

    #[test]
    fn an_emoji_font_gets_an_m() {
        let changed = with_m(font()).unwrap();
        let start = long(&changed, 20).unwrap();
        let groups = start + long(&changed, start + 8).unwrap();
        assert_eq!(long(&changed, groups + 12), Some(2));
        assert_eq!([16, 28, 32, 36].map(|at| long(&changed, groups + at).unwrap()), ['m' as usize, 0x1f600, 0x1f610, 5]);
        assert_eq!(with_m(changed.clone()), Some(changed));
    }

    #[test]
    fn a_broken_font_is_left_alone() {
        let whole = font();
        for end in 0..whole.len() { let _ = with_m(whole[..end].to_vec()); }
        assert!(with_m(b"ttcf and more".to_vec()).is_none() && with_m(Vec::new()).is_none());
    }
}
