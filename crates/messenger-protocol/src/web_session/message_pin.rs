//! Pinning a message of an encrypted chat for everyone. It is a GraphQL change, not an encrypted
//! message, and the chat learns of it from `setOrUnsetPinnedMessage` rows.
//!
//! **Unverified on a live account.** Document IDs, variables (`sendMessengerSetE2EEPinnedMessage`)
//! and answer fields are those of the web client's own bundles. The server rotates document IDs.
//! This module builds the request and reads its answer; it sends nothing.

use serde_json::json;

use super::catalog::{Query, answer_kind, data};

/// `FBMessengerThreadMutationsPinMessageV2Mutation`.
pub const PIN_DOC_ID: &str = "30188355697418640";
/// `FBMessengerThreadMutationsUnpinMessageV2Mutation`.
pub const UNPIN_DOC_ID: &str = "29797989069860162";
const PIN_FIELD: &str = "messenger_pin_message_v2";
/// Unpinning answers under another name than pinning.
const UNPIN_FIELD: &str = "xfb_messenger_unpin_message_v2";

/// The change. `message` is the encrypted message's offline threading ID; `None` for anything else.
pub fn change(thread_key: i64, message: &str, pinned: bool) -> Option<Query> {
    if thread_key <= 0
        || message.is_empty()
        || message.len() > 32
        || !message.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let (doc_id, name) = if pinned {
        (PIN_DOC_ID, "FBMessengerThreadMutationsPinMessageV2Mutation")
    } else {
        (UNPIN_DOC_ID, "FBMessengerThreadMutationsUnpinMessageV2Mutation")
    };
    Some(Query::new(
        doc_id,
        name,
        json!({"input": {"message_id": message, "thread_id": thread_key.to_string()}}),
    ))
}

/// What the change answered: `true` when the server says it did it, `false` when it answered
/// without doing so, `None` for an answer that cannot be read, after which it may have happened.
pub fn parse_change(body: &[u8], pinned: bool) -> Option<bool> {
    let field = if pinned { PIN_FIELD } else { UNPIN_FIELD };
    match answer_kind(body) {
        "data" => Some(data(body)?.0.get(field).is_some_and(serde_json::Value::is_object)),
        "errors" | "empty data" | "no data" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn answer(body: Value) -> Vec<u8> {
        format!("for (;;);{body}").into_bytes()
    }

    #[test]
    fn the_change_is_what_the_web_client_sends() {
        for (pinned, doc, name) in [
            (true, "30188355697418640", "FBMessengerThreadMutationsPinMessageV2Mutation"),
            (false, "29797989069860162", "FBMessengerThreadMutationsUnpinMessageV2Mutation"),
        ] {
            let query = change(800_000_000_000_001, "7000000000000000001", pinned).unwrap();
            assert_eq!((query.doc_id, query.friendly_name), (doc, name));
            assert_eq!(
                serde_json::from_str::<Value>(&query.variables).unwrap(),
                json!({"input": {"message_id": "7000000000000000001", "thread_id": "800000000000001"}})
            );
        }
    }

    #[test]
    fn only_an_offline_threading_id_of_a_real_chat_is_named() {
        let long = "1".repeat(33);
        for message in ["", "mid.$plain", "12a", " 1", long.as_str()] {
            assert!(change(5, message, true).is_none(), "{message:?}");
        }
        assert!(change(0, "1", true).is_none());
    }

    #[test]
    fn only_the_fields_own_answer_confirms() {
        let done = |field: &str| answer(json!({"data": {field: {"client_mutation_id": null}}}));
        assert_eq!(parse_change(&done("messenger_pin_message_v2"), true), Some(true));
        assert_eq!(parse_change(&done("xfb_messenger_unpin_message_v2"), false), Some(true));
        // The other change's answer is not this one's.
        assert_eq!(parse_change(&done("messenger_pin_message_v2"), false), Some(false));
        for refused in [
            json!({"data": {"messenger_pin_message_v2": null}}),
            json!({"data": {}}),
            json!({"data": null}),
            json!({"data": null, "errors": [{"message": "secret words"}]}),
            json!({"errors": [{"message": "secret words"}]}),
            json!({"error": 1357001}),
        ] {
            assert_eq!(parse_change(&answer(refused), true), Some(false));
        }
        for unreadable in [&b"not json"[..], b"", b"<html></html>"] {
            assert_eq!(parse_change(unreadable, true), None);
        }
    }
}
