//! Who is active now, as far as this account was told. **Unverified on a live account.**
//!
//! This only hears about others. Nothing here, or anywhere, tells anyone that the user is active.
//!
//! - Kept in memory only, never saved, for at most [`MAX_PEOPLE`] people. Turning "See when others
//!   are active" off drops all of it and asks nothing.
//! - Only status 2 is active now, until the row's expiry, or five minutes without one.
//! - One question (task 184) names the people of the one-to-one chats on screen and the open one,
//!   then, while there is room, members of the groups there who have a chat with this account too: at
//!   most a hundred people, at most once a minute, and only while Java says it may: the app in front,
//!   connected, and no data or battery saving. Java says so again with every status poll, so a
//!   screen that has gone stops it.
//! - The server answers for contacts only: 94 members of groups named alone brought no row (seen
//!   live December 24, 2026). So a group may be active without this client knowing.
//! - A question is not a send. After three in a row without an answer none is asked until the app
//!   starts again.
//! - Blocked people are neither asked for nor kept.

use super::*;
use messenger_protocol::{
    gateway::presence::MAX_PRESENCE_IDS,
    lightspeed::{PresenceRow, presence_rows},
};
use std::sync::{Arc, LazyLock};

const MAX_PEOPLE: usize = 1000;
/// Chats taken from Java at once: more than a screen holds.
const MAX_WANTED: usize = 200;
const EVERY: Duration = Duration::from_secs(60);
/// How long Java's last word on what is on screen is believed.
const WANTED_FOR: Duration = Duration::from_secs(10);
/// How often the chats are looked up again while there is nobody to ask about.
const LOOK_AGAIN: Duration = Duration::from_secs(5);
const GIVE_UP_AFTER: u32 = 3;
/// In place of a last activity: this is a group. `Presence.java` knows it too.
const GROUP_MARK: i64 = -1;
const WITHOUT_EXPIRY_MS: i64 = 5 * 60 * 1000;

/// The limits on asking. One for the whole process, so that a reconnect does not start them again.
#[derive(Default)]
struct Pace {
    asked: Option<Instant>,
    unanswered: u32,
}

static PACE: LazyLock<Arc<Mutex<Pace>>> = LazyLock::new(Arc::default);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Person {
    /// Active until this time (Unix milliseconds); 0 when not active.
    until_ms: i64,
    /// 0 when unknown.
    last_active_ms: i64,
}

pub(crate) struct Presence {
    enabled: bool,
    wanted: Vec<String>,
    wanted_at: Option<Instant>,
    looked: Option<Instant>,
    people: HashMap<i64, Person>,
    /// The wanted chats whose id is not the other person's: encrypted ones.
    chats: HashMap<String, i64>,
    /// The wanted groups and their members.
    groups: HashMap<String, Vec<i64>>,
    task: Option<i64>,
    /// Moves whenever what Java would read changes.
    version: u64,
    pace: Arc<Mutex<Pace>>,
}

impl Default for Presence {
    fn default() -> Self {
        Self { enabled: false, wanted: Vec::new(), wanted_at: None, looked: None, people: HashMap::new(),
            chats: HashMap::new(), groups: HashMap::new(), task: None, version: 0, pace: PACE.clone() }
    }
}

impl Presence {
    /// Java's word, once a status poll: the switch, whether asking is allowed now, and the chats
    /// on screen.
    fn tell(&mut self, enabled: bool, may_ask: bool, mut threads: Vec<String>, now: Instant) -> u64 {
        if !enabled && !(self.people.is_empty() && self.chats.is_empty()) {
            self.people.clear();
            self.chats.clear();
            self.groups.clear();
            self.version += 1;
        }
        self.enabled = enabled;
        if enabled && may_ask {
            threads.truncate(MAX_WANTED);
            self.wanted = threads;
            self.wanted_at = Some(now);
        } else {
            self.wanted.clear();
            self.wanted_at = None;
        }
        self.version
    }

    /// The chats to ask about, when a question may leave now.
    fn due(&mut self, now: Instant) -> Option<Vec<String>> {
        let since = |then: Option<Instant>| then.map(|then| now.saturating_duration_since(then));
        if !self.enabled || self.wanted.is_empty() || since(self.wanted_at).is_none_or(|age| age > WANTED_FOR)
            || since(self.looked).is_some_and(|age| age < LOOK_AGAIN)
        {
            return None;
        }
        {
            let pace = lock(&self.pace);
            if pace.unanswered >= GIVE_UP_AFTER || since(pace.asked).is_some_and(|age| age < EVERY) {
                return None;
            }
        }
        self.looked = Some(now);
        Some(self.wanted.clone())
    }

    /// Whether Java lately said that a list or chat is in front and that questions may leave.
    pub(super) fn in_front(&self, now: Instant) -> bool {
        self.enabled && self.wanted_at.is_some_and(|at| now.saturating_duration_since(at) <= WANTED_FOR)
    }

    fn forget(&mut self, contact: i64) {
        if self.people.remove(&contact).is_some() {
            self.version += 1;
        }
    }

    fn keep(&mut self, contact: i64, person: Person, now_ms: i64) {
        if !self.people.contains_key(&contact) && self.people.len() >= MAX_PEOPLE {
            self.people.retain(|_, held| held.until_ms > now_ms);
            if self.people.len() >= MAX_PEOPLE {
                let oldest = self.people.iter()
                    .min_by_key(|(_, held)| (held.until_ms, held.last_active_ms)).map(|(id, _)| *id);
                if let Some(oldest) = oldest {
                    self.people.remove(&oldest);
                }
            }
            self.version += 1;
        }
        if self.people.insert(contact, person) != Some(person) {
            self.version += 1;
        }
    }

    /// Triples of id, active until and last active. An id is a person's, or an encrypted chat's; or a
    /// group's, active as long as its last active member, with [`GROUP_MARK`] for the third.
    fn snapshot(&self) -> Vec<String> {
        let mut out = Vec::with_capacity(3 * (self.people.len() + self.chats.len()));
        let mut push = |id: String, person: &Person| {
            out.extend([id, person.until_ms.to_string(), person.last_active_ms.to_string()]);
        };
        for (contact, person) in &self.people {
            push(contact.to_string(), person);
        }
        for (chat, contact) in &self.chats {
            if let Some(person) = self.people.get(contact) {
                push(chat.clone(), person);
            }
        }
        for (group, members) in &self.groups {
            let until_ms = members.iter().filter_map(|id| self.people.get(id)).map(|p| p.until_ms).max().unwrap_or(0);
            if until_ms > 0 {
                push(group.clone(), &Person { until_ms, last_active_ms: GROUP_MARK });
            }
        }
        out
    }
}

pub(crate) trait PresenceGateway {
    fn ask(&mut self, contact_ids: &[i64]) -> Option<i64>;
}

impl PresenceGateway for Connector {
    fn ask(&mut self, contact_ids: &[i64]) -> Option<i64> {
        self.request_presence(contact_ids).ok()
    }
}

/// The other person of a saved one-to-one chat that may be asked about, and whether they are
/// blocked. None for a group, a held chat or an unknown one.
fn other(store: &InboxStore, account: &str, thread: &str) -> Option<(i64, bool)> {
    let meta = store.thread_meta(thread).ok()??;
    // Looked at first: a group's details would be read only to be thrown away.
    if !matches!(meta.kind, 1 | 15) {
        return None;
    }
    let info = store.chat_info(account, thread).ok()??;
    if !info.folder.reachable() {
        return None;
    }
    // A plain one-to-one chat is named after the other person.
    let peer = info.peer.as_deref().or((meta.kind == 1).then_some(thread))?;
    let contact: i64 = peer.parse().ok().filter(|id| *id > 0)?;
    if peer == account {
        return None;
    }
    let blocked = info.blocked || store.is_blocked(account, peer).unwrap_or(true);
    Some((contact, blocked))
}

/// The other members of a saved group that may be asked about: those with a one-to-one chat, since
/// nothing is answered about strangers.
fn members(store: &InboxStore, account: &str, thread: &str) -> Option<Vec<i64>> {
    let meta = store.thread_meta(thread).ok()??;
    if !matches!(meta.kind, 2 | 16) {
        return None;
    }
    let info = store.chat_info(account, thread).ok()??;
    if !info.folder.reachable() || !info.member {
        return None;
    }
    Some(info.members.iter().filter(|member| member.contact_id != account)
        .filter_map(|member| member.contact_id.parse().ok().filter(|id| *id > 0))
        .filter(|id: &i64| matches!(store.thread_meta(&id.to_string()), Ok(Some(chat)) if chat.kind == 1)).collect())
}

impl Shared {
    /// Sends the question that is due, if one is. Only the socket thread calls this.
    pub(crate) fn drain_presence(&self, gateway: &mut impl PresenceGateway, store: &InboxStore, account: &str,
        now: Instant) {
        let Some(threads) = lock(&self.presence).due(now) else { return };
        let (mut ids, mut chats, mut blocked) = (Vec::new(), HashMap::new(), Vec::new());
        let mut groups = Vec::new();
        for thread in threads {
            let Some((contact, held)) = other(store, account, &thread) else {
                if let Some(members) = members(store, account, &thread) {
                    groups.push((thread, members));
                }
                continue;
            };
            if held {
                blocked.push(contact);
            } else if ids.len() < MAX_PRESENCE_IDS || ids.contains(&contact) {
                if thread.parse() != Ok(contact) {
                    chats.insert(thread, contact);
                }
                if !ids.contains(&contact) {
                    ids.push(contact);
                }
            }
        }
        // One of each group in turn, so that a large one does not take all the room.
        for at in 0..groups.iter().map(|(_, members)| members.len()).max().unwrap_or(0) {
            for id in groups.iter().filter_map(|(_, members)| members.get(at)) {
                if ids.len() < MAX_PRESENCE_IDS && !ids.contains(id)
                    && !store.is_blocked(account, &id.to_string()).unwrap_or(true) {
                    ids.push(*id);
                }
            }
        }
        let groups: HashMap<_, _> = groups.into_iter().collect();
        let mut presence = lock(&self.presence);
        for contact in blocked {
            presence.forget(contact);
        }
        // Turned off while the chats were read.
        if !presence.enabled {
            return;
        }
        if presence.chats != chats || presence.groups != groups {
            presence.chats = chats;
            presence.groups = groups;
            presence.version += 1;
        }
        if ids.is_empty() {
            return;
        }
        if let Some(task) = gateway.ask(&ids) {
            presence.task = Some(task);
            lock(&presence.pace).asked = Some(now);
        }
    }

    pub(crate) fn presence_answered(&self, task: i64, answered: bool) {
        let mut presence = lock(&self.presence);
        if presence.task != Some(task) {
            return;
        }
        presence.task = None;
        let mut pace = lock(&presence.pace);
        pace.unanswered = if answered { 0 } else { pace.unanswered.saturating_add(1) };
    }

    /// Takes the presence rows of one batch, asked for or pushed.
    pub(crate) fn observe_presence(&self, store: &InboxStore, account: &str, records: &[Record], now_ms: i64) {
        for record in records {
            if let Record::UserBlockStatus(row) = record && row.success && row.action == 1 {
                lock(&self.presence).forget(row.contact_id);
            }
        }
        let rows = presence_rows(records);
        if rows.is_empty() || !lock(&self.presence).enabled {
            return;
        }
        for row in rows {
            match row {
                PresenceRow::Cleared => {
                    let mut presence = lock(&self.presence);
                    if !presence.people.is_empty() {
                        presence.people.clear();
                        presence.version += 1;
                    }
                }
                PresenceRow::Person { contact_id, active, last_active_ms, expires_ms } => {
                    let id = contact_id.to_string();
                    if id == account {
                        continue;
                    }
                    let blocked = store.is_blocked(account, &id).unwrap_or(true);
                    let mut presence = lock(&self.presence);
                    if blocked {
                        presence.forget(contact_id);
                    } else if presence.enabled {
                        let until_ms = if active {
                            expires_ms.unwrap_or_else(|| now_ms.saturating_add(WITHOUT_EXPIRY_MS))
                        } else {
                            0
                        };
                        let person = Person { until_ms, last_active_ms: last_active_ms.unwrap_or(0) };
                        presence.keep(contact_id, person, now_ms);
                    }
                }
            }
        }
    }

    /// Java's word on the switch and the chats on screen; returns the version of what it can read.
    pub(crate) fn tell_presence(&self, enabled: bool, may_ask: bool, threads: Vec<String>, now: Instant) -> u64 {
        lock(&self.presence).tell(enabled, may_ask, threads, now)
    }

    pub(crate) fn presence_snapshot(&self) -> Vec<String> {
        lock(&self.presence).snapshot()
    }

    /// A sealed thread's ID differs from its participant's tray ID. Resolve both
    /// from one presence snapshot, without an inbox lookup per visible person.
    #[cfg(any(feature = "app-bridge", test))]
    pub(super) fn app_presence(&self) -> Vec<serde_json::Value> {
        let presence = lock(&self.presence);
        presence.snapshot().chunks_exact(3).map(|row| serde_json::json!({
            "id": row[0], "until_ms": row[1].parse::<i64>().unwrap_or(0),
            "last_ms": row[2].parse::<i64>().unwrap_or(0),
            "person": presence.chats.get(&row[0]).map(i64::to_string),
        })).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messenger_core::sqlite::inbox::ParticipantChange;
    use messenger_protocol::lightspeed::{UserBlockStatus, Value};

    const ACCOUNT: &str = "100000000000001";
    const FRIEND: i64 = 100_000_000_000_002;
    const OTHER: i64 = 100_000_000_000_003;
    const BLOCKED: i64 = 100_000_000_000_004;
    const ASKING: i64 = 100_000_000_000_005;
    const SEALED_PEER: i64 = 100_000_000_000_006;
    const SEALED: &str = "800000000000001";
    const GROUP: &str = "900000000000001";
    const SEC: Duration = Duration::from_secs(1);

    #[derive(Default)]
    struct Fake(Vec<Vec<i64>>);

    impl PresenceGateway for Fake {
        fn ask(&mut self, contact_ids: &[i64]) -> Option<i64> {
            self.0.push(contact_ids.to_vec());
            Some(self.0.len() as i64)
        }
    }

    struct Dir(std::path::PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn meta(id: &str, kind: i64, encrypted: bool) -> ThreadMeta {
        ThreadMeta { thread_id: id.into(), name: None, kind, encrypted, last_activity_ms: 1, unread_count: None,
            has_messages: false }
    }

    /// Two plain one-to-one chats, one with a blocked person, a request, an encrypted chat and a
    /// group; and a session with limits of its own.
    fn setup() -> (Dir, InboxStore, Shared) {
        let dir = Dir(std::env::temp_dir().join(format!("presence-{}-{}", std::process::id(), rand::random::<u64>())));
        std::fs::create_dir(&dir.0).unwrap();
        let mut store = InboxStore::open(&dir.0.join("inbox.sqlite"), ACCOUNT).unwrap();
        let chats: Vec<_> = [FRIEND, OTHER, BLOCKED, ASKING].iter().map(|id| meta(&id.to_string(), 1, false))
            .chain([meta(SEALED, 15, true), meta(GROUP, 2, false)]).collect();
        store.upsert_threads(ACCOUNT, &chats).unwrap();
        let add = |thread: &str, contact: i64| ParticipantChange::Add { thread_id: thread.into(),
            contact_id: contact.to_string() };
        store.apply_participants(ACCOUNT, &[add(SEALED, SEALED_PEER), add(SEALED, ACCOUNT.parse().unwrap()),
            add(GROUP, ACCOUNT.parse().unwrap()), add(GROUP, FRIEND), add(GROUP, OTHER), add(GROUP, BLOCKED)]).unwrap();
        store.set_blocked(ACCOUNT, &[(BLOCKED.to_string(), true)]).unwrap();
        store.set_thread_folders(ACCOUNT, &[(ASKING.to_string(), ThreadFolder::Requests)]).unwrap();
        let shared = Shared::new(false);
        lock(&shared.presence).pace = Arc::default();
        (dir, store, shared)
    }

    fn everything() -> Vec<String> {
        [FRIEND, OTHER, BLOCKED, ASKING].iter().map(i64::to_string)
            .chain([SEALED.to_owned(), GROUP.to_owned(), ACCOUNT.to_owned(), "999".to_owned()]).collect()
    }

    fn row(contact: i64, status: i64, last: i64, expiry: i64) -> Record {
        let time = |ms| if ms == 0 { Value::Null } else { Value::I64(ms) };
        Record::Unhandled { name: "deleteThenInsertContactPresence".into(),
            args: vec![Value::I64(contact), Value::I64(status), time(last), time(expiry)] }
    }

    /// The snapshot as (id, until, last), sorted.
    fn read(shared: &Shared) -> Vec<(String, i64, i64)> {
        let values = shared.presence_snapshot();
        let mut out: Vec<_> = values.chunks_exact(3)
            .map(|v| (v[0].clone(), v[1].parse().unwrap(), v[2].parse().unwrap())).collect();
        out.sort();
        out
    }

    /// One poll of the screen and one turn of the socket thread.
    fn turn(shared: &Shared, store: &InboxStore, gateway: &mut Fake, threads: &[String], at: Instant) {
        shared.tell_presence(true, true, threads.to_vec(), at);
        shared.drain_presence(gateway, store, ACCOUNT, at);
    }

    #[test]
    fn only_the_people_of_the_chats_on_screen_are_asked_about() {
        let (_dir, store, shared) = setup();
        let mut gateway = Fake::default();
        turn(&shared, &store, &mut gateway, &everything(), Instant::now());
        // Asked even with "Allow sending" off: nothing about the account leaves.
        assert_eq!(gateway.0, [vec![FRIEND, OTHER, SEALED_PEER]]);
    }

    #[test]
    fn asked_at_most_once_a_minute_and_only_while_java_says_it_may() {
        let (_dir, store, shared) = setup();
        let mut gateway = Fake::default();
        let start = Instant::now();
        let friend = [FRIEND.to_string()];
        // Not while off, not while not allowed, not on an old word.
        shared.tell_presence(false, true, friend.to_vec(), start);
        shared.drain_presence(&mut gateway, &store, ACCOUNT, start);
        shared.tell_presence(true, false, friend.to_vec(), start);
        shared.drain_presence(&mut gateway, &store, ACCOUNT, start);
        shared.tell_presence(true, true, friend.to_vec(), start);
        shared.drain_presence(&mut gateway, &store, ACCOUNT, start + WANTED_FOR + SEC);
        assert!(gateway.0.is_empty(), "{:?}", gateway.0);
        for second in 0..150 {
            turn(&shared, &store, &mut gateway, &friend, start + SEC * second);
        }
        assert_eq!(gateway.0.len(), 3, "at 0, 60 and 120 seconds");
        // Silence after the screen has gone.
        shared.drain_presence(&mut gateway, &store, ACCOUNT, start + SEC * 300);
        assert_eq!(gateway.0.len(), 3);
        // Nobody to ask about costs no turn, and someone arriving is asked at once.
        let later = start + SEC * 400;
        turn(&shared, &store, &mut gateway, &[ACCOUNT.to_owned()], later);
        turn(&shared, &store, &mut gateway, &friend, later + LOOK_AGAIN);
        assert_eq!(gateway.0.len(), 4);
    }

    #[test]
    fn at_most_a_hundred_people_are_named() {
        let (_dir, mut store, shared) = setup();
        let ids: Vec<String> = (0..150).map(|i| (100_000_000_001_000i64 + i).to_string()).collect();
        store.upsert_threads(ACCOUNT, &ids.iter().map(|id| meta(id, 1, false)).collect::<Vec<_>>()).unwrap();
        let mut gateway = Fake::default();
        turn(&shared, &store, &mut gateway, &ids, Instant::now());
        assert_eq!(gateway.0[0].len(), MAX_PRESENCE_IDS);
    }

    #[test]
    fn groups_share_what_room_the_one_to_one_chats_leave() {
        let (_dir, mut store, shared) = setup();
        let (big, small) = ("900000000000002", "900000000000003");
        store.upsert_threads(ACCOUNT, &[meta(big, 2, false), meta(small, 2, false)]).unwrap();
        let add = |thread: &str, contact: i64| ParticipantChange::Add { thread_id: thread.into(), contact_id: contact.to_string() };
        let me: i64 = ACCOUNT.parse().unwrap();
        let mut changes = vec![add(big, me), add(small, me), add(small, OTHER)];
        let known: Vec<i64> = (0..150).map(|i| 100_000_000_001_000 + i).collect();
        store.upsert_threads(ACCOUNT, &known.iter().map(|id| meta(&id.to_string(), 1, false)).collect::<Vec<_>>()).unwrap();
        let stranger = 100_000_000_002_000;
        changes.extend(known.iter().map(|id| add(big, *id)).chain([add(small, stranger)]));
        store.apply_participants(ACCOUNT, &changes).unwrap();
        let mut gateway = Fake::default();
        turn(&shared, &store, &mut gateway, &[big.to_owned(), small.to_owned(), FRIEND.to_string()], Instant::now());
        let asked = &gateway.0[0];
        assert_eq!((asked[0], asked.len()), (FRIEND, MAX_PRESENCE_IDS));
        assert!(asked.contains(&OTHER));
        assert!(!asked.contains(&stranger), "nothing is answered about them");
    }

    #[test]
    fn three_questions_without_an_answer_end_the_asking() {
        let (_dir, store, shared) = setup();
        let mut gateway = Fake::default();
        let friend = [FRIEND.to_string()];
        let start = Instant::now();
        let minute = |n: u32| start + EVERY * n + SEC * n;
        // Two unanswered, then an answer: counting starts over.
        for (n, answered) in [false, false, true, false, false].into_iter().enumerate() {
            turn(&shared, &store, &mut gateway, &friend, minute(n as u32));
            shared.presence_answered(n as i64 + 1, answered);
        }
        assert_eq!(gateway.0.len(), 5);
        // An answer to another task counts for nothing.
        turn(&shared, &store, &mut gateway, &friend, minute(5));
        shared.presence_answered(99, true);
        shared.presence_answered(6, false);
        shared.presence_answered(6, false);
        for n in 6..20 {
            turn(&shared, &store, &mut gateway, &friend, minute(n));
        }
        assert_eq!(gateway.0.len(), 6);
        // A reconnect does not start the count again.
        let pace = lock(&shared.presence).pace.clone();
        let next = Shared::new(true);
        lock(&next.presence).pace = pace;
        turn(&next, &store, &mut gateway, &friend, minute(30));
        assert_eq!(gateway.0.len(), 6);
    }

    #[test]
    fn a_new_session_shares_the_limits_of_the_process() {
        let (first, second) = (Shared::new(true), Shared::new(true));
        assert!(Arc::ptr_eq(&lock(&first.presence).pace, &lock(&second.presence).pace));
    }

    #[test]
    fn rows_are_kept_only_while_shown_and_say_who_is_active() {
        let (_dir, store, shared) = setup();
        let now = 1_000_000_000;
        let rows = [row(FRIEND, 2, 5, now + 7), row(OTHER, 1, 6, now + 9), row(SEALED_PEER, 2, 0, 0),
            row(BLOCKED, 2, 7, now + 9), row(ACCOUNT.parse().unwrap(), 2, 8, now + 9)];
        // Before the screen has said the switch is on, nothing is kept.
        shared.observe_presence(&store, ACCOUNT, &rows, now);
        assert!(read(&shared).is_empty());
        let mut gateway = Fake::default();
        turn(&shared, &store, &mut gateway, &everything(), Instant::now());
        let before = shared.tell_presence(true, false, Vec::new(), Instant::now());
        shared.observe_presence(&store, ACCOUNT, &rows, now);
        assert_eq!(read(&shared), [
            (FRIEND.to_string(), now + 7, 5),
            (OTHER.to_string(), 0, 6),
            (SEALED_PEER.to_string(), now + WITHOUT_EXPIRY_MS, 0),
            // The encrypted chat is found by its own id too.
            (SEALED.to_owned(), now + WITHOUT_EXPIRY_MS, 0),
            (GROUP.to_owned(), now + 7, GROUP_MARK),
        ]);
        let version = shared.tell_presence(true, false, Vec::new(), Instant::now());
        assert!(version > before);
        let visible = shared.app_presence();
        assert!(visible.iter().any(|row| row["id"] == SEALED && row["person"] == SEALED_PEER.to_string()));
        assert!(visible.iter().all(|row| row["id"] != GROUP || row["person"].is_null()));
        // The same rows again change nothing.
        shared.observe_presence(&store, ACCOUNT, &rows[..2], now);
        assert_eq!(shared.tell_presence(true, false, Vec::new(), Instant::now()), version);
        // A block drops the person, whether or not it is saved yet.
        let block = Record::UserBlockStatus(UserBlockStatus { contact_id: FRIEND, action: 1, success: true,
            blocked_by_viewer_status: None, unblocked_since_ms: None });
        shared.observe_presence(&store, ACCOUNT, &[block], now);
        assert!(!read(&shared).iter().any(|entry| entry.0 == FRIEND.to_string()));
        shared.observe_presence(&store, ACCOUNT, &[Record::Unhandled {
            name: "truncatePresenceDatabase".into(), args: Vec::new() }], now);
        assert!(read(&shared).is_empty());
        // Turning the switch off drops what was held and takes no more.
        shared.observe_presence(&store, ACCOUNT, &rows, now);
        assert!(!read(&shared).is_empty());
        let held = shared.tell_presence(true, false, Vec::new(), Instant::now());
        assert!(shared.tell_presence(false, false, Vec::new(), Instant::now()) > held);
        assert!(shared.app_presence().is_empty());
        assert!(read(&shared).is_empty());
        shared.observe_presence(&store, ACCOUNT, &rows, now);
        assert!(read(&shared).is_empty());
    }

    #[test]
    fn a_person_blocked_since_the_last_row_is_dropped_at_the_next_question() {
        let (_dir, mut store, shared) = setup();
        let mut gateway = Fake::default();
        shared.tell_presence(true, false, Vec::new(), Instant::now());
        shared.observe_presence(&store, ACCOUNT, &[row(FRIEND, 2, 1, 9), row(OTHER, 2, 1, 9)], 1);
        store.set_blocked(ACCOUNT, &[(FRIEND.to_string(), true)]).unwrap();
        turn(&shared, &store, &mut gateway, &everything(), Instant::now());
        assert_eq!(gateway.0, [vec![OTHER, SEALED_PEER]]);
        assert_eq!(read(&shared), [(OTHER.to_string(), 9, 1), (GROUP.to_owned(), 9, GROUP_MARK)]);
    }

    #[test]
    fn no_more_than_a_thousand_people_are_held() {
        let (_dir, store, shared) = setup();
        shared.tell_presence(true, false, Vec::new(), Instant::now());
        let first = 200_000_000_000_000i64;
        // Expiring later the later they come; the first 10 have already gone at time 1000.
        let rows: Vec<_> = (0..1000).map(|i| row(first + i, 2, 1, 990 + i)).collect();
        shared.observe_presence(&store, ACCOUNT, &rows, 1000);
        assert_eq!(read(&shared).len(), MAX_PEOPLE);
        shared.observe_presence(&store, ACCOUNT, &[row(FRIEND, 2, 1, 5000)], 1000);
        let held = read(&shared);
        assert_eq!(held.len(), 1000 - 11 + 1, "the expired ones went first");
        // Full again with nobody expired: the one expiring soonest makes room.
        let rows: Vec<_> = (2000..2012).map(|i| row(first + i, 2, 1, 6000)).collect();
        shared.observe_presence(&store, ACCOUNT, &rows, 1000);
        let held = read(&shared);
        assert_eq!(held.len(), MAX_PEOPLE);
        assert!(!held.iter().any(|entry| entry.0 == (first + 11).to_string()));
        assert!(held.iter().any(|entry| entry.0 == (first + 2011).to_string()));
    }
}
