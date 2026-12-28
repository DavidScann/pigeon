//! Notes and stories, drawn: the row over the chats, the sheet of one note, and the page a story fills.

use crate::{
    core::Core, engine::Read, files, film::{Ended, Film}, icons::icon, song::Song, input::{TextBox, Typed}, look::faded, motion::{CALM, eased}, over,
    parts::{chat_face, dots, face, paint, person_face, round, wide}, people::line,
    stories::{Card, NOTE_LIMIT, Person, REACTIONS, Sort, audience}, when::{ago, now_ms},
};
use crate::reach::{Follow, Reach};
use crate::scale::px;
use gpui::{
    Anchor, AnimationExt, AnyElement, App, ClickEvent, Context, Div, Entity, FocusHandle, Focusable, FontWeight, ObjectFit, ScrollHandle, Subscription, Task, Window, div, img, point,
    prelude::*, };
use serde_json::json;
use std::{path::{Path, PathBuf}, time::{Duration, Instant}};

/// How wide one person is in the row.
const TILE: f32 = 84.;
pub const TALL: f32 = 132.;
/// How long a photo stays before the next one comes.
const STAYS: f32 = 6.;
const BEAT: Duration = Duration::from_millis(33);
/// Longer than this, the button is held and not clicked.
const CLICK: Duration = Duration::from_millis(250);

fn picture(core: &Entity<Core>, person: &Person, size: f32, ground: gpui::Rgba, cx: &mut App) -> Div {
    if person.own { return person_face(core, &person.id, &person.name, size, cx); }
    if let Some(thread) = &person.thread { return chat_face(core, thread, Some(&person.id), &person.name, size, ground, cx); }
    let (id, who) = (person.id.clone(), format!("story/face-{}", person.id));
    face(core.update(cx, |core, cx| core.side_picture(&who, "", |to| json!({ "story_face": { "person": id, "to": to } }), cx)), &person.name, size)
}

/// Opens the story of a person, or the chat where there is none. The note has a click of its own.
fn open(core: &Entity<Core>, person: &Person, event: &ClickEvent, window: &mut Window, cx: &mut App) {
    if person.own { return Sheet::open(core, person, event, window, cx); }
    if person.has_story() { return Page::open(core, &person.id, window, cx); }
    chat(core, person, window, cx);
}

fn chat(core: &Entity<Core>, person: &Person, window: &mut Window, cx: &mut App) {
    match person.thread.clone() { Some(thread) => core.update(cx, |core, cx| core.show_thread(&thread, cx)), None => crate::people::message(core, &person.id, &person.name, window, cx) }
}

pub struct Row { core: Entity<Core>, scroll: ScrollHandle, sliding: Option<Task<()>>, _seen: Subscription }

impl Row {
    pub fn new(core: &Entity<Core>, cx: &mut Context<Self>) -> Self {
        Self { core: core.clone(), scroll: ScrollHandle::new(), sliding: None, _seen: cx.observe(core, |_, _, cx| cx.notify()) }
    }

    /// Most of the row's width further on.
    fn slide(&mut self, on: bool, cx: &mut Context<Self>) {
        let from = self.scroll.offset().x;
        let far = self.scroll.bounds().size.width * 0.8;
        let to = (if on { from - far } else { from + far }).max(-self.scroll.max_offset().x).min(px(0.));
        if cx.reduce_motion() { self.scroll.set_offset(point(to, px(0.))); return cx.notify(); }
        self.sliding = Some(cx.spawn(async move |this, cx| for step in 1..=16 {
            cx.background_executor().timer(Duration::from_millis(16)).await;
            let part = 1. - (1. - step as f32 / 16.).powi(4);
            let _ = this.update(cx, |this, cx| { this.scroll.set_offset(point(from + (to - from) * part, px(0.))); cx.notify(); });
        }));
    }

    fn tile(&self, person: &Person, cx: &mut Context<Self>) -> AnyElement {
        let colors = paint(cx);
        let (story, unseen, note) = (person.has_story(), person.unseen(), person.note().map(Card::words));
        let ring = if unseen { colors.accent } else { colors.button };
        let bubble = note.or(person.own.then(|| "Share a note…".to_owned()));
        let quiet = person.own && person.note().is_none();
        let name = if person.own { "Your note".to_owned() } else { person.name.split_whitespace().next().unwrap_or(&person.name).to_owned() };
        let (one, two, noted, own) = (person.clone(), person.clone(), person.clone(), person.own);
        div().id(gpui::ElementId::Name(format!("story-{}", person.id).into())).relative().flex_none().w(px(TILE)).h(px(TALL)).pt(px(34.)).flex().flex_col().items_center().rounded(px(12.)).cursor_pointer().hover(|s| s.bg(colors.hover))
            .reach(gpui::Role::Button, if story { format!("{name}, story") } else { name.clone() }, colors.ink)
            .child(div().size(px(66.)).flex_none().rounded_full().border_2().border_color(if story { ring.into() } else { gpui::transparent_black() }).flex().items_center().justify_center().child(picture(&self.core, person, 58., colors.panel, cx)))
            .when(person.own && !story, |this| this.child(div().absolute().top(px(78.)).right(px(12.)).size(px(22.)).rounded_full().bg(colors.accent).border_2().border_color(colors.panel).flex().items_center().justify_center().child(icon("plus", px(14.), gpui::white()))))
            .when_some(bubble, |this, words| this.child(div().absolute().top(px(4.)).left_0().w_full().flex().justify_center().child(
                div().id(gpui::ElementId::Name(format!("note-{}", person.id).into())).cursor_pointer().hover(|s| s.bg(colors.button)).reach(gpui::Role::Button, if own { words.clone() } else { format!("{name}: {words}") }, colors.ink)
                    .on_click(cx.listener(move |this, event, window, cx| { cx.stop_propagation(); Sheet::open(&this.core, &noted, event, window, cx) }))
                    .max_w(px(TILE - 4.)).px(px(9.)).py(px(5.)).rounded(px(13.)).bg(colors.popup).border_1().border_color(colors.line).shadow_md().text_size(px(11.)).line_height(px(14.))
                    .text_color(if quiet { colors.quiet } else { colors.ink }).child(div().line_clamp(2).text_ellipsis().child(words)))))
            .child(div().w_full().px(px(4.)).pt(px(4.)).truncate().text_center().text_size(px(12.)).text_color(if unseen { colors.ink } else { colors.quiet }).child(name))
            .on_click(cx.listener(move |this, event, window, cx| open(&this.core, &one, event, window, cx)))
            .when(!own, |this| this.on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, event: &gpui::MouseDownEvent, window, cx| {
                cx.stop_propagation();
                let (core, person) = (this.core.clone(), two.clone());
                over::menu(vec![over::item("chats", "Message", move |window, cx| chat(&core, &person, window, cx))], event.position, Anchor::TopLeft, window, cx);
            })))
            .into_any_element()
    }
}

impl Render for Row {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let (mut people, loaded, me) = { let core = self.core.read(cx); (core.story_row(), core.stories.loaded || !core.online(), (core.place.account.to_string(), core.me.clone())) };
        // One's own place is there at once, whatever the network does.
        if people.first().is_none_or(|first| !first.own) { people.insert(0, Person { id: me.0, name: me.1, own: true, ..Person::default() }); }
        let tiles: Vec<AnyElement> = people.iter().map(|person| self.tile(person, cx)).collect();
        let at = self.scroll.offset().x;
        let more = -at + px(4.) < self.scroll.max_offset().x;
        let side = |id: &'static str, name: &'static str, says: &'static str| round(id, name, 30., colors.ink, Some(colors.popup), says).shadow_md();
        // An arrow keeps the pointer from the picture under it, and so from the row: it stays by itself then.
        div().id("stories").group("stories").relative().w_full().h(px(TALL))
            .child(div().id("stories-row").size_full().px(px(4.)).flex().overflow_x_scroll().restrict_scroll_to_axis().track_scroll(&self.scroll).follow(&self.scroll).children(tiles)
                .when(!loaded, |this| this.children((0..3).map(|at| div().flex_none().w(px(TILE)).pt(px(38.)).flex().flex_col().items_center().gap(px(9.)).opacity(0.6 - 0.15 * at as f32)
                    .child(div().size(px(58.)).rounded_full().bg(colors.field)).child(div().w(px(46.)).h(px(9.)).rounded_full().bg(colors.field))))))
            .when(at < px(-4.), |this| this.child(div().absolute().left(px(4.)).top(px(52.)).block_mouse_except_scroll().invisible().group_hover("stories", |s| s.visible()).hover(|s| s.visible()).child(side("stories-back", "chevron-left", "Previous").on_click(cx.listener(|this, _, _, cx| this.slide(false, cx))))))
            .when(more, |this| this.child(div().absolute().right(px(4.)).top(px(52.)).block_mouse_except_scroll().invisible().group_hover("stories", |s| s.visible()).hover(|s| s.visible()).child(side("stories-on", "chevron-right", "Next").on_click(cx.listener(|this, _, _, cx| this.slide(true, cx))))))
    }
}

/// Reactions and a line to answer with, under a note and under a story. Once an answer is sent, the keys go `back`.
struct Answers { core: Entity<Core>, thread: Option<String>, card: Card, field: Entity<TextBox>, busy: bool, picture: Option<PathBuf>, back: Option<FocusHandle>, _typed: Subscription }

impl Answers {
    fn new(core: &Entity<Core>, person: &Person, card: &Card, back: Option<FocusHandle>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let field = line("Send message", cx);
        cx.new(|cx| {
            let typed = cx.subscribe_in(&field, window, |this: &mut Self, _, typed, window, cx| match typed {
                Typed::Submit => this.send(window, cx),
                Typed::Leave => window.defer(cx, |window, cx| { over::close(window, cx); }),
                _ => cx.notify(),
            });
            Self { core: core.clone(), thread: person.thread.clone(), card: card.clone(), field, busy: false, picture: None, back, _typed: typed }
        })
    }

    fn writing(&self, window: &Window, cx: &App) -> bool { self.busy || !self.field.read(cx).text().is_empty() || self.field.focus_handle(cx).is_focused(window) }

    fn react(&mut self, emoji: &'static str, cx: &mut Context<Self>) {
        if self.busy { return; }
        self.busy = true;
        let what = json!({ "story_react": { "story": self.card.id, "emoji": emoji } });
        let done = self.core.update(cx, |core, cx| core.story_change("", what, ["Reaction sent", "Couldn’t send your reaction", "Couldn’t confirm that your reaction was sent"], cx));
        self.finish(done, false, cx);
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.field.read(cx).text().trim().to_owned();
        let Some(thread) = self.thread.clone().filter(|_| !self.busy && !text.is_empty()) else { return };
        self.busy = true;
        self.field.update(cx, |field, cx| field.set("", window, cx));
        if let Some(back) = &self.back { window.focus(back, cx); }
        cx.notify();
        let (core, card, outbox) = (self.core.clone(), self.card.id.clone(), self.core.read(cx).outbox());
        // An encrypted chat cannot look the story up, so a small picture of it goes along.
        let small = self.picture.clone().map(|file| cx.background_executor().spawn(async move { files::smaller(&file, &outbox, 320).and_then(|file| files::still(&file)) }));
        cx.spawn(async move |this, cx| {
            let small = match small { Some(small) => small.await, None => None };
            let what = json!({ "story_reply": { "story": card, "text": text, "picture": small.as_ref().map(|small| &small.file),
                "width": small.as_ref().map_or(0, |small| small.width), "height": small.as_ref().map_or(0, |small| small.height) } });
            let done = core.update(cx, |core, cx| core.story_change(&thread, what, ["Reply sent", "Couldn’t send your reply", "Couldn’t confirm that your reply was sent"], cx));
            let _ = this.update(cx, |this, cx| this.finish(done, true, cx));
        }).detach();
    }

    fn finish(&mut self, done: Task<bool>, answered: bool, cx: &mut Context<Self>) {
        cx.notify();
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                if done && answered && this.card.sort == Sort::Note { let card = this.card.id.clone(); this.core.update(cx, |core, cx| { core.stories.answered(&card); cx.notify(); }); }
                cx.notify();
            });
        }).detach();
    }
}

impl Render for Answers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let page = self.card.sort != Sort::Note;
        let (ink, ground): (gpui::Hsla, gpui::Hsla) = if page { (gpui::white(), gpui::white().opacity(0.18)) } else { (colors.ink.into(), colors.field.into()) };
        self.field.update(cx, |field, _| field.colors(ink, faded(ink, 0.7), if page { ink } else { colors.accent.into() }));
        let empty = self.field.read(cx).text().trim().is_empty();
        div().w_full().flex().flex_col().gap(px(10.)).when(self.busy, |this| this.opacity(0.6))
            .child(div().flex().justify_between().children(REACTIONS.map(|emoji| div().id(emoji).size(px(38.)).flex().items_center().justify_center().rounded_full().cursor_pointer().text_size(px(24.)).line_height(px(32.)).hover(move |s| s.bg(faded(ink, 0.14))).active(|s| s.opacity(0.6))
                .reach(gpui::Role::Button, format!("React with {emoji}"), ink).child(emoji).on_click(cx.listener(move |this, _, _, cx| { cx.stop_propagation(); this.react(emoji, cx) })))))
            .when(self.thread.is_some() && self.card.answerable, |this| this.child(div().h(px(40.)).pl(px(14.)).pr(px(4.)).flex().items_center().gap(px(6.)).rounded_full().bg(ground).text_color(ink).child(self.field.clone())
                .when(!empty, |this| this.child(round("answer", "send", 32., ink, None, "Send").on_click(cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.send(window, cx) }))))))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Asking { Nothing, Delete }

/// One note: another person's with an answer to it, or one's own with a new one.
struct Sheet { song: Option<Entity<Song>>, core: Entity<Core>, person: Person, answers: Option<Entity<Answers>>, field: Entity<TextBox>, writing: bool, asking: Asking, audience: Option<String>, busy: bool, _subs: [Subscription; 2] }

impl Sheet {
    fn open(core: &Entity<Core>, person: &Person, event: &ClickEvent, window: &mut Window, cx: &mut App) {
        let (core, person) = (core.clone(), person.clone());
        let field = cx.new(|cx| TextBox::new("Share a note…", 3, cx));
        let answers = person.note().filter(|_| !person.own).cloned().map(|card| Answers::new(&core, &person, &card, None, window, cx));
        let writing = person.own && person.note().is_none();
        let focus = if writing { Some(field.focus_handle(cx)) } else { answers.as_ref().map(|answers| answers.read(cx).field.focus_handle(cx)) };
        let sheet = cx.new(|cx| {
            let typed = cx.subscribe_in(&field, window, |this: &mut Self, _, typed, window, cx| match typed {
                Typed::Submit => this.share(cx),
                Typed::Leave => window.defer(cx, |window, cx| { over::close(window, cx); }),
                _ => cx.notify(),
            });
            let seen = cx.observe(&core, |_, _, cx| cx.notify());
            let song = person.note().and_then(|note| Song::of(&core, note, cx));
            if let Some(song) = &song { cx.observe(song, |_, _, cx| cx.notify()).detach(); }
            let this = Self { song, core: core.clone(), person: person.clone(), answers, field, writing, asking: Asking::Nothing, audience: None, busy: false, _subs: [typed, seen] };
            if person.own { this.ask_audience(cx); }
            this
        });
        over::popup(sheet, event.position(), Anchor::TopLeft, window, cx);
        if let Some(focus) = focus { window.focus(&focus, cx); }
    }

    fn ask_audience(&self, cx: &mut Context<Self>) {
        let core = self.core.read(cx);
        let (asked, demo) = (core.ask_far("", json!({ "note_audience": {} })), core.demo);
        cx.spawn(async move |this, cx| {
            let code = if demo { Some("FRIENDS".to_owned()) } else { asked.await.ok().and_then(|answer| answer.words("audience")) };
            let _ = this.update(cx, |this, cx| { if this.audience.is_none() { this.audience = code; } cx.notify(); });
        }).detach();
    }

    fn length(&self, cx: &App) -> usize { self.field.read(cx).text().trim().encode_utf16().count() }

    fn share(&mut self, cx: &mut Context<Self>) {
        let (text, length) = (self.field.read(cx).text().trim().to_owned(), self.length(cx));
        let Some(to) = self.audience.clone().filter(|_| !self.busy && (1..=NOTE_LIMIT).contains(&length)) else { return };
        self.change(json!({ "new_note": { "text": text, "audience": to } }), ["Your note was shared.", "Couldn’t share your note", "Couldn’t confirm that your note was shared"], cx);
    }

    /// Changes something and goes away once that is settled.
    fn change(&mut self, what: serde_json::Value, words: [&'static str; 3], cx: &mut Context<Self>) {
        self.busy = true;
        cx.notify();
        let done = self.core.update(cx, |core, cx| core.story_change("", what, words, cx));
        let depth = over::depth();
        let window = cx.active_window();
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| { this.busy = false; cx.notify(); });
            // Only while this sheet is still the topmost thing.
            if done && let Some(window) = window { let _ = window.update(cx, |_, window, cx| if over::depth() == depth { over::close(window, cx); }); }
        }).detach();
    }

    fn add_photo(&mut self, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Add to story".into()) });
        let outbox = self.core.read(cx).outbox();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = asked.await else { return };
            let Some(file) = files.into_iter().next() else { return };
            let small = cx.background_executor().spawn(async move { files::smaller(&file, &outbox, 2048) }).await;
            let _ = this.update(cx, |this, cx| match small {
                Some(small) => this.change(json!({ "new_story_photo": { "path": small } }), ["Added to your story", "Couldn’t add to your story", "Couldn’t confirm that it was added to your story"], cx),
                None => this.core.update(cx, |core, cx| core.say("Couldn’t open this photo.", cx)),
            });
        }).detach();
    }
}

impl Render for Sheet {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = paint(cx);
        let small = |words: String| div().text_size(px(12.)).text_color(colors.quiet).child(words);
        let head = div().flex().items_center().gap(px(12.)).child(picture(&self.core, &self.person, 44., colors.popup, cx))
            .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(if self.person.own { "Your note".to_owned() } else { self.person.name.clone() }))
                .when_some(self.person.note(), |this, note| this.child(small(ago(note.at * 1000, now_ms())))));
        let sheet = div().w(px(330.)).p(px(16.)).flex().flex_col().gap(px(14.)).child(head);
        let said = self.person.note().filter(|_| !self.writing).map(|note| div().flex().flex_col().gap(px(10.))
            .when(!note.text.is_empty(), |this| this.child(div().px(px(14.)).py(px(10.)).rounded(px(16.)).bg(colors.incoming).text_size(px(16.)).line_height(px(22.)).child(note.text.clone())))
            .children(self.song.clone()));
        let id = self.person.id.clone();
        let story = self.person.has_story().then(|| wide("view-story", if self.person.own { "View your story" } else { "View story" }, colors.button, colors.ink).on_click(cx.listener(move |this, _, window, cx| {
            let (core, id) = (this.core.clone(), id.clone());
            over::close(window, cx);
            Page::open(&core, &id, window, cx);
        })));
        if !self.person.own { return sheet.children(said).children(self.answers.clone()).children(story).into_any_element(); }
        if self.asking == Asking::Delete {
            let Some(note) = self.person.note().map(|note| note.id.clone()) else { return sheet.into_any_element() };
            return sheet.child("Are you sure you want to delete this note?").when(self.busy, |this| this.opacity(0.6)).child(div().flex().gap(px(8.))
                .child(wide("keep-note", "Cancel", colors.button, colors.ink).flex_1().on_click(cx.listener(|this, _, _, cx| { this.asking = Asking::Nothing; cx.notify(); })))
                .child(wide("delete-note", "Delete", gpui::rgb(0xd0353f), gpui::white()).flex_1().on_click(cx.listener(move |this, _, _, cx| if !this.busy {
                    this.change(json!({ "delete_story": { "story": note } }), ["Your note was deleted.", "Couldn’t delete it", "Couldn’t confirm that it was deleted"], cx);
                })))).into_any_element();
        }
        let add = wide("add-story", "Add to story", colors.button, colors.ink).flex_1().on_click(cx.listener(|this, _, _, cx| if !this.busy { this.add_photo(cx) }));
        if !self.writing {
            return sheet.children(said).child(div().flex().gap(px(8.))
                .child(wide("new-note", "New note", colors.button, colors.ink).flex_1().on_click(cx.listener(|this, _, window, cx| { this.writing = true; this.song = None; let focus = this.field.focus_handle(cx); window.focus(&focus, cx); cx.notify(); })))
                .child(wide("ask-delete", "Delete", colors.button, colors.danger).flex_1().on_click(cx.listener(|this, _, _, cx| { this.asking = Asking::Delete; cx.notify(); }))))
                .child(div().flex().child(add)).children(story).into_any_element();
        }
        self.field.update(cx, |field, _| field.colors(colors.ink, colors.quiet, colors.accent));
        let length = self.length(cx);
        let can = !self.busy && self.audience.is_some() && (1..=NOTE_LIMIT).contains(&length);
        let codes: Vec<&str> = ["CONTACTS", "FRIENDS", "PUBLIC"].into_iter().chain(self.audience.as_deref().filter(|code| *code == "CUSTOM")).collect();
        let who: Vec<AnyElement> = codes.into_iter().map(|code| {
            let on = self.audience.as_deref() == Some(code);
            let to = code.to_owned();
            div().id(gpui::ElementId::Name(code.to_owned().into())).h(px(34.)).px(px(8.)).flex().items_center().justify_between().rounded(px(8.)).cursor_pointer().hover(|s| s.bg(colors.hover)).reach(gpui::Role::Button, audience(code), colors.ink).aria_selected(on).child(audience(code))
                .when(on, |this| this.child(icon("check", px(18.), colors.accent))).on_click(cx.listener(move |this, _, _, cx| { this.audience = Some(to.clone()); cx.notify(); })).into_any_element()
        }).collect();
        let _ = window;
        sheet.child(div().px(px(14.)).py(px(10.)).rounded(px(16.)).bg(colors.field).child(self.field.clone())
                .child(div().pt(px(4.)).flex().justify_end().text_size(px(12.)).text_color(if length > NOTE_LIMIT { colors.danger } else { colors.quiet }).child(format!("{length}/{NOTE_LIMIT}"))))
            .child(div().child(small("Who can see your note?".into()).pb(px(4.))).children(who))
            .child(div().flex().gap(px(8.)).child(add)
                .child(wide("share-note", if self.busy { "Sharing…" } else { "Share" }, colors.fill, gpui::white()).flex_1().when(!can, |this| this.opacity(0.45).cursor_default()).on_click(cx.listener(|this, _, _, cx| this.share(cx)))))
            .children(story).into_any_element()
    }
}

/// Whether a story stays paused after the button was down on it this long.
fn pauses(pressed: Duration, paused: bool) -> bool { !paused && pressed < CLICK }

/// The stories of one person after another. A photo stays a few seconds and a video to its end, unless one writes or holds it.
pub struct Page {
    core: Entity<Core>,
    /// Who can be gone through, by number.
    people: Vec<String>,
    who: usize,
    at: usize,
    cards: Vec<Card>,
    /// Seconds that the one shown was looked at.
    past: f32,
    beat: Instant,
    held: bool,
    /// Since when the button is down on it, and whether it was paused then.
    pressed: Option<(Instant, bool)>,
    asking: bool,
    answers: Option<Entity<Answers>>,
    film: Option<(Entity<Film>, [Subscription; 2])>,
    /// The video shown was asked for.
    asked: bool,
    /// It cannot play here, so it is offered to another app.
    outside: bool,
    focus: FocusHandle,
    _clock: Task<()>,
}

impl Page {
    pub fn open(core: &Entity<Core>, person: &str, window: &mut Window, cx: &mut App) {
        let read = core.read(cx);
        let own = read.stories.of(person).is_some_and(|person| person.own);
        let people: Vec<String> = if own { vec![person.to_owned()] } else { read.story_row().into_iter().filter(|one| !one.own && one.has_story() && one.cards.is_some()).map(|one| one.id).collect() };
        let Some(who) = people.iter().position(|one| one == person) else { return core.update(cx, |core, cx| core.say("Couldn’t load story", cx)) };
        let (core, focus) = (core.clone(), cx.focus_handle());
        let page = cx.new(|cx| {
            let clock = cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor().timer(BEAT).await;
                if this.update_in(cx, |page: &mut Self, window, cx| page.tick(window, cx)).is_err() { return; }
            });
            let mut page = Self { core, people, who, at: 0, cards: Vec::new(), past: 0., beat: Instant::now(), held: false, pressed: None, asking: false, answers: None, film: None, asked: false, outside: false, focus: focus.clone(), _clock: clock };
            page.enter(true, window, cx);
            page
        });
        over::page(page, window, cx);
        window.focus(&focus, cx);
    }

    fn person(&self, cx: &App) -> Option<Person> { self.core.read(cx).stories.of(self.people.get(self.who)?).cloned() }

    /// Takes up a person's stories: at the first one not seen, or at the last when one comes back.
    fn enter(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.cards = self.person(cx).map(|person| person.stories()).unwrap_or_default();
        self.at = if on { self.cards.iter().position(|card| !card.seen).unwrap_or(0) } else { self.cards.len().saturating_sub(1) };
        self.show(window, cx);
    }

    fn press(&mut self, cx: &mut Context<Self>) {
        self.pressed = Some((Instant::now(), self.held));
        self.held = true;
        cx.notify();
    }

    /// Held, it goes on when let go. A click pauses it, or lets it go on.
    fn let_go(&mut self, cx: &mut Context<Self>) {
        let Some((since, paused)) = self.pressed.take() else { return };
        self.held = pauses(since.elapsed(), paused);
        cx.notify();
    }

    fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.past, self.held, self.pressed, self.asking, self.film, self.asked, self.outside) = (0., false, None, false, None, false, false);
        let person = self.person(cx);
        self.answers = match (person, self.cards.get(self.at)) { (Some(person), Some(card)) if !person.own => Some(Answers::new(&self.core, &person, card, Some(self.focus.clone()), window, cx)), _ => None };
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn turn(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if on && self.at + 1 < self.cards.len() { self.at += 1; return self.show(window, cx); }
        if !on && self.at > 0 { self.at -= 1; return self.show(window, cx); }
        if on && self.who + 1 < self.people.len() { self.who += 1; return self.enter(true, window, cx); }
        if !on && self.who > 0 { self.who -= 1; return self.enter(false, window, cx); }
        if on { window.defer(cx, |window, cx| { over::close(window, cx); }); } else { self.show(window, cx); }
    }

    /// The picture of the one shown, once it is here. For a film, its still.
    fn file(&self, card: &Card, cx: &mut Context<Self>) -> Option<PathBuf> {
        #[cfg(feature = "demo")]
        if self.core.read(cx).demo { return Some(crate::demo::story(&card.id)); }
        let (id, still) = (card.id.clone(), card.sort == Sort::Video);
        self.core.update(cx, |core, cx| core.side_picture(&format!("story/{id}"), "", |to| json!({ "story_file": { "story": id, "still": still, "to": to } }), cx))
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // After the computer slept, or while a picture is made ready, no more than a moment has passed.
        let since = std::mem::replace(&mut self.beat, Instant::now()).elapsed().as_secs_f32().min(0.25);
        let Some(card) = self.cards.get(self.at).cloned() else { return };
        let Some(file) = self.file(&card, cx) else { return };
        if self.past == 0. { self.core.update(cx, |core, cx| core.saw_story(&card.id, cx)); }
        if let Some(answers) = &self.answers { answers.update(cx, |answers, _| if answers.picture.is_none() { answers.picture = Some(file); }); }
        let writes = self.answers.as_ref().is_some_and(|answers| answers.read(cx).writing(window, cx));
        let waits = self.held || self.asking || writes || !window.is_window_active() && self.past > 0.;
        if card.sort == Sort::Video {
            if !self.asked { self.asked = true; self.play(&card, false, window, cx); }
            if let Some((film, _)) = &self.film { film.update(cx, |film, cx| film.play(!waits, cx)); }
            return;
        }
        if waits { return; }
        self.past += since;
        if self.past >= STAYS { self.turn(true, window, cx); }
        cx.notify();
    }

    /// Fetches a video and plays it, here or in another app.
    fn play(&mut self, card: &Card, outside: bool, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(feature = "demo")]
        if let Some(film) = crate::demo::film() { return self.start(&film, window, cx); }
        let id = card.id.clone();
        let core = self.core.read(cx);
        let home = core.media.home(&format!("story/{}", card.id));
        let _ = std::fs::create_dir_all(&home);
        let file = home.join("film.mp4");
        let known = file.exists();
        let fetched = core.ask_far("", json!({ "story_file": { "story": card.id, "still": false, "to": file } }));
        let core = self.core.clone();
        cx.spawn_in(window, async move |this, cx| {
            let here = known || fetched.await.is_ok();
            let _ = this.update_in(cx, |page, window, cx| {
                if page.cards.get(page.at).is_none_or(|card| card.id != id) { return; }
                if !here { core.update(cx, |core, cx| core.say("Couldn’t load story", cx)); page.outside = true; cx.notify(); }
                else if outside { cx.open_with_system(&file); } else { page.start(&file, window, cx); }
            });
        }).detach();
    }

    fn start(&mut self, file: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let film = Film::open(file, cx);
        let changes = cx.observe(&film, |page: &mut Self, film, cx| {
            let film = film.read(cx);
            if film.broken { (page.outside, page.film) = (true, None); } else if film.long > 0. { page.past = (film.at / film.long) as f32 * STAYS; }
            cx.notify();
        });
        let ends = cx.subscribe_in(&film, window, |page, _, _: &Ended, window, cx| page.turn(true, window, cx));
        // One that broke at once told nobody.
        if film.read(cx).broken { self.outside = true; } else { self.film = Some((film, [changes, ends])); }
        cx.notify();
    }
}

impl Render for Page {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let white = gpui::white();
        let size = window.viewport_size();
        let page = div().track_focus(&self.focus).id("story-page").relative().w(size.width - px(32.)).h(size.height - px(32.)).flex().items_center().justify_center().gap(px(20.)).text_color(white)
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if !this.focus.is_focused(window) { return; }
                match event.keystroke.key.as_str() {
                    "left" => this.turn(false, window, cx), "right" => this.turn(true, window, cx), "space" => { this.held = !this.held; cx.notify(); } "escape" => { over::close(window, cx); } _ => return,
                }
                cx.stop_propagation();
            }))
            // Darker than behind other pages, out to the window's edge. The click is its own: on the page, the space bar would count as one.
            .child(div().id("story-ground").on_click(|_, window, cx| { over::close(window, cx); }).absolute().top(px(-16.)).left(px(-16.)).w(size.width).h(size.height).bg(gpui::black().opacity(0.75)));
        let (Some(person), Some(card)) = (self.person(cx), self.cards.get(self.at).cloned()) else { return page };
        let file = self.file(&card, cx);
        let (across, high) = crate::scale::room(window);
        let tall = (high - if person.own { 110. } else { 170. }).max(200.);
        let broad = (tall * 9. / 16.).max(300.).min(across - 160.);
        let ground = Some(gpui::rgba(0xffffff2e));
        let (count, at, past) = (self.cards.len(), self.at, self.past / STAYS);
        let bars = div().flex().gap(px(4.)).children((0..count).map(|one| div().flex_1().h(px(3.)).rounded_full().bg(white.opacity(0.35)).child(
            div().h_full().rounded_full().bg(white).w(gpui::relative(if one < at { 1. } else if one == at { past.clamp(0., 1.) } else { 0. })))));
        let film = self.film.as_ref().and_then(|film| film.0.read(cx).picture());
        let (own_card, played) = (card.clone(), card.clone());
        let head = div().absolute().top_0().left_0().w_full().p(px(12.)).flex().flex_col().gap(px(10.)).bg(gpui::linear_gradient(180., gpui::linear_color_stop(gpui::black().opacity(0.6), 0.), gpui::linear_color_stop(gpui::black().opacity(0.), 1.)))
            .child(bars)
            .child(div().flex().items_center().gap(px(10.)).child(picture(&self.core, &person, 36., gpui::rgb(0x111111), cx))
                .child(div().flex_1().min_w_0().flex().gap(px(6.)).child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(if person.own { "Your story".to_owned() } else { person.name.clone() })).child(div().flex_none().opacity(0.8).child(ago(card.at * 1000, now_ms()))))
                .when(self.held, |this| this.child(div().flex_none().text_size(px(12.)).child("Paused")))
                .when(person.own, |this| this.child(div().flex_none().on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(round("delete-story", "trash", 34., white, None, "Delete").on_click(cx.listener(|this, _, _, cx| { this.asking = true; cx.notify(); }))))));
        let words = card.words();
        let shown = div().id("story-card").relative().w(px(broad)).h(px(tall)).flex_none().rounded(px(16.)).overflow_hidden().bg(gpui::rgb(0x111111)).flex().items_center().justify_center()
            // The click ends here, and the button coming up with it, so it lets go as well.
            .on_click(cx.listener(|this, _, _, cx| { cx.stop_propagation(); this.let_go(cx); }))
            .map(|this| match file {
                Some(file) => this.child(div().size_full().child(crate::sharp::fitting(file, px(broad), px(tall), |_| {}).size_full().rounded(px(16.)).object_fit(ObjectFit::Contain)).with_animation(gpui::ElementId::Name(format!("shown-{}", card.id).into()), eased(CALM), |this, part| this.opacity(part))),
                None => this.child(dots("story", white, 9.)),
            })
            .when_some(film, |this, film| this.child(div().absolute().top_0().left_0().size_full().bg(gpui::rgb(0x111111)).child(img(film).size_full().rounded(px(16.)).object_fit(ObjectFit::Contain))))
            // Until it is here, its still.
            .when(card.sort == Sort::Video && self.film.is_none() && !self.outside, |this| this.child(div().absolute().px(px(14.)).py(px(10.)).rounded_full().bg(gpui::rgba(0x00000099)).child(dots("story-film", white, 8.))))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.press(cx)))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.let_go(cx)))
            .when(self.outside, |this| this.child(div().absolute().on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(round("play-story", "play", 72., white, Some(gpui::rgba(0x00000099)), "Open in another app").on_click(cx.listener(move |this, _, window, cx| { cx.stop_propagation(); this.play(&played, true, window, cx) })))))
            .when(!words.is_empty(), |this| this.child(div().absolute().bottom_0().left_0().w_full().px(px(16.)).py(px(14.)).bg(gpui::black().opacity(0.5)).text_center().child(words)))
            .child(head)
            .when(self.asking, |this| this.child(div().absolute().bottom_0().left_0().w_full().on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()).p(px(16.)).bg(gpui::black().opacity(0.8)).flex().flex_col().gap(px(12.)).child("Delete this photo from your story?").child(div().flex().gap(px(8.))
                .child(wide("keep-story", "Cancel", white.opacity(0.2), white).flex_1().on_click(cx.listener(|this, _, _, cx| { this.asking = false; cx.notify(); })))
                .child(wide("drop-story", "Delete", gpui::rgb(0xd0353f), white).flex_1().on_click(cx.listener(move |this, _, window, cx| {
                    let what = json!({ "delete_story": { "story": own_card.id } });
                    this.core.update(cx, |core, cx| core.story_change("", what, ["Deleted from your story", "Couldn’t delete it", "Couldn’t confirm that it was deleted"], cx)).detach();
                    window.defer(cx, |window, cx| { over::close(window, cx); });
                }))))));
        let back = at > 0 || self.who > 0;
        page.child(round("story-back", "chevron-left", 44., white, ground, "Previous").when(!back, |this| this.invisible()).on_click(cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.turn(false, window, cx) })))
            .child(div().flex().flex_col().gap(px(12.)).child(shown).when_some(self.answers.clone(), |this, answers| this.child(div().id("answers").w(px(broad)).on_click(|_, _, cx| cx.stop_propagation()).child(answers))))
            .child(round("story-on", "chevron-right", 44., white, ground, "Next").on_click(cx.listener(|this, _, window, cx| { cx.stop_propagation(); this.turn(true, window, cx) })))
            .child(div().absolute().top_0().right_0().child(round("close", "x", 40., white, ground, "Close").on_click(|_, window, cx| { cx.stop_propagation(); over::close(window, cx); })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_pauses_a_story_and_the_next_one_lets_it_go_on() {
        let (click, hold) = (Duration::from_millis(80), Duration::from_secs(1));
        assert!(pauses(click, false) && !pauses(click, true));
        assert!(!pauses(hold, false) && !pauses(hold, true));
    }
}
