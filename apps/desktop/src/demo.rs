//! Pictures and a theme for the made-up inbox. Only in builds for screenshots.

use crate::{data::{Kind, Message}, files::{self, hashed}, look::Theme, shelf::Shown};
use image::{Rgb, RgbImage};
use std::path::Path;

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
    if !message.kind.pictured() { return shown; }
    let seed = message.id.bytes().map(u32::from).sum::<u32>();
    let (width, height) = [(900, 640), (640, 860), (800, 800)][seed as usize % 3];
    let picture = RgbImage::from_fn(width, height, |x, y| {
        let (x, y) = (x as f32 / width as f32, y as f32 / height as f32);
        let hill = |at: f32, tall: f32| y > at + tall * ((x * 5. + seed as f32).sin() * 0.5 + (x * 11.).sin() * 0.2);
        if hill(0.78, 0.09) { Rgb([32, 52, 74]) } else if hill(0.62, 0.12) { Rgb([72, 92, 126]) } else {
            let sun = ((x - 0.66).powi(2) + (y - 0.36).powi(2)).sqrt();
            if sun < 0.07 { Rgb([255, 244, 214]) } else { Rgb([(250. - 60. * y) as u8, (150. + 60. * y) as u8, (120. + 110. * (1. - y)) as u8]) }
        }
    });
    let home = media.join(hashed(&format!("{}/0", message.id)));
    let file = home.join("Photo.jpg");
    let _ = std::fs::create_dir_all(&home);
    let _ = picture.save(&file);
    if let Some(still) = files::still(&file) { shown.stills.insert(0, still); }
    shown
}
