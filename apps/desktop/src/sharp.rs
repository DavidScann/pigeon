//! Pictures made smaller with care. The graphics card looks at only a few of the pixels when it shrinks a large
//! picture, so that hair and letters fray. Here every pixel counts, once for each size that is shown.
//!
//! One that moves is shown picture by picture. The window is drawn again when the next one is due, and not each time
//! the screen could show another.

use crate::files;
use gpui::{App, Asset, EntityId, Global, ImageCacheError, ImageSource, Img, ImgResourceLoader, Pixels, RenderImage, Resource, Window, img};
use std::{collections::HashMap, future::Future, panic::{AssertUnwindSafe, catch_unwind}, path::{Path, PathBuf}, sync::Arc, time::{Duration, Instant}};

/// From this many pixels on, pictures come in steps, so that not every size of the window makes a new one.
const LARGE: u32 = 128;
const STEP: u32 = 32;

/// A file, and the room for it on the screen in real pixels. It fills that room, or fits into it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Shrunk { file: PathBuf, width: u32, height: u32, fills: bool }

#[derive(Clone)]
pub enum Made {
    Still(Arc<RenderImage>),
    Moves(Arc<Reel>),
    /// It cannot be read here. GPUI may.
    Not,
    /// What reads it gave up. GPUI would fall over it too.
    Broken,
}

/// The pictures of one that moves, and when each of them is over.
pub struct Reel { pictures: Vec<(Arc<RenderImage>, Duration)>, room: usize, began: Instant }

impl Reel {
    /// The one to show now, and how long it stays.
    fn at(&self, passed: Duration) -> (&Arc<RenderImage>, Duration) {
        let all = self.pictures[self.pictures.len() - 1].1;
        let passed = Duration::from_nanos((passed.as_nanos() % all.as_nanos().max(1)) as u64);
        let one = &self.pictures[self.pictures.partition_point(|one| one.1 <= passed).min(self.pictures.len() - 1)];
        (&one.0, one.1.saturating_sub(passed))
    }
}

/// What moving pictures may take together. Past it, those not seen for longest go.
const ROOM: usize = 96_000_000;
/// No more pictures than this in a second, all stickers of a chat together.
const BEAT: Duration = Duration::from_millis(33);

/// The moving pictures there are, by when they were seen last, and when each view is drawn next for them.
#[derive(Default)]
struct Moving { seen: HashMap<Shrunk, (Arc<Reel>, Instant)>, due: HashMap<EntityId, Instant> }
impl Global for Moving {}

/// The picture of the moment.
fn now(shrunk: &Shrunk, reel: &Arc<Reel>, window: &Window, cx: &mut App) -> Arc<RenderImage> {
    let time = Instant::now();
    let moving = cx.default_global::<Moving>();
    if moving.seen.insert(shrunk.clone(), (reel.clone(), time)).is_none() { clear(time, cx); }
    if cx.reduce_motion() { return reel.pictures[0].0.clone(); }
    let (picture, left) = reel.at(time - reel.began);
    if reel.pictures.len() > 1 { wake(window.current_view(), time + left.max(BEAT), cx); }
    picture.clone()
}

/// Draws this view again then, once for all that move in it. A window out of sight is not drawn, and so asks no more.
fn wake(view: EntityId, at: Instant, cx: &mut App) {
    let due = &mut cx.default_global::<Moving>().due;
    if due.get(&view).is_some_and(|due| *due <= at) { return; }
    due.insert(view, at);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(at.saturating_duration_since(Instant::now())).await;
        cx.update(|cx| {
            let due = &mut cx.default_global::<Moving>().due;
            if due.get(&view) == Some(&at) { due.remove(&view); cx.notify(view); }
        });
    }).detach();
}

/// Lets go of the moving pictures that are too many, but of none on the screen.
fn clear(time: Instant, cx: &mut App) {
    let seen = &mut cx.default_global::<Moving>().seen;
    let mut room: usize = seen.values().map(|one| one.0.room).sum();
    let mut old: Vec<(Shrunk, usize, Instant)> = seen.iter().filter(|one| time - one.1.1 > Duration::from_secs(2)).map(|(key, one)| (key.clone(), one.0.room, one.1)).collect();
    old.sort_by_key(|one| one.2);
    for (shrunk, size, _) in old {
        if room <= ROOM { break; }
        room -= size;
        shrunk.forget(cx);
    }
}

/// The copy of each file that was shown last, by whether it fills its room. It stays until one of the next size is made.
#[derive(Default)]
struct Last(HashMap<(PathBuf, bool), Arc<RenderImage>>);
impl Global for Last {}

impl Shrunk {
    fn new(file: PathBuf, (width, height): (Pixels, Pixels), fills: bool, window: &Window) -> Self {
        let real = |side: Pixels| { let side = (f32::from(side) * window.scale_factor()).round().max(1.) as u32; if side < LARGE { side } else { side.next_multiple_of(STEP) } };
        Self { file, width: real(width), height: real(height), fills }
    }

    /// Lets go of it, for one that was shown large.
    pub fn forget(&self, cx: &mut App) {
        match cx.fetch_asset::<Self>(self) {
            Some(Made::Still(made)) => {
                cx.default_global::<Last>().0.retain(|_, last| !Arc::ptr_eq(last, &made));
                cx.drop_image(made, None);
            }
            Some(Made::Moves(reel)) => {
                cx.default_global::<Moving>().seen.remove(self);
                for (picture, _) in &reel.pictures { cx.drop_image(picture.clone(), None); }
            }
            Some(Made::Not | Made::Broken) | None => {}
        }
        cx.remove_asset::<Self>(self);
    }
}

impl Asset for Shrunk {
    type Source = Self;
    type Output = Made;

    fn load(source: Self, _: &mut App) -> impl Future<Output = Made> + Send + 'static {
        // Anyone can send a picture, and none may end the app.
        async move { catch_unwind(AssertUnwindSafe(|| {
            // GPUI draws blue first.
            let drawn = |mut picture: image::RgbaImage| {
                for pixel in picture.pixels_mut() { pixel.0.swap(0, 2); }
                Arc::new(RenderImage::new(vec![image::Frame::new(picture)]))
            };
            let Shrunk { file, width, height, fills } = source;
            if let Some(picture) = files::shrunk(&file, width, height, fills) { return Made::Still(drawn(picture)); }
            let Some(reel) = files::reel(&file, width, height, fills) else { return Made::Not };
            let room = reel.iter().map(|one| one.0.as_raw().len()).sum();
            let mut over = Duration::ZERO;
            let pictures = reel.into_iter().map(|(picture, time)| { over += time; (drawn(picture), over) }).collect();
            Made::Moves(Arc::new(Reel { pictures, room, began: Instant::now() }))
        })).unwrap_or(Made::Broken) }
    }
}

/// `new` takes the place of `old`, which stays on show until the new one is ready.
pub fn replaced(old: &Path, new: &Path, cx: &mut App) {
    let last = &mut cx.default_global::<Last>().0;
    for fills in [true, false] {
        if let Some(shown) = last.remove(&(old.to_owned(), fills)) { last.entry((new.to_owned(), fills)).or_insert(shown); }
    }
}

/// Of this size on the screen. `kept` hears what was made.
fn made(file: PathBuf, size: (Pixels, Pixels), fills: bool, kept: impl Fn(Shrunk) + 'static) -> Img {
    let load = move |window: &mut Window, cx: &mut App| -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let shrunk = Shrunk::new(file.clone(), size, fills, window);
        kept(shrunk.clone());
        let key = (file.clone(), fills);
        let Some(made) = window.use_asset::<Shrunk>(&shrunk, cx) else { return cx.default_global::<Last>().0.get(&key).cloned().map(Ok) };
        match made {
            Made::Still(made) => { cx.default_global::<Last>().0.insert(key, made.clone()); Some(Ok(made)) }
            Made::Moves(reel) => Some(Ok(now(&shrunk, &reel, window, cx))),
            Made::Broken => Some(Err(ImageCacheError::Asset("broken picture".into()))),
            Made::Not => window.use_asset::<ImgResourceLoader>(&Resource::Path(file.clone().into()), cx),
        }
    };
    img(ImageSource::Custom(Arc::new(load)))
}

/// Fills this much room; what is too much is cut off.
pub fn filling(file: PathBuf, width: Pixels, height: Pixels) -> Img { made(file, (width, height), true, |_| {}) }

/// Fits whole into this much room.
pub fn fitting(file: PathBuf, width: Pixels, height: Pixels, kept: impl Fn(Shrunk) + 'static) -> Img { made(file, (width, height), false, kept) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moving_picture_goes_round() {
        let picture = |shade| Arc::new(RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_pixel(1, 1, image::Rgba([shade; 4])))]));
        let time = Duration::from_millis;
        let reel = Reel { pictures: vec![(picture(1), time(100)), (picture(2), time(150))], room: 8, began: Instant::now() };
        for (passed, one, left) in [(0, 0, 100), (99, 0, 1), (100, 1, 50), (149, 1, 1), (150, 0, 100), (420, 1, 30)] {
            let (shown, stays) = reel.at(time(passed));
            assert!(Arc::ptr_eq(shown, &reel.pictures[one].0) && stays == time(left), "after {passed} ms");
        }
    }
}
