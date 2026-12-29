//! Calls: when one rings, and the one that goes on. There is one at a time. The rules and everything that is said to the
//! other side are the core's; the sound and the pictures are in `wires.rs`, and the window is in `call.rs`.

use crate::{core::{Core, Spot}, data::Info, devices::{self, Kind}, engine::{self, Read}, when::now_ms, wires::{Camera, Line, Pictures, Sign, Sound, Tone, WORKS, taken}};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, AppContext, AsyncApp, Context, Entity, RenderImage, SystemNotification, SystemNotificationAction, WeakEntity};
use messenger_app::rings::{Ring, Step};
use messenger_call::{live::Live, session::{End, News, Person}};
use serde_json::{Value, json};
use std::{path::PathBuf, sync::Arc, time::{Duration, Instant}};

/// How long the window still says how the call ended.
const FAREWELL: Duration = Duration::from_millis(1_400);
/// The last words go out in this time, also when the app is quit. The server says which call it is only after a while,
/// and until then it can't be taken back.
const LAST_WORDS: Duration = Duration::from_millis(1_500);
/// What a notice of a call that rings is known by, before its token.
const TAG: &str = "call:";

/// Who is called or calls. For the call of a group the peer is the group.
#[derive(Clone, Debug, PartialEq)]
pub struct Whom { pub thread: String, pub peer: String, pub name: String, pub face: Option<PathBuf>, pub group: bool }

/// Someone who is in the call of a group.
#[derive(Clone, Debug, PartialEq)]
pub struct Guest {
    pub id: String,
    pub name: String,
    pub face: Option<PathBuf>,
    pub muted: bool,
    /// They did not come in yet.
    pub ringing: bool,
    /// The tracks of their pictures.
    pub shows: Vec<String>,
}

/// So many people can be rung for one call.
const MOST: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Someone calls, and it was not answered yet.
    Rings,
    Connecting,
    /// It rings with the other person.
    Calling,
    Talking,
    Over(&'static str),
}

pub struct Call {
    core: WeakEntity<Core>,
    /// It only pretends to be one. Kept here, since the core can't be read while it is the one that answers.
    demo: bool,
    pub whom: Whom,
    /// The name of a call that came. Nothing for one of ours.
    token: Option<String>,
    /// It is a video call, whether or not a camera is on now.
    pub video: bool,
    pub phase: Phase,
    /// Nothing gets through for the moment.
    pub cut: bool,
    pub muted: bool,
    since: Option<Instant>,
    live: Option<Arc<Live>>,
    line: Option<Arc<dyn Line>>,
    /// It could not be carried by this app, so the browser takes it.
    elsewhere: bool,
    rang: bool,
    sound: Option<Sound>,
    /// What was chosen could not be used, so it goes on with the system's devices.
    usual: bool,
    tone: Option<Sound>,
    /// One clock for all pictures of the call.
    clock: Instant,
    /// The camera is wanted. It takes a moment to open.
    pub filming: bool,
    camera: Option<Camera>,
    /// The camera to open, by its name.
    which: Option<String>,
    /// Counts the cameras asked for, so that one that comes late is known.
    asked: usize,
    pictures: Option<Pictures>,
    /// The other person's camera is on.
    shows: bool,
    /// Who is in the call of a group or rung for it, without this side.
    pub guests: Vec<Guest>,
    /// The group's members without this side: their ids and names.
    pub members: Vec<(String, String)>,
    /// What the others show, by the track. That of the other person between two has no name.
    pub views: Vec<(Arc<str>, Arc<RenderImage>)>,
    pub mine: Option<Arc<RenderImage>>,
    signs: mpsc::UnboundedSender<Sign>,
    /// Something to say for a moment, under the name.
    pub trouble: Option<&'static str>,
}

type Weak = WeakEntity<Call>;

fn swap(place: &mut Option<Arc<RenderImage>>, next: Option<Arc<RenderImage>>, cx: &mut App) {
    if let Some(last) = std::mem::replace(place, next) { cx.drop_image(last, None); }
}

impl Call {
    fn new(core: &Entity<Core>, whom: Whom, token: Option<String>, video: bool, demo: bool, cx: &mut App) -> Entity<Self> {
        let (signs, mut told) = mpsc::unbounded();
        cx.new(|cx| {
            cx.spawn(async move |this: Weak, cx: &mut AsyncApp| {
                while let Some(sign) = told.next().await { if this.update(cx, |call, cx| call.sign(sign, cx)).is_err() { return; } }
            }).detach();
            cx.on_release(|call: &mut Self, cx| { call.unsee(|_| true, cx); swap(&mut call.mine, None, cx); }).detach();
            Self { core: core.downgrade(), demo, whom, phase: if token.is_some() { Phase::Rings } else { Phase::Connecting }, token, video, cut: false, muted: false, since: None, live: None, line: None,
                elsewhere: false, rang: false, sound: None, usual: false, tone: None, clock: Instant::now(), filming: false, camera: None, which: devices::now().camera.map(|camera| camera.id), asked: 0, pictures: None, shows: false, guests: Vec::new(), members: Vec::new(), views: Vec::new(), mine: None, signs, trouble: None }
        })
    }

    pub fn incoming(&self) -> bool { self.token.is_some() }
    /// Nobody of the group is in the call yet.
    pub fn alone(&self) -> bool { self.whom.group && self.guests.iter().all(|guest| guest.ringing) }
    /// Who can be rung for the call of the group.
    pub fn absent(&self) -> impl Iterator<Item = &(String, String)> { self.members.iter().filter(|(id, _)| self.guests.iter().all(|guest| guest.id != *id)) }
    /// Whether it is on and all the others can be rung at once.
    pub fn rings_all(&self) -> bool { self.phase == Phase::Talking && self.whom.group && (1..=MOST).contains(&self.absent().count()) }

    /// These pictures are not shown any more.
    fn unsee(&mut self, which: impl Fn(&str) -> bool, cx: &mut App) {
        for (_, last) in self.views.extract_if(.., |(track, _)| which(track)) { cx.drop_image(last, None); }
    }

    pub fn over(&self) -> bool { matches!(self.phase, Phase::Over(_)) }
    /// Whether there are other cameras to change to.
    pub fn flips(&self) -> bool { self.camera.as_ref().is_some_and(|camera| camera.many > 1) }

    /// What stands under the name.
    pub fn words(&self) -> String {
        match self.phase {
            Phase::Rings => if self.video { "Video call" } else { "Audio call" }.into(),
            Phase::Over(why) => why.into(),
            _ if self.cut => "Reconnecting…".into(),
            Phase::Connecting => "Connecting…".into(),
            Phase::Calling => "Calling…".into(),
            Phase::Talking if self.alone() && self.guests.is_empty() => "Waiting for others to join".into(),
            Phase::Talking if self.alone() => "Calling…".into(),
            Phase::Talking => crate::when::clock(self.since.map_or(0., |since| since.elapsed().as_secs() as f64)),
        }
    }

    /// The line is there, or there is none.
    fn opened(&mut self, live: Option<Live>, cx: &mut Context<Self>) {
        // It ended while it was opened. When what is dropped here is gone, the other side is told.
        if self.over() { return; }
        let Some(live) = live.map(Arc::new) else { return self.browse(cx) };
        self.live = Some(live.clone());
        self.line = Some(live.clone());
        let (tell, mut told) = mpsc::unbounded();
        let there = Arc::downgrade(&live);
        std::thread::spawn(move || while let Some(live) = there.upgrade() {
            let Some(news) = live.news(Duration::from_millis(500)) else { std::thread::sleep(Duration::from_millis(5)); continue };
            if tell.unbounded_send(news).is_err() || matches!(news, News::Over(_)) { return; }
        });
        cx.spawn(async move |this: Weak, cx: &mut AsyncApp| {
            while let Some(news) = told.next().await { if this.update(cx, |call, cx| call.hear(news, cx)).is_err() { return; } }
        }).detach();
        self.watch();
        if self.phase != Phase::Rings { self.take(); }
        cx.notify();
    }

    fn watch(&mut self) { if let Some(line) = &self.line { self.pictures = Pictures::watch(line, self.signs.clone()); } }

    /// Tells the line what was chosen before it was there, and answers.
    fn take(&self) {
        let Some(live) = &self.live else { return };
        live.mute(self.muted);
        live.camera(self.filming);
        // Into the call of a group one goes by oneself.
        if self.incoming() && !self.whom.group { live.answer(); }
    }

    fn hear(&mut self, news: News, cx: &mut Context<Self>) {
        if self.over() { return; }
        match news {
            News::Rings { .. } => { self.rang = true; if !self.incoming() { self.phase = Phase::Calling; self.tone = Sound::tone(Tone::Waits); } }
            News::NotForUs => return self.browse(cx),
            News::Connecting => { self.tone = None; if !matches!(self.phase, Phase::Rings) { self.phase = Phase::Connecting; } }
            News::Talking => self.talk(cx),
            News::People => { let people = self.live.as_ref().map(|live| live.people()).unwrap_or_default(); self.meet(people, cx); }
            News::Cut => self.cut = true,
            News::Shows(on) => { self.shows = on; if !on { self.unsee(|_| true, cx); } }
            // Nothing says so but this line, and it was not missed.
            News::Over(End::Elsewhere) => { self.taken(false, cx); self.end("Answered on another device", cx) }
            // Not even the ring was heard here. It may still be taken in the browser.
            News::Over(End::Failed) if self.phase == Phase::Rings && !self.rang => self.elsewhere = true,
            News::Over(why) => self.end(match why {
                End::Unanswered => "No answer",
                End::Lost => "Call lost",
                End::Unproven | End::Failed => "Couldn’t connect",
                _ => "Call ended",
            }, cx),
        }
        cx.notify();
    }

    /// These are in the call of the group now.
    fn meet(&mut self, people: Vec<Person>, cx: &mut Context<Self>) {
        self.guests = people.into_iter().map(|person| {
            let name = self.members.iter().find(|(id, _)| *id == person.id).map_or_else(|| "Messenger user".into(), |(_, name)| name.clone());
            Guest { name, id: person.id, face: None, muted: person.muted, ringing: person.ringing, shows: person.shows }
        }).collect();
        let shown: Vec<_> = self.guests.iter().flat_map(|guest| guest.shows.clone()).collect();
        self.unsee(|track| shown.iter().all(|one| one != track), cx);
        self.show_faces(cx);
        self.wait_for_them();
        cx.notify();
    }

    /// While it only rings with others, one hears that.
    fn wait_for_them(&mut self) {
        let waits = self.phase == Phase::Talking && self.alone() && !self.guests.is_empty();
        if waits != self.tone.is_some() { self.tone = if waits && !self.demo { Sound::tone(Tone::Waits) } else { None }; }
    }

    /// Rings these members of the group.
    pub fn invite(&mut self, people: Vec<String>, cx: &mut Context<Self>) {
        if self.phase != Phase::Talking || people.is_empty() { return; }
        // The server says so too, after a moment.
        for id in &people {
            let Some((id, name)) = self.absent().find(|(one, _)| one == id).cloned() else { continue };
            self.guests.push(Guest { id, name, face: None, muted: false, ringing: true, shows: Vec::new() });
        }
        self.show_faces(cx);
        self.wait_for_them();
        if let Some(live) = &self.live { live.invite(people); }
        cx.notify();
    }

    pub fn invite_all(&mut self, cx: &mut Context<Self>) {
        if self.rings_all() { let all = self.absent().map(|(id, _)| id.clone()).collect(); self.invite(all, cx); }
    }

    /// The pictures of who has none yet, which may only be on their way.
    fn show_faces(&mut self, cx: &mut Context<Self>) {
        for guest in self.guests.iter_mut().filter(|guest| guest.face.is_none()) {
            guest.face = self.core.update(cx, |core, cx| core.face(&[&format!("c:{}", guest.id)], cx)).ok().flatten();
        }
    }

    /// Learns the names of the group's members.
    fn named(&mut self, members: Vec<(String, String)>, cx: &mut Context<Self>) {
        for guest in &mut self.guests { if let Some((_, name)) = members.iter().find(|(id, _)| *id == guest.id) { guest.name.clone_from(name); } }
        self.members = members;
        cx.notify();
    }

    fn talk(&mut self, cx: &mut Context<Self>) {
        (self.phase, self.cut, self.tone) = (Phase::Talking, false, None);
        if let Some(camera) = &self.camera { camera.send(); }
        if self.since.is_some() { return; }
        self.since = Some(Instant::now());
        self.sounds(true, cx);
        cx.spawn(async move |this: Weak, cx: &mut AsyncApp| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            if !this.update(cx, |call, cx| { call.show_faces(cx); cx.notify(); !call.over() }).unwrap_or(false) { return; }
        }).detach();
    }

    fn sounds(&mut self, microphone: bool, cx: &mut Context<Self>) {
        // One that only pretends is silent.
        let Some(line) = self.line.clone().filter(|_| self.live.is_some()) else { return };
        self.sound = None;
        self.sound = Sound::of_call(&line, microphone, self.usual, self.signs.clone());
        if self.sound.is_some() || self.plain(cx) { return; }
        if microphone { self.deaf(cx); } else { self.trouble = Some("No sound"); }
    }

    /// Once more with the system's devices, if others were chosen.
    fn plain(&mut self, cx: &mut Context<Self>) -> bool {
        let gear = devices::now();
        if self.usual || gear.speaker.is_none() && gear.microphone.is_none() { return false; }
        self.usual = true;
        self.sounds(true, cx);
        true
    }

    /// Another device was chosen while it goes on.
    pub fn refit(&mut self, kind: Kind, cx: &mut Context<Self>) {
        if self.over() { return; }
        if kind == Kind::Camera {
            self.which = devices::now().camera.map(|camera| camera.id);
            if self.filming { self.change_camera(false, cx); }
            return;
        }
        (self.usual, self.trouble) = (false, None);
        if self.tone.is_some() { self.tone = Sound::tone(if self.phase == Phase::Rings { Tone::Rings } else { Tone::Waits }); }
        if self.since.is_some() { self.sounds(true, cx); }
        cx.notify();
    }

    /// Without a microphone one still hears the other person.
    fn deaf(&mut self, cx: &mut Context<Self>) { self.trouble = Some("Couldn’t use the microphone"); self.sounds(false, cx); }

    fn sign(&mut self, sign: Sign, cx: &mut Context<Self>) {
        if self.over() { return; }
        match sign {
            Sign::Theirs => {
                for (track, next) in self.pictures.as_ref().map(Pictures::taken).unwrap_or_default() {
                    // One that was still on its way when their camera went off.
                    if if self.whom.group { !self.guests.iter().any(|guest| guest.shows.iter().any(|one| **one == *track)) } else { !self.shows } { continue; }
                    match self.views.iter_mut().find(|(one, _)| *one == track) {
                        Some((_, last)) => cx.drop_image(std::mem::replace(last, next), None),
                        None => self.views.push((track, next)),
                    }
                }
            }
            Sign::Mine => {
                let Some(next) = self.camera.as_ref().and_then(|camera| taken(&camera.mine)) else { return };
                swap(&mut self.mine, Some(next), cx);
            }
            Sign::NoSound => if self.sound.is_some() && self.plain(cx) {} else if self.sound.is_some() && self.trouble.is_none() { self.deaf(cx) } else if self.sound.take().is_some() { self.trouble = Some("No sound"); },
            Sign::NoCamera => if self.camera.is_some() { self.film(false, cx); self.trouble = Some("Couldn’t use the camera"); },
        }
        cx.notify();
    }

    pub fn mute(&mut self, cx: &mut Context<Self>) {
        self.muted = !self.muted;
        if let Some(live) = &self.live { live.mute(self.muted); }
        cx.notify();
    }

    /// The camera goes on or off. One sees oneself before the other person does.
    pub fn film(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.over() || on == self.filming { return; }
        (self.filming, self.camera) = (on, None);
        self.asked += 1;
        swap(&mut self.mine, None, cx);
        if on { self.trouble = None; self.open_camera(false, cx); }
        if let Some(live) = &self.live { live.camera(on); }
        cx.notify();
    }

    fn open_camera(&mut self, next: bool, cx: &mut Context<Self>) {
        // It goes on with the call that has no line yet.
        let Some(line) = self.line.clone() else {
            return cx.spawn(async move |this: Weak, cx: &mut AsyncApp| {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let _ = this.update(cx, |call, cx| if call.filming && call.camera.is_none() && !call.over() { call.open_camera(next, cx); });
            }).detach();
        };
        let (which, clock, signs, mine) = (self.which.clone(), self.clock, self.signs.clone(), self.asked);
        let opened = engine::aside(move || Camera::open(which.as_deref(), next, &line, clock, signs));
        cx.spawn(async move |this: Weak, cx: &mut AsyncApp| {
            let camera = opened.await.ok().flatten();
            let _ = this.update(cx, |call, cx| {
                if call.asked != mine || call.over() { return; }
                match camera {
                    Some(camera) => { if call.phase == Phase::Talking { camera.send(); } call.which = Some(camera.name.clone()); call.camera = Some(camera); }
                    None => { call.film(false, cx); call.trouble = Some("No camera found"); }
                }
                cx.notify();
            });
        }).detach();
    }

    /// To the next camera.
    pub fn flip(&mut self, cx: &mut Context<Self>) {
        if self.flips() { self.change_camera(true, cx); }
    }

    fn change_camera(&mut self, next: bool, cx: &mut Context<Self>) {
        self.asked += 1;
        self.camera = None;
        self.open_camera(next, cx);
    }

    /// The core is told that nobody missed it.
    fn taken(&self, declined: bool, cx: &mut Context<Self>) {
        let (Some(token), Some(core)) = (self.token.clone(), self.core.upgrade()) else { return };
        cx.defer(move |cx| core.update(cx, |core, cx| core.took(&token, declined, cx)));
    }

    pub fn answer(&mut self, cx: &mut Context<Self>) {
        if self.phase != Phase::Rings { return; }
        (self.phase, self.tone) = (Phase::Connecting, None);
        self.taken(false, cx);
        if self.elsewhere { return self.browse(cx); }
        if self.video { self.film(true, cx); }
        if self.whom.group { self.go_in(cx); } else { self.take(); }
        if self.demo { self.pretend(cx); }
        let call = cx.entity();
        cx.defer(move |cx| crate::call::show(&call, cx));
        cx.notify();
    }

    /// The call of a group has no line before it is answered.
    fn go_in(&mut self, cx: &mut Context<Self>) {
        if self.demo { return; }
        let (core, call, group, video) = (self.core.clone(), cx.entity(), self.whom.peer.clone(), self.video);
        cx.defer(move |cx| { let _ = core.update(cx, |core, cx| core.open_line(&call, group, true, Some(video), cx)); });
    }

    /// Declines or hangs up.
    pub fn leave(&mut self, cx: &mut Context<Self>) {
        if self.over() { return; }
        if self.phase == Phase::Rings { self.taken(true, cx); }
        if let Some(live) = &self.live { live.leave(); }
        self.end("Call ended", cx);
    }

    fn end(&mut self, why: &'static str, cx: &mut Context<Self>) {
        if self.over() { return; }
        let rang = self.phase == Phase::Rings;
        self.phase = Phase::Over(why);
        (self.sound, self.tone, self.camera, self.pictures, self.filming, self.cut, self.trouble) = (None, None, None, None, false, false, None);
        self.unsee(|_| true, cx);
        swap(&mut self.mine, None, cx);
        let core = self.core.clone();
        cx.spawn(async move |this: Weak, cx: &mut AsyncApp| {
            if !rang { cx.background_executor().timer(FAREWELL).await; }
            let Some(this) = this.upgrade() else { return };
            let _ = core.update(cx, |core, cx| core.call_gone(&this, cx));
        }).detach();
        cx.notify();
    }

    /// Goes on in the browser, which can do what this app can't.
    fn browse(&mut self, cx: &mut Context<Self>) {
        // While it only rings, nothing is opened.
        if self.phase == Phase::Rings { self.elsewhere = true; return; }
        if let Some(live) = &self.live { live.leave(); }
        let (core, thread, group) = (self.core.clone(), self.whom.thread.clone(), self.whom.group);
        cx.defer(move |cx| { let _ = core.update(cx, |core, cx| core.call_in_browser(&thread, !group, cx)); });
        self.end("Calls open in your browser.", cx);
    }

    /// The made-up inbox has nobody to call: it is taken after a moment, and what the camera shows comes back.
    #[cfg(feature = "demo")]
    fn pretend(&mut self, cx: &mut Context<Self>) {
        let ours = !self.incoming();
        let group = self.whom.group;
        let tracks = if group { vec!["a".into(), "b".into()] } else { Vec::new() };
        self.line = Some(Arc::new(crate::wires::Mirror::of(tracks)));
        self.watch();
        if ours && !group { self.phase = Phase::Calling; }
        cx.spawn(async move |this: Weak, cx: &mut AsyncApp| {
            cx.background_executor().timer(Duration::from_secs(if ours { 4 } else { 1 })).await;
            let _ = this.update(cx, |call, cx| if !call.over() {
                call.shows = !group;
                call.talk(cx);
                cx.notify();
            });
            if !group { return; }
            // Alone at first, and each who is rung takes it a while later.
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let there = this.update(cx, |call, cx| {
                    let video = call.video;
                    let people: Vec<_> = call.guests.iter().enumerate().map(|(at, guest)| {
                        let shows = if video && at < 2 { vec![["a", "b"][at].to_owned()] } else { Vec::new() };
                        Person { id: guest.id.clone(), ringing: at > 2, muted: at == 1, shows }
                    }).collect();
                    if call.guests.iter().any(|guest| guest.ringing) { call.meet(people, cx); }
                    !call.over()
                });
                if !there.unwrap_or(false) { return; }
            }
        }).detach();
    }

    #[cfg(not(feature = "demo"))]
    fn pretend(&mut self, _: &mut Context<Self>) {}
}

/// How a call that rang and was not answered is told of.
fn missed_words(video: bool) -> &'static str { if video { "Missed video call" } else { "Missed audio call" } }

impl Core {
    /// Calls the person of this chat, or goes back to the call that goes on.
    pub fn call(&mut self, spot: &Spot, video: bool, cx: &mut Context<Self>) {
        if let Some(call) = self.call.clone() {
            if call.read(cx).phase == Phase::Rings {
                if call.read(cx).whom.thread == spot.id { call.update(cx, |call, cx| call.answer(cx)); } else { self.say("Answer or decline the other call first", cx); }
                return;
            }
            return cx.defer(move |cx| crate::call::show(&call, cx));
        }
        // Encrypted groups and ordinary chats between two only in Facebook's own page.
        if !WORKS || spot.group == spot.encrypted { return self.call_in_browser(&spot.id, spot.encrypted, cx); }
        if spot.group { return self.enter_call(spot, video, cx); }
        let thread = spot.id.clone();
        let peer = self.ask(cx, { let thread = thread.clone(); move |place| place.chat(&thread, json!({ "peer": {} })) });
        self.go(cx, async move |this, cx| {
            let peer = peer.await.ok();
            let _ = this.update(cx, |core, cx| {
                if core.call.is_some() { return; }
                let Some(whom) = peer.and_then(|peer| core.whom(&thread, &peer, cx)) else { return core.call_in_browser(&thread, true, cx) };
                let call = core.begin_call(whom, None, video, cx);
                call.update(cx, |call, cx| if video { call.film(true, cx); });
                cx.defer(move |cx| crate::call::show(&call, cx));
            });
        }).detach();
    }

    /// Goes into the call of this group. Where there is none this begins one, and nobody is rung.
    fn enter_call(&mut self, spot: &Spot, video: bool, cx: &mut Context<Self>) {
        let whom = Whom { thread: spot.id.clone(), peer: spot.id.clone(), name: spot.name.clone(), face: self.face(&[&spot.id], cx), group: true };
        let call = self.begin_call(whom, None, video, cx);
        if video { call.update(cx, |call, cx| call.film(true, cx)); }
        self.learn_members(&call, &spot.id, cx);
        cx.defer(move |cx| crate::call::show(&call, cx));
    }

    fn learn_members(&mut self, call: &Entity<Call>, thread: &str, cx: &mut Context<Self>) {
        let info = self.ask(cx, { let thread = thread.to_owned(); move |place| place.chat(&thread, json!({ "info": {} })).map(|row| Info::read(&row)) });
        let (there, me) = (call.downgrade(), self.place.account.clone());
        self.go(cx, async move |_, cx| {
            let Ok(info) = info.await else { return };
            let members = info.members.iter().filter(|member| *member.id != *me).map(|member| (member.id.clone(), member.shown().to_owned())).collect();
            let _ = there.update(cx, |call, cx| call.named(members, cx));
        }).detach();
    }

    pub fn call_in_browser(&mut self, thread: &str, encrypted: bool, cx: &mut Context<Self>) {
        cx.open_url(&format!("https://www.facebook.com/messages/{}t/{thread}", if encrypted { "e2ee/" } else { "" }));
        self.say("Calls open in your browser.", cx);
    }

    /// What the list calls this chat.
    fn named(&self, thread: &str) -> String { self.chats.iter().find(|chat| chat.id == thread).map_or_else(|| "Messenger user".into(), |chat| chat.name.clone()) }

    fn whom(&mut self, thread: &str, peer: &Value, cx: &mut Context<Self>) -> Option<Whom> {
        let id = peer.words("peer").filter(|_| peer.flag("encrypted"))?;
        let name = peer.words("title").unwrap_or_else(|| self.named(thread));
        Some(Whom { thread: thread.to_owned(), face: self.face(&[&format!("c:{id}"), thread], cx), peer: id, name, group: false })
    }

    /// The one call there is from now on.
    fn begin_call(&mut self, whom: Whom, token: Option<String>, video: bool, cx: &mut Context<Self>) -> Entity<Call> {
        let core = cx.entity();
        let (peer, group, comes) = (whom.peer.clone(), whom.group, token.is_some());
        let call = Call::new(&core, whom, token, video, self.demo, cx);
        self.call = Some(call.clone());
        cx.notify();
        if self.demo {
            if !comes { call.update(cx, |call, cx| call.pretend(cx)); }
            return call;
        }
        // Nobody goes into the call of a group before it is answered.
        if !(WORKS && group && comes) { self.open_line(&call, peer, group, (!comes).then_some(video), cx); }
        call
    }

    fn open_line(&mut self, call: &Entity<Call>, peer: String, group: bool, calls: Option<bool>, cx: &mut Context<Self>) {
        let opened = if WORKS { self.call_line(peer, group, calls).map(engine::aside) } else { None };
        let there = call.downgrade();
        cx.spawn(async move |_, cx: &mut AsyncApp| {
            let live = match opened { Some(opened) => opened.await.ok().flatten(), None => None };
            let _ = there.update(cx, |call, cx| call.opened(live, cx));
        }).detach();
    }

    /// Takes what the core says of calls.
    pub fn hear_calls(&mut self, sealed: &Value, cx: &mut Context<Self>) {
        let Step { over, ring, missed } = self.rings.hear(sealed, now_ms());
        if let Some(over) = over {
            drop(cx.dismiss_system_notification(&format!("{TAG}{over}")));
            self.stop_call(&over, |phase| phase == Phase::Rings, cx);
        }
        // Answered just as the other side gave up: nobody stays in it alone.
        if let Some(over) = sealed.words("call_over") { self.stop_call(&over, |phase| phase == Phase::Connecting, cx); }
        if let Some(missed) = missed { self.missed(missed, cx); }
        if let Some(ring) = ring { self.ring(ring, cx); }
    }

    fn stop_call(&mut self, token: &str, when: impl Fn(Phase) -> bool, cx: &mut Context<Self>) {
        let Some(call) = self.call.clone().filter(|call| { let call = call.read(cx); call.token.as_deref() == Some(token) && when(call.phase) }) else { return };
        call.update(cx, |call, cx| call.end("Call ended", cx));
    }

    /// Someone calls. It says so as soon as it is known who, for without that it could not be answered.
    fn ring(&mut self, ring: Ring, cx: &mut Context<Self>) {
        // Who talks already is not disturbed. The caller hears that nobody answers.
        let Some(thread) = ring.thread.filter(|_| self.call.is_none()) else { return };
        let who = self.ask(cx, { let thread = thread.clone(); move |place| {
            let info = place.chat(&thread, json!({ "info": {} })).ok().map(|row| Info::read(&row)).filter(|info| info.group && !info.encrypted);
            place.chat(&thread, json!({ "peer": {} })).map(|peer| (peer, info))
        } });
        self.go(cx, async move |this, cx| {
            let Ok((peer, group)) = who.await else { return };
            let _ = this.update(cx, |core, cx| {
                if core.call.is_some() || !core.rings.rings(&ring.token) { return; }
                let group = group.map(|info| Whom { thread: thread.clone(), peer: thread.clone(), name: if info.name.is_empty() { core.named(&thread) } else { info.name }, face: core.face(&[&thread], cx), group: true });
                let Some(whom) = group.or_else(|| core.whom(&thread, &peer, cx)) else { return };
                core.rings_for(whom, ring.token, ring.video, cx);
            });
        }).detach();
    }

    fn rings_for(&mut self, whom: Whom, token: String, video: bool, cx: &mut Context<Self>) {
        let (name, tag) = (whom.name.clone(), format!("{TAG}{token}"));
        let group = whom.group.then(|| whom.thread.clone());
        let call = self.begin_call(whom, Some(token), video, cx);
        if let Some(group) = group { self.learn_members(&call, &group, cx); }
        if !self.keep.saved.notices { return; }
        if !self.demo { call.update(cx, |call, _| call.tone = Sound::tone(Tone::Rings)); }
        if self.in_front || self.demo { return; }
        let kind = if video { "Incoming video call" } else { "Incoming audio call" };
        let (title, body) = if self.keep.saved.previews { (name, kind.to_owned()) } else { ("Pigeon".to_owned(), kind.to_owned()) };
        cx.show_system_notification(SystemNotification { tag: tag.into(), title: title.into(), body: body.into(),
            actions: [("answer", "Answer"), ("decline", "Decline")].map(|(id, label)| SystemNotificationAction { id: id.into(), label: label.into() }).into() });
    }

    /// Whether what the person did with a notice was about a call.
    pub fn call_notice(&mut self, tag: &str, action: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(token) = tag.strip_prefix(TAG) else { return false };
        let Some(call) = self.call.clone().filter(|call| call.read(cx).token.as_deref() == Some(token) && call.read(cx).phase == Phase::Rings) else { return true };
        match action {
            Some("answer") => call.update(cx, |call, cx| call.answer(cx)),
            Some("decline") => call.update(cx, |call, cx| call.leave(cx)),
            _ => cx.defer(crate::frame::show),
        }
        true
    }

    fn took(&mut self, token: &str, declined: bool, cx: &mut Context<Self>) {
        self.rings.handled(token);
        drop(cx.dismiss_system_notification(&format!("{TAG}{token}")));
        let token = token.to_owned();
        self.ask(cx, move |place| { let _ = place.chat("", json!({ "took_call": { "token": token, "declined": declined } })); }).detach();
    }

    fn missed(&mut self, ring: Ring, cx: &mut Context<Self>) {
        // One that ended between two looks has no chat to go to. Its line in the chat still tells of it.
        let Some(thread) = ring.thread.filter(|thread| self.keep.saved.notices && !self.is_muted(thread)) else { return };
        let info = self.ask(cx, { let thread = thread.clone(); move |place| place.chat(&thread, json!({ "info": {} })).map(|row| Info::read(&row)) });
        self.go(cx, async move |this, cx| {
            let name = info.await.ok().and_then(|info| if info.group { Some(info.name.clone()).filter(|name| !name.is_empty()) } else { info.peer_name().map(str::to_owned) });
            let _ = this.update(cx, |core, cx| {
                let title = name.filter(|_| core.keep.saved.previews).unwrap_or_else(|| "Pigeon".into());
                cx.show_system_notification(SystemNotification { tag: core.tag(&thread).into(), title: title.into(), body: missed_words(ring.video).into(), actions: Vec::new() });
            });
        }).detach();
    }

    /// Hangs up or declines, before the account or the app goes away.
    pub fn end_call(&mut self, cx: &mut Context<Self>) { if let Some(call) = self.call.clone() { call.update(cx, |call, cx| call.leave(cx)); } }

    /// It has said how it ended.
    fn call_gone(&mut self, call: &Entity<Call>, cx: &mut Context<Self>) {
        if self.call.as_ref() != Some(call) { return; }
        self.call = None;
        self.last_call = Some(Instant::now());
        cx.defer(crate::call::shut);
        cx.notify();
    }

    /// A call that rings, for the screenshots.
    #[cfg(feature = "demo")]
    pub fn demo_ring(&mut self, cx: &mut Context<Self>) {
        let group = std::env::args().any(|word| word == "--group");
        let whom = if group { Whom { thread: "102".into(), peer: "102".into(), name: "Weekend plans".into(), face: None, group } } else { Whom { thread: "101".into(), peer: "7".into(), name: "Maya Chen".into(), face: None, group } };
        self.rings_for(whom, "1".into(), true, cx);
    }
}

/// Quits once the last words of a call are out.
pub fn quit(cx: &mut App) {
    let core = cx.global::<crate::core::Shared>().0.clone();
    let wait = core.update(cx, |core, cx| {
        let goes_on = core.call.as_ref().is_some_and(|call| !call.read(cx).over());
        core.end_call(cx);
        core.keep.finish();
        if goes_on || core.call.is_some() { Some(LAST_WORDS) } else { core.last_call.and_then(|at| LAST_WORDS.checked_sub(at.elapsed())) }
    });
    let Some(wait) = wait else { return cx.quit() };
    cx.spawn(async move |cx: &mut AsyncApp| { cx.background_executor().timer(wait).await; cx.update(|cx| cx.quit()); }).detach();
}
