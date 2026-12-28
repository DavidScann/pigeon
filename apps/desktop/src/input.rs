//! The box one types into: wraps, grows with its text up to a limit, then scrolls. It takes part in the
//! system's input methods, which Vietnamese, Japanese and many others are typed with.
//!
//! Started from GPUI's own example `input.rs`, copyright Zed Industries, Apache-2.0.

use crate::scale::px;
use gpui::{
    App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementId, ElementInputHandler, Entity, EntityInputHandler, EventEmitter,
    FocusHandle, Focusable, GlobalElementId, Hsla, InspectorElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, ScrollEvent, SharedString, Style, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine,
    actions, div, fill, point, prelude::*, relative, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

actions!(text_box, [
    Backspace, Delete, DeleteWord, Left, Right, Up, Down, WordLeft, WordRight, SelectLeft, SelectRight, SelectUp, SelectDown,
    SelectWordLeft, SelectWordRight, SelectAll, Home, End, SelectHome, SelectEnd, Paste, Cut, Copy, Undo, Submit, NewLine, Leave,
]);

const CONTEXT: &str = "TextBox";
const MOST_UNDO: usize = 100;

pub enum Typed {
    Changed,
    Submit,
    /// Up or down where there is no other line to go to.
    Step(isize),
    /// Escape.
    Leave,
    /// A picture or files, which are no text.
    Pasted(ClipboardItem),
}

pub struct TextBox {
    focus: FocusHandle,
    text: String,
    hint: SharedString,
    selected: Range<usize>,
    reversed: bool,
    /// What an input method is still composing.
    marked: Option<Range<usize>>,
    lines: Vec<WrappedLine>,
    bounds: Bounds<Pixels>,
    row: Pixels,
    scroll: Point<Pixels>,
    selecting: bool,
    /// How many rows are shown at most; one never wraps.
    rows: usize,
    ink: Hsla,
    quiet: Hsla,
    caret: Hsla,
    past: Vec<(String, Range<usize>)>,
    /// Where a sign was just typed, and where the one after a new emoji ends. Deleting that one gives the emoticon back.
    typed: Option<usize>,
    turned: Option<usize>,
    /// Keeps the caret in sight after it moved, but not while one scrolls.
    follow: bool,
}

impl EventEmitter<Typed> for TextBox {}

impl Focusable for TextBox {
    fn focus_handle(&self, _: &App) -> FocusHandle { self.focus.clone() }
}

impl TextBox {
    pub fn new(hint: &str, rows: usize, cx: &mut Context<Self>) -> Self {
        let ink = gpui::black();
        Self {
            focus: cx.focus_handle().tab_index(0).tab_stop(true), text: String::new(), hint: hint.to_owned().into(), selected: 0..0, reversed: false, marked: None,
            lines: Vec::new(), bounds: Bounds::default(), row: px(20.), scroll: Point::default(), selecting: false, rows,
            ink, quiet: ink, caret: ink, past: Vec::new(), typed: None, turned: None, follow: true,
        }
    }

    pub fn text(&self) -> &str { &self.text }

    pub fn colors(&mut self, ink: impl Into<Hsla>, quiet: impl Into<Hsla>, caret: impl Into<Hsla>) {
        (self.ink, self.quiet, self.caret) = (ink.into(), quiet.into(), caret.into());
    }

    /// Replaces everything, without telling of it.
    pub fn set(&mut self, text: &str, window: &Window, cx: &mut Context<Self>) {
        self.text = text.to_owned();
        self.selected = text.len()..text.len();
        (self.reversed, self.marked, self.follow) = (false, None, true);
        self.past.clear();
        (self.typed, self.turned) = (None, None);
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    /// Puts this where the caret is, as if it was typed.
    pub fn insert(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) { self.replace_text_in_range(None, text, window, cx); }

    /// The word being typed at the caret, when it starts with this sign: where it starts, and the rest.
    pub fn word_after(&self, sign: char) -> Option<(usize, &str)> {
        if !self.selected.is_empty() { return None; }
        let before = &self.text[..self.selected.end];
        let at = before.rfind(sign)?;
        let word = &before[at + sign.len_utf8()..];
        let starts = before[..at].chars().next_back().is_none_or(char::is_whitespace);
        (starts && !word.contains(char::is_whitespace)).then_some((at, word))
    }

    pub fn replace(&mut self, range: Range<usize>, with: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = range;
        self.insert(with, window, cx);
    }

    /// Turns the emoticon before a sign just typed into its emoji. Not inside of these names, which can end in one.
    pub fn turn_emoticon(&mut self, names: &[&str], window: &mut Window, cx: &mut Context<Self>) {
        let Some(end) = self.typed.take().filter(|end| self.selected == (*end..*end)) else { return };
        let Some((signs, emoji)) = messenger_app::emoticons::closed(&self.text[..end]) else { return };
        let sign = self.text[..end].chars().next_back().map_or(0, char::len_utf8);
        let to = end - sign;
        if names.iter().any(|name| self.text[..to].ends_with(name)) { return; }
        self.remember();
        self.text.replace_range(to - signs.len()..to, emoji);
        let end = end - signs.len() + emoji.len();
        (self.selected, self.turned) = (end..end, Some(end));
        window.notify_text_input_changed(&self.focus);
        cx.emit(Typed::Changed);
        cx.notify();
    }

    fn caret_at(&self) -> usize { if self.reversed { self.selected.start } else { self.selected.end } }

    fn go(&mut self, to: usize, extend: bool, window: &Window, cx: &mut Context<Self>) {
        if extend {
            if self.reversed { self.selected.start = to } else { self.selected.end = to }
            if self.selected.end < self.selected.start {
                self.reversed = !self.reversed;
                self.selected = self.selected.end..self.selected.start;
            }
        } else {
            self.selected = to..to;
            self.reversed = false;
        }
        self.follow = true;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn before(&self, at: usize) -> usize { self.text[..at].grapheme_indices(true).next_back().map_or(0, |(start, _)| start) }
    fn after(&self, at: usize) -> usize { self.text[at..].graphemes(true).next().map_or(self.text.len(), |sign| at + sign.len()) }
    fn word_before(&self, at: usize) -> usize {
        self.text[..at].split_word_bound_indices().rev().find(|(_, word)| !word.trim().is_empty()).map_or(0, |(start, _)| start)
    }
    fn word_end(&self, at: usize) -> usize {
        self.text[at..].split_word_bound_indices().find(|(_, word)| !word.trim().is_empty()).map_or(self.text.len(), |(start, word)| at + start + word.len())
    }

    // Lines

    /// Where each shaped line starts in the text, and how far down.
    fn starts(&self) -> impl Iterator<Item = (usize, Pixels, &WrappedLine)> {
        let (mut at, mut down) = (0, px(0.));
        self.lines.iter().map(move |line| {
            let here = (at, down, line);
            at += line.len() + 1;
            down += line.size(self.row).height;
            here
        })
    }

    fn place_of(&self, index: usize) -> Point<Pixels> {
        for (start, down, line) in self.starts() {
            if index <= start + line.len() {
                let place = line.position_for_index(index - start, self.row).unwrap_or_default();
                return point(place.x, place.y + down);
            }
        }
        Point::default()
    }

    /// The place in the text nearest to a point inside the box.
    fn index_at(&self, at: Point<Pixels>) -> usize {
        if self.text.is_empty() || at.y < px(0.) { return 0; }
        for (start, down, line) in self.starts() {
            if at.y < down + line.size(self.row).height {
                let (Ok(index) | Err(index)) = line.closest_index_for_position(point(at.x.max(px(0.)), at.y - down), self.row);
                return (start + index).min(self.text.len());
            }
        }
        self.text.len()
    }

    fn under(&self, position: Point<Pixels>) -> usize { self.index_at(position - self.bounds.origin + self.scroll) }

    fn step(&mut self, rows: f32, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let place = self.place_of(self.caret_at());
        let to = point(place.x, place.y + self.row * (rows + 0.5));
        let to = if to.y < px(0.) { 0 } else { self.index_at(to) };
        self.go(to, extend, window, cx);
    }

    fn row_edge(&mut self, end: bool, extend: bool, window: &Window, cx: &mut Context<Self>) {
        let y = self.place_of(self.caret_at()).y + self.row * 0.5;
        let to = self.index_at(point(if end { px(1e6) } else { px(0.) }, y));
        self.go(to, extend, window, cx);
    }

    /// Whether up and down have no line to go to.
    fn lone(&self) -> bool { self.marked.is_none() && (self.rows == 1 || self.text.is_empty()) }

    // Editing

    fn remove(&mut self, to: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_empty() { self.go(to, true, window, cx); }
        if !self.selected.is_empty() { self.insert("", window, cx); }
    }

    fn remember(&mut self) {
        if self.past.last().is_some_and(|last| last.0 == self.text) { return; }
        if self.past.len() >= MOST_UNDO { self.past.remove(0); }
        self.past.push((self.text.clone(), self.selected.clone()));
    }

    fn put(&mut self, range: Range<usize>, text: &str) -> usize {
        let text = if self.rows == 1 { text.replace(['\r', '\n'], " ") } else { text.replace("\r\n", "\n").replace('\r', "\n") };
        self.text.replace_range(range, &text);
        self.follow = true;
        text.len()
    }

    fn copy(&self, cx: &mut Context<Self>) -> bool {
        if self.selected.is_empty() { return false; }
        cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_owned()));
        true
    }

    pub fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if self.rows > 1 && let Some(coming) = crate::clip::take_other(window, cx) {
            return cx.spawn_in(window, async move |this, cx| {
                let item = coming.await;
                let _ = this.update_in(cx, |this, window, cx| if let Some(item) = item.or_else(|| crate::clip::take(cx)) { this.take(item, window, cx) });
            }).detach();
        }
        if let Some(item) = crate::clip::take(cx) { self.take(item, window, cx); }
    }

    fn take(&mut self, item: ClipboardItem, window: &mut Window, cx: &mut Context<Self>) {
        // A picture copied from a page comes with its address as text; the picture is what was meant.
        let other = item.entries().iter().any(|entry| !matches!(entry, ClipboardEntry::String(_)));
        if other && self.rows > 1 { cx.emit(Typed::Pasted(item)); }
        else if let Some(text) = item.text() { self.insert(&text, window, cx); }
    }

    fn undo(&mut self, _: &Undo, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, selected)) = self.past.pop() else { return };
        (self.text, self.selected, self.reversed, self.marked, self.follow) = (text, selected, false, None, true);
        (self.typed, self.turned) = (None, None);
        window.notify_text_input_changed(&self.focus);
        cx.emit(Typed::Changed);
        cx.notify();
    }

    // Mouse

    fn mouse_down(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.selecting = true;
        window.focus(&self.focus, cx);
        let at = self.under(event.position);
        match event.click_count {
            2 => {
                let word = crate::select::word(&self.text, at);
                self.go(word.start, false, window, cx);
                self.go(word.end, true, window, cx);
            }
            3.. => { self.go(0, false, window, cx); self.go(self.text.len(), true, window, cx); }
            _ => self.go(at, event.modifiers.shift, window, cx),
        }
    }

    fn mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) { self.selecting = false; }

    fn mouse_move(&mut self, event: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.selecting { self.go(self.under(event.position), true, window, cx); }
    }

    fn wheel(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.follow = false;
        self.scroll.y -= event.delta.pixel_delta(self.row).y;
        cx.notify();
    }

    // Messenger and the systems count UTF-16 units, Rust counts bytes.

    fn bytes(&self, units: usize) -> usize {
        let mut seen = 0;
        for (at, sign) in self.text.char_indices() {
            if seen >= units { return at; }
            seen += sign.len_utf16();
        }
        self.text.len()
    }

    fn units(&self, byte: usize) -> usize { self.text[..byte].chars().map(char::len_utf16).sum() }
    fn to_units(&self, range: &Range<usize>) -> Range<usize> { self.units(range.start)..self.units(range.end) }
    fn to_bytes(&self, range: &Range<usize>) -> Range<usize> { self.bytes(range.start)..self.bytes(range.end) }

    fn shape(&self, width: Option<Pixels>, window: &Window) -> Vec<WrappedLine> {
        let style = window.text_style();
        let empty = self.text.is_empty();
        let text: SharedString = if empty { self.hint.clone() } else { self.text.clone().into() };
        let run = |length: usize, underline: bool| TextRun {
            len: length, font: style.font(), color: if empty { self.quiet } else { self.ink }, background_color: None, strikethrough: None,
            underline: underline.then_some(UnderlineStyle { color: Some(self.ink), thickness: px(1.), wavy: false }),
        };
        let runs = match &self.marked {
            Some(marked) if !empty => vec![run(marked.start, false), run(marked.len(), true), run(text.len() - marked.end, false)],
            _ => vec![run(text.len(), false)],
        };
        let wrap = width.filter(|_| self.rows > 1);
        window.text_system().shape_text(text, style.font_size.to_pixels(window.rem_size()), &runs, wrap, None).map(|lines| lines.into_vec()).unwrap_or_default()
    }
}

impl EntityInputHandler for TextBox {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.to_bytes(&range);
        actual.replace(self.to_units(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.to_units(&self.selected), reversed: self.reversed })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = self.to_bytes(&range);
        self.reversed = false;
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { Some(self.units(self.text.len())) }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> { self.marked.as_ref().map(|range| self.to_units(range)) }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = range.map(|range| self.to_bytes(&range)).or(self.marked.take()).unwrap_or(self.selected.clone());
        self.remember();
        let end = range.start + self.put(range.clone(), text);
        (self.typed, self.turned) = ((text.chars().count() == 1).then_some(end), None);
        (self.selected, self.reversed, self.marked) = (end..end, false, None);
        window.notify_text_input_changed(&self.focus);
        cx.emit(Typed::Changed);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>) {
        let range = range.map(|range| self.to_bytes(&range)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        if self.marked.is_none() { self.remember(); }
        (self.typed, self.turned) = (None, None);
        let start = range.start;
        let length = self.put(range, text);
        self.marked = (length > 0).then_some(start..start + length);
        let from = self.units(start);
        self.selected = match selected {
            Some(inner) => {
                let range = self.to_bytes(&(from + inner.start..from + inner.end));
                range.start.min(start + length)..range.end.min(start + length)
            }
            None => start + length..start + length,
        };
        self.reversed = false;
        window.notify_text_input_changed(&self.focus);
        cx.emit(Typed::Changed);
        cx.notify();
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.to_bytes(&range);
        let (start, end) = (self.place_of(range.start), self.place_of(range.end));
        let width = if end.y == start.y { (end.x - start.x).max(px(1.)) } else { px(1.) };
        Some(Bounds::new(bounds.origin + start - self.scroll, size(width, self.row)))
    }

    fn character_index_for_point(&mut self, at: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> { Some(self.units(self.under(at))) }
}

struct Lines(Entity<TextBox>);

impl Element for Lines {
    type RequestLayoutState = ();
    type PrepaintState = Vec<WrappedLine>;

    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> { None }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, _: &mut App) -> (LayoutId, ()) {
        let input = self.0.clone();
        let row = window.line_height();
        let style = Style { size: gpui::Size { width: relative(1.).into(), height: gpui::Length::Auto }, ..Style::default() };
        // The text style is not at hand while measuring, so what it says is taken along.
        let text = window.text_style();
        let layout = window.request_measured_layout(style, move |known, space, window, cx| {
            let width = known.width.or(match space.width { gpui::AvailableSpace::Definite(width) => Some(width), _ => None });
            let input = input.read(cx);
            let rows = window.with_text_style(Some(refine(&text)), |window| input.shape(width, window))
                .iter().map(|line| line.wrap_boundaries().len() + 1).sum::<usize>().clamp(1, input.rows);
            size(width.unwrap_or_default(), row * rows as f32)
        });
        (layout, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Self::PrepaintState {
        let lines = self.0.read(cx).shape(Some(bounds.size.width), window);
        let row = window.line_height();
        self.0.update(cx, |input, _| {
            // The hint has no places to go to.
            let hint = input.text.is_empty();
            input.lines = if hint { Vec::new() } else { lines };
            (input.bounds, input.row) = (bounds, row);
            let caret = input.place_of(input.caret_at());
            let height: Pixels = input.lines.iter().map(|line| line.size(row).height).fold(px(0.), |all, one| all + one);
            if input.follow {
                input.scroll.y = input.scroll.y.min(caret.y).max(caret.y + row - bounds.size.height);
                input.scroll.x = if input.rows == 1 { input.scroll.x.min(caret.x).max(caret.x + px(2.) - bounds.size.width) } else { px(0.) };
            }
            input.scroll.y = input.scroll.y.min(height - bounds.size.height).max(px(0.));
            if hint { input.scroll = Point::default(); }
        });
        if self.0.read(cx).text.is_empty() { self.0.read(cx).shape(Some(bounds.size.width), window) } else { Vec::new() }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, bounds: Bounds<Pixels>, _: &mut (), hint: &mut Self::PrepaintState, window: &mut Window, cx: &mut App) {
        let focus = self.0.read(cx).focus.clone();
        window.handle_input(&focus, ElementInputHandler::new(bounds, self.0.clone()), cx);
        let row = window.line_height();
        let input = self.0.read(cx);
        let origin = bounds.origin - input.scroll;
        let (selected, caret, color) = (input.selected.clone(), input.caret_at(), input.caret);
        let place = input.place_of(caret);
        let mut marks = Vec::new();
        if !selected.is_empty() {
            let (from, to) = (input.place_of(selected.start), input.place_of(selected.end));
            let mut y = from.y;
            while y <= to.y {
                let left = if y == from.y { from.x } else { px(0.) };
                let right = if y == to.y { to.x } else { bounds.size.width + input.scroll.x };
                marks.push(Bounds::from_corners(origin + point(left, y), origin + point(right.max(left + px(3.)), y + row)));
                y += row;
            }
        }
        let lines = std::mem::take(&mut self.0.update(cx, |input, _| std::mem::take(&mut input.lines)));
        window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
            for mark in marks { window.paint_quad(fill(mark, color.opacity(0.35))); }
            let mut down = px(0.);
            for line in lines.iter().chain(hint.iter()) {
                let _ = line.paint(origin + point(px(0.), down), row, TextAlign::Left, None, window, cx);
                down += line.size(row).height;
            }
            if focus.is_focused(window) && selected.is_empty() {
                window.paint_quad(fill(Bounds::new(origin + point(place.x, place.y + px(1.)), size(px(1.5), row - px(2.))), color));
            }
        });
        self.0.update(cx, |input, _| input.lines = lines);
    }
}

fn refine(style: &gpui::TextStyle) -> gpui::TextStyleRefinement {
    gpui::TextStyleRefinement {
        font_family: Some(style.font_family.clone()), font_fallbacks: style.font_fallbacks.clone(), font_features: Some(style.font_features.clone()),
        font_size: Some(style.font_size), font_weight: Some(style.font_weight), line_height: Some(style.line_height), ..Default::default()
    }
}

impl Render for TextBox {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w_full().min_w_0().key_context(CONTEXT).track_focus(&self.focus).cursor(CursorStyle::IBeam)
            .on_action(cx.listener(|this, _: &Backspace, w, cx| {
                if this.selected.is_empty() && this.turned.take() == Some(this.selected.end) { return this.undo(&Undo, w, cx); }
                this.remove(this.before(this.caret_at()), w, cx)
            }))
            .on_action(cx.listener(|this, _: &Delete, w, cx| this.remove(this.after(this.caret_at()), w, cx)))
            .on_action(cx.listener(|this, _: &DeleteWord, w, cx| this.remove(this.word_before(this.caret_at()), w, cx)))
            .on_action(cx.listener(|this, _: &Left, w, cx| {
                let to = if this.selected.is_empty() { this.before(this.caret_at()) } else { this.selected.start };
                this.go(to, false, w, cx);
            }))
            .on_action(cx.listener(|this, _: &Right, w, cx| {
                let to = if this.selected.is_empty() { this.after(this.caret_at()) } else { this.selected.end };
                this.go(to, false, w, cx);
            }))
            .on_action(cx.listener(|this, _: &Up, w, cx| if this.lone() { cx.emit(Typed::Step(-1)) } else { this.step(-1., false, w, cx) }))
            .on_action(cx.listener(|this, _: &Down, w, cx| if this.lone() { cx.emit(Typed::Step(1)) } else { this.step(1., false, w, cx) }))
            .on_action(cx.listener(|this, _: &SelectUp, w, cx| this.step(-1., true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, w, cx| this.step(1., true, w, cx)))
            .on_action(cx.listener(|this, _: &WordLeft, w, cx| this.go(this.word_before(this.caret_at()), false, w, cx)))
            .on_action(cx.listener(|this, _: &WordRight, w, cx| this.go(this.word_end(this.caret_at()), false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectLeft, w, cx| this.go(this.before(this.caret_at()), true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectRight, w, cx| this.go(this.after(this.caret_at()), true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectWordLeft, w, cx| this.go(this.word_before(this.caret_at()), true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectWordRight, w, cx| this.go(this.word_end(this.caret_at()), true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectAll, w, cx| { this.go(0, false, w, cx); this.go(this.text.len(), true, w, cx); }))
            .on_action(cx.listener(|this, _: &Home, w, cx| this.row_edge(false, false, w, cx)))
            .on_action(cx.listener(|this, _: &End, w, cx| this.row_edge(true, false, w, cx)))
            .on_action(cx.listener(|this, _: &SelectHome, w, cx| this.row_edge(false, true, w, cx)))
            .on_action(cx.listener(|this, _: &SelectEnd, w, cx| this.row_edge(true, true, w, cx)))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(|this, _: &Copy, _, cx| if !this.copy(cx) { cx.propagate() }))
            .on_action(cx.listener(|this, _: &Cut, w, cx| if this.copy(cx) { this.insert("", w, cx) }))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(|this, _: &NewLine, w, cx| this.insert("\n", w, cx)))
            // Enter ends what the input method composes before it sends anything.
            .on_action(cx.listener(|this, _: &Submit, _, cx| if this.marked.is_none() { cx.emit(Typed::Submit) }))
            .on_action(cx.listener(|_, _: &Leave, _, cx| cx.emit(Typed::Leave)))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_up))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .when(self.rows > 1, |this| this.on_scroll(cx.listener(Self::wheel)))
            .child(Lines(cx.entity()))
    }
}

pub fn bind_keys(cx: &mut App) {
    let on = Some(CONTEXT);
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, on), KeyBinding::new("shift-backspace", Backspace, on), KeyBinding::new("delete", Delete, on),
        KeyBinding::new("left", Left, on), KeyBinding::new("right", Right, on), KeyBinding::new("up", Up, on), KeyBinding::new("down", Down, on),
        KeyBinding::new("shift-left", SelectLeft, on), KeyBinding::new("shift-right", SelectRight, on),
        KeyBinding::new("shift-up", SelectUp, on), KeyBinding::new("shift-down", SelectDown, on),
        KeyBinding::new("home", Home, on), KeyBinding::new("end", End, on),
        KeyBinding::new("shift-home", SelectHome, on), KeyBinding::new("shift-end", SelectEnd, on),
        KeyBinding::new(main_key!("a"), SelectAll, on), KeyBinding::new(main_key!("c"), Copy, on), KeyBinding::new(main_key!("x"), Cut, on),
        KeyBinding::new(main_key!("v"), Paste, on), KeyBinding::new(main_key!("z"), Undo, on),
        KeyBinding::new("enter", Submit, on), KeyBinding::new("shift-enter", NewLine, on), KeyBinding::new("escape", Leave, on),
    ]);
    // A Mac moves by words with Option, everything else with Control.
    macro_rules! words {
        ($key:literal) => {
            cx.bind_keys([
                KeyBinding::new(concat!($key, "-left"), WordLeft, on), KeyBinding::new(concat!($key, "-right"), WordRight, on),
                KeyBinding::new(concat!($key, "-shift-left"), SelectWordLeft, on), KeyBinding::new(concat!($key, "-shift-right"), SelectWordRight, on),
                KeyBinding::new(concat!($key, "-backspace"), DeleteWord, on),
            ])
        };
    }
    if cfg!(target_os = "macos") { words!("alt") } else { words!("ctrl") }
}
