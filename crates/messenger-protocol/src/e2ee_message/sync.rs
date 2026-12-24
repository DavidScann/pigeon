//! Deletions one of the account's devices tells its other devices about:
//! `Armadillo.payload (1).applicationData (2).metadataSync (1).actions (2)`.
//!
//! These delete data, so only the field numbers two public schemas agree on are used:
//! whatsmeow's `waArmadilloApplication/WAArmadilloApplication.proto` (commit 64f7de68, cited in
//! reports/R38) and facebook/messaging_schemas `armadillo_application.proto` (commit 01740541,
//! cited in reports/R27).
//! - `MetadataSyncAction`: `chatAction = 101`, `messageAction = 102`.
//! - `SyncChatAction`: `chatID = 1`, `chatDelete = 102 { messageRange = 1 { lastMessageTimestamp = 1 } }`.
//! - `SyncMessageAction`: `key = 1`, `messageDelete = 101 {}`.
//!
//! Archive, read and every other action are not read. Unverified against a live account.
//!
//! `Debug` hides every ID.

use core::fmt;

use super::common::{MessageKey, SubProtocolRef, decode_message_key};
use super::share::{ARMADILLO_APPLICATION_VERSION, member, oneof};
use super::wire::{Reader, WireError};

/// One deletion. A chat is named by its JID.
#[derive(Clone, PartialEq, Eq)]
pub enum SyncAction {
    /// `messageAction { key, messageDelete {} }`: delete one message for the account.
    DeleteMessage(MessageKey),
    /// `chatAction { chatID, chatDelete { messageRange { lastMessageTimestamp } } }`: delete the
    /// chat's messages up to that time, in seconds.
    DeleteChat { chat_id: String, last_message_timestamp: i64 },
}

impl fmt::Debug for SyncAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeleteMessage(key) => f.debug_tuple("DeleteMessage").field(key).finish(),
            Self::DeleteChat { .. } => f.write_str("DeleteChat"),
        }
    }
}

/// The deletions inside an armadillo sub-protocol message. `None` for any other armadillo content,
/// another version, or bytes that do not parse in full.
pub(super) fn decode<'a>(parent: &Reader<'a>, sub: SubProtocolRef<'a>) -> Option<Vec<SyncAction>> {
    if sub.version != Some(ARMADILLO_APPLICATION_VERSION) {
        return None;
    }
    let mut root = parent.child(sub.payload).ok()?;
    let mut payload = member(&mut root, 1)?;
    let mut data = oneof(&mut payload, 2)?;
    let mut sync = oneof(&mut data, 1)?;
    actions(&mut sync).ok()
}

fn actions(r: &mut Reader<'_>) -> Result<Vec<SyncAction>, WireError> {
    let mut out = Vec::new();
    let mut seen = 0;
    while let Some(f) = r.next_field()? {
        if f.number == 2 {
            r.check_repeated(2, seen)?;
            seen += 1;
            out.extend(action(&mut f.nested(r)?)?);
        }
    }
    Ok(out)
}

/// `MetadataSyncAction.actionType` is a oneof of 101 to 104: the last one stands.
fn action(r: &mut Reader<'_>) -> Result<Option<SyncAction>, WireError> {
    let mut found = None;
    while let Some(f) = r.next_field()? {
        match f.number {
            101 => found = chat_action(&mut f.nested(r)?)?,
            102 => found = message_action(&mut f.nested(r)?)?,
            103 | 104 => found = None,
            _ => {}
        }
    }
    Ok(found)
}

fn chat_action(r: &mut Reader<'_>) -> Result<Option<SyncAction>, WireError> {
    let (mut chat_id, mut through) = (None, None);
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => chat_id = Some(f.owned_string()?),
            102 => through = last_message_timestamp(&mut f.nested(r)?)?,
            101 | 103 => through = None,
            _ => {}
        }
    }
    Ok(match (chat_id, through) {
        (Some(chat_id), Some(last_message_timestamp)) if !chat_id.is_empty() && last_message_timestamp > 0 => {
            Some(SyncAction::DeleteChat { chat_id, last_message_timestamp })
        }
        _ => None,
    })
}

/// `ActionChatDelete.messageRange.lastMessageTimestamp`. A range that names none deletes nothing.
fn last_message_timestamp(r: &mut Reader<'_>) -> Result<Option<i64>, WireError> {
    let mut out = None;
    while let Some(f) = r.next_field()? {
        if f.number == 1 {
            let mut range = f.nested(r)?;
            while let Some(value) = range.next_field()? {
                if value.number == 1 {
                    out = Some(value.int64()?);
                }
            }
        }
    }
    Ok(out)
}

fn message_action(r: &mut Reader<'_>) -> Result<Option<SyncAction>, WireError> {
    let (mut key, mut delete) = (None, false);
    while let Some(f) = r.next_field()? {
        match f.number {
            1 => key = Some(decode_message_key(&mut f.nested(r)?)?),
            101 => {
                f.bytes()?;
                delete = true;
            }
            _ => {}
        }
    }
    Ok(key
        .filter(|key| delete && key.id.as_deref().is_some_and(|id| !id.is_empty()))
        .map(SyncAction::DeleteMessage))
}

#[cfg(test)]
mod tests {
    use super::super::content::Content;
    use super::super::decode::decode_application_content;
    use super::super::encode::{EncodeError, FRANKING_KEY_LEN, encode_sync_application};
    use super::super::wire::Writer;
    use super::*;

    const KEY: [u8; FRANKING_KEY_LEN] = [7; FRANKING_KEY_LEN];

    fn message_key() -> MessageKey {
        MessageKey { remote_jid: Some("11@msgr".into()), from_me: Some(false), id: Some("42".into()), participant: None }
    }

    fn nest(field: u32, body: &Writer) -> Writer {
        let mut out = Writer::new();
        out.message(field, body);
        out
    }

    /// `MessageApplication` around hand-built `Armadillo` bytes.
    fn application(armadillo: &Writer, version: i32) -> Vec<u8> {
        let mut sub = Writer::new();
        sub.bytes(1, armadillo.as_slice()).int32(2, version);
        nest(1, &nest(4, &nest(7, &sub))).finish()
    }

    fn decoded(bytes: &[u8]) -> Content {
        decode_application_content(bytes).unwrap().1
    }

    /// The bytes of each form, spelled out, so that a changed number is seen.
    #[test]
    fn both_actions_are_written_with_the_schemas_numbers_and_read_back() {
        let message = SyncAction::DeleteMessage(message_key());
        let mut key = Writer::new();
        key.string(1, "11@msgr").boolean(2, false).string(3, "42");
        let mut body = Writer::new();
        body.message(1, &key).message(101, &Writer::new());
        let expected = nest(1, &nest(2, &nest(1, &nest(2, &nest(102, &body)))));
        let bytes = encode_sync_application(&message, &KEY).unwrap();
        assert_eq!(decoded(&bytes), Content::Sync(vec![message]));
        assert!(contains(&bytes, expected.as_slice()));

        let chat = SyncAction::DeleteChat { chat_id: "22@g.us".into(), last_message_timestamp: 1_700_000_001 };
        let mut range = Writer::new();
        range.uint64(1, 1_700_000_001);
        let mut body = Writer::new();
        body.string(1, "22@g.us").message(102, &nest(1, &range));
        let expected = nest(1, &nest(2, &nest(1, &nest(2, &nest(101, &body)))));
        let bytes = encode_sync_application(&chat, &KEY).unwrap();
        assert_eq!(decoded(&bytes), Content::Sync(vec![chat]));
        assert!(contains(&bytes, expected.as_slice()));
        // The franking key travels as with any other message.
        assert_eq!(decode_application_content(&bytes).unwrap().0.franking_key.as_deref(), Some(&KEY[..]));
    }

    fn contains(all: &[u8], part: &[u8]) -> bool {
        all.windows(part.len()).any(|window| window == part)
    }

    #[test]
    fn a_target_that_names_nothing_is_not_written() {
        for key in [MessageKey { id: None, ..message_key() }, MessageKey { id: Some(String::new()), ..message_key() },
            MessageKey { remote_jid: None, ..message_key() }, MessageKey { from_me: None, ..message_key() }] {
            assert_eq!(encode_sync_application(&SyncAction::DeleteMessage(key), &KEY), Err(EncodeError::EmptyTarget));
        }
        for (chat_id, last_message_timestamp) in [("", 5), ("11@msgr", 0), ("11@msgr", -5)] {
            let action = SyncAction::DeleteChat { chat_id: chat_id.into(), last_message_timestamp };
            assert_eq!(encode_sync_application(&action, &KEY), Err(EncodeError::EmptyTarget));
        }
    }

    /// Archive and read are other members of the same oneof, and they delete nothing. Neither does a
    /// delete without its parts, another application data kind, or another version.
    #[test]
    fn nothing_but_a_whole_deletion_is_read_as_one() {
        let mut range = Writer::new();
        range.uint64(1, 1_700_000_000);
        let chat = |member: u32| {
            let mut body = Writer::new();
            body.string(1, "11@msgr").message(member, &nest(1, &range));
            nest(101, &body)
        };
        let mut key = Writer::new();
        key.string(1, "11@msgr").boolean(2, true).string(3, "42");
        let mut no_delete = Writer::new();
        no_delete.message(1, &key);
        let mut no_range = Writer::new();
        no_range.string(1, "11@msgr").message(102, &Writer::new());
        let mut no_chat = Writer::new();
        no_chat.message(102, &nest(1, &range));
        // A later member of the oneof replaces the delete.
        let mut replaced = Writer::new();
        replaced.string(1, "11@msgr").message(102, &nest(1, &range)).message(101, &Writer::new());
        for action in [chat(101), chat(103), nest(102, &no_delete), nest(101, &no_range), nest(101, &no_chat),
            nest(101, &replaced), nest(103, &no_delete)] {
            let armadillo = nest(1, &nest(2, &nest(1, &nest(2, &action))));
            assert_eq!(decoded(&application(&armadillo, 1)), Content::Sync(Vec::new()));
        }
        let armadillo = nest(1, &nest(2, &nest(1, &nest(2, &chat(102)))));
        assert!(matches!(decoded(&application(&armadillo, 1)), Content::Sync(actions) if actions.len() == 1));
        let unsupported = Content::Unsupported("armadillo");
        assert_eq!(decoded(&application(&armadillo, 2)), unsupported);
        // Field 1 is not where the actions are, and other application data is not a sync.
        let wrong_field = nest(1, &nest(2, &nest(1, &nest(1, &chat(102)))));
        assert_eq!(decoded(&application(&wrong_field, 1)), Content::Sync(Vec::new()));
        let other_data = nest(1, &nest(2, &nest(2, &nest(2, &chat(102)))));
        assert_eq!(decoded(&application(&other_data, 1)), unsupported);
        // Cut anywhere, it is never a different deletion.
        let whole = encode_sync_application(&SyncAction::DeleteMessage(message_key()), &KEY).unwrap();
        for cut in 0..whole.len() {
            if let Ok((_, Content::Sync(actions))) = decode_application_content(&whole[..cut]) {
                assert!(actions.is_empty() || actions == [SyncAction::DeleteMessage(message_key())], "{cut}");
            }
        }
    }
}
