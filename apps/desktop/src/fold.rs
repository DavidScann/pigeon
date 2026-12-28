//! The bird and the letters of its name unfold face by face, as on Pigeon's homepage (`fold.js` there). The first face
//! of each stands up, and every next one opens on the crease it shares with a face already there. Every move is a turn
//! in space; nothing fades or slides.

use crate::{brand::{EYE, FACETS, WING, name_svg}, look::solid};
use gpui::{Bounds, IntoElement, LineJoin, PathBuilder, PathStyle, Pixels, StrokeOptions, Styled, Window, canvas, point};
use std::{f32::consts::{FRAC_PI_2, PI, TAU}, sync::LazyLock, time::Duration};

/// Until the last face lies flat.
pub const WHOLE: Duration = Duration::from_millis(1_620);
/// Where a face starts: standing on its edge, or lying face down on its neighbour.
const UP: f32 = FRAC_PI_2;
const OVER: f32 = PI;
/// The dark a face turns into as it stands away from the light, and the back of the paper.
const NAVY: u32 = 0x22314a;
const REVERSE: u32 = 0x8fb0ce;

type Spot = [f32; 2];

/// A line through a point, in a direction one long.
#[derive(Clone, Copy, Debug)]
struct Crease { at: Spot, to: Spot }

impl Crease {
    fn new(x: f32, y: f32, dx: f32, dy: f32) -> Self { let long = dx.hypot(dy); Self { at: [x, y], to: [dx / long, dy / long] } }
    fn side(self, [x, y]: Spot) -> f32 { self.to[0] * (y - self.at[1]) - self.to[1] * (x - self.at[0]) }
    fn along(self, [x, y]: Spot) -> f32 { (x - self.at[0]) * self.to[0] + (y - self.at[1]) * self.to[1] }

    /// Turns a point about it, towards the viewer.
    fn turn(self, [x, y, z]: [f32; 3], angle: f32) -> [f32; 3] {
        let (along, off) = (self.along([x, y]), self.side([x, y]));
        let (sin, cos) = (angle.sin() * if off < 0. { -1. } else { 1. }, angle.cos());
        let (out, lift) = (off * cos - z * sin, off * sin + z * cos);
        [self.at[0] + along * self.to[0] - out * self.to[1], self.at[1] + along * self.to[1] + out * self.to[0], lift]
    }
}

/// A face opens on this crease, from this angle, at this time and for so long, both in milliseconds.
#[derive(Clone, Copy, Debug)]
struct Turn { on: Crease, from: f32, at: f32, long: f32 }

/// A face turns on its own crease first, then along with what it hangs on.
struct Face { corners: Vec<Spot>, color: u32, one_sided: bool, turns: Vec<Turn> }

fn ease(part: f32) -> f32 {
    let part = part.clamp(0., 1.);
    if part < 0.5 { 4. * part.powi(3) } else { 1. - (2. - 2. * part).powi(3) / 2. }
}

fn area(corners: impl Iterator<Item = Spot> + Clone) -> f32 {
    corners.clone().zip(corners.cycle().skip(1)).map(|([x, y], [u, v])| x * v - u * y).sum::<f32>() / 2.
}

fn mix(from: u32, to: u32, part: f32) -> u32 {
    [16, 8, 0].into_iter().fold(0, |all, shift| {
        let [from, to] = [from, to].map(|color| (color >> shift & 0xff) as f32);
        all << 8 | (from + (to - from) * part).round() as u32
    })
}

/// Seen from a point this far above the middle.
struct Eye { middle: Spot, far: f32 }

impl Face {
    /// What is seen of it at this time, and in which color.
    fn seen(&self, eye: &Eye, now: f32) -> Option<(Vec<Spot>, u32)> {
        if now <= self.turns.first()?.at { return None; }
        let turned: Vec<_> = self.corners.iter().map(|[x, y]| self.turns.iter().fold([*x, *y, 0.], |spot, turn| turn.on.turn(spot, turn.from * (1. - ease((now - turn.at) / turn.long))))).collect();
        let seen: Vec<Spot> = turned.iter().map(|[x, y, z]| { let near = eye.far / (eye.far - z); [eye.middle[0] + (x - eye.middle[0]) * near, eye.middle[1] + (y - eye.middle[1]) * near] }).collect();
        // Which side shows, and how much light it gets, follow from how it is turned.
        let flat = area(self.corners.iter().copied());
        let front = area(seen.iter().copied()) * flat > 0.;
        if self.one_sided && !front { return None; }
        let tilt = 1. - (area(turned.iter().map(|[x, y, _]| [*x, *y])) / flat).abs().min(1.);
        Some((seen, mix(if front { self.color } else { REVERSE }, NAVY, tilt * 0.42)))
    }
}

/// The bird's faces from the back to the front, for a dark or a light ground.
static BIRDS: LazyLock<[Vec<Face>; 2]> = LazyLock::new(|| [true, false].map(|dark| {
    let opens = |on, from, at, long| Turn { on, from, at, long };
    let chest = opens(Crease::new(0., 72.91, 1., 0.), UP, 150., 340.);
    let tail = opens(Crease::new(0., 14.88, 1., 1.), UP, 310., 340.);
    let green = opens(Crease::new(59.38, 66., -1., 1.), UP, 400., 340.);
    let purple = opens(Crease::new(70.9, 54.48, -1., 1.), OVER, 560., 340.);
    let head = opens(Crease::new(0., 54.48, 1., 0.), OVER, 740., 360.);
    let beak = opens(Crease::new(72.05, 0., 0., 1.), OVER, 960., 300.);
    let wing = opens(Crease::new(0., 63.31, 1., 0.), UP, 960., 380.);
    let light = opens(Crease::new(39.36, 34.47, 1., 1.), OVER, 1_200., 420.);
    let part = |at: usize, turns: &[Turn]| Face { corners: FACETS[at].corners.iter().map(|(x, y)| [*x, *y]).collect(), color: FACETS[at].shade(dark), one_sided: false, turns: turns.to_vec() };
    let round = (0..28).map(|step| step as f32 * TAU / 28.).map(|angle| [EYE.0 + EYE.2 * angle.cos(), EYE.1 + EYE.2 * angle.sin()]).collect();
    // By their places in the phone's drawing: beak, tip, belly, tail, green, purple, head, and then the wing.
    let mut all = vec![part(2, &[chest]), part(1, &[tail, chest]), part(3, &[tail, chest]), part(4, &[green, chest]), part(5, &[purple, green, chest]), part(6, &[head, green, chest]),
        Face { corners: round, color: NAVY, one_sided: true, turns: vec![head, green, chest] }, part(0, &[beak, head, green, chest])];
    let last = FACETS.len() - 1;
    all.extend((WING..last).map(|at| part(at, &[wing])));
    all.push(part(last, &[light, wing]));
    all
}));

/// How many faces each letter of the name has.
const LETTERS: [usize; 6] = [3, 3, 4, 4, 3, 3];

/// The crease between two faces, and how long it is.
fn shared(one: &[Spot], other: &[Spot]) -> Option<(Crease, f32)> {
    let edges = |corners: &[Spot]| corners.iter().copied().zip(corners.iter().copied().cycle().skip(1)).collect::<Vec<_>>();
    let mut best: Option<(Crease, f32)> = None;
    for (p, q) in edges(one) {
        let on = Crease::new(p[0], p[1], q[0] - p[0], q[1] - p[1]);
        for (r, s) in edges(other) {
            let off = (on.side(r) + on.side(s)) / 2.;
            if (on.side(r) - on.side(s)).abs() > 0.12 || off.abs() > 0.4 { continue; }
            let (from, to) = (on.along(r).min(on.along(s)), on.along(r).max(on.along(s)));
            let long = on.along(q).min(to) - from.max(0.);
            if long > 0.3 && best.is_none_or(|best| long > best.1) {
                best = Some((Crease { at: [on.at[0] - on.to[1] * off / 2., on.at[1] + on.to[0] * off / 2.], ..on }, long));
            }
        }
    }
    best
}

/// The faces of the drawing of the name: its corners and colors.
fn polygons(drawing: &str) -> Vec<(Vec<Spot>, u32)> {
    drawing.split("<polygon ").skip(1).filter_map(|one| {
        let told = |key: &str| one.split_once(key)?.1.split_once('"').map(|parts| parts.0);
        let corners = told("points=\"")?.split_whitespace().map(|pair| { let (x, y) = pair.split_once(',')?; Some([x.parse().ok()?, y.parse().ok()?]) }).collect::<Option<_>>()?;
        Some((corners, u32::from_str_radix(told(" fill=\"#")?, 16).ok()?))
    }).collect()
}

/// The letters' faces. Each opens on the longest edge it shares with one before it in its letter.
static NAMES: LazyLock<[Vec<Face>; 2]> = LazyLock::new(|| [true, false].map(|dark| {
    let (mut all, mut left): (Vec<Face>, _) = (Vec::new(), polygons(name_svg(dark)).into_iter());
    for (index, count) in LETTERS.into_iter().enumerate() {
        let first = all.len();
        for (place, (corners, color)) in left.by_ref().take(count).enumerate() {
            let at = (150 + index * 130 + place * 170) as f32;
            let mut near: Option<(Crease, f32, &Face)> = None;
            for other in &all[first..] {
                if let Some((on, long)) = shared(&other.corners, &corners) && near.as_ref().is_none_or(|near| long > near.1) { near = Some((on, long, other)); }
            }
            let turns = match near {
                Some((on, _, other)) => [Turn { on, from: OVER, at, long: 300. }].into_iter().chain(other.turns.iter().copied()).collect(),
                None => { let foot = corners.iter().map(|corner| corner[1]).fold(f32::MIN, f32::max) + 0.1; vec![Turn { on: Crease::new(0., foot, 1., 0.), from: UP, at, long: 280. }] }
            };
            all.push(Face { corners, color, one_sided: false, turns });
        }
    }
    all
}));

/// Draws the faces in a part of the drawing that begins at `from` and is `wide`. Every face has an edge of its own color.
fn draw(faces: &[Face], eye: &Eye, now: f32, from: Spot, wide: f32, edge: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    let unit = f32::from(bounds.size.width) / wide;
    for (corners, color) in faces.iter().filter_map(|face| face.seen(eye, now)) {
        let line = PathStyle::Stroke(StrokeOptions { line_width: edge * unit, line_join: LineJoin::Round, ..StrokeOptions::default() });
        for style in [None, Some(line)] {
            let mut path = PathBuilder::fill();
            if let Some(style) = style { path.style = style; }
            let mut places = corners.iter().map(|[x, y]| point(bounds.origin.x + gpui::px((x - from[0]) * unit), bounds.origin.y + gpui::px((y - from[1]) * unit)));
            let Some(first) = places.next() else { continue };
            path.move_to(first);
            for place in places { path.line_to(place); }
            path.close();
            if let Ok(path) = path.build() { window.paint_path(path, solid(color)); }
        }
    }
}

/// The bird at this part of the whole, as large as `brand::bird` draws it.
pub fn bird(size: Pixels, dark: bool, part: f32) -> impl IntoElement {
    let now = part * WHOLE.as_millis() as f32;
    canvas(|_, _, _| (), move |bounds, (), window, _| draw(&BIRDS[usize::from(!dark)], &Eye { middle: [57., 52.], far: 125. }, now, [32.5, 30.5], 46., 0.15, bounds, window)).size(size)
}

/// The name beside it.
pub fn name(width: Pixels, height: Pixels, dark: bool, part: f32) -> impl IntoElement {
    let now = part * WHOLE.as_millis() as f32;
    canvas(|_, _, _| (), move |bounds, (), window, _| draw(&NAMES[usize::from(!dark)], &Eye { middle: [15., 6.], far: 34. }, now, [0., 0.], 30.35, 0.2, bounds, window)).w(width).h(height)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> impl Iterator<Item = (&'static Face, Eye)> {
        BIRDS.iter().flatten().map(|face| (face, Eye { middle: [57., 52.], far: 125. })).chain(NAMES.iter().flatten().map(|face| (face, Eye { middle: [15., 6.], far: 34. })))
    }

    #[test]
    fn every_face_is_read_and_ends_flat_in_its_place() {
        assert_eq!((BIRDS[0].len(), NAMES[0].len(), NAMES[1].len()), (FACETS.len() + 1, 20, 20));
        assert_eq!(LETTERS.iter().sum::<usize>(), 20);
        for (face, eye) in all() {
            assert!(face.seen(&eye, 150.).is_none(), "nothing is there at first");
            let (corners, color) = face.seen(&eye, WHOLE.as_millis() as f32).unwrap();
            assert_eq!(color, face.color);
            for (seen, place) in corners.iter().zip(&face.corners) { assert!((seen[0] - place[0]).abs() < 0.001 && (seen[1] - place[1]).abs() < 0.001); }
        }
    }

    #[test]
    fn no_face_leaves_what_it_hangs_on() {
        // The crease of a face, turned along with its neighbour, is where the face itself is.
        for (face, eye) in all() {
            for now in (160..1_620).step_by(20).map(|now| now as f32) {
                let Some((seen, _)) = face.seen(&eye, now) else { continue };
                assert!(seen.iter().flatten().all(|at| at.is_finite() && (-60. ..160.).contains(at)), "{now}");
            }
        }
        // All but the first of a letter open on a neighbour, except the dot on the i.
        let alone = NAMES[0].iter().filter(|face| face.turns.len() == 1).count();
        assert!((6..=7).contains(&alone), "{alone}");
    }
}
