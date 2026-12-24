//! Joining a group by its invite link on the running session.
//!
//! **Unverified on a live account.** Java queues the command on a tap; only the
//! socket thread sends it.
//!
//! - Joining has a server effect: the members see it. It needs "Allow sending"
//!   and a live session when queued and again before it leaves.
//! - One command at a time. It leaves at most once and is never retried. It ends
//!   `done` with the chat, `failed`, or `unknown` when it may have happened.
//! - `done` only once the chat is saved here: the one group the answer names, or
//!   after an answer, the chat that lists the account and has this link, or one
//!   the account was just added to.
//! - The link's hash lets anyone join. It stays in memory and is never logged.

use super::*;
use messenger_core::sqlite::inbox::InboxReader;
use messenger_protocol::{
    connector::ChatOutcome,
    gateway::join::{invite_hash, valid_link_hash},
};
use std::path::Path;

const MAX_WAIT: Duration = Duration::from_secs(30);
/// How long to wait for the chat's rows after the server answered.
const ROW_WAIT: Duration = Duration::from_secs(10);
/// The stored kind of a group without end-to-end encryption.
const GROUP: i64 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Queued,
    Sent(Instant),
    Done(i64),
    Failed,
    Unknown,
}

impl Stage {
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Sent(_))
    }
}

struct Command {
    id: u64,
    hash: Zeroizing<String>,
    stage: Stage,
    task: Option<i64>,
    answered: bool,
    /// The group the answer named.
    named: Option<i64>,
    /// The chats that listed the account when the request left.
    before: HashSet<String>,
    /// Chats the account has been added to since.
    added: HashSet<i64>,
}

#[derive(Default)]
pub(crate) struct Requests {
    command: Option<Command>,
}

trait JoinGateway {
    fn join(&mut self, hash: &str) -> Option<i64>;
}

impl JoinGateway for Connector {
    fn join(&mut self, hash: &str) -> Option<i64> {
        self.join_group(hash).ok()
    }
}

/// The saved group this link is already known to lead to, if the account is
/// still in it or its members were never listed.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn saved_join(inbox: &Path, account: &str, hash: &str) -> Option<String> {
    if !valid_link_hash(hash) {
        return None;
    }
    let chats = {
        let _writer = inbox_write_lock();
        InboxReader::default().invite_chats(inbox, account).ok()?
    };
    chats
        .into_iter()
        .filter(|(_, link)| invite_hash(link) == Some(hash))
        .map(|(thread, _)| thread)
        .find(|thread| {
            manage::saved_chat(inbox, account, thread)
                .is_some_and(|info| info.kind == GROUP && (info.member || !info.listed))
        })
}

/// The chat the command has led to, when it is saved.
fn joined(command: &Command, store: &InboxStore, account: &str) -> Option<i64> {
    let group = |key: i64| {
        store
            .thread_meta(&key.to_string())
            .is_ok_and(|meta| meta.is_some_and(|meta| meta.kind == GROUP))
    };
    if let Some(key) = command.named.filter(|key| group(*key)) {
        return Some(key);
    }
    // Without an answer, a row that was there all along would say nothing.
    if !command.answered {
        return None;
    }
    let listed = store.listed_chats(account).ok()?;
    let linked = store.invite_chats().ok()?.into_iter().find_map(|(thread, link)| {
        (invite_hash(&link) == Some(command.hash.as_str()) && listed.contains(&thread))
            .then(|| thread.parse().ok())
            .flatten()
    });
    if let Some(key) = linked.filter(|key| group(*key)) {
        return Some(key);
    }
    let mut added = command.added.iter().copied().filter(|key| group(*key));
    // Two new groups at once: which one the link led to cannot be told.
    let first = added.next()?;
    added.next().is_none().then_some(first)
}

impl Shared {
    /// Queue joining the group of a link's hash. `None` when nothing was queued.
    pub(crate) fn queue_join(&self, hash: &str) -> Option<u64> {
        if !valid_link_hash(hash) || !self.sending_allowed() || !self.live() {
            return None;
        }
        let mut requests = lock(&self.join);
        if requests.command.as_ref().is_some_and(|c| c.stage.active()) {
            return None;
        }
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        requests.command = Some(Command {
            id,
            hash: Zeroizing::new(hash.to_owned()),
            stage: Stage::Queued,
            task: None,
            answered: false,
            named: None,
            before: HashSet::new(),
            added: HashSet::new(),
        });
        Some(id)
    }

    /// `queued`, `sent`, `done:<chat>`, `failed`, `unknown`, or `absent`.
    #[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
    pub(crate) fn join_state(&self, request: u64) -> String {
        let requests = lock(&self.join);
        let Some(command) = requests.command.as_ref().filter(|c| c.id == request) else {
            return "absent".into();
        };
        match command.stage {
            Stage::Queued => "queued".into(),
            Stage::Sent(_) => "sent".into(),
            Stage::Done(chat) => format!("done:{chat}"),
            Stage::Failed => "failed".into(),
            Stage::Unknown => "unknown".into(),
        }
    }

    pub(super) fn drain_join(&self, connector: &mut Connector, store: &InboxStore, account: &str) {
        self.dispatch_join(connector, store, account, Instant::now());
    }

    fn dispatch_join(
        &self,
        gateway: &mut impl JoinGateway,
        store: &InboxStore,
        account: &str,
        now: Instant,
    ) {
        let (id, hash) = {
            let mut requests = lock(&self.join);
            let Some(command) = requests.command.as_mut() else {
                return;
            };
            match command.stage {
                Stage::Queued => (command.id, command.hash.clone()),
                Stage::Sent(until) if now >= until => {
                    command.stage = Stage::Unknown;
                    return;
                }
                _ => return,
            }
        };
        // Without the chats of before, a new one could not be told apart.
        let before = (self.sending_allowed() && self.live())
            .then(|| store.listed_chats(account).ok())
            .flatten();
        let task = before.as_ref().and_then(|_| gateway.join(&hash));
        let mut requests = lock(&self.join);
        if let Some(command) = requests.command.as_mut().filter(|c| c.id == id) {
            command.task = task;
            command.before = before.unwrap_or_default();
            command.stage = match task {
                Some(_) => Stage::Sent(now + MAX_WAIT),
                None => Stage::Failed,
            };
        }
    }

    /// Call after the rows were saved, so `done` implies the inbox shows the chat.
    pub(super) fn observe_join(&self, store: &InboxStore, account: &str, records: &[Record]) {
        let mut requests = lock(&self.join);
        let Some(command) = requests.command.as_mut() else {
            return;
        };
        if !matches!(command.stage, Stage::Sent(_)) {
            return;
        }
        for record in records {
            if let Record::ParticipantAdded(row) = record
                && row.contact_id.to_string() == account
                && !command.before.contains(&row.thread_key.to_string())
            {
                command.added.insert(row.thread_key);
            }
        }
        if let Some(chat) = joined(command, store, account) {
            command.stage = Stage::Done(chat);
        }
    }

    /// The task's answer, after its rows were saved.
    pub(super) fn join_answered(
        &self,
        task: i64,
        outcome: ChatOutcome,
        named: Option<i64>,
        store: &InboxStore,
        account: &str,
        now: Instant,
    ) {
        let mut requests = lock(&self.join);
        let Some(command) = requests.command.as_mut().filter(|c| c.task == Some(task)) else {
            return;
        };
        let Stage::Sent(until) = command.stage else {
            return;
        };
        command.stage = match outcome {
            ChatOutcome::Rejected => Stage::Failed,
            ChatOutcome::Unanswered => Stage::Unknown,
            ChatOutcome::Confirmed | ChatOutcome::Answered | ChatOutcome::Dequeued => {
                command.answered = true;
                command.named = named;
                joined(command, store, account)
                    .map_or(Stage::Sent(until.min(now + ROW_WAIT)), Stage::Done)
            }
        };
    }

    /// The session ended: what never left failed, what left is unknown.
    pub(super) fn finish_join(&self) {
        if let Some(command) = lock(&self.join).command.as_mut() {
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
        objects::{JClass, JString},
        sys::{jlong, jstring},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        path::Path,
        ptr,
    };

    /// Longest hash and path accepted from Java, in bytes.
    const MAX_HASH_BYTES: i32 = 64;
    const MAX_PATH_BYTES: i32 = 4_096;

    /// Returns a request number, or 0 when nothing was queued.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeJoin_joinNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        hash: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let hash = read_text(&mut env, &hash, MAX_HASH_BYTES).ok()?;
            shared.queue_join(&hash)
        }))
        .ok()
        .flatten()
        .map_or(0, |id| id as jlong)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeJoin_stateNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        request: jlong,
    ) -> jstring {
        let state = catch_unwind(|| {
            super::super::session(handle as u64).map(|s| s.join_state(request as u64))
        })
        .ok()
        .flatten()
        .unwrap_or_else(|| "absent".into());
        env.new_string(state).map(|s| s.into_raw()).unwrap_or(ptr::null_mut())
    }

    /// The saved chat the hash leads to, or null. Reads the inbox; call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeJoin_savedNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
        hash: JString<'_>,
    ) -> jstring {
        let found = catch_unwind(AssertUnwindSafe(|| {
            let inbox = read_text(&mut env, &inbox, MAX_PATH_BYTES).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let hash = read_text(&mut env, &hash, MAX_HASH_BYTES).ok()?;
            super::saved_join(Path::new(&inbox), &account, &hash)
        }))
        .ok()
        .flatten();
        found
            .and_then(|chat| env.new_string(chat).ok())
            .map_or(ptr::null_mut(), |chat| chat.into_raw())
    }
}

#[cfg(test)]
mod tests;
