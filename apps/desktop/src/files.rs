//! Files on their way in and out: what they are, smaller copies to show and to send, and the folder of
//! those already fetched.

use crate::{data::Kind, loops};
use image::{DynamicImage, RgbaImage, ImageDecoder, ImageFormat, ImageReader, metadata::Orientation};
use serde_json::{Value, json};
use std::{path::{Path, PathBuf}, time::Duration};

/// No picture in a chat needs more than this many pixels on a side.
const SHOWN: u32 = 1200;
/// Fetched files kept, in bytes.
const KEPT: u64 = 600_000_000;
/// Messenger's limit for the small picture that goes along with a sealed photo.
const SMALL: usize = 32_768;

/// A name for a folder or file made from any key.
pub fn hashed(key: &str) -> String {
    let hash = key.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    format!("{hash:016x}")
}

/// What a file is, by its first bytes: its ending and its type.
pub fn known(head: &[u8]) -> Option<(&'static str, &'static str)> {
    let at = |from: usize, sign: &[u8]| head.get(from..from + sign.len()) == Some(sign);
    Some(match () {
        () if at(0, b"\xff\xd8\xff") => ("jpg", "image/jpeg"),
        () if at(0, b"\x89PNG") => ("png", "image/png"),
        () if at(0, b"GIF8") => ("gif", "image/gif"),
        () if at(0, b"RIFF") && at(8, b"WEBP") => ("webp", "image/webp"),
        () if at(4, b"ftypM4A") => ("m4a", "audio/mp4"),
        () if at(4, b"ftyp") => ("mp4", "video/mp4"),
        () if at(0, b"OggS") => ("ogg", "audio/ogg"),
        () if at(0, b"RIFF") && at(8, b"WAVE") => ("wav", "audio/wav"),
        () if at(0, b"fLaC") => ("flac", "audio/flac"),
        () if at(0, b"ID3") || [b"\xff\xfb", b"\xff\xfa", b"\xff\xf3", b"\xff\xf2"].iter().any(|sign| at(0, *sign)) => ("mp3", "audio/mpeg"),
        () if at(0, b"\xff\xf1") || at(0, b"\xff\xf9") => ("aac", "audio/aac"),
        () if at(0, b"\x1a\x45\xdf\xa3") => ("webm", "video/webm"),
        () if at(0, b"%PDF") => ("pdf", "application/pdf"),
        () => return None,
    })
}

fn head(file: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut bytes = Vec::new();
    let _ = std::fs::File::open(file).and_then(|file| file.take(64).read_to_end(&mut bytes));
    bytes
}

pub fn is_picture(file: &Path) -> bool { known(&head(file)).is_some_and(|known| known.1.starts_with("image/")) }

pub fn is_film(file: &Path) -> bool { known(&head(file)).is_some_and(|known| known.1.starts_with("video/")) }

pub fn is_sound(file: &Path) -> bool { known(&head(file)).is_some_and(|known| !known.1.starts_with("image/") && known.0 != "pdf") }

/// A picture, a sound or a film. Anything else is saved, never opened.
pub fn plays(file: &Path) -> bool { known(&head(file)).is_some_and(|(_, mime)| ["image/", "audio/", "video/"].iter().any(|kind| mime.starts_with(kind))) }

/// A type for a file that shows none in its first bytes.
fn by_name(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase().as_str() {
        "txt" | "log" | "md" => "text/plain",
        "zip" => "application/zip",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// A name from a message as one plain file name, so that it can never lead out of its folder.
pub fn safe_name(said: &str, kind: Kind, file: &Path) -> String {
    let clean: String = said.rsplit(['/', '\\']).next().unwrap_or_default().chars()
        .filter(|sign| !sign.is_control() && !matches!(sign, ':' | '*' | '?' | '"' | '<' | '>' | '|')).take(120).collect();
    let clean = clean.trim_matches([' ', '.']).to_owned();
    let ending = known(&head(file)).map(|known| known.0);
    match (clean.is_empty(), ending) {
        (true, ending) => format!("{}.{}", if kind.words().is_empty() { "File" } else { kind.words() }, ending.unwrap_or("bin")),
        // What the picture or sound really is, so that the system opens it with the right app.
        (false, Some(ending)) if kind != Kind::Document && !clean.to_ascii_lowercase().ends_with(ending) => format!("{clean}.{ending}"),
        _ => clean,
    }
}

/// A picture ready for a bubble.
#[derive(Clone, Debug, PartialEq)]
pub struct Still {
    pub file: PathBuf,
    pub width: u32,
    pub height: u32,
}

fn decode(file: &Path) -> Option<(DynamicImage, bool)> {
    let mut reader = ImageReader::open(file).ok()?.with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(20_000);
    limits.max_image_height = Some(20_000);
    limits.max_alloc = Some(400_000_000);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut picture = DynamicImage::from_decoder(decoder).ok()?;
    picture.apply_orientation(turn);
    Some((picture, turn != Orientation::NoTransforms))
}

/// How tall a picture is for its width.
pub fn shape(file: &Path) -> Option<f32> {
    let (width, height) = ImageReader::open(file).ok()?.with_guessed_format().ok()?.into_dimensions().ok()?;
    (width > 0).then(|| height as f32 / width as f32)
}

/// The picture as it is when it moves or is small enough, else a smaller copy beside it.
pub fn still(file: &Path) -> Option<Still> {
    let (ending, _) = known(&head(file))?;
    let (width, height) = ImageReader::open(file).ok()?.with_guessed_format().ok()?.into_dimensions().ok()?;
    if width == 0 || height == 0 { return None; }
    if ending == "gif" || ending == "webp" && moves(file) { return Some(Still { file: file.into(), width, height }); }
    let small = file.with_extension("small");
    if let Ok((width, height)) = ImageReader::open(&small).and_then(ImageReader::with_guessed_format).map_err(drop).and_then(|r| r.into_dimensions().map_err(drop)) {
        return Some(Still { file: small, width, height });
    }
    let (picture, turned) = decode(file)?;
    if !turned && width.max(height) <= SHOWN { return Some(Still { file: file.into(), width, height }); }
    let picture = if picture.width().max(picture.height()) > SHOWN { picture.resize(SHOWN, SHOWN, image::imageops::FilterType::Triangle) } else { picture };
    let format = if picture.color().has_alpha() { ImageFormat::Png } else { ImageFormat::Jpeg };
    let picture = if format == ImageFormat::Jpeg { DynamicImage::ImageRgb8(picture.into_rgb8()) } else { picture };
    let next = file.with_extension("small-next");
    picture.save_with_format(&next, format).ok()?;
    std::fs::rename(&next, &small).ok()?;
    Some(Still { file: small, width: picture.width(), height: picture.height() })
}

/// A GIF as it is, also one that is a film. Nothing for a film that cannot be read here.
pub fn moving(file: &Path) -> Option<Still> {
    if !is_film(file) { return still(file); }
    if std::fs::metadata(file).ok()?.len() > loops::MOST { return None; }
    let (width, height) = loops::Frames::read(file, false)?.next()?.0.dimensions();
    Some(Still { file: file.into(), width, height })
}

/// The whole picture, and a copy that stands upright where the camera lay on its side.
pub fn whole(file: &Path) -> Option<Still> {
    let mut decoder = ImageReader::open(file).ok()?.with_guessed_format().ok()?.into_decoder().ok()?;
    let ((width, height), turn) = (decoder.dimensions(), decoder.orientation().unwrap_or(Orientation::NoTransforms));
    drop(decoder);
    if turn == Orientation::NoTransforms { return Some(Still { file: file.into(), width, height }).filter(|_| width > 0 && height > 0); }
    let upright = file.with_extension("upright");
    let picture = decode(file)?.0.into_rgb8();
    let next = file.with_extension("upright-next");
    picture.save_with_format(&next, ImageFormat::Jpeg).ok()?;
    std::fs::rename(&next, &upright).ok()?;
    Some(Still { file: upright, width: picture.width(), height: picture.height() })
}

/// The picture no larger than this, cut to fill it all or whole. Nothing for one that moves.
pub fn shrunk(file: &Path, width: u32, height: u32, fills: bool) -> Option<RgbaImage> {
    let (ending, _) = known(&head(file))?;
    if ending == "gif" || ending == "webp" && moves(file) { return None; }
    Some(shrink(decode(file)?.0, width, height, fills))
}

fn shrink(picture: DynamicImage, width: u32, height: u32, fills: bool) -> RgbaImage {
    let filter = image::imageops::FilterType::Lanczos3;
    let small = if fills { picture.width() <= width || picture.height() <= height } else { picture.width() <= width && picture.height() <= height };
    if small { picture } else if fills { picture.resize_to_fill(width, height, filter) } else { picture.resize(width, height, filter) }.into_rgba8()
}

/// The most room that one moving picture takes in memory. Of a longer one some pictures are left out.
const REEL: usize = 48_000_000;

/// The pictures of a GIF or a WebP that moves, and how long each stays. Nothing for any other.
fn frames(file: &Path) -> Option<impl Iterator<Item = (RgbaImage, Duration)>> {
    use image::{AnimationDecoder, codecs::{gif::GifDecoder, webp::WebPDecoder}};
    let (ending, _) = known(&head(file))?;
    let open = || std::fs::File::open(file).ok().map(std::io::BufReader::new);
    let frames = match ending {
        "gif" => GifDecoder::new(open()?).ok().filter(|it| it.dimensions().0.max(it.dimensions().1) <= 4_096)?.into_frames(),
        "webp" if moves(file) => {
            let mut decoder = WebPDecoder::new(open()?).ok().filter(|it| it.dimensions().0.max(it.dimensions().1) <= 4_096)?;
            let _ = decoder.set_background_color(image::Rgba([0, 0, 0, 0]));
            decoder.into_frames()
        }
        _ => return None,
    };
    // What is broken further on still moves up to there.
    Some(frames.map_while(Result::ok).map(|frame| {
        let time = Duration::from(frame.delay());
        // Browsers take a time this short for one that was never set.
        (frame.into_buffer(), if time <= Duration::from_millis(10) { Duration::from_millis(100) } else { time })
    }))
}

/// Those of one that moves, a film too, no larger than this. Some are left out where they are too many.
pub fn reel(file: &Path, width: u32, height: u32, fills: bool) -> Option<Vec<(RgbaImage, Duration)>> {
    let frames: Box<dyn Iterator<Item = _>> = if is_film(file) { Box::new(loops::Frames::read(file, false)?) } else { Box::new(frames(file)?) };
    // Of all pictures every `step`th is kept, and stays for the others too.
    let (mut reel, mut step, mut count): (Vec<(RgbaImage, Duration)>, usize, usize) = (Vec::new(), 1, 0);
    for (picture, time) in frames {
        if count.is_multiple_of(step) {
            reel.push((shrink(DynamicImage::ImageRgba8(picture), width, height, fills), time));
            if reel.len() > 1 && reel.iter().map(|one| one.0.as_raw().len()).sum::<usize>() > REEL {
                step *= 2;
                let mut at = 0;
                let longer: Vec<Duration> = reel.chunks(2).map(|two| two.iter().map(|one| one.1).sum()).collect();
                reel.retain(|_| { at += 1; at % 2 == 1 });
                for (one, time) in reel.iter_mut().zip(longer) { one.1 = time; }
            }
        } else if let Some(last) = reel.last_mut() { last.1 += time; }
        count += 1;
    }
    (!reel.is_empty()).then_some(reel)
}

/// The picture as a PNG, which every app can paste.
pub fn png(file: &Path) -> Option<Vec<u8>> {
    let mut bytes = std::io::Cursor::new(Vec::new());
    let picture = if is_film(file) { loops::Frames::read(file, true)?.next()?.0.into() } else { decode(file)?.0 };
    picture.write_to(&mut bytes, ImageFormat::Png).ok()?;
    Some(bytes.into_inner())
}

/// Whether a WebP has more than one picture: its extended header says so.
fn moves(file: &Path) -> bool {
    use std::io::Read;
    let mut bytes = Vec::new();
    let _ = std::fs::File::open(file).and_then(|file| file.take(21).read_to_end(&mut bytes));
    bytes.get(12..16) == Some(b"VP8X") && bytes.get(20).is_some_and(|flags| flags & 2 != 0)
}

/// The longest side of a film made from a GIF, as on the phone.
const LOOP: u32 = 480;

/// A film of this GIF. What can be seen through becomes white, which a film cannot do.
fn filmed(gif: &Path, outbox: &Path) -> Option<PathBuf> {
    let to = outbox.join(format!("{:016x}.mp4", rand::random::<u64>()));
    let made = loops::write(frames(gif)?.map(|(picture, time)| {
        let small = shrink(DynamicImage::ImageRgba8(picture), LOOP, LOOP, false);
        let even = |side: u32| (side & !1).max(2);
        let mut ground = RgbaImage::from_pixel(even(small.width()), even(small.height()), image::Rgba([255; 4]));
        image::imageops::overlay(&mut ground, &small, 0, 0);
        (ground, time)
    }), &to);
    if made.is_some() && std::fs::metadata(&to).is_ok_and(|made| made.len() <= loops::MOST) { return Some(to); }
    let _ = std::fs::remove_file(&to);
    None
}

/// The largest file that an encrypted chat takes.
const MOST_SENT: u64 = 100_000_000;

/// A sound as a voice message, which is all that an encrypted chat plays. One that is Opus in Ogg stays as it is.
fn voiced(file: &Path, outbox: &Path) -> Option<Value> {
    let ready = head(file).get(28..36) == Some(b"OpusHead");
    let path = if ready { file.to_owned() } else { outbox.join(format!("{:016x}.ogg", rand::random::<u64>())) };
    let (seconds, bars) = crate::sounds::noted(file, (!ready).then_some(path.as_path()))?;
    // Hours of sound are more than can be sent. The file itself may be smaller.
    if !ready && std::fs::metadata(&path).ok()?.len() > MOST_SENT {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    let shape: Vec<u32> = std::iter::once(seconds).chain(bars.into_iter().map(u32::from)).collect();
    Some(json!({ "path": path, "name": format!("{}.ogg", file.file_stem()?.to_string_lossy()), "mime": "audio/ogg; codecs=opus", "voice": true, "shape": shape }))
}

/// What the core is told of a file to be sent. A photo gets its size and a small copy; one from a phone
/// that lies on its side is turned. In a sealed chat a film gets them too, and a GIF is sent as a film that
/// goes round, as Messenger does. A sound becomes a voice message there. `gif` says that a film is one.
pub fn outgoing(file: &Path, outbox: &Path, sealed: bool, gif: bool) -> Option<Value> {
    let name = file.file_name()?.to_string_lossy().into_owned();
    let mime = known(&head(file)).map_or_else(|| by_name(&name), |known| known.1);
    // Most programs begin a sound as they do a film.
    let mime = if mime == "video/mp4" && file.extension().is_some_and(|end| end.eq_ignore_ascii_case("m4a")) { "audio/mp4" } else { mime };
    if sealed && mime == "image/gif" {
        let mut out = outgoing(&filmed(file, outbox)?, outbox, true, true)?;
        out["name"] = format!("{}.mp4", file.file_stem()?.to_string_lossy()).into();
        return Some(out);
    }
    if sealed && mime.starts_with("audio/") && let Some(out) = voiced(file, outbox) { return Some(out); }
    let mut out = json!({ "path": file, "name": name, "mime": mime });
    if sealed && mime == "video/mp4" {
        out["gif"] = gif.into();
        if let Some((first, _)) = loops::Frames::read(file, true).and_then(|mut frames| frames.next()) {
            (out["width"], out["height"]) = (first.width().into(), first.height().into());
            if let Some(small) = thumbnail(&first.into(), outbox) { out["thumbnail"] = json!(small); }
        }
    }
    if mime == "image/gif" && let Some(still) = still(file) { (out["width"], out["height"]) = (still.width.into(), still.height.into()); }
    if mime.starts_with("image/") && mime != "image/gif" {
        let (picture, turned) = decode(file)?;
        if turned {
            let upright = outbox.join(format!("{:016x}.jpg", rand::random::<u64>()));
            DynamicImage::ImageRgb8(picture.to_rgb8()).save_with_format(&upright, ImageFormat::Jpeg).ok()?;
            out["path"] = json!(upright);
            out["mime"] = "image/jpeg".into();
        }
        out["width"] = picture.width().into();
        out["height"] = picture.height().into();
        if let Some(small) = thumbnail(&picture, outbox) { out["thumbnail"] = json!(small); }
    }
    Some(out)
}

/// What the core is told of a sticker sent as its picture, which has to be WebP.
pub fn sticker(file: &Path, outbox: &Path) -> Option<Value> {
    let (path, (width, height)) = if known(&head(file))?.1 == "image/webp" {
        (file.to_owned(), image::ImageReader::open(file).ok()?.with_guessed_format().ok()?.into_dimensions().ok()?)
    } else {
        let picture = decode(file)?.0;
        let picture = if picture.width().max(picture.height()) > 480 { picture.thumbnail(480, 480) } else { picture }.into_rgba8();
        let to = outbox.join(format!("{:016x}.webp", rand::random::<u64>()));
        picture.save_with_format(&to, ImageFormat::WebP).ok()?;
        (to, picture.dimensions())
    };
    Some(json!({ "path": path, "name": "sticker.webp", "mime": "image/webp", "width": width, "height": height, "sticker": true }))
}

/// A copy of a picture, no larger than this and without what a camera notes in it.
pub fn smaller(file: &Path, folder: &Path, side: u32) -> Option<PathBuf> {
    let to = folder.join(format!("{:016x}.jpg", rand::random::<u64>()));
    let picture = decode(file)?.0;
    (if picture.width().max(picture.height()) > side { picture.thumbnail(side, side) } else { picture }).into_rgb8().save(&to).ok().map(|()| to)
}

fn thumbnail(picture: &DynamicImage, outbox: &Path) -> Option<PathBuf> {
    let to = outbox.join(format!("{:016x}.thumb.jpg", rand::random::<u64>()));
    for edge in [320, 200, 100] {
        let mut bytes = std::io::Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(picture.thumbnail(edge, edge).into_rgb8()).write_to(&mut bytes, ImageFormat::Jpeg).ok()?;
        if bytes.get_ref().len() <= SMALL { return std::fs::write(&to, bytes.get_ref()).ok().map(|()| to); }
    }
    None
}

/// Lets go of the files not used for longest, until the rest fits.
pub fn tidy(folder: &Path) {
    let mut found = Vec::new();
    for home in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        for file in std::fs::read_dir(home.path()).into_iter().flatten().flatten() {
            if let Ok(data) = file.metadata() { found.push((data.accessed().or(data.modified()).ok(), data.len(), file.path())); }
        }
    }
    let mut total: u64 = found.iter().map(|file| file.1).sum();
    found.sort();
    for (_, size, file) in found {
        if total <= KEPT { break; }
        if std::fs::remove_file(file).is_ok() { total -= size; }
    }
}

pub fn size_words(bytes: i64) -> String {
    match bytes {
        ..1_000 => format!("{bytes} B"),
        ..1_000_000 => format!("{} kB", bytes / 1_000),
        ..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);
    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("pigeon-files-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder { fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.0); } }

    #[test]
    fn a_name_never_leads_out_of_its_folder() {
        let folder = Folder::new("name");
        let photo = folder.0.join("x");
        std::fs::write(&photo, b"\xff\xd8\xff\xe0 and more").unwrap();
        for (said, kind, name) in [("../../etc/passwd", Kind::Document, "passwd"), ("..", Kind::Document, "File.jpg"), ("a\\b:c.txt", Kind::Document, "bc.txt"),
            ("", Kind::Image, "Photo.jpg"), ("holiday", Kind::Image, "holiday.jpg"), ("holiday.jpg", Kind::Image, "holiday.jpg")] {
            assert_eq!(safe_name(said, kind, &photo), name, "{said}");
        }
    }

    #[test]
    fn a_sticker_is_sent_as_webp() {
        let folder = Folder::new("sticker");
        let still = folder.0.join("still.sticker");
        image::RgbaImage::from_pixel(600, 300, image::Rgba([9, 8, 7, 0])).save_with_format(&still, ImageFormat::Png).unwrap();
        let out = sticker(&still, &folder.0).unwrap();
        assert_eq!((&out["mime"], &out["width"], &out["height"], &out["sticker"]), (&json!("image/webp"), &json!(480), &json!(240), &json!(true)));
        let made = PathBuf::from(out["path"].as_str().unwrap());
        assert_eq!(decode(&made).unwrap().0.into_rgba8().get_pixel(3, 3).0[3], 0, "the ground stays clear");
        assert_eq!(sticker(&made, &folder.0).unwrap()["path"], json!(made), "one that is WebP goes as it is");
        std::fs::write(&still, b"no picture").unwrap();
        assert!(sticker(&still, &folder.0).is_none());
    }

    #[test]
    fn a_large_photo_is_shown_smaller_and_sent_whole() {
        let folder = Folder::new("photo");
        let file = folder.0.join("photo.jpg");
        DynamicImage::new_rgb8(3000, 1500).save(&file).unwrap();
        let shown = still(&file).unwrap();
        assert_eq!((shown.width, shown.height), (1200, 600));
        assert_ne!(shown.file, file);
        assert_eq!(still(&file).unwrap(), shown, "made once");
        let out = outgoing(&file, &folder.0, true, false).unwrap();
        assert_eq!((&out["path"], &out["mime"], &out["width"]), (&json!(file), &json!("image/jpeg"), &json!(3000)));
        assert!(std::fs::metadata(out["thumbnail"].as_str().unwrap()).unwrap().len() <= SMALL as u64);
        let small = folder.0.join("small.png");
        DynamicImage::new_rgba8(30, 20).save(&small).unwrap();
        assert_eq!(still(&small).unwrap(), Still { file: small, width: 30, height: 20 });
        std::fs::write(&file, b"no picture").unwrap();
        assert_eq!((still(&file), outgoing(&file, &folder.0, true, false).unwrap()["mime"].as_str()), (None, Some("application/octet-stream")));
    }

    #[test]
    fn a_small_copy_counts_every_pixel() {
        let folder = Folder::new("small-copy");
        let file = folder.0.join("lines.png");
        // Fine lines are gray from afar, never black or white.
        RgbaImage::from_fn(100, 100, |x, _| image::Rgba([if x % 2 == 0 { 0 } else { 255 }, 0, 0, 255])).save(&file).unwrap();
        let small = shrunk(&file, 28, 28, true).unwrap();
        assert_eq!(small.dimensions(), (28, 28));
        assert!(small.pixels().all(|pixel| (90..165).contains(&pixel.0[0])));
        assert_eq!(shrunk(&file, 50, 20, true).unwrap().dimensions(), (50, 20));
        assert_eq!(shrunk(&file, 50, 20, false).unwrap().dimensions(), (20, 20));
        assert_eq!(shrunk(&file, 300, 300, true).unwrap().dimensions(), (100, 100), "never larger");
    }

    #[test]
    fn a_photo_is_copied_whole_as_a_png() {
        let folder = Folder::new("copied");
        let file = folder.0.join("wide.jpg");
        DynamicImage::new_rgb8(3000, 1500).save(&file).unwrap();
        assert_eq!(whole(&file), Some(Still { file: file.clone(), width: 3000, height: 1500 }));
        let bytes = png(&file).unwrap();
        assert_eq!(known(&bytes), Some(("png", "image/png")));
        let read = image::load_from_memory(&bytes).unwrap();
        assert_eq!((read.width(), read.height()), (3000, 1500));
        assert_eq!(png(&folder.0.join("gone.jpg")), None);
    }

    #[test]
    fn a_picture_that_moves_keeps_its_time() {
        let folder = Folder::new("reel");
        let file = folder.0.join("moving");
        let frame = |shade, time| image::Frame::from_parts(RgbaImage::from_pixel(64, 32, image::Rgba([shade, 0, 0, 255])), 0, 0, image::Delay::from_numer_denom_ms(time, 1));
        image::codecs::gif::GifEncoder::new(std::fs::File::create(&file).unwrap()).encode_frames([frame(10, 100), frame(120, 200), frame(240, 0)]).unwrap();
        let reel = reel(&file, 16, 16, false).unwrap();
        assert_eq!(reel.iter().map(|one| (one.0.dimensions(), one.1.as_millis())).collect::<Vec<_>>(), [((16, 8), 100), ((16, 8), 200), ((16, 8), 100)]);
        assert!(reel[0].0.get_pixel(3, 3).0[0] < reel[2].0.get_pixel(3, 3).0[0]);
        assert!(shrunk(&file, 16, 16, false).is_none());
    }

    /// Needs what GStreamer makes H.264 with.
    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn the_player_reads_a_local_film_and_replays_it() {
        use crate::film::{Signal, works::Works};
        use std::time::Instant;

        let folder = Folder::new("play");
        let path = folder.0.join("café 100% #1.mp4");
        let frames = [0, 100, 240].into_iter().map(|shade| {
            (RgbaImage::from_pixel(128, 96, image::Rgba([shade, 0, 0, 255])), Duration::from_millis(200))
        });
        loops::write(frames, &path).unwrap();
        let (send, mut events) = futures::channel::mpsc::unbounded();
        let player = Works::start(&path, send).unwrap();
        for pass in 0..2 {
            if pass == 1 {
                player.play(false);
                player.go(0., true);
                player.play(true);
            }
            let start = Instant::now();
            let mut red = false;
            loop {
                assert!(start.elapsed() < Duration::from_secs(10), "player timed out");
                match events.try_recv() {
                    Ok(Signal::Broken) => panic!("playback failed"),
                    Ok(Signal::Picture) => {
                        let picture = player.picture().unwrap();
                        let bytes = picture.as_bytes(0).unwrap();
                        red |= bytes[2] > 190 && bytes[0] < 40;
                    }
                    Ok(Signal::Ended) => break,
                    _ => std::thread::sleep(Duration::from_millis(5)),
                }
            }
            assert!(red);
            assert!((0.5..0.7).contains(&player.place().1.unwrap()));
        }
    }

    #[test]
    fn a_gif_is_a_film_in_a_sealed_chat_and_keeps_moving() {
        let folder = Folder::new("loop");
        let file = folder.0.join("round.gif");
        let frame = |shade, time| image::Frame::from_parts(RgbaImage::from_pixel(65, 33, image::Rgba([shade, shade, shade, 255])), 0, 0, image::Delay::from_numer_denom_ms(time, 1));
        image::codecs::gif::GifEncoder::new(std::fs::File::create(&file).unwrap()).encode_frames([frame(10, 200), frame(120, 200), frame(240, 400)]).unwrap();

        let plain = outgoing(&file, &folder.0, false, true).unwrap();
        assert_eq!((&plain["path"], &plain["mime"], &plain["gif"], &plain["width"]), (&json!(file), &json!("image/gif"), &Value::Null, &json!(65)));

        let sealed = outgoing(&file, &folder.0, true, false).unwrap();
        assert_eq!((&sealed["name"], &sealed["mime"], &sealed["gif"], &sealed["width"], &sealed["height"]), (&json!("round.mp4"), &json!("video/mp4"), &json!(true), &json!(64), &json!(32)));
        assert!(sealed["thumbnail"].is_string());
        let film = PathBuf::from(sealed["path"].as_str().unwrap());
        assert_eq!(moving(&film), Some(Still { file: film.clone(), width: 64, height: 32 }));
        let reel = reel(&film, 32, 32, false).unwrap();
        let long: Duration = reel.iter().map(|one| one.1).sum();
        assert!((750..=850).contains(&long.as_millis()), "{long:?}");
        let shade = |at: usize| reel[at].0.get_pixel(5, 5).0[0];
        assert!(reel[0].0.dimensions() == (32, 16) && shade(0) < 40 && (90..150).contains(&shade(reel.len() * 3 / 8)) && shade(reel.len() - 1) > 210);
        assert_eq!(outgoing(&film, &folder.0, false, true).unwrap()["gif"], Value::Null, "an ordinary chat knows no such film");
        std::fs::write(&film, b"\0\0\0\x20ftypisom and nothing more").unwrap();
        assert_eq!(moving(&film), None);
    }

    #[cfg(any(target_os = "linux", windows))]
    #[test]
    fn a_song_is_a_voice_message_in_a_sealed_chat() {
        let folder = Folder::new("song");
        let file = folder.0.join("my song.wav");
        // Two and a half seconds, loud in the second half, in stereo.
        let samples: Vec<u8> = (0..110_250_u32).flat_map(|at| { let one = ((f64::from(at) / 16.).sin() * if at < 55_125 { 3_000. } else { 24_000. }) as i16; [one, one] }).flat_map(i16::to_le_bytes).collect();
        let mut wav = b"RIFF".to_vec();
        wav.extend((64 + samples.len() as u32).to_le_bytes());
        wav.extend(b"WAVEfmt \x10\0\0\0\x01\0\x02\0");
        wav.extend(44_100_u32.to_le_bytes());
        wav.extend(176_400_u32.to_le_bytes());
        wav.extend(b"\x04\0\x10\0LIST\x14\0\0\0INFOINAM\x08\0\0\0A title\0data");
        wav.extend((samples.len() as u32).to_le_bytes());
        wav.extend(samples);
        std::fs::write(&file, wav).unwrap();
        let plain = outgoing(&file, &folder.0, false, false).unwrap();
        assert_eq!((&plain["path"], &plain["mime"], &plain["voice"]), (&json!(file), &json!("audio/wav"), &Value::Null), "an ordinary chat plays it as it is");

        let sealed = outgoing(&file, &folder.0, true, false).unwrap();
        assert_eq!((&sealed["name"], &sealed["mime"], &sealed["voice"]), (&json!("my song.ogg"), &json!("audio/ogg; codecs=opus"), &json!(true)));
        let shape: Vec<u64> = sealed["shape"].as_array().unwrap().iter().map(|one| one.as_u64().unwrap()).collect();
        assert_eq!(shape[0], 3);
        assert!(shape.len() > 20 && shape.len() <= 65 && shape[2] < 25 && shape[shape.len() - 2] > 90, "{shape:?}");
        let made = PathBuf::from(sealed["path"].as_str().unwrap());
        assert!(is_sound(&made) && std::fs::metadata(&made).unwrap().len() < 100_000);
        assert!(!std::fs::read(&made).unwrap().windows(7).any(|part| part == b"A title"), "what it says of itself stays here");
        let again = outgoing(&made, &folder.0, true, false).unwrap();
        assert_eq!((&again["path"], &again["shape"][0]), (&json!(made), &json!(3)), "one that is ready goes as it is");

        let phone = folder.0.join("phone.m4a");
        std::fs::write(&phone, b"\0\0\0\x18ftypmp42 and so on").unwrap();
        assert_eq!(outgoing(&phone, &folder.0, false, false).unwrap()["mime"], "audio/mp4", "not a film");

        let broken = folder.0.join("broken.mp3");
        std::fs::write(&broken, b"ID3 and nothing more").unwrap();
        let out = outgoing(&broken, &folder.0, true, false).unwrap();
        assert_eq!((&out["name"], &out["voice"]), (&json!("broken.mp3"), &Value::Null), "what cannot be read goes as a file");
    }
}
