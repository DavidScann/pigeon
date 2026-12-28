//! ":3" and ":v" drawn as the faces Facebook has for them on the web. The text stays as it is, for copying and for others.
//! Unicode has no such faces, so they are drawn here, on a square of 64 units.

use gpui::{Bounds, HighlightStyle, IntoElement, PathBuilder, Pixels, Point, TextLayout, Window, canvas, point, prelude::*, px, quad, rgb, size};
use messenger_app::emoticons::{LENGTH, drawn};
use std::{f32::consts::PI, ops::Range};

/// As wide as a face and as many bytes as what it stands for, so that every place in the text stays where it is. It is not seen.
const STAND_IN: &str = "Ǆ";

/// The text to lay out, how its stand-ins look, and where they are, with whether it is the cat; none inside of these parts.
pub fn laid_out(text: &str, but: &[Range<usize>]) -> (String, Vec<(Range<usize>, HighlightStyle)>, Vec<(usize, bool)>) {
    let found: Vec<_> = drawn(text).into_iter().filter(|at| !but.iter().any(|part| part.contains(at))).map(|at| (at, text[at..].starts_with(":3"))).collect();
    let mut text = text.to_owned();
    for (at, _) in &found { text.replace_range(*at..at + LENGTH, STAND_IN); }
    let unseen = HighlightStyle { fade_out: Some(1.), ..Default::default() };
    (text, found.iter().map(|(at, _)| (*at..at + LENGTH, unseen)).collect(), found)
}

/// Draws the faces over a text that was laid out with letters of this size. Comes after the text.
pub fn faces(layout: TextLayout, found: Vec<(usize, bool)>, letters: Pixels) -> impl IntoElement {
    canvas(|_, _, _| {}, move |_, (), window, _| {
        let (side, row) = (letters * 1.2, layout.line_height());
        for (at, cat) in found {
            let (Some(from), Some(to)) = (layout.position_for_index(at), layout.position_for_index(at + LENGTH)) else { continue };
            let wide = if to.y == from.y { to.x - from.x } else { side };
            let at = point(from.x + (wide - side) / 2., from.y + (row - side) / 2.);
            if cat { smiling(at, side, window) } else { open(at, side, window) }
        }
    }).absolute().size_0()
}

/// A flat piece with these corners, on the square of 64 units.
fn piece(at: Point<Pixels>, side: Pixels, corners: impl Iterator<Item = (f32, f32)>, color: u32, window: &mut Window) {
    let mut path = PathBuilder::fill();
    for (number, (x, y)) in corners.enumerate() {
        let corner = point(at.x + side / 64. * x, at.y + side / 64. * y);
        if number == 0 { path.move_to(corner) } else { path.line_to(corner) }
    }
    path.close();
    if let Ok(path) = path.build() { window.paint_path(path, rgb(color)); }
}

/// The corners of an oval from one angle to another, which are parts of a turn.
fn oval(x: f32, y: f32, wide: f32, tall: f32, from: f32, to: f32) -> impl Iterator<Item = (f32, f32)> {
    (0..=48).map(move |step| (from + (to - from) * step as f32 / 48.) * 2. * PI).map(move |turn| (x + wide * turn.cos(), y + tall * turn.sin()))
}

/// Seen from the side, with its mouth wide open.
fn open(at: Point<Pixels>, side: Pixels, window: &mut Window) {
    let wedge = |x, y, radius| oval(x, y, radius, radius, 0.078, 0.9).chain([(x, y)]);
    piece(at, side, wedge(32., 32., 31.), 0xf2b632, window);
    piece(at, side, wedge(31., 30., 28.5), 0xffd766, window);
    for (x, y) in [(15.5, 27.), (31., 15.5)] { piece(at, side, oval(x, y, 4.5, 4.5, 0., 1.), 0x2b3440, window); }
}

fn smiling(at: Point<Pixels>, side: Pixels, window: &mut Window) {
    let unit = side / 64.;
    let place = |x: f32, y: f32| point(at.x + unit * x, at.y + unit * y);
    let mut round = |x: f32, y: f32, wide: f32, tall: f32, color: u32| {
        let bounds = Bounds::new(place(x - wide, y - tall), size(unit * wide * 2., unit * tall * 2.));
        window.paint_quad(quad(bounds, unit * wide.min(tall), rgb(color), px(0.), gpui::transparent_black(), Default::default()));
    };
    round(32., 32., 31., 31., 0xf2b632);
    round(32., 29.5, 28.5, 28.5, 0xffd766);
    // The ends of the mouth.
    round(18., 38., 1.7, 1.7, 0x2b3440);
    round(46., 38., 1.7, 1.7, 0x2b3440);
    for eye in [18., 46.] { piece(at, side, oval(eye, 23.5, 4.5, 6.5, 0., 1.), 0x2b3440, window); }
    let mut mouth = PathBuilder::stroke(unit * 3.4);
    mouth.move_to(place(18., 38.));
    mouth.cubic_bezier_to(place(32., 41.), place(18., 52.), place(32., 52.));
    mouth.cubic_bezier_to(place(46., 38.), place(32., 52.), place(46., 52.));
    if let Ok(mouth) = mouth.build() { window.paint_path(mouth, rgb(0x2b3440)); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stand_in_moves_nothing() {
        assert_eq!(STAND_IN.len(), LENGTH);
        let (text, marks, found) = laid_out("chào :3 bạn :v", &[]);
        assert_eq!((text.len(), marks[0].0.clone(), found), ("chào :3 bạn :v".len(), 6..8, vec![(6, true), (15, false)]));
        assert!(laid_out("@Mia :3 hi", &[0..7]).2.is_empty(), "a name stays as it is");
    }
}
