//! GIFs of encrypted chats. Messenger sends those as short films, so they are read picture by picture here, and
//! made here from a GIF.

pub use works::{Frames, write};

/// The most room that a film sent as a GIF may take.
pub const MOST: u64 = 8 * 1024 * 1024;

#[cfg(any(target_os = "linux", windows))]
mod works {
    use gstreamer::{self as gst, prelude::*};
    use gstreamer_app::{AppSink, AppSrc};
    use image::RgbaImage;
    use std::{path::Path, time::{Duration, Instant}};

    /// How long the next picture may take, and the end of a film that is made.
    const PATIENCE: Duration = Duration::from_secs(10);
    /// How long one picture of a film that is made stays, at 25 in a second.
    const BEAT: Duration = Duration::from_millis(40);
    /// What can make H.264. Which of them there is differs between systems.
    const MAKERS: [(&str, &str); 3] = [("x264enc", "x264enc bitrate=1000"), ("openh264enc", "openh264enc bitrate=1000000 ! h264parse"), ("vah264enc", "vah264enc bitrate=1000 ! h264parse")];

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

    /// Makes a film. All pictures are of the same size, with even sides.
    pub fn write(frames: impl Iterator<Item = (RgbaImage, Duration)>, to: &Path) -> Option<()> {
        gst::init().ok()?;
        let maker = MAKERS.iter().find(|maker| gst::ElementFactory::find(maker.0).is_some())?.1;
        let mut frames = frames.peekable();
        let (width, height) = frames.peek()?.0.dimensions();
        let pipe = gst::parse::launch(&format!("appsrc name=in format=time block=true max-bytes=8000000 caps=video/x-raw,format=RGBA,width={width},height={height},framerate=0/1 ! \
            videoconvert ! videorate ! video/x-raw,format=I420,framerate=25/1 ! {maker} ! mp4mux faststart=true ! filesink name=out")).ok()?.downcast::<gst::Pipeline>().ok()?;
        pipe.by_name("out")?.set_property("location", to.to_str()?);
        let into = pipe.by_name("in")?.downcast::<AppSrc>().ok()?;
        let mut make = || {
            pipe.set_state(gst::State::Playing).ok()?;
            let mut at = gst::ClockTime::ZERO;
            let mut push = |picture: RgbaImage, time: Duration| {
                let time = gst::ClockTime::try_from(time).ok()?;
                let mut buffer = gst::Buffer::from_slice(picture.into_raw());
                { let buffer = buffer.get_mut()?; buffer.set_pts(at); buffer.set_duration(time); }
                at += time;
                into.push_buffer(buffer).ok()
            };
            while let Some((picture, time)) = frames.next() {
                // The last one comes once more at its end, or it would be over at once.
                if frames.peek().is_none() && time > BEAT { push(picture.clone(), time - BEAT)?; push(picture, BEAT)?; } else { push(picture, time)?; }
            }
            into.end_of_stream().ok()?;
            let end = pipe.bus()?.timed_pop_filtered(gst::ClockTime::try_from(PATIENCE).ok()?, &[gst::MessageType::Eos, gst::MessageType::Error])?;
            (end.type_() == gst::MessageType::Eos).then_some(())
        };
        let made = make();
        let _ = pipe.set_state(gst::State::Null);
        made
    }
}

/// Elsewhere they show the still that came along.
#[cfg(not(any(target_os = "linux", windows)))]
mod works {
    use image::RgbaImage;
    use std::{path::Path, time::Duration};

    pub struct Frames;
    impl Frames { pub fn read(_: &Path, _: bool) -> Option<Self> { None } }
    impl Iterator for Frames { type Item = (RgbaImage, Duration); fn next(&mut self) -> Option<Self::Item> { None } }
    pub fn write(_: impl Iterator<Item = (RgbaImage, Duration)>, _: &Path) -> Option<()> { None }
}
