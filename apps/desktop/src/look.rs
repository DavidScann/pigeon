//! Colors: the window's own in the light and the dark, and what a chat's theme makes of its messages.

use gpui::{Hsla, Rgba, rgb, rgba};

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

const WHITE: u32 = 0xffffff;
const BLACK: u32 = 0x000000;

/// A theme as the core lists it: fourteen fields with tabs between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub id: i64,
    pub name: String,
    light: Colors,
    dark: Colors,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Colors {
    plain: u32,
    own: Vec<u32>,
    other: Vec<u32>,
    back: Vec<u32>,
    picture: String,
    /// The theme's own colors for the header and the message box, or 0 where it has none. As in `ChatTheme`.
    parts: Vec<u32>,
}

impl Theme {
    pub fn read(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 14 { return None; }
        let number = |text: &str| text.parse::<i64>().ok().map(|color| color as u32);
        let numbers = |text: &str| text.split(',').filter_map(number).collect::<Vec<_>>();
        let colors = |at: usize| {
            let plain = number(fields[at]).filter(|color| *color != 0)?;
            Some(Colors {
                plain, own: numbers(fields[at + 1]), other: numbers(fields[at + 2]), back: numbers(fields[at + 3]),
                picture: fields[at + 4].into(), parts: numbers(fields[at + 5]),
            })
        };
        Some(Self { id: fields[0].parse().ok().filter(|id| *id > 0)?, name: fields[1].into(), light: colors(2)?, dark: colors(8)? })
    }

    /// For the little sample in the list of themes.
    pub fn sample(&self, dark: bool) -> Vec<u32> {
        let colors = if dark { &self.dark } else { &self.light };
        if colors.own.is_empty() { vec![colors.plain & WHITE] } else { colors.own.iter().map(|color| color & WHITE).collect() }
    }
}

/// What a person chose for one chat on this computer only. The first that is there counts for the colors;
/// the photo goes behind either.
#[derive(Clone, Debug, Default, serde::Deserialize, PartialEq, serde::Serialize)]
#[serde(default)]
pub struct Own {
    pub color: Option<u32>,
    pub theme: Option<i64>,
    /// The name of the app's own copy.
    pub photo: Option<String>,
}

/// The colors of a chat on this device, with the names that the phone app gives them.
pub const COLORS: [(u32, &str); 6] = [(0x0060df, "Ocean blue"), (0x7436c9, "Violet"), (0xb62061, "Berry"), (0x006c58, "Pine"), (0xb3410a, "Sunset"), (0x343a48, "Graphite")];

/// The colors of one side's bubbles and the text on them.
#[derive(Clone, Debug, PartialEq)]
pub struct Fill {
    pub stops: Vec<u32>,
    pub ink: u32,
}

/// How one chat looks.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub own: Fill,
    /// Nothing for the usual bubbles.
    pub other: Option<Fill>,
    pub back: Vec<u32>,
    pub picture: String,
    /// A photo of the person's own behind the messages, on this computer only.
    pub photo: Option<std::path::PathBuf>,
    /// The ground of the header and of the message box, where the theme colors them.
    pub bar: Option<u32>,
    pub foot: Option<u32>,
    /// Buttons in both.
    pub keys: u32,
}

impl Look {
    pub fn plain(color: Option<u32>, dark: bool) -> Self {
        let own = fill(&[color.unwrap_or(0x0060df)]);
        let keys = if color.is_some() { own.stops[0] } else if dark { 0x4f94ff } else { 0x0064e0 };
        let keys = legible(keys, if dark { 0x1f1f1f } else { WHITE });
        Self { own, other: None, back: Vec::new(), picture: String::new(), photo: None, bar: None, foot: None, keys }
    }

    pub fn of(theme: &Theme, dark: bool) -> Self {
        let colors = if dark { &theme.dark } else { &theme.light };
        let own = fill(if colors.own.is_empty() { std::slice::from_ref(&colors.plain) } else { &colors.own });
        let back: Vec<u32> = colors.back.iter().map(|color| color & WHITE).collect();
        let ground = back.first().copied().unwrap_or(if dark { 0x1f1f1f } else { WHITE });
        // Header first, message box fifth, in the order of ChatTheme's parts.
        let part = |at: usize| colors.parts.get(at).filter(|color| **color >> 24 != 0).map(|color| over(*color, ground));
        let themed = !back.is_empty() || !colors.picture.is_empty();
        let bar = part(BAR).or_else(|| themed.then_some(ground));
        let foot = part(BOX).or_else(|| themed.then(|| back.last().copied().unwrap_or(ground)));
        let keys = legible(part(BAR_KEYS).unwrap_or(own.stops[0]), bar.unwrap_or(ground));
        Self { own, other: (!colors.other.is_empty()).then(|| fill(&colors.other)), back, picture: colors.picture.clone(), photo: None, bar, foot, keys }
    }

    pub fn themed(&self) -> bool { !self.back.is_empty() || !self.picture.is_empty() || self.photo.is_some() }
}

impl Look {
    /// Text that stands on the background itself: times, names, notes.
    pub fn ground_ink(&self, usual: Rgba) -> Hsla {
        if !self.picture.is_empty() || self.photo.is_some() { faded(rgb(WHITE), 0.95) } else if self.back.is_empty() { usual.into() } else { faded(solid(better(&self.back)), 0.85) }
    }
}

/// Places in a theme's list of part colors; see `ChatTheme.java`.
pub const BAR: usize = 0;
pub const BAR_KEYS: usize = 3;
pub const BOX: usize = 4;

/// A color as the window draws it.
pub fn solid(color: u32) -> Rgba { rgb(color & WHITE) }

pub fn faded(color: impl Into<Hsla>, opacity: f32) -> Hsla { color.into().opacity(opacity) }

/// The color of a gradient at this part of its way, 0 to 1.
pub fn along(stops: &[u32], part: f32) -> u32 {
    let Some(last) = stops.len().checked_sub(1).filter(|last| *last > 0) else { return stops.first().copied().unwrap_or(0) };
    let place = part.clamp(0., 1.) * last as f32;
    let at = (place as usize).min(last - 1);
    mix(stops[at], stops[at + 1], place - at as f32)
}

fn mix(a: u32, b: u32, part: f32) -> u32 {
    [0, 8, 16].into_iter().fold(0, |out, shift| {
        let (from, to) = ((a >> shift & 0xff) as f32, (b >> shift & 0xff) as f32);
        out | ((from + (to - from) * part).round() as u32) << shift
    })
}

/// A color that is seen through, on what is under it.
fn over(color: u32, under: u32) -> u32 { mix(under & WHITE, color & WHITE, (color >> 24) as f32 / 255.) }

/// These colors with the text that reads on all of them. Where none does, the colors give way.
fn fill(stops: &[u32]) -> Fill {
    let mut stops: Vec<u32> = stops.iter().map(|color| color & WHITE).collect();
    for _ in 0..20 {
        for ink in [WHITE, 0x111111] {
            if lowest(ink, &stops) >= 4.5 { return Fill { stops, ink }; }
        }
        for stop in &mut stops { *stop = mix(*stop, BLACK, 0.05); }
    }
    let ink = better(&stops);
    Fill { stops, ink }
}

/// White or black, whichever reads better over all of these.
pub fn better(stops: &[u32]) -> u32 { if lowest(WHITE, stops) >= lowest(BLACK, stops) { WHITE } else { BLACK } }

/// This color, moved towards white or black until it shows on that ground.
fn legible(color: u32, ground: u32) -> u32 {
    let end = better(&[ground]);
    (0..=20).map(|step| mix(color & WHITE, end, step as f32 / 20.)).find(|shade| contrast(*shade, ground) >= 3.).unwrap_or(end)
}

fn lowest(ink: u32, stops: &[u32]) -> f64 { stops.iter().map(|stop| contrast(ink, *stop)).fold(21., f64::min) }

fn contrast(a: u32, b: u32) -> f64 {
    let light = |color: u32| {
        let part = |shift: u32| {
            let value = f64::from(color >> shift & 0xff) / 255.;
            if value <= 0.04045 { value / 12.92 } else { ((value + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
    };
    let (one, two) = (light(a), light(b));
    (one.max(two) + 0.05) / (one.min(two) + 0.05)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_is_read_and_its_text_can_be_read() {
        let side = "-16744193\t-65281,-256\t\t-15658735,-14540254\thttps://p.example/x\t0,0,0,0,0";
        let theme = Theme::read(&format!("42\tDusk\t{side}\t{side}")).unwrap();
        assert_eq!((theme.id, theme.name.as_str(), theme.sample(true)), (42, "Dusk", vec![0xff00ff, 0xffff00]));
        let look = Look::of(&theme, true);
        assert!(lowest(look.own.ink, &look.own.stops) >= 4.5);
        assert_eq!((look.back.clone(), look.picture.as_str(), look.bar), (vec![0x111111, 0x222222], "https://p.example/x", Some(0x111111)));
        assert!(contrast(look.keys, look.bar.unwrap()) >= 3.);
        assert!(Theme::read("42\tDusk").is_none() && Theme::read(&format!("0\tx\t{side}\t{side}")).is_none());
    }

    #[test]
    fn the_colors_to_choose_from_carry_white_words() {
        for (color, name) in COLORS { assert_eq!(Look::plain(Some(color), true).own, Fill { stops: vec![color], ink: WHITE }, "{name}"); }
    }

    #[test]
    fn a_gradient_goes_through_all_its_colors() {
        assert_eq!([0., 0.25, 0.5, 1., 2.].map(|part| along(&[0x000000, 0x0000ff, 0xffffff], part)), [0x000000, 0x000080, 0x0000ff, 0xffffff, 0xffffff]);
        assert_eq!(along(&[0x123456], 0.7), 0x123456);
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
