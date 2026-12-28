//! The bird and the name over the chat list, as on the phone. The bird's shapes are read from the phone's own
//! `PigeonView.java`, so that `tools/brand/pigeon.py` changes both.

use crate::{fold, parts::paint};
use crate::scale::px;
use gpui::{Animation, AnimationExt, Bounds, Context, IntoElement, PathBuilder, Pixels, Render, Rgba, Styled, Window, canvas, div, img, point, prelude::*, rgb};
use std::{f32::consts::PI, sync::{Arc, LazyLock}, time::{Duration, Instant}};

const VIEW: &str = include_str!("../../android-native/src/org/messengpui/nativeapp/PigeonView.java");
/// The wing's facets are the last ones.
pub const WING: usize = 7;
pub const EYE: (f32, f32, f32) = (64.66, 50.16, 2.11);
pub const FLAP: Duration = Duration::from_millis(780);

/// One flat piece of the folded paper: its color on black and on white, and its corners.
pub struct Facet { shades: [u32; 2], pub corners: Vec<(f32, f32)> }

impl Facet { pub fn shade(&self, dark: bool) -> u32 { self.shades[usize::from(!dark)] } }

pub static FACETS: LazyLock<Vec<Facet>> = LazyLock::new(|| VIEW.lines().filter_map(|line| facet(line.trim())).collect());

fn facet(line: &str) -> Option<Facet> {
    let mut parts = line.strip_prefix("{0x")?.strip_suffix("},")?.split(", ");
    let black = u32::from_str_radix(parts.next()?, 16).ok()?;
    let white = u32::from_str_radix(parts.next()?.strip_prefix("0x")?, 16).ok()?;
    let along: Vec<f32> = parts.map(|part| part.trim_end_matches('f').parse().ok()).collect::<Option<_>>()?;
    Some(Facet { shades: [black, white], corners: along.chunks_exact(2).map(|pair| (pair[0], pair[1])).collect() })
}

/// How far the wing is folded down at this part of a flap: three beats, each smaller than the last.
pub fn beat(at: f32) -> f32 { if at >= 1. { 0. } else { (1. - (at * 6. * PI).cos()) / 2. * (1. - 0.4 * at) } }

/// The bird without a ground, with its wing folded down this far.
pub fn bird(size: Pixels, dark: bool, beat: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |bounds: Bounds<Pixels>, (), window, _| {
        // The icon's units; the 46 around the pigeon itself.
        let unit = f32::from(bounds.size.width.min(bounds.size.height)) / 46.;
        let place = |x: f32, y: f32| point(bounds.origin.x + gpui::px((x - 32.5) * unit), bounds.origin.y + gpui::px((y - 30.5 - 2.5 * beat) * unit));
        let mut draw = |corners: &[(f32, f32)], color: Rgba| {
            let mut path = PathBuilder::fill();
            let Some((first, rest)) = corners.split_first() else { return };
            path.move_to(place(first.0, first.1));
            for corner in rest { path.line_to(place(corner.0, corner.1)); }
            path.close();
            if let Ok(path) = path.build() { window.paint_path(path, color); }
        };
        let shade = |facet: &Facet| rgb(facet.shade(dark));
        for facet in &FACETS[..WING] { draw(&facet.corners, shade(facet)); }
        let eye: Vec<_> = (0..32).map(|step| (step as f32 * PI / 16.).sin_cos()).map(|(sin, cos)| (EYE.0 + EYE.2 * cos, EYE.1 + EYE.2 * sin)).collect();
        draw(&eye, rgb(0x22314a));
        // The wing folds down over its lower edge.
        let (sin, cos) = (-8. * beat).to_radians().sin_cos();
        for facet in &FACETS[WING..] {
            let folded: Vec<_> = facet.corners.iter().map(|(x, y)| (x - 57., y - 62.)).map(|(x, y)| (57. + x * cos - y * sin, 62. + (x * sin + y * cos) * (1. - 0.7 * beat))).collect();
            draw(&folded, shade(facet));
        }
    }).size(size)
}

/// The drawing of the name in folded paper, for a dark or a light ground.
pub fn name_svg(dark: bool) -> &'static str { if dark { include_str!("../../../assets/brand/pigeon-name-on-black.svg") } else { include_str!("../../../assets/brand/pigeon-name-on-white.svg") } }

pub fn name(dark: bool) -> Arc<gpui::Image> {
    // Without a size of its own the drawing would be made 30 pixels wide and then stretched.
    static NAMES: LazyLock<[Arc<gpui::Image>; 2]> = LazyLock::new(|| [true, false].map(name_svg)
        .map(|drawing| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Svg, drawing.replacen("<svg ", "<svg width=\"182.1\" height=\"73.2\" ", 1).into_bytes()))));
    NAMES[usize::from(!dark)].clone()
}

/// The bird with the name beside it. It flaps when it is clicked, only for fun.
pub struct Mark {
    tall: f32,
    flapped: Option<(Instant, usize)>,
    folds: Folds,
}

/// Whether the bird and the name still have to unfold.
#[derive(Clone, Copy, PartialEq)]
enum Folds { Soon, Now, Done }

impl Mark {
    /// `unfolds` lets it come up as on the homepage, once it is seen.
    pub fn new(tall: f32, unfolds: bool) -> Self { Self { tall, flapped: None, folds: if unfolds { Folds::Soon } else { Folds::Done } } }
}

impl Render for Mark {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (dark, tall) = (paint(cx).dark, self.tall);
        let row = div().id("Pigeon").role(gpui::Role::Heading).aria_label("Pigeon").flex().items_center().gap(px(tall * 0.2));
        if self.folds == Folds::Soon {
            self.folds = if cx.reduce_motion() { Folds::Done } else { Folds::Now };
            if self.folds == Folds::Now {
                cx.spawn(async move |this: gpui::WeakEntity<Self>, cx: &mut gpui::AsyncApp| {
                    cx.background_executor().timer(fold::WHOLE + Duration::from_millis(50)).await;
                    let _ = this.update(cx, |this, cx| { this.folds = Folds::Done; cx.notify(); });
                }).detach();
            }
        }
        if self.folds == Folds::Now {
            return row.with_animation("unfolds", Animation::new(fold::WHOLE), move |this, part| this.child(fold::bird(px(tall), dark, part)).child(fold::name(px(tall * 2.), px(tall * 0.8), dark, part))).into_any_element();
        }
        let held = div().id("bird").size(px(tall)).flex_none().on_click(cx.listener(|this, _, _, cx| {
            if this.flapped.is_some_and(|(at, _)| at.elapsed() < FLAP) { return; }
            this.flapped = Some((Instant::now(), this.flapped.map_or(0, |(_, times)| times + 1)));
            cx.notify();
        }));
        let still = move |this: gpui::Stateful<gpui::Div>, beat| this.child(bird(px(tall), dark, beat));
        row.child(match self.flapped {
                Some((_, times)) => held.with_animation(("flap", times), Animation::new(FLAP), move |this, at| still(this, beat(at))).into_any_element(),
                None => still(held, 0.).into_any_element(),
            })
            .child(img(name(dark)).w(px(tall * 2.)).h(px(tall * 0.8))).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_phones_drawing_is_read_whole() {
        assert_eq!(FACETS.len(), VIEW.lines().filter(|line| line.trim().starts_with("{0x")).count());
        assert!(VIEW.contains(&format!("int WING = {WING};")) && VIEW.contains("circle(canvas, 0x22314A, 64.66f, 50.16f, 2.11f)"));
        assert!(FACETS.len() > WING && FACETS.iter().all(|facet| facet.corners.len() >= 3));
    }

    #[test]
    fn a_flap_starts_and_ends_with_the_wing_up() {
        assert!(beat(0.) < 0.001 && beat(1.) == 0. && beat(0.999) < 0.01 && beat(1. / 6.) > 0.9);
    }
}
