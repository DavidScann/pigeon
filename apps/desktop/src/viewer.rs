//! One photo of a chat, as large as the window allows.

use crate::{core::Core, data::Message, over, parts::{dots, round}, room::save};
use crate::scale::px;
use gpui::{Context, Entity, FocusHandle, KeyDownEvent, ObjectFit, Window, div, img, prelude::*};
use std::{collections::HashMap, path::PathBuf};

pub struct Viewer { core: Entity<Core>, all: Vec<(Message, i64)>, at: usize, files: HashMap<usize, PathBuf>, focus: FocusHandle }

impl Viewer {
    pub fn open(core: &Entity<Core>, all: Vec<Message>, message: &Message, token: i64, window: &mut Window, cx: &mut gpui::App) {
        let read = core.read(cx);
        let all: Vec<_> = all.into_iter().flat_map(|one| {
            let tokens: Vec<i64> = read.media.of(&one.id).map(|shown| shown.parts.iter().map(|part| part.0).collect()).unwrap_or_default();
            if tokens.is_empty() { vec![(one, 0)] } else { tokens.into_iter().map(|token| (one.clone(), token)).collect() }
        }).collect();
        let at = all.iter().position(|(one, part)| one.id == message.id && *part == token).unwrap_or(0);
        let focus = cx.focus_handle();
        let viewer = cx.new(|cx| { let mut viewer = Self { core: core.clone(), all, at, files: HashMap::new(), focus: focus.clone() }; viewer.load(cx); viewer });
        over::page(viewer, window, cx);
        window.focus(&focus, cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let (at, this) = (self.at, cx.weak_entity());
        let Some((message, token)) = self.all.get(at).cloned() else { return };
        if self.files.contains_key(&at) { return; }
        // After this update, as the file may be here already.
        let core = self.core.clone();
        cx.defer(move |cx| core.update(cx, |core, cx| core.with_file(&message, token, cx, move |_, file, cx| {
            cx.defer(move |cx| { let _ = this.update(cx, |viewer, cx| { viewer.files.insert(at, file); cx.notify(); }); });
        })));
    }

    fn turn(&mut self, forward: bool, cx: &mut Context<Self>) {
        let next = if forward { (self.at + 1).min(self.all.len() - 1) } else { self.at.saturating_sub(1) };
        if next != self.at { self.at = next; self.load(cx); cx.notify(); }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let size = window.viewport_size();
        let white = gpui::white();
        let ground = Some(gpui::rgba(0x00000080));
        div().track_focus(&self.focus).relative().w(size.width - px(32.)).h(size.height - px(32.)).flex().items_center().justify_center()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| match event.keystroke.key.as_str() {
                "left" => this.turn(false, cx), "right" => this.turn(true, cx), "escape" => { over::close(window, cx); } _ => {}
            }))
            .id("viewer").on_click(|_, window, cx| { over::close(window, cx); })
            .map(|this| match self.files.get(&self.at) {
                Some(file) => this.child(img(file.clone()).max_w_full().max_h_full().object_fit(ObjectFit::ScaleDown)),
                None => this.child(dots("viewer", white, 9.)),
            })
            .child(div().absolute().top_0().right_0().flex().gap(px(8.))
                .child(round("save", "download", 40., white, ground, "Save").on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); if let Some((message, token)) = this.all.get(this.at).cloned() { save(&this.core, &message, token, cx); } })))
                .child(round("close", "x", 40., white, ground, "Close").on_click(|_, window, cx| { cx.stop_propagation(); over::close(window, cx); })))
            .when(self.at > 0, |this| this.child(div().absolute().left_0().child(round("before", "chevron-left", 44., white, ground, "Previous").on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.turn(false, cx); })))))
            .when(self.at + 1 < self.all.len(), |this| this.child(div().absolute().right_0().child(round("after", "chevron-right", 44., white, ground, "Next").on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.turn(true, cx); })))))
    }
}
