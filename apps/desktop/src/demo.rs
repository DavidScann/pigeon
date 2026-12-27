//! Pictures and a theme for the made-up inbox. Only in builds for screenshots.

use crate::{data::{Kind, Message}, files::{self, hashed}, look::Theme, shelf::Shown};
use image::{Rgb, RgbImage};
use std::path::Path;

pub fn theme() -> Theme {
    let side = "-11184641\t-10092289,-6737153,-1155943\t\t-15263940,-14277052,-12571047\t\t0,0,0,0,0,0,0,0,0";
    let light = "-11184641\t-10092289,-6737153,-1155943\t\t-1315861,-989964,-4909\t\t0,0,0,0,0,0,0,0,0";
    Theme::read(&format!("9\tDusk\t{light}\t{side}")).expect("a whole line")
}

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
