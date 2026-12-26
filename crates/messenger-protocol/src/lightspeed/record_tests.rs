//! Typed record tests over synthetic step trees. IDs, names, text and URLs
//! are invented.

use super::*;
use serde_json::{Value as Json, json};

const THREAD: i64 = 100_000_000_000_001;
const PEER: i64 = 200_000_000_000_002;
const VIEWER: i64 = 200_000_000_000_003;
const OTID: &str = "7000000000000000001";
const MID: &str = "mid.$synthetic0001";
const T0: i64 = 1_700_000_000_000;

fn int(value: i64) -> Json {
    json!([19, value.to_string()])
}

fn call(name: &str, args: Vec<Json>) -> Json {
    let mut step = vec![json!(5), json!(name)];
    step.extend(args);
    Json::Array(step)
}

fn block(members: Vec<Json>) -> Json {
    let mut step = vec![json!(1)];
    step.extend(members);
    Json::Array(step)
}

/// `len` undefined arguments, with the given positions filled in.
fn row(len: usize, fields: &[(usize, Json)]) -> Vec<Json> {
    let mut args = vec![json!([9]); len];
    for (index, value) in fields {
        args[*index] = value.clone();
    }
    args
}

fn called_names(node: &Json, out: &mut Vec<String>) {
    if let Json::Array(items) = node {
        if items.first().and_then(Json::as_u64) == Some(5)
            && let Some(name) = items.get(1).and_then(Json::as_str)
        {
            out.push(name.to_owned());
        }
        for item in items {
            called_names(item, out);
        }
    }
}

/// Decode as a socket payload would arrive, declaring every called name.
fn decode(tree: Json) -> LightSpeedResponse {
    let mut declared = Vec::new();
    called_names(&tree, &mut declared);
    let payload = json!({"name": null, "step": tree}).to_string();
    decode_payload(&payload, &declared).expect("tree decodes")
}

fn one(name: &str, args: Vec<Json>) -> Result<Record, RecordError> {
    let response = decode(block(vec![call(name, args)]));
    assert_eq!(response.calls.len(), 1);
    Record::from_call(&response.calls[0])
}

fn thread_row(len: usize, unread_at: Option<usize>) -> Vec<Json> {
    let mut fields = vec![
        (0, int(T0 + 500)),
        (1, int(T0)),
        (2, json!("See you at the crag")),
        (3, json!("Climbing club")),
        (4, json!("https://example.invalid/thread.jpg")),
        (7, int(THREAD)),
        (9, int(2)),
        (10, json!("inbox")),
    ];
    if let Some(index) = unread_at {
        fields.push((index, int(3)));
    }
    row(len, &fields)
}

#[test]
fn delete_then_insert_thread_maps_inbox_fields() {
    let Record::Thread(thread) = one("deleteThenInsertThread", thread_row(90, Some(89))).unwrap()
    else {
        panic!("thread expected")
    };
    assert_eq!(thread.source, ThreadSource::DeleteThenInsert);
    assert_eq!(thread.thread_key, THREAD);
    assert_eq!(thread.thread_type, Some(ThreadType::GROUP));
    assert_eq!(thread.name.as_deref(), Some("Climbing club"));
    assert_eq!(thread.snippet.as_deref(), Some("See you at the crag"));
    assert_eq!(
        thread.picture_url.as_deref(),
        Some("https://example.invalid/thread.jpg")
    );
    assert_eq!(thread.last_activity_ms, Some(T0 + 500));
    assert_eq!(thread.last_read_watermark_ms, Some(T0));
    assert_eq!(thread.folder.as_deref(), Some("inbox"));
    assert_eq!(thread.unread_count, Some(3));
    assert_eq!(thread.unread(), Some(true));
    assert_eq!(thread.encryption(), ThreadEncryption::NotEncrypted);
}

/// An invented opaque ARGB value; the tests care about position, not about a real palette.
const BUBBLE: i64 = 0xFF12_34AB;

fn color_of(name: &str, args: Vec<Json>) -> Option<i64> {
    let Record::Thread(thread) = one(name, args).unwrap() else {
        panic!("thread expected")
    };
    thread.outgoing_bubble_color
}

#[test]
fn thread_theme_id_is_read_at_each_procedures_own_position_and_leniently() {
    const THEME: i64 = 196_241_301_102_133;
    for (name, index) in [("deleteThenInsertThread", 34), ("updateOrInsertThread", 38)] {
        for (value, expected) in [
            (int(THEME), Some(THEME)),
            (Json::Null, None),
            (int(0), None),
            (int(-5), None),
            (json!("blue"), None),
        ] {
            let mut args = thread_row(90, None);
            args[index] = value;
            let Record::Thread(t) = one(name, args).unwrap() else {
                panic!("thread expected")
            };
            assert_eq!(t.theme_id, expected);
        }
    }
    let Record::Thread(short) = one("deleteThenInsertThread", thread_row(20, None)).unwrap() else {
        panic!("thread expected")
    };
    assert_eq!(short.theme_id, None);
}

#[test]
fn optional_chat_emoji_distinguishes_absent_clear_and_custom_choice() {
    for (name,index) in [("deleteThenInsertThread",31),("updateOrInsertThread",35)] {
        for (value,expected) in [
            (json!([9]),None),(Json::Null,Some(None)),(json!(""),Some(None)),
            (json!("👍🏽"),Some(Some("👍🏽".to_owned()))),
            (json!("👩‍💻"),Some(Some("👩‍💻".to_owned()))),
            (int(123),None),(json!("💬".repeat(20)),None),(json!("🌱\n"),None)
        ] {
            let mut args=thread_row(90,None);
            args[index]=value;
            let Record::Thread(t)=one(name,args).unwrap() else {panic!()};
            assert_eq!(t.custom_emoji,expected);
            assert!(!format!("{t:?}").contains("👍"));
        }
    }
}

#[test]
fn thread_outgoing_bubble_color_is_read_at_each_procedures_own_position() {
    let mut delete = thread_row(90, Some(89));
    delete[33] = int(BUBBLE);
    assert_eq!(color_of("deleteThenInsertThread", delete), Some(BUBBLE));

    let mut update = thread_row(112, None);
    update[37] = int(BUBBLE);
    assert_eq!(color_of("updateOrInsertThread", update), Some(BUBBLE));

    // The other procedure's position is not read, so a neighbouring column cannot leak in.
    let mut delete_wrong = thread_row(90, Some(89));
    delete_wrong[37] = int(BUBBLE);
    assert_eq!(color_of("deleteThenInsertThread", delete_wrong), None);
    let mut update_wrong = thread_row(112, None);
    update_wrong[33] = int(BUBBLE);
    assert_eq!(color_of("updateOrInsertThread", update_wrong), None);
}

#[test]
fn thread_outgoing_bubble_color_reads_absent_when_missing_null_or_not_an_integer() {
    // Short rows still decode: the column is a tail field.
    assert_eq!(color_of("deleteThenInsertThread", thread_row(11, None)), None);
    assert_eq!(color_of("updateOrInsertThread", thread_row(12, None)), None);
    // Null and a string must not fail the thread, which carries the inbox row.
    let mut null = thread_row(90, Some(89));
    null[33] = Json::Null;
    assert_eq!(color_of("deleteThenInsertThread", null), None);
    let mut text = thread_row(90, Some(89));
    text[33] = json!("blue");
    assert_eq!(color_of("deleteThenInsertThread", text), None);
    let mut zero = thread_row(90, Some(89));
    zero[33] = int(0);
    assert_eq!(color_of("deleteThenInsertThread", zero), Some(0));
}

#[test]
fn thread_unread_count_is_a_tail_field_and_watermarks_decide_unread() {
    let Record::Thread(thread) = one("deleteThenInsertThread", thread_row(11, None)).unwrap()
    else {
        panic!()
    };
    assert_eq!(thread.unread_count, None);
    assert_eq!(thread.unread(), Some(true));

    let read = row(11, &[(0, int(T0)), (1, int(T0)), (7, int(THREAD))]);
    let Record::Thread(thread) = one("deleteThenInsertThread", read).unwrap() else {
        panic!()
    };
    assert_eq!(thread.unread(), Some(false));

    let count_only = row(90, &[(7, int(THREAD)), (89, int(0))]);
    let Record::Thread(thread) = one("deleteThenInsertThread", count_only).unwrap() else {
        panic!()
    };
    assert_eq!(thread.unread(), Some(false));
    assert_eq!(thread.encryption(), ThreadEncryption::Unrecognized);

    let bare = row(11, &[(7, int(THREAD))]);
    let Record::Thread(thread) = one("deleteThenInsertThread", bare).unwrap() else {
        panic!()
    };
    assert_eq!(thread.unread(), None);
}

#[test]
fn update_or_insert_thread_has_no_unread_count_position() {
    let Record::Thread(thread) = one("updateOrInsertThread", thread_row(112, Some(89))).unwrap()
    else {
        panic!()
    };
    assert_eq!(thread.source, ThreadSource::UpdateOrInsert);
    assert_eq!(thread.thread_key, THREAD);
    assert_eq!(thread.name.as_deref(), Some("Climbing club"));
    assert_eq!(thread.unread_count, None);
}

#[test]
fn thread_types_classify_encryption() {
    for raw in [
        1, 2, 3, 4, 5, 6, 10, 11, 14, 17, 26, 101, 102, 150, 155, 200, 201,
    ] {
        assert_eq!(
            ThreadType(raw).encryption(),
            ThreadEncryption::NotEncrypted,
            "{raw}"
        );
    }
    for raw in [7, 8, 13, 15, 16] {
        assert!(ThreadType(raw).is_end_to_end_encrypted(), "{raw}");
    }
    for raw in [0, 9, 12, 27, 100, 103, 149, 156, 199, 202, -1, i64::MAX] {
        assert_eq!(
            ThreadType(raw).encryption(),
            ThreadEncryption::Unrecognized,
            "{raw}"
        );
    }
    assert!(ThreadType::ENCRYPTED_ONE_TO_ONE.is_end_to_end_encrypted());
    assert!(!ThreadType::ONE_TO_ONE.is_end_to_end_encrypted());

    let encrypted = row(11, &[(7, int(THREAD)), (9, int(15))]);
    let Record::Thread(thread) = one("deleteThenInsertThread", encrypted).unwrap() else {
        panic!()
    };
    assert_eq!(thread.encryption(), ThreadEncryption::EndToEnd);
}

#[test]
fn verify_thread_exists_names_a_thread_and_its_type() {
    let args = row(
        6,
        &[
            (0, int(THREAD)),
            (1, int(16)),
            (2, json!("inbox")),
            (3, int(-1)),
            (4, int(1)),
            (5, int(95)),
        ],
    );
    let Record::ThreadVerified(identity) = one("verifyThreadExists", args).unwrap() else {
        panic!()
    };
    assert_eq!(identity.thread_key, THREAD);
    assert_eq!(identity.thread_type, Some(ThreadType::ENCRYPTED_GROUP));
    assert_eq!(identity.folder.as_deref(), Some("inbox"));
    assert_eq!(identity.parent_thread_key, Some(-1));
    assert_eq!(identity.sync_group, Some(95));
}

#[test]
fn thread_snippet_delete_and_encryption_move() {
    let args = row(
        7,
        &[
            (0, int(THREAD)),
            (1, json!("New snippet")),
            (2, json!(false)),
            (3, int(PEER)),
        ],
    );
    let Record::ThreadSnippet(snippet) = one("updateThreadSnippet", args).unwrap() else {
        panic!()
    };
    assert_eq!(snippet.thread_key, THREAD);
    assert_eq!(snippet.snippet.as_deref(), Some("New snippet"));
    assert!(!snippet.is_admin_snippet);
    assert_eq!(snippet.sender_id, Some(PEER));

    assert_eq!(
        one("deleteThread", vec![int(THREAD), json!(true)]),
        Ok(Record::ThreadDeleted { thread_key: THREAD })
    );
    assert_eq!(
        one("moveThreadToE2EECutoverFolder", vec![int(THREAD)]),
        Ok(Record::ThreadMovedToEncrypted { thread_key: THREAD })
    );
}

#[test]
fn folder_moves_name_the_thread_and_keep_extra_columns_out_of_debug() {
    let archived = one("moveThreadToArchivedFolder", vec![int(THREAD), json!("private-extra")]).unwrap();
    assert_eq!(archived, Record::ThreadArchived { thread_key: THREAD });
    let inbox = one("moveThreadToInboxAndUpdateParent", vec![int(THREAD), int(0), json!("private-extra")]).unwrap();
    assert_eq!(inbox, Record::ThreadMovedToInbox { thread_key: THREAD, parent_thread_key: Some(0) });
    assert!(!format!("{archived:?} {inbox:?}").contains("private-extra"));
    // The parent is optional; the thread key is the identity and is not.
    assert_eq!(
        one("moveThreadToInboxAndUpdateParent", vec![int(THREAD)]),
        Ok(Record::ThreadMovedToInbox { thread_key: THREAD, parent_thread_key: None })
    );
    assert!(one("moveThreadToArchivedFolder", vec![]).is_err());
    assert!(one("moveThreadToInboxAndUpdateParent", vec![json!("42")]).is_err());
}

fn message_row(len: usize, extra: &[(usize, Json)]) -> Vec<Json> {
    let mut fields = vec![
        (0, json!("Hello from a synthetic test")),
        (1, json!([9])),
        (2, int(60)),
        (3, int(THREAD)),
        (5, int(T0 + 10)),
        (6, int(T0 + 10)),
        (8, json!(MID)),
        (9, json!(OTID)),
        (10, int(PEER)),
        (12, json!(false)),
        (17, json!(false)),
    ];
    fields.extend_from_slice(extra);
    row(len, &fields)
}

#[test]
fn upsert_message_maps_plain_text_and_reply_flag() {
    let args = message_row(
        82,
        &[
            (23, json!("mid.$synthetic0000")),
            (24, int(1)),
            (25, int(1)),
        ],
    );
    let Record::Message(message) = one("upsertMessage", args).unwrap() else {
        panic!()
    };
    assert_eq!(message.source, MessageSource::Upsert);
    assert_eq!(message.thread_key, THREAD);
    assert_eq!(message.message_id, MID);
    assert_eq!(message.offline_threading_id.as_deref(), Some(OTID));
    assert_eq!(message.sender_id, Some(PEER));
    assert_eq!(message.timestamp_ms, Some(T0 + 10));
    assert_eq!(message.text.as_deref(), Some("Hello from a synthetic test"));
    assert!(message.is_reply());
    assert!(!message.has_attachments);
    assert!(!message.is_admin_message);
    assert!(!message.is_unsent);
}

#[test]
fn insert_message_with_a_sticker_has_attachments() {
    let args = message_row(
        81,
        &[
            (0, json!("")),
            (11, int(369_239_263_222_822)),
            (23, json!("")),
        ],
    );
    let Record::Message(message) = one("insertMessage", args).unwrap() else {
        panic!()
    };
    assert_eq!(message.source, MessageSource::Insert);
    assert_eq!(message.sticker_id, Some(369_239_263_222_822));
    assert!(message.has_attachments);
    assert!(!message.is_reply());
    assert_eq!(message.text.as_deref(), Some(""));
}

#[test]
fn every_message_row_variant_reads_the_mention_columns() {
    let columns = [
        (19, json!("0,6")),
        (20, json!("5,9")),
        (21, json!("100000000000002,900000000000001")),
        (22, json!("p,t")),
    ];
    for (name, len) in [("upsertMessage", 82), ("insertMessage", 81), ("deleteThenInsertMessage", 81)] {
        let Record::Message(message) = one(name, message_row(len, &columns)).unwrap() else {
            panic!("{name}")
        };
        let found: Vec<_> = message.mentions.iter().map(|m| (m.offset, m.length, m.everyone, m.id)).collect();
        assert_eq!(found, [(0, 5, false, 100000000000002), (6, 9, true, 900000000000001)], "{name}");
    }
    // Columns of another kind mention nobody and still keep the message.
    let wrong = [(19, int(1)), (20, json!(true)), (21, json!("1")), (22, json!("p"))];
    let Record::Message(message) = one("upsertMessage", message_row(82, &wrong)).unwrap() else {
        panic!()
    };
    assert!(message.mentions.is_empty());
    assert_eq!(message.text.as_deref(), Some("Hello from a synthetic test"));
}

fn held(name: &str, len: usize, size_at: usize, size: Json, extra: &[(usize, Json)]) -> Option<u8> {
    let mut fields = vec![(size_at, size)];
    fields.extend_from_slice(extra);
    let Record::Message(message) = one(name, message_row(len, &fields)).unwrap() else {
        panic!("{name}")
    };
    message.hot_emoji_size
}

#[test]
fn a_held_quick_reaction_keeps_its_size_from_the_documented_position() {
    let emoji = [(0, json!("👍"))];
    for size in 1..=3 {
        assert_eq!(held("upsertMessage", 82, 56, int(size), &emoji), Some(size as u8));
        assert_eq!(held("deleteThenInsertMessage", 80, 55, int(size), &emoji), Some(size as u8));
    }
    // The other variant's position says nothing.
    assert_eq!(held("upsertMessage", 82, 55, int(2), &emoji), None);
    assert_eq!(held("deleteThenInsertMessage", 80, 56, int(2), &emoji), None);
    // Absent, short rows and an insert row (position not established) have no size.
    assert_eq!(held("upsertMessage", 82, 56, json!([9]), &emoji), None);
    assert_eq!(held("upsertMessage", 57, 56, json!([9]), &emoji), None);
    assert_eq!(held("upsertMessage", 24, 23, json!([9]), &emoji), None);
    assert_eq!(held("insertMessage", 82, 56, int(2), &emoji), None);
    assert_eq!(held("insertMessage", 82, 55, int(2), &emoji), None);
    // The position does not disturb the edit count column.
    let Record::Message(m) = one("upsertMessage", message_row(82, &[(0, json!("👍")), (56, int(2)), (68, int(3))])).unwrap() else {
        panic!()
    };
    assert_eq!((m.hot_emoji_size, m.edit_count), (Some(2), Some(3)));
}

#[test]
fn a_held_size_outside_one_to_three_or_of_another_kind_is_no_size() {
    let emoji = [(0, json!("👍"))];
    for bad in [int(0), int(4), int(-1), int(256), int(257), int(i64::MAX), json!("2"), json!(true), json!([9]), json!(null)] {
        assert_eq!(held("upsertMessage", 82, 56, bad.clone(), &emoji), None, "{bad}");
        assert_eq!(held("deleteThenInsertMessage", 80, 55, bad, &emoji), None);
    }
}

#[test]
fn a_held_size_needs_text_of_a_few_emoji_and_nothing_else() {
    for text in ["👍", "👍🏽", "❤️", "🇫🇷", "🔥🔥", "😀 😀 😀"] {
        assert_eq!(held("upsertMessage", 82, 56, int(3), &[(0, json!(text))]), Some(3), "{text}");
    }
    for text in ["", "ok", "👍 ok", "🔥🔥🔥🔥", "7", "👍\u{200D}"] {
        assert_eq!(held("upsertMessage", 82, 56, int(3), &[(0, json!(text))]), None, "{text:?}");
    }
    assert_eq!(held("upsertMessage", 82, 56, int(3), &[(0, json!([9]))]), None);
    // Nor with a sticker, a quoted message or a mention.
    for extra in [
        (11, int(369_239_263_222_822)),
        (23, json!("mid.$synthetic0000")),
        (19, json!("0")),
    ] {
        let mut fields = vec![(0, json!("👍")), extra];
        if fields[1].0 == 19 {
            fields.extend([(20, json!("2")), (21, json!("100000000000002")), (22, json!("p"))]);
        }
        assert_eq!(held("upsertMessage", 82, 56, int(1), &fields), None, "{}", fields[1].0);
    }
    let Record::Message(m) = one("upsertMessage", message_row(82, &[(0, json!("👍")), (56, int(1))])).unwrap() else {
        panic!()
    };
    assert!(!format!("{m:?}").contains("👍"));
}

#[test]
fn delete_then_insert_message_reports_an_unsend() {
    let unsent = message_row(
        80,
        &[(0, json!([9])), (17, json!(true)), (18, int(T0 + 99))],
    );
    let Record::MessageUnsent(gone) = one("deleteThenInsertMessage", unsent).unwrap() else {
        panic!()
    };
    assert_eq!(gone.thread_key, THREAD);
    assert_eq!(gone.message_id, MID);
    assert_eq!(gone.unsent_at_ms, Some(T0 + 99));

    let Record::Message(kept) = one("deleteThenInsertMessage", message_row(80, &[])).unwrap()
    else {
        panic!()
    };
    assert_eq!(kept.source, MessageSource::DeleteThenInsert);
}

#[test]
fn pinned_message_rows_are_strict_and_bounded() {
    let Record::MessagePinned(pin) =
        one("setPinnedMessage", vec![int(THREAD), json!(MID), int(1_700), int(2)]).unwrap()
    else {
        panic!()
    };
    assert_eq!((pin.thread_key, pin.message_id.as_str(), pin.pinned_at), (THREAD, MID, 1_700));
    assert!(!format!("{pin:?}").contains(MID));
    assert!(matches!(
        one("clearPinnedMessages", vec![int(THREAD)]).unwrap(),
        Record::PinsCleared { thread_key: THREAD }
    ));
    // The authority column is not read, so a row without it still counts.
    assert!(matches!(
        one("setPinnedMessage", vec![int(THREAD), json!(MID), int(0)]).unwrap(),
        Record::MessagePinned(_)
    ));
    let long = "m".repeat(513);
    for args in [
        vec![int(0), json!(MID), int(1)],
        vec![json!(THREAD.to_string()), json!(MID), int(1)],
        vec![int(THREAD), json!(""), int(1)],
        vec![int(THREAD), json!("  "), int(1)],
        vec![int(THREAD), json!("a\n"), int(1)],
        vec![int(THREAD), json!(long), int(1)],
        vec![int(THREAD), int(7), int(1)],
        vec![int(THREAD), json!(MID), int(-1)],
        vec![int(THREAD), json!(MID), json!("1")],
        vec![int(THREAD), json!(MID)],
        vec![],
    ] {
        assert!(matches!(one("setPinnedMessage", args).unwrap(), Record::Unhandled { .. }));
    }
    for args in [vec![], vec![int(0)], vec![json!("4")]] {
        assert!(matches!(one("clearPinnedMessages", args).unwrap(), Record::Unhandled { .. }));
    }
}

#[test]
fn encrypted_pin_rows_name_an_offline_threading_id_and_a_state() {
    let row = |id: Json, state: i64| {
        one("setOrUnsetPinnedMessage", vec![id, int(1_700), int(state), int(THREAD)]).unwrap()
    };
    for (state, expected) in [(1, true), (2, true), (0, false), (3, false)] {
        let Record::SealedPin(pin) = row(json!("7000000000000000001"), state) else { panic!() };
        assert_eq!(
            (pin.thread_key, pin.message_id.as_str(), pin.pinned_at, pin.pinned),
            (THREAD, "7000000000000000001", 1_700, expected)
        );
        assert!(!format!("{pin:?}").contains("7000000000000000001"));
    }
    let digits = "1".repeat(33);
    for id in [json!(""), json!("mid.$plain"), json!("12a"), json!(digits), int(7)] {
        assert!(matches!(row(id, 1), Record::Unhandled { .. }));
    }
    for args in [
        vec![json!("5"), int(-1), int(1), int(THREAD)],
        vec![json!("5"), int(1), json!("1"), int(THREAD)],
        vec![json!("5"), int(1), int(1), int(0)],
        vec![json!("5"), int(1), int(1), json!(THREAD.to_string())],
        vec![json!("5"), int(1), int(1)],
        vec![],
    ] {
        assert!(matches!(one("setOrUnsetPinnedMessage", args).unwrap(), Record::Unhandled { .. }));
    }
}

#[test]
fn delete_message_names_thread_and_message() {
    let Record::MessageDeleted(deleted) =
        one("deleteMessage", vec![int(THREAD), json!(MID)]).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        (deleted.thread_key, deleted.message_id.as_str()),
        (THREAD, MID)
    );
}

#[test]
fn card_columns_and_buttons_are_read_at_their_positions_and_never_reject_a_response() {
    let text = |value: &str| json!(value);
    let fields = [
        (25, int(THREAD)), (30, json!(MID)), (32, text("part")), (8, text("preview")), (9, text("fallback")),
        (11, text("image/jpeg")), (54, text("image")), (104, text("header")), (114, text("large")),
        (57, text("action")), (58, text("title")), (59, text("subtitle")), (63, text("description")),
        (64, text("claimed source")), (102, text("header title")), (103, text("header subtitle")),
    ];
    let Record::Attachment(part) = one("insertXmaAttachment", row(128, &fields)).unwrap() else { panic!() };
    let card = part.card.as_deref().unwrap();
    assert_eq!(card.title.as_deref(), Some("title"));
    assert_eq!(card.header_title.as_deref(), Some("header title"));
    assert_eq!(card.subtitle.as_deref(), Some("subtitle"));
    assert_eq!(card.description.as_deref(), Some("description"));
    assert_eq!(card.header_subtitle.as_deref(), Some("header subtitle"));
    assert_eq!(card.action_url.as_deref(), Some("action"));
    assert_eq!(card.pictures, ["preview", "fallback", "large", "image", "header"]);
    let debug = format!("{part:?} {card:?}");
    for private in ["title", "subtitle", "action", "preview"] {
        assert!(!debug.contains(private), "{private}");
    }
    // A preview that is a video is not a picture.
    let fields = [(25, int(THREAD)), (30, json!(MID)), (8, text("movie")), (11, text("video/mp4")), (114, text("large"))];
    let Record::Attachment(part) = one("insertXmaAttachment", row(128, &fields)).unwrap() else { panic!() };
    assert_eq!(part.card.unwrap().pictures, ["large"]);
    // A short row, wrong types and an oversize column lose only those columns.
    let fields = [(25, int(THREAD)), (30, json!(MID)), (58, int(7)), (59, json!("x".repeat(8_193))), (57, json!(""))];
    let Record::Attachment(part) = one("insertXmaAttachment", row(60, &fields)).unwrap() else { panic!() };
    assert_eq!(*part.card.unwrap(), XmaCard::default());
    // Other attachments have no card.
    let Record::Attachment(part) =
        one("insertBlobAttachment", row(65, &[(27, int(THREAD)), (32, json!(MID))])).unwrap()
    else {
        panic!()
    };
    assert!(part.card.is_none());

    let fields = [
        (1, text("part")), (3, int(THREAD)), (5, json!(MID)), (7, text("xma_web_url")),
        (9, text("https://example.org/action")), (10, text("fb://native")),
    ];
    let Record::AttachmentCta(cta) = one("insertAttachmentCta", row(16, &fields)).unwrap() else { panic!() };
    assert_eq!((cta.thread_key, cta.message_id.as_str()), (THREAD, MID));
    assert_eq!(cta.attachment_id.as_deref(), Some("part"));
    assert_eq!(cta.kind.as_deref(), Some("xma_web_url"));
    assert_eq!(cta.action_url.as_deref(), Some("https://example.org/action"));
    assert_eq!(cta.native_url.as_deref(), Some("fb://native"));
    assert!(!format!("{cta:?}").contains("example"));
    for odd in [row(6, &[]), row(3, &[]), row(16, &[(3, int(0)), (5, json!(MID))]), row(16, &[(3, int(THREAD)), (5, int(1))])] {
        assert!(matches!(one("insertAttachmentCta", odd).unwrap(), Record::Unhandled { .. }));
    }
}

#[test]
fn media_parts_keep_position_and_filename_without_logging_either_identity_or_link() {
    for (name, thread, parent, id, position, file, playable) in [
        ("insertAttachment", 32, 37, 39, 26, Some(1), 5),
        ("insertBlobAttachment", 27, 32, 34, 23, Some(0), 3),
        ("insertStickerAttachment", 14, 18, 19, 12, None, 0),
    ] {
        let mut fields = vec![
            (thread, int(THREAD)), (parent, json!(MID)), (id, json!("synthetic-id")),
            (position, int(3)), (playable, json!("https://example.fbcdn.net/secret")),
            (playable+3, json!("image/png")),
        ];
        let preview = if file.is_some() { playable + 5 } else { playable + 4 };
        fields.push((preview, json!("https://example.fbcdn.net/still")));
        fields.push((preview + 3, json!("image/jpeg")));
        if let Some(index) = file { fields.push((index, json!("private.png"))); }
        let Record::Attachment(part) = one(name, row(65, &fields)).unwrap() else { panic!() };
        assert_eq!(part.attachment_id.as_deref(), Some("synthetic-id"));
        assert_eq!(part.preview_url.as_deref(), Some("https://example.fbcdn.net/still"));
        assert_eq!(part.index, Some(3));
        assert_eq!(part.filename.as_deref(), file.map(|_| "private.png"));
        assert_eq!(part.mime.as_deref(), Some("image/png"));
        let debug = format!("{part:?}");
        for private in ["private.png", "synthetic-id", "secret", "still"] { assert!(!debug.contains(private)); }
    }
    let all = records(&decode(block(vec![
        call("insertMessage", message_row(81, &[])),
        call("insertAttachment", row(63, &[(32, int(THREAD+1)), (37, json!(MID)),
            (26,int(-1)), (39,int(4)), (62,json!("https://example.fbcdn.net/full"))])),
    ]))).unwrap();
    assert!(matches!(&all[0], Record::Message(m) if !m.has_attachments));
    assert!(matches!(&all[1], Record::Attachment(a) if a.index.is_none() && a.attachment_id.is_none()
        && a.url.as_deref()==Some("https://example.fbcdn.net/full")));
}

#[test]
fn a_media_row_says_how_long_it_plays_and_an_odd_one_does_not_stop_it() {
    for (name, thread, parent, position) in [("insertAttachment", 32, 37, 25), ("insertBlobAttachment", 27, 32, 22)] {
        let read = |value| {
            let args = row(45, &[(thread, int(THREAD)), (parent, json!(MID)), (position, value)]);
            let Record::Attachment(part) = one(name, args).unwrap() else { panic!() };
            part.playable_ms
        };
        assert_eq!(read(int(65_400)), Some(65_400));
        for odd in [int(0), int(-1), int(1 << 40), json!("5"), json!(true), Json::Null] { assert_eq!(read(odd), None); }
    }
}

#[test]
fn attachment_procedures_flag_their_message() {
    let cases = [
        ("insertAttachment", AttachmentKind::Generic, 32, 37, 45),
        ("insertBlobAttachment", AttachmentKind::Blob, 27, 32, 40),
        (
            "insertStickerAttachment",
            AttachmentKind::Sticker,
            14,
            18,
            21,
        ),
        ("insertXmaAttachment", AttachmentKind::Xma, 25, 30, 60),
    ];
    for (name, kind, thread_at, message_at, len) in cases {
        let other = "mid.$synthetic0002";
        let tree = block(vec![
            call("insertMessage", message_row(81, &[])),
            call("insertMessage", message_row(81, &[(8, json!(other))])),
            call(
                name,
                row(len, &[(thread_at, int(THREAD)), (message_at, json!(MID))]),
            ),
        ]);
        let all = records(&decode(tree)).unwrap();
        let Record::Attachment(attachment) = &all[2] else {
            panic!("{name}")
        };
        assert_eq!(attachment.kind, kind);
        assert_eq!(attachment.thread_key, Some(THREAD));
        assert_eq!(attachment.message_id, MID);
        let flags: Vec<_> = all
            .iter()
            .filter_map(|record| match record {
                Record::Message(message) => Some(message.has_attachments),
                _ => None,
            })
            .collect();
        assert_eq!(flags, [true, false], "{name}");
        let short = row(message_at, &[(thread_at.min(message_at - 1), int(THREAD))]);
        assert!(
            matches!(one(name, short), Err(RecordError::TooFewArguments { .. })),
            "{name}"
        );
    }
}

#[test]
fn optimistic_replacement_confirms_a_send() {
    let Record::SendConfirmed(confirmed) =
        one("replaceOptimsiticMessage", vec![json!(OTID), json!(MID)]).unwrap()
    else {
        panic!()
    };
    assert_eq!(confirmed.offline_threading_id, OTID);
    assert_eq!(confirmed.message_id, MID);

    let failed = one(
        "markOptimisticMessageFailed",
        vec![json!(OTID), json!("Synthetic failure")],
    )
    .unwrap();
    let Record::SendFailed(failure) = failed else {
        panic!()
    };
    assert_eq!(failure.offline_threading_id, OTID);
    assert_eq!(failure.message.as_deref(), Some("Synthetic failure"));
}

#[test]
fn a_full_contact_row_carries_the_username_and_an_odd_one_does_not_stop_it() {
    let with = |value| {
        let args = row(50, &[(0, int(PEER)), (43, value)]);
        let Record::Contact(contact) = one("deleteThenInsertContact", args).unwrap() else { panic!() };
        contact.username
    };
    assert_eq!(with(json!("alex.example")).as_deref(), Some("alex.example"));
    assert_eq!(with(json!(true)), None);
    let Record::Contact(short) = one("deleteThenInsertContact", row(10, &[(0, int(PEER))])).unwrap() else { panic!() };
    assert_eq!(short.username, None);
    let verify = row(50, &[(0, int(PEER)), (43, json!("alex.example"))]);
    let Record::Contact(verified) = one("verifyContactRowExists", verify).unwrap() else { panic!() };
    assert_eq!(verified.username, None);
}

#[test]
fn both_contact_rows_carry_the_first_name_and_an_odd_one_does_not_stop_them() {
    for (name, position) in [("deleteThenInsertContact", 18), ("verifyContactRowExists", 21)] {
        let read = |value| {
            let args = row(50, &[(0, int(PEER)), (position, value)]);
            let Record::Contact(contact) = one(name, args).unwrap() else { panic!() };
            contact.first_name
        };
        assert_eq!(read(json!("Alex")).as_deref(), Some("Alex"));
        assert_eq!(read(json!(true)), None);
        let Record::Contact(short) = one(name, row(10, &[(0, int(PEER))])).unwrap() else { panic!() };
        assert_eq!(short.first_name, None);
    }
}

#[test]
fn only_the_known_values_of_the_blocked_column_say_anything() {
    for (name, position) in [("deleteThenInsertContact", 14), ("verifyContactRowExists", 11)] {
        let read = |value| {
            let args = row(50, &[(0, int(PEER)), (position, value)]);
            let Record::Contact(contact) = one(name, args).unwrap() else { panic!() };
            contact.blocked
        };
        assert_eq!(read(int(1)), Some(true));
        assert_eq!(read(int(2)), Some(true));
        assert_eq!(read(int(0)), Some(false));
        for odd in [int(-1), int(3), json!(true), json!("1"), Json::Null] {
            assert_eq!(read(odd), None);
        }
    }
    let Record::Contact(short) = one("deleteThenInsertContact", row(10, &[(0, int(PEER))])).unwrap() else { panic!() };
    assert_eq!(short.blocked, None);
}

#[test]
fn a_theme_row_is_read_leniently_and_only_with_an_id() {
    let args = row(15, &[(0, int(77)), (2, int(-16_776_961)), (3, json!(true)), (8, json!("https://example.invalid/bg.jpg"))]);
    let record = one("upsertTheme", args).unwrap();
    let Record::Theme(theme) = &record else { panic!("{record:?}") };
    assert_eq!((theme.theme_id, theme.fallback_color, theme.reverse_radial), (77, Some(-16_776_961), true));
    assert_eq!(theme.background_url.as_deref(), Some("https://example.invalid/bg.jpg"));
    assert!(!format!("{theme:?}").contains("example"));
    // Odd tail values read as absent; an address that is not https is not kept.
    let long = format!("https://example.invalid/{}", "a".repeat(5_000));
    for url in [json!("http://example.invalid/bg.jpg"), json!("file:///x"), json!(long), json!(7)] {
        let Record::Theme(theme) = one("upsertTheme", row(9, &[(0, int(1)), (2, json!("red")), (8, url)])).unwrap() else { panic!() };
        assert_eq!((theme.fallback_color, theme.background_url), (None, None));
    }
    for first in [int(0), int(-3), json!("77")] {
        assert!(matches!(one("upsertTheme", row(9, &[(0, first)])).unwrap(), Record::Unhandled { .. }));
    }
}

#[test]
fn the_dark_look_of_a_theme_and_its_gradients_are_read() {
    let mut cells = vec![(0, int(78)), (2, int(-2)), (4, json!("Custom Theme")), (12, int(77)), (13, int(2))];
    // Each part's own place holds that place as its color.
    cells.extend((14..34).map(|at| (at, int(at as i64))));
    let Record::Theme(dark) = one("upsertTheme", row(42, &cells)).unwrap() else { panic!() };
    assert_eq!((dark.normal_theme_id, dark.dark, dark.label.as_str()), (Some(77), true, "Custom Theme"));
    assert_eq!(dark.parts, [14, 16, 17, 15, 24, 18, 21, 25, 28]);
    let color = |cells: &[(usize, Json)]| one("upsertGradientColor", row(4, cells)).unwrap();
    assert_eq!(color(&[(0, int(77)), (1, int(1000)), (2, int(4_294_967_295)), (3, int(1))]),
        Record::GradientColor(GradientColor { theme_id: 77, index: 1000, color: -1, kind: 1 }));
    for odd in [&[(0, int(0)), (1, int(0)), (2, int(1)), (3, int(1))][..], &[(0, int(7)), (1, int(0)), (2, int(1 << 40)), (3, int(1))]] {
        assert!(matches!(color(odd), Record::Unhandled { .. }));
    }
}

#[test]
fn changes_to_a_chat_without_its_row_are_read_and_odd_ones_left_alone() {
    let emoji = |value| one("updateThreadCustomEmoji", vec![int(7), value, json!([9])]).unwrap();
    for (value, expected) in [(json!("🌻"), "🌻"), (json!(""), ""), (json!([9]), "")] {
        assert_eq!(emoji(value), Record::ThreadUpdate(ThreadUpdate::Emoji { thread_key: 7, emoji: expected.into() }));
    }
    assert_eq!(one("updateThreadTheme", vec![int(7), int(5), int(4_278_190_335)]).unwrap(),
        Record::ThreadUpdate(ThreadUpdate::Theme { thread_key: 7, theme_id: 5, color: Some(4_278_190_335) }));
    let named = one("updateThreadParticipantNickname", vec![int(7), int(8), json!("Bo"), json!("bo")]).unwrap();
    assert_eq!(named, Record::ThreadUpdate(ThreadUpdate::Nickname { thread_key: 7, contact_id: 8, name: "Bo".into() }));
    let earlier = one("updateOrInsertEditMessageHistory", vec![json!(MID), int(7), int(T0), json!("before"), int(2)]).unwrap();
    assert_eq!(earlier, Record::EarlierVersion(EarlierVersion {
        message_id: MID.into(), thread_key: 7, timestamp_ms: T0, text: "before".into() }));
    assert!(!format!("{named:?}{earlier:?}").contains("Bo") && !format!("{earlier:?}").contains("before"));
    for (name, args) in [
        ("updateThreadCustomEmoji", vec![int(0), json!("x")]),
        ("updateThreadCustomEmoji", vec![int(7)]),
        ("updateThreadCustomEmoji", vec![int(7), int(1)]),
        ("updateThreadTheme", vec![int(7), json!("5")]),
        ("updateThreadParticipantNickname", vec![int(7), int(8), json!("a".repeat(600))]),
        ("updateOrInsertEditMessageHistory", vec![json!(MID), int(7), int(T0), json!("")]),
        ("updateOrInsertEditMessageHistory", vec![int(1), int(7), int(T0), json!("x")]),
    ] {
        assert!(matches!(one(name, args).unwrap(), Record::Unhandled { .. }), "{name}");
    }
}

#[test]
fn a_reply_row_says_what_it_answers_and_a_forwarded_one_that_it_is() {
    let read = |name: &str, extra: &[(usize, Json)]| {
        let Record::Message(m) = one(name, message_row(82, extra)).unwrap() else { panic!() };
        m
    };
    let quoted = [(23, json!("mid.$old")), (24, int(1)), (25, int(1)), (26, int(1)), (27, json!("You replied to Bo")),
        (28, json!("asked")), (29, int(PEER)), (35, json!("image/jpeg"))];
    for name in ["upsertMessage", "deleteThenInsertMessage"] {
        let quote = read(name, &quoted).quote.unwrap();
        assert_eq!((quote.of_message, quote.sender_id, quote.text.as_str(), quote.mime.as_str()),
            (true, Some(PEER), "asked", "image/jpeg"));
        assert!(!format!("{quote:?}").contains("asked"));
        // Taken back, or of an unknown state: nothing is repeated.
        for status in [int(2), json!([9]), json!("1")] {
            let mut cells = quoted.to_vec();
            cells[3].1 = status;
            assert_eq!(read(name, &cells).quote, None);
        }
        // A story or a note is only known by the server's line.
        let mut story = quoted.to_vec();
        story[1].1 = int(2);
        assert!(!read(name, &story).quote.unwrap().of_message);
        story[4].1 = json!([9]);
        assert_eq!(read(name, &story).quote, None);
        assert_eq!(read(name, &[]).quote, None);
    }
    assert_eq!(read("insertMessage", &quoted).quote, None);
    for (name, at) in [("upsertMessage", 43), ("deleteThenInsertMessage", 42)] {
        assert!(read(name, &[(at, json!(true))]).forwarded);
        assert!(!read(name, &[(at, json!(false))]).forwarded && !read(name, &[]).forwarded);
        assert!(!read(name, &[(85 - at, json!(true))]).forwarded, "the other variant's place");
    }
}

#[test]
fn contacts_map_id_name_and_picture() {
    let args = row(
        22,
        &[
            (0, int(PEER)),
            (1, int(1)),
            (2, json!("https://example.invalid/a.jpg")),
            (3, json!("Alex Example")),
        ],
    );
    let Record::Contact(contact) = one("verifyContactRowExists", args).unwrap() else {
        panic!()
    };
    assert_eq!(contact.source, ContactSource::VerifyRowExists);
    assert_eq!(contact.contact_id, PEER);
    assert_eq!(contact.name.as_deref(), Some("Alex Example"));
    assert_eq!(
        contact.profile_picture_url.as_deref(),
        Some("https://example.invalid/a.jpg")
    );

    let small = (2, json!("https://example.invalid/small.jpg"));
    let both = row(
        49,
        &[
            (0, int(PEER)),
            small.clone(),
            (5, json!("https://example.invalid/large.jpg")),
            (9, json!("Sam Example")),
        ],
    );
    let Record::Contact(contact) = one("deleteThenInsertContact", both).unwrap() else {
        panic!()
    };
    assert_eq!(contact.source, ContactSource::DeleteThenInsert);
    assert_eq!(contact.name.as_deref(), Some("Sam Example"));
    assert_eq!(
        contact.profile_picture_url.as_deref(),
        Some("https://example.invalid/large.jpg")
    );

    let empty_large = row(10, &[(0, int(PEER)), small, (5, json!(""))]);
    let Record::Contact(contact) = one("deleteThenInsertContact", empty_large).unwrap() else {
        panic!()
    };
    assert_eq!(
        contact.profile_picture_url.as_deref(),
        Some("https://example.invalid/small.jpg")
    );
    assert_eq!(contact.name, None);
}

#[test]
fn participants_map_thread_contact_nickname_and_admin() {
    let full = row(
        15,
        &[
            (0, int(THREAD)),
            (1, int(PEER)),
            (5, json!("Synthetic Nick")),
            (6, json!(true)),
        ],
    );
    let Record::ParticipantAdded(participant) =
        one("addParticipantIdToGroupThread", full).unwrap()
    else {
        panic!()
    };
    assert_eq!(participant.thread_key, THREAD);
    assert_eq!(participant.contact_id, PEER);
    assert_eq!(participant.nickname.as_deref(), Some("Synthetic Nick"));
    assert!(participant.is_admin);
    assert!(!format!("{participant:?}").contains("Synthetic Nick"));

    let short = vec![int(THREAD), int(VIEWER)];
    let Record::ParticipantAdded(participant) =
        one("addParticipantIdToGroupThread", short).unwrap()
    else {
        panic!()
    };
    assert_eq!(participant.nickname, None);
    assert!(!participant.is_admin);

    // A full row with an empty or null position says there is no nickname.
    for empty in [
        row(7, &[(0, int(THREAD)), (1, int(PEER)), (5, json!(""))]),
        row(7, &[(0, int(THREAD)), (1, int(PEER))]),
    ] {
        let Record::ParticipantAdded(participant) =
            one("addParticipantIdToGroupThread", empty).unwrap()
        else {
            panic!()
        };
        assert_eq!(participant.nickname.as_deref(), Some(""));
    }

    assert!(matches!(
        one("addParticipantIdToGroupThread", vec![int(THREAD)]),
        Err(RecordError::TooFewArguments { .. })
    ));
    assert!(matches!(
        one("addParticipantIdToGroupThread", row(2, &[(0, int(THREAD))])),
        Err(RecordError::MissingValue { index: 1, .. })
    ));
}

#[test]
fn participant_removals_map_thread_and_contact() {
    assert_eq!(
        one("removeParticipantFromThread", vec![int(THREAD), int(PEER)]).unwrap(),
        Record::ParticipantRemoved {
            thread_key: THREAD,
            contact_id: PEER,
        }
    );
    assert_eq!(
        one("removeAllParticipantsForThread", vec![int(THREAD)]).unwrap(),
        Record::ParticipantsCleared { thread_key: THREAD }
    );
    assert!(one("removeAllParticipantsForThread", vec![]).is_err());
}

#[test]
fn read_receipts_and_own_read_state() {
    let receipt = one(
        "updateReadReceipt",
        vec![int(T0), int(THREAD), int(PEER), int(T0 + 5)],
    )
    .unwrap();
    assert_eq!(
        receipt,
        Record::ReadReceipt(ReadReceipt {
            thread_key: THREAD,
            contact_id: PEER,
            read_watermark_ms: Some(T0),
            read_action_ms: Some(T0 + 5)
        })
    );
    let Record::ReadReceipt(short) =
        one("updateReadReceipt", vec![int(T0), int(THREAD), int(PEER)]).unwrap()
    else {
        panic!()
    };
    assert_eq!(short.read_action_ms, None);

    let expected = Record::ThreadRead(ThreadRead {
        thread_key: THREAD,
        last_read_watermark_ms: Some(T0),
    });
    assert_eq!(
        one("markThreadRead", vec![int(T0), int(THREAD)]).as_ref(),
        Ok(&expected)
    );
    assert_eq!(
        one("markThreadReadV2", vec![int(THREAD), int(T0)]).as_ref(),
        Ok(&expected)
    );
}

#[test]
fn delivery_positions_come_as_a_row_of_their_own_and_with_a_participant() {
    assert_eq!(
        one("updateDeliveryReceipt", vec![int(T0), int(THREAD), int(PEER)]).unwrap(),
        Record::DeliveryReceipt(DeliveryReceipt { thread_key: THREAD, contact_id: PEER, delivered_watermark_ms: Some(T0) })
    );
    assert!(one("updateDeliveryReceipt", vec![int(T0), int(THREAD)]).is_err());

    let joined = |values| match one("addParticipantIdToGroupThread", values).unwrap() {
        Record::ParticipantAdded(participant) => participant,
        _ => panic!(),
    };
    let rows = [(0, int(THREAD)), (1, int(PEER)), (4, int(T0))];
    assert_eq!(joined(row(7, &rows)).delivered_watermark_ms, Some(T0));
    assert_eq!(joined(row(7, &rows)).read_watermark_ms, None);
    let both = joined(row(7, &[(0, int(THREAD)), (1, int(PEER)), (2, int(T0 - 5)), (3, int(T0 + 9)), (4, int(T0))]));
    assert_eq!((both.read_watermark_ms, both.delivered_watermark_ms), (Some(T0 - 5), Some(T0)));
    assert_eq!(joined(vec![int(THREAD), int(PEER)]).delivered_watermark_ms, None);
    // Something else in that place still adds the participant.
    let odd = joined(row(7, &[(0, int(THREAD)), (1, int(PEER)), (4, json!("synthetic"))]));
    assert_eq!((odd.contact_id, odd.delivered_watermark_ms), (PEER, None));
}

#[test]
fn first_block_carries_cursors_in_both_layouts() {
    let v1 = vec![
        int(1),
        int(42),
        json!("cursor-a"),
        json!("cursor-b"),
        int(3),
        json!(true),
        int(T0),
        json!(false),
        int(0),
    ];
    let Record::SyncStart(start) = one("executeFirstBlockForSyncTransaction", v1).unwrap() else {
        panic!()
    };
    assert_eq!(start.database_id, 1);
    assert_eq!(start.epoch_id, Some(42));
    assert_eq!(start.current_cursor.as_deref(), Some("cursor-a"));
    assert_eq!(start.next_cursor.as_deref(), Some("cursor-b"));
    assert_eq!(start.current_sequence_id, None);
    assert_eq!(start.sync_status, Some(3));
    assert!(start.is_resync());
    assert!(start.send_sync_params);
    assert_eq!(start.min_time_to_sync_ms, Some(T0));
    assert!(!start.can_ignore_timestamp);
    assert_eq!(start.sync_channel, Some(0));

    let v4 = vec![
        int(95),
        int(43),
        json!("cursor-c"),
        json!("cursor-d"),
        int(777),
        int(1),
        json!(false),
        int(0),
        json!(true),
        int(1),
    ];
    let Record::SyncStart(start) = one("executeFirstBlockForSyncTransactionV4", v4).unwrap() else {
        panic!()
    };
    assert_eq!(start.database_id, 95);
    assert_eq!(start.next_cursor.as_deref(), Some("cursor-d"));
    assert_eq!(start.current_sequence_id, Some(777));
    assert_eq!(start.sync_status, Some(1));
    assert!(!start.is_resync());
    assert!(!start.send_sync_params);
    assert_eq!(start.min_time_to_sync_ms, Some(0));
    assert!(start.can_ignore_timestamp);
    assert_eq!(start.sync_channel, Some(1));
}

#[test]
fn finally_block_and_sync_failure() {
    assert_eq!(
        one(
            "executeFinallyBlockForSyncTransaction",
            vec![json!(true), int(1), int(42)]
        ),
        Ok(Record::SyncEnd(SyncTransactionEnd {
            should_flush: true,
            database_id: 1,
            epoch_id: Some(42)
        }))
    );
    let Record::SyncFailed(failure) = one(
        "handleSyncFailure",
        vec![int(1), json!("Synthetic sync error")],
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(failure.database_id, 1);
    assert_eq!(failure.message.as_deref(), Some("Synthetic sync error"));
}

#[test]
fn thread_ranges_from_both_procedures() {
    let sync_group = vec![
        int(1),
        int(0),
        int(T0 - 1_000),
        json!(true),
        json!(false),
        int(THREAD),
    ];
    assert_eq!(
        one("upsertSyncGroupThreadsRange", sync_group),
        Ok(Record::ThreadsRange(ThreadsRange {
            source: RangeSource::SyncGroup,
            sync_group: 1,
            parent_thread_key: Some(0),
            min_last_activity_ms: Some(T0 - 1_000),
            min_thread_key: Some(THREAD),
            has_more_before: true,
            is_loading_before: false,
        }))
    );
    let inbox = vec![
        int(95),
        int(T0 - 2_000),
        json!(false),
        json!(true),
        int(THREAD),
    ];
    assert_eq!(
        one("upsertInboxThreadsRange", inbox),
        Ok(Record::ThreadsRange(ThreadsRange {
            source: RangeSource::Inbox,
            sync_group: 95,
            parent_thread_key: None,
            min_last_activity_ms: Some(T0 - 2_000),
            min_thread_key: Some(THREAD),
            has_more_before: false,
            is_loading_before: true,
        }))
    );
}

#[test]
fn threads_ranges_query_swaps_reference_positions_by_direction() {
    let args = |is_after: bool| {
        vec![
            int(0),
            json!(false),
            json!(is_after),
            int(3),
            int(4),
            int(5),
            int(6),
            int(2),
            json!(false),
        ]
    };
    let Record::ThreadsRangeQuery(before) = one("threadsRangesQuery", args(false)).unwrap() else {
        panic!()
    };
    assert!(!before.is_after);
    assert_eq!(before.parent_thread_key, Some(0));
    assert_eq!(
        (before.reference_thread_key, before.reference_activity_ms),
        (Some(3), Some(6))
    );
    assert_eq!(before.additional_pages_to_fetch, Some(2));
    let Record::ThreadsRangeQuery(after) = one("threadsRangesQuery", args(true)).unwrap() else {
        panic!()
    };
    assert!(after.is_after);
    assert_eq!(
        (after.reference_thread_key, after.reference_activity_ms),
        (Some(4), Some(5))
    );
}

#[test]
fn message_range_and_sequence_id() {
    let args = vec![
        int(THREAD),
        int(T0),
        int(T0 + 9),
        json!("mid.$synthetic0000"),
        json!(MID),
        int(T0),
        int(T0 + 9),
        json!(true),
        json!(false),
        json!([9]),
    ];
    let Record::MessageRange(range) = one("insertNewMessageRange", args).unwrap() else {
        panic!()
    };
    assert_eq!(range.thread_key, THREAD);
    assert_eq!(range.min_message_id.as_deref(), Some("mid.$synthetic0000"));
    assert_eq!(range.max_message_id.as_deref(), Some(MID));
    assert_eq!(
        (range.min_timestamp_ms, range.max_timestamp_ms),
        (Some(T0), Some(T0 + 9))
    );
    assert!(range.has_more_before);
    assert!(!range.has_more_after);

    assert_eq!(
        one(
            "updateExistingMessageRange",
            vec![int(THREAD), int(T0), json!(true), json!(false)]
        ),
        Ok(Record::MessageRangeLimit(MessageRangeLimit {
            thread_key: THREAD,
            timestamp_ms: T0,
            flags: (true, false),
        }))
    );

    assert_eq!(
        one(
            "upsertAttachmentRange",
            vec![int(THREAD), int(2), int(T0), json!(true), json!(null)]
        ),
        Ok(Record::AttachmentRange(AttachmentRange {
            thread_key: THREAD,
            group: 2,
            min_timestamp_ms: Some(T0),
            has_more_before: true,
        }))
    );

    assert_eq!(
        one("upsertSequenceId", vec![int(12_345)]),
        Ok(Record::SequenceId {
            last_applied: 12_345
        })
    );
}

#[test]
fn task_outcome_signals() {
    assert_eq!(
        one("taskExists", vec![int(5)]),
        Ok(Record::Task(TaskSignal::Exists { task_id: 5 }))
    );
    assert_eq!(
        one("removeTask", vec![int(5)]),
        Ok(Record::Task(TaskSignal::Removed { task_id: 5 }))
    );
    assert_eq!(
        one(
            "mailboxTaskCompletionApiOnTaskCompletion",
            vec![int(5), json!(false)]
        ),
        Ok(Record::Task(TaskSignal::Completed {
            task_id: 5,
            success: false
        }))
    );
    let Record::Task(TaskSignal::Failed(failure)) = one(
        "handleFailedTask",
        vec![int(5), json!(OTID), json!("Synthetic rejection")],
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!(failure.task_id, 5);
    assert_eq!(failure.offline_threading_id.as_deref(), Some(OTID));
    assert_eq!(failure.message.as_deref(), Some("Synthetic rejection"));
    let Record::Task(TaskSignal::Error(issued)) = one(
        "issueNewError",
        vec![int(5), int(1_545_041), json!("Title"), json!("Body")],
    )
    .unwrap() else {
        panic!()
    };
    assert_eq!((issued.task_id, issued.code), (5, Some(1_545_041)));
    assert_eq!(
        (issued.title.as_deref(), issued.message.as_deref()),
        (Some("Title"), Some("Body"))
    );
}

#[test]
fn thread_updates_distinguish_a_clear_from_a_missing_column_and_hide_values() {
    for (value,expected) in [(json!("Travel"),Some("Travel")),(Json::Null,Some("")),(json!([9]),None),(int(5),None)] {
        let name=one("syncUpdateThreadName",vec![value.clone(),int(THREAD)]).unwrap();
        assert!(!format!("{name:?}").contains("Travel"));
        assert!(matches!(name,Record::ThreadUpdate(ThreadUpdate::Name{thread_key:THREAD, name}) if name.as_deref()==expected));
        let image=one("setThreadImageURL",vec![int(THREAD),value,json!("private-fallback")]).unwrap();
        assert!(!format!("{image:?}").contains("private-fallback"));
        assert!(matches!(image, Record::ThreadUpdate(ThreadUpdate::Image{thread_key:THREAD,url,fallback})
            if url.as_deref()==expected && fallback.as_deref()==Some("private-fallback")));
    }
}

#[test]
fn unknown_procedures_are_kept_whole() {
    let record = one("setRegionHint", vec![int(0), json!("synthetic-region")]).unwrap();
    let Record::Unhandled { name, args } = record else {
        panic!()
    };
    assert_eq!(name, "setRegionHint");
    assert_eq!(args[0], Value::I64(0));
    assert_eq!(args[1].as_str(), Some("synthetic-region"));
}

#[test]
fn every_typed_procedure_is_mapped_and_never_unhandled() {
    for name in procedure::TYPED {
        let response = decode(call(name, row(128, &[])));
        match Record::from_call(&response.calls[0]) {
            Ok(Record::Unhandled { .. }) => panic!("{name} fell through"),
            Ok(_) | Err(RecordError::MissingValue { .. }) => {}
            Err(other) => panic!("{name}: {other}"),
        }
        let empty = decode(call(name, vec![]));
        assert!(
            matches!(
                Record::from_call(&empty.calls[0]),
                Err(RecordError::TooFewArguments { found: 0, .. })
            ),
            "{name}"
        );
    }
}

#[test]
fn argument_count_mismatches_are_typed_errors() {
    assert_eq!(
        one("upsertMessage", message_row(23, &[])),
        Err(RecordError::TooFewArguments {
            procedure: "upsertMessage",
            needed: 24,
            found: 23
        })
    );
    assert_eq!(
        one("deleteThenInsertThread", {
            let mut short = thread_row(11, None);
            short.truncate(10);
            short
        }),
        Err(RecordError::TooFewArguments {
            procedure: "deleteThenInsertThread",
            needed: 11,
            found: 10
        })
    );
    assert_eq!(
        one(
            "executeFirstBlockForSyncTransactionV4",
            row(9, &[(0, int(1))])
        ),
        Err(RecordError::TooFewArguments {
            procedure: "executeFirstBlockForSyncTransactionV4",
            needed: 10,
            found: 9
        })
    );
    assert_eq!(
        one("replaceOptimsiticMessage", vec![json!(OTID)]),
        Err(RecordError::TooFewArguments {
            procedure: "replaceOptimsiticMessage",
            needed: 2,
            found: 1
        })
    );
}

#[test]
fn argument_type_mismatches_are_typed_errors() {
    let wrong = |procedure, index, expected, found| RecordError::WrongType {
        procedure,
        index,
        expected,
        found,
    };
    let bare_key = row(11, &[(7, json!(100))]);
    assert_eq!(
        one("deleteThenInsertThread", bare_key),
        Err(wrong(
            "deleteThenInsertThread",
            7,
            ValueKind::I64,
            ValueKind::F64
        ))
    );
    assert_eq!(
        one("upsertMessage", message_row(24, &[(0, int(1))])),
        Err(wrong("upsertMessage", 0, ValueKind::String, ValueKind::I64))
    );
    assert_eq!(
        one("upsertMessage", message_row(24, &[(17, int(1))])),
        Err(wrong("upsertMessage", 17, ValueKind::Bool, ValueKind::I64))
    );
    assert_eq!(
        one("replaceOptimsiticMessage", vec![int(1), json!(MID)]),
        Err(wrong(
            "replaceOptimsiticMessage",
            0,
            ValueKind::String,
            ValueKind::I64
        ))
    );
    assert_eq!(
        one(
            "upsertSyncGroupThreadsRange",
            vec![int(1), int(0), int(T0), int(1), json!(false), int(THREAD)]
        ),
        Err(wrong(
            "upsertSyncGroupThreadsRange",
            3,
            ValueKind::Bool,
            ValueKind::I64
        ))
    );
    // A value only the official client knows cannot fill a typed field.
    let tree = block(vec![
        json!([4, 0, 1, call("taskExists", vec![int(5)])]),
        call("removeTask", vec![json!([2, 0])]),
    ]);
    let response = decode(tree);
    assert_eq!(
        Record::from_call(&response.calls[1]),
        Err(wrong("removeTask", 0, ValueKind::I64, ValueKind::Unknown))
    );
}

#[test]
fn absent_identity_fields_are_typed_errors() {
    let missing = |procedure, index| RecordError::MissingValue { procedure, index };
    assert_eq!(
        one("upsertMessage", message_row(24, &[(8, json!([9]))])),
        Err(missing("upsertMessage", 8))
    );
    assert_eq!(
        one("upsertMessage", message_row(24, &[(8, json!(""))])),
        Err(missing("upsertMessage", 8))
    );
    assert_eq!(
        one("insertMessage", message_row(24, &[(3, json!(null))])),
        Err(missing("insertMessage", 3))
    );
    assert_eq!(
        one("deleteThenInsertThread", row(11, &[])),
        Err(missing("deleteThenInsertThread", 7))
    );
    assert_eq!(
        one("taskExists", vec![json!([9])]),
        Err(missing("taskExists", 0))
    );
}

#[test]
fn records_reject_the_whole_response_on_the_first_error() {
    let tree = block(vec![
        call("deleteThenInsertThread", thread_row(11, None)),
        call("upsertMessage", message_row(24, &[(8, json!([9]))])),
        call(
            "executeFinallyBlockForSyncTransaction",
            vec![json!(true), int(1), int(42)],
        ),
    ]);
    assert_eq!(
        records(&decode(tree)),
        Err(RecordError::MissingValue {
            procedure: "upsertMessage",
            index: 8
        })
    );
}

#[test]
fn initial_sync_response_yields_an_inbox_slice() {
    let tree = block(vec![
        call(
            "executeFirstBlockForSyncTransactionV4",
            vec![
                int(1),
                int(42),
                json!("c0"),
                json!("c1"),
                int(0),
                int(1),
                json!(false),
                int(0),
                json!(false),
                int(0),
            ],
        ),
        call("setRegionHint", vec![int(0), json!("synthetic")]),
        block(vec![
            call("deleteThenInsertThread", thread_row(90, Some(89))),
            call(
                "deleteThenInsertThread",
                row(
                    90,
                    &[
                        (3, json!("Private chat")),
                        (7, int(THREAD + 1)),
                        (9, int(15)),
                    ],
                ),
            ),
            call(
                "verifyContactRowExists",
                row(22, &[(0, int(PEER)), (3, json!("Alex Example"))]),
            ),
            call(
                "upsertSyncGroupThreadsRange",
                vec![
                    int(1),
                    int(0),
                    int(T0),
                    json!(true),
                    json!(false),
                    int(THREAD),
                ],
            ),
        ]),
        call(
            "insertNewMessageRange",
            row(
                10,
                &[(0, int(THREAD)), (7, json!(false)), (8, json!(false))],
            ),
        ),
        call("upsertMessage", message_row(82, &[])),
        call(
            "executeFinallyBlockForSyncTransaction",
            vec![json!(false), int(1), int(42)],
        ),
    ]);
    let all = records(&decode(tree)).unwrap();
    let kinds: Vec<_> = all
        .iter()
        .map(|record| match record {
            Record::SyncStart(_) => "start",
            Record::Unhandled { .. } => "unhandled",
            Record::Thread(_) => "thread",
            Record::Contact(_) => "contact",
            Record::ThreadsRange(_) => "range",
            Record::MessageRange(_) => "message-range",
            Record::Message(_) => "message",
            Record::SyncEnd(_) => "end",
            _ => "other",
        })
        .collect();
    assert_eq!(
        kinds,
        [
            "start",
            "unhandled",
            "thread",
            "thread",
            "contact",
            "range",
            "message-range",
            "message",
            "end"
        ]
    );
    let plain: Vec<_> = all
        .iter()
        .filter_map(|record| match record {
            Record::Thread(thread) if thread.encryption() == ThreadEncryption::NotEncrypted => {
                Some(thread.thread_key)
            }
            _ => None,
        })
        .collect();
    assert_eq!(plain, [THREAD]);
}

#[test]
fn send_response_confirms_the_optimistic_message() {
    let echo = message_row(81, &[(10, int(VIEWER))]);
    let tree = block(vec![
        json!([4, 0, 1, call("taskExists", vec![int(5)])]),
        json!([
            23,
            [2, 0],
            block(vec![
                call("replaceOptimsiticMessage", vec![json!(OTID), json!(MID)]),
                call(
                    "mailboxTaskCompletionApiOnTaskCompletion",
                    vec![int(5), json!(true)]
                ),
                call("removeTask", vec![int(5)]),
            ]),
            call(
                "handleFailedTask",
                vec![int(5), json!(OTID), json!("Synthetic rejection")]
            ),
        ]),
        call("insertMessage", echo),
    ]);
    let response = decode(tree);
    let guarded: Vec<_> = response
        .calls
        .iter()
        .map(|call| (call.name.as_str(), call.guarded_by_local_state))
        .collect();
    assert_eq!(
        guarded,
        [
            ("taskExists", false),
            ("replaceOptimsiticMessage", true),
            ("mailboxTaskCompletionApiOnTaskCompletion", true),
            ("removeTask", true),
            ("insertMessage", false),
        ]
    );
    assert_eq!(response.not_taken.len(), 1);
    let all = records(&response).unwrap();
    assert_eq!(all[0], Record::Task(TaskSignal::Exists { task_id: 5 }));
    let Record::SendConfirmed(confirmed) = &all[1] else {
        panic!()
    };
    assert_eq!(
        (
            confirmed.offline_threading_id.as_str(),
            confirmed.message_id.as_str()
        ),
        (OTID, MID)
    );
    assert_eq!(
        all[2],
        Record::Task(TaskSignal::Completed {
            task_id: 5,
            success: true
        })
    );
    let Record::Message(message) = &all[4] else {
        panic!()
    };
    assert_eq!(message.offline_threading_id.as_deref(), Some(OTID));
    assert_eq!(message.sender_id, Some(VIEWER));
    assert!(
        all.iter()
            .all(|record| !matches!(record, Record::Task(TaskSignal::Failed(_))))
    );
}

#[test]
fn debug_output_hides_chat_content() {
    let thread = one("deleteThenInsertThread", thread_row(90, Some(89))).unwrap();
    let message = one("upsertMessage", message_row(82, &[])).unwrap();
    let contact = one(
        "verifyContactRowExists",
        row(4, &[(0, int(PEER)), (3, json!("Alex Example"))]),
    )
    .unwrap();
    let start = one(
        "executeFirstBlockForSyncTransaction",
        row(
            9,
            &[
                (0, int(1)),
                (2, json!("opaque-cursor-a")),
                (3, json!("opaque-cursor-b")),
            ],
        ),
    )
    .unwrap();
    let unhandled = one("setRegionHint", vec![json!("synthetic-region")]).unwrap();
    let shown = format!("{thread:?} {message:?} {contact:?} {start:?} {unhandled:?}");
    for secret in [
        "Climbing club",
        "See you at the crag",
        "example.invalid",
        "Hello from a synthetic test",
        MID,
        OTID,
        "Alex Example",
        "opaque-cursor",
        "synthetic-region",
    ] {
        assert!(!shown.contains(secret), "{secret} leaked: {shown}");
    }
    assert!(shown.contains("text: <27 bytes>"), "{shown}");
    assert!(shown.contains(&format!("thread_key: {THREAD}")), "{shown}");
}

#[test]
fn record_errors_display_their_cause() {
    let error = RecordError::MissingValue {
        procedure: "taskExists",
        index: 0,
    };
    assert_eq!(
        error.to_string(),
        "LightSpeed record rejected: MissingValue { procedure: \"taskExists\", index: 0 }"
    );
}

#[test]
fn reactions_and_typing_keep_their_distinct_columns_and_hide_content() {
    let update = |action| Record::Reaction(ReactionUpdate {
        thread_key: THREAD, actor_id: PEER, message_id: MID.into(), action
    });
    let set = one("upsertReaction", vec![int(THREAD), int(T0), json!(MID), int(PEER), json!("👍"), int(1)]).unwrap();
    assert_eq!(set, update(ReactionAction::Set { timestamp_ms: T0, emoji: "👍".into() }));
    assert_eq!(one("deleteReaction", vec![int(THREAD), json!(MID), int(PEER)]).unwrap(), update(ReactionAction::Delete));
    assert_eq!(one("replaceOptimisticReaction", vec![int(THREAD), int(PEER), json!(MID)]).unwrap(), update(ReactionAction::Replaced));
    for typing in [true, false] {
        let row = one("updateTypingIndicator", vec![int(THREAD), int(PEER), json!(typing)]).unwrap();
        assert_eq!(row, Record::Typing(TypingIndicator { thread_key: THREAD, sender_id: PEER, typing }));
        let debug = format!("{set:?} {row:?}");
        for private in [MID, "👍", &PEER.to_string(), &THREAD.to_string()] { assert!(!debug.contains(private)); }
    }
    assert!(one("deleteReaction", vec![int(THREAD), json!(""), int(PEER)]).is_err());
    assert!(one("updateTypingIndicator", vec![int(THREAD), int(PEER), int(1)]).is_err());
}

#[test]
fn edits_have_a_monotonic_count_and_redacted_replacement() {
    let update=one("editMessage",vec![json!(MID),int(2),json!("synthetic replacement"),int(5)]).unwrap();
    assert!(!format!("{update:?}").contains("synthetic"));
    let Record::MessageEdited(edit)=update else {panic!()};
    assert_eq!((edit.message_id.as_str(),edit.text.as_str(),edit.edit_count),(MID,"synthetic replacement",5));
    for (name,index) in [("upsertMessage",68),("insertMessage",68),("deleteThenInsertMessage",67)] {
        let Record::Message(m)=one(name,message_row(72,&[(index,int(3))])).unwrap() else {panic!()};
        assert_eq!(m.edit_count,Some(3));
    }
}

#[test]
fn thread_mute_setting_is_typed_only_when_its_columns_check_out() {
    let name = "updateThreadMuteSetting";
    for expire in [-1, 0, T0] {
        let record = one(name, vec![int(THREAD), int(expire), json!([9])]).unwrap();
        assert_eq!(
            record,
            Record::ThreadMute(ThreadMute {
                thread_key: THREAD,
                expire_time_ms: expire
            })
        );
        assert!(!format!("{record:?}").contains(&THREAD.to_string()));
    }
    for args in [
        vec![],
        vec![int(THREAD)],
        vec![int(0), int(-1)],
        vec![json!("1"), int(-1)],
        vec![int(THREAD), json!([9])],
    ] {
        assert!(
            matches!(one(name, args), Ok(Record::Unhandled { .. })),
            "a different shape must not stop a sync"
        );
    }
}

#[test]
fn block_status_is_typed_only_when_its_first_three_columns_check_out() {
    let name = "resetUserBlockStatus";
    let record = one(name, vec![int(PEER), int(1), json!(true), int(2), int(T0)]).unwrap();
    assert_eq!(
        record,
        Record::UserBlockStatus(UserBlockStatus {
            contact_id: PEER,
            action: 1,
            success: true,
            blocked_by_viewer_status: Some(2),
            unblocked_since_ms: Some(T0),
        })
    );
    assert!(!format!("{record:?}").contains(&PEER.to_string()));
    assert_eq!(
        one(name, vec![int(PEER), int(0), json!(false), json!("odd")]).unwrap(),
        Record::UserBlockStatus(UserBlockStatus {
            contact_id: PEER,
            action: 0,
            success: false,
            blocked_by_viewer_status: None,
            unblocked_since_ms: None,
        })
    );
    for args in [
        vec![],
        vec![int(PEER), int(1)],
        vec![int(0), int(1), json!(true)],
        vec![json!("1"), int(1), json!(true)],
        vec![int(PEER), int(1), json!([9])],
    ] {
        assert!(
            matches!(one(name, args), Ok(Record::Unhandled { .. })),
            "a different shape must not stop a sync"
        );
    }
}

#[test]
fn thread_rows_read_the_mute_column_and_ignore_a_wrong_one() {
    let mute = |name: &str, len: usize, value: Option<Json>| {
        let mut args = thread_row(len, None);
        if let Some(value) = value {
            args[14] = value;
        }
        match one(name, args).unwrap() {
            Record::Thread(thread) => thread.mute_expire_time_ms,
            other => panic!("{other:?}"),
        }
    };
    for (name, len) in [("deleteThenInsertThread", 90), ("updateOrInsertThread", 40)] {
        assert_eq!(mute(name, len, Some(int(-1))), Some(-1));
        assert_eq!(mute(name, len, Some(int(0))), Some(0));
        assert_eq!(mute(name, len, None), None);
        assert_eq!(mute(name, len, Some(json!("soon"))), None);
    }
    assert_eq!(mute("updateOrInsertThread", 11, None), None);
}

const POLL: i64 = 300_000_000_000_003;

fn poll_row(response: &LightSpeedResponse) -> Vec<PollRow> {
    records(response)
        .expect("a poll row never fails a batch")
        .into_iter()
        .filter_map(|record| match record {
            Record::Poll(row) => Some(row),
            _ => None,
        })
        .collect()
}

fn single_poll(name: &str, args: Vec<Json>) -> Option<PollRow> {
    match one(name, args).expect("a poll row never fails a batch") {
        Record::Poll(row) => Some(row),
        Record::Unhandled { .. } => None,
        other => panic!("unexpected {other:?}"),
    }
}

fn option_args(len: usize) -> Vec<Json> {
    let mut args = row(
        9,
        &[
            (0, int(11)),
            (1, int(POLL)),
            (2, json!("Ramen")),
            (4, int(77)),
            (5, int(THREAD)),
            (6, int(T0)),
            (7, json!(MID)),
            (8, int(1)),
        ],
    );
    args.truncate(len);
    args
}

fn vote_args() -> Vec<Json> {
    row(8, &[(0, int(11)), (1, int(POLL)), (2, int(PEER)), (3, int(T0)), (5, int(THREAD)), (6, json!(MID)), (7, int(4))])
}

#[test]
fn poll_rows_read_each_procedures_own_positions() {
    let summary = row(5, &[(0, int(POLL)), (1, int(THREAD)), (2, json!(MID)), (3, int(T0)), (4, int(1))]);
    for name in ["addPollForThread", "updatePollAdminMessageSummary"] {
        let seen = single_poll(name, summary.clone()).unwrap();
        assert_eq!((seen.poll_id, seen.thread_key, seen.creation), (POLL, Some(THREAD), Some(true)));
        assert_eq!(seen.message_id.as_deref(), Some(MID));
        assert!(seen.change == PollChange::Seen);
    }
    let verify = row(5, &[(0, int(THREAD)), (1, int(POLL)), (4, int(4))]);
    let seen = single_poll("verifyPollExists", verify).unwrap();
    assert_eq!((seen.poll_id, seen.thread_key, seen.creation), (POLL, Some(THREAD), Some(false)));

    let option = PollChange::Option { option_id: 11, text: "Ramen".into(), sort_key: Some(77) };
    let v1 = single_poll("addPollOption", option_args(9)).unwrap();
    assert!(v1.change == option);
    assert_eq!((v1.thread_key, v1.message_id, v1.creation, v1.timestamp_ms), (None, None, None, 0));
    let v2 = single_poll("addPollOptionV2", option_args(9)).unwrap();
    assert!(v2.change == option);
    assert_eq!((v2.thread_key, v2.creation, v2.timestamp_ms), (Some(THREAD), Some(true), T0));

    for (name, removed) in [("addPollVote", false), ("addPollVoteV2", false), ("removePollVoteV2", true)] {
        let vote = single_poll(name, vote_args()).unwrap();
        assert!(vote.change == PollChange::Vote { option_id: 11, voter_id: PEER, removed });
        assert_eq!((vote.poll_id, vote.thread_key, vote.timestamp_ms), (POLL, Some(THREAD), T0));
    }
}

#[test]
fn short_and_hostile_poll_rows_stay_unhandled_or_lose_only_the_odd_column() {
    // Cut anywhere, a row either still names its poll, option and text, or is left alone.
    for len in 0..9 {
        assert_eq!(single_poll("addPollOption", option_args(len)).is_some(), len >= 3, "{len}");
    }
    for len in 0..3 {
        let mut args = vote_args();
        args.truncate(len);
        assert!(single_poll("removePollVoteV2", args).is_none());
    }
    let long = json!("x".repeat(3_000));
    for (index, value) in [
        (0, int(0)),
        (0, json!("11")),
        (1, int(-1)),
        (1, Json::Null),
        (2, json!("")),
        (2, int(5)),
        (2, long),
    ] {
        let mut args = option_args(9);
        args[index] = value.clone();
        assert!(single_poll("addPollOptionV2", args).is_none(), "{index} {value}");
    }
    let mut args = option_args(9);
    args[4] = json!("first");
    args[5] = json!("here");
    args[6] = int(-9);
    args[7] = json!("mid\u{1}");
    args[8] = Json::Null;
    let odd = single_poll("addPollOptionV2", args).unwrap();
    assert_eq!((odd.thread_key, odd.message_id, odd.creation, odd.timestamp_ms), (None, None, None, 0));

    // One bad row does not stop its neighbours.
    let mut bad = vote_args();
    bad[2] = json!([9]);
    let response = decode(block(vec![call("addPollVote", bad), call("addPollVote", vote_args())]));
    assert_eq!(poll_row(&response).len(), 1);
    let debug = format!("{:?}", poll_row(&response));
    assert!(!debug.contains("200000000000002") && debug.contains("PollVote"));
}

fn card_call(question: &str, options: usize) -> Json {
    let mut fields = vec![
        (25, int(THREAD)),
        (30, json!(MID)),
        (32, json!(POLL.to_string())),
        (70, json!(question)),
    ];
    for (n, (id_at, text_at)) in [(73, 74), (81, 82), (89, 90)].into_iter().take(options).enumerate() {
        fields.push((id_at, int(11 + n as i64)));
        fields.push((text_at, json!(format!("Choice {n}"))));
    }
    call("insertXmaAttachment", row(100, &fields))
}

fn cta_call(kind: &str) -> Json {
    call("insertAttachmentCta", row(9, &[(1, json!(POLL.to_string())), (7, json!(kind))]))
}

fn poll_cards(members: Vec<Json>) -> Vec<PollRow> {
    poll_row(&decode(block(members)))
}

#[test]
fn a_poll_card_gives_the_question_and_is_marked_when_its_button_says_so() {
    let cards = poll_cards(vec![card_call("Where to?", 2), cta_call("xma_poll_details_card")]);
    assert_eq!(cards.len(), 1);
    assert_eq!((cards[0].poll_id, cards[0].thread_key), (POLL, Some(THREAD)));
    assert_eq!(cards[0].message_id.as_deref(), Some(MID));
    let PollChange::Card { question, options, declared } = &cards[0].change else { panic!("card") };
    assert!(*declared);
    assert_eq!(question, "Where to?");
    assert_eq!(options, &vec![(11, "Choice 0".to_owned()), (12, "Choice 1".to_owned())]);

    // Without the button, or with another one, the card stays unmarked.
    for members in [vec![card_call("Where to?", 3)], vec![card_call("Where to?", 3), cta_call("xma_web_url")]] {
        let cards = poll_cards(members);
        let PollChange::Card { declared, options, .. } = &cards[0].change else { panic!("card") };
        assert!(!declared);
        assert_eq!(options.len(), 3);
    }
    // Nothing to show: no question and no mark, or a cut row.
    assert!(poll_cards(vec![card_call("", 2)]).is_empty());
    let bare = |attachment: Json| {
        call("insertXmaAttachment", row(40, &[(25, int(THREAD)), (30, json!(MID)), (32, attachment)]))
    };
    assert!(poll_cards(vec![bare(json!([9])), cta_call("xma_poll_x")]).is_empty());
    assert!(poll_cards(vec![bare(json!("not a number")), cta_call("xma_poll_x")]).is_empty());
    assert_eq!(poll_cards(vec![bare(int(POLL)), cta_call("xma_poll_x")]).len(), 1);
}
