//! Asks who has a note or a story up, at the pace of the phone app's `Stories.java`.

use crate::{
    core::Core,
    engine,
    when::now_ms,
};
use futures::{StreamExt, channel::mpsc};
use gpui::{AsyncApp, Context, WeakEntity};
pub use messenger_app::stories::*;
use serde_json::{Value, json};
use std::{path::Path, time::{Duration, SystemTime}};

const EVERY_MS: i64 = 600_000;
const RETRY_MS: i64 = 70_000;
/// How long a note or a story is up.
const UP: Duration = Duration::from_secs(86_400);

/// When the row is read next.
#[derive(Default)]
pub struct Pace { loading: bool, next: i64 }

impl Pace { pub fn soon(&mut self) { self.next = 0; } }

/// Takes away the files of stories that have ended.
pub fn forget_old(folder: &Path) {
    for home in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let ended = home.metadata().and_then(|data| data.modified()).is_ok_and(|at| SystemTime::now().duration_since(at).is_ok_and(|age| age > UP));
        if ended { let _ = std::fs::remove_dir_all(home.path()); }
    }
}

impl Core {
    /// Reads the row when it is time. Asked with every word from the core.
    pub fn read_stories(&mut self, cx: &mut Context<Self>) {
        if self.demo || !self.keep.saved.stories || !self.online() || !self.in_front || self.pace.loading || now_ms() < self.pace.next { return; }
        self.pace.loading = true;
        self.pace.next = now_ms() + EVERY_MS;
        let (place, folder) = (self.place.clone(), self.media.stories());
        let (tell, mut told) = mpsc::unbounded();
        drop(engine::aside(move || { forget_old(&folder); read_all(|ask| place.chat("", ask), |heard| { let _ = tell.unbounded_send(heard); }); }));
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            while let Some(heard) = told.next().await {
                let _ = this.update(cx, |core, cx| {
                    let (stories, pace) = (&mut core.stories, &mut core.pace);
                    match heard {
                        Heard::People(mut people) => {
                            // What was read before stays until its successor is there.
                            for person in &mut people { person.cards = stories.of(&person.id).filter(|_| person.up).and_then(|old| old.cards.clone()); }
                            (stories.people, stories.loaded) = (people, true);
                        }
                        Heard::Cards(asked, lines) => stories.fill(&asked, &lines),
                        Heard::Failed => pace.next = now_ms() + RETRY_MS,
                    }
                    cx.notify();
                });
            }
            let _ = this.update(cx, |core, cx| { core.pace.loading = false; cx.notify(); });
        }).detach();
    }

    pub fn story_row(&self) -> Vec<Person> {
        let now = now_ms();
        // Who is active, and who was within the hour.
        let since = |chat: &str| self.active.get(chat).and_then(|(until, last)| if *until > now { Some(0) } else { Some(((now - last) / 60_000).max(1)).filter(|minutes| *last > 0 && *minutes < 60) });
        let active: Vec<_> = self.chats.iter().filter(|chat| !chat.group).filter_map(|chat| Some((chat.id.clone(), chat.name.clone(), since(&chat.id)?))).collect();
        self.stories.row(&active, now / 1000)
    }

    /// The person looks at this story now. Its owner is told, unless read receipts are off.
    pub fn saw_story(&mut self, card: &str, cx: &mut Context<Self>) {
        if !self.stories.opened.insert(card.to_owned()) { return; }
        for one in self.stories.people.iter_mut().flat_map(|person| person.cards.iter_mut().flatten()) { if one.id == card { one.seen = true; } }
        cx.notify();
        if !self.demo { drop(self.ask_far("", json!({ "story_seen": { "story": card } }))); }
    }

    /// Asks for a change that others see, once, and says how it ended where that is not plain to see.
    pub fn story_change(&mut self, thread: &str, what: Value, words: [&'static str; 3], cx: &mut Context<Self>) -> gpui::Task<bool> {
        let asked = self.ask_far(thread, what);
        let demo = self.demo;
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let ended = if demo { cx.background_executor().timer(Duration::from_millis(500)).await; 0 } else { outcome(asked.await).clamp(0, 2) };
            let _ = this.update(cx, |core, cx| {
                if !words[ended as usize].is_empty() { core.say(words[ended as usize], cx); }
                // What was changed shows once the row is read again.
                if ended != 1 { core.pace.soon(); core.read_stories(cx); }
            });
            ended == 0
        })
    }
}
