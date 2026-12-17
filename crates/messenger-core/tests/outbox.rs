use messenger_core::{
    outbox::{AcceptanceResult, EnqueueResult, Outbox, OutboxError, OutboxState},
    ChatStore, MessageStatus, MAX_MESSAGE_CHARS,
};
use serde_json::{json, Value};

fn queued() -> Outbox {
    let mut outbox = Outbox::new();
    outbox.enqueue("account-a", "op-1", 1, "Hello").unwrap();
    outbox
}

fn snapshot(outbox: &Outbox) -> Value {
    serde_json::from_slice(&outbox.to_snapshot_json().unwrap()).unwrap()
}

#[test]
fn operation_keys_are_account_scoped_and_conflicts_preserve_all_state() {
    let mut outbox = queued();
    assert_eq!(
        outbox
            .enqueue("account-a", "op-1", 1, "  Hello \n")
            .unwrap(),
        EnqueueResult::AlreadyPresent
    );
    let before = outbox.clone();
    assert!(matches!(
        outbox.enqueue("account-a", "op-1", 1, "different"),
        Err(OutboxError::ConflictingOperation)
    ));
    assert_eq!(outbox, before);
    assert!(matches!(
        outbox.enqueue("account-a", "op-1", 2, "Hello"),
        Err(OutboxError::ConflictingOperation)
    ));
    assert_eq!(outbox, before);
    assert_eq!(
        outbox
            .enqueue("account-b", "op-1", 2, "other account")
            .unwrap(),
        EnqueueResult::Enqueued
    );
    assert_eq!(outbox.entry("account-a", "op-1").unwrap().body, "Hello");
    assert_eq!(
        outbox.entry("account-b", "op-1").unwrap().body,
        "other account"
    );
    assert!(outbox.entry("account-c", "op-1").is_none());
    assert!(outbox.eligible("account-c", u64::MAX).is_empty());
}

#[test]
fn payload_validation_counts_unicode_and_never_mutates_on_error() {
    let mut outbox = queued();
    let before = outbox.clone();
    for (account, operation, thread, body) in [
        ("", "op-2", 1, "text"),
        ("account a", "op-2", 1, "text"),
        ("account-a", "op\n2", 1, "text"),
        ("account-a", "op-2", 0, "text"),
        ("account-a", "op-2", 1, " \n "),
    ] {
        assert!(outbox.enqueue(account, operation, thread, body).is_err());
        assert_eq!(outbox, before);
    }
    assert!(outbox
        .enqueue("account-a", "op-2", 1, &"🙂".repeat(MAX_MESSAGE_CHARS + 1))
        .is_err());
    assert_eq!(outbox, before);
    outbox
        .enqueue("account-a", "op-2", 1, &"🙂".repeat(MAX_MESSAGE_CHARS))
        .unwrap();
    assert_eq!(outbox.entries()[1].body.chars().count(), MAX_MESSAGE_CHARS);
}

#[test]
fn caller_time_controls_eligibility_and_retries_keep_operation_identity() {
    let mut outbox = queued();
    outbox.enqueue("account-a", "op-2", 1, "Second").unwrap();
    outbox.enqueue("account-b", "op-1", 1, "Other").unwrap();
    let first = outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    outbox.retry("account-a", "op-1", first, 100).unwrap();
    assert_eq!(
        outbox
            .eligible("account-a", 99)
            .iter()
            .map(|e| e.operation_id.as_str())
            .collect::<Vec<_>>(),
        ["op-2"]
    );
    let before = outbox.clone();
    assert!(matches!(
        outbox.begin_attempt("account-a", "op-1", 99),
        Err(OutboxError::NotEligible)
    ));
    assert_eq!(outbox, before);
    assert_eq!(
        outbox
            .eligible("account-a", 100)
            .iter()
            .map(|e| e.operation_id.as_str())
            .collect::<Vec<_>>(),
        ["op-1", "op-2"]
    );
    let second = outbox.begin_attempt("account-a", "op-1", 100).unwrap();
    assert!(second.value() > first.value());
    let before = outbox.clone();
    assert!(matches!(
        outbox.accept("account-a", "op-1", first, "old-result"),
        Err(OutboxError::StaleAttempt)
    ));
    assert!(matches!(
        outbox.retry("account-a", "op-1", first, 0),
        Err(OutboxError::StaleAttempt)
    ));
    assert!(matches!(
        outbox.fail("account-a", "op-1", first, "old failure"),
        Err(OutboxError::StaleAttempt)
    ));
    assert_eq!(outbox, before);
}

#[test]
fn every_transition_rejects_wrong_account_or_another_accounts_attempt() {
    let mut outbox = queued();
    outbox.enqueue("account-b", "op-1", 1, "Other").unwrap();
    let token_a = outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    let token_b = outbox.begin_attempt("account-b", "op-1", 0).unwrap();
    let before = outbox.clone();
    assert!(matches!(
        outbox.begin_attempt("absent-account", "op-1", 0),
        Err(OutboxError::UnknownOperation)
    ));
    for account in ["account-b", "absent-account"] {
        assert!(outbox.retry(account, "op-1", token_a, 100).is_err());
        assert_eq!(outbox, before);
        assert!(outbox.fail(account, "op-1", token_a, "rejected").is_err());
        assert_eq!(outbox, before);
        assert!(outbox.accept(account, "op-1", token_a, "result").is_err());
        assert_eq!(outbox, before);
    }
    assert!(outbox
        .accept("account-a", "op-1", token_b, "result")
        .is_err());
    assert_eq!(outbox, before);
    assert_eq!(outbox.eligible("account-a", u64::MAX).len(), 0);
}

#[test]
fn acceptance_is_idempotent_but_conflicting_or_invalid_completions_are_not() {
    let mut outbox = queued();
    let token = outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    let before = outbox.clone();
    assert!(outbox.accept("account-a", "op-1", token, " ").is_err());
    assert!(outbox
        .fail("account-a", "op-1", token, "bad\nreason")
        .is_err());
    assert_eq!(outbox, before);
    assert_eq!(
        outbox
            .accept("account-a", "op-1", token, "opaque-result")
            .unwrap(),
        AcceptanceResult::Applied
    );
    let accepted = outbox.clone();
    assert_eq!(
        outbox
            .accept("account-a", "op-1", token, "opaque-result")
            .unwrap(),
        AcceptanceResult::AlreadyApplied
    );
    assert!(outbox
        .accept("account-a", "op-1", token, "conflict")
        .is_err());
    assert!(outbox.retry("account-a", "op-1", token, 0).is_err());
    assert!(outbox
        .fail("account-a", "op-1", token, "late failure")
        .is_err());
    assert!(outbox.begin_attempt("account-a", "op-1", 0).is_err());
    assert_eq!(outbox, accepted);
    assert_eq!(
        outbox.enqueue("account-a", "op-1", 1, "Hello").unwrap(),
        EnqueueResult::AlreadyPresent
    );
    assert_eq!(outbox, accepted);
    let mut restored = Outbox::from_snapshot_json(&outbox.to_snapshot_json().unwrap()).unwrap();
    assert_eq!(restored, accepted);
    assert_eq!(
        restored
            .accept("account-a", "op-1", token, "opaque-result")
            .unwrap(),
        AcceptanceResult::AlreadyApplied
    );
}

#[test]
fn permanent_failure_is_terminal_and_survives_round_trip() {
    let mut outbox = queued();
    let token = outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    outbox
        .fail("account-a", "op-1", token, "adapter rejected")
        .unwrap();
    let before = outbox.clone();
    assert!(outbox.retry("account-a", "op-1", token, 0).is_err());
    assert!(outbox
        .accept("account-a", "op-1", token, "late-result")
        .is_err());
    assert!(outbox.begin_attempt("account-a", "op-1", 0).is_err());
    assert_eq!(outbox, before);
    assert!(outbox.eligible("account-a", u64::MAX).is_empty());
    assert_eq!(
        Outbox::from_snapshot_json(&outbox.to_snapshot_json().unwrap()).unwrap(),
        before
    );
}

#[test]
fn recovery_retains_order_and_never_reuses_a_persisted_attempt_token() {
    let mut outbox = queued();
    outbox.enqueue("account-a", "op-2", 1, "Second").unwrap();
    outbox.enqueue("account-a", "op-3", 1, "Third").unwrap();
    let interrupted = outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    let deferred = outbox.begin_attempt("account-a", "op-2", 0).unwrap();
    outbox.retry("account-a", "op-2", deferred, 50).unwrap();
    let bytes = outbox.to_snapshot_json().unwrap();
    let mut restored = Outbox::from_snapshot_json(&bytes).unwrap();
    assert_eq!(
        snapshot(&restored)["next_attempt"],
        snapshot(&outbox)["next_attempt"]
    );
    assert_eq!(
        restored
            .eligible("account-a", 0)
            .iter()
            .map(|e| e.operation_id.as_str())
            .collect::<Vec<_>>(),
        ["op-1", "op-3"]
    );
    let before = restored.clone();
    assert!(restored
        .accept("account-a", "op-1", interrupted, "late")
        .is_err());
    assert_eq!(restored, before);
    let next = restored.begin_attempt("account-a", "op-1", 0).unwrap();
    assert!(next.value() > interrupted.value());
    assert!(next.value() > deferred.value());
    let mut restarted = Outbox::from_snapshot_json(&restored.to_snapshot_json().unwrap()).unwrap();
    let latest = restarted.begin_attempt("account-a", "op-1", 0).unwrap();
    assert!(latest.value() > next.value());
    let before = restarted.clone();
    assert!(matches!(
        restarted.accept("account-a", "op-1", next, "late"),
        Err(OutboxError::StaleAttempt)
    ));
    assert_eq!(restarted, before);
    assert_eq!(restarted.entry("account-a", "op-1").unwrap().body, "Hello");
}

#[test]
fn malformed_snapshots_and_rolled_back_token_counters_are_rejected() {
    let mut outbox = queued();
    outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    let valid = snapshot(&outbox);
    let original = outbox.clone();
    let mut cases = vec![json!({}), json!({"version": 1}), json!(null)];
    for (field, value) in [
        ("version", json!(2)),
        ("next_attempt", json!(0)),
        ("next_attempt", json!(1)),
        ("unexpected", json!(true)),
    ] {
        let mut bad = valid.clone();
        bad[field] = value;
        cases.push(bad);
    }
    for (field, value) in [
        ("account", json!("")),
        ("operation_id", json!("bad key")),
        ("thread_id", json!(0)),
        ("body", json!(" Hello ")),
        ("last_attempt", json!(null)),
        ("last_attempt", json!(0)),
        ("last_attempt", json!(2)),
        ("last_attempt", json!(3)),
        ("state", json!({"kind":"accepted","receipt":""})),
        ("state", json!({"kind":"unknown"})),
        ("state", json!({"kind":"in_flight","extra":true})),
    ] {
        let mut bad = valid.clone();
        bad["entries"][0][field] = value;
        cases.push(bad);
    }
    let mut duplicate_key = valid.clone();
    duplicate_key["entries"]
        .as_array_mut()
        .unwrap()
        .push(valid["entries"][0].clone());
    cases.push(duplicate_key);
    let mut duplicate_token = valid.clone();
    let mut other = valid["entries"][0].clone();
    other["account"] = json!("account-b");
    duplicate_token["entries"]
        .as_array_mut()
        .unwrap()
        .push(other);
    cases.push(duplicate_token);
    for bad in cases {
        let bytes = serde_json::to_vec(&bad).unwrap();
        assert!(
            Outbox::from_snapshot_json(&bytes).is_err(),
            "accepted {bad}"
        );
        assert_eq!(outbox, original);
    }
    assert!(Outbox::from_snapshot_json(b"{invalid").is_err());
    let mut future = valid;
    future["version"] = json!(u32::MAX);
    assert!(matches!(
        Outbox::from_snapshot_json(&serde_json::to_vec(&future).unwrap()),
        Err(OutboxError::UnsupportedVersion(u32::MAX))
    ));
}

#[test]
fn attempt_counter_exhaustion_cannot_partially_begin_work() {
    let mut value = snapshot(&queued());
    value["next_attempt"] = json!(u64::MAX);
    let mut outbox = Outbox::from_snapshot_json(&serde_json::to_vec(&value).unwrap()).unwrap();
    let before = outbox.clone();
    assert!(matches!(
        outbox.begin_attempt("account-a", "op-1", 0),
        Err(OutboxError::CounterExhausted)
    ));
    assert_eq!(outbox, before);
    assert_eq!(
        outbox.entries()[0].state,
        OutboxState::Queued { not_before_ms: 0 }
    );
}

#[test]
fn outbox_lifecycle_has_no_effect_on_demo_snapshot_or_message_status() {
    let mut store = ChatStore::demo();
    let before = store.to_snapshot_json().unwrap();
    let mut outbox = queued();
    let token = outbox.begin_attempt("account-a", "op-1", 0).unwrap();
    outbox
        .accept("account-a", "op-1", token, "adapter-result")
        .unwrap();
    assert_eq!(store.to_snapshot_json().unwrap(), before);
    let id = store.send_message(1, "still local", 0).unwrap();
    let message = store
        .thread(1)
        .unwrap()
        .messages
        .iter()
        .find(|m| m.id == id)
        .unwrap();
    assert_eq!(message.status, MessageStatus::LocalOnly);
    assert_eq!(outbox.entries().len(), 1);
}
