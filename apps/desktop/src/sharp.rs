//! Pictures made smaller with care. The graphics card looks at only a few of the pixels when it shrinks a large
//! picture, so that hair and letters fray. Here every pixel counts, once for each size that is shown.

use crate::files;
use gpui::{App, Asset, ImageCacheError, ImageSource, Img, ImgResourceLoader, Pixels, RenderImage, Resource, Window, img};
use std::{future::Future, path::PathBuf, sync::Arc};

/// Large pictures come in steps of this many pixels, so that not every size of the window makes a new one.
const STEP: u32 = 128;

/// A file, and the room for it on the screen in real pixels. It fills that room, or fits into it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Shrunk { file: PathBuf, width: u32, height: u32, fills: bool }

/// The picture, or nothing for one that moves: GPUI shows that by itself.
type Made = Option<Arc<RenderImage>>;

impl Shrunk {
    fn new(file: PathBuf, (width, height): (Pixels, Pixels), fills: bool, window: &Window) -> Self {
        let real = |side: Pixels| { let side = (f32::from(side) * window.scale_factor()).round().max(1.) as u32; if fills || side < STEP * 3 { side } else { side.next_multiple_of(STEP) } };
        Self { file, width: real(width), height: real(height), fills }
    }

    /// Lets go of it, for one that was shown large.
    pub fn forget(&self, cx: &mut App) {
        if let Some(Some(made)) = cx.fetch_asset::<Self>(self) { cx.drop_image(made, None); }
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

/// Of this size on the screen. `kept` hears what was made.
fn made(file: PathBuf, size: (Pixels, Pixels), fills: bool, kept: impl Fn(Shrunk) + 'static) -> Img {
    let load = move |window: &mut Window, cx: &mut App| -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let shrunk = Shrunk::new(file.clone(), size, fills, window);
        kept(shrunk.clone());
        match window.use_asset::<Shrunk>(&shrunk, cx)? {
            Some(made) => Some(Ok(made)),
            None => window.use_asset::<ImgResourceLoader>(&Resource::Path(file.clone().into()), cx),
        }
    };
    img(ImageSource::Custom(Arc::new(load)))
}

/// Fills this much room; what is too much is cut off.
pub fn filling(file: PathBuf, width: Pixels, height: Pixels) -> Img { made(file, (width, height), true, |_| {}) }

/// Fits whole into this much room.
pub fn fitting(file: PathBuf, width: Pixels, height: Pixels, kept: impl Fn(Shrunk) + 'static) -> Img { made(file, (width, height), false, kept) }
