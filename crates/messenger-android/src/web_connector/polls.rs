//! Polls of unencrypted group chats on the running session: keeping the server's rows, voting
//! and creating.
//!
//! **Unverified on a live account.** Java queues one command here; only the socket thread sends
//! it. Questions, options and IDs stay out of the status JSON, logs and `Debug`.
//!
//! - Each command has a server effect. It needs "Allow sending" when queued and again before it
//!   leaves, a plain group the account is in, for a vote a saved poll with those options, and for
//!   an added option a saved poll that has room for it and does not list it.
//! - One command is in flight at a time. It leaves at most once and is never retried. It ends
//!   `done`, `failed` or `unknown`; `unknown` means it may have happened.
//! - Nothing is changed locally on the strength of a request. A vote is `done` only when vote
//!   rows show the account's selection, a new poll only when rows announce one that matches, an
//!   added option only when option rows list it.

use super::*;
use messenger_core::sqlite::inbox::{ChatInfo, InboxReader, MAX_POLL_ROWS, PollChange, PollSelection, PollUpdate};
use messenger_protocol::{
    connector::ChatOutcome,
    gateway::polls::{MAX_POLL_CHOICES, valid_added, valid_poll, valid_selection},
    lightspeed::PollChange as Row,
};

const MAX_WAIT: Duration = Duration::from_secs(45);
/// How long to wait for the server's rows after an answer that says neither success nor failure.
const ANSWERED_WAIT: Duration = Duration::from_secs(10);

#[derive(Clone)]
enum Action {
    /// The whole selection, sorted.
    Vote { poll: i64, selected: Vec<i64> },
    Create { question: Zeroizing<String>, options: Vec<String> },
    /// One option more. The selection sent with it is the one saved when it leaves.
    Add { poll: i64, option: Zeroizing<String> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Queued,
    Sent(Instant),
    Done,
    Failed,
    Unknown,
}

impl Stage {
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Sent(_))
    }

    fn name(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Sent(_) => "sent",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }
}

struct Command {
    id: u64,
    key: i64,
    action: Action,
    stage: Stage,
    task: Option<i64>,
    /// The chat's polls when a new one left, so an older poll cannot confirm it.
    before: HashSet<i64>,
}

#[derive(Default)]
pub(crate) struct Requests {
    command: Option<Command>,
}

trait PollGateway {
    fn create(&mut self, key: i64, question: &str, options: &[String]) -> Option<i64>;
    fn vote(&mut self, key: i64, poll: i64, selected: &[i64]) -> Option<i64>;
    fn add(&mut self, key: i64, poll: i64, selected: &[i64], option: &str) -> Option<i64>;
}

impl PollGateway for Connector {
    fn create(&mut self, key: i64, question: &str, options: &[String]) -> Option<i64> {
        self.create_poll(key, question, options).ok()
    }
    fn vote(&mut self, key: i64, poll: i64, selected: &[i64]) -> Option<i64> {
        self.vote_poll(key, poll, selected).ok()
    }
    fn add(&mut self, key: i64, poll: i64, selected: &[i64], option: &str) -> Option<i64> {
        self.add_poll_option(key, poll, selected, option).ok()
    }
}

/// Only an unencrypted group the account is in, outside requests, spam and hidden chats.
fn permitted(info: &ChatInfo) -> bool {
    !info.encrypted && info.kind == 2 && info.member && info.folder.reachable()
}

/// Whether a poll has room for this option and does not list it.
fn takes(saved: &PollSelection, option: &str) -> bool {
    saved.options.len() < MAX_POLL_CHOICES && !saved.texts.iter().any(|text| text.trim() == option)
}

/// One protocol row as the store keeps it.
fn update(record: &Record) -> Option<PollUpdate> {
    let Record::Poll(row) = record else { return None };
    let change = match &row.change {
        Row::Seen => PollChange::Seen,
        Row::Option { option_id, text, sort_key } => {
            PollChange::Option { option_id: *option_id, text: text.clone(), sort_key: *sort_key }
        }
        Row::Vote { option_id, voter_id, removed } => {
            PollChange::Vote { option_id: *option_id, voter_id: voter_id.to_string(), removed: *removed }
        }
        Row::Card { question, options, declared } => {
            PollChange::Card { question: question.clone(), options: options.clone(), declared: *declared }
        }
    };
    Some(PollUpdate {
        poll_id: row.poll_id,
        thread_id: row.thread_key.map(|key| key.to_string()),
        message_id: row.message_id.clone(),
        creation: row.creation,
        at_ms: row.timestamp_ms.max(0) as u64,
        change,
    })
}

/// Keep the poll rows of one batch. Call after its event lines are saved.
pub(super) fn persist(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let updates: Vec<PollUpdate> = records.iter().filter_map(update).collect();
    if updates.is_empty() {
        return Ok(0);
    }
    let _writer = inbox_write_lock();
    let mut changed = 0;
    for chunk in updates.chunks(MAX_POLL_ROWS) {
        changed += store.store_polls(account, chunk).map_err(|e| ("polls", e.code()))?;
    }
    Ok(changed)
}

impl Shared {
    /// Queue the account's whole selection on a saved poll. `None` when nothing was queued.
    /// Reads the inbox; off the main thread.
    pub(crate) fn queue_vote(&self, thread: &str, poll: i64, mut selected: Vec<i64>) -> Option<u64> {
        selected.sort_unstable();
        if poll <= 0 || !valid_selection(&selected) {
            return None;
        }
        let (key, path, account) = self.poll_chat(thread)?;
        let saved = {
            let _writer = inbox_write_lock();
            InboxReader::default().poll_selection(path, account, thread, poll).ok()??
        };
        if saved.mine == selected || !selected.iter().all(|id| saved.options.contains(id)) {
            return None;
        }
        self.queue_poll_command(key, Action::Vote { poll, selected })
    }

    /// Queue a new poll. Question and options are trimmed here. Reads the inbox.
    pub(crate) fn queue_poll(&self, thread: &str, question: &str, options: &[String]) -> Option<u64> {
        let question = Zeroizing::new(question.trim().to_owned());
        let options: Vec<String> = options.iter().map(|o| o.trim().to_owned()).collect();
        if !valid_poll(&question, &options) {
            return None;
        }
        let (key, _, _) = self.poll_chat(thread)?;
        self.queue_poll_command(key, Action::Create { question, options })
    }

    /// Queue one more option for a saved poll, trimmed here. `None` when nothing was queued.
    /// Reads the inbox; off the main thread.
    pub(crate) fn queue_poll_option(&self, thread: &str, poll: i64, option: &str) -> Option<u64> {
        let option = [option.trim().to_owned()];
        if poll <= 0 || !valid_added(&option) {
            return None;
        }
        let (key, path, account) = self.poll_chat(thread)?;
        let saved = {
            let _writer = inbox_write_lock();
            InboxReader::default().poll_selection(path, account, thread, poll).ok()??
        };
        let [option] = option;
        if !takes(&saved, &option) {
            return None;
        }
        self.queue_poll_command(key, Action::Add { poll, option: Zeroizing::new(option) })
    }

    /// The checks the commands share at queue time.
    fn poll_chat(&self, thread: &str) -> Option<(i64, &std::path::Path, &str)> {
        if !self.sending_allowed() || !self.live() {
            return None;
        }
        let key = plain::key(thread)?;
        let (path, account) = self.inbox.get()?;
        let info = manage::saved_chat(path, account, thread)?;
        if !permitted(&info) || send_kind(path, account, thread) != SEND_PLAIN {
            return None;
        }
        Some((key, path, account))
    }

    fn queue_poll_command(&self, key: i64, action: Action) -> Option<u64> {
        let mut requests = lock(&self.polls);
        if requests.command.as_ref().is_some_and(|c| c.stage.active()) {
            return None;
        }
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        requests.command = Some(Command {
            id,
            key,
            action,
            stage: Stage::Queued,
            task: None,
            before: HashSet::new(),
        });
        self.waker.wake();
        Some(id)
    }

    /// `queued`, `sent`, `done`, `failed`, `unknown`, or `absent`.
    #[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
    pub(crate) fn poll_state(&self, request: u64) -> &'static str {
        lock(&self.polls)
            .command
            .as_ref()
            .filter(|c| c.id == request)
            .map_or("absent", |c| c.stage.name())
    }

    pub(super) fn drain_polls(&self, connector: &mut Connector, store: &InboxStore, account: &str) {
        let allows = |connector: &Connector, key| connector.allows_plain(key);
        self.dispatch_polls(connector, allows, store, account, Instant::now());
    }

    fn dispatch_polls<G: PollGateway>(
        &self,
        gateway: &mut G,
        allows_plain: impl Fn(&G, i64) -> bool,
        store: &InboxStore,
        account: &str,
        now: Instant,
    ) {
        // Take the work, then check and send without holding the lock Java reads through.
        let (id, key, action) = {
            let mut requests = lock(&self.polls);
            let Some(command) = requests.command.as_mut() else {
                return;
            };
            match command.stage {
                Stage::Queued => (command.id, command.key, command.action.clone()),
                Stage::Sent(until) if now >= until => {
                    command.stage = Stage::Unknown;
                    return;
                }
                _ => return,
            }
        };
        let thread = key.to_string();
        let allowed = self.sending_allowed()
            && self.live()
            && allows_plain(gateway, key)
            && plain::open_plain_thread(store, account, &thread)
            && store.chat_info(account, &thread).ok().flatten().is_some_and(|info| permitted(&info));
        let mut before = HashSet::new();
        let mut already = false;
        let task = match &action {
            _ if !allowed => None,
            Action::Vote { poll, selected } => match store.poll_selection(account, &thread, *poll) {
                Ok(Some(saved)) if saved.mine == *selected => {
                    already = true;
                    None
                }
                Ok(Some(saved)) if selected.iter().all(|id| saved.options.contains(id)) => {
                    gateway.vote(key, *poll, selected)
                }
                _ => None,
            },
            Action::Add { poll, option } => match store.poll_selection(account, &thread, *poll) {
                Ok(Some(saved)) if takes(&saved, option) => gateway.add(key, *poll, &saved.mine, option),
                _ => None,
            },
            // Without the list of older polls a new one could not be told apart.
            Action::Create { question, options } => store.poll_ids(&thread).ok().and_then(|known| {
                before = known;
                gateway.create(key, question, options)
            }),
        };
        let mut requests = lock(&self.polls);
        if let Some(command) = requests.command.as_mut().filter(|c| c.id == id) {
            command.task = task;
            command.before = before;
            command.stage = match task {
                Some(_) => Stage::Sent(now + MAX_WAIT),
                // The vote rows already show it, so there is nothing to send.
                None if already => Stage::Done,
                None => Stage::Failed,
            };
        }
    }

    /// Call after the rows were saved, so `done` implies the inbox shows them.
    pub(super) fn observe_polls(&self, store: &InboxStore, account: &str, records: &[Record]) {
        let mut requests = lock(&self.polls);
        let Some(command) = requests.command.as_mut() else {
            return;
        };
        if !matches!(command.stage, Stage::Sent(_)) {
            return;
        }
        let thread = command.key.to_string();
        let done = match &command.action {
            Action::Vote { poll, selected } => {
                records.iter().any(|record| {
                    matches!(record, Record::Poll(row) if row.poll_id == *poll
                        && matches!(row.change, Row::Vote { voter_id, .. } if voter_id.to_string() == account))
                }) && store
                    .poll_selection(account, &thread, *poll)
                    .is_ok_and(|saved| saved.is_some_and(|saved| saved.mine == *selected))
            }
            Action::Add { poll, option } => {
                records.iter().any(|record| {
                    matches!(record, Record::Poll(row) if row.poll_id == *poll
                        && !matches!(row.change, Row::Vote { .. }))
                }) && store
                    .poll_selection(account, &thread, *poll)
                    .is_ok_and(|saved| {
                        saved.is_some_and(|saved| saved.texts.iter().any(|text| text.trim() == **option))
                    })
            }
            Action::Create { question, options } => {
                records.iter().any(|record| matches!(record, Record::Poll(_)))
                    && store
                        .poll_created(&thread, &command.before, question, options)
                        .unwrap_or(false)
            }
        };
        if done {
            command.stage = Stage::Done;
        }
    }

    /// The task's answer. Success alone does not end a command: only the rows do.
    pub(super) fn poll_answered(&self, task: i64, outcome: ChatOutcome, now: Instant) {
        let mut requests = lock(&self.polls);
        let Some(command) = requests.command.as_mut().filter(|c| c.task == Some(task)) else {
            return;
        };
        let Stage::Sent(until) = command.stage else {
            return;
        };
        command.stage = match outcome {
            ChatOutcome::Confirmed | ChatOutcome::Answered | ChatOutcome::Dequeued => Stage::Sent(until.min(now + ANSWERED_WAIT)),
            ChatOutcome::Rejected => Stage::Failed,
            ChatOutcome::Unanswered => Stage::Unknown,
        };
    }

    /// The session ended: what never left failed, what left is unknown.
    pub(super) fn finish_polls(&self) {
        if let Some(command) = lock(&self.polls).command.as_mut() {
            command.stage = match command.stage {
                Stage::Queued => Stage::Failed,
                Stage::Sent(_) => Stage::Unknown,
                stage => stage,
            };
        }
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use crate::inbox_jni::{identifier, read_text};
    use jni::{
        JNIEnv,
        objects::{JClass, JLongArray, JObjectArray, JString},
        sys::{jlong, jstring},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        ptr,
    };

    /// Longest text accepted from Java, in bytes.
    const MAX_TEXT: i32 = 1_024;

    /// Returns a request number, or 0 when nothing was queued. Reads the inbox; call off the
    /// main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePolls_voteNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        poll: jlong,
        selected: JLongArray<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = identifier(&mut env, &thread).ok()?;
            let count = env.get_array_length(&selected).ok()?;
            if !(0..=messenger_protocol::gateway::polls::MAX_SELECTED as i32).contains(&count) {
                return None;
            }
            let mut ids = vec![0; count as usize];
            env.get_long_array_region(&selected, 0, &mut ids).ok()?;
            shared.queue_vote(&thread, poll, ids)
        }))
        .ok()
        .flatten()
        .map_or(0, |id| id as jlong)
    }

    /// Like `voteNative`, for a new poll.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePolls_createNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        question: JString<'_>,
        options: JObjectArray<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = identifier(&mut env, &thread).ok()?;
            let question = read_text(&mut env, &question, MAX_TEXT).ok()?;
            let count = env.get_array_length(&options).ok()?;
            if !(0..=messenger_protocol::gateway::polls::MAX_POLL_CHOICES as i32).contains(&count) {
                return None;
            }
            let mut texts = Vec::with_capacity(count as usize);
            for index in 0..count {
                let item = JString::from(env.get_object_array_element(&options, index).ok()?);
                texts.push(read_text(&mut env, &item, MAX_TEXT).ok()?);
                env.delete_local_ref(item).ok()?;
            }
            shared.queue_poll(&thread, &question, &texts)
        }))
        .ok()
        .flatten()
        .map_or(0, |id| id as jlong)
    }

    /// Like `voteNative`, for one more option.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePolls_addOptionNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        poll: jlong,
        option: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let thread = identifier(&mut env, &thread).ok()?;
            let option = read_text(&mut env, &option, MAX_TEXT).ok()?;
            shared.queue_poll_option(&thread, poll, &option)
        }))
        .ok()
        .flatten()
        .map_or(0, |id| id as jlong)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativePolls_stateNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        request: jlong,
    ) -> jstring {
        let state = catch_unwind(|| {
            super::super::session(handle as u64).map(|s| s.poll_state(request as u64))
        })
        .ok()
        .flatten()
        .unwrap_or("absent");
        env.new_string(state).map(|s| s.into_raw()).unwrap_or(ptr::null_mut())
    }
}

#[cfg(test)]
mod tests;
