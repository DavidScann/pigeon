use messenger_android::{MAX_ACTION_BYTES, MAX_SNAPSHOT_BYTES, dispatch};
use messenger_core::{ChatStore, MessageStatus};
use serde_json::{Value, json};

fn call(snapshot: &str, action: Value) -> Value {
    serde_json::from_str(&dispatch(snapshot, &action.to_string())).unwrap()
}
fn snapshot(response: &Value) -> &str {
    response["snapshot"].as_str().unwrap()
}

#[test]
fn seed_is_shared_core_and_repeated_calls_are_deterministic() {
    let initial = call("", json!({"type":"init"}));
    assert_eq!(initial["version"], 1);
    assert_eq!(initial["ok"], true);
    let actual = ChatStore::from_snapshot_json(snapshot(&initial).as_bytes()).unwrap();
    assert_eq!(actual, ChatStore::demo());
    assert_eq!(initial["state"]["threads"][0]["title"], "Maya Chen");
    for _ in 0..100 {
        assert_eq!(call(snapshot(&initial), json!({"type":"init"})), initial);
    }
}

#[test]
fn draft_send_reaction_and_selection_round_trip_through_core_snapshot() {
    let opened = call("", json!({"type":"open_thread", "thread_id":1}));
    assert_eq!(opened["state"]["selected_thread"], 1);
    assert_eq!(opened["state"]["threads"][0]["unread_count"], 0);
    let drafted = call(
        snapshot(&opened),
        json!({"type":"set_draft", "thread_id":1,"text":"Native draft 🦀"}),
    );
    let persisted = ChatStore::from_snapshot_json(snapshot(&drafted).as_bytes()).unwrap();
    assert_eq!(persisted.thread(1).unwrap().draft, "Native draft 🦀");
    let sent = call(
        snapshot(&drafted),
        json!({"type":"send_message", "thread_id":1,"text":"  Native send 🦀  ","now_ms":1}),
    );
    assert_eq!(sent["ok"], true);
    let message_id = sent["result"]["message_id"].as_u64().unwrap();
    let restored = ChatStore::from_snapshot_json(snapshot(&sent).as_bytes()).unwrap();
    let thread = restored.thread(1).unwrap();
    assert!(thread.draft.is_empty());
    assert_eq!(thread.messages.last().unwrap().body, "Native send 🦀");
    assert_eq!(
        thread.messages.last().unwrap().status,
        MessageStatus::LocalOnly
    );
    let reacted = call(
        snapshot(&sent),
        json!({"type":"toggle_reaction","thread_id":1,"message_id":message_id,"emoji":"👍"}),
    );
    let restored = ChatStore::from_snapshot_json(snapshot(&reacted).as_bytes()).unwrap();
    assert_eq!(
        restored
            .thread(1)
            .unwrap()
            .messages
            .last()
            .unwrap()
            .reactions[0]
            .count,
        1
    );
    let toggled = call(
        snapshot(&reacted),
        json!({"type":"toggle_reaction","thread_id":1,"message_id":message_id,"emoji":"👍"}),
    );
    assert!(
        ChatStore::from_snapshot_json(snapshot(&toggled).as_bytes())
            .unwrap()
            .thread(1)
            .unwrap()
            .messages
            .last()
            .unwrap()
            .reactions
            .is_empty()
    );
    let closed = call(snapshot(&toggled), json!({"type":"close_thread"}));
    assert!(closed["state"]["selected_thread"].is_null());
}

#[test]
fn search_uses_shared_core_names_and_messages_without_mutation() {
    let initial = call("", json!({"type":"init"}));
    for (query, ids) in [
        ("maya", vec![1]),
        ("album", vec![3]),
        ("missing-query", vec![]),
    ] {
        let searched = call(snapshot(&initial), json!({"type":"search","query":query}));
        assert_eq!(searched["visible_thread_ids"], json!(ids));
        assert_eq!(snapshot(&searched), snapshot(&initial));
    }
}

#[test]
fn invalid_actions_and_core_errors_preserve_valid_state() {
    let initial = call("", json!({"type":"init"}));
    for action in [
        json!({"type":"open_thread","thread_id":999}),
        json!({"type":"send_message","thread_id":1,"text":"  ","now_ms":0}),
        json!({"type":"toggle_reaction","thread_id":1,"message_id":1,"emoji":"bad reaction"}),
        json!({"type":"set_draft","thread_id":1,"text":"x".repeat(20_001)}),
        json!({"type":"unknown"}),
        json!({"type":"init","unexpected":true}),
    ] {
        let failed = call(snapshot(&initial), action);
        assert_eq!(failed["ok"], false);
        assert!(failed["error"]["code"].is_string());
        assert_eq!(snapshot(&failed), snapshot(&initial));
    }
    let malformed: Value = serde_json::from_str(&dispatch(snapshot(&initial), "not JSON")).unwrap();
    assert_eq!(malformed["error"]["code"], "action_invalid");
    assert_eq!(snapshot(&malformed), snapshot(&initial));
}

#[test]
fn action_that_would_exceed_snapshot_limit_preserves_readable_state() {
    let mut store = ChatStore::demo();
    let body = "x".repeat(20_000);
    for _ in 0..414 {
        store.send_message(1, body.clone(), 1).unwrap();
    }
    let input = String::from_utf8(store.to_snapshot_json().unwrap()).unwrap();
    assert!(input.len() <= MAX_SNAPSHOT_BYTES);
    let mut expected_oversized = store.clone();
    expected_oversized.send_message(1, body.clone(), 1).unwrap();
    assert!(expected_oversized.to_snapshot_json().unwrap().len() > MAX_SNAPSHOT_BYTES);

    let rejected = call(
        &input,
        json!({"type":"send_message", "thread_id":1, "text":body, "now_ms":1}),
    );
    assert_eq!(rejected["ok"], false);
    assert_eq!(rejected["error"]["code"], "snapshot_too_large");
    assert_eq!(snapshot(&rejected), input);
    assert!(rejected["result"].is_null());
    let restored = ChatStore::from_snapshot_json(snapshot(&rejected).as_bytes()).unwrap();
    assert_eq!(restored, store);
    let reopened = call(snapshot(&rejected), json!({"type":"init"}));
    assert_eq!(reopened["ok"], true);
    assert_eq!(snapshot(&reopened), input);
}

#[test]
fn compact_input_over_canonical_limit_never_emits_an_unreadable_snapshot() {
    let mut store = ChatStore::demo();
    for _ in 0..415 {
        store.send_message(1, "x".repeat(20_000), 1).unwrap();
    }
    let canonical = store.to_snapshot_json().unwrap();
    let compact = serde_json::from_slice::<Value>(&canonical)
        .unwrap()
        .to_string();
    assert!(compact.len() < MAX_SNAPSHOT_BYTES);
    assert!(canonical.len() > MAX_SNAPSHOT_BYTES);
    assert!(ChatStore::from_snapshot_json(compact.as_bytes()).is_ok());
    let original = compact.clone();
    for action in [
        json!({"type":"init"}),
        json!({"type":"unknown"}),
        json!({"type":"send_message", "thread_id":1, "text":"safe mutation", "now_ms":1}),
        json!({"type":"set_draft", "thread_id":1, "text":"draft"}),
    ] {
        let rejected = call(&compact, action);
        assert_eq!(rejected["ok"], false);
        assert_eq!(rejected["error"]["code"], "snapshot_too_large");
        assert!(rejected["snapshot"].is_null());
        assert!(rejected["state"].is_null());
        assert!(rejected["result"].is_null());
        assert_eq!(compact, original);
    }
    let oversized_action: Value =
        serde_json::from_str(&dispatch(&compact, &"x".repeat(MAX_ACTION_BYTES + 1))).unwrap();
    assert!(oversized_action["snapshot"].is_null());
    assert!(oversized_action["state"].is_null());
}

#[test]
fn invalid_or_excessive_snapshots_never_seed_over_corruption() {
    for text in ["not JSON".to_owned(), "x".repeat(MAX_SNAPSHOT_BYTES + 1)] {
        let failed = call(&text, json!({"type":"init"}));
        assert_eq!(failed["ok"], false);
        assert!(failed["snapshot"].is_null());
        assert!(failed["state"].is_null());
    }
    let initial = call("", json!({"type":"init"}));
    let mut corrupt: Value = serde_json::from_str(snapshot(&initial)).unwrap();
    corrupt["store"]["next_message_id"] = json!(1);
    assert_eq!(
        call(&corrupt.to_string(), json!({"type":"init"}))["error"]["code"],
        "snapshot_invalid"
    );
    let failed: Value = serde_json::from_str(&dispatch(
        snapshot(&initial),
        &"x".repeat(MAX_ACTION_BYTES + 1),
    ))
    .unwrap();
    assert_eq!(failed["error"]["code"], "action_too_large");
    assert_eq!(snapshot(&failed), snapshot(&initial));
}
