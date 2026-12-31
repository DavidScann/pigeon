#![cfg(feature = "app-bridge")]
//! Text ID JSON boundary tests. No session, socket, credential, or real account is opened.
use serde_json::{Value, json};

fn ask(body: Value) -> Value {
    serde_json::from_str(&messenger_android::app_bridge::answer(json!({
        "op": "chat", "inbox": "", "account": "", "thread": "", "ask": body,
    }).to_string().as_bytes())).unwrap()
}

#[test]
fn local_ids_are_positive_exact_decimal_strings_and_distinct() {
    let mut previous = 0i64;
    for _ in 0..64 {
        let answer = ask(json!({ "new_send_id": {} }));
        assert_eq!(answer["ok"], true, "{answer}");
        let text = answer["id"].as_str().expect("64-bit ID must not cross JSON as a number");
        let id: i64 = text.parse().unwrap();
        assert!(id > previous && id > 9_007_199_254_740_992);
        assert_eq!(text, id.to_string());
        previous = id;
    }
}

#[test]
fn invalid_ids_are_rejected_before_a_session_or_send_is_used() {
    for invalid in ["", "0", "-42", "+42", "042", " 42", "42 ", "1e9", "9223372036854775808"] {
        let answer = ask(json!({ "text": { "text": "Synthetic text", "send_id": invalid } }));
        assert_eq!(answer, json!({ "ok": false, "error": "send_id" }));
    }
    for invalid in [json!(9007199254740993u64), json!(true), json!({})] {
        assert_eq!(ask(json!({ "text": { "text": "Synthetic text", "send_id": invalid } }))["error"], "question");
    }
}

#[test]
fn named_and_legacy_text_reply_mention_and_link_requests_still_require_a_session() {
    let id = ask(json!({ "new_send_id": {} }))["id"].clone();
    for mut text in [
        json!({ "text": "Synthetic text" }),
        json!({ "text": "Synthetic reply", "reply": "synthetic-target" }),
        json!({ "text": "@Generated text", "mentions": [{ "person": "200", "at": 0, "length": 10 }] }),
        json!({ "text": "https://example.invalid/synthetic", "card": {
            "matched": "https://example.invalid/synthetic", "url": "https://example.invalid/synthetic", "title": "Generated" } }),
    ] {
        assert_eq!(ask(json!({ "text": text.clone() }))["error"], "no_session");
        text["send_id"] = id.clone();
        assert_eq!(ask(json!({ "text": text }))["error"], "no_session");
    }
    for id in [Value::Null, id] {
        assert_eq!(ask(json!({ "large_emoji": { "emoji": "👍", "size": 2, "send_id": id } }))["error"], "no_session");
    }
}

#[test]
fn message_edits_and_other_operations_cannot_accept_a_text_send_id() {
    for body in [
        json!({ "edit": { "message": "synthetic-target", "text": "Synthetic edit", "send_id": "42" } }),
        json!({ "copy_sticker": { "source": "synthetic-room", "message": "synthetic-target", "send_id": "42" } }),
        json!({ "new_send_id": { "text": "Synthetic unexpected input" } }),
    ] {
        assert_eq!(ask(body), json!({ "ok": false, "error": "question" }));
    }
}
