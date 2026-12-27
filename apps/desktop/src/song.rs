//! The song of a note: its cover, its name, and the part that was picked, over and over.

use crate::{core::Core, files, film::{Signal, works::Works}, icons::icon, parts::{dots, paint, round}, scale::px, sharp, stories::Card};
use futures::{StreamExt, channel::mpsc};
use gpui::{Context, Entity, FontWeight, Window, div, prelude::*};
use serde_json::json;
use std::path::Path;

/// As long as the part that Messenger lets one pick, in seconds.
const PART: f64 = 30.;
const COVER: f32 = 48.;

#[derive(Clone, Copy, PartialEq)]
enum State { Loading, Playing, Paused, Failed }

pub struct Song {
    core: Entity<Core>,
    card: Card,
    works: Option<Works>,
    state: State,
    /// It was moved to where its part starts.
    placed: bool,
}

impl Song {
    /// Plays by itself once it is here. Nothing for a note without a song.
    pub fn of(core: &Entity<Core>, note: &Card, cx: &mut gpui::App) -> Option<Entity<Self>> {
        note.song()?;
        Some(cx.new(|cx| {
            let mut song = Self { core: core.clone(), card: note.clone(), works: None, state: State::Loading, placed: false };
            // Some notes name a song that has no recording.
            if note.from.is_some() { song.fetch(cx); } else { song.state = State::Failed; }
            song
        }))
    }

    fn fetch(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "demo")]
        if let Some(file) = crate::demo::song() { return self.start(&file, cx); }
        self.state = State::Loading;
        cx.notify();
        let core = self.core.read(cx);
        let home = core.media.home(&format!("story/{}", self.card.id));
        let file = home.join("song.m4a");
        if file.exists() { return self.start(&file, cx); }
        let _ = std::fs::create_dir_all(home);
        let fetched = core.ask_far("", json!({ "story_song": { "story": self.card.id, "to": file } }));
        cx.spawn(async move |this, cx| {
            let here = fetched.await.is_ok();
            let _ = this.update(cx, |song, cx| if here { song.start(&file, cx) } else { song.fail(cx) });
        }).detach();
    }

    fn fail(&mut self, cx: &mut Context<Self>) {
        (self.works, self.placed, self.state) = (None, false, State::Failed);
        self.core.update(cx, |core, cx| core.say("Couldn’t play the song", cx));
        cx.notify();
    }

    fn start(&mut self, file: &Path, cx: &mut Context<Self>) {
        let (send, mut signals) = mpsc::unbounded();
        let Some(works) = files::is_sound(file).then(|| Works::sound(file, send)).flatten() else { return self.fail(cx) };
        self.works = Some(works);
        cx.spawn(async move |this, cx| {
            while let Some(signal) = signals.next().await { if this.update(cx, |song: &mut Self, cx| song.hear(signal, cx)).is_err() { return; } }
        }).detach();
    }

    fn again(&self) {
        let Some(works) = &self.works else { return };
        let from = self.card.from.map_or(0., |from| f64::from(from) / 1000.);
        let long = works.place().1.unwrap_or(0.);
        let from = if from < long { from } else { 0. };
        works.part(from, if long > 0. { (from + PART).min(long) } else { from + PART });
    }

    fn hear(&mut self, signal: Signal, cx: &mut Context<Self>) {
        match signal {
            Signal::Ready if !self.placed => { self.placed = true; self.again(); if self.state == State::Loading { self.play(true, cx); } }
            Signal::Ended => self.again(),
            Signal::Broken => self.fail(cx),
            Signal::Ready | Signal::Picture => {}
        }
    }

    fn play(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(works) = &self.works { works.play(on); }
        self.state = if on { State::Playing } else { State::Paused };
        cx.notify();
    }
}

impl Render for Song {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let (title, artist) = self.card.song().map(|(title, artist)| (title.to_owned(), artist.to_owned())).unwrap_or_default();
        let id = self.card.id.clone();
        let cover = self.card.from.and_then(|_| self.core.update(cx, |core, cx| core.side_picture(&format!("story/{id}"), "", |to| json!({ "story_file": { "story": id, "still": true, "to": to } }), cx)));
        div().w_full().p(px(8.)).rounded(px(12.)).bg(colors.field).flex().items_center().gap(px(12.))
            .child(div().size(px(COVER)).flex_none().rounded(px(8.)).overflow_hidden().bg(colors.button).flex().items_center().justify_center().map(|this| match cover {
                Some(file) => this.child(sharp::filling(file, px(COVER), px(COVER)).size_full().rounded(px(8.))),
                None => this.child(icon("music", px(22.), colors.quiet)),
            }))
            .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(title)).when(!artist.is_empty(), |this| this.child(div().truncate().text_size(px(13.)).text_color(colors.quiet).child(artist))))
            .when(self.card.from.is_some(), |this| this.child(match self.state {
                State::Loading => div().size(px(36.)).flex_none().flex().items_center().justify_center().child(dots("song", colors.quiet, 5.)).into_any_element(),
                State::Playing => round("song-pause", "pause", 36., colors.ink, None, "Pause").on_click(cx.listener(|song, _, _, cx| song.play(false, cx))).into_any_element(),
                State::Paused | State::Failed => round("song-play", "play", 36., colors.ink, None, "Play").on_click(cx.listener(|song, _, _, cx| if song.works.is_some() { song.play(true, cx) } else { song.fetch(cx) })).into_any_element(),
            }))
    }
}
