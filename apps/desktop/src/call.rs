//! The window of a call: the other person on paper folded in the colors of their picture, or what their camera shows,
//! over a row of keys. What it shows and does is in `calls.rs`.

use crate::{
    ID, calls::{Call, Guest, Phase}, core::{Core, Shared}, devices::Devices, engine, files, frame, icons::icon, look::{faded, solid}, motion::{CALM, Comes, QUICK, eased}, parts::{self, tip}, reach::{Follow, Reach}, scale::{self, px},
    shell::{NextKey, PreviousKey},
};
use gpui::{
    AnimationExt, AnyElement, App, AsyncApp, Background, Bounds, BoxShadow, Context, Corners, Div, Entity, FocusHandle, FontWeight, Hsla, ObjectFit, PathBuilder, Pixels, Point, RenderImage, Rgba, Role, ScrollHandle, Stateful, Subscription, TitlebarOptions,
    WeakEntity, Window, WindowBounds, WindowDecorations, WindowOptions, canvas, div, img, linear_color_stop, linear_gradient, point, prelude::*, rgba, size,
};
use messenger_app::paper::{Flap, Sheet, fold};
use std::{rc::Rc, sync::Arc, time::{Duration, Instant}};

const LARGE: (f32, f32) = (900., 640.);
const SMALLEST: (f32, f32) = (380., 480.);
pub const RED: u32 = 0xe53935;
pub const GREEN: u32 = 0x2e9e4f;
const KEY: u32 = 0xffffff33;
/// Over a picture that moves, the keys go away once the pointer rests this long.
const REST: Duration = Duration::from_secs(3);
/// One breath of the flower, how far its layers turn and grow in it, and how much later each one does.
const BREATH: Duration = Duration::from_millis(3_600);
const TURN: f32 = 2.4;
const GROW: f32 = 0.025;
const LATER: f32 = 0.12;

/// Brings the window of this call forward, or opens it.
pub fn show(call: &Entity<Call>, cx: &mut App) {
    if let Some(window) = cx.windows().iter().find_map(|window| window.downcast::<Stage>()) { let _ = window.update(cx, |_, window, _| window.activate_window()); return; }
    let (name, call) = (call.read(cx).whom.name.clone(), call.clone());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(LARGE.0), px(LARGE.1)), cx))), window_min_size: Some(size(px(SMALLEST.0), px(SMALLEST.1))),
        app_id: Some(ID.into()), window_decorations: Some(WindowDecorations::Server), titlebar: Some(TitlebarOptions { title: Some(name.into()), ..TitlebarOptions::default() }), ..WindowOptions::default()
    };
    let opened = cx.open_window(options, { let call = call.clone(); move |window, cx| cx.new(|cx| Stage::new(call, window, cx)) });
    cx.spawn(async move |cx: &mut AsyncApp| {
        // Without a window there would be no way to hang up. It may also have ended while the window opened.
        let there = opened.await.is_ok();
        cx.update(|cx| {
            if !there { call.update(cx, |call, cx| call.leave(cx)); }
            if cx.global::<Shared>().0.read(cx).call.as_ref() != Some(&call) { shut(cx); }
        });
    }).detach();
}

/// Closes it, once it has said how the call ended.
pub fn shut(cx: &mut App) {
    for window in cx.windows().iter().filter_map(|window| window.downcast::<Stage>()) { let _ = window.update(cx, |_, window, _| window.remove_window()); }
}

pub struct Stage {
    call: Entity<Call>,
    focus: FocusHandle,
    /// Their picture, small: only its colors count.
    pixels: Vec<u32>,
    paper: Option<(Bounds<Pixels>, Rc<Sheet>)>,
    /// When the pointer moved last or a key was pressed.
    moved: Instant,
    /// Where one chooses the devices, while it is open.
    devices: Option<Entity<Devices>>,
    /// Where one rings members of the group is open.
    rings: bool,
    list: ScrollHandle,
    _seen: Subscription,
}

impl Stage {
    fn new(call: Entity<Call>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        // Whoever closes the window hangs up.
        cx.on_release(|stage: &mut Self, cx| { let call = stage.call.clone(); cx.defer(move |cx| call.update(cx, |call, cx| call.leave(cx))); }).detach();
        let whom = call.read(cx).whom.clone();
        if let Some(file) = whom.face {
            let read = engine::aside(move || files::shrunk(&file, 32, 32, true));
            cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
                let Some(small) = read.await.ok().flatten() else { return };
                let _ = this.update(cx, |stage, cx| {
                    stage.pixels = small.pixels().map(|pixel| pixel.0[..3].iter().fold(0, |all, one| all << 8 | u32::from(*one))).collect();
                    stage.paper = None;
                    cx.notify();
                });
            }).detach();
        }
        Self { focus, pixels: vec![parts::ground_of(&whom.name); 32 * 32], paper: None, moved: Instant::now(), devices: None, rings: false, list: ScrollHandle::new(), _seen: cx.observe(&call, |_, _, cx| cx.notify()), call }
    }

    fn stirs(&mut self, cx: &mut Context<Self>) {
        let hidden = self.moved.elapsed() >= REST;
        self.moved = Instant::now();
        if hidden { cx.notify(); }
    }

    fn choose_people(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stirs(cx);
        (self.rings, self.devices) = (open, None);
        if !open { window.focus(&self.focus, cx); }
        cx.notify();
    }

    /// The members of the group, with who is in the call and who can be rung.
    fn people(&self, cx: &mut Context<Self>) -> Div {
        let colors = parts::paint(cx);
        let core = cx.global::<Shared>().0.clone();
        let (members, guests, all) = { let call = self.call.read(cx); (call.members.clone(), call.guests.clone(), call.rings_all() && call.absent().count() > 1) };
        let call = self.call.clone();
        div().flex().flex_col().gap(px(2.)).child(div().h(px(44.)).flex().items_center().gap(px(10.)).child(div().flex_1().child(parts::heading("Chat members", px(16.))))
                .when(all, |this| this.child(parts::wide("ring-all", "Ring everyone", colors.accent, solid(0xffffff)).on_click(move |_, _, cx| call.update(cx, Call::invite_all)))))
            .children(members.into_iter().enumerate().map(|(at, (id, name))| {
                let there = guests.iter().find(|guest| guest.id == id).map(|guest| if guest.ringing { "Ringing…" } else { "In the call" });
                let call = self.call.clone();
                div().h(px(52.)).flex().items_center().gap(px(12.)).child(parts::person_face(&core, &id, &name, 36., cx)).child(div().flex_1().min_w_0().truncate().child(name.clone()))
                    .map(|this| match there {
                        Some(says) => this.child(div().flex_none().text_size(px(13.)).text_color(colors.quiet).child(says)),
                        None => this.child(parts::wide(("ring", at), "Ring", colors.field, colors.ink).reach(Role::Button, format!("Ring {name}"), colors.ink)
                            .on_click(move |_, _, cx| { let id = id.clone(); call.update(cx, |call, cx| call.invite(vec![id], cx)); })),
                    })
            }))
    }

    fn choose(&mut self, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.stirs(cx);
        self.rings = false;
        self.devices = open.then(|| { let core = cx.global::<Shared>().0.clone(); cx.new(|cx| Devices::new(&core, cx)) });
        // What had the keys in there is gone.
        if !open { window.focus(&self.focus, cx); }
        cx.notify();
    }

    /// The paper for the window as it is, around a picture there.
    fn sheet(&mut self, all: Bounds<Pixels>, middle: [f32; 2], radius: f32) -> Rc<Sheet> {
        if let Some((_, sheet)) = self.paper.as_ref().filter(|paper| paper.0 == all) { return sheet.clone(); }
        let sheet = Rc::new(spread(fold(&self.pixels, all.size.height.into(), middle, radius), middle, all.size.width.into(), all.size.height.into()));
        self.paper = Some((all, sheet.clone()));
        sheet
    }
}

/// The first ring was made to go past every corner of a phone. A window can be larger, so it goes farther there.
fn spread(mut sheet: Sheet, middle: [f32; 2], width: f32, height: f32) -> Sheet {
    let corner = (middle[0].max(width - middle[0])).hypot(middle[1].max(height - middle[1]));
    let Some(first) = sheet.layers.first_mut() else { return sheet };
    // Between two petals the edge is nearer than their tips.
    let near = first.flaps.iter().map(|flap| (flap.corners[1][0] - middle[0]).hypot(flap.corners[1][1] - middle[1])).fold(f32::MAX, f32::min) * 0.9;
    let more = corner / near.max(1.);
    if more <= 1. { return sheet; }
    let away = |at: [f32; 2]| [middle[0] + (at[0] - middle[0]) * more, middle[1] + (at[1] - middle[1]) * more];
    first.reach *= more;
    for flap in &mut first.flaps { flap.corners = flap.corners.map(away); flap.crease = away(flap.crease); }
    sheet
}

/// A color that goes from one point to another, over a shape with these bounds. GPUI measures it along the shape's longer
/// side, in a direction that it bends towards that side.
fn shade(shape: Bounds<Pixels>, from: [f32; 2], to: [f32; 2], near: Hsla, far: Hsla) -> Background {
    let (width, height) = (f32::from(shape.size.width).max(1.), f32::from(shape.size.height).max(1.));
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let long = dx.hypot(dy);
    if long < 0.01 { return near.into(); }
    let (x, y) = (dx / long, dy / long);
    let extent = if x.abs() > y.abs() { width } else { height };
    let middle = shape.center();
    let place = |at: [f32; 2]| ((at[0] - f32::from(middle.x)) * x + (at[1] - f32::from(middle.y)) * y) / extent + 0.5;
    let (bent_x, bent_y) = if width > height { (x, y * width / height) } else { (x * height / width, y) };
    linear_gradient(bent_y.atan2(bent_x).to_degrees() + 90., linear_color_stop(near, place(from)), linear_color_stop(far, place(to)))
}

/// Draws the paper. `breath` counts breaths, `strength` says how deep they are.
fn draw(sheet: &Sheet, origin: Point<Pixels>, middle: [f32; 2], radius: f32, breath: f32, window: &mut Window) {
    let at = |spot: [f32; 2]| [spot[0] + f32::from(origin.x), spot[1] + f32::from(origin.y)];
    let middle = at(middle);
    let disc = |reach: f32, window: &mut Window| {
        let round = Bounds::centered_at(point(gpui::px(middle[0]), gpui::px(middle[1])), size(gpui::px(2. * reach), gpui::px(2. * reach)));
        window.paint_drop_shadows(round, Corners::all(gpui::px(reach)), &[BoxShadow { color: rgba(0x00000050).into(), offset: point(gpui::px(0.), gpui::px(0.)), blur_radius: gpui::px(reach * 0.16), spread_radius: gpui::px(0.), inset: false }]);
    };
    for (ring, layer) in sheet.layers.iter().enumerate() {
        // Nothing lies under the first.
        if ring > 0 { disc(layer.reach * 0.86, window); }
        let wave = if breath < 0. { 0. } else { (std::f32::consts::TAU * (breath - ring as f32 * LATER)).sin() * breath.min(1.) };
        let (grown, turn) = (1. + GROW * wave, (if ring % 2 == 0 { TURN } else { -TURN } * wave).to_radians());
        let moved = |spot: [f32; 2]| {
            let [x, y] = at(spot).iter().zip(middle).map(|(one, middle)| (one - middle) * grown).collect::<Vec<_>>()[..] else { return middle };
            [middle[0] + x * turn.cos() - y * turn.sin(), middle[1] + x * turn.sin() + y * turn.cos()]
        };
        for Flap { corners, crease, near, far } in &layer.flaps {
            let (mut corners, crease) = (corners.map(moved), moved(*crease));
            let shoulder = corners[1];
            // A hair over the crease, or what is under it would be seen between the two halves.
            let (x, y) = (corners[2][0] - corners[0][0], corners[2][1] - corners[0][1]);
            let long = x.hypot(y).max(1.);
            let side = if (shoulder[0] - corners[0][0]) * -y + (shoulder[1] - corners[0][1]) * x > 0. { -0.7 } else { 0.7 };
            for end in [0, 2] { corners[end] = [corners[end][0] - y / long * side, corners[end][1] + x / long * side]; }
            let mut path = PathBuilder::fill();
            let [first, second, third] = corners.map(|at| point(gpui::px(at[0]), gpui::px(at[1])));
            path.move_to(first);
            path.line_to(second);
            path.line_to(third);
            path.close();
            let Ok(path) = path.build() else { continue };
            let shape = Bounds::from_corners(point(first.x.min(second.x).min(third.x), first.y.min(second.y).min(third.y)), point(first.x.max(second.x).max(third.x), first.y.max(second.y).max(third.y)));
            let color = shade(shape, crease, shoulder, solid(*near).into(), solid(*far).into());
            window.paint_path(path, color);
        }
    }
    disc(radius * 1.06, window);
}

/// Who is in the call of a group. In a low window only their names, since the keys are right below.
fn party(guests: &[Guest], wide: f32, high: f32) -> Div {
    let all = div().max_w_full().flex().justify_center().text_size(px(13.)).line_height(px(17.));
    if high < 600. { return all.child(div().truncate().child(guests.iter().filter(|guest| !guest.ringing).map(|guest| guest.name.as_str()).collect::<Vec<_>>().join(", "))); }
    // One more place says how many others there are.
    let fits = (((wide - 48.) / 88.) as usize).clamp(3, 8);
    let shown = if guests.len() > fits { fits - 1 } else { guests.len() };
    all.mt(px(10.)).gap(px(8.)).children(guests[..shown].iter().map(|guest| {
        div().w(px(80.)).flex().flex_col().items_center().gap(px(6.))
            .child(div().relative().child(parts::face(guest.face.clone(), &guest.name, 48.))
                .when(guest.muted, |this| this.child(div().absolute().right(px(-4.)).bottom(px(-4.)).size(px(22.)).rounded_full().bg(rgba(0x000000b0)).flex().items_center().justify_center().child(icon("mic-off", px(13.), solid(0xffffff))))))
            .child(div().w_full().text_center().truncate().child(guest.name.clone()))
            .when(guest.ringing, |this| this.opacity(0.6).child(div().mt(px(-6.)).text_size(px(12.)).child("Ringing…")))
    })).when(shown < guests.len(), |this| this.child(div().size(px(48.)).rounded_full().bg(rgba(KEY)).flex().items_center().justify_center().text_size(px(15.)).child(format!("+{}", guests.len() - shown))))
}

/// So many people are seen at once. The rest are only heard.
const SEEN: usize = 12;
const GAP: f32 = 8.;

/// How many of so many tiles go in a row, and how large each can be in this room.
fn tile(count: usize, wide: f32, high: f32) -> (usize, (f32, f32)) {
    let cell = |across: usize| {
        let down = count.div_ceil(across);
        (((wide - GAP * (across - 1) as f32) / across as f32).max(1.), ((high - GAP * (down - 1) as f32) / down as f32).max(1.))
    };
    // As large as a picture of a camera gets in it.
    let large = |(wide, high): (f32, f32)| wide.min(high * 16. / 9.);
    (1..=count.max(1)).map(|across| (across, cell(across))).max_by(|one, other| large(one.1).total_cmp(&large(other.1))).unwrap_or((1, (wide, high)))
}

/// One of those in the call of a group: what they show, or their picture.
fn seat(face: Div, name: String, view: Option<Arc<RenderImage>>, fit: ObjectFit, muted: bool, (wide, high): (f32, f32)) -> Div {
    let shows = view.is_some();
    div().relative().w(px(wide)).h(px(high)).flex_none().rounded(px(12.)).overflow_hidden().bg(if shows { rgba(0x000000ff) } else { rgba(0xffffff1f) }).flex().items_center().justify_center()
        .map(|this| match view { Some(view) => this.child(img(view).size_full().rounded(px(12.)).object_fit(fit)), None => this.child(face) })
        .child(div().absolute().left(px(8.)).bottom(px(8.)).max_w(px((wide - 16.).max(0.))).h(px(26.)).px(px(9.)).rounded_full().bg(rgba(0x00000080)).flex().items_center().gap(px(5.)).text_size(px(13.)).line_height(px(17.))
            .when(muted, |this| this.child(icon("mic-off", px(13.), solid(0xffffff)))).child(div().min_w_0().truncate().child(name)))
}

/// A large round key over its name.
fn key(id: &'static str, name: &'static str, says: &'static str, ground: Rgba, ink: Rgba, act: impl Fn(&mut Window, &mut App) + 'static) -> Div {
    div().w(px(92.)).flex().flex_col().items_center().gap(px(8.))
        .child(circle(id, name, says, 60., ground, ink).on_click(move |_, window, cx| act(window, cx)))
        .child(div().text_size(px(13.)).line_height(px(17.)).whitespace_nowrap().child(says))
}

fn circle(id: &'static str, name: &'static str, says: &'static str, large: f32, ground: Rgba, ink: Rgba) -> Stateful<Div> {
    div().id(id).size(px(large)).flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer().bg(ground).reach_picture(says, gpui::white())
        .hover(|s| s.opacity(0.85)).active(|s| s.opacity(0.7)).child(icon(name, px(large * 0.42), ink))
}

impl Render for Stage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::sharp::begins(window, cx);
        let (whom, words, phase, trouble, muted, filming, flips, views, mine, waits, guests, lonely, rings_all) = {
            let call = self.call.read(cx);
            (call.whom.clone(), call.words(), call.phase, call.trouble, call.muted, call.filming, call.flips(), call.views.clone(), call.mine.clone(), matches!(call.phase, Phase::Connecting | Phase::Calling), call.guests.clone(),
                call.phase == Phase::Talking && call.guests.is_empty() && call.absent().next().is_some(), call.rings_all())
        };
        let (wide, high) = scale::room(window);
        let over = matches!(phase, Phase::Over(_));
        // Everyone has a tile as soon as one of them shows something.
        let grid = whom.group && !over && guests.iter().any(|guest| !guest.ringing) && (mine.is_some() || !views.is_empty());
        let theirs = views.iter().find(|(track, _)| track.is_empty()).map(|(_, view)| view.clone());
        let shows = theirs.is_some();
        // By the size of the window, as the picture is what one looks at.
        let large = (high * 0.225).clamp(104., 200.).min(wide * 0.4);
        let factor = f32::from(px(1.));
        let (middle, radius) = ([wide * factor / 2., high * factor * 0.36], large * factor / 2.);
        let sheet = self.sheet(Bounds { origin: point(gpui::px(0.), gpui::px(0.)), size: window.viewport_size() }, middle, radius);
        let ground = solid(sheet.ground);
        let hidden = shows && !over && self.devices.is_none() && self.moved.elapsed() >= REST;
        let (white, clear) = (solid(0xffffff), rgba(KEY));
        let kept = |on: bool| if on { (white, ground) } else { (clear, white) };
        let act = |change: fn(&mut Call, &mut Context<Call>)| { let call = self.call.clone(); move |_: &mut Window, cx: &mut App| call.update(cx, change) };

        let person = || div().absolute().top(px(high * 0.36 + large / 2. + 24.)).left_0().w_full().px(px(24.)).flex().flex_col().items_center().gap(px(6.)).text_center()
            .child(div().max_w_full().text_size(px(30.)).line_height(px(38.)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(whom.name.clone()))
            .child(div().text_size(px(17.)).line_height(px(24.)).child(words.clone())).children(trouble.map(|words| div().text_size(px(14.)).child(words)))
            .when(!over && !guests.is_empty(), |this| this.child(party(&guests, wide, high)))
            .when(lonely, |this| {
                let call = self.call.clone();
                let key = |says| parts::wide("ring-them", says, white, ground).mt(px(10.)).rounded_full();
                this.child(if rings_all { key("Ring everyone").on_click(move |_, _, cx| call.update(cx, Call::invite_all)) } else { key("Choose who to ring").on_click(cx.listener(|this, _, window, cx| this.choose_people(true, window, cx))) })
            });
        let paper = |breath: f32| { let sheet = sheet.clone(); canvas(|_, _, _| {}, move |bounds, _, window, _| draw(&sheet, bounds.origin, middle, radius, breath, window)).size_full() };
        let still = || div().size_full().bg(ground).child(paper(-1.));
        let body: AnyElement = match theirs {
            _ if grid => {
                let room = ((wide - 40.).max(GAP), (high - 72. - 136.).max(GAP));
                let shown = |track: &String| views.iter().find(|(one, _)| **one == **track).map(|(_, view)| view.clone());
                // Who shows more than one thing has a tile for each.
                let mut seats: Vec<(&Guest, Option<Arc<RenderImage>>)> = guests.iter().flat_map(|guest| {
                    let mut views: Vec<_> = guest.shows.iter().filter_map(shown).map(Some).collect();
                    if views.is_empty() { views.push(None); }
                    views.into_iter().map(move |view| (guest, view))
                }).collect();
                seats.sort_by_key(|(guest, view)| (view.is_none(), guest.ringing));
                let (count, own) = (seats.len(), 1);
                let fits = if count + own > SEEN { SEEN - own - 1 } else { count };
                let (across, size) = tile((count + own).min(SEEN), room.0, room.1);
                let round = (size.0.min(size.1) * 0.45).clamp(28., 128.);
                let core = cx.global::<Shared>().0.clone();
                let me = core.read(cx).place.account.clone();
                let own = seat(parts::person_face(&core, &me, "You", round, cx), "You".into(), mine.clone(), ObjectFit::Cover, muted, size);
                let mut tiles: Vec<Div> = seats.into_iter().take(fits).map(|(guest, view)| {
                    let name = if guest.ringing { format!("{} · Ringing…", guest.name) } else { guest.name.clone() };
                    seat(parts::face(guest.face.clone(), &guest.name, round), name, view, ObjectFit::Contain, guest.muted && !guest.ringing, size).when(guest.ringing, |this| this.opacity(0.6))
                }).collect();
                if count > fits { tiles.push(div().w(px(size.0)).h(px(size.1)).flex_none().rounded(px(12.)).bg(rgba(0xffffff1f)).flex().items_center().justify_center().text_size(px(22.)).child(format!("+{}", count - fits))); }
                tiles.push(own);
                // Rows of their own: where a row wraps by itself, a rounded pixel too many sends its last tile to the next one.
                let mut rows = Vec::new();
                while !tiles.is_empty() { rows.push(div().flex_none().flex().justify_center().gap(px(GAP)).children(tiles.drain(..across.min(tiles.len())).collect::<Vec<_>>())); }
                div().absolute().top_0().left_0().size_full().bg(ground).child(div().absolute().top(px(72.)).left(px(20.)).w(px(room.0)).h(px(room.1)).flex().flex_col().justify_center().gap(px(GAP)).children(rows)).into_any_element()
            }
            Some(theirs) => div().absolute().top_0().left_0().size_full().bg(gpui::black()).child(img(theirs).size_full().object_fit(ObjectFit::Contain)).into_any_element(),
            None => div().absolute().top_0().left_0().size_full()
                .child(if waits && !cx.reduce_motion() {
                    let sheet = sheet.clone();
                    div().size_full().bg(ground).with_animation("paper", gpui::Animation::new(BREATH).repeat(), move |this, part| {
                        let sheet = sheet.clone();
                        this.child(canvas(|_, _, _| {}, move |bounds, _, window, _| draw(&sheet, bounds.origin, middle, radius, 1. + part, window)).size_full())
                    }).into_any_element()
                } else { still().into_any_element() })
                .child(div().absolute().top(px(high * 0.36 - large / 2.)).left(px((wide - large) / 2.)).child(parts::face(whom.face.clone(), &whom.name, large)))
                .child(person()).into_any_element(),
        };
        let (camera, microphone) = (kept(filming), kept(muted));
        let keys = div().absolute().bottom_0().left_0().w_full().pb(px(28.)).pt(px(48.)).flex().justify_center()
            .when(shows, |this| this.bg(linear_gradient(180., linear_color_stop(rgba(0x00000000), 0.), linear_color_stop(rgba(0x000000b0), 1.))))
            .child(key("camera", "video", "Camera", camera.0, camera.1, act(|call, cx| { let on = !call.filming; call.film(on, cx) })))
            .child(key("mute", "mic-off", "Mute", microphone.0, microphone.1, act(Call::mute)))
            .when(flips, |this| this.child(key("flip", "refresh", "Switch camera", clear, white, act(Call::flip))))
            .child(key("end", "hang-up", "End call", solid(RED), white, act(Call::leave)))
            .when(over, |this| this.opacity(0.4));
        // Below the bar with the name, where there is one.
        let bar = frame::bar(&whom.name, white, window);
        let top = if bar.is_some() { 44. } else { 16. };
        let gear = (!over).then(|| div().absolute().top(px(top)).right(px(20.)).child(circle("devices", "settings", "Audio and video", 40., clear, white).tooltip(tip("Audio and video"))
            .on_click(cx.listener(|this, _, window, cx| { let open = this.devices.is_none(); this.choose(open, window, cx); }))));
        let add = (whom.group && phase == Phase::Talking).then(|| div().absolute().top(px(top)).right(px(70.)).child(circle("people", "user-plus", "Add people", 40., clear, white).tooltip(tip("Add people"))
            .on_click(cx.listener(|this, _, window, cx| { let open = !this.rings; this.choose_people(open, window, cx); }))));
        let colors = parts::paint(cx);
        let people = (self.rings && phase == Phase::Talking && whom.group).then(|| { let list = self.people(cx); div().absolute().top_0().left_0().size_full().occlude().on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| this.choose_people(false, window, cx)))
            .child(div().absolute().top(px(top + 48.)).right(px(20.)).child(div().id("rings").role(Role::Dialog).aria_label("Add people").w(px(340.0_f32.min(wide - 40.))).max_h(px(high - top - 68.)).overflow_y_scroll().track_scroll(&self.list).follow(&self.list)
                .occlude().on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .px(px(16.)).py(px(8.)).rounded(px(16.)).bg(colors.popup).text_color(colors.ink).shadow_lg().child(list).comes("rings-comes", QUICK, 0., -8.))) });
        let devices = self.devices.clone().filter(|_| !over).map(|devices| div().absolute().top_0().left_0().size_full().occlude().on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| this.choose(false, window, cx)))
            .child(div().absolute().top(px(top + 48.)).right(px(20.)).child(div().id("chooses").role(Role::Dialog).aria_label("Audio and video").w(px(340.0_f32.min(wide - 40.))).max_h(px(high - top - 68.)).overflow_y_scroll()
                .occlude().on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .px(px(16.)).py(px(8.)).rounded(px(16.)).bg(colors.popup).text_color(colors.ink).shadow_lg().child(devices).comes("chooses-comes", QUICK, 0., -8.))));
        let small = if wide < 560. { (96., 128.) } else { (224., 126.) };
        let head = (shows || grid).then(|| div().absolute().top_0().left_0().w_full().pl(px(20.)).pr(px(128.)).pt(px(16.)).pb(px(40.)).when(shows, |this| this.bg(linear_gradient(180., linear_color_stop(rgba(0x000000a0), 0.), linear_color_stop(rgba(0x00000000), 1.))))
            .child(div().text_size(px(18.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).truncate().child(whom.name.clone())).child(div().text_size(px(14.)).child(words.clone())).children(trouble.map(|words| div().text_size(px(14.)).child(words))));

        div().id("call").relative().size_full().overflow_hidden().bg(ground).text_color(white).text_size(px(15.)).line_height(px(20.)).font(crate::letters::font()).track_focus(&self.focus).key_context("Call")
            .on_action(cx.listener(|this, _: &NextKey, window, cx| { this.stirs(cx); window.focus_next(cx); }))
            .on_action(cx.listener(|this, _: &PreviousKey, window, cx| { this.stirs(cx); window.focus_prev(cx); }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| if event.keystroke.key == "escape" && (this.devices.is_some() || this.rings) { this.choose(false, window, cx) } else { this.stirs(cx) }))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.stirs(cx)))
            .child(body)
            // At the edge of what is seen of the other person, above the keys.
            .when_some(mine.filter(|_| !grid), |this, mine| this.child(div().absolute().right(px(20.)).bottom(px(if hidden { 20. } else { 148. })).w(px(small.0)).h(px(small.1)).rounded(px(12.)).overflow_hidden().bg(gpui::black()).shadow_lg()
                .child(img(mine).size_full().rounded(px(12.)).object_fit(ObjectFit::Cover))
                // Two dark pictures would run into each other.
                .child(div().absolute().top_0().left_0().size_full().rounded(px(12.)).border_1().border_color(rgba(0xffffff40)))))
            .child(div().absolute().top_0().left_0().size_full().children(head).child(keys).children(add).children(gear)
                .with_animation(("keys", u64::from(hidden)), eased(QUICK), move |this, part| this.opacity(if hidden { 1. - part } else { part })))
            .children(devices).children(people)
            .children(bar.map(|bar| div().absolute().top_0().left_0().w_full().child(bar)))
    }
}

/// What comes up in the app's own window while someone calls.
pub fn ringing(core: &Entity<Core>, cx: &App) -> Option<AnyElement> {
    let call = core.read(cx).call.clone().filter(|call| call.read(cx).phase == Phase::Rings)?;
    let colors = parts::paint(cx);
    let (whom, words) = { let call = call.read(cx); (call.whom.clone(), call.words()) };
    let act = |change: fn(&mut Call, &mut Context<Call>)| { let call = call.clone(); move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| call.update(cx, change) };
    let button = |id: &'static str, name: &'static str, says: &'static str, ground: u32| circle(id, name, says, 44., solid(ground), solid(0xffffff)).tooltip(tip(says));
    Some(div().absolute().top(px(20.)).left_0().w_full().flex().justify_center().child(
        div().id("ringing").role(Role::Alert).aria_label(format!("{}, {words}", whom.name)).occlude().w(px(380.)).max_w_full().p(px(14.)).rounded(px(16.)).bg(colors.popup).border_1().border_color(faded(colors.ink, 0.1)).shadow_lg().flex().items_center().gap(px(12.))
            .child(parts::face(whom.face.clone(), &whom.name, 48.))
            .child(div().flex_1().min_w_0().child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(whom.name.clone())).child(div().text_size(px(13.)).text_color(colors.quiet).child(words)))
            .child(button("decline", "hang-up", "Decline", RED).on_click(act(Call::leave)))
            .child(button("answer", if call.read(cx).video { "video" } else { "phone" }, "Answer", GREEN).on_click(act(Call::answer)))
            .comes("ringing-comes", CALM, 0., -16.)).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_paper_goes_past_every_corner_of_a_large_window() {
        for (width, height) in [(380., 480.), (900., 640.), (2_560., 1_440.)] {
            let middle = [width / 2., height * 0.36];
            let sheet = spread(fold(&[0x3060d0], height, middle, 72.), middle, width, height);
            for part in 0..360 {
                let (x, y) = (part as f32).to_radians().sin_cos();
                // How far one can go this way before the window ends, and before the paper does.
                let window = ((if x > 0. { width - middle[0] } else { middle[0] }) / x.abs().max(1e-6)).min((if y > 0. { height - middle[1] } else { middle[1] }) / y.abs().max(1e-6));
                let at = [middle[0] + x * window, middle[1] + y * window];
                let turn = |a: [f32; 2], b: [f32; 2]| (b[0] - a[0]) * (at[1] - a[1]) - (b[1] - a[1]) * (at[0] - a[0]);
                assert!(sheet.layers[0].flaps.iter().any(|flap| {
                    let [a, b, c] = flap.corners;
                    let sides = [turn(a, b), turn(b, c), turn(c, a)];
                    sides.iter().all(|side| *side >= -1.) || sides.iter().all(|side| *side <= 1.)
                }), "{width}x{height} at {part}");
            }
        }
    }

    #[test]
    fn everyone_fits_and_is_as_large_as_can_be() {
        assert_eq!(tile(1, 800., 400.), (1, (800., 400.)));
        assert_eq!(tile(2, 800., 400.), (2, (396., 400.)));
        assert_eq!(tile(2, 340., 600.), (1, (340., 296.)));
        for count in 1..=SEEN {
            for (wide, high) in [(340., 270.), (860., 430.), (2_500., 1_200.)] {
                let (_, (one, tall)) = tile(count, wide, high);
                let across = ((wide + GAP) / (one + GAP) + 0.01) as usize;
                assert!(one > 60. && tall > 20. && count.div_ceil(across) as f32 * (tall + GAP) - GAP <= high + 0.1, "{count} in {wide}x{high}");
            }
        }
    }

    #[test]
    fn a_color_begins_at_the_crease_and_ends_at_the_shoulder() {
        // As the shader has it.
        let part = |shape: Bounds<Pixels>, color: &Background, at: [f32; 2]| {
            let told = serde_json::to_value(color).unwrap();
            let number = |key: &str| told[key].as_f64().unwrap() as f32;
            let stops = [0, 1].map(|one| told["colors"][one]["percentage"].as_f64().unwrap() as f32);
            let (width, height) = (f32::from(shape.size.width), f32::from(shape.size.height));
            let (mut y, mut x) = (number("gradient_angle_or_pattern_height") - 90.).to_radians().sin_cos();
            if width > height { y *= height / width } else { x *= width / height }
            let (extent, long) = (if x.abs() > y.abs() { width } else { height }, x.hypot(y));
            let t = ((at[0] - f32::from(shape.center().x)) * x + (at[1] - f32::from(shape.center().y)) * y) / (long * extent) + 0.5;
            (t - stops[0]) / (stops[1] - stops[0])
        };
        for (width, height) in [(300., 100.), (80., 260.)] {
            let shape = Bounds::new(point(gpui::px(20.), gpui::px(30.)), size(gpui::px(width), gpui::px(height)));
            for (from, to) in [([40., 50.], [70., 90.]), ([90., 110.], [30., 60.]), ([60., 40.], [60., 100.])] {
                let color = shade(shape, from, to, gpui::black(), gpui::white());
                assert!(part(shape, &color, from).abs() < 0.01 && (part(shape, &color, to) - 1.).abs() < 0.01);
            }
        }
    }
}
