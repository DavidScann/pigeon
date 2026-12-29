//! Pictures and a theme for the made-up inbox. Only in builds for screenshots.

use crate::{data::{Kind, Message}, files::{self, hashed}, look::Theme, shelf::Shown, stories::{Card, Person, Sort}};
use image::{Rgb, RgbImage};
use std::path::{Path, PathBuf};

/// A theme from its own bubbles and its ground, in the light and in the dark.
fn theme(id: i64, name: &str, own: &str, light: &str, dark: &str) -> Theme {
    let color = |hex: &str| (i64::from_str_radix(hex, 16).expect("a color") - 0x1000000).to_string();
    let colors = |all: &str| all.split(' ').map(color).collect::<Vec<_>>().join(",");
    let side = |back: &str| format!("{}\t{}\t\t{}\t\t0,0,0,0,0,0,0,0,0", colors(own).split(',').next().unwrap_or_default(), colors(own), colors(back));
    Theme::read(&format!("{id}\t{name}\t{}\t{}", side(light), side(dark))).expect("a whole line")
}

pub fn themes() -> Vec<Theme> {
    [
        ("Dusk", "6600ff 9933ff ee5c99", "ebebfb f0e4f4 ffecd3", "17173c 262744 402d59"), ("Meadow", "1f7a4d 3c9d5b", "e9f6ec f8fbe8", "10231a 1d3324"),
        ("Tide", "0b63b8 0a8fa8", "e4f2fb e2f7f4", "0c1c2c 0f2f38"), ("Ember", "b3410a c9512b 8f1d4f", "fdeee4 fbe3ea", "2a1410 331326"), ("Slate", "4a5568 2d3748", "eef1f5 e2e7ee", "181c23 222833"),
    ].into_iter().enumerate().map(|(at, (name, own, light, dark))| theme(if at == 0 { 9 } else { 20 + at as i64 }, name, own, light, dark)).collect()
}

/// One that somebody made for a chat, so it is in no list.
pub fn custom() -> Theme { theme(10, "Our lake", "006c7a 3b5bdb", "e0f4f1 eae6fb", "0d2a30 221d3d") }

pub fn shown(message: &Message, media: &Path) -> Shown {
    let mut shown = Shown { encrypted: true, parts: vec![(0, String::new())], settled: true, seconds: 14., ..Shown::default() };
    if message.kind == Kind::Voice { shown.bars = (0..40).map(|at| (20 + at * 37 % 75) as u8).collect(); }
    if message.kind.filed() && !message.kind.pictured() && let Some(song) = song() {
        let home = media.join(hashed(&format!("{}/0", message.id)));
        let _ = std::fs::create_dir_all(&home);
        let _ = std::fs::copy(song, home.join("Song.mp3"));
    }
    if !message.kind.pictured() { return shown; }
    if message.kind == Kind::Video && let Some(film) = film() {
        let home = media.join(hashed(&format!("{}/0", message.id)));
        let still = home.join("still");
        let _ = std::fs::create_dir_all(&home);
        let _ = std::fs::copy(film, home.join("Video.mp4"));
        let _ = sunset(3, Some((900, 506))).save_with_format(&still, image::ImageFormat::Jpeg);
        if let Some(still) = files::still(&still) { shown.stills.insert(0, still); }
        return shown;
    }
    if message.kind == Kind::Image && let Some(moving) = std::env::var_os("PIGEON_DEMO_MOVING") {
        if let Some(still) = files::moving(Path::new(&moving)) { shown.stills.insert(0, still); }
        return shown;
    }
    let picture = sunset(message.id.bytes().map(u32::from).sum(), None);
    let home = media.join(hashed(&format!("{}/0", message.id)));
    let file = home.join("Photo.jpg");
    let _ = std::fs::create_dir_all(&home);
    let _ = picture.save(&file);
    if let Some(still) = files::still(&file) { shown.stills.insert(0, still); }
    shown
}

fn sunset(seed: u32, size: Option<(u32, u32)>) -> RgbImage {
    let (width, height) = size.unwrap_or([(900, 640), (640, 860), (800, 800)][seed as usize % 3]);
    let (wide, tall) = (width as f32 / width.min(height) as f32, height as f32 / width.min(height) as f32);
    RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = (x as f32 / width as f32, y as f32 / height as f32);
        let hill = |at: f32, tall: f32| y > at + tall * ((x * 5. + seed as f32).sin() * 0.5 + (x * 11.).sin() * 0.2);
        if hill(0.78, 0.09) { Rgb([32, 52, 74]) } else if hill(0.62, 0.12) { Rgb([72, 92, 126]) } else {
            let sun = ((x - 0.66) * wide).hypot((y - 0.36) * tall);
            if sun < 0.07 { Rgb([255, 244, 214]) } else { Rgb([(250. - 60. * y) as u8, (150. + 60. * y) as u8, (120. + 110. * (1. - y)) as u8]) }
        }
    })
}

/// Who has a note or a story up.
pub fn people(me: &str) -> Vec<Person> {
    let card = |id: &str, minutes: i64, sort: Sort, text: &str, song: &str, seen: bool| {
        let (title, artist) = song.split_once(" · ").unwrap_or((song, ""));
        Card { id: id.into(), at: crate::when::now_ms() / 1000 - minutes * 60, seen, answerable: true, sort, title: title.into(), artist: artist.into(), from: (!song.is_empty()).then_some(5_000), text: text.into() }
    };
    let one = |id: &str, name: &str, thread: Option<&str>, cards: Vec<Card>| Person { id: id.into(), name: name.into(), up: true, seen: false, own: id == me, thread: thread.map(str::to_owned), cards: Some(cards) };
    vec![
        one(me, "Robin Hale", None, Vec::new()),
        one("7", "Maya Chen", Some("101"), vec![card("m1", 34, Sort::Note, "Fresh croissants!", "", false), card("m2", 90, Sort::Photo, "", "", false), card("m3", 80, Sort::Photo, "", "", false)]),
        one("8", "Noah Kim", None, vec![card("n1", 200, Sort::Note, "", "Ridgeline · The Lanterns", false)]),
        one("11", "Jordan Lee", Some("104"), vec![card("j1", 300, Sort::Photo, "", "", false), card("j2", 280, Sort::Video, "", "", false)]),
        one("12", "Priya Shah", None, vec![card("p1", 700, Sort::Note, "Who has a tent I could borrow this weekend?", "", false)]),
        one("13", "Liam Ortiz", None, vec![card("l1", 900, Sort::Photo, "", "", true)]),
    ]
}

/// A video of one's own to try the player with.
pub fn film() -> Option<PathBuf> { std::env::var_os("PIGEON_DEMO_FILM").map(PathBuf::from) }

/// A song of one's own for the note that has one.
pub fn song() -> Option<PathBuf> { std::env::var_os("PIGEON_DEMO_SONG").map(PathBuf::from) }

pub fn story(id: &str) -> PathBuf {
    let file = std::env::temp_dir().join(format!("pigeon-story-{}-{id}.jpg", std::process::id()));
    if !file.exists() { let _ = sunset(id.bytes().map(u32::from).sum(), Some((900, 1600))).save(&file); }
    file
}

#[test]
fn a_fresh_inbox_shows_chats_on_the_first_launch() {
    use crate::engine::ask;
    use serde_json::json;

    let dir = std::env::temp_dir().join(format!("pigeon-first-{}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let inbox = dir.join("inbox.sqlite");
    let me = "100000000000001";
    ask(&json!({"op":"demo","inbox":inbox,"account":me})).unwrap();
    let chats = || ask(&json!({"op":"threads","inbox":inbox,"account":me,"limit":20})).unwrap();
    let page = chats();
    assert_eq!(page["rows"][0]["name"], "Maya Chen");
    assert_eq!(page["rows"][0]["unread"], 1);
    let viewed = ask(&json!({"op":"viewed","session":0,"inbox":inbox,"account":me,"thread":"101","message":"m9"})).unwrap();
    assert_eq!(viewed["changed"], true);
    assert_eq!(chats()["rows"][0]["unread"], 0);
    std::fs::remove_dir_all(dir).unwrap();
}
