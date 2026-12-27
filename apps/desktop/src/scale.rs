//! How large everything in the window is, as in a browser. All sizes go through `px` here, which stands in for GPUI's.

use gpui::{Pixels, Window};
use std::sync::atomic::{AtomicU32, Ordering};

const STEPS: [u32; 9] = [75, 80, 90, 100, 110, 125, 150, 175, 200];

static PERCENT: AtomicU32 = AtomicU32::new(100);

pub fn percent() -> u32 { PERCENT.load(Ordering::Relaxed) }

/// Takes the nearest step there is, whatever was kept.
pub fn set(percent: u32) { PERCENT.store(STEPS.into_iter().min_by_key(|step| step.abs_diff(percent)).unwrap_or(100), Ordering::Relaxed); }

/// One step larger or smaller, or the same at either end.
pub fn beside(percent: u32, larger: bool) -> u32 {
    if larger { STEPS.into_iter().find(|step| *step > percent) } else { STEPS.into_iter().rev().find(|step| *step < percent) }.unwrap_or(percent)
}

fn factor() -> f32 { percent() as f32 / 100. }

pub fn px(size: f32) -> Pixels { gpui::px(size * factor()) }

/// The size that `px` made this from.
pub fn sized(size: Pixels) -> f32 { f32::from(size) / factor() }

/// The window's width and height in the sizes that `px` takes.
pub fn room(window: &Window) -> (f32, f32) {
    let size = window.viewport_size();
    (sized(size.width), sized(size.height))
}

#[cfg(test)]
mod tests {
    use super::beside;

    #[test]
    fn steps_end_at_both_sides() {
        assert_eq!((beside(100, true), beside(100, false)), (110, 90));
        assert_eq!((beside(200, true), beside(75, false)), (200, 75));
        assert_eq!(beside(103, true), 110);
    }
}
