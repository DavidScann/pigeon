//! What a chat's theme makes of its messages, so that the words can be read on every ground. Colors are `0xRRGGBB`.

use serde::{Deserialize, Serialize};

pub const WHITE: u32 = 0xffffff;
const BLACK: u32 = 0x000000;
const SHIFTS: [u32; 3] = [0, 8, 16];

/// A theme as the core lists it: its number and its name, then six fields for the light and six for the dark, with
/// tabs between them.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub id: i64,
    pub name: String,
    light: Colors,
    dark: Colors,
    /// From a list kept before the parts were: worn as it is until the list is read again.
    pub partial: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Colors {
    plain: u32,
    own: Vec<u32>,
    other: Vec<u32>,
    back: Vec<u32>,
    /// The address of the background picture, already checked by the core, or empty.
    picture: String,
    /// The theme's own color for each of the parts below, with its transparency; 0 where it has none.
    parts: [u32; PARTS],
}

/// Places in a theme's list of part colors, in the core's order.
const BAR: usize = 0;
const BAR_TEXT: usize = 1;
const BAR_LINE: usize = 2;
const BAR_KEYS: usize = 3;
const BOX: usize = 4;
const BOX_KEYS: usize = 5;
const FIELD: usize = 6;
const OWN_TEXT: usize = 7;
const OTHER_TEXT: usize = 8;
const PARTS: usize = 9;
/// Most colors of one gradient.
const STOPS: usize = 16;

impl Colors {
    /// Of one side of a theme's line, light or dark. Nothing where any of it does not read.
    fn read(fields: &[&str]) -> Option<Self> {
        let numbers = |text: &str| -> Option<Vec<u32>> { if text.is_empty() { Some(Vec::new()) } else { text.trim_end_matches(',').split(',').map(|one| one.parse::<i32>().ok().map(|color| color as u32)).collect() } };
        let stops = |text: &str| numbers(text.splitn(STOPS + 1, ',').take(STOPS).collect::<Vec<_>>().join(",").as_str()).map(|stops| stops.iter().map(|stop| stop & WHITE).collect::<Vec<_>>());
        let mut parts = [0; PARTS];
        if let Some(said) = fields.get(5) { for (part, color) in parts.iter_mut().zip(numbers(said)?) { *part = color; } }
        let plain = fields[0].parse::<i32>().ok().filter(|color| *color != 0)?;
        Some(Self { plain: plain as u32 & WHITE, own: stops(fields[1])?, other: stops(fields[2])?, back: stops(fields[3])?, picture: fields[4].into(), parts })
    }
}

impl Theme {
    /// A list kept by an earlier version has no parts, which leaves twelve fields.
    pub fn read(line: &str) -> Option<Self> {
        let fields: Vec<&str> = line.split('\t').collect();
        let side = match fields.len() { 14 => 6, 12 => 5, _ => return None };
        let id = fields[0].parse().ok().filter(|id| *id > 0)?;
        Some(Self { id, name: fields[1].into(), light: Colors::read(&fields[2..2 + side])?, dark: Colors::read(&fields[2 + side..])?, partial: side == 5 })
    }

    /// Its one color, for a dot beside its name.
    pub fn plain(&self, dark: bool) -> u32 { self.side(dark).plain }

    fn side(&self, dark: bool) -> &Colors { if dark { &self.dark } else { &self.light } }

    /// How a chat looks in it.
    pub fn worn(&self, usual: Usual) -> Worn { Worn::new(self.side(usual.dark), usual) }

    /// For the little sample in the list of themes.
    pub fn sample(&self, dark: bool) -> Vec<u32> {
        let colors = self.side(dark);
        if colors.own.is_empty() { vec![colors.plain & WHITE] } else { colors.own.iter().map(|color| color & WHITE).collect() }
    }
}

/// What a person chose for one chat on this computer only. The first that is there counts for the colors;
/// the photo goes behind either.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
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
    /// The rounded field in the message box, where that has a ground of its own.
    pub field: Option<u32>,
    /// Buttons in both.
    pub keys: u32,
}

impl Look {
    pub fn plain(color: Option<u32>, dark: bool) -> Self {
        let own = fill(&[color.unwrap_or(0x0060df)]);
        let keys = if color.is_some() { own.stops[0] } else if dark { 0x4f94ff } else { 0x0064e0 };
        let keys = legible(keys, if dark { 0x1f1f1f } else { WHITE }, VISIBLE);
        Self { own, other: None, back: Vec::new(), picture: String::new(), photo: None, bar: None, foot: None, field: None, keys }
    }

    pub fn of(theme: &Theme, dark: bool) -> Self {
        let colors = theme.side(dark);
        let worn = theme.worn(Usual { dark, ground: if dark { 0x1f1f1f } else { WHITE }, incoming: if dark { 0x333334 } else { 0xeff0f2 } });
        let themed = !worn.back.is_empty() || !worn.picture.is_empty();
        let bar = (themed || colors.parts[BAR] != 0).then_some(worn.bar);
        let foot = if colors.parts[BOX] != 0 { Some(worn.foot) } else { themed.then(|| worn.back.last().copied().unwrap_or(worn.foot)) };
        let field = foot.map(|foot| match colors.parts[FIELD] { 0 => over(better(&[foot]), foot, 20), color => over(color, foot, color >> 24) });
        Self { own: worn.own, other: worn.other, back: worn.back, picture: worn.picture, photo: None, bar, foot, field, keys: worn.bar_keys }
    }

    pub fn themed(&self) -> bool { !self.back.is_empty() || !self.picture.is_empty() || self.photo.is_some() }
}

/// What an app has where a theme says nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Usual {
    pub dark: bool,
    pub ground: u32,
    pub incoming: u32,
}

/// Text reaches this on every color of its ground.
pub const READABLE: f64 = 4.5;
/// Buttons, and words straight on a picture.
const VISIBLE: f64 = 3.;
/// A color that the theme names itself is worn as it is from here on, as Messenger wears it. Many of its themes stay
/// under the two above, the palest buttons of its own list at 1.66.
const NAMED: f64 = 1.5;
const INK: u32 = 0x111111;

/// Everything a theme colors in a chat, with text that stays readable.
///
/// Text on a bubble has the color that the theme names, and our own is white where it names none, on the fill as it
/// is. Only where that could hardly be seen, and for received ones without a named color, the text is one that
/// reaches 4.5:1 at every color the fill passes through; a gradient that none reads on all along is darkened or
/// lightened, as a whole and as little as that needs.
///
/// The background is shown as the theme has it, with nothing laid over it. The words straight on it are black or
/// white, after the theme's own title, which is made for that background; without one, whichever reads better.
///
/// The header, the message box and its buttons wear the theme's own colors for them, and only one that could hardly
/// be seen is moved. A theme without them has them made from its background, and those always read.
///
/// Implementation choice: the gradient runs from the top of the screen down, the first color on top, and the rules
/// are this client's own. That a picture lies bare and named colors are kept was seen side by side with Messenger.
#[derive(Clone, Debug, PartialEq)]
pub struct Worn {
    /// The theme's plain color, for icons, voice messages and anything a gradient is not drawn on, and text on it.
    pub accent: u32,
    pub accent_ink: u32,
    pub own: Fill,
    /// Nothing for the usual ones.
    pub other: Option<Fill>,
    pub back: Vec<u32>,
    pub picture: String,
    /// The header: ground, name, the line under it, buttons.
    pub bar: u32,
    pub bar_ink: u32,
    pub bar_line: u32,
    pub bar_keys: u32,
    /// The message box's bar: ground, words, quiet words, buttons.
    pub foot: u32,
    pub foot_ink: u32,
    pub foot_line: u32,
    pub foot_keys: u32,
    /// The rounded field in it: ground, text, hint.
    pub field: u32,
    pub field_ink: u32,
    pub field_hint: u32,
    /// Words straight on the background: times, names, "Seen".
    pub ground_ink: u32,
    /// The message that an answer quotes, to be laid over the background at [`QUOTED`], and its text.
    pub quote: u32,
    pub quote_ink: u32,
}

/// How strong a quoted message's color is, of 255.
pub const QUOTED: u32 = 0x99;

impl Worn {
    fn new(colors: &Colors, usual: Usual) -> Self {
        let part = |at: usize, under: u32, usual: u32| match colors.parts[at] { 0 => usual, color => over(color, under, color >> 24) };
        let named = |at: usize, under: u32, usual: u32, enough: f64| if colors.parts[at] == 0 { legible(usual, under, enough) } else { legible(part(at, under, usual), under, NAMED) };
        let side = |stops: &[u32], text: usize| {
            // Where a theme does not say, Messenger writes our own messages in white, on bright cyan too.
            let wanted = if colors.parts[text] == 0 && text == OWN_TEXT { 0xff << 24 | WHITE } else { colors.parts[text] };
            if wanted >> 24 >= 0x80 && lowest(wanted & WHITE, stops) >= NAMED { Fill { stops: stops.to_vec(), ink: wanted & WHITE } } else { fill(stops) }
        };
        let own = side(if colors.own.is_empty() { std::slice::from_ref(&colors.plain) } else { &colors.own }, OWN_TEXT);
        let other = (!colors.other.is_empty()).then(|| side(&colors.other, OTHER_TEXT));
        // The plain color of a theme can be another one than its bubbles are.
        let accent = if colors.own.is_empty() { colors.plain } else { own.stops[0] };
        let accent_ink = if contrast(own.ink, accent) >= NAMED { own.ink } else { fill(&[accent]).ink };
        let behind = colors.back.first().copied().unwrap_or(usual.ground);
        let bar = part(BAR, behind, behind);
        let bar_ink = named(BAR_TEXT, bar, better(&[bar]), READABLE);
        let bar_line = named(BAR_LINE, bar, over(bar_ink, bar, 180), READABLE);
        let bar_keys = named(BAR_KEYS, bar, accent, VISIBLE);
        // Its title says whether the theme is one of white or of black words, as long as those show on what is behind.
        let title = (colors.parts[BAR_TEXT] >> 24 >= 0x80).then(|| if luminance(colors.parts[BAR_TEXT]) > 0.18 { WHITE } else { BLACK })
            .filter(|ink| lowest(*ink, if colors.back.is_empty() { std::slice::from_ref(&bar) } else { &colors.back }) >= NAMED);
        let foot = part(BOX, behind, behind);
        let foot_ink = better(&[foot]);
        let field = part(FIELD, foot, over(foot_ink, foot, 20));
        let field_ink = better(&[field]);
        let quote = other.as_ref().map_or(usual.incoming, |other| other.stops[0]);
        Self {
            accent, accent_ink, bar, bar_ink, bar_line, bar_keys, foot, foot_ink, field, field_ink, quote,
            foot_line: legible(over(foot_ink, foot, 160), foot, READABLE),
            foot_keys: named(BOX_KEYS, foot, bar_keys, VISIBLE),
            field_hint: legible(over(field_ink, field, 160), field, READABLE),
            ground_ink: if let Some(title) = title { title } else if !colors.back.is_empty() { better(&colors.back) } else if usual.dark { WHITE } else { BLACK },
            // It lies over a background of any color, so its text goes by what the two make together.
            quote_ink: better(&[over(quote, behind, QUOTED)]),
            own, other, back: colors.back.clone(), picture: colors.picture.clone(),
        }
    }
}

/// Stands for a photo of the person's own until it is there. The photo is dimmed, and white words go on it.
pub const PHOTO_GROUND: u32 = 0x2a2a2a;

impl Worn {
    /// A chat with one color and no theme.
    pub fn plain(color: u32, usual: Usual) -> Self {
        let own = fill(&[color]);
        let colors = Colors { plain: own.stops[0], own: own.stops.clone(), ..Colors::default() };
        Self { accent_ink: own.ink, own, ..Self::new(&colors, usual) }
    }

    /// The same with a photo of the person's own behind the messages. The header and the message box stay as they are.
    pub fn over_photo(self) -> Self {
        Self { back: vec![PHOTO_GROUND], picture: String::new(), ground_ink: WHITE, quote_ink: better(&[over(self.quote, PHOTO_GROUND, QUOTED)]), ..self }
    }
}

/// Whether words of this color read on all of a background: there they keep it.
pub fn reads_on(ink: u32, back: &[u32]) -> bool { lowest(ink, back) >= READABLE }

/// The color of a gradient at this part of its way, 0 to 1.
pub fn along(stops: &[u32], part: f32) -> u32 {
    let Some(last) = stops.len().checked_sub(1).filter(|last| *last > 0) else { return stops.first().copied().unwrap_or(0) };
    let place = part.clamp(0., 1.) * last as f32;
    let at = (place as usize).min(last - 1);
    mix(stops[at], stops[at + 1], place - at as f32)
}

fn mix(a: u32, b: u32, part: f32) -> u32 {
    SHIFTS.into_iter().fold(0, |out, shift| {
        let (from, to) = ((a >> shift & 0xff) as f32, (b >> shift & 0xff) as f32);
        out | ((from + (to - from) * part).round() as u32) << shift
    })
}

/// A color this strong, of 255, over another.
pub fn over(color: u32, under: u32, strength: u32) -> u32 { mix(under & WHITE, color & WHITE, strength as f32 / 255.) }

/// These colors with the text that reads on all of them: white or the usual dark ink where either will do, and black on
/// the few mid colors that neither does. Where none does, the colors go towards black under white text, or towards
/// white under dark text, whichever changes them less.
fn fill(stops: &[u32]) -> Fill {
    let mut stops: Vec<u32> = stops.iter().map(|color| color & WHITE).collect();
    if let Some(ink) = [WHITE, INK, BLACK].into_iter().find(|ink| lowest(*ink, &stops) >= READABLE) { return Fill { stops, ink }; }
    let (darker, lighter) = (least(&stops, BLACK, WHITE), least(&stops, WHITE, INK));
    let (end, by, ink) = if darker <= lighter { (BLACK, darker, WHITE) } else { (WHITE, lighter, INK) };
    for stop in &mut stops { *stop = over(end, *stop, by); }
    Fill { stops, ink }
}

/// How far, 1 to 255, these colors must go towards `end` before `ink` reads on them all along.
fn least(stops: &[u32], end: u32, ink: u32) -> u32 {
    let (mut fails, mut reads) = (0, 255);
    while reads - fails > 1 {
        let half = (fails + reads) / 2;
        let moved: Vec<u32> = stops.iter().map(|stop| over(end, *stop, half)).collect();
        if lowest(ink, &moved) >= READABLE { reads = half } else { fails = half }
    }
    reads
}

/// White or black, whichever reads better over all of these.
pub fn better(stops: &[u32]) -> u32 { if lowest(WHITE, stops) >= lowest(BLACK, stops) { WHITE } else { BLACK } }

/// This color, moved towards white or black until it reaches this much on that ground.
fn legible(color: u32, ground: u32, enough: f64) -> u32 {
    let end = better(&[ground]);
    (0..=20).map(|step| over(end, color, 255 * step / 20)).find(|shade| contrast(*shade, ground) >= enough).unwrap_or(end)
}

/// The lowest contrast of a text along a gradient through these colors. Each stretch is walked in steps of at most one
/// level of any channel, and both corners of each step are judged: a screen may round each channel either way, and
/// every color it can show between two steps lies between them.
fn lowest(ink: u32, stops: &[u32]) -> f64 {
    let mut lowest = stops.first().map_or(21., |first| contrast(ink, *first));
    for pair in stops.windows(2) {
        let steps = SHIFTS.into_iter().map(|shift| (pair[0] >> shift & 0xff).abs_diff(pair[1] >> shift & 0xff)).max().unwrap_or(0).max(1);
        let mut before = pair[0];
        for step in 1..=steps {
            let next = mix(pair[0], pair[1], step as f32 / steps as f32);
            lowest = lowest.min(contrast(ink, corner(before, next, u32::min))).min(contrast(ink, corner(before, next, u32::max)));
            before = next;
        }
    }
    lowest
}

/// Of each channel the one of the two that this picks.
fn corner(a: u32, b: u32, pick: fn(u32, u32) -> u32) -> u32 { SHIFTS.into_iter().fold(0, |out, shift| out | pick(a >> shift & 0xff, b >> shift & 0xff) << shift) }

/// How well one reads on the other: 4.5 is enough for text, 3 for a picture.
pub fn contrast(a: u32, b: u32) -> f64 {
    let (one, two) = (luminance(a), luminance(b));
    (one.max(two) + 0.05) / (one.min(two) + 0.05)
}

fn luminance(color: u32) -> f64 {
    // Of each channel there are only so many.
    static LINEAR: std::sync::LazyLock<[f64; 256]> = std::sync::LazyLock::new(|| std::array::from_fn(|channel| {
        let part = channel as f64 / 255.;
        if part <= 0.04045 { part / 12.92 } else { ((part + 0.055) / 1.055).powf(2.4) }
    }));
    let part = |shift: u32| LINEAR[(color >> shift & 0xff) as usize];
    0.2126 * part(16) + 0.7152 * part(8) + 0.0722 * part(0)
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
    fn a_photo_goes_behind_a_color_and_behind_a_theme() {
        let usual = Usual { dark: false, ground: WHITE, incoming: 0xeff0f2 };
        let plain = Worn::plain(0x0060df, usual);
        assert_eq!((plain.accent, plain.accent_ink, plain.own.clone(), plain.bar, plain.back.len()), (0x0060df, WHITE, Fill { stops: vec![0x0060df], ink: WHITE }, WHITE, 0));
        let photo = plain.clone().over_photo();
        assert_eq!((photo.ground_ink, photo.back.as_slice(), photo.bar, photo.foot, &photo.own), (WHITE, &[PHOTO_GROUND][..], plain.bar, plain.foot, &plain.own));
        assert!(contrast(photo.quote_ink, over(photo.quote, PHOTO_GROUND, QUOTED)) >= 4.5);
        let side = "-16744193\t-65281,-256\t\t-526345,-1\thttps://p.example/x\t";
        let theme = Theme::read(&format!("42\tPale\t{side}\t{side}")).unwrap().worn(usual);
        let over = theme.clone().over_photo();
        assert_eq!((theme.ground_ink, over.ground_ink, over.picture.as_str(), over.bar, over.own), (BLACK, WHITE, "", theme.bar, theme.own));
    }

    #[test]
    fn a_gradient_goes_through_all_its_colors() {
        assert_eq!([0., 0.25, 0.5, 1., 2.].map(|part| along(&[0x000000, 0x0000ff, 0xffffff], part)), [0x000000, 0x000080, 0x0000ff, 0xffffff, 0xffffff]);
        assert_eq!(along(&[0x123456], 0.7), 0x123456);
    }

    /// Numbers that only look like chance, the same at every run.
    fn dice(seed: u64) -> impl FnMut(u32) -> u32 {
        let mut state = seed;
        move |sides| { state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); (state >> 33) as u32 % sides }
    }

    /// Every gradient that is used reads at every point, sampled here without the rule's own arithmetic.
    #[test]
    fn text_reads_at_every_point_of_every_gradient() {
        let mut dice = dice(7);
        let (mut kept, mut moved) = (0, 0);
        for trial in 0..300 {
            let base = dice(0x100_0000);
            let spread = if trial % 2 == 0 { 120 } else { 30 };
            let stops: Vec<u32> = (0..2 + dice(4)).map(|_| SHIFTS.into_iter().fold(0, |out, shift| {
                let channel = (base >> shift & 0xff) as i32 + dice(2 * spread + 1) as i32 - spread as i32;
                out | (channel.clamp(0, 255) as u32) << shift
            })).collect();
            let fill = fill(&stops);
            assert_eq!(fill.stops.len(), stops.len());
            if fill.stops == stops { kept += 1 } else {
                moved += 1;
                assert!([WHITE, INK, BLACK].iter().all(|ink| !reads_on(*ink, &stops)), "moved without need");
            }
            for point in 0..=400 { assert!(contrast(fill.ink, along(&fill.stops, point as f32 / 400.)) >= READABLE, "trial {trial} at {point}"); }
        }
        assert!(kept > 40 && moved > 40, "both answers were met: {kept} and {moved}");
        for _ in 0..500 { let one = dice(0x100_0000); assert_eq!(super::fill(&[one]).stops, [one], "one color is never changed"); }
    }

    /// A dark theme with a picture, as the server sent it: Messenger shows white words and light blue buttons.
    #[test]
    fn a_themes_own_colors_are_kept_a_little_under_the_limits() {
        let side = "-15238488\t-15238488\t-14601410\t-10323060\thttps://p.example/x\t-10323060,-1,-8336129,-8336129,-10326644,-8336129,-16777216,-1,-1";
        let worn = |dark| Theme::read(&format!("42\tSlate\t{side}\t{side}")).unwrap().worn(Usual { dark, ground: 0, incoming: 0x333334 });
        for worn in [worn(true), worn(false)] {
            assert_eq!((worn.bar, worn.bar_ink, worn.bar_keys, worn.foot, worn.foot_keys), (0x627b8c, WHITE, 0x80ccff, 0x626d8c, 0x80ccff));
            assert_eq!((worn.ground_ink, worn.back), (WHITE, vec![0x627b8c]));
        }
        // Our own messages are white where no color is named, here on the dark side of "Love"; on white they cannot be.
        let own = |fill: &str| { let side = format!("-57745\t{fill}\t-10213531\t\t\t"); Theme::read(&format!("42\tLove\t{side}\t{side}")).unwrap().worn(Usual { dark: true, ground: 0, incoming: 0x333334 }).own };
        assert_eq!(own("-55383,-57745"), Fill { stops: vec![0xff27a9, 0xff1e6f], ink: WHITE });
        assert_eq!(own("-1"), Fill { stops: vec![WHITE], ink: INK });
        // One that cannot be seen is still moved.
        let lost = Theme::read(&format!("42\tLost\t{0}\t{0}", side.replace("-10323060,-1,", "-10323060,-10323061,"))).unwrap();
        let worn = lost.worn(Usual { dark: true, ground: 0, incoming: 0x333334 });
        assert!(contrast(worn.bar_ink, worn.bar) >= NAMED && contrast(worn.ground_ink, 0x627b8c) >= VISIBLE);
    }

    /// Messenger's own "Default" is black in the dark, with a grey field.
    #[test]
    fn the_field_can_be_seen_on_a_black_message_box() {
        let look = |parts: &str, dark| { let side = format!("-15569409\t-15569409\t\t-16777216\t\t{parts}"); Look::of(&Theme::read(&format!("42\tDefault\t{side}\t{side}")).unwrap(), dark) };
        let named = look("-16777216,-1,-8355712,-15569409,-16777216,-12754433,-13619152,-1,-1", true);
        assert_eq!((named.foot, named.field), (Some(BLACK), Some(0x303030)));
        let unnamed = look("", true);
        assert!(unnamed.foot == Some(BLACK) && unnamed.field.is_some_and(|field| field > BLACK));
        assert_eq!(Look::plain(None, true).field, None);
    }

    #[test]
    fn a_line_that_does_not_read_is_no_theme() {
        let old = "-5\t-1,-2\t\t\t";
        let theme = Theme::read(&format!("7\tOld\t{old}\t{old}")).unwrap();
        assert!(theme.partial && theme.plain(false) == 0xfffffb);
        let many = vec!["-1"; 40].join(",");
        assert_eq!(Theme::read(&format!("7\tLong\t-5\t{many}\t\t\t\t{old}")).unwrap().light.own.len(), STOPS);
        for side in ["0\t\t\t\t", "-5\t1,x\t\t\t", "x\t\t\t\t"] { assert_eq!(Theme::read(&format!("7\tx\t{side}\t{old}")), None, "{side}"); }
    }
}
