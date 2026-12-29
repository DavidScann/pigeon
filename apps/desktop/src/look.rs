//! The window's own colors in the light and the dark. Those of a chat are the core's.

use gpui::{Hsla, Rgba, rgb, rgba};
pub use messenger_app::look::*;

/// The window's colors. The dark ones are measured from Messenger's web page.
#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub window: Rgba,
    pub panel: Rgba,
    pub field: Rgba,
    pub button: Rgba,
    pub hover: Rgba,
    pub chosen: Rgba,
    pub ink: Rgba,
    pub quiet: Rgba,
    pub line: Rgba,
    pub incoming: Rgba,
    pub accent: Rgba,
    /// The ground of the main button, under white words.
    pub fill: Rgba,
    pub danger: Rgba,
    pub active: Rgba,
    pub popup: Rgba,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark, window: rgb(0x181818), panel: rgb(0x1f1f1f), field: rgb(0x363636), button: rgb(0x474747), hover: rgba(0xffffff12),
            chosen: rgb(0x212a36), ink: rgb(0xe4e6eb), quiet: rgb(0xb0b3b8), line: rgba(0xffffff1a), incoming: rgb(0x333334),
            accent: rgb(0x4f94ff), fill: rgb(0x0866ff), danger: rgb(0xff8a94), active: rgb(0x31a24c), popup: rgb(0x2b2c2e),
        }
    } else {
        Palette {
            dark, window: rgb(0xf0f1f4), panel: rgb(0xffffff), field: rgb(0xf0f2f5), button: rgb(0xe4e6eb), hover: rgba(0x0000000d),
            chosen: rgb(0xe8f2ff), ink: rgb(0x111111), quiet: rgb(0x5a5e65), line: rgba(0x0000001a), incoming: rgb(0xeff0f2),
            accent: rgb(0x0064e0), fill: rgb(0x0064e0), danger: rgb(0xa62b39), active: rgb(0x31a24c), popup: rgb(0xffffff),
        }
    }
}

/// Text that stands on a chat's background itself: times, names, notes.
pub fn ground_ink(look: &Look, usual: Rgba) -> Hsla {
    if !look.picture.is_empty() || look.photo.is_some() { faded(rgb(WHITE), 0.95) } else if look.back.is_empty() { usual.into() } else { faded(solid(better(&look.back)), 0.85) }
}

/// A color between two, which may be seen through.
pub fn blend(from: Rgba, to: Rgba, part: f32) -> Rgba {
    let mix = |one: f32, two: f32| one + (two - one) * part;
    Rgba { r: mix(from.r, to.r), g: mix(from.g, to.g), b: mix(from.b, to.b), a: mix(from.a, to.a) }
}

/// One look on its way to another. What lies behind the messages, and the words on it, are the new one's already.
pub fn between(from: &Look, to: &Look, part: f32, usual: &Palette) -> Look {
    let plain = |color: Rgba| u32::from(color) >> 8;
    let bar = |one: Option<u32>, two: Option<u32>| (one.is_some() || two.is_some()).then(|| along(&[one.unwrap_or(plain(usual.panel)), two.unwrap_or(plain(usual.panel))], part));
    let fill = |one: &Fill, two: &Fill| {
        let last = one.stops.len().max(two.stops.len()).max(2) - 1;
        let stops = (0..=last).map(|at| { let at = at as f32 / last as f32; along(&[along(&one.stops, at), along(&two.stops, at)], part) }).collect();
        Fill { stops, ink: if part < 0.5 { one.ink } else { two.ink } }
    };
    let theirs = Fill { stops: vec![plain(usual.incoming)], ink: plain(usual.ink) };
    Look {
        own: fill(&from.own, &to.own),
        other: (from.other.is_some() || to.other.is_some()).then(|| fill(from.other.as_ref().unwrap_or(&theirs), to.other.as_ref().unwrap_or(&theirs))),
        bar: bar(from.bar, to.bar), foot: bar(from.foot, to.foot), field: to.field, keys: along(&[from.keys, to.keys], part),
        back: to.back.clone(), picture: to.picture.clone(), photo: to.photo.clone(),
    }
}

/// A color as the window draws it.
pub fn solid(color: u32) -> Rgba { rgb(color & WHITE) }

pub fn faded(color: impl Into<Hsla>, opacity: f32) -> Hsla { color.into().opacity(opacity) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_look_goes_over_into_another() {
        let usual = palette(true);
        let (one, two) = (Look::plain(Some(0xff0000), true), Look { bar: Some(0x0000ff), back: vec![1, 2, 3], ..Look::plain(Some(0x0000ff), true) });
        let (start, end) = (between(&one, &two, 0., &usual), between(&one, &two, 1., &usual));
        assert_eq!((along(&start.own.stops, 0.), start.bar), (one.own.stops[0], Some(0x1f1f1f)));
        assert_eq!((along(&end.own.stops, 0.), end.bar, end.keys), (two.own.stops[0], two.bar, two.keys));
        assert!(start.other.is_none() && start.foot.is_none() && start.back == two.back);
    }

    #[test]
    fn the_windows_own_text_reads_on_its_grounds() {
        let number = |color: Rgba| u32::from(color) >> 8;
        for colors in [palette(true), palette(false)] {
            for ground in [colors.window, colors.panel, colors.chosen, colors.popup, colors.incoming] {
                for ink in [colors.ink, colors.quiet, colors.danger, colors.accent] {
                    // Nothing blue is written on a message.
                    if ink == colors.accent && ground == colors.incoming { continue; } assert!(contrast(number(ink), number(ground)) >= 4.5, "{ink:?} on {ground:?}"); }
            }
        }
    }
}
