//! The ground of a call: paper folded into a flower around the other person's picture, in the picture's own colors. The
//! picture also turns it, so everyone has their own, the same at every call. Colors are `0xRRGGBB`.

use crate::look::{READABLE, WHITE, contrast};
use std::f32::consts::{PI, TAU};

/// The folded sheet, to be drawn in this order: the ground, then every layer over the one before.
#[derive(Clone, Debug, PartialEq)]
pub struct Sheet {
    /// What is left between the flaps, and right for a menu too: white can be read on it.
    pub ground: u32,
    pub layers: Vec<Layer>,
}

/// One ring of flaps around the picture. It throws a shadow on what is under it, as far as `reach` from the middle.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub reach: f32,
    pub flaps: Vec<Flap>,
}

/// Half of a petal, up to the crease in its middle. Its color goes from the crease to the edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flap {
    /// The middle of the sheet, the shoulder and the tip.
    pub corners: [[f32; 2]; 3],
    /// Where on the crease the color begins; it ends at the shoulder.
    pub crease: [f32; 2],
    pub near: u32,
    pub far: u32,
}

/// Petals of one ring. Every other ring is turned by half a petal.
const PETALS: usize = 8;
/// How far each ring goes, in radii of the picture. The first goes past any corner of a phone.
const REACH: [f32; 4] = [10.5, 6., 3.4, 1.9];
/// Where a petal is widest, along its length, and how wide: more than its share, so that it lies over the next.
const SHOULDER: f32 = 0.74;
const WIDE: f32 = 0.6;
/// Light from the upper left, as on everything else on a screen.
const LIGHT: f32 = -0.7 * PI;
/// Contrast of white at the top, where there are only the phone's own signs, behind the words, and at the bottom.
const DEPTHS: [f64; 3] = [3.1, 5.2, 9.];
/// Least contrast of white over the words, for signs.
const SEEN: f64 = 3.;

/// The sheet for a screen this high, with the round picture's middle and radius.
pub fn fold(pixels: &[u32], height: f32, middle: [f32; 2], radius: f32) -> Sheet {
    let [first, second] = hues(pixels);
    let depths = [tone(first, DEPTHS[0]), tone(first, DEPTHS[1]), tone(second, DEPTHS[2])];
    let at = |y: f32| {
        let down = (y / height.max(1.)).clamp(0., 1.);
        if down < 0.48 { between(depths[0], depths[1], ((down - 0.12) / 0.36).max(0.)) } else { between(depths[1], depths[2], (down - 0.48) / 0.52) }
    };
    let step = TAU / PETALS as f32;
    let begin = pixels.iter().fold(0x811c_9dc5u32, |all, pixel| (all ^ pixel).wrapping_mul(0x0100_0193)) as f32 / u32::MAX as f32 * step;
    let point = |angle: f32, far: f32| [middle[0] + far * angle.cos(), middle[1] + far * angle.sin()];
    let layers = REACH.iter().enumerate().map(|(ring, reach)| {
        let reach = reach * radius;
        // Left halves first, then all right ones: so each petal lies over the next, all the way around.
        let flaps = [-1f32, 1.].into_iter().flat_map(|side| (0..PETALS).map(move |petal| (side, petal))).map(|(side, petal)| {
            let along = begin + (petal as f32 + (ring % 2) as f32 / 2.) * step;
            let (shoulder, tip) = (point(along + side * step * WIDE, reach * SHOULDER), point(along, reach));
            let down = (shoulder[1] + tip[1] + point(along, reach / 2.)[1]) / 3.;
            // The words are under the picture, where the folds are softer.
            let below = shoulder[1].max(tip[1]) > middle[1] + radius;
            let calm = 1. - 0.5 * ((down - middle[1]) / radius.max(1.) - 0.8).clamp(0., 1.);
            let light = (0.5 * (LIGHT - along - side * PI / 2.).cos() - 0.05) * 0.17;
            let edge = if side < 0. { -0.055 } else { 0.03 };
            let color = |more: f32| least(at(down).lit(more * calm), if below { READABLE } else { SEEN });
            Flap { corners: [middle, shoulder, tip], crease: point(along, reach * SHOULDER), near: color(light + 0.02), far: color(light + edge) }
        }).collect();
        Layer { reach, flaps }
    }).collect();
    Sheet { ground: least(depths[1].lit(-0.06), READABLE), layers }
}

/// A color as the eye has it (Oklab): how light it is, how strong, and which hue. Unlike with red, green and blue, one
/// can be changed without the others.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Seen { light: f32, strong: f32, hue: f32 }

impl Seen {
    fn of(color: u32) -> Self {
        let [r, g, b] = [16, 8, 0].map(|shift| {
            let channel = (color >> shift & 0xff) as f32 / 255.;
            if channel <= 0.04045 { channel / 12.92 } else { ((channel + 0.055) / 1.055).powf(2.4) }
        });
        let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let (a, b) = (1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s, 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s);
        Self { light: 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, strong: a.hypot(b), hue: b.atan2(a) }
    }

    /// As strong as a screen can show it at this lightness.
    fn color(self) -> u32 {
        let mut strong = self.strong;
        loop {
            let (a, b) = (strong * self.hue.cos(), strong * self.hue.sin());
            let l = (self.light + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
            let m = (self.light - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
            let s = (self.light - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
            let all = [4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s, -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s, -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s];
            if strong > 0. && all.iter().any(|one| !(-0.0005..=1.0005).contains(one)) { strong = (strong - 0.004).max(0.); continue; }
            return all.into_iter().fold(0, |out, one| {
                let one = one.clamp(0., 1.);
                let one = if one <= 0.003_130_8 { one * 12.92 } else { 1.055 * one.powf(1. / 2.4) - 0.055 };
                out << 8 | (one * 255.).round() as u32
            });
        }
    }

    /// Lighter or darker. What is lit is also a little stronger, where white would only make it pale.
    fn lit(self, more: f32) -> Self {
        Self { light: (self.light + more).clamp(0.08, 0.93), strong: self.strong * (1. + 0.6 * more.max(0.)), ..self }
    }
}

fn between(a: Seen, b: Seen, part: f32) -> Seen {
    let turn = (b.hue - a.hue + PI).rem_euclid(TAU) - PI;
    let mix = |a: f32, b: f32| a + (b - a) * part;
    // Two hues far apart would go through all others: they meet in the middle, paler.
    let apart = 1. - 0.5 * (turn.abs() / PI) * (1. - (2. * part - 1.).abs());
    Seen { light: mix(a.light, b.light), strong: mix(a.strong, b.strong) * apart, hue: a.hue + turn * part }
}

/// The hue at the lightness where white has this contrast.
fn tone(from: Seen, enough: f64) -> Seen {
    let mut tone = from;
    for part in 0..70 {
        tone.light = 0.8 - part as f32 / 100.;
        let hue = from.hue.to_degrees().rem_euclid(360.);
        // Yellow and orange go towards red as they get darker, as paint does; else they turn brown.
        let red = if (30. ..115.).contains(&hue) { (hue - 30.) * ((0.78 - tone.light) * 1.5).clamp(0., 1.) } else { 0. };
        tone.hue = (hue - red).to_radians();
        if contrast(WHITE, tone.color()) >= enough { break; }
    }
    tone
}

/// The color, darker where white could not be read on it.
fn least(mut color: Seen, enough: f64) -> u32 {
    while color.light > 0. && contrast(WHITE, color.color()) < enough { color.light -= 0.01; }
    color.color()
}

/// Steps of 15 degrees around the circle of hues.
const HUES: usize = 24;

/// The hue the picture has most of, and the next one that is another, or the same twice. Strong enough for paper,
/// also where the picture is pale; a picture without color stays grey.
fn hues(pixels: &[u32]) -> [Seen; 2] {
    let mut steps = [[0f32; 3]; HUES]; // How much there is of each, and its place on the circle summed up.
    for pixel in pixels {
        let seen = Seen::of(*pixel);
        if seen.strong < 0.035 { continue; }
        // A strong color is what one remembers of a picture, also where there is less of it.
        let much = seen.strong * seen.strong;
        let step = &mut steps[(seen.hue.rem_euclid(TAU) / TAU * HUES as f32) as usize % HUES];
        for (sum, one) in step.iter_mut().zip([1., seen.strong * seen.hue.cos(), seen.strong * seen.hue.sin()]) { *sum += much * one; }
    }
    // With its neighbours, since a color seldom keeps to one step.
    let around = |at: usize| (HUES - 1..=HUES + 1).fold([0f32; 3], |mut all, by| {
        for (sum, one) in all.iter_mut().zip(steps[(at + by) % HUES]) { *sum += one }
        all
    });
    let most = |far: &dyn Fn(usize) -> bool| (0..HUES).filter(|at| far(*at)).max_by(|a, b| around(*a)[0].total_cmp(&around(*b)[0])).unwrap_or(0);
    let first = most(&|_| true);
    // A few colored specks do not color a grey picture.
    if around(first)[0] <= pixels.len() as f32 * 0.0004 { return [Seen { light: 0.5, strong: 0.012, hue: -1.7 }; 2]; }
    let second = most(&|at| (3..=HUES - 3).contains(&at.abs_diff(first)));
    let second = if around(second)[0] > 0.3 * around(first)[0] { second } else { first };
    [first, second].map(|at| {
        let [much, a, b] = around(at);
        Seen { light: 0.5, strong: (a.hypot(b) / much * 2.1).clamp(0.13, 0.25), hue: b.atan2(a) }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::along;

    const MIDDLE: [f32; 2] = [180., 284.];

    fn sheet(pixels: &[u32]) -> Sheet { fold(pixels, 800., MIDDLE, 72.) }
    fn plain(color: u32) -> Sheet { sheet(&[color; 1024]) }

    #[test]
    fn white_can_be_read_on_all_of_it() {
        let mut state = 7u64;
        for _ in 0..60 {
            let mut few = || { state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407); (state >> 40) as u32 };
            let sheet = sheet(&[few(), few(), few()].repeat(100));
            assert!(contrast(WHITE, sheet.ground) >= READABLE);
            for flap in sheet.layers.iter().flat_map(|layer| &layer.flaps) {
                let words = flap.corners[1..].iter().any(|at| at[1] > MIDDLE[1] + 72.);
                for part in 0..=10 {
                    let color = along(&[flap.near, flap.far], part as f32 / 10.);
                    assert!(contrast(WHITE, color) >= if words { READABLE - 0.02 } else { SEEN - 0.02 }, "{color:06x}");
                }
            }
        }
    }

    #[test]
    fn it_has_the_colors_of_the_picture() {
        let top = |sheet: &Sheet| sheet.layers[0].flaps.iter().min_by(|a, b| a.corners[2][1].total_cmp(&b.corners[2][1])).unwrap().near;
        let channels = |color: u32| [color >> 16, color >> 8 & 0xff, color & 0xff];
        let [r, g, b] = channels(top(&plain(0xe9a066)));
        assert!(r > 200 && g * 4 < r * 3 && b < 90, "a pale orange becomes orange paper, not brown: {r} {g} {b}");
        let [r, _, b] = channels(top(&plain(0x3060d0)));
        assert!(b > r + 60, "blue");
        let mut grey = vec![0x808080; 1024];
        grey[0] = 0xff0000;
        for sheet in [sheet(&grey), sheet(&[])] {
            let [r, g, b] = channels(top(&sheet));
            assert!(r.max(g).max(b) - r.min(g).min(b) < 24, "a speck colors nothing: {r} {g} {b}");
        }
    }

    #[test]
    fn a_picture_is_folded_the_same_way_every_time_and_unlike_others() {
        assert_eq!(plain(0x3060d0), plain(0x3060d0));
        assert_ne!(plain(0x3060d0).layers[0].flaps[0].corners, plain(0x3060d1).layers[0].flaps[0].corners);
        let sheet = plain(0x3060d0);
        assert!(sheet.layers.iter().all(|layer| layer.flaps.len() == 2 * PETALS));
        assert!(sheet.layers.windows(2).all(|two| two[1].reach < two[0].reach) && sheet.layers.last().unwrap().reach * SHOULDER > 72., "seen all around the picture");
        assert!(fold(&[], 0., [0.; 2], 0.).layers.iter().flat_map(|layer| &layer.flaps).all(|flap| flap.corners.iter().flatten().all(|at| at.is_finite())));
    }

    #[test]
    fn a_color_comes_back_as_it_was() {
        for color in [0x000000, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0xe06800, 0x123456] {
            let back = Seen::of(color).color();
            assert!([0, 8, 16].iter().all(|shift| (color >> shift & 0xffu32).abs_diff(back >> shift & 0xff) <= 2), "{color:06x} {back:06x}");
        }
    }
}
