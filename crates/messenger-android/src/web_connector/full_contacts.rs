//! The whole rows of the people the chat list names by first name as last writers. The short rows that
//! come by themselves leave the first name and the username empty (seen live December 25, 2026).
//!
//! One question at a time, for one person, once in the life of the process, and only while the chat
//! list or a chat is in front, as Java says for [`super::presence`]. After three without a first name
//! nothing more is asked.

use super::*;

const PER_RUN: usize = 40;
const EVERY: Duration = Duration::from_secs(2);
const LOOK_AGAIN: Duration = Duration::from_secs(30);
const WAIT: Duration = Duration::from_secs(10);
const GIVE_UP_AFTER: u32 = 3;

#[derive(Default)]
pub(crate) struct FullContacts {
    asked: HashSet<i64>,
    /// The one asked last, until it was answered.
    open: Option<i64>,
    last: Option<Instant>,
    /// Nobody was left to ask about then.
    rested: Option<Instant>,
    missed: u32,
}

pub(crate) trait ContactGateway {
    fn whole(&mut self, contact: i64) -> bool;
}

impl ContactGateway for Connector {
    fn whole(&mut self, contact: i64) -> bool {
        self.request_contact(contact).is_ok()
    }
}

impl Shared {
    pub(crate) fn drain_full_contacts(&self, gateway: &mut impl ContactGateway, store: &InboxStore, account: &str,
        now: Instant) {
        if !lock(&self.presence).in_front(now) { return; }
        let mut state = lock(&self.full_contacts);
        let since = |then: Option<Instant>| then.map(|then| now.saturating_duration_since(then));
        if state.missed >= GIVE_UP_AFTER || state.asked.len() >= PER_RUN || since(state.last).is_some_and(|age| age < EVERY)
            || since(state.rested).is_some_and(|age| age < LOOK_AGAIN) { return; }
        if let Some(open) = state.open {
            if store.has_first_name(&open.to_string()).unwrap_or(false) {
                state.missed = 0;
            } else if since(state.last).is_some_and(|age| age < WAIT) {
                return;
            } else {
                state.missed += 1;
            }
            state.open = None;
        }
        let people = store.writers_without_first_name(account).unwrap_or_default();
        let next = people.iter().filter_map(|id| id.parse::<i64>().ok())
            .find(|id| *id > 0 && !state.asked.contains(id));
        let Some(next) = next else {
            state.rested = Some(now);
            return;
        };
        state.asked.insert(next);
        state.last = Some(now);
        if gateway.whole(next) { state.open = Some(next); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ME: &str = "7";

    #[derive(Default)]
    struct Fake(Vec<i64>);

    impl ContactGateway for Fake {
        fn whole(&mut self, contact: i64) -> bool { self.0.push(contact); true }
    }

    #[test]
    fn asks_once_for_each_last_writer_in_front_and_gives_up_on_silence() {
        let path = std::env::temp_dir().join(format!("full-contacts-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut store = InboxStore::open(&path, ME).unwrap();
        let chat = |id: u64, kind| ThreadMeta { thread_id: id.to_string(), name: None, kind, encrypted: false,
            last_activity_ms: id, unread_count: None, has_messages: false };
        let chats: Vec<_> = (100..106).map(|id| chat(id, 2)).chain([chat(8, 1), chat(106, 1)]).collect();
        store.upsert_threads(ME, &chats).unwrap();
        let say = |thread: u64, sender: u64| InboxMessage { id: format!("m{thread}"), thread_id: thread.to_string(),
            sender_id: sender.to_string(), body: "hello".into(), timestamp_ms: thread };
        // Our own, typed words in a one-to-one and the same person twice are not asked about.
        let mut messages = vec![say(105, 21), say(104, 21), say(103, 7), say(102, 22), say(101, 23), say(100, 24), say(8, 8), say(106, 25)];
        // A photo in a one-to-one: the list says who sent it.
        messages.last_mut().unwrap().body.clear();
        let mut sequence = 0;
        persist(&mut store, ME, &[], &messages, &mut sequence).unwrap();
        let shared = Shared::new(false);
        let (mut gateway, start) = (Fake::default(), Instant::now());
        let mut turn = |shared: &Shared, store: &InboxStore, at: u64, front| {
            let now = start + Duration::from_secs(at);
            shared.tell_presence(true, front, vec!["8".into()], now);
            shared.drain_full_contacts(&mut gateway, store, ME, now);
            gateway.0.clone()
        };
        assert!(turn(&shared, &store, 0, false).is_empty(), "not in front");
        assert_eq!(turn(&shared, &store, 1, true), [25]);
        store.apply_first_names(ME, &[("25".into(), "Bo".into())]).unwrap();
        assert_eq!(turn(&shared, &store, 4, true), [25, 21]);
        assert_eq!(turn(&shared, &store, 5, true), [25, 21], "waits for the answer");
        store.apply_first_names(ME, &[("21".into(), "Alex".into())]).unwrap();
        assert_eq!(turn(&shared, &store, 6, true), [25, 21, 22]);
        assert_eq!(turn(&shared, &store, 17, true), [25, 21, 22, 23]);
        assert_eq!(turn(&shared, &store, 28, true), [25, 21, 22, 23, 24]);
        for at in [39, 80, 200] { assert_eq!(turn(&shared, &store, at, true).len(), 5); }
        assert_eq!(lock(&shared.full_contacts).missed, GIVE_UP_AFTER);
        drop(store);
        let _ = std::fs::remove_file(&path);
    }
}
