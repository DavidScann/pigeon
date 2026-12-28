//! Task batches: the payload of a type-3 LightSpeed request.
//!
//! Facts taken from the protocol reference (see `docs/web-session-connector.md`):
//!
//! - A batch is `{"epoch_id", "data_trace_id"?, "tasks", "version_id"}`.
//!   `epoch_id` is a number from the time-ordered generator, `version_id` is
//!   the bootstrap LightSpeed version as a decimal string, and
//!   `data_trace_id` is left out unless set.
//! - Each task is `{"failure_count": null, "label", "payload", "queue_name",
//!   "task_id"}`. The label is a decimal string, the payload is the task's own
//!   JSON serialised into a string, and `task_id` is a number.
//! - Labels and queues used here: send message `46` on the thread-key queue,
//!   mark read `21` on the thread-key queue, fetch threads `145` on `trq`, and
//!   fetch messages `228` on `mrq.<thread key>`.
//! - A plain text send sets `source` 65537 (in-thread inbox; 65546 when
//!   answering a message request), `send_type` 1 (text), `initiating_source`
//!   1 (Facebook inbox), `sync_group` 1, the link flags 0 and `multitab_env`
//!   0. `otid` is written as a decimal string. Reply, mention, attachment and
//!   sticker fields are left out. A message with "@Name" spans adds
//!   `mention_data` (see [`crate::mention`]); without one the bytes do not change. Media uses type 3 and numeric attachment
//!   IDs. Reaction task 29 uses a JSON-encoded queue per message. These
//!   shapes come from the public protocol reference, pending live checks.
//! - The initial thread fetch asks for parent thread key -1 at reference
//!   timestamp 9999999999999, once for sync group 1 with the mailbox cursor
//!   (an empty string when there is none) and once for sync group 95 with a
//!   null cursor.
//!
//! Field order follows the reference so output is byte-for-byte stable.

use super::{
    json::{JsonObject, push_string},
    request::RequestError,
};
use crate::mention::{self, Mention};
use std::fmt;

pub const LABEL_SEND_MESSAGE: &str = "46";
pub const LABEL_REACTION: &str = "29";
const MAX_ATTACHMENTS: usize = 32;
const MAX_MESSAGE_ID: usize = 512;
const MAX_REACTION_BYTES: usize = 64;
pub const LABEL_MARK_THREAD_READ: &str = "21";
pub const LABEL_FETCH_THREADS: &str = "145";
pub const LABEL_FETCH_MESSAGES: &str = "228";
/// Reference timestamp meaning "newest first, from the top".
pub const NEWEST_ACTIVITY_TIMESTAMP: i64 = 9_999_999_999_999;
/// Local caps, not protocol limits.
pub const MAX_TASKS: usize = 32;
pub const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_TOKEN_BYTES: usize = 64 * 1024;

/// One LightSpeed task: a label, a queue and a JSON payload.
pub trait Task {
    fn label(&self) -> &'static str;
    fn queue_name(&self) -> String;
    fn payload(&self) -> Result<String, RequestError>;
}

struct QueuedTask {
    label: &'static str,
    queue_name: String,
    payload: String,
    task_id: i64,
}

/// Tasks to send together in one request. Holds message text, so `Debug`
/// shows only labels.
#[derive(Default)]
pub struct TaskBatch {
    tasks: Vec<QueuedTask>,
}

impl fmt::Debug for TaskBatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let labels: Vec<_> = self.tasks.iter().map(|task| task.label).collect();
        f.debug_struct("TaskBatch")
            .field("labels", &labels)
            .finish()
    }
}

impl TaskBatch {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// Add a task. `task_id` comes from [`super::ids::TaskIdAllocator`].
    pub fn push(&mut self, task: &dyn Task, task_id: i64) -> Result<(), RequestError> {
        if self.tasks.len() >= MAX_TASKS {
            return Err(RequestError::TooManyTasks);
        }
        if task_id < 0 {
            return Err(RequestError::InvalidField("task_id"));
        }
        let payload = task.payload()?;
        self.tasks.push(QueuedTask {
            label: task.label(),
            queue_name: task.queue_name(),
            payload,
            task_id,
        });
        Ok(())
    }

    /// Serialise the batch as the inner payload of a type-3 request.
    pub fn encode(
        &self,
        epoch_id: i64,
        version_id: i64,
        data_trace_id: Option<&str>,
    ) -> Result<String, RequestError> {
        if self.tasks.is_empty() {
            return Err(RequestError::EmptyBatch);
        }
        if epoch_id <= 0 {
            return Err(RequestError::InvalidField("epoch_id"));
        }
        if version_id <= 0 {
            return Err(RequestError::InvalidField("version_id"));
        }
        let mut tasks = String::from("[");
        for (index, task) in self.tasks.iter().enumerate() {
            if index > 0 {
                tasks.push(',');
            }
            let entry = JsonObject::new()
                .null("failure_count")
                .string("label", task.label)
                .string("payload", &task.payload)
                .string("queue_name", &task.queue_name)
                .int("task_id", task.task_id)
                .finish();
            tasks.push_str(&entry);
        }
        tasks.push(']');
        let mut batch = JsonObject::new().int("epoch_id", epoch_id);
        match data_trace_id {
            Some("") => return Err(RequestError::InvalidField("data_trace_id")),
            Some(trace) => batch = batch.string("data_trace_id", trace),
            None => {}
        }
        Ok(batch
            .raw("tasks", &tasks)
            .string("version_id", &version_id.to_string())
            .finish())
    }
}

/// Where a send was started from (`source`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageSource {
    /// 65537, an ordinary open thread.
    InboxInThread,
    /// 65546, replying from the message-request inbox, which accepts it.
    InboxPendingRequests,
}

impl MessageSource {
    pub fn code(self) -> i64 {
        match self {
            Self::InboxInThread => 65537,
            Self::InboxPendingRequests => 65546,
        }
    }
}

/// Whether a message of ours whose text holds a web link asks the server to build its card
/// (`text_has_links`). Turn off to send every message as before. Unverified live.
pub const SEND_LINK_PREVIEWS: bool = true;
/// The largest of the three sizes a held quick reaction is sent with.
pub const MAX_HOT_EMOJI_SIZE: u8 = 3;
const MAX_HOT_EMOJI_BYTES: usize = 64;

/// A word that is a web address: `http://`, `https://` or `www.` with a host that has a dot.
fn holds_link(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        let word = word.trim_start_matches(['(', '<', '[', '"', '\'']);
        let lower = word.to_ascii_lowercase();
        let (address, dots) = if lower.starts_with("http://") || lower.starts_with("https://") {
            (word.to_owned(), 1)
        } else if lower.starts_with("www.") {
            (format!("https://{word}"), 2)
        } else {
            return false;
        };
        crate::link_card::address(&address)
            .is_some_and(|found| found.host.split('.').filter(|part| !part.is_empty()).count() > dots)
    })
}

/// Send text or uploaded media (label 46).
#[derive(Clone, PartialEq, Eq)]
pub struct SendTextMessage {
    pub thread_key: i64,
    /// Offline threading ID from [`super::ids::TimeIdGenerator`]. The server
    /// echoes it when it replaces the optimistic message.
    pub otid: i64,
    pub text: String,
    pub source: MessageSource,
    pub sync_group: i64,
    pub skip_url_preview_gen: bool,
    pub text_has_links: bool,
    /// Numeric IDs from a completed upload. Empty for ordinary text.
    attachments: Vec<i64>,
    sticker: Option<i64>,
    reply_to: Option<String>,
    /// 1 to [`MAX_HOT_EMOJI_SIZE`] for a quick reaction held to send it larger.
    hot_emoji_size: Option<u8>,
    /// "@Name" spans of `text`. Empty for every message without a mention.
    mentions: Vec<Mention>,
    /// The message to pass on. The server copies its text or files, so nothing else goes along.
    forwarding: Option<String>,
}

impl SendTextMessage {
    pub fn new(thread_key: i64, otid: i64, text: impl Into<String>) -> Self {
        let text = text.into();
        let text_has_links = SEND_LINK_PREVIEWS && holds_link(&text);
        Self {
            thread_key,
            otid,
            text,
            source: MessageSource::InboxInThread,
            sync_group: 1,
            skip_url_preview_gen: false,
            text_has_links,
            hot_emoji_size: None,
            attachments: Vec::new(),
            sticker: None,
            reply_to: None,
            mentions: Vec::new(),
            forwarding: None,
        }
    }

    /// Passes on a saved message of another plain chat, which its readers see as forwarded.
    pub fn forwarding(thread_key: i64, otid: i64, message_id: &str) -> Self {
        Self { forwarding: Some(message_id.to_owned()), ..Self::new(thread_key, otid, "") }
    }

    /// The text is one emoji, sent `size` times larger. Nothing else may go with it.
    pub fn large(mut self, size: u8) -> Self {
        self.hot_emoji_size = Some(size);
        self
    }

    /// Spans that must fit the text exactly (see [`crate::mention::fits`]).
    pub fn mentioning(mut self, mentions: &[Mention]) -> Self {
        self.mentions = mentions.to_vec();
        self
    }

    pub fn with_attachments(mut self, fbids: Vec<i64>) -> Self {
        self.attachments = fbids;
        self
    }

    /// A catalog sticker uses its original ID and never carries uploaded file bytes.
    pub fn with_sticker(mut self, sticker: i64) -> Self {
        self.sticker = Some(sticker);
        self
    }

    pub fn replying_to(mut self, message_id: &str) -> Self {
        self.reply_to = Some(message_id.to_owned());
        self
    }
}

impl fmt::Debug for SendTextMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendTextMessage")
            .field("source", &self.source)
            .field("text_bytes", &self.text.len())
            .field("attachments", &self.attachments.len())
            .field("ids", &"[REDACTED]")
            .finish()
    }
}

pub(super) fn check_message_id(id: &str) -> Result<(), RequestError> {
    if id.trim().is_empty() || id.len() > MAX_MESSAGE_ID || id.chars().any(char::is_control) {
        return Err(RequestError::InvalidField("message_id"));
    }
    Ok(())
}

impl Task for SendTextMessage {
    fn label(&self) -> &'static str {
        LABEL_SEND_MESSAGE
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread_key(self.thread_key)?;
        check_sync_group(self.sync_group)?;
        if self.otid <= 0 {
            return Err(RequestError::InvalidOtid);
        }
        let empty = self.text.is_empty() && self.attachments.is_empty() && self.sticker.is_none();
        if let Some(id) = &self.forwarding {
            check_message_id(id)?;
            if !empty || self.reply_to.is_some() || !self.mentions.is_empty() || self.hot_emoji_size.is_some() {
                return Err(RequestError::InvalidField("forwarded_msg_id"));
            }
        } else if empty {
            return Err(RequestError::EmptyText);
        }
        if self.text.len() > MAX_TEXT_BYTES {
            return Err(RequestError::TextTooLarge);
        }
        if self.hot_emoji_size.is_some_and(|size| {
            !(1..=MAX_HOT_EMOJI_SIZE).contains(&size)
                || self.text.is_empty()
                || self.text.len() > MAX_HOT_EMOJI_BYTES
                || !self.attachments.is_empty()
                || self.sticker.is_some()
                || self.reply_to.is_some()
                || !self.mentions.is_empty()
        }) {
            return Err(RequestError::InvalidField("hot_emoji_size"));
        }
        if self.attachments.len() > MAX_ATTACHMENTS || self.attachments.iter().any(|id| *id <= 0) {
            return Err(RequestError::InvalidField("attachment_fbids"));
        }
        let mut obj = JsonObject::new()
            .int("thread_id", self.thread_key)
            .string("otid", &self.otid.to_string())
            .int("source", self.source.code());
        if let Some(sticker) = self.sticker {
            if sticker <= 0 || !self.text.is_empty() || !self.attachments.is_empty() {
                return Err(RequestError::InvalidField("sticker_id"));
            }
            obj = obj.int("send_type", 2);
        } else if let Some(id) = &self.forwarding {
            obj = obj
                .int("send_type", 5)
                .string("forwarded_msg_id", id)
                .raw("strip_forwarded_msg_caption", "false");
        } else if self.attachments.is_empty() {
            obj = obj.int("send_type", 1);
        } else {
            let ids = serde_json::to_string(&self.attachments)
                .map_err(|_| RequestError::InvalidField("attachment_fbids"))?;
            obj = obj.int("send_type", 3).raw("attachment_fbids", &ids);
        }
        obj = obj.int("sync_group", self.sync_group);
        if let Some(id) = &self.reply_to {
            check_message_id(id)?;
            let reply = JsonObject::new()
                .string("reply_source_id", id)
                .int("reply_source_type", 1)
                .int("reply_type", 0)
                .finish();
            obj = obj.raw("reply_metadata", &reply);
        }
        if !self.mentions.is_empty() {
            if self.sticker.is_some() || !self.attachments.is_empty() || !mention::fits(&self.text, &self.mentions) {
                return Err(RequestError::InvalidField("mention_data"));
            }
            let [ids, offsets, lengths, types] = mention::to_lists(&self.mentions);
            let data = JsonObject::new()
                .string("mention_ids", &ids)
                .string("mention_offsets", &offsets)
                .string("mention_lengths", &lengths)
                .string("mention_types", &types)
                .finish();
            obj = obj.raw("mention_data", &data);
        }
        if !self.text.is_empty() {
            obj = obj.string("text", &self.text);
        }
        if let Some(size) = self.hot_emoji_size {
            obj = obj.int("hot_emoji_size", i64::from(size));
        }
        if let Some(sticker) = self.sticker {
            obj = obj.int("sticker_id", sticker);
        }
        Ok(obj
            .int("initiating_source", 1)
            .int("skip_url_preview_gen", i64::from(self.skip_url_preview_gen))
            .int("text_has_links", i64::from(self.text_has_links))
            .int("multitab_env", 0)
            .finish())
    }
}

/// An empty reaction removes this actor's current reaction on the target.
pub struct SendReaction<'a> {
    pub thread_key: i64,
    pub timestamp_ms: i64,
    pub message_id: &'a str,
    pub actor_id: i64,
    pub reaction: &'a str,
}

impl fmt::Debug for SendReaction<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SendReaction").finish_non_exhaustive()
    }
}

impl Task for SendReaction<'_> {
    fn label(&self) -> &'static str {
        LABEL_REACTION
    }

    fn queue_name(&self) -> String {
        let mut name = String::from(r#"["reaction","#);
        push_string(&mut name, self.message_id);
        name.push(']');
        name
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.thread_key <= 0 {
            return Err(RequestError::InvalidThreadKey);
        }
        check_message_id(self.message_id)?;
        if self.actor_id <= 0 {
            return Err(RequestError::InvalidField("actor_id"));
        }
        if self.timestamp_ms <= 0 {
            return Err(RequestError::InvalidField("timestamp_ms"));
        }
        if self.reaction.len() > MAX_REACTION_BYTES || self.reaction.chars().any(char::is_control) {
            return Err(RequestError::InvalidField("reaction"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("timestamp_ms", self.timestamp_ms)
            .string("message_id", self.message_id)
            .int("actor_id", self.actor_id)
            .string("reaction", self.reaction)
            .null("reaction_style")
            .int("sync_group", 1)
            .int("send_attribution", MessageSource::InboxInThread.code())
            .finish())
    }
}

/// A change to a single stored plain message. Only the caller can verify
/// authorship and the chat because these tasks carry no thread key.
pub enum ModifyMessage<'a> {
    Edit { id: &'a str, text: &'a str },
    Unsend { id: &'a str },
}

impl Task for ModifyMessage<'_> {
    fn label(&self) -> &'static str {
        match self {
            Self::Edit { .. } => "742",
            Self::Unsend { .. } => "33",
        }
    }
    fn queue_name(&self) -> String {
        match self {
            Self::Edit { .. } => "edit_message",
            Self::Unsend { .. } => "unsend_message",
        }
        .into()
    }
    fn payload(&self) -> Result<String, RequestError> {
        let id = match self {
            Self::Edit { id, .. } | Self::Unsend { id } => *id,
        };
        check_message_id(id)?;
        let mut payload = JsonObject::new().string("message_id", id);
        if let Self::Edit { text, .. } = self {
            if text.trim().is_empty() {
                return Err(RequestError::EmptyText);
            }
            if text.len() > MAX_TEXT_BYTES {
                return Err(RequestError::TextTooLarge);
            }
            payload = payload.string("text", text);
        }
        Ok(payload.finish())
    }
}

/// Move the read watermark of a thread (label 21).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarkThreadRead {
    pub thread_key: i64,
    /// Unix milliseconds of the newest message read.
    pub last_read_watermark_ms: i64,
    /// The offline threading ID of an encrypted chat's request; `None` for a plain chat. Read from
    /// Messenger, as for [`super::unread::MarkThreadUnread`].
    pub encrypted: Option<i64>,
}

impl MarkThreadRead {
    pub fn new(thread_key: i64, last_read_watermark_ms: i64) -> Self {
        Self {
            thread_key,
            last_read_watermark_ms,
            encrypted: None,
        }
    }
}

impl Task for MarkThreadRead {
    fn label(&self) -> &'static str {
        LABEL_MARK_THREAD_READ
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread_key(self.thread_key)?;
        if self.last_read_watermark_ms <= 0 {
            return Err(RequestError::InvalidField("last_read_watermark_ts"));
        }
        let fields = JsonObject::new()
            .int("thread_id", self.thread_key)
            .int("last_read_watermark_ts", self.last_read_watermark_ms)
            .int("sync_group", super::manage::sync_group(self.encrypted.is_some()));
        Ok(match self.encrypted {
            None => fields,
            Some(otid) if otid > 0 => fields.string("offline_threading_id", &otid.to_string()),
            Some(_) => return Err(RequestError::InvalidField("offline_threading_id")),
        }
        .finish())
    }
}

/// Fetch a page of threads (label 145).
#[derive(Clone, PartialEq, Eq)]
pub struct FetchThreads {
    pub is_after: bool,
    pub parent_thread_key: i64,
    pub reference_thread_key: i64,
    pub reference_activity_timestamp: i64,
    pub additional_pages_to_fetch: i64,
    /// `None` is sent as JSON null.
    pub cursor: Option<String>,
    pub sync_group: i64,
}

impl fmt::Debug for FetchThreads {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchThreads")
            .field("parent_thread_key", &self.parent_thread_key)
            .field("sync_group", &self.sync_group)
            .field("cursor", &self.cursor.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

impl FetchThreads {
    /// The first page under `parent_thread_key`, newest activity first.
    pub fn first_page(parent_thread_key: i64, sync_group: i64, cursor: Option<String>) -> Self {
        Self {
            is_after: false,
            parent_thread_key,
            reference_thread_key: 0,
            reference_activity_timestamp: NEWEST_ACTIVITY_TIMESTAMP,
            additional_pages_to_fetch: 0,
            cursor,
            sync_group,
        }
    }
}

impl Task for FetchThreads {
    fn label(&self) -> &'static str {
        LABEL_FETCH_THREADS
    }

    fn queue_name(&self) -> String {
        "trq".to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_sync_group(self.sync_group)?;
        check_token(self.cursor.as_deref(), "cursor")?;
        if self.additional_pages_to_fetch < 0 {
            return Err(RequestError::InvalidField("additional_pages_to_fetch"));
        }
        Ok(JsonObject::new()
            .int("is_after", i64::from(self.is_after))
            .int("parent_thread_key", self.parent_thread_key)
            .int("reference_thread_key", self.reference_thread_key)
            .int(
                "reference_activity_timestamp",
                self.reference_activity_timestamp,
            )
            .int("additional_pages_to_fetch", self.additional_pages_to_fetch)
            .optional_string("cursor", self.cursor.as_deref())
            .null("messaging_tag")
            .int("sync_group", self.sync_group)
            .finish())
    }
}

/// The thread fetch sent right after the first connection. Parent key -1 is
/// always included, as in the reference.
pub fn initial_thread_fetch(
    parent_thread_keys: &[i64],
    mailbox_cursor: Option<&str>,
) -> Vec<FetchThreads> {
    let mut keys = parent_thread_keys.to_vec();
    if !keys.contains(&-1) {
        keys.push(-1);
    }
    let mut tasks = Vec::with_capacity(keys.len() * 2);
    for key in keys {
        tasks.push(FetchThreads::first_page(
            key,
            1,
            Some(mailbox_cursor.unwrap_or("").to_owned()),
        ));
        tasks.push(FetchThreads::first_page(key, 95, None));
    }
    tasks
}

/// Fetch older messages of one thread (label 228).
#[derive(Clone, PartialEq, Eq)]
pub struct FetchMessages {
    pub thread_key: i64,
    pub direction: i64,
    pub reference_timestamp_ms: i64,
    pub reference_message_id: String,
    pub sync_group: i64,
    pub cursor: String,
}

impl fmt::Debug for FetchMessages {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FetchMessages")
            .field("direction", &self.direction)
            .field("sync_group", &self.sync_group)
            .field("ids", &"[REDACTED]")
            .finish()
    }
}

impl FetchMessages {
    /// Messages older than the given one, using the mailbox cursor.
    pub fn before(
        thread_key: i64,
        reference_timestamp_ms: i64,
        reference_message_id: String,
        cursor: String,
    ) -> Self {
        Self {
            thread_key,
            direction: 0,
            reference_timestamp_ms,
            reference_message_id,
            sync_group: 1,
            cursor,
        }
    }

    /// As [`Self::before`], for the messages that follow the given one.
    pub fn after(
        thread_key: i64,
        reference_timestamp_ms: i64,
        reference_message_id: String,
        cursor: String,
    ) -> Self {
        Self {
            direction: 1,
            ..Self::before(thread_key, reference_timestamp_ms, reference_message_id, cursor)
        }
    }
}

impl Task for FetchMessages {
    fn label(&self) -> &'static str {
        LABEL_FETCH_MESSAGES
    }

    fn queue_name(&self) -> String {
        format!("mrq.{}", self.thread_key)
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread_key(self.thread_key)?;
        check_sync_group(self.sync_group)?;
        check_token(Some(&self.reference_message_id), "reference_message_id")?;
        check_token(Some(&self.cursor), "cursor")?;
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("direction", self.direction)
            .int("reference_timestamp_ms", self.reference_timestamp_ms)
            .string("reference_message_id", &self.reference_message_id)
            .int("sync_group", self.sync_group)
            .string("cursor", &self.cursor)
            .finish())
    }
}

fn check_thread_key(key: i64) -> Result<(), RequestError> {
    if key == 0 {
        return Err(RequestError::InvalidThreadKey);
    }
    Ok(())
}

fn check_sync_group(group: i64) -> Result<(), RequestError> {
    if group <= 0 {
        return Err(RequestError::InvalidField("sync_group"));
    }
    Ok(())
}

fn check_token(value: Option<&str>, field: &'static str) -> Result<(), RequestError> {
    if value.is_some_and(|value| value.len() > MAX_TOKEN_BYTES) {
        return Err(RequestError::InvalidField(field));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    const LINK_THREAD: i64 = 800_000_000_000_001;

    fn bytes(task: &SendTextMessage) -> String {
        task.payload().unwrap()
    }

    fn expected(text: &str, extra: &str, links: u8) -> String {
        format!(
            r#"{{"thread_id":800000000000001,"otid":"5","source":65537,"send_type":1,"sync_group":1,"text":"{text}"{extra},"initiating_source":1,"skip_url_preview_gen":0,"text_has_links":{links},"multitab_env":0}}"#
        )
    }

    #[test]
    fn only_a_message_with_a_web_link_says_so() {
        // Without one the bytes are those sent before links were looked for.
        for text in [
            "hello", "http", "see example.org", "www.x", "https://", "ftp://example.org/a",
            "http://localhost", "mail a@www.example.org", "https://user@example.org/", "javascript:alert(1)",
        ] {
            assert_eq!(bytes(&SendTextMessage::new(LINK_THREAD, 5, text)), expected(text, "", 0), "{text}");
        }
        for text in [
            "https://example.org", "look: http://example.org/a?b=1.", "(https://example.org)",
            "HTTPS://Example.ORG/x", "www.example.org",
        ] {
            assert_eq!(bytes(&SendTextMessage::new(LINK_THREAD, 5, text)), expected(text, "", 1), "{text}");
        }
    }

    #[test]
    fn a_held_quick_reaction_adds_only_its_size() {
        let task = SendTextMessage::new(LINK_THREAD, 5, "A");
        assert_eq!(bytes(&task), expected("A", "", 0));
        for size in 1..=3 {
            assert_eq!(
                bytes(&task.clone().large(size)),
                expected("A", &format!(r#","hot_emoji_size":{size}"#), 0)
            );
        }
        let long = "A".repeat(MAX_HOT_EMOJI_BYTES + 1);
        for bad in [
            task.clone().large(0),
            task.clone().large(4),
            SendTextMessage::new(LINK_THREAD, 5, "").large(1),
            SendTextMessage::new(LINK_THREAD, 5, long).large(1),
            task.clone().replying_to("mid.1").large(1),
            task.clone().with_attachments(vec![3]).large(1),
            task.clone().with_sticker(3).large(1),
        ] {
            assert!(bad.payload().is_err());
        }
    }

    use super::*;
    use crate::gateway::{
        ids::{TaskIdAllocator, TimeIdGenerator},
        request::{RequestType, encode_request},
    };
    use serde_json::{Value, json};

    // Synthetic values only.
    const T: u64 = 1_797_638_400_000;
    const THREAD: i64 = 900_000_000_000_001;
    const VERSION: i64 = 9_000_000_000_000_001;

    #[test]
    fn gateway_send_text_task_exact_json() {
        let mut clock = TimeIdGenerator::new();
        let epoch_id = clock.next_id(T).unwrap();
        let otid = clock.next_id(T).unwrap();
        let mut task_ids = TaskIdAllocator::new();
        let mut batch = TaskBatch::new();
        batch
            .push(
                &SendTextMessage::new(THREAD, otid, "Hello \"world\"\n"),
                task_ids.next_id(),
            )
            .unwrap();
        let payload = batch.encode(epoch_id, VERSION, None).unwrap();
        assert_eq!(epoch_id, 7539841931673600042);
        assert_eq!(otid, 7539841931673604138);
        assert_eq!(
            payload,
            concat!(
                r#"{"epoch_id":7539841931673600042,"tasks":[{"failure_count":null,"label":"46","#,
                r#""payload":"{\"thread_id\":900000000000001,\"otid\":\"7539841931673604138\","#,
                r#"\"source\":65537,\"send_type\":1,\"sync_group\":1,"#,
                r#"\"text\":\"Hello \\\"world\\\"\\n\",\"initiating_source\":1,"#,
                r#"\"skip_url_preview_gen\":0,\"text_has_links\":0,\"multitab_env\":0}","#,
                r#""queue_name":"900000000000001","task_id":0}],"version_id":"9000000000000001"}"#,
            )
        );
        // Decoding the string-in-string layers gives the expected objects.
        let outer: Value = serde_json::from_str(&payload).unwrap();
        let inner: Value =
            serde_json::from_str(outer["tasks"][0]["payload"].as_str().unwrap()).unwrap();
        assert_eq!(
            inner,
            json!({
                "thread_id": THREAD, "otid": otid.to_string(), "source": 65537, "send_type": 1,
                "sync_group": 1, "text": "Hello \"world\"\n", "initiating_source": 1,
                "skip_url_preview_gen": 0, "text_has_links": 0, "multitab_env": 0,
            })
        );
        for absent in [
            "reply_metadata",
            "mention_data",
            "attachment_fbids",
            "sticker_id",
        ] {
            assert!(inner.get(absent).is_none());
        }
        let envelope = encode_request("1000000000000001", 1, RequestType::Tasks, &payload).unwrap();
        let wrapped: Value = serde_json::from_slice(envelope.as_bytes()).unwrap();
        assert_eq!(wrapped["payload"].as_str(), Some(payload.as_str()));
        assert_eq!(wrapped["type"], 3);
    }

    #[test]
    fn gateway_send_text_options_and_validation() {
        let mut task = SendTextMessage::new(THREAD, 1 << 22 | 42, "x");
        task.source = MessageSource::InboxPendingRequests;
        task.text_has_links = true;
        task.skip_url_preview_gen = true;
        let inner: Value = serde_json::from_str(&task.payload().unwrap()).unwrap();
        assert_eq!(
            (inner["source"].as_i64(), inner["text_has_links"].as_i64()),
            (Some(65546), Some(1))
        );
        assert_eq!(inner["skip_url_preview_gen"], 1);
        let bad = |edit: fn(&mut SendTextMessage)| {
            let mut task = SendTextMessage::new(THREAD, 1 << 22 | 42, "x");
            edit(&mut task);
            task.payload().unwrap_err()
        };
        assert_eq!(bad(|t| t.text.clear()), RequestError::EmptyText);
        assert_eq!(
            bad(|t| t.text = "x".repeat(MAX_TEXT_BYTES + 1)),
            RequestError::TextTooLarge
        );
        assert_eq!(bad(|t| t.otid = 0), RequestError::InvalidOtid);
        assert_eq!(bad(|t| t.thread_key = 0), RequestError::InvalidThreadKey);
        assert_eq!(
            bad(|t| t.sync_group = 0),
            RequestError::InvalidField("sync_group")
        );
        let secret = SendTextMessage::new(THREAD, 1 << 22 | 42, "SECRET_SENTINEL");
        assert!(!format!("{secret:?}").contains("SECRET_SENTINEL"));
        assert!(!format!("{secret:?}").contains(&THREAD.to_string()));
    }

    #[test]
    fn a_send_without_a_mention_keeps_its_exact_bytes_and_one_adds_only_mention_data() {
        let plain = SendTextMessage::new(THREAD, 1, "hi @Ann");
        let before = concat!(
            r#"{"thread_id":900000000000001,"otid":"1","source":65537,"send_type":1,"sync_group":1,"#,
            r#""text":"hi @Ann","initiating_source":1,"skip_url_preview_gen":0,"text_has_links":0,"#,
            r#""multitab_env":0}"#,
        );
        assert_eq!(plain.payload().unwrap(), before);
        assert_eq!(plain.clone().mentioning(&[]).payload().unwrap(), before);
        let person = Mention { offset: 3, length: 4, everyone: false, id: 100000000000002 };
        let data = concat!(
            r#""mention_data":{"mention_ids":"100000000000002","mention_offsets":"3","#,
            r#""mention_lengths":"4","mention_types":"p"},"#,
        );
        assert_eq!(
            plain.clone().mentioning(&[person]).payload().unwrap(),
            before.replace(r#""text":"#, &format!(r#"{data}"text":"#))
        );
        // A span that does not fit this text is never sent, and neither is one beside a file.
        let outside = Mention { offset: 4, ..person };
        for task in [
            plain.clone().mentioning(&[outside]),
            SendTextMessage::new(THREAD, 1, "hi @Ann").with_attachments(vec![1]).mentioning(&[person]),
            SendTextMessage::new(THREAD, 1, "").with_sticker(1).mentioning(&[person]),
        ] {
            assert_eq!(task.payload(), Err(RequestError::InvalidField("mention_data")));
        }
        assert!(!format!("{:?}", plain.mentioning(&[person])).contains("100000000000002"));
    }

    #[test]
    fn catalog_sticker_is_a_distinct_numeric_send() {
        let sticker = SendTextMessage::new(THREAD, 1, "").with_sticker(i64::MAX);
        let row: Value = serde_json::from_str(&sticker.payload().unwrap()).unwrap();
        assert_eq!(row["sticker_id"], i64::MAX);
        assert_eq!(row["send_type"], 2);
        assert!(row.get("text").is_none() && row.get("attachment_fbids").is_none());
        assert!(sticker.clone().with_sticker(0).payload().is_err());
        assert!(sticker.with_attachments(vec![1]).payload().is_err());
        assert!(
            SendTextMessage::new(THREAD, 1, "text")
                .with_sticker(1)
                .payload()
                .is_err()
        );
    }

    #[test]
    fn uploaded_media_uses_numeric_ids_and_an_optional_caption() {
        for caption in ["", "example"] {
            let task =
                SendTextMessage::new(THREAD, 1, caption).with_attachments(vec![42, i64::MAX]);
            let media: Value = serde_json::from_str(&task.payload().unwrap()).unwrap();
            assert_eq!(media["send_type"], 3);
            assert_eq!(media["attachment_fbids"], json!([42, i64::MAX]));
            assert_eq!(
                media.get("text").and_then(Value::as_str),
                (!caption.is_empty()).then_some(caption)
            );
            assert!(!format!("{task:?}").contains(&i64::MAX.to_string()));
        }
        for ids in [vec![0], vec![2, -1], vec![1; MAX_ATTACHMENTS + 1]] {
            assert_eq!(
                SendTextMessage::new(THREAD, 1, "")
                    .with_attachments(ids)
                    .payload(),
                Err(RequestError::InvalidField("attachment_fbids"))
            );
        }
    }

    #[test]
    fn a_forward_names_the_original_and_carries_nothing_of_its_own() {
        let task = SendTextMessage::forwarding(THREAD, 5, "synthetic-id");
        let json: serde_json::Value = serde_json::from_str(&task.payload().unwrap()).unwrap();
        assert_eq!(json["send_type"], 5);
        assert_eq!(json["forwarded_msg_id"], "synthetic-id");
        assert_eq!(json["strip_forwarded_msg_caption"], false);
        assert!(json.get("text").is_none() && json.get("reply_metadata").is_none());
        for bad in [
            SendTextMessage::forwarding(THREAD, 5, " "),
            SendTextMessage::forwarding(THREAD, 5, "synthetic-id").with_attachments(vec![1]),
            SendTextMessage::forwarding(THREAD, 5, "synthetic-id").with_sticker(1),
            SendTextMessage::forwarding(THREAD, 5, "synthetic-id").replying_to("other"),
        ] {
            assert!(bad.payload().is_err());
        }
    }

    #[test]
    fn message_reply_metadata_is_scoped_to_the_target() {
        let task = SendTextMessage::new(THREAD, 5, "reply").replying_to("synthetic-id");
        let payload: Value = serde_json::from_str(&task.payload().unwrap()).unwrap();
        assert_eq!(
            payload["reply_metadata"],
            json!({"reply_source_id": "synthetic-id", "reply_source_type": 1, "reply_type": 0})
        );
        assert!(task.replying_to("").payload().is_err());
        // A file and a sticker reply the same way.
        for task in [
            SendTextMessage::new(THREAD, 5, "").with_attachments(vec![1]),
            SendTextMessage::new(THREAD, 5, "").with_sticker(1),
        ] {
            let json: Value = serde_json::from_str(&task.replying_to("synthetic-id").payload().unwrap()).unwrap();
            assert_eq!(json["reply_metadata"], payload["reply_metadata"]);
        }
    }

    #[test]
    fn reaction_and_removal_use_the_per_message_queue() {
        let id = "synthetic-\"target\\";
        for emoji in ["👍🏽", ""] {
            let task = SendReaction {
                thread_key: THREAD,
                actor_id: 17,
                timestamp_ms: T as i64,
                message_id: id,
                reaction: emoji,
            };
            let mut batch = TaskBatch::new();
            batch.push(&task, 2).unwrap();
            let outer: Value =
                serde_json::from_str(&batch.encode(1, VERSION, None).unwrap()).unwrap();
            let entry = &outer["tasks"][0];
            assert_eq!(entry["label"], "29");
            assert_eq!(entry["queue_name"], json!(["reaction", id]).to_string());
            let payload: Value = serde_json::from_str(entry["payload"].as_str().unwrap()).unwrap();
            assert_eq!(
                payload,
                json!({"thread_key":THREAD, "actor_id":17, "timestamp_ms":T,
                "message_id":id, "reaction":emoji,"reaction_style":null,"sync_group":1,"send_attribution":65537})
            );
            assert!(!format!("{task:?}").contains("synthetic"));
            assert!(
                SendReaction {
                    actor_id: 0,
                    ..task
                }
                .payload()
                .is_err()
            );
            assert!(
                SendReaction {
                    message_id: "",
                    ..task
                }
                .payload()
                .is_err()
            );
            assert!(
                SendReaction {
                    reaction: "bad\n",
                    ..task
                }
                .payload()
                .is_err()
            );
            assert!(
                SendReaction {
                    reaction: &"a".repeat(MAX_REACTION_BYTES + 1),
                    ..task
                }
                .payload()
                .is_err()
            );
        }
    }

    #[test]
    fn gateway_mark_read_and_fetch_messages_shapes() {
        let read = MarkThreadRead::new(THREAD, 1_797_638_400_123);
        assert_eq!(
            (read.label(), read.queue_name()),
            ("21", THREAD.to_string())
        );
        assert_eq!(
            read.payload().unwrap(),
            r#"{"thread_id":900000000000001,"last_read_watermark_ts":1797638400123,"sync_group":1}"#
        );
        assert_eq!(
            MarkThreadRead::new(THREAD, 0).payload(),
            Err(RequestError::InvalidField("last_read_watermark_ts"))
        );
        let sealed = |otid| MarkThreadRead { encrypted: Some(otid), ..read.clone() }.payload();
        assert_eq!(
            sealed(77).unwrap(),
            r#"{"thread_id":900000000000001,"last_read_watermark_ts":1797638400123,"sync_group":95,"offline_threading_id":"77"}"#
        );
        assert!(sealed(0).is_err());

        let fetch = FetchMessages::before(
            THREAD,
            1_797_638_400_000,
            "mid.$synthetic".into(),
            "cur".into(),
        );
        assert_eq!(
            (fetch.label(), fetch.queue_name()),
            ("228", format!("mrq.{THREAD}"))
        );
        assert_eq!(
            fetch.payload().unwrap(),
            concat!(
                r#"{"thread_key":900000000000001,"direction":0,"reference_timestamp_ms":1797638400000,"#,
                r#""reference_message_id":"mid.$synthetic","sync_group":1,"cursor":"cur"}"#
            )
        );
    }

    #[test]
    fn gateway_initial_thread_fetch_matches_reference_plan() {
        let tasks = initial_thread_fetch(&[], None);
        assert_eq!(tasks.len(), 2);
        assert_eq!(
            (tasks[0].label(), tasks[0].queue_name()),
            ("145", "trq".to_owned())
        );
        assert_eq!(
            tasks[0].payload().unwrap(),
            concat!(
                r#"{"is_after":0,"parent_thread_key":-1,"reference_thread_key":0,"#,
                r#""reference_activity_timestamp":9999999999999,"additional_pages_to_fetch":0,"#,
                r#""cursor":"","messaging_tag":null,"sync_group":1}"#
            )
        );
        assert!(
            tasks[1]
                .payload()
                .unwrap()
                .contains(r#""cursor":null,"messaging_tag":null,"sync_group":95}"#)
        );
        let tasks = initial_thread_fetch(&[0], Some("c1"));
        let keys: Vec<_> = tasks
            .iter()
            .map(|t| (t.parent_thread_key, t.sync_group))
            .collect();
        assert_eq!(keys, [(0, 1), (0, 95), (-1, 1), (-1, 95)]);
        assert_eq!(tasks[0].cursor.as_deref(), Some("c1"));
        assert_eq!(initial_thread_fetch(&[-1, 5], None).len(), 4);
    }

    #[test]
    fn gateway_batch_limits_and_optional_trace() {
        let mut batch = TaskBatch::new();
        assert_eq!(batch.encode(1, 1, None), Err(RequestError::EmptyBatch));
        let read = MarkThreadRead::new(THREAD, 1);
        assert_eq!(
            batch.push(&read, -1),
            Err(RequestError::InvalidField("task_id"))
        );
        for id in 0..MAX_TASKS as i64 {
            batch.push(&read, id).unwrap();
        }
        assert_eq!(batch.push(&read, 99), Err(RequestError::TooManyTasks));
        assert_eq!(batch.len(), MAX_TASKS);
        let traced = batch.encode(5, 6, Some("#trace")).unwrap();
        assert!(traced.starts_with(r##"{"epoch_id":5,"data_trace_id":"#trace","tasks":[{"##));
        assert!(traced.ends_with(r#""task_id":31}],"version_id":"6"}"#));
        assert_eq!(
            batch.encode(5, 6, Some("")),
            Err(RequestError::InvalidField("data_trace_id"))
        );
        assert_eq!(
            batch.encode(0, 6, None),
            Err(RequestError::InvalidField("epoch_id"))
        );
        assert_eq!(
            batch.encode(5, 0, None),
            Err(RequestError::InvalidField("version_id"))
        );
        // A failing task leaves the batch unchanged.
        let mut batch = TaskBatch::new();
        assert!(batch.push(&SendTextMessage::new(THREAD, 1, ""), 0).is_err());
        assert!(batch.is_empty());
    }
}
