//! Selecting the text of messages with the pointer, across several if one likes, to copy a part of it.

use crate::room::{Entry, Room};
use crate::scale::px;
use gpui::{App, Bounds, Context, Entity, Hsla, IntoElement, MouseButton, MouseMoveEvent, Pixels, Point, TextLayout, Window, canvas, fill, point, prelude::*};
use std::{cell::RefCell, ops::Range, rc::Rc};
use unicode_segmentation::UnicodeSegmentation;

/// A place in the text of a message: its id, and how many bytes come before.
type Place = (String, usize);

#[derive(Default)]
pub struct Selection {
    /// Where it began and where the pointer went to, in no order.
    ends: Option<(Place, Place)>,
    /// The button is still held.
    held: bool,
    /// The texts on the screen, as they were drawn last.
    seen: Seen,
}

type Seen = Rc<RefCell<Vec<(String, TextLayout)>>>;

/// The word or the space around a place in a text.
pub fn word(text: &str, at: usize) -> Range<usize> {
    let found = text.split_word_bound_indices().find(|(start, word)| at < start + word.len()).or(text.split_word_bound_indices().next_back());
    found.map_or(0..0, |(start, word)| start..start + word.len())
}

/// The part of the message at `here` that lies between two places, each with the number of its message.
fn part(one: (usize, usize), two: (usize, usize), here: usize, text: &str) -> Option<Range<usize>> {
    let (from, to) = (one.min(two), one.max(two));
    if here < from.0 || here > to.0 { return None; }
    let part = if here == from.0 { from.1 } else { 0 }..if here == to.0 { to.1.min(text.len()) } else { text.len() };
    // The message may have been edited since.
    text.get(part.clone()).filter(|part| !part.is_empty()).map(|_| part)
}

/// The place in a drawn text nearest to a point of the window.
fn nearest(layout: &TextLayout, at: Point<Pixels>) -> usize {
    let (bounds, row) = (layout.bounds(), layout.line_height());
    if at.y < bounds.top() { return 0; }
    let (mut start, mut top) = (0, bounds.top());
    for line in layout.line_layouts() {
        let tall = line.size(row).height;
        if at.y < top + tall {
            let (Ok(index) | Err(index)) = line.closest_index_for_position(point((at.x - bounds.left()).max(px(0.)), at.y - top), row);
            return start + index;
        }
        (start, top) = (start + line.len() + 1, top + tall);
    }
    layout.len()
}

/// The ground of a part of a text, row by row.
fn grounds(layout: &TextLayout, part: Range<usize>) -> Vec<Bounds<Pixels>> {
    let (bounds, row) = (layout.bounds(), layout.line_height());
    let (Some(from), Some(to)) = (layout.position_for_index(part.start), layout.position_for_index(part.end)) else { return Vec::new() };
    let rows = ((to.y - from.y) / row).round() as usize;
    (0..=rows).map(|at| {
        let top = from.y + row * at as f32;
        let left = if at == 0 { from.x } else { bounds.left() };
        let right = if at == rows { to.x } else { bounds.right() };
        Bounds::from_corners(point(left, top), point(right.max(left), top + row))
    }).collect()
}

impl Room {
    fn texts(&self) -> impl Iterator<Item = (usize, &str, &str)> {
        self.entries.iter().enumerate().filter_map(|(at, entry)| match entry {
            Entry::Line(line) if !line.message.unsent => Some((at, line.message.id.as_str(), line.message.body.as_str())),
            _ => None,
        })
    }

    fn chosen(&self) -> Option<((usize, usize), (usize, usize))> {
        let (one, two) = self.selection.ends.as_ref()?;
        if one == two { return None; }
        let number = |place: &Place| self.texts().find(|text| text.1 == place.0).map(|text| (text.0, place.1));
        Some((number(one)?, number(two)?))
    }

    /// The selected part of this message.
    pub fn selected_in(&self, id: &str) -> Option<Range<usize>> {
        let (one, two) = self.chosen()?;
        self.texts().find(|text| text.1 == id).and_then(|(here, _, text)| part(one, two, here, text))
    }

    /// All that is selected, a line for each message.
    pub fn selected(&self) -> Option<String> {
        let (one, two) = self.chosen()?;
        let parts: Vec<&str> = self.texts().filter_map(|(here, _, text)| part(one, two, here, text).map(|part| &text[part])).collect();
        (!parts.is_empty()).then(|| parts.join("\n"))
    }

    pub fn copy_selected(&self, cx: &mut App) -> bool {
        let Some(text) = self.selected() else { return false };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        true
    }

    pub fn select_none(&mut self, cx: &mut Context<Self>) {
        self.selection.held = false;
        if self.selection.ends.take().is_some() { cx.notify(); }
    }

    /// The button went down on the text of a message.
    pub fn select_from(&mut self, id: &str, clicks: usize, extend: bool, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(index) = self.selection.seen.borrow().iter().find(|text| text.0 == id).map(|text| nearest(&text.1, at)) else { return };
        let Some(text) = self.texts().find(|text| text.1 == id).map(|text| text.2.to_owned()) else { return };
        let part = match clicks { 1 => index..index, 2 => word(&text, index), _ => 0..text.len() };
        let to = (id.to_owned(), part.end);
        let from = self.selection.ends.take().filter(|_| extend && clicks == 1).map_or((id.to_owned(), part.start), |ends| ends.0);
        self.selection.ends = Some((from, to));
        // A word or a whole message stays as it is while the hand trembles.
        self.selection.held = clicks == 1;
        cx.notify();
    }

    fn select_to(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button != Some(MouseButton::Left) { self.selection.held = false; return; }
        let away = |layout: &TextLayout| { let bounds = layout.bounds(); (bounds.top() - event.position.y).max(event.position.y - bounds.bottom()).max(px(0.)) };
        let to = self.selection.seen.borrow().iter().min_by(|one, two| away(&one.1).as_f32().total_cmp(&away(&two.1).as_f32())).map(|(id, layout)| (id.clone(), nearest(layout, event.position)));
        if let (Some(to), Some(ends)) = (to, &mut self.selection.ends) && ends.1 != to { ends.1 = to; cx.notify(); }
    }

    /// Goes under everything of the chat: follows the pointer wherever it goes while the button is held.
    pub fn follow_pointer(&mut self, room: Entity<Self>) -> impl IntoElement + use<> {
        self.selection.seen.borrow_mut().clear();
        let held = self.selection.held;
        canvas(|_, _, _| {}, move |_, (), window: &mut Window, _| if held {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| if phase.capture() { room.update(cx, |room, cx| room.select_to(event, cx)); });
        }).absolute().size_0()
    }

    /// Goes right under the text of a message, and shows what of it is selected.
    pub fn selectable(&self, id: &str, layout: TextLayout, ink: Hsla) -> impl IntoElement + use<> {
        let (part, seen, id) = (self.selected_in(id), self.selection.seen.clone(), id.to_owned());
        canvas(|_, _, _| {}, move |_, (), window: &mut Window, _| {
            for ground in part.map(|part| grounds(&layout, part)).unwrap_or_default() { window.paint_quad(fill(ground, ink.opacity(0.3))); }
            seen.borrow_mut().push((id, layout));
        }).absolute().size_0()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_found_around_a_place() {
        let text = "Chào bạn, 👍🏽 ok";
        assert_eq!(&text[word(text, 0)], "Chào");
        assert_eq!(&text[word(text, 7)], "bạn");
        assert_eq!(&text[word(text, text.find('👍').unwrap())], "👍🏽");
        assert_eq!(&text[word(text, text.len())], "ok");
        assert_eq!(word("", 0), 0..0);
    }

    #[test]
    fn a_selection_goes_over_several_messages_either_way() {
        for (one, two) in [((1, 2), (3, 1)), ((3, 1), (1, 2))] {
            let parts: Vec<_> = ["zero", "one", "two", "three", "four"].iter().enumerate().map(|(here, text)| part(one, two, here, text)).collect();
            assert_eq!(parts, [None, Some(2..3), Some(0..3), Some(0..1), None]);
        }
        assert_eq!(part((0, 3), (0, 1), 0, "word"), Some(1..3));
    }

    #[test]
    fn an_edited_message_cannot_break_a_selection() {
        assert_eq!(part((0, 1), (0, 9), 0, "word"), Some(1..4));
        assert_eq!(part((0, 9), (1, 1), 0, "word"), None);
        // In the middle of a letter.
        assert_eq!(part((0, 1), (0, 3), 0, "ạbc"), None);
    }
}
