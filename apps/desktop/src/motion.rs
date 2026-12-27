//! How things come up: short, eased out, and never in the way of the next click. All of it stands still
//! when motion is turned off in the preferences.

use gpui::{Animation, AnimationElement, AnimationExt, ElementId, SpringAnimation, SpringConfig, Styled, prelude::*, px};
use std::time::Duration;

/// For a small thing beside what was clicked, or a row.
pub const QUICK: Duration = Duration::from_millis(140);
/// For a whole panel or page.
pub const CALM: Duration = Duration::from_millis(220);

pub fn eased(time: Duration) -> Animation { Animation::new(time).with_easing(gpui::ease_out_quint()) }

/// A switch or a progress line: quick, and without a bounce.
pub fn firm(to: f32) -> SpringAnimation<f32> { SpringAnimation::new(SpringConfig::new(520., 40., 1.)).to(to) }

pub trait Comes: Styled + IntoElement + Sized + 'static {
    /// Fades in while it moves from this far to its place. It runs once for as long as `id` is drawn.
    fn comes(self, id: impl Into<ElementId>, time: Duration, right: f32, down: f32) -> AnimationElement<Self> {
        self.with_animation(id, eased(time), move |this, part| {
            this.opacity(part).relative().left(px(right * (1. - part))).top(px(down * (1. - part)))
        })
    }
}

impl<T: Styled + IntoElement + 'static> Comes for T {}
