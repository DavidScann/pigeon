//! Pictures made smaller with care. The graphics card looks at only a few of the pixels when it shrinks a large
//! picture, so that hair and letters fray. Here every pixel counts, once for each size that is shown.

use crate::files;
use gpui::{App, Asset, Global, ImageCacheError, ImageSource, Img, ImgResourceLoader, Pixels, RenderImage, Resource, Window, img};
use std::{collections::HashMap, future::Future, path::{Path, PathBuf}, sync::Arc};

/// From this many pixels on, pictures come in steps, so that not every size of the window makes a new one.
const LARGE: u32 = 128;
const STEP: u32 = 32;

/// A file, and the room for it on the screen in real pixels. It fills that room, or fits into it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Shrunk { file: PathBuf, width: u32, height: u32, fills: bool }

/// The picture, or nothing for one that moves: GPUI shows that by itself.
type Made = Option<Arc<RenderImage>>;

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
        if let Some(Some(made)) = cx.fetch_asset::<Self>(self) {
            cx.default_global::<Last>().0.retain(|_, last| !Arc::ptr_eq(last, &made));
            cx.drop_image(made, None);
        }
        cx.remove_asset::<Self>(self);
    }
}

impl Asset for Shrunk {
    type Source = Self;
    type Output = Made;

    fn load(source: Self, _: &mut App) -> impl Future<Output = Made> + Send + 'static {
        async move {
            let mut picture = files::shrunk(&source.file, source.width, source.height, source.fills)?;
            // GPUI draws blue first.
            for pixel in picture.pixels_mut() { pixel.0.swap(0, 2); }
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
        }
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
            Some(made) => { cx.default_global::<Last>().0.insert(key, made.clone()); Some(Ok(made)) }
            None => window.use_asset::<ImgResourceLoader>(&Resource::Path(file.clone().into()), cx),
        }
    };
    img(ImageSource::Custom(Arc::new(load)))
}

/// Fills this much room; what is too much is cut off.
pub fn filling(file: PathBuf, width: Pixels, height: Pixels) -> Img { made(file, (width, height), true, |_| {}) }

/// Fits whole into this much room.
pub fn fitting(file: PathBuf, width: Pixels, height: Pixels, kept: impl Fn(Shrunk) + 'static) -> Img { made(file, (width, height), false, kept) }
