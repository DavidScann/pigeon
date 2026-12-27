//! Brings the newest messages of the chats one is likely to open next, so that they are there at once and
//! also without a connection. One chat after another, as a person opening them would.

use crate::{core::{Core, List, read_list}, engine::{self, Answer, Place, Read}, when::now_ms};
use gpui::{AsyncApp, Context, WeakEntity};
use messenger_app::recent::{ENOUGH, Source, fill};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

/// How many chats are looked after, the newest first.
const CHATS: usize = 20;
impl Source for Place {
    fn saved(&self, thread: &str) -> (usize, i64) {
        let page = self.inbox("messages", json!({ "thread": thread, "limit": ENOUGH })).unwrap_or_default();
        let rows = page.rows("rows");
        (rows.len(), rows.last().map_or_else(now_ms, |row| Some(row.number("at")).filter(|at| *at > 0).unwrap_or_else(now_ms)))
    }
    fn ask(&self, thread: &str, what: Value) -> Answer { self.chat(thread, what) }
    fn wait(&self, time: Duration) { std::thread::sleep(time); }
}

impl Core {
    /// Once for each connection, and again when the older encrypted messages can be read.
    pub fn sync_recent(&mut self, cx: &mut Context<Self>) {
        if self.demo || self.syncing || !self.online() { return; }
        self.syncing = true;
        let (sealed, whole) = (self.restore.stage == 3 && self.sealed == "online", self.keep.saved.whole.clone());
        let place = self.place.clone();
        let filled = engine::aside(move || {
            let chats: Vec<String> = read_list(&place, List::Chats, None, CHATS).map(|found| found.0).unwrap_or_default().into_iter().take(CHATS)
                .filter(|chat| (sealed || !chat.encrypted) && !whole.contains(&chat.id)).map(|chat| chat.id).collect();
            fill(&place, &chats)
        });
        cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            let filled = filled.await.unwrap_or_default();
            let _ = this.update(cx, |core, cx| {
                core.syncing = false;
                if !filled.is_empty() { core.keep.change(|saved| { saved.whole = saved.whole.iter().cloned().chain(filled).collect::<BTreeSet<_>>(); }); }
                // The encrypted chats became readable while the others were filled.
                if !sealed && core.restore.stage == 3 && core.sealed == "online" { core.sync_recent(cx); }
            });
        }).detach();
    }
}
