//! "New message": person search and chat creation on the running session.
//!
//! **Unverified on a live account.** Java queues a command here; only the
//! socket thread sends it. Names and queries stay out of the status JSON,
//! logs and `Debug`; Java reads them through dedicated calls.
//!
//! - A search is read only and needs the session to be live. Only the newest
//!   search is kept, so an answer to an earlier one is dropped.
//! - Creating a chat has a server effect, so it needs "Allow sending" when it
//!   is queued and again before each of its requests. Each request leaves at
//!   most once: there is no retry, and a person whose chat was already
//!   requested in this session is not requested again unless the server
//!   refused the first request.

use super::*;
use messenger_protocol::{connector::ChatOutcome, lightspeed::Person};

const MAX_WAIT: Duration = Duration::from_secs(45);
/// People whose creation left the device in this session. When full, further
/// creations are refused rather than risking a repeat.
const MAX_REQUESTED: usize = 256;

/// One search result and the one-to-one chat with them already saved here.
struct Found {
    person: Person,
    chat: Option<String>,
}

enum Results {
    Pending,
    Done(Vec<Found>),
    Failed,
}

struct Search {
    id: u64,
    /// Present until the socket thread takes it.
    query: Option<Zeroizing<String>>,
    /// The typed words, kept until the answer, to tell whether to offer the account itself.
    words: Zeroizing<String>,
    task: Option<(i64, Instant)>,
    results: Results,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    Queued,
    /// Waiting for the answer to the create-thread task.
    Thread(i64, Instant),
    EncryptedQueued,
    /// Waiting for the answer to the create-encrypted-thread task.
    Encrypted(i64, Instant),
    Done,
    Failed,
    Unknown,
}

impl Stage {
    fn active(self) -> bool {
        !matches!(self, Self::Done | Self::Failed | Self::Unknown)
    }

    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Thread(..) | Self::EncryptedQueued | Self::Encrypted(..) => "sent",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

struct Create {
    id: u64,
    user_id: i64,
    encrypted: bool,
    stage: Stage,
}

#[derive(Default)]
pub(crate) struct Requests {
    search: Option<Search>,
    create: Option<Create>,
    requested: HashSet<i64>,
}

trait PeopleGateway {
    fn search(&mut self, query: &str) -> Option<i64>;
    fn create(&mut self, user: i64) -> Option<i64>;
    fn create_encrypted(&mut self, user: i64) -> Option<i64>;
}

impl PeopleGateway for Connector {
    fn search(&mut self, query: &str) -> Option<i64> {
        self.search_people(query).ok()
    }
    fn create(&mut self, user: i64) -> Option<i64> {
        self.create_thread(user).ok()
    }
    fn create_encrypted(&mut self, user: i64) -> Option<i64> {
        self.create_encrypted_thread(user).ok()
    }
}

/// The saved one-to-one chat with this person, if there is one.
pub(crate) fn existing_chat(store: &InboxStore, account: &str, user: &str) -> Option<String> {
    if let Ok(Some(thread)) = store.thread_with_peer(account, user) {
        return Some(thread);
    }
    // Before any participant row, a one-to-one thread is keyed by the other person.
    let meta = store.thread_meta(user).ok().flatten()?;
    matches!(
        (meta.encrypted, meta.kind),
        (false, 1) | (true, 15) | (true, 0)
    )
    .then(|| user.to_owned())
}

impl Shared {
    pub(super) fn live(&self) -> bool {
        !self.stop.load(Ordering::Acquire) && lock(&self.status).phase == Phase::Live
    }

    /// Queue a search, replacing any earlier one. `None` when the session is
    /// not online or the text cannot be searched.
    pub(crate) fn queue_search(&self, query: &str) -> Option<u64> {
        let query = query.trim();
        if !messenger_protocol::gateway::people::valid_query(query) || !self.live() {
            return None;
        }
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        lock(&self.people).search = Some(Search {
            id,
            query: Some(Zeroizing::new(query.to_owned())),
            words: Zeroizing::new(query.to_owned()),
            task: None,
            results: Results::Pending,
        });
        self.waker.wake();
        Some(id)
    }

    /// Queue one chat creation for a person from the current search results.
    /// A person already requested in this session gets an `unknown` request
    /// that sends nothing.
    pub(crate) fn queue_create(&self, search: u64, user: i64) -> Option<u64> {
        if !self.sending_allowed() || !self.live() {
            return None;
        }
        let mut people = lock(&self.people);
        if people.create.as_ref().is_some_and(|c| c.stage.active()) {
            return None;
        }
        let Some(Search {
            id,
            results: Results::Done(found),
            ..
        }) = &people.search
        else {
            return None;
        };
        let encrypted = found
            .iter()
            .find(|f| f.person.user_id == user)
            .filter(|_| *id == search)?
            .person
            .default_e2ee;
        let stage = if people.requested.contains(&user) {
            Stage::Unknown
        } else if people.requested.len() >= MAX_REQUESTED {
            return None;
        } else {
            Stage::Queued
        };
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        people.create = Some(Create {
            id,
            user_id: user,
            encrypted,
            stage,
        });
        Some(id)
    }

    /// `None` while the answer is pending. Otherwise the state, `done` or
    /// `failed`, then four strings for each person: ID, name, context line and
    /// the saved chat with them (empty when absent).
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn search_result(&self, search: u64) -> Option<Vec<String>> {
        let people = lock(&self.people);
        let current = people.search.as_ref().filter(|s| s.id == search);
        match current.map(|s| &s.results) {
            Some(Results::Pending) => None,
            Some(Results::Done(found)) => {
                let mut out = vec!["done".to_owned()];
                for f in found {
                    out.push(f.person.user_id.to_string());
                    out.push(f.person.name.clone());
                    out.push(f.person.context.clone().unwrap_or_default());
                    out.push(f.chat.clone().unwrap_or_default());
                }
                Some(out)
            }
            Some(Results::Failed) | None => Some(vec!["failed".to_owned()]),
        }
    }

    /// `queued`, `sent`, `done`, `failed`, `unknown`, or `absent`.
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn create_state(&self, create: u64) -> &'static str {
        lock(&self.people)
            .create
            .as_ref()
            .filter(|c| c.id == create)
            .map_or("absent", |c| c.stage.name())
    }

    pub(super) fn drain_people(self: &Arc<Self>, connector: &mut Connector) {
        self.dispatch_people(connector, Instant::now());
    }

    fn dispatch_people(&self, gateway: &mut impl PeopleGateway, now: Instant) {
        // Take the work, then send without holding the lock Java reads through.
        let (query, create) = {
            let mut people = lock(&self.people);
            let query = people.search.as_mut().and_then(|s| {
                if s.task.is_some_and(|(_, until)| now >= until) {
                    s.task = None;
                    s.results = Results::Failed;
                }
                Some((s.id, s.query.take()?))
            });
            let create = people.create.as_mut().and_then(|c| match c.stage {
                Stage::Thread(_, until) | Stage::Encrypted(_, until) if now >= until => {
                    c.stage = Stage::Unknown;
                    None
                }
                Stage::Queued | Stage::EncryptedQueued => Some((c.id, c.user_id, c.stage)),
                _ => None,
            });
            (query, create)
        };
        if let Some((id, query)) = query {
            let task = self.live().then(|| gateway.search(&query)).flatten();
            let mut people = lock(&self.people);
            if let Some(search) = people.search.as_mut().filter(|s| s.id == id) {
                match task {
                    Some(task) => search.task = Some((task, now + MAX_WAIT)),
                    None => search.results = Results::Failed,
                }
            }
        }
        let Some((id, user, stage)) = create else {
            return;
        };
        let allowed = self.sending_allowed() && self.live();
        let next = if stage == Stage::Queued {
            match allowed.then(|| gateway.create(user)).flatten() {
                Some(task) => {
                    lock(&self.people).requested.insert(user);
                    Stage::Thread(task, now + MAX_WAIT)
                }
                None => Stage::Failed,
            }
        } else {
            // The first request already left, so stopping here ends as unknown.
            match allowed.then(|| gateway.create_encrypted(user)).flatten() {
                Some(task) => Stage::Encrypted(task, now + MAX_WAIT),
                None => Stage::Unknown,
            }
        };
        if let Some(create) = lock(&self.people).create.as_mut().filter(|c| c.id == id) {
            create.stage = next;
        }
    }

    pub(super) fn people_found(
        &self,
        task: i64,
        found: Option<Vec<Person>>,
        store: &InboxStore,
        account: &str,
    ) {
        let query = lock(&self.people).search.as_ref()
            .filter(|s| s.task.is_some_and(|(id, _)| id == task))
            .map(|s| Zeroizing::new(s.words.to_string()));
        let found = found.map(|mut found| {
            if let Some(me) = yourself(store, account, query.as_ref().map(|q| q.as_str()), &found) {
                found.insert(0, me);
            }
            found
        });
        let results = match found {
            Some(found) => Results::Done(
                found
                    .into_iter()
                    .map(|person| Found {
                        chat: existing_chat(store, account, &person.user_id.to_string()),
                        person,
                    })
                    .collect(),
            ),
            None => Results::Failed,
        };
        let mut people = lock(&self.people);
        if let Some(search) = people
            .search
            .as_mut()
            .filter(|s| s.task.is_some_and(|(id, _)| id == task))
        {
            search.task = None;
            search.results = results;
        }
    }

    pub(super) fn chat_answered(&self, task: i64, outcome: ChatOutcome, followups: &[i64]) {
        for label in followups {
            lock(&self.status).note_error(&format!("new chat: follow-up task {label} was not run"));
        }
        let mut people = lock(&self.people);
        let Requests {
            create: Some(create),
            requested,
            ..
        } = &mut *people
        else {
            return;
        };
        create.stage = match (create.stage, outcome) {
            (Stage::Thread(id, _), ChatOutcome::Rejected) if id == task => {
                // Nothing was made, so the person may ask again by hand.
                requested.remove(&create.user_id);
                Stage::Failed
            }
            (Stage::Thread(id, _), ChatOutcome::Confirmed | ChatOutcome::Answered)
                if id == task && create.encrypted =>
            {
                Stage::EncryptedQueued
            }
            (Stage::Thread(id, _) | Stage::Encrypted(id, _), ChatOutcome::Confirmed)
                if id == task =>
            {
                Stage::Done
            }
            (Stage::Encrypted(id, _), ChatOutcome::Rejected) if id == task => Stage::Failed,
            (Stage::Thread(id, _) | Stage::Encrypted(id, _), _) if id == task => Stage::Unknown,
            (stage, _) => stage,
        };
    }

    /// The session ended: retire whatever is waiting.
    pub(super) fn finish_people(&self) {
        let mut people = lock(&self.people);
        if let Some(search) = people.search.as_mut() {
            search.query = None;
            search.task = None;
            if matches!(search.results, Results::Pending) {
                search.results = Results::Failed;
            }
        }
        if let Some(create) = people.create.as_mut() {
            create.stage = match create.stage {
                Stage::Queued => Stage::Failed,
                stage if stage.active() => Stage::Unknown,
                stage => stage,
            };
        }
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use jni::{
        JNIEnv,
        objects::{JClass, JObject, JString},
        sys::{jlong, jobjectArray, jstring},
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// Returns a search number, or 0 when the session cannot search.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_searchNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        query: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let query = crate::inbox_jni::read_text(&mut env, &query, 512).ok()?;
            shared.queue_search(&query).map(|id| id as jlong)
        }))
        .ok()
        .flatten()
        .unwrap_or(0)
    }

    /// Null while pending. See [`super::Shared::search_result`] for the layout.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_resultNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        search: jlong,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let values = match super::super::session(handle as u64) {
                Some(shared) => shared.search_result(search as u64)?,
                None => vec!["failed".to_owned()],
            };
            let array = env
                .new_object_array(values.len() as i32, "java/lang/String", JObject::null())
                .ok()?;
            for (index, value) in values.iter().enumerate() {
                let text = env.auto_local(env.new_string(value).ok()?);
                env.set_object_array_element(&array, index as i32, &text)
                    .ok()?;
            }
            Some(array.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }

    /// Returns a request number, or 0 when nothing was queued.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_createNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        search: jlong,
        user: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let user =
                super::super::plain::key(&crate::inbox_jni::identifier(&mut env, &user).ok()?)?;
            shared
                .queue_create(search as u64, user)
                .map(|id| id as jlong)
        }))
        .ok()
        .flatten()
        .unwrap_or(0)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_createStateNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        create: jlong,
    ) -> jstring {
        let state = catch_unwind(|| {
            super::super::session(handle as u64).map(|s| s.create_state(create as u64))
        })
        .ok()
        .flatten()
        .unwrap_or("absent");
        env.new_string(state)
            .map(|value| value.into_raw())
            .unwrap_or(std::ptr::null_mut())
    }

    /// The saved one-to-one chat with a person, or null. Reads the inbox; call
    /// off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePeople_findChatNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
        user: JString<'_>,
    ) -> jstring {
        use crate::inbox_jni::{identifier, read_path};
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let user = identifier(&mut env, &user).ok()?;
            let chat = {
                let _writer = super::super::inbox_write_lock();
                let store =
                    super::super::InboxStore::open(std::path::Path::new(&path), &account).ok()?;
                super::existing_chat(&store, &account, &user)?
            };
            Some(env.new_string(chat).ok()?.into_raw())
        }))
        .ok()
        .flatten()
        .unwrap_or(std::ptr::null_mut())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: &str = "101";

    #[derive(Default)]
    struct Mock {
        sent: Vec<(&'static str, String)>,
        refuse: bool,
    }

    impl Mock {
        fn task(&mut self, kind: &'static str, value: String) -> Option<i64> {
            (!self.refuse).then(|| {
                self.sent.push((kind, value));
                self.sent.len() as i64
            })
        }
    }

    impl PeopleGateway for Mock {
        fn search(&mut self, query: &str) -> Option<i64> {
            self.task("search", query.to_owned())
        }
        fn create(&mut self, user: i64) -> Option<i64> {
            self.task("create", user.to_string())
        }
        fn create_encrypted(&mut self, user: i64) -> Option<i64> {
            self.task("encrypted", user.to_string())
        }
    }

    fn person(user_id: i64, default_e2ee: bool) -> Person {
        Person {
            user_id,
            name: "Synthetic Person".into(),
            context: None,
            default_e2ee,
        }
    }

    fn fixture(test: impl FnOnce(&mut InboxStore, &Arc<Shared>)) {
        let dir = std::env::temp_dir().join(format!(
            "people-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir(&dir).unwrap();
        let mut store = InboxStore::open(&dir.join("inbox.sqlite"), OWNER).unwrap();
        let shared = Arc::new(Shared::new(true));
        shared.set_phase(Phase::Live);
        test(&mut store, &shared);
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Search, send and answer; returns the search number.
    fn searched(
        shared: &Shared,
        store: &InboxStore,
        gateway: &mut Mock,
        found: Vec<Person>,
    ) -> u64 {
        let id = shared.queue_search(" synthetic ").unwrap();
        shared.dispatch_people(gateway, Instant::now());
        shared.people_found(gateway.sent.len() as i64, Some(found), store, OWNER);
        id
    }

    #[test]
    fn search_needs_a_live_session_but_not_the_switch() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            shared.set_sending_allowed(false);
            for bad in ["", "  ", "a\nb", &"x".repeat(65)] {
                assert!(shared.queue_search(bad).is_none());
            }
            let id = shared.queue_search("synthetic").unwrap();
            assert_eq!(shared.search_result(id), None);
            shared.dispatch_people(&mut gateway, Instant::now());
            shared.dispatch_people(&mut gateway, Instant::now());
            assert_eq!(gateway.sent, [("search", "synthetic".to_owned())]);
            shared.people_found(1, Some(vec![person(202, false)]), store, OWNER);
            assert_eq!(
                shared.search_result(id).unwrap(),
                ["done", "202", "Synthetic Person", "", ""]
            );
            assert!(!shared.status_json().contains("Synthetic"));
            assert!(!shared.status_json().contains("202"));
            for phase in [Phase::Syncing, Phase::Disconnected, Phase::Failed] {
                shared.set_phase(phase);
                assert!(shared.queue_search("synthetic").is_none());
            }
        });
    }

    #[test]
    fn the_account_is_offered_first_when_its_name_is_typed() {
        fixture(|store, shared| {
            store.upsert_contacts(OWNER, &[messenger_core::sqlite::inbox::ContactName {
                contact_id: OWNER.into(), name: Some("Synthetic Owner".into()) }]).unwrap();
            let mut gateway = Mock::default();
            let id = searched(shared, store, &mut gateway, vec![person(202, false)]);
            assert_eq!(shared.search_result(id).unwrap(),
                ["done", OWNER, "Synthetic Owner", "You", "", "202", "Synthetic Person", "", ""]);
            // It can then be asked for, as a plain one-to-one chat.
            shared.queue_create(id, OWNER.parse().unwrap()).unwrap();
            shared.dispatch_people(&mut gateway, Instant::now());
            assert_eq!(gateway.sent.last().unwrap(), &("create", OWNER.to_owned()));
            // Not offered for words its name does not start with, or twice.
            let other = shared.queue_search("owl").unwrap();
            shared.dispatch_people(&mut gateway, Instant::now());
            shared.people_found(gateway.sent.len() as i64, Some(vec![]), store, OWNER);
            assert_eq!(shared.search_result(other).unwrap(), ["done"]);
            let again = shared.queue_search("owner").unwrap();
            shared.dispatch_people(&mut gateway, Instant::now());
            let me = Person { user_id: 101, name: "Synthetic Owner".into(), context: None, default_e2ee: false };
            shared.people_found(gateway.sent.len() as i64, Some(vec![me]), store, OWNER);
            assert_eq!(shared.search_result(again).unwrap().len(), 5);
        });
    }

    #[test]
    fn an_answer_to_an_older_search_is_dropped() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let first = shared.queue_search("first").unwrap();
            shared.dispatch_people(&mut gateway, Instant::now());
            let second = shared.queue_search("second").unwrap();
            shared.dispatch_people(&mut gateway, Instant::now());
            shared.people_found(1, Some(vec![person(202, false)]), store, OWNER);
            assert_eq!(shared.search_result(second), None);
            assert_eq!(shared.search_result(first).unwrap(), ["failed"]);
            shared.people_found(2, Some(vec![]), store, OWNER);
            assert_eq!(shared.search_result(second).unwrap(), ["done"]);
            shared.people_found(1, Some(vec![person(202, false)]), store, OWNER);
            assert_eq!(shared.search_result(second).unwrap(), ["done"]);
            // Unanswered searches expire.
            let third = shared.queue_search("third").unwrap();
            let now = Instant::now();
            shared.dispatch_people(&mut gateway, now);
            shared.dispatch_people(&mut gateway, now + MAX_WAIT);
            assert_eq!(shared.search_result(third).unwrap(), ["failed"]);
        });
    }

    #[test]
    fn results_name_the_saved_chat() {
        fixture(|store, shared| {
            let meta = |id: &str, kind, encrypted| ThreadMeta {
                thread_id: id.into(),
                name: None,
                kind,
                encrypted,
                last_activity_ms: 1,
                unread_count: None,
                has_messages: false,
            };
            persist(
                store,
                OWNER,
                &[
                    meta("202", 1, false),
                    meta("203", 2, false),
                    meta("900", 15, true),
                ],
                &[],
                &mut 0,
            )
            .unwrap();
            let add = |contact: &str| ParticipantChange::Add {
                thread_id: "900".into(),
                contact_id: contact.into(),
            };
            store
                .apply_participants(OWNER, &[add(OWNER), add("204")])
                .unwrap();
            let mut gateway = Mock::default();
            let id = searched(
                shared,
                store,
                &mut gateway,
                [202, 203, 204, 205].map(|u| person(u, false)).to_vec(),
            );
            let chats: Vec<_> = shared.search_result(id).unwrap()[1..]
                .chunks(4)
                .map(|row| row[3].clone())
                .collect();
            assert_eq!(chats, ["202", "", "900", ""]);
        });
    }

    #[test]
    fn creating_needs_the_switch_and_a_current_result() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let id = searched(shared, store, &mut gateway, vec![person(202, false)]);
            gateway.sent.clear();
            assert!(shared.queue_create(id, 999).is_none());
            assert!(shared.queue_create(id + 100, 202).is_none());
            shared.set_sending_allowed(false);
            assert!(shared.queue_create(id, 202).is_none());
            shared.set_sending_allowed(true);
            // Switched off after queueing: nothing is sent.
            let create = shared.queue_create(id, 202).unwrap();
            shared.set_sending_allowed(false);
            shared.dispatch_people(&mut gateway, Instant::now());
            assert!(gateway.sent.is_empty());
            assert_eq!(shared.create_state(create), "failed");
            shared.set_sending_allowed(true);
            assert_eq!(shared.create_state(create + 1), "absent");
        });
    }

    #[test]
    fn a_chat_is_requested_once_and_ends_in_a_clear_state() {
        for (outcome, state) in [
            (ChatOutcome::Confirmed, "done"),
            (ChatOutcome::Answered, "unknown"),
            (ChatOutcome::Unanswered, "unknown"),
            (ChatOutcome::Rejected, "failed"),
        ] {
            fixture(|store, shared| {
                let mut gateway = Mock::default();
                let id = searched(shared, store, &mut gateway, vec![person(202, false)]);
                gateway.sent.clear();
                let create = shared.queue_create(id, 202).unwrap();
                assert!(shared.queue_create(id, 202).is_none());
                shared.dispatch_people(&mut gateway, Instant::now());
                shared.dispatch_people(&mut gateway, Instant::now());
                assert_eq!(shared.create_state(create), "sent");
                shared.chat_answered(99, outcome, &[]);
                assert_eq!(shared.create_state(create), "sent");
                shared.chat_answered(1, outcome, &[]);
                shared.dispatch_people(&mut gateway, Instant::now());
                assert_eq!(shared.create_state(create), state);
                assert_eq!(gateway.sent, [("create", "202".to_owned())]);
                // Only an explicit refusal allows another request by hand.
                let again = shared.queue_create(id, 202).unwrap();
                shared.dispatch_people(&mut gateway, Instant::now());
                let repeated = outcome == ChatOutcome::Rejected;
                assert_eq!(gateway.sent.len(), 1 + usize::from(repeated), "{state}");
                assert_eq!(
                    shared.create_state(again),
                    if repeated { "sent" } else { "unknown" }
                );
            });
        }
    }

    #[test]
    fn an_encrypted_chat_takes_two_requests_and_rechecks_the_switch() {
        for (allowed, state, sent) in [(true, "done", 2), (false, "unknown", 1)] {
            fixture(|store, shared| {
                let mut gateway = Mock::default();
                let id = searched(shared, store, &mut gateway, vec![person(202, true)]);
                gateway.sent.clear();
                let create = shared.queue_create(id, 202).unwrap();
                shared.dispatch_people(&mut gateway, Instant::now());
                shared.chat_answered(1, ChatOutcome::Answered, &[]);
                assert_eq!(shared.create_state(create), "sent");
                shared.set_sending_allowed(allowed);
                shared.dispatch_people(&mut gateway, Instant::now());
                if allowed {
                    assert_eq!(gateway.sent[1], ("encrypted", "202".to_owned()));
                    shared.chat_answered(2, ChatOutcome::Confirmed, &[77]);
                    assert!(shared.status_json().contains("follow-up task 77"));
                }
                shared.dispatch_people(&mut gateway, Instant::now());
                assert_eq!(shared.create_state(create), state);
                assert_eq!(gateway.sent.len(), sent);
            });
        }
    }

    #[test]
    fn a_lost_session_retires_waiting_commands() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let id = searched(shared, store, &mut gateway, vec![person(202, false)]);
            gateway.sent.clear();
            let create = shared.queue_create(id, 202).unwrap();
            shared.finish_people();
            assert_eq!(shared.create_state(create), "failed");
            let create = shared.queue_create(id, 202).unwrap();
            shared.dispatch_people(&mut gateway, Instant::now());
            let search = shared.queue_search("synthetic").unwrap();
            shared.finish_people();
            assert_eq!(shared.create_state(create), "unknown");
            assert_eq!(shared.search_result(search).unwrap(), ["failed"]);
            shared.dispatch_people(&mut gateway, Instant::now());
            assert_eq!(gateway.sent.len(), 1);
        });
    }

    #[test]
    fn a_request_that_expires_or_cannot_leave_ends() {
        fixture(|store, shared| {
            let mut gateway = Mock::default();
            let id = searched(shared, store, &mut gateway, vec![person(202, false)]);
            gateway.refuse = true;
            let create = shared.queue_create(id, 202).unwrap();
            shared.dispatch_people(&mut gateway, Instant::now());
            assert_eq!(shared.create_state(create), "failed");
            gateway.refuse = false;
            let create = shared.queue_create(id, 202).unwrap();
            let now = Instant::now();
            shared.dispatch_people(&mut gateway, now);
            shared.dispatch_people(&mut gateway, now + MAX_WAIT);
            assert_eq!(shared.create_state(create), "unknown");
        });
    }
}

/// Messenger's people search leaves the account out. As in Messenger, the account can still
/// message itself: it is offered first, as "You", when every typed word starts a word of its
/// saved name.
fn yourself(store: &InboxStore, account: &str, query: Option<&str>, found: &[Person]) -> Option<Person> {
    let own: i64 = account.parse().ok().filter(|id| *id > 0)?;
    if found.iter().any(|p| p.user_id == own) {
        return None;
    }
    let name = store.contact_name(account).ok().flatten().filter(|n| !n.trim().is_empty())?;
    let words: Vec<String> = query?.split_whitespace().map(str::to_lowercase).collect();
    let names: Vec<String> = name.split_whitespace().map(str::to_lowercase).collect();
    let fits = !words.is_empty() && words.iter().all(|w| names.iter().any(|n| n.starts_with(w.as_str())));
    fits.then(|| Person { user_id: own, name, context: Some("You".into()), default_e2ee: false })
}
