//! Tasks that manage a chat: rename, nicknames, quick emoji, group photo, theme, members,
//! delete, mute and new groups for unencrypted chats, removing one message for the account, accepting a message
//! request, and blocking or restricting a person.
//!
//! **Unverified on a live account.** Labels, queue names and payload keys are
//! wire facts read from public protocol sources. None has crossed the wire
//! from this project.
//!
//! | Label | Queue | Purpose |
//! | --- | --- | --- |
//! | `32` | the thread key | rename a group |
//! | `44` | `thread_participant_nickname` | set or clear one person's nickname |
//! | `100003` | `thread_quick_reaction` | set the chat's quick emoji for everyone |
//! | `37` | `thread_image` | set a group's photo from an uploaded image |
//! | `43` | `thread_theme` | set the chat's theme for everyone |
//! | `23` | the thread key | add members |
//! | `140` | `remove_participant_v2` | remove a member, or leave |
//! | `146` | the thread key | delete the chat from this account |
//! | `144` | the thread key | mute on the account |
//! | `130` | the new thread ID | create a group |
//! | `66` | `message_request` | accept a message request |
//! | `155` | `155` | remove one message for this account only |
//! | `751` | `set_pinned_message_search` | pin or unpin a message for everyone |
//! | `334` | `native_sync_block` | block or unblock a person |
//! | `367` | `messenger_restrict` | restrict or unrestrict a person |

use super::{
    json::{JsonObject, push_string},
    request::RequestError,
    task::{Task, check_message_id},
};
use std::fmt;

pub const LABEL_ADD_PARTICIPANTS: &str = "23";
pub const LABEL_RENAME_THREAD: &str = "32";
pub const LABEL_SET_NICKNAME: &str = "44";
pub const LABEL_QUICK_EMOJI: &str = "100003";
pub const LABEL_THREAD_IMAGE: &str = "37";
pub const LABEL_THREAD_THEME: &str = "43";
pub const LABEL_CREATE_GROUP: &str = "130";
pub const LABEL_REMOVE_PARTICIPANT: &str = "140";
pub const LABEL_MUTE_THREAD: &str = "144";
pub const LABEL_DELETE_THREAD: &str = "146";
pub const LABEL_ACCEPT_REQUEST: &str = "66";
pub const LABEL_BLOCK_USER: &str = "334";
pub const LABEL_RESTRICT_USER: &str = "367";
pub const LABEL_REMOVE_MESSAGE: &str = "155";
pub const LABEL_PIN_MESSAGE: &str = "751";
const PIN_QUEUE: &str = "set_pinned_message_search";
const ACCEPT_QUEUE: &str = "message_request";
const NICKNAME_QUEUE: &str = "thread_participant_nickname";
const BLOCK_QUEUE: &str = "native_sync_block";
const RESTRICT_QUEUE: &str = "messenger_restrict";
const QUICK_EMOJI_QUEUE: &str = "thread_quick_reaction";
const THREAD_IMAGE_QUEUE: &str = "thread_image";
const THREAD_THEME_QUEUE: &str = "thread_theme";
/// The sync group an end-to-end encrypted thread is accepted in.
const ENCRYPTED_SYNC_GROUP: i64 = 95;

/// The `sync_group` of a task for a plain or an encrypted thread.
pub(crate) fn sync_group(encrypted: bool) -> i64 {
    if encrypted { ENCRYPTED_SYNC_GROUP } else { 1 }
}
const REMOVE_PARTICIPANT_QUEUE: &str = "remove_participant_v2";
/// The group's first "message" type in the create task.
const GROUP_SEND_TYPE: i64 = 8;

/// Local caps, not protocol limits.
pub const MAX_GROUP_NAME_CHARS: usize = 100;
pub const MAX_NICKNAME_CHARS: usize = 50;
pub const MAX_QUICK_EMOJI_BYTES: usize = 64;
pub const MAX_ADDED_MEMBERS: usize = 50;
/// A group needs this many people besides the account.
pub const MIN_GROUP_OTHERS: usize = 2;
/// Mute until turned off.
pub const MUTE_UNTIL_OFF: i64 = -1;
/// Not muted.
pub const MUTE_OFF: i64 = 0;

/// Not blank, short, and free of control characters.
pub fn valid_group_name(name: &str) -> bool {
    !name.trim().is_empty()
        && name.chars().count() <= MAX_GROUP_NAME_CHARS
        && !name.chars().any(char::is_control)
}

/// Empty, which clears it, or a short name free of control characters that is not blank.
pub fn valid_nickname(name: &str) -> bool {
    name.is_empty()
        || !name.trim().is_empty()
            && name.chars().count() <= MAX_NICKNAME_CHARS
            && !name.chars().any(char::is_control)
}

/// One short emoji: not text, a space or a control character.
pub fn valid_quick_emoji(emoji: &str) -> bool {
    !emoji.is_empty()
        && emoji.len() <= MAX_QUICK_EMOJI_BYTES
        && !emoji.is_ascii()
        && !emoji
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c.is_ascii_alphabetic())
}

/// `-1`, `0`, or a positive Unix time in milliseconds.
pub fn valid_mute(expire_time_ms: i64) -> bool {
    expire_time_ms >= MUTE_UNTIL_OFF
}

/// Between `min` and [`MAX_ADDED_MEMBERS`] positive, distinct IDs.
pub fn valid_members(ids: &[i64], min: usize) -> bool {
    (min..=MAX_ADDED_MEMBERS).contains(&ids.len())
        && ids
            .iter()
            .enumerate()
            .all(|(index, id)| *id > 0 && !ids[..index].contains(id))
}

fn check_thread(key: i64) -> Result<(), RequestError> {
    if key <= 0 {
        return Err(RequestError::InvalidThreadKey);
    }
    Ok(())
}

fn id_list(ids: &[i64]) -> String {
    let ids: Vec<_> = ids.iter().map(i64::to_string).collect();
    format!("[{}]", ids.join(","))
}

/// Names and IDs are private, so no task shows them.
macro_rules! redacted {
    ($($name:ty => $label:literal),* $(,)?) => {$(
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.debug_struct($label).finish_non_exhaustive()
            }
        }
    )*};
}

/// Rename a group (label 32).
pub struct RenameThread<'a> {
    pub thread_key: i64,
    pub name: &'a str,
}

/// Set what one person is called in a chat (label 44). An empty name clears it.
/// The label, queue and fields are those two independent public clients send;
/// both write the IDs as strings.
pub struct SetNickname<'a> {
    pub thread_key: i64,
    pub contact_id: i64,
    pub nickname: &'a str,
    /// An end-to-end encrypted chat, whose settings sit on the server's thread row too.
    pub encrypted: bool,
}

/// Set the emoji everyone in the chat sends with one tap (label 100003).
pub struct SetQuickEmoji<'a> {
    pub thread_key: i64,
    pub emoji: &'a str,
    /// An end-to-end encrypted chat, whose settings sit on the server's thread row too.
    pub encrypted: bool,
}

/// Set a group's photo to an image already uploaded (label 37).
pub struct SetThreadImage {
    pub thread_key: i64,
    pub image_id: i64,
}

/// Set the chat's theme for everyone (label 43). Some public clients send more
/// tasks beside this one; they disagree on the need, so none is sent here.
pub struct SetThreadTheme {
    pub thread_key: i64,
    pub theme_id: i64,
    /// An end-to-end encrypted chat, whose settings sit on the server's thread row too.
    pub encrypted: bool,
}

/// Add people to a group (label 23).
pub struct AddParticipants<'a> {
    pub thread_key: i64,
    pub contact_ids: &'a [i64],
}

/// Remove one member, or leave when `contact_id` is the account (label 140).
pub struct RemoveParticipant {
    pub thread_key: i64,
    pub contact_id: i64,
}

/// Delete the account's copy of a chat (label 146). Does not leave a group.
pub struct DeleteThread {
    pub thread_key: i64,
}

/// Set the account-wide mute (label 144).
pub struct MuteThread {
    pub thread_key: i64,
    /// [`MUTE_UNTIL_OFF`], [`MUTE_OFF`], or a Unix time in milliseconds.
    pub expire_time_ms: i64,
}

/// Remove one message from this account's copy of a plain chat (label 155).
/// Everyone else keeps it.
pub struct RemoveMessage<'a> {
    pub thread_key: i64,
    pub message_id: &'a str,
}

/// Pin or unpin one message of a plain chat for everyone in it (label 751).
pub struct PinMessage<'a> {
    pub thread_key: i64,
    pub message_id: &'a str,
    pub pinned: bool,
}

/// Create a group (label 130).
pub struct CreateGroup<'a> {
    /// The other members. The account is not listed.
    pub participants: &'a [i64],
    /// A fresh ID from [`super::ids::TimeIdGenerator`].
    pub thread_id: i64,
    /// A second fresh ID from the same generator.
    pub otid: i64,
}

/// Accept a message request (label 66).
pub struct AcceptMessageRequest {
    /// The thread's LightSpeed key, also for an encrypted thread.
    pub thread_key: i64,
    pub encrypted: bool,
}

/// Block or unblock a person on the account (label 334).
pub struct SetUserBlock<'a> {
    pub contact_id: i64,
    pub block: bool,
    /// A fresh random UUID for this request.
    pub request_id: &'a str,
}

/// Restrict or unrestrict a person on the account (label 367). No `sync_group`. The values are
/// read from the reference app's own request and have never crossed the wire from this project:
/// **0 restricts and 1 unrestricts**, the other way round from blocking.
pub struct SetUserRestriction<'a> {
    pub contact_id: i64,
    pub restrict: bool,
    /// A fresh random UUID for this request.
    pub request_id: &'a str,
}

redacted!(
    SetUserRestriction<'_> => "SetUserRestriction",
    AcceptMessageRequest => "AcceptMessageRequest",
    SetUserBlock<'_> => "SetUserBlock",
    RenameThread<'_> => "RenameThread",
    SetNickname<'_> => "SetNickname",
    SetQuickEmoji<'_> => "SetQuickEmoji",
    SetThreadImage => "SetThreadImage",
    SetThreadTheme => "SetThreadTheme",
    AddParticipants<'_> => "AddParticipants",
    RemoveParticipant => "RemoveParticipant",
    DeleteThread => "DeleteThread",
    MuteThread => "MuteThread",
    CreateGroup<'_> => "CreateGroup",
    RemoveMessage<'_> => "RemoveMessage",
    PinMessage<'_> => "PinMessage",
);

impl Task for RenameThread<'_> {
    fn label(&self) -> &'static str {
        LABEL_RENAME_THREAD
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if !valid_group_name(self.name) {
            return Err(RequestError::InvalidField("thread_name"));
        }
        let mut name = String::new();
        push_string(&mut name, self.name);
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .raw("thread_name", &name)
            .int("sync_group", 1)
            .finish())
    }
}

impl Task for SetNickname<'_> {
    fn label(&self) -> &'static str {
        LABEL_SET_NICKNAME
    }

    fn queue_name(&self) -> String {
        NICKNAME_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if self.contact_id <= 0 {
            return Err(RequestError::InvalidField("contact_id"));
        }
        if !valid_nickname(self.nickname) {
            return Err(RequestError::InvalidField("nickname"));
        }
        Ok(JsonObject::new()
            .string("thread_key", &self.thread_key.to_string())
            .string("contact_id", &self.contact_id.to_string())
            .string("nickname", self.nickname)
            .int("sync_group", sync_group(self.encrypted))
            .finish())
    }
}

impl Task for SetQuickEmoji<'_> {
    fn label(&self) -> &'static str {
        LABEL_QUICK_EMOJI
    }

    fn queue_name(&self) -> String {
        QUICK_EMOJI_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if !valid_quick_emoji(self.emoji) {
            return Err(RequestError::InvalidField("custom_emoji"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .string("custom_emoji", self.emoji)
            .int("sync_group", sync_group(self.encrypted))
            .finish())
    }
}

impl Task for SetThreadImage {
    fn label(&self) -> &'static str {
        LABEL_THREAD_IMAGE
    }

    fn queue_name(&self) -> String {
        THREAD_IMAGE_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if self.image_id <= 0 {
            return Err(RequestError::InvalidField("image_id"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("image_id", self.image_id)
            .int("sync_group", 1)
            .finish())
    }
}

impl Task for SetThreadTheme {
    fn label(&self) -> &'static str {
        LABEL_THREAD_THEME
    }

    fn queue_name(&self) -> String {
        THREAD_THEME_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if self.theme_id <= 0 {
            return Err(RequestError::InvalidField("theme_fbid"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("theme_fbid", self.theme_id)
            .null("source")
            .int("sync_group", sync_group(self.encrypted))
            .null("payload")
            .finish())
    }
}

impl Task for AddParticipants<'_> {
    fn label(&self) -> &'static str {
        LABEL_ADD_PARTICIPANTS
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if !valid_members(self.contact_ids, 1) {
            return Err(RequestError::InvalidField("contact_ids"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .raw("contact_ids", &id_list(self.contact_ids))
            .int("sync_group", 1)
            .finish())
    }
}

impl Task for RemoveParticipant {
    fn label(&self) -> &'static str {
        LABEL_REMOVE_PARTICIPANT
    }

    fn queue_name(&self) -> String {
        REMOVE_PARTICIPANT_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if self.contact_id <= 0 {
            return Err(RequestError::InvalidField("contact_id"));
        }
        Ok(JsonObject::new()
            .int("thread_id", self.thread_key)
            .int("contact_id", self.contact_id)
            .finish())
    }
}

impl Task for DeleteThread {
    fn label(&self) -> &'static str {
        LABEL_DELETE_THREAD
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("remove_type", 0)
            .int("sync_group", 1)
            .finish())
    }
}

impl Task for MuteThread {
    fn label(&self) -> &'static str {
        LABEL_MUTE_THREAD
    }

    fn queue_name(&self) -> String {
        self.thread_key.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        if !valid_mute(self.expire_time_ms) {
            return Err(RequestError::InvalidField("mute_expire_time_ms"));
        }
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("mailbox_type", 0)
            .int("mute_expire_time_ms", self.expire_time_ms)
            .int("sync_group", 1)
            .finish())
    }
}

impl Task for RemoveMessage<'_> {
    fn label(&self) -> &'static str {
        LABEL_REMOVE_MESSAGE
    }

    fn queue_name(&self) -> String {
        LABEL_REMOVE_MESSAGE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        check_message_id(self.message_id)?;
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .string("message_id", self.message_id)
            .finish())
    }
}

impl Task for PinMessage<'_> {
    fn label(&self) -> &'static str {
        LABEL_PIN_MESSAGE
    }

    fn queue_name(&self) -> String {
        PIN_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        check_message_id(self.message_id)?;
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .string("message_id", self.message_id)
            .int("pinned_message_state", i64::from(self.pinned))
            .finish())
    }
}

impl Task for AcceptMessageRequest {
    fn label(&self) -> &'static str {
        LABEL_ACCEPT_REQUEST
    }

    fn queue_name(&self) -> String {
        ACCEPT_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_key)?;
        Ok(JsonObject::new()
            .int("thread_key", self.thread_key)
            .int("sync_group", sync_group(self.encrypted))
            .null("ig_folder")
            .finish())
    }
}

impl Task for SetUserBlock<'_> {
    fn label(&self) -> &'static str {
        LABEL_BLOCK_USER
    }

    fn queue_name(&self) -> String {
        BLOCK_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.contact_id <= 0 {
            return Err(RequestError::InvalidField("blockee_id"));
        }
        if self.request_id.is_empty() {
            return Err(RequestError::InvalidField("request_id"));
        }
        Ok(JsonObject::new()
            .int("blockee_id", self.contact_id)
            .string("request_id", self.request_id)
            .raw("is_messenger_note_block", "false")
            .int("user_block_action", i64::from(self.block))
            .finish())
    }
}

impl Task for SetUserRestriction<'_> {
    fn label(&self) -> &'static str {
        LABEL_RESTRICT_USER
    }

    fn queue_name(&self) -> String {
        RESTRICT_QUEUE.to_owned()
    }

    fn payload(&self) -> Result<String, RequestError> {
        if self.contact_id <= 0 {
            return Err(RequestError::InvalidField("restrictee_id"));
        }
        if self.request_id.is_empty() {
            return Err(RequestError::InvalidField("request_id"));
        }
        Ok(JsonObject::new()
            .int("restrictee_id", self.contact_id)
            .string("request_id", self.request_id)
            .int("messenger_restrict_action", i64::from(!self.restrict))
            .finish())
    }
}

impl Task for CreateGroup<'_> {
    fn label(&self) -> &'static str {
        LABEL_CREATE_GROUP
    }

    fn queue_name(&self) -> String {
        self.thread_id.to_string()
    }

    fn payload(&self) -> Result<String, RequestError> {
        check_thread(self.thread_id)?;
        if !valid_members(self.participants, MIN_GROUP_OTHERS) {
            return Err(RequestError::InvalidField("participants"));
        }
        if self.otid <= 0 {
            return Err(RequestError::InvalidField("otid"));
        }
        let send = JsonObject::new()
            .int("thread_id", self.thread_id)
            .string("otid", &self.otid.to_string())
            .int("source", 0)
            .int("send_type", GROUP_SEND_TYPE)
            .finish();
        Ok(JsonObject::new()
            .raw("participants", &id_list(self.participants))
            .raw("send_payload", &send)
            .finish())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::task::TaskBatch;

    // Synthetic values only.
    const THREAD: i64 = 800_000_000_000_001;
    const A: i64 = 900_000_000_000_007;
    const B: i64 = 900_000_000_000_008;

    fn parts(task: &dyn Task) -> (&'static str, String, String) {
        (task.label(), task.queue_name(), task.payload().unwrap())
    }

    #[test]
    fn gateway_manage_tasks_exact_json() {
        let thread = THREAD.to_string();
        assert_eq!(
            parts(&RenameThread {
                thread_key: THREAD,
                name: "Trip \"A\""
            }),
            (
                "32",
                thread.clone(),
                r#"{"thread_key":800000000000001,"thread_name":"Trip \"A\"","sync_group":1}"#
                    .into()
            )
        );
        assert_eq!(
            parts(&AddParticipants {
                thread_key: THREAD,
                contact_ids: &[A, B]
            }),
            (
                "23",
                thread.clone(),
                concat!(
                    r#"{"thread_key":800000000000001,"#,
                    r#""contact_ids":[900000000000007,900000000000008],"sync_group":1}"#
                )
                .into()
            )
        );
        assert_eq!(
            parts(&RemoveParticipant {
                thread_key: THREAD,
                contact_id: A
            }),
            (
                "140",
                "remove_participant_v2".into(),
                r#"{"thread_id":800000000000001,"contact_id":900000000000007}"#.into()
            )
        );
        assert_eq!(
            parts(&DeleteThread { thread_key: THREAD }),
            (
                "146",
                thread.clone(),
                r#"{"thread_key":800000000000001,"remove_type":0,"sync_group":1}"#.into()
            )
        );
        for (expire, wire) in [(-1, "-1"), (0, "0"), (1_797_638_400_000, "1797638400000")] {
            assert_eq!(
                parts(&MuteThread {
                    thread_key: THREAD,
                    expire_time_ms: expire
                }),
                (
                    "144",
                    thread.clone(),
                    format!(
                        r#"{{"thread_key":800000000000001,"mailbox_type":0,"mute_expire_time_ms":{wire},"sync_group":1}}"#
                    )
                )
            );
        }
        assert_eq!(
            parts(&CreateGroup {
                participants: &[A, B],
                thread_id: 7_539_841_931_673_600_042,
                otid: 7_539_841_931_673_604_138,
            }),
            (
                "130",
                "7539841931673600042".into(),
                concat!(
                    r#"{"participants":[900000000000007,900000000000008],"#,
                    r#""send_payload":{"thread_id":7539841931673600042,"#,
                    r#""otid":"7539841931673604138","source":0,"send_type":8}}"#
                )
                .into()
            )
        );
    }

    #[test]
    fn gateway_nickname_exact_json_and_bounds() {
        let task = |thread_key, contact_id, nickname| SetNickname {
            encrypted: false,
            thread_key,
            contact_id,
            nickname,
        };
        for (name, wire) in [("Sam \"B\"", r#""Sam \"B\"""#), ("", r#""""#)] {
            assert_eq!(
                parts(&task(THREAD, A, name)),
                (
                    "44",
                    "thread_participant_nickname".into(),
                    format!(
                        r#"{{"thread_key":"800000000000001","contact_id":"900000000000007","nickname":{wire},"sync_group":1}}"#
                    )
                )
            );
        }
        let long = "é".repeat(MAX_NICKNAME_CHARS + 1);
        for bad in [task(0, A, "a"), task(THREAD, 0, "a"), task(THREAD, A, " "), task(THREAD, A, "a\nb"), task(THREAD, A, &long)] {
            assert!(bad.payload().is_err());
        }
        let shown = format!("{:?}", task(THREAD, A, "Secret"));
        assert!(!shown.contains("8000000") && !shown.contains("Secret"), "{shown}");
    }

    #[test]
    fn gateway_quick_emoji_exact_json_and_bounds() {
        let task = |thread_key, emoji| SetQuickEmoji { thread_key, emoji, encrypted: false };
        assert_eq!(
            parts(&task(THREAD, "👍🏽")),
            (
                "100003",
                "thread_quick_reaction".into(),
                r#"{"thread_key":800000000000001,"custom_emoji":"👍🏽","sync_group":1}"#.into()
            )
        );
        let long = "🌱".repeat(17);
        for bad in [
            task(0, "👍"),
            task(-1, "👍"),
            task(THREAD, ""),
            task(THREAD, "a"),
            task(THREAD, "ok"),
            task(THREAD, "👍 "),
            task(THREAD, "👍\n"),
            task(THREAD, "👍x"),
            task(THREAD, &long),
        ] {
            assert!(bad.payload().is_err());
        }
        let longest = "🌱".repeat(16);
        assert!(task(THREAD, &longest).payload().is_ok());
        let shown = format!("{:?}", task(THREAD, "🌱"));
        assert!(!shown.contains("8000000") && !shown.contains('🌱'), "{shown}");
    }

    #[test]
    fn gateway_thread_image_exact_json_and_bounds() {
        let task = |thread_key, image_id| SetThreadImage { thread_key, image_id };
        assert_eq!(
            parts(&task(THREAD, A)),
            (
                "37",
                "thread_image".into(),
                r#"{"thread_key":800000000000001,"image_id":900000000000007,"sync_group":1}"#
                    .into()
            )
        );
        for (thread_key, image_id) in [(0, A), (-1, A), (THREAD, 0), (THREAD, -1)] {
            assert!(task(thread_key, image_id).payload().is_err());
        }
        let shown = format!("{:?}", task(THREAD, A));
        assert!(!shown.contains("8000000") && !shown.contains("9000000"), "{shown}");
    }

    #[test]
    fn gateway_thread_theme_exact_json_and_bounds() {
        let task = |thread_key, theme_id| SetThreadTheme { thread_key, theme_id, encrypted: false };
        assert_eq!(
            parts(&task(THREAD, A)),
            (
                "43",
                "thread_theme".into(),
                r#"{"thread_key":800000000000001,"theme_fbid":900000000000007,"source":null,"sync_group":1,"payload":null}"#.into()
            )
        );
        for (thread_key, theme_id) in [(0, A), (-1, A), (THREAD, 0), (THREAD, -1)] {
            assert!(task(thread_key, theme_id).payload().is_err());
        }
        let shown = format!("{:?}", task(THREAD, A));
        assert!(!shown.contains("8000000") && !shown.contains("9000000"), "{shown}");
    }

    #[test]
    fn gateway_pin_message_exact_json() {
        let task = |thread_key, message_id, pinned| PinMessage { thread_key, message_id, pinned };
        for (pinned, state) in [(true, 1), (false, 0)] {
            assert_eq!(
                parts(&task(THREAD, "mid.$synthetic\"1", pinned)),
                (
                    "751",
                    "set_pinned_message_search".into(),
                    format!(
                        r#"{{"thread_key":800000000000001,"message_id":"mid.$synthetic\"1","pinned_message_state":{state}}}"#
                    )
                )
            );
        }
        for (thread_key, message_id) in [(0, "mid"), (-1, "mid"), (THREAD, ""), (THREAD, "a\n")] {
            assert!(task(thread_key, message_id, true).payload().is_err());
        }
        let shown = format!("{:?}", task(THREAD, "mid.$secret", true));
        assert!(!shown.contains("8000000") && !shown.contains("secret"), "{shown}");
    }

    #[test]
    fn gateway_remove_message_exact_json() {
        let task = |thread_key, message_id| RemoveMessage {
            thread_key,
            message_id,
        };
        assert_eq!(
            parts(&task(THREAD, "mid.$synthetic\"1")),
            (
                "155",
                "155".into(),
                r#"{"thread_key":800000000000001,"message_id":"mid.$synthetic\"1"}"#.into()
            )
        );
        for (thread_key, message_id) in [(0, "mid"), (-1, "mid"), (THREAD, "")] {
            assert!(task(thread_key, message_id).payload().is_err());
        }
        let shown = format!("{:?}", task(THREAD, "mid.$secret"));
        assert!(!shown.contains("8000000") && !shown.contains("secret"), "{shown}");
    }

    #[test]
    fn gateway_restrict_exact_json() {
        let task = |contact_id, restrict| SetUserRestriction { contact_id, restrict, request_id: "r-1" };
        assert_eq!(
            parts(&task(A, true)),
            (
                "367",
                "messenger_restrict".into(),
                r#"{"restrictee_id":900000000000007,"request_id":"r-1","messenger_restrict_action":0}"#.into()
            )
        );
        assert_eq!(
            task(A, false).payload().unwrap(),
            r#"{"restrictee_id":900000000000007,"request_id":"r-1","messenger_restrict_action":1}"#
        );
        for contact in [0, -1] {
            assert!(task(contact, true).payload().is_err());
        }
        assert!(SetUserRestriction { contact_id: A, restrict: true, request_id: "" }.payload().is_err());
        assert!(!format!("{:?}", task(A, true)).contains("9000000"));
    }

    #[test]
    fn gateway_accept_and_block_exact_json() {
        for (encrypted, group) in [(false, 1), (true, 95)] {
            assert_eq!(
                parts(&AcceptMessageRequest {
                    thread_key: THREAD,
                    encrypted
                }),
                (
                    "66",
                    "message_request".into(),
                    format!(
                        r#"{{"thread_key":800000000000001,"sync_group":{group},"ig_folder":null}}"#
                    )
                )
            );
        }
        for (block, action) in [(true, 1), (false, 0)] {
            assert_eq!(
                parts(&SetUserBlock {
                    contact_id: A,
                    block,
                    request_id: "synthetic-request"
                }),
                (
                    "334",
                    "native_sync_block".into(),
                    format!(
                        r#"{{"blockee_id":900000000000007,"request_id":"synthetic-request","is_messenger_note_block":false,"user_block_action":{action}}}"#
                    )
                )
            );
        }
        assert!(
            AcceptMessageRequest {
                thread_key: 0,
                encrypted: false
            }
            .payload()
            .is_err()
        );
        for (contact_id, request_id) in [(0, "r"), (-1, "r"), (1, "")] {
            let task = SetUserBlock {
                contact_id,
                block: true,
                request_id,
            };
            assert!(task.payload().is_err());
        }
        let shown = format!(
            "{:?} {:?}",
            AcceptMessageRequest {
                thread_key: THREAD,
                encrypted: true
            },
            SetUserBlock {
                contact_id: A,
                block: true,
                request_id: "synthetic-request"
            }
        );
        assert!(!shown.contains("8000000") && !shown.contains("9000000"));
    }

    #[test]
    fn gateway_manage_tasks_bound_names_members_and_ids() {
        let rename = |key, name: &str| {
            RenameThread {
                thread_key: key,
                name,
            }
            .payload()
        };
        let long = "é".repeat(MAX_GROUP_NAME_CHARS);
        assert!(rename(1, &long).is_ok());
        for bad in ["", "  ", "a\nb", "a\u{0}", &(long.clone() + "é")] {
            assert!(rename(1, bad).is_err(), "{bad:?}");
        }
        assert!(rename(0, "a").is_err());

        let many: Vec<i64> = (1..=MAX_ADDED_MEMBERS as i64 + 1).collect();
        assert!(valid_members(&many[..MAX_ADDED_MEMBERS], 1));
        for bad in [&[][..], &[0], &[-1], &[5, 5], &many] {
            let task = AddParticipants {
                thread_key: 1,
                contact_ids: bad,
            };
            assert!(task.payload().is_err(), "{}", bad.len());
        }
        let group = |participants: &[i64], thread_id, otid| {
            CreateGroup {
                participants,
                thread_id,
                otid,
            }
            .payload()
        };
        assert!(group(&[1, 2], 3, 4).is_ok());
        assert!(group(&[1], 3, 4).is_err());
        assert!(group(&[1, 1], 3, 4).is_err());
        assert!(group(&[1, 2], 0, 4).is_err());
        assert!(group(&[1, 2], 3, 0).is_err());
        assert!(
            RemoveParticipant {
                thread_key: 1,
                contact_id: 0
            }
            .payload()
            .is_err()
        );
        assert!(DeleteThread { thread_key: -1 }.payload().is_err());
        assert!(
            MuteThread {
                thread_key: 1,
                expire_time_ms: -2
            }
            .payload()
            .is_err()
        );
    }

    #[test]
    fn gateway_manage_tasks_keep_names_and_ids_out_of_debug() {
        let rename = RenameThread {
            thread_key: THREAD,
            name: "Secret plan",
        };
        let group = CreateGroup {
            participants: &[A, B],
            thread_id: THREAD,
            otid: THREAD,
        };
        let mut batch = TaskBatch::new();
        batch.push(&rename, 0).unwrap();
        batch.push(&group, 1).unwrap();
        let shown = format!(
            "{rename:?} {group:?} {batch:?} {:?} {:?} {:?} {:?}",
            AddParticipants {
                thread_key: THREAD,
                contact_ids: &[A]
            },
            RemoveParticipant {
                thread_key: THREAD,
                contact_id: A
            },
            DeleteThread { thread_key: THREAD },
            MuteThread {
                thread_key: THREAD,
                expire_time_ms: 0
            },
        );
        for private in ["Secret", "8000000", "9000000"] {
            assert!(!shown.contains(private), "{private}");
        }
    }

    #[test]
    fn an_encrypted_chats_settings_differ_in_their_sync_group_alone() {
        let settings = |encrypted| {
            [
                SetNickname { thread_key: THREAD, contact_id: A, nickname: "Sam", encrypted }.payload(),
                SetQuickEmoji { thread_key: THREAD, emoji: "\u{1f44d}", encrypted }.payload(),
                SetThreadTheme { thread_key: THREAD, theme_id: B, encrypted }.payload(),
            ]
            .map(Result::unwrap)
        };
        let plain = settings(false);
        assert_eq!(
            plain,
            [
                r#"{"thread_key":"800000000000001","contact_id":"900000000000007","nickname":"Sam","sync_group":1}"#,
                "{\"thread_key\":800000000000001,\"custom_emoji\":\"\u{1f44d}\",\"sync_group\":1}",
                r#"{"thread_key":800000000000001,"theme_fbid":900000000000008,"source":null,"sync_group":1,"payload":null}"#,
            ]
        );
        assert_eq!(
            settings(true),
            plain.map(|bytes| bytes.replace(r#""sync_group":1"#, r#""sync_group":95"#))
        );
    }
}
