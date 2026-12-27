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

/// A color as the window draws it.
pub fn solid(color: u32) -> Rgba { rgb(color & WHITE) }

pub fn faded(color: impl Into<Hsla>, opacity: f32) -> Hsla { color.into().opacity(opacity) }

#[cfg(test)]
mod tests {
    use super::*;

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
