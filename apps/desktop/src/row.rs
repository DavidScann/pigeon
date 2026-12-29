//! One row of an open chat, drawn.

use crate::{
    motion::{CALM, Comes},
    core::{Item, Spot, Way, What},
    data::{Info, Kind, Message, Poll, Quote, links, reaction_line},
    engine::Read, files::{Still, size_words}, icons::icon, look::{Fill, along, faded, ground_ink, solid}, over,
    input::{TextBox, Typed},
    parts::{chat_face, dots, paint, person_face, round, wide},
    pick::Reactions, room::{Entry, Line, Room, way_words}, when,
};
use crate::reach::Reach;
use crate::scale::px;
use crate::sharp;
use gpui::{
    Anchor, AnimationExt, AnyElement, BorderStyle, ClickEvent, Context, Corners, Div, Entity, Focusable, FontWeight, HighlightStyle, InteractiveText, MouseButton, MouseDownEvent, ObjectFit, Pixels, SharedString,
    StyledText, UnderlineStyle, Window, canvas, div, linear_color_stop, linear_gradient, prelude::*, quad,
};
use serde_json::json;
use std::{cell::Cell, path::PathBuf, rc::Rc};

const ROUND: f32 = 18.;
/// The corner next to a bubble of the same person.
const SHARP: f32 = 4.;

pub fn draw(room: &mut Room, at: usize, window: &mut Window, cx: &mut Context<Room>) -> AnyElement {
    let Some(entry) = room.entries.get(at).cloned() else { return div().into_any_element() };
    let last = at + 1 == room.entries.len();
    let fresh = room.fresh(&entry);
    let drawn = div().w_full().when(last, |this| this.pb(px(12.))).child(match entry {
        Entry::Top => room.top(cx),
        Entry::Line(line) => row(room, &line, window, cx),
        Entry::Item(item) => waiting(room, &item, cx),
        Entry::Typing => typing(room, cx),
    });
    match fresh { Some(id) => drawn.comes(id, CALM, 0., 18.).into_any_element(), None => drawn.into_any_element() }
}

fn corners(own: bool, first: bool, last: bool) -> Corners<Pixels> {
    let (near_top, near_bottom) = (px(if first { ROUND } else { SHARP }), px(if last { ROUND } else { SHARP }));
    let far = px(ROUND);
    if own { Corners { top_left: far, bottom_left: far, top_right: near_top, bottom_right: near_bottom } }
    else { Corners { top_left: near_top, bottom_left: near_bottom, top_right: far, bottom_right: far } }
}

/// The ground of a bubble. One gradient goes over the whole window, and each bubble shows its part of it.
fn ground(fill: &Fill, corners: Corners<Pixels>) -> impl IntoElement + use<> {
    let stops = fill.stops.clone();
    canvas(|_, _, _| {}, move |bounds, (), window, _| {
        let tall = window.viewport_size().height;
        let (top, bottom) = (along(&stops, bounds.top() / tall), along(&stops, bounds.bottom() / tall));
        let shade = linear_gradient(180., linear_color_stop(solid(top), 0.), linear_color_stop(solid(bottom), 1.));
        window.paint_quad(quad(bounds, corners, shade, px(0.), gpui::transparent_black(), BorderStyle::default()));
    }).absolute().top_0().left_0().size_full()
}

fn fill_of(room: &Room, own: bool, cx: &gpui::App) -> Fill {
    let colors = paint(cx);
    if own { return room.look.own.clone(); }
    room.look.other.clone().unwrap_or(Fill { stops: vec![u32::from(colors.incoming) >> 8], ink: u32::from(colors.ink) >> 8 })
}

fn bubble(room: &Room, own: bool, first: bool, last: bool, cx: &gpui::App) -> Div {
    let fill = fill_of(room, own, cx);
    let corners = corners(own, first, last);
    div().relative().rounded_tl(corners.top_left).rounded_tr(corners.top_right).rounded_bl(corners.bottom_left).rounded_br(corners.bottom_right)
        .overflow_hidden().text_color(solid(fill.ink)).child(ground(&fill, corners))
}

/// Where a click in a text leads: to an address, or to someone by ID and the name used there.
enum Goes { To(String), Person(String, String) }

/// The text of a message with its links and names.
fn words(room: &Room, message: &Message, ink: gpui::Hsla, cx: &mut Context<Room>) -> Div {
    let text = message.body.clone();
    let mut marks: Vec<(std::ops::Range<usize>, HighlightStyle)> = Vec::new();
    let links = links(&text);
    for link in &links { marks.push((link.clone(), HighlightStyle { underline: Some(UnderlineStyle { thickness: px(1.), ..Default::default() }), ..Default::default() })); }
    for (name, _) in &message.mentions {
        if !links.iter().any(|link| link.start < name.end && name.start < link.end) { marks.push((name.clone(), HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() })); }
    }
    let taken: Vec<_> = marks.iter().map(|mark| mark.0.clone()).collect();
    let (shown, unseen, drawn) = crate::faces::laid_out(&text, &taken);
    marks.extend(unseen);
    marks.sort_by_key(|mark| mark.0.start);
    // A name opens the menu of its person. "@everyone" is nobody in particular.
    let people: Vec<_> = message.mentions.iter().filter(|(name, person)| !person.is_empty() && !links.iter().any(|link| link.start < name.end && name.start < link.end)).cloned().collect();
    let goes: Vec<Goes> = links.iter().map(|link| Goes::To(text[link.clone()].to_owned()))
        .chain(people.iter().map(|(name, person)| Goes::Person(person.clone(), text[name.clone()].trim_start_matches('@').to_owned()))).collect();
    let spots: Vec<_> = links.into_iter().chain(people.into_iter().map(|person| person.0)).collect();
    let text = StyledText::new(shown).with_highlights(marks);
    let (layout, this) = (text.layout().clone(), cx.entity());
    let faces = (!drawn.is_empty()).then(|| crate::faces::faces(layout.clone(), drawn, px(15.)));
    let text = InteractiveText::new(SharedString::from(format!("text-{}", message.id)), text)
        // Whoever selects a part of an address does not want to go there.
        .on_click(spots, move |at, window, cx| if this.read(cx).selected().is_none() { match &goes[at] {
            Goes::To(address) => cx.open_url(address),
            Goes::Person(id, name) => { let core = this.read(cx).core.clone(); tagged(&core, id, name, window.mouse_position(), window, cx); }
        } });
    select(room, message, layout, ink, cx).child(text).children(faces)
}

/// A text that is not a message yet, with letters of this size.
fn faced(text: &str, letters: f32) -> Div {
    let (text, unseen, drawn) = crate::faces::laid_out(text, &[]);
    let text = StyledText::new(text).with_highlights(unseen);
    let layout = text.layout().clone();
    div().relative().child(text).children((!drawn.is_empty()).then(|| crate::faces::faces(layout, drawn, px(letters))))
}

/// Holds the text of a message, which goes in next, and lets one select it.
fn select(room: &Room, message: &Message, layout: gpui::TextLayout, ink: gpui::Hsla, cx: &mut Context<Room>) -> Div {
    let id = message.id.clone();
    div().relative().cursor_text().child(room.selectable(&id, layout, ink))
        .on_mouse_down(MouseButton::Left, cx.listener(move |room, event: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            room.select_from(&id, event.click_count, event.modifiers.shift, event.position, cx);
        }))
}

/// The size a picture gets inside this space.
fn fit(still: &Still, wide: f32, tall: f32) -> (f32, f32) {
    let (width, height) = (still.width as f32, still.height as f32);
    let scale = (wide / width).min(tall / height).min(1.);
    ((width * scale).max(60.), (height * scale).max(40.))
}

fn veil(name: &'static str, part: Option<f32>) -> Div {
    div().absolute().top_0().left_0().size_full().flex().items_center().justify_center().child(
        div().size(px(48.)).rounded_full().bg(gpui::black().opacity(0.55)).text_color(gpui::white()).flex().items_center().justify_center().map(|this| match part {
            Some(part) => this.text_size(px(13.)).child(format!("{:.0}%", part * 100.)),
            None => this.child(icon(name, px(24.), gpui::white())),
        }))
}

/// An emoji alone.
pub const JUMBO: f32 = 38.;

/// A photo, film, GIF or sticker of a message, `token` telling which of its files.
fn picture(room: &Room, message: &Message, token: i64, name: &str, square: Option<f32>, cx: &mut Context<Room>) -> AnyElement {
    let colors = paint(cx);
    let (still, settled, part, seconds) = {
        let core = room.core.read(cx);
        let shown = core.media.of(&message.id);
        (shown.and_then(|shown| shown.stills.get(&token).cloned()), shown.is_some_and(|shown| shown.settled), shown.and_then(|shown| shown.fetching.get(&token).copied()),
            shown.map_or(0., |shown| shown.seconds))
    };
    let (wide, tall) = match message.kind { Kind::Sticker => (160., 160.), Kind::Gif => (280., 280.), _ => (340., 400.) };
    let size = square.map(|side| (side, side)).or(still.as_ref().map(|still| fit(still, wide, tall))).unwrap_or(match message.kind { Kind::Sticker => (120., 120.), _ => (240., 180.) });
    let sticker = message.kind == Kind::Sticker;
    let (clicked, held, id) = (message.clone(), message.clone(), format!("picture-{}-{token}", message.id));
    let corner = px(if square.is_some() { 6. } else { ROUND });
    div().id(gpui::ElementId::Name(id.into())).relative().w(px(size.0)).h(px(size.1)).rounded(corner).overflow_hidden().aria_label(message.kind.words())
        .when(!sticker, |this| this.cursor_pointer().reach_picture(message.kind.words(), colors.accent).on_click(cx.listener(move |room, _, window, cx| room.open(&clicked, token, window, cx))))
        // Of several in one row, the one under the pointer.
        .on_mouse_down(MouseButton::Right, cx.listener(move |room, event: &MouseDownEvent, window, cx| { cx.stop_propagation(); room.message_menu(&held, Some(token), event.position, window, cx); }))
        .map(|this| match still {
            Some(still) => this.child(if sticker { sharp::fitting(still.file, px(size.0), px(size.1), |_| {}).object_fit(ObjectFit::Contain) } else { sharp::filling(still.file, px(size.0), px(size.1)).object_fit(ObjectFit::Cover) }.size_full().rounded(corner)),
            None => this.bg(colors.field).flex().items_center().justify_center().text_color(colors.quiet).text_size(px(13.))
                .map(|this| if settled { this.child(if name.is_empty() { message.kind.words().to_owned() } else { name.to_owned() }) } else { this.child(dots("picture", colors.quiet, 6.)) }),
        })
        .when(part.is_some(), |this| this.child(veil("play", part)))
        .when(message.kind == Kind::Video && part.is_none(), |this| this.child(veil("play", None))
            .when(seconds > 0., |this| this.child(div().absolute().left(px(8.)).bottom(px(8.)).px(px(6.)).rounded(px(6.)).bg(gpui::black().opacity(0.55)).text_color(gpui::white()).text_size(px(12.)).child(when::clock(seconds)))))
        .into_any_element()
}

/// What a file is called. Of a sealed message only its words tell that.
pub fn name_of(room: &Room, message: &Message, token: i64, cx: &gpui::App) -> String {
    let said = room.core.read(cx).media.of(&message.id).and_then(|shown| shown.parts.iter().find(|part| part.0 == token)).map(|part| part.1.clone()).unwrap_or_default();
    if said.is_empty() && message.kind == Kind::Document { message.body.clone() } else { said }
}

/// Whether the words of a message are only the name of its file, which its bubble shows.
fn names_file(room: &Room, message: &Message, cx: &gpui::App) -> bool { message.kind == Kind::Document && name_of(room, message, first_token(room, message, cx), cx) == message.body }

/// Whether it is heard. Some send songs as files.
pub fn sounds(message: &Message, name: &str) -> bool { matches!(message.kind, Kind::Voice | Kind::Audio) || message.kind == Kind::Document && crate::sounds::named(name) }

/// The bars of a sound. Those before `done` have been heard. `seek` is told of the part that was clicked.
fn bars(id: &str, heights: &[u8], ink: gpui::Rgba, done: Option<f32>, seek: Option<Entity<Room>>) -> gpui::Div {
    let step = heights.len().div_ceil(40).max(1);
    let shown: Vec<u8> = heights.chunks(step).map(|part| part.iter().copied().max().unwrap_or(0).min(100)).collect();
    let count = shown.len();
    div().h(px(28.)).flex().items_center().children(shown.into_iter().enumerate().map(|(at, bar)| {
        let from = at as f32 / count as f32;
        let heard = done.is_none_or(|done| from < done);
        div().id(gpui::ElementId::Name(format!("bar-{id}-{at}").into())).h_full().px(px(1.)).flex().items_center()
            .child(div().w(px(3.)).rounded_full().bg(if heard { ink.into() } else { faded(ink, 0.4) }).h(px(3. + 23. * f32::from(bar) / 100.)))
            .when_some(seek.clone(), |this, room| this.on_click(move |_, _, cx| { cx.stop_propagation(); room.update(cx, |room, cx| room.seek_sound(f64::from(from), cx)); }))
    }))
}

/// A voice message or a file, in a bubble.
fn file(room: &Room, line: &Line, message: &Message, cx: &mut Context<Room>) -> AnyElement {
    let shown = room.core.read(cx).media.of(&message.id).cloned().unwrap_or_default();
    let ink = solid(fill_of(room, message.own, cx).ink);
    let parts = if shown.parts.is_empty() { vec![(0, String::new())] } else { shown.parts.clone() };
    div().flex().flex_col().gap(px(2.)).items_start().children(parts.into_iter().map(|(token, _)| {
        let clicked = message.clone();
        let part = shown.fetching.get(&token).copied();
        let name = name_of(room, message, token, cx);
        let heard = sounds(message, &name);
        let tune = room.tune.as_ref().filter(|tune| tune.is(&message.id, token));
        let (done, seek) = (tune.and_then(crate::sounds::Tune::part), tune.map(|_| cx.entity()));
        let name = if name.is_empty() { message.kind.words().to_owned() } else { name };
        let does = if !heard { name.clone() } else { format!("{} {name}", if tune.is_some_and(|tune| tune.playing) { "Pause" } else { "Play" }) };
        let key = format!("{}-{token}", message.id);
        let shaped = heard && !shown.bars.is_empty();
        let time = match tune { Some(tune) => Some(if tune.under_way() { tune.at } else { tune.long }), None if heard && shown.seconds > 0. => Some(shown.seconds), None => None };
        bubble(room, message.own, line.first, line.last, cx).id(gpui::ElementId::Name(format!("file-{key}").into())).cursor_pointer()
            .reach(gpui::Role::Button, does, ink)
            .on_click(cx.listener(move |room, _, window, cx| room.open(&clicked, token, window, cx)))
            .child(div().relative().px(px(12.)).py(px(9.)).flex().items_center().gap(px(10.))
                .child(div().size(px(34.)).flex_none().rounded_full().bg(faded(ink, 0.15)).flex().items_center().justify_center().map(|this| match part {
                    Some(part) => this.text_size(px(11.)).child(format!("{:.0}%", part * 100.)),
                    None => this.child(icon(if !heard { "file" } else if tune.is_some_and(|tune| tune.playing) { "pause" } else { "play" }, px(18.), ink)) }))
                .map(|this| if shaped { this.child(bars(&key, &shown.bars, ink, done, seek)) } else {
                    this.child(div().min_w_0().max_w(px(260.)).child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(name)).map(|this| match done {
                        Some(done) => this.child(bars(&key, &[0; 40], ink, Some(done), seek).h(px(16.))),
                        None => this.when(shown.size > 0, |this| this.child(div().text_size(px(12.)).text_color(faded(ink, 0.75)).child(size_words(shown.size)))),
                    }))
                })
                .when_some(time, |this, time| this.child(div().flex_none().text_size(px(12.)).child(when::clock(time))))).into_any_element()
    })).into_any_element()
}

fn card(room: &Room, message: &Message, wide: f32, cx: &mut Context<Room>) -> Option<AnyElement> {
    let card = message.card.clone()?;
    let colors = paint(cx);
    let id = message.id.clone();
    let file: Option<PathBuf> = (card.picture || room.core.read(cx).demo).then(|| { let id = id.clone();
        room.core.update(cx, |core, cx| core.side_picture(&format!("card/{id}"), &message.thread, |to| json!({ "card_picture": { "message": id, "to": to } }), cx)) }).flatten();
    let url = card.url.clone();
    let wide = wide.min(320.);
    // One that stands upright, like a reel's, is cut less than a page's.
    let tall = file.as_ref().map_or(0., |file| (wide * room.core.update(cx, |core, _| core.media.shape(file))).clamp(100., 400.));
    Some(div().id(gpui::ElementId::Name(format!("card-{id}").into())).w(px(wide)).rounded(px(ROUND)).overflow_hidden().bg(colors.incoming).text_color(colors.ink).cursor_pointer()
        .when(url.starts_with("https://") || url.starts_with("http://"), |this| this.reach(gpui::Role::Link, card.title.clone(), colors.ink).on_click(move |_, _, cx| cx.open_url(&url)))
        .when_some(file, |this, file| this.child(div().w_full().h(px(tall)).flex_none().overflow_hidden()
            .child(sharp::filling(file, px(wide), px(tall)).size_full().rounded_t(px(ROUND)).object_fit(ObjectFit::Cover))))
        .child(div().px(px(12.)).py(px(10.)).flex().flex_col().gap(px(2.))
            .when(!card.title.is_empty(), |this| this.child(div().font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(card.title)))
            .when(!card.subtitle.is_empty(), |this| this.child(div().text_size(px(13.)).text_color(colors.quiet).line_clamp(2).child(card.subtitle)))
            .when(!card.host.is_empty(), |this| this.child(div().text_size(px(12.)).text_color(colors.quiet).child(card.host)))).into_any_element())
}

/// A poll: up to three options with thin bars, to be marked and voted on here. A longer one has the rest in a window.
fn poll(room: &Room, poll: &Poll, cx: &mut Context<Room>) -> AnyElement {
    let colors = paint(cx);
    let marked = room.marked(poll);
    let (this, id) = (cx.entity(), poll.id);
    let shown = if poll.folds() { poll.leading(&marked) } else { poll.choices.iter().collect() };
    let rest = poll.choices.len() - shown.len();
    let rows: Vec<_> = shown.into_iter().enumerate().map(|(at, choice)| option(&this, room, poll, choice, at > 0, cx)).collect();
    let open = |add: bool| { let (this, poll) = (this.clone(), poll.clone()); move |_: &ClickEvent, window: &mut Window, cx: &mut gpui::App| Ballot::open(&this, &poll, add, window, cx) };
    let voting = room.voting == Some(id);
    div().id(("poll", id as u64)).w(px(360.)).p(px(12.)).rounded(px(ROUND)).bg(colors.incoming).text_color(colors.ink).flex().flex_col()
        .child(div().px(px(4.)).pb(px(6.)).child(div().font_weight(FontWeight::SEMIBOLD).child(poll.question.clone()))
            .when(poll.open, |this| this.child(div().text_size(px(13.)).text_color(colors.quiet).child(voters(poll, poll.mine().is_empty())))))
        .children(rows)
        .when(poll.open || rest > 0, |this| this.child(div().pt(px(4.)).flex().justify_between()
            .map(|this| if rest > 0 { this.child(link("more", format!("{rest} more options"), cx).on_click(open(false))) } else { this.child(div()) })
            .when(poll.open && poll.choices.len() < OPTIONS, |this| this.child(link("add", "Add option".into(), cx).on_click(open(true))))))
        .when(poll.open && (voting || marked != poll.mine()), |this| {
            let all = poll.clone();
            this.child(div().pt(px(6.)).flex().gap(px(8.)).child(vote(room, poll).flex_1().when(!voting, |this| this.on_click(cx.listener(move |room, _, _, cx| room.vote(&all, cx)))))
                .when(!voting, |this| this.child(wide("unmark", "Cancel", colors.button, colors.ink).on_click(cx.listener(move |room, _, _, cx| room.unmark(id, cx))))))
        }).into_any_element()
}

/// As many as the core sends.
const OPTIONS: usize = 100;

fn link(id: &'static str, says: String, cx: &gpui::App) -> gpui::Stateful<Div> {
    let colors = paint(cx);
    div().id(id).h(px(32.)).px(px(8.)).rounded(px(8.)).flex().items_center().text_size(px(14.)).text_color(colors.accent).cursor_pointer()
        .hover(|s| s.bg(gpui::Rgba { a: 0.07, ..colors.ink })).reach(gpui::Role::Button, says.clone(), colors.accent).child(says)
}

fn vote(room: &Room, poll: &Poll) -> gpui::Stateful<Div> {
    let voting = room.voting == Some(poll.id);
    wide("vote", if voting { "Sending…" } else if poll.mine().is_empty() { "Vote" } else { "Change vote" }, solid(room.look.own.stops[0]), solid(room.look.own.ink)).when(voting, |this| this.opacity(0.6))
}

/// How many voted, and that several options can be chosen.
fn voters(poll: &Poll, hint: bool) -> String {
    let people = match poll.people() { 0 => return SEVERAL.into(), 1 => "1 person voted".to_owned(), all => format!("{all} people voted") };
    if hint { format!("{people} · {SEVERAL}") } else { people }
}

/// An option: a mark, the words over a thin bar that is filled by the part of the voters who chose it, and who they are.
fn option(this: &gpui::Entity<Room>, room: &Room, poll: &Poll, choice: &crate::data::Choice, lined: bool, cx: &mut gpui::App) -> AnyElement {
    let colors = paint(cx);
    // The color of the chat.
    let accent = solid(room.look.keys);
    let on = room.marked(poll).contains(&choice.id);
    let tint = |part: f32| gpui::Rgba { a: part, ..colors.ink };
    let share = choice.votes as f32 / poll.people().max(1) as f32;
    let faces: Vec<_> = choice.voters.iter().take(3).enumerate().map(|(at, (id, name))| person_face(&room.core, id, name, 20., cx).when(at > 0, |this| this.ml(px(-6.)))).collect();
    let names = choice.voters.iter().map(|voter| voter.1.as_str()).collect::<Vec<_>>().join(", ");
    let (all, id, who, core, this) = (poll.clone(), choice.id, choice.clone(), room.core.clone(), this.clone());
    let filled = div().h_full().rounded_full().bg(accent);
    let filled = match room.grew(id) {
        Some(from) => filled.with_animation(("grows", id as u64), crate::motion::eased(CALM), move |this, part| this.w(gpui::relative(from + (share - from) * part))).into_any_element(),
        None => filled.w(gpui::relative(share)).into_any_element(),
    };
    div().w_full().flex_none().when(lined, |this| this.border_t_1().border_color(tint(0.08)))
        .child(div().id(("choice", id as u64)).w_full().min_h(px(44.)).px(px(4.)).py(px(7.)).rounded(px(8.)).flex().items_center().gap(px(10.))
            .when(poll.open, |row| row.cursor_pointer().hover(|s| s.bg(tint(0.06))).reach(gpui::Role::CheckBox, format!("{}, {}", choice.text, votes(choice.votes)), accent)
                .on_click(move |_, _, cx| this.update(cx, |room, cx| room.mark(&all, id, cx))))
            .when(poll.open || on, |this| this.child(div().size(px(18.)).flex_none().rounded(px(5.)).border_2().border_color(if on { accent } else { colors.quiet }).flex().items_center().justify_center()
                .when(on, |this| this.bg(accent).child(icon("check", px(12.), gpui::white())))))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(5.)).child(div().text_size(px(14.)).line_height(px(19.)).child(choice.text.clone()))
                .child(div().w_full().h(px(4.)).rounded_full().overflow_hidden().bg(tint(0.13)).when(choice.votes > 0, |this| this.child(filled))))
            // The same place for all, so that the bars can be compared.
            .child(div().w(px(84.)).flex_none().flex().justify_end().when(choice.votes > 0, |this| this.child(div().id(("who", id as u64)).flex_none().h(px(32.)).px(px(6.)).rounded(px(8.)).flex().items_center().children(faces)
                .child(div().ml(px(6.)).text_size(px(13.)).text_color(colors.quiet).child(choice.votes.to_string()))
                .when(!names.is_empty(), |this| this.cursor_pointer().hover(|s| s.bg(tint(0.08))).reach(gpui::Role::Button, format!("Show who voted for {}", who.text), accent).tooltip(crate::parts::tip(names))
                    .on_click(move |event: &ClickEvent, window, cx| {
                        cx.stop_propagation();
                        let view = cx.new(|_| Voters { core: core.clone(), choice: who.clone() });
                        over::popup(view, event.position(), Anchor::TopLeft, window, cx);
                    }))))))
        .into_any_element()
}

/// All options of a poll, in a window over the chat.
struct Ballot { room: gpui::Entity<Room>, poll: Poll, field: gpui::Entity<TextBox>, adding: bool, scroll: gpui::ScrollHandle, _seen: [gpui::Subscription; 2] }

impl Ballot {
    fn open(room: &gpui::Entity<Room>, poll: &Poll, add: bool, window: &mut Window, cx: &mut gpui::App) {
        let field = crate::people::line("Option", cx);
        let view = cx.new(|cx| {
            let seen = [cx.observe(room, |_, _, cx| cx.notify()), cx.subscribe_in(&field, window, |this: &mut Self, field, typed, window, cx| match typed {
                Typed::Submit => this.add(window, cx),
                Typed::Leave => { this.adding = false; field.update(cx, |field, cx| field.set("", window, cx)); cx.notify(); }
                _ => {}
            })];
            Self { room: room.clone(), poll: poll.clone(), field: field.clone(), adding: false, scroll: gpui::ScrollHandle::new(), _seen: seen }
        });
        over::page(view.clone(), window, cx);
        if add { view.update(cx, |this, cx| this.write(window, cx)); }
    }

    fn write(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.adding = true;
        window.focus(&self.field.focus_handle(cx), cx);
        self.scroll.scroll_to_bottom();
        cx.notify();
    }

    fn add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let words = self.field.read(cx).text().trim().to_owned();
        if words.is_empty() { return; }
        let poll = self.poll.id;
        self.room.update(cx, |room, cx| {
            let thread = room.spot.id.clone();
            room.core.update(cx, |core, cx| core.poll(&thread, json!({ "add_option": { "poll": poll, "option": words } }), "Option added", cx).detach());
        });
        self.adding = false;
        self.field.update(cx, |field, cx| field.set("", window, cx));
        cx.notify();
    }
}

impl Render for Ballot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let this = self.room.clone();
        // The newest state of it, as others vote meanwhile.
        if let Some(now) = this.read(cx).poll(self.poll.id) { self.poll = now; }
        let poll = self.poll.clone();
        // Taken out for the time of drawing, as the options need both it and the app.
        let (rows, button, ready) = this.update(cx, |room, cx| {
            let rows: Vec<_> = poll.choices.iter().enumerate().map(|(at, choice)| option(&this, room, &poll, choice, at > 0, cx)).collect();
            (rows, vote(room, &poll), room.voting != Some(poll.id) && room.marked(&poll) != poll.mine())
        });
        div().w(px(440.)).max_h(window.viewport_size().height * 0.7).flex().flex_col().rounded(px(16.)).bg(colors.popup).text_color(colors.ink).shadow_lg()
            .child(div().flex_none().px(px(20.)).pt(px(18.)).pb(px(8.)).flex().items_start().gap(px(8.))
                .child(div().flex_1().min_w_0().child(crate::parts::heading(poll.question.clone(), px(18.))).child(div().text_size(px(13.)).text_color(colors.quiet).child(voters(&poll, poll.open))))
                .child(round("close", "x", 32., colors.quiet, None, "Close").on_click(|_, window, cx| { over::close(window, cx); })))
            .child(div().id("options").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).px(px(16.)).children(rows)
                .when(poll.open && self.adding, |this| this.child(div().py(px(8.)).flex().gap(px(8.)).child(div().flex_1().min_w_0().px(px(12.)).py(px(8.)).rounded(px(8.)).bg(colors.field).child(self.field.clone()))
                    .child(wide("add", "Add", colors.button, colors.ink).on_click(cx.listener(|this, _, window, cx| this.add(window, cx)))))))
            .when(poll.open, |this| this.child(div().flex_none().px(px(16.)).py(px(14.)).flex().items_center().justify_between()
                .map(|this| if !self.adding && poll.choices.len() < OPTIONS { this.child(link("write", "Add option".into(), cx).on_click(cx.listener(|this, _, window, cx| this.write(window, cx)))) } else { this.child(div()) })
                .child(button.min_w(px(120.)).map(|this| if ready { this.on_click(cx.listener(|this, _, window, cx| {
                    let poll = this.poll.clone();
                    this.room.update(cx, |room, cx| room.vote(&poll, cx));
                    over::close(window, cx);
                })) } else { this.opacity(0.45).cursor_default() }))))
    }
}

const SEVERAL: &str = "Select one or more";

fn votes(count: i64) -> String { if count == 1 { "1 vote".into() } else { format!("{count} votes") } }

/// The picture of what is answered, small, or nothing while there is none to show.
fn answered(room: &Room, reply: &Quote, cx: &mut Context<Room>) -> Option<AnyElement> {
    let original = reply.pictured(&room.spot.id, room.rows.iter().find(|row| row.id == reply.id))?;
    room.core.update(cx, |core, cx| core.want_media(&original, cx));
    let shown = room.core.read(cx).media.of(&original.id)?;
    let still = shown.parts.first().and_then(|part| shown.stills.get(&part.0))?.clone();
    let (wide, tall) = fit(&still, 120., 120.);
    let picture = if original.kind == Kind::Sticker { sharp::fitting(still.file, px(wide), px(tall), |_| {}).object_fit(ObjectFit::Contain) } else { sharp::filling(still.file, px(wide), px(tall)).object_fit(ObjectFit::Cover) };
    // Fainter than one of its own, as on the phone.
    Some(div().relative().w(px(wide)).h(px(tall)).mb(px(-8.)).opacity(0.6).child(picture.size_full().rounded(px(12.)))
        .when(original.kind == Kind::Video, |this| this.child(div().absolute().top_0().left_0().size_full().flex().items_center().justify_center()
            .child(div().size(px(32.)).rounded_full().bg(gpui::black().opacity(0.55)).flex().items_center().justify_center().child(icon("play", px(16.), gpui::white()))))).into_any_element())
}

/// How wide what one says can be, so that it is clear whose it is.
fn widest(room: &Room) -> f32 { (room.pane * 0.68).min(564.) }

fn quote(room: &Room, id: &str, reply: &Quote, own: bool, by: &str, cx: &mut Context<Room>) -> AnyElement {
    let colors = paint(cx);
    let ink = ground_ink(&room.look, colors.quiet);
    let (target, text) = (reply.id.clone(), reply.text.clone());
    let picture = answered(room, reply, cx);
    div().id(gpui::ElementId::Name(format!("quote-{id}").into())).flex().flex_col().gap(px(3.)).map(|this| if own { this.items_end() } else { this.items_start() }).cursor_pointer().max_w_full().rounded(px(8.)).reach(gpui::Role::Button, format!("{by}: {text}"), ink)
        .on_click(cx.listener(move |room, _, _, cx| if !target.is_empty() { room.jump(target.clone(), cx) }))
        .child(div().px(px(12.)).flex().items_center().gap(px(5.)).text_size(px(12.)).text_color(ink).child(icon("reply", px(12.), ink)).child(by.to_owned()))
        // It goes a little under the answer. More would show as empty space beside a short one.
        .child(picture.unwrap_or_else(|| div().max_w(px(widest(room))).px(px(12.)).pt(px(6.)).pb(px(13.)).mb(px(-8.)).rounded(px(ROUND)).bg(faded(colors.incoming, if room.look.themed() { 0.75 } else { 0.55 })).text_size(px(13.)).text_color(colors.quiet)
            .child(div().line_clamp(2).child(text)).into_any_element())).into_any_element()
}

/// A call that is over, on the side of whoever made it, with a key to call again.
fn called(room: &Room, message: &Message, cx: &mut Context<Room>) -> Option<AnyElement> {
    let (call, colors, own) = (message.call()?, paint(cx), message.own);
    let (spot, video) = (room.spot.clone(), call.video);
    let detail = call.detail.map_or_else(|| when::divider(message.at, when::now_ms()), str::to_owned);
    let again = if own { "Call again" } else { "Call back" };
    let (sign, ground, ink) = if call.missed { ("phone-missed", solid(crate::call::RED), solid(0xffffff)) } else { (if video { "video" } else { "phone" }, colors.button, colors.ink) };
    let card = div().w(px(240.)).p(px(12.)).rounded(px(ROUND)).bg(colors.incoming).text_color(colors.ink).flex().flex_col().gap(px(12.))
        .child(div().flex().items_center().gap(px(12.))
            .child(div().size(px(40.)).flex_none().rounded_full().bg(ground).flex().items_center().justify_center().child(icon(sign, px(20.), ink)))
            .child(div().flex_1().min_w_0().child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(call.title.to_owned())).child(div().text_size(px(13.)).text_color(colors.quiet).child(detail))))
        .child(wide(gpui::ElementId::Name(format!("again-{}", message.id).into()), again, colors.button, colors.ink)
            .on_click(cx.listener(move |room, _, _, cx| room.core.update(cx, |core, cx| core.call(&spot, video, cx)))));
    let picture = (!own).then(|| sender(&room.core, message, cx));
    Some(div().w_full().px(px(14.)).py(px(4.)).flex().items_end().gap(px(8.)).when(own, |this| this.justify_end()).children(picture)
        .child(div().id(gpui::ElementId::Name(format!("at-{}", message.id).into())).tooltip(crate::parts::tip(when::full(message.at))).child(card)).into_any_element())
}

fn row(room: &mut Room, line: &Line, _: &mut Window, cx: &mut Context<Room>) -> AnyElement {
    let colors = paint(cx);
    let message = &line.message;
    let ink = ground_ink(&room.look, colors.quiet);
    for one in if line.photos.is_empty() { std::slice::from_ref(message) } else { &line.photos } { room.core.update(cx, |core, cx| core.want_media(one, cx)); }
    let time = line.time.clone().map(|time| div().w_full().pt(px(20.)).pb(px(10.)).text_center().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(ink).child(time));
    if let Some(call) = called(room, message, cx) { return div().children(time).child(call).into_any_element(); }
    if message.event {
        return div().children(time).child(div().w_full().px(px(48.)).py(px(8.)).flex().flex_col().items_center().gap(px(8.)).text_center().text_size(px(12.)).text_color(ink)
            .child(message.body.clone()).when_some(message.poll.as_ref(), |this, one| this.child(div().text_left().text_size(px(15.)).child(poll(room, one, cx))))).into_any_element();
    }
    let own = message.own;
    let wide = widest(room);
    let group = SharedString::from(format!("row-{}", message.id));

    let mut stack: Vec<AnyElement> = Vec::new();
    if room.spot.group && !own && line.first && message.reply.is_none() && let Some(name) = &message.sender_name {
        let shown = room.member(&message.sender).map_or(name.as_str(), |member| member.shown());
        stack.push(div().pl(px(12.)).pb(px(2.)).text_size(px(12.)).text_color(ink).child(shown.to_owned()).into_any_element());
    }
    if message.pinned { stack.push(div().px(px(12.)).flex().items_center().gap(px(4.)).text_size(px(12.)).text_color(ink).child(icon("pin", px(12.), ink)).child("Pinned").into_any_element()); }
    if let Some(reply) = message.reply.as_ref().filter(|_| !message.unsent) {
        let who = if own { "You" } else { message.sender_name.as_deref().and_then(|name| name.split_whitespace().next()).unwrap_or("They") };
        let to = if reply.own { if own { "yourself" } else { "you" } } else { reply.name.as_deref().unwrap_or("a message") };
        stack.push(quote(room, &message.id, reply, own, &format!("{who} replied to {to}"), cx));
    }
    let body = if message.unsent {
        div().px(px(12.)).py(px(8.)).rounded(px(ROUND)).border_1().border_color(faded(ink, 0.35)).text_color(ink).italic().child(if own { "You unsent a message" } else { "This message was unsent" }).into_any_element()
    } else if !line.photos.is_empty() {
        let across = if line.photos.len() == 2 || line.photos.len() == 4 { 2 } else { 3 };
        let side = ((wide.min(420.) - 4. * (across - 1) as f32) / across as f32).floor();
        div().w(px(side * across as f32 + 4. * (across - 1) as f32)).flex().flex_wrap().gap(px(4.)).children(line.photos.iter().map(|one| picture(room, one, first_token(room, one, cx), "", Some(side), cx))).into_any_element()
    } else {
        let mut parts: Vec<AnyElement> = Vec::new();
        match message.kind {
            kind if kind.pictured() => {
                let files = room.core.read(cx).media.of(&message.id).map(|shown| shown.parts.clone()).unwrap_or_default();
                if files.len() > 1 {
                    let across = if files.len() == 2 || files.len() == 4 { 2 } else { 3 };
                    let side = ((wide.min(420.) - 4. * (across - 1) as f32) / across as f32).floor();
                    parts.push(div().w(px(side * across as f32 + 4. * (across - 1) as f32)).flex().flex_wrap().gap(px(4.)).children(files.iter().map(|(token, name)| picture(room, message, *token, name, Some(side), cx))).into_any_element());
                } else {
                    let (token, name) = files.first().cloned().unwrap_or_default();
                    parts.push(picture(room, message, token, &name, None, cx));
                }
            }
            Kind::Voice | Kind::Audio | Kind::Document => parts.push(file(room, line, message, cx)),
            _ => {}
        }
        if message.jumbo() { let size = JUMBO * message.grown(); parts.push(div().text_size(px(size)).line_height(px(size * 1.25)).child({
            let (text, unseen, drawn) = crate::faces::laid_out(&message.body, &[]);
            let text = StyledText::new(text).with_highlights(unseen);
            let layout = text.layout().clone();
            select(room, message, layout.clone(), ground_ink(&room.look, colors.ink), cx).child(text).children((!drawn.is_empty()).then(|| crate::faces::faces(layout, drawn, px(size))))
        }).into_any_element()); }
        else if !message.body.is_empty() && !names_file(room, message, cx) {
            parts.push(bubble(room, own, line.first, line.last, cx).max_w(px(wide)).child(div().relative().px(px(12.)).py(px(8.)).text_size(px(15.)).line_height(px(20.)).child(words(room, message, solid(fill_of(room, own, cx).ink).into(), cx))).into_any_element());
        }
        parts.extend(card(room, message, wide, cx));
        if let Some(one) = &message.poll { parts.push(poll(room, one, cx)); }
        let plain = |icon_name: &'static str, text: String| bubble(room, own, line.first, line.last, cx).child(div().relative().px(px(12.)).py(px(8.)).flex().items_center().gap(px(8.))
            .child(icon(icon_name, px(18.), solid(fill_of(room, own, cx).ink))).child(text));
        match (&message.place, &message.contact) {
            (Some((latitude, longitude, name)), _) => {
                let url = format!("https://www.openstreetmap.org/?mlat={latitude}&mlon={longitude}#map=16/{latitude}/{longitude}");
                parts.push(plain("map-pin", if name.is_empty() { "Location".into() } else { name.clone() }).id(gpui::ElementId::Name(format!("place-{}", message.id).into())).cursor_pointer().reach(gpui::Role::Link, "Location", colors.accent).on_click(move |_, _, cx| cx.open_url(&url)).into_any_element());
            }
            (_, Some(name)) => parts.push(plain("users", name.clone()).into_any_element()),
            _ if parts.is_empty() => {
                let once = message.kind.once();
                let text = if once { "Open Messenger on your phone to see this." } else { message.kind.label().unwrap_or("Unavailable message") };
                parts.push(plain(if once { "image" } else { "file" }, text.into()).into_any_element());
            }
            _ => {}
        }
        div().flex().flex_col().gap(px(2.)).when(own, |this| this.items_end()).when(!own, |this| this.items_start()).children(parts).into_any_element()
    };

    let (reactions, count) = { let core = room.core.read(cx); reaction_line(message.reactions.as_deref().unwrap_or_default(), message.mine.as_deref(), core.chosen.get(&message.id).map(String::as_str)) };
    let reacted = !reactions.is_empty() && !message.unsent;
    let marked = room.marked.as_deref().is_some_and(|id| line.ids().any(|one| one == id));
    let pill = reacted.then(|| {
        let shown = message.clone();
        div().id(gpui::ElementId::Name(format!("reactions-{}", message.id).into())).absolute().bottom(px(-15.)).map(|this| if own { this.right(px(6.)) } else { this.left(px(6.)) })
            .h(px(22.)).px(px(6.)).flex().items_center().gap(px(3.)).rounded_full().bg(colors.incoming).border_1().border_color(colors.panel).text_color(colors.ink).text_size(px(12.)).cursor_pointer()
            .child(reactions).when(count > 1, |this| this.child(count.to_string()))
            .reach(gpui::Role::Button, "Reactions", colors.ink).on_click(cx.listener(move |room, event: &ClickEvent, window, cx| reacted_by(room, &shown, event.position(), window, cx)))
    });
    let acts = (!message.unsent).then(|| {
        let (one, two, three) = (message.clone(), message.clone(), message.clone());
        let id = |what: &str| gpui::ElementId::Name(format!("{what}-{}", message.id).into());
        let can = room.can_send();
        let keys = [
            can.then(|| round(id("react"), "smile", 28., ink, None, "React").on_click(cx.listener(move |room, event: &ClickEvent, window, cx| {
                let view = cx.new(|_| Reactions { core: room.core.clone(), message: one.clone() });
                over::popup(view, event.position() - gpui::point(px(0.), px(18.)), Anchor::BottomCenter, window, cx);
            }))),
            can.then(|| round(id("reply"), "reply", 28., ink, None, "Reply").on_click(cx.listener(move |room, _, window, cx| room.reply(&two, window, cx)))),
            Some(round(id("more"), "ellipsis", 28., ink, None, "More").on_click(cx.listener(move |room, event: &ClickEvent, window, cx| room.message_menu(&three, None, event.position(), window, cx)))),
        ];
        let keys: Vec<_> = keys.into_iter().flatten().map(|key| key.shown_over(group.clone())).collect();
        div().flex_none().flex().items_center()
            // The one used most is next to the message.
            .children(if own { keys.into_iter().rev().collect::<Vec<_>>() } else { keys })
    });
    let held = message.clone();
    let body = div().relative().min_w_0().max_w(px(wide)).when(marked, |this| this.opacity(0.6)).child(body).children(pill)
        .on_mouse_down(MouseButton::Right, cx.listener(move |room, event: &MouseDownEvent, window, cx| if !held.unsent { cx.stop_propagation(); room.message_menu(&held, None, event.position, window, cx) }));
    let at = div().id(gpui::ElementId::Name(format!("at-{}", message.id).into())).flex().items_center().gap(px(4.)).tooltip(crate::parts::tip(when::full(message.at)))
        .map(|this| if own { this.children(acts).child(body) } else { this.child(body).children(acts) });
    stack.push(at.into_any_element());
    if reacted { stack.push(div().h(px(14.)).into_any_element()); }
    let foot = [message.edited.then_some("Edited").filter(|_| !message.unsent), line.status].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    if !foot.is_empty() { stack.push(div().px(px(12.)).text_size(px(11.)).text_color(ink).child(foot).into_any_element()); }

    let mut readers: Vec<AnyElement> = message.readers.iter().take(8).map(|(id, name)| person_face(&room.core, id, name, 15., cx).into_any_element()).collect();
    if line.seen { let title = room.title(); readers = vec![chat_face(&room.core, &room.spot.id, None, &title, 15., colors.panel, cx).into_any_element()]; }
    let names = if line.seen { "Seen".to_owned() } else { format!("Seen by {}", message.readers.iter().map(|reader| reader.1.as_str()).collect::<Vec<_>>().join(", ")) };
    let picture = if own { None } else if line.last { Some(sender(&room.core, message, cx)) } else { Some(div().w(px(28.)).flex_none().into_any_element()) };
    div().group(group).children(time).pt(px(if line.first && line.time.is_none() { 8. } else { 2. }))
        .child(div().w_full().px(px(14.)).flex().items_end().gap(px(8.)).when(own, |this| this.justify_end()).children(picture)
            .child(div().min_w_0().flex().flex_col().gap(px(2.)).when(own, |this| this.items_end()).when(!own, |this| this.items_start()).children(stack)))
        .when(!readers.is_empty(), |this| this.child(div().px(px(14.)).pt(px(4.)).flex().justify_end().child(
            div().id(gpui::ElementId::Name(format!("seen-{}", message.id).into())).flex().gap(px(2.)).children(readers)
                .when(message.more_readers > 0, |this| this.child(div().text_size(px(11.)).text_color(ink).child(format!("+{}", message.more_readers)))).tooltip(crate::parts::tip(names)))))
        .into_any_element()
}

pub fn first_token(room: &Room, message: &Message, cx: &gpui::App) -> i64 { room.core.read(cx).media.of(&message.id).and_then(|shown| shown.parts.first()).map_or(0, |part| part.0) }

/// The picture beside a message, which opens a menu about the person.
fn sender(core: &gpui::Entity<crate::core::Core>, message: &Message, cx: &mut Context<Room>) -> AnyElement {
    let (id, name) = (message.sender.clone(), message.sender_name.clone().unwrap_or_default());
    let place = Rc::new(Cell::new(gpui::Bounds::default()));
    let says = if name.is_empty() { crate::data::NOBODY.to_owned() } else { name.clone() };
    div().id(gpui::ElementId::Name(format!("sender-{}", message.id).into())).relative().flex_none().rounded_full().cursor_pointer().hover(|s| s.opacity(0.85))
        .reach_picture(says.clone(), paint(cx).ink).tooltip(crate::parts::tip(says))
        .child(person_face(core, &id, &name, 28., cx))
        .child(canvas({ let place = place.clone(); move |bounds, _, _| place.set(bounds) }, |_, _, _, _| {}).absolute().top_0().left_0().size_full())
        .on_click(cx.listener(move |room, _, window, cx| person_menu(room, &id, &name, place.get().origin, window, cx))).into_any_element()
}

/// Messenger's menu about a person. Calls need a chat with them.
fn person_menu(room: &mut Room, id: &str, name: &str, at: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Room>) {
    let Some(person) = id.parse::<i64>().ok().filter(|person| *person > 0) else { return };
    let here = room.peer() == Some(id);
    let (id, name) = (id.to_owned(), if name.is_empty() { crate::data::NOBODY.to_owned() } else { name.to_owned() });
    let asked = room.core.read(cx).ask(cx, { let id = id.clone(); move |place| {
        let blocked = place.chat("", json!({ "person": { "person": id } })).is_ok_and(|found| found.flag("blocked"));
        let thread = place.chat("", json!({ "chat_with": { "person": id } })).ok().and_then(|found| found.words("thread"));
        let chat = thread.and_then(|thread| { let info = place.chat(&thread, json!({ "info": {} })).ok()?; Some((thread, Info::read(&info).encrypted)) });
        (blocked, chat)
    } });
    let core = room.core.clone();
    cx.spawn_in(window, async move |_, cx| {
        let (blocked, chat) = asked.await;
        let _ = cx.update(|window, cx| {
            let mut items = Vec::new();
            if !here && !blocked {
                let (core, id, name) = (core.clone(), id.clone(), name.clone());
                items.push(over::item("message-circle", "Message", move |window, cx| crate::people::message(&core, &id, &name, window, cx)));
            }
            items.push(over::item("circle-user-round", "View profile", move |_, cx| cx.open_url(&format!("https://www.facebook.com/profile.php?id={person}"))));
            items.push({ let (core, name) = (core.clone(), name.clone()); if blocked {
                over::item("user-round-x", "Unblock", move |_, cx| core.update(cx, |core, cx| core.change("", json!({ "unblock": { "person": person } }), "Unblocked", cx).detach()))
            } else {
                over::item("user-round-x", "Block", move |window, cx| {
                    let core = core.clone();
                    over::ask(over::Question { title: format!("Block {name}?"), text: "You won’t get messages or calls from them.".into(), button: "Block", danger: true, field: None,
                        act: Box::new(move |_, _, cx| core.update(cx, |core, cx| core.change("", json!({ "block_person": { "person": person } }), "Blocked", cx).detach())) }, window, cx);
                })
            } });
            let spot = chat.filter(|_| !blocked).map(|(id, encrypted)| Spot { id, name, encrypted, group: false });
            for (sign, words, video) in [("phone-line", "Audio call", false), ("video-line", "Video chat", true)] {
                let (core, spot) = (core.clone(), spot.clone());
                let off = spot.is_none();
                items.push(over::item(sign, words, move |_, cx| if let Some(spot) = &spot { core.update(cx, |core, cx| core.call(spot, video, cx)) }).off(off));
            }
            over::menu(items, at - gpui::point(px(0.), px(10.)), Anchor::BottomLeft, window, cx);
        });
    }).detach();
}

/// The short menu at someone's name in a message.
fn tagged(core: &gpui::Entity<crate::core::Core>, id: &str, shown: &str, at: gpui::Point<Pixels>, window: &mut Window, cx: &mut gpui::App) {
    let Some(person) = id.parse::<i64>().ok().filter(|person| *person > 0) else { return };
    let (core, id, shown) = (core.clone(), id.to_owned(), shown.to_owned());
    let own = *core.read(cx).place.account == *id;
    let asked = core.read(cx).ask(cx, { let id = id.clone(); move |place| place.chat("", json!({ "person": { "person": id } })) });
    window.spawn(cx, async move |cx| {
        let found = asked.await.unwrap_or_default();
        let name = found.words("name").unwrap_or(shown);
        let _ = cx.update(|window, cx| {
            let mut items = Vec::new();
            if !own && !found.flag("blocked") {
                let name = name.clone();
                items.push(over::item("message-circle", "Send message", move |window, cx| crate::people::message(&core, &id, &name, window, cx)));
            }
            items.push(over::item("circle-user-round", "View profile", move |_, cx| cx.open_url(&format!("https://www.facebook.com/profile.php?id={person}"))));
            over::named_menu(Some(name.into()), items, at, Anchor::TopLeft, window, cx);
        });
    }).detach();
}

/// Who reacted with what.
fn reacted_by(room: &mut Room, message: &Message, at: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Room>) {
    let (thread, id) = (message.thread.clone(), message.id.clone());
    let asked = room.core.read(cx).ask(cx, move |place| place.chat(&thread, json!({ "reaction_people": { "message": id, "after": null } })));
    let (core, message) = (room.core.clone(), message.clone());
    cx.spawn_in(window, async move |_, cx| {
        let Ok(found) = asked.await else { return };
        let people = found.rows("people").iter().map(|row| (row.text("id").to_owned(), row.words("name").unwrap_or_else(|| crate::data::NOBODY.into()), row.text("emoji").to_owned())).collect();
        let _ = cx.update(|window, cx| { let view = cx.new(|_| People { core, message, people }); over::popup(view, at, Anchor::TopLeft, window, cx); });
    }).detach();
}

struct People { core: gpui::Entity<crate::core::Core>, message: Message, people: Vec<(String, String, String)> }

impl Render for People {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let me = self.core.read(cx).place.account.clone();
        div().id("reacted").w(px(280.)).max_h(px(320.)).overflow_y_scroll().p(px(8.)).children(self.people.iter().enumerate().map(|(at, (id, name, emoji))| {
            let mine = **id == *me;
            div().id(at).h(px(46.)).px(px(8.)).flex().items_center().gap(px(10.)).rounded(px(8.)).child(person_face(&self.core, id, name, 32., cx))
                .child(div().flex_1().min_w_0().child(div().truncate().child(name.clone())).when(mine, |this| this.child(div().text_size(px(12.)).text_color(colors.quiet).child("Click to remove"))))
                .child(div().text_size(px(20.)).child(emoji.clone()))
                .when(mine, |this| this.cursor_pointer().hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, "Remove reaction", colors.ink).on_click(cx.listener({ let emoji = emoji.clone(); move |this, _, window, cx| {
                    this.core.update(cx, |core, cx| core.react(&this.message, &emoji, cx));
                    over::close(window, cx);
                } })))
        }))
    }
}

/// Who voted for one option of a poll.
struct Voters { core: gpui::Entity<crate::core::Core>, choice: crate::data::Choice }

impl Render for Voters {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let more = self.choice.votes - self.choice.voters.len() as i64;
        div().id("voters").w(px(280.)).max_h(px(320.)).overflow_y_scroll().p(px(8.))
            .child(div().px(px(8.)).pt(px(4.)).font_weight(FontWeight::SEMIBOLD).child(self.choice.text.clone()))
            .child(div().px(px(8.)).pb(px(4.)).text_size(px(13.)).text_color(colors.quiet).child(votes(self.choice.votes)))
            .children(self.choice.voters.iter().map(|(id, name)| div().h(px(46.)).px(px(8.)).flex().items_center().gap(px(10.))
                .child(person_face(&self.core, id, name, 32., cx)).child(div().flex_1().min_w_0().truncate().child(name.clone()))))
            .when(more > 0, |this| this.child(div().p(px(8.)).text_size(px(13.)).text_color(colors.quiet).child(format!("and {more} more"))))
    }
}

/// Something of the account's own that is not a saved message yet.
fn waiting(room: &Room, item: &Item, cx: &mut Context<Room>) -> AnyElement {
    let colors = paint(cx);
    let ink = ground_ink(&room.look, colors.quiet);
    let id = item.id;
    let body = match &item.what {
        What::Text if !messenger_app::emoji::large(&item.text) && !messenger_app::emoticons::alone(&item.text) => bubble(room, true, true, true, cx).child(div().relative().px(px(12.)).py(px(8.)).text_size(px(15.)).line_height(px(20.)).child(faced(&item.text, 15.))).into_any_element(),
        What::Text => div().text_size(px(38.)).line_height(px(48.)).child(faced(&item.text, 38.)).into_any_element(),
        What::Large(size) => { let size = JUMBO * messenger_app::emoji::grown(*size); div().text_size(px(size)).line_height(px(size * 1.25)).child(item.text.clone()).into_any_element() }
        What::File(file) if file.text("mime").starts_with("image/") || file.flag("gif") => {
            let still = Still { file: file.text("path").into(), width: file.number("width").max(1) as u32, height: file.number("height").max(1) as u32 };
            let size = if file.number("width") > 0 { if item.kind() == Kind::Gif { fit(&still, 280., 280.) } else { fit(&still, 340., 400.) } } else { (240., 180.) };
            div().relative().w(px(size.0)).h(px(size.1)).rounded(px(ROUND)).overflow_hidden().child(sharp::filling(still.file, px(size.0), px(size.1)).size_full().rounded(px(ROUND)).object_fit(ObjectFit::Cover))
                .when_some(item.part.filter(|part| *part < 1.), |this, part| this.child(veil("image", Some(part)))).into_any_element()
        }
        What::File(file) if file.flag("voice") => {
            let shape: Vec<u8> = file["shape"].as_array().into_iter().flatten().skip(1).filter_map(|bar| u8::try_from(bar.as_u64()?).ok()).collect();
            let ink = solid(room.look.own.ink);
            bubble(room, true, true, true, cx).child(div().relative().px(px(12.)).py(px(9.)).flex().items_center().gap(px(10.))
                .child(div().size(px(34.)).flex_none().rounded_full().bg(faded(ink, 0.15)).flex().items_center().justify_center().map(|this| match item.part.filter(|part| *part < 1.) {
                    Some(part) => this.text_size(px(11.)).child(format!("{:.0}%", part * 100.)), None => this.child(icon("play", px(18.), ink)) }))
                .child(bars(&id.to_string(), &shape, ink, None, None)).child(div().text_size(px(12.)).child(when::clock(file["shape"][0].as_f64().unwrap_or(0.))))).into_any_element()
        }
        What::File(file) => bubble(room, true, true, true, cx).child(div().relative().px(px(12.)).py(px(10.)).flex().items_center().gap(px(10.)).child(icon(if item.kind() == Kind::Video { "video" } else { "file" }, px(20.), solid(room.look.own.ink)))
            .child(file.text("name").to_owned()).when_some(item.part.filter(|part| *part < 1.), |this, part| this.child(format!("{:.0}%", part * 100.)))).into_any_element(),
        What::Sticker(_) | What::Copied(..) => {
            let media = &room.core.read(cx).media;
            let file = match &item.what {
                What::Sticker(sticker) => ["moving", "listed"].iter().find_map(|sort| media.picture(&format!("{sort}/{sticker}"))),
                What::Copied(_, message) => media.still(message),
                _ => None,
            };
            div().size(px(140.)).when_some(file, |this, file| this.child(sharp::fitting(file, px(140.), px(140.), |_| {}).size_full().object_fit(ObjectFit::Contain))).into_any_element()
        }
    };
    let stuck = matches!(item.way, Way::Failed | Way::Unsure);
    let act = |name: &'static str, words: &'static str| div().id((name, id)).text_color(solid(room.look.keys)).font_weight(FontWeight::SEMIBOLD).cursor_pointer().reach(gpui::Role::Button, words, solid(room.look.keys)).child(words);
    div().w_full().pt(px(3.)).px(px(14.)).flex().flex_col().items_end().gap(px(3.))
        .when_some(item.reply.as_ref(), |this, reply| this.child(quote(room, &id.to_string(), reply, true, &format!("You replied to {}", if reply.own { "yourself" } else { reply.name.as_deref().unwrap_or("a message") }), cx)))
        .child(div().max_w(px(widest(room))).when(!stuck && item.way != Way::Sent, |this| this.opacity(0.75)).child(body))
        .child(div().px(px(12.)).flex().gap(px(10.)).text_size(px(11.)).text_color(if item.way == Way::Failed && !room.look.themed() { colors.danger.into() } else { ink }).child(way_words(item.way))
            .when(stuck, |this| this.child(act("again", if item.way == Way::Failed { "Try again" } else { "Send again" }).on_click(cx.listener(move |room, _, _, cx| room.core.update(cx, |core, cx| core.send_again(id, cx)))))
                .child(act("drop", "Dismiss").on_click(cx.listener(move |room, _, _, cx| room.core.update(cx, |core, cx| core.forget(id, cx)))))))
        .into_any_element()
}

fn typing(room: &Room, cx: &mut Context<Room>) -> AnyElement {
    let names = room.core.read(cx).typing.get(&room.spot.id).cloned().unwrap_or_default();
    let ink = ground_ink(&room.look, paint(cx).quiet);
    let fill = fill_of(room, false, cx);
    let title = room.title();
    let who = names.first().and_then(|name| room.info.as_ref()?.members.iter().find(|member| member.shown() == name || member.name == *name)).map(|member| (member.id.clone(), member.shown().to_owned()));
    let picture = match who { Some((id, name)) => person_face(&room.core, &id, &name, 28., cx), None => chat_face(&room.core, &room.spot.id, room.peer(), &title, 28., paint(cx).panel, cx) };
    div().px(px(14.)).pt(px(8.)).flex().items_end().gap(px(8.)).child(picture)
        .child(div().child(bubble(room, false, true, true, cx).child(div().relative().px(px(14.)).py(px(14.)).child(dots("typing", solid(fill.ink), 7.)))))
        .when(room.spot.group, |this| this.child(div().text_size(px(12.)).text_color(ink).child(names.join(", ")))).into_any_element()
}
