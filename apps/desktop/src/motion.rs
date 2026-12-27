//! How things come up: short, eased out, and never in the way of the next click. All of it stands still
//! when motion is turned off in the system or in the preferences.

use crate::scale::px;
use gpui::{Animation, AnimationElement, AnimationExt, ElementId, SpringAnimation, SpringConfig, Styled, prelude::*};
use std::time::Duration;

/// For a small thing beside what was clicked, or a row.
pub const QUICK: Duration = Duration::from_millis(140);
/// For a whole panel or page.
pub const CALM: Duration = Duration::from_millis(220);
/// For what goes away: shorter than coming, since nobody waits to look at it.
pub const LEAVES: Duration = Duration::from_millis(100);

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

/// Whether the system asks for less motion, kept up to date while the app runs.
#[derive(Default)]
struct Asked { system: bool, person: bool }
impl gpui::Global for Asked {}

fn weigh(cx: &mut gpui::App, edit: impl FnOnce(&mut Asked)) {
    let asked = cx.default_global::<Asked>();
    edit(asked);
    let still = asked.system || asked.person;
    cx.set_reduce_motion(still);
}

/// The switch in the preferences.
pub fn person_asks(still: bool, cx: &mut gpui::App) { weigh(cx, |asked| asked.person = still); }

/// Follows the system's setting where the desktop has one.
#[cfg(target_os = "linux")]
pub fn follow_system(cx: &mut gpui::App) {
    use ashpd::desktop::settings::{ReducedMotion, Settings};
    use futures::StreamExt;
    cx.spawn(async move |cx| {
        let Ok(settings) = Settings::new().await else { return };
        // Asked for first, so that no change is missed between the two.
        let changes = settings.receive_reduced_motion_changed().await;
        let still = matches!(settings.reduced_motion().await, Ok(ReducedMotion::ReducedMotion));
        cx.update(|cx| weigh(cx, |asked| asked.system = still));
        let Ok(changes) = changes else { return };
        let mut changes = std::pin::pin!(changes);
        while let Some(now) = changes.next().await { cx.update(|cx| weigh(cx, |asked| asked.system = now == ReducedMotion::ReducedMotion)); }
    }).detach();
}
