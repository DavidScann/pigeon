//! GIFs of encrypted chats. Messenger sends those as short films, so they are read picture by picture here.

pub use works::Frames;

/// The most room that a film sent as a GIF may take.
pub const MOST: u64 = 8 * 1024 * 1024;

#[cfg(target_os = "linux")]
mod works {
    use gstreamer::{self as gst, prelude::*};
    use gstreamer_app::AppSink;
    use image::RgbaImage;
    use std::{path::Path, time::{Duration, Instant}};

    /// How long the next picture may take.
    const PATIENCE: Duration = Duration::from_secs(10);
    /// The pictures of a film, and how long each stays.
    pub struct Frames { pipe: gst::Pipeline, out: AppSink }

    impl Frames {
        /// Of a film that somebody sent only H.264 is read, as nobody has pressed play.
        pub fn read(file: &Path, own: bool) -> Option<Self> {
            gst::init().ok()?;
            let only = if own { "" } else { "video/x-h264 ! " };
            let pipe = gst::parse::launch(&format!("filesrc name=in ! qtdemux name=parts parts.video_0 ! {only}decodebin ! videoflip video-direction=auto ! videoconvert ! videoscale ! \
                appsink name=out sync=false max-buffers=2 caps=video/x-raw,format=RGBA,width=[1,1920],height=[1,1920],pixel-aspect-ratio=1/1")).ok()?.downcast::<gst::Pipeline>().ok()?;
            pipe.by_name("in")?.set_property("location", file.to_str()?);
            let frames = Self { out: pipe.by_name("out")?.downcast().ok()?, pipe };
            frames.pipe.set_state(gst::State::Playing).ok()?;
            Some(frames)
        }
    }

    impl Iterator for Frames {
        type Item = (RgbaImage, Duration);

        fn next(&mut self) -> Option<Self::Item> {
            let (bus, began) = (self.pipe.bus()?, Instant::now());
            let sample = loop {
                if let Some(sample) = self.out.try_pull_sample(gst::ClockTime::from_mseconds(100)) { break sample; }
                if self.out.is_eos() || began.elapsed() > PATIENCE || bus.pop_filtered(&[gst::MessageType::Error]).is_some() { return None; }
            };
            let shape = sample.caps()?.structure(0)?;
            let (width, height) = (shape.get::<i32>("width").ok()?, shape.get::<i32>("height").ok()?);
            let buffer = sample.buffer()?;
            let time = buffer.duration().map_or(Duration::from_millis(40), Into::into);
            Some((RgbaImage::from_raw(width.try_into().ok()?, height.try_into().ok()?, buffer.map_readable().ok()?.to_vec())?, time))
        }
    }

    impl Drop for Frames { fn drop(&mut self) { let _ = self.pipe.set_state(gst::State::Null); } }
}

/// Elsewhere they show the still that came along.
#[cfg(not(target_os = "linux"))]
mod works {
    use image::RgbaImage;
    use std::{path::Path, time::Duration};

    pub struct Frames;
    impl Frames { pub fn read(_: &Path, _: bool) -> Option<Self> { None } }
    impl Iterator for Frames { type Item = (RgbaImage, Duration); fn next(&mut self) -> Option<Self::Item> { None } }
}
