//! Step-tree evaluation tests. Every tree is synthetic, with invented IDs.

use super::*;
use serde_json::{Value as Json, json};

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

fn run_with(
    decoder: &Decoder,
    step: Json,
    declared: &[&str],
) -> Result<LightSpeedResponse, DecodeError> {
    decoder.decode_step_tree(&step, declared)
}

fn run(step: Json, declared: &[&str]) -> Result<LightSpeedResponse, DecodeError> {
    run_with(&Decoder::default(), step, declared)
}

fn limited(adjust: impl FnOnce(&mut DecodeLimits)) -> Decoder {
    let mut limits = DecodeLimits::default();
    adjust(&mut limits);
    Decoder::new(limits)
}

fn names(response: &[ProcedureCall]) -> Vec<&str> {
    response.iter().map(|call| call.name.as_str()).collect()
}

/// The arguments of the single call named `probe`.
fn probe(step: Json) -> Vec<Value> {
    probe_with(&Decoder::default(), step)
}

fn probe_with(decoder: &Decoder, step: Json) -> Vec<Value> {
    let response = run_with(decoder, step, &["probe", "check"]).expect("tree decodes");
    let found: Vec<_> = response
        .calls
        .into_iter()
        .filter(|call| call.name == "probe")
        .collect();
    assert_eq!(found.len(), 1);
    found.into_iter().next().unwrap().args
}

fn error(step: Json) -> DecodeError {
    run(step, &["probe", "check", "a", "b"]).expect_err("tree is refused")
}

#[test]
fn block_runs_members_in_order_through_nested_blocks() {
    let tree = block(vec![
        call("a", vec![]),
        block(vec![call("b", vec![]), block(vec![call("c", vec![])])]),
        block(vec![]),
        call("d", vec![]),
    ]);
    let response = run(tree, &["a", "b", "c", "d"]).unwrap();
    assert_eq!(names(&response.calls), ["a", "b", "c", "d"]);
    assert!(
        response
            .calls
            .iter()
            .all(|call| !call.guarded_by_local_state)
    );
    assert!(response.not_taken.is_empty());
    assert_eq!(response.opaque_steps, 0);
}

#[test]
fn call_evaluates_literal_and_step_arguments() {
    let args = probe(call(
        "probe",
        vec![
            json!("synthetic text"),
            json!(true),
            json!(null),
            json!(1.5),
            json!([9]),
            int(42),
            json!(7),
        ],
    ));
    assert_eq!(args.len(), 7);
    assert_eq!(args[0].as_str(), Some("synthetic text"));
    assert_eq!(args[1], Value::Bool(true));
    assert_eq!(args[2], Value::Null);
    assert_eq!(args[3], Value::F64(1.5));
    assert_eq!(args[4], Value::Undefined);
    assert_eq!(args[5], Value::I64(42));
    // A bare number is a double, never an i64.
    assert_eq!(args[6], Value::F64(7.0));
}

#[test]
fn a_call_used_as_a_value_is_recorded_and_yields_unknown() {
    let response = run(call("b", vec![call("a", vec![int(1)])]), &["a", "b"]).unwrap();
    assert_eq!(names(&response.calls), ["a", "b"]);
    assert_eq!(response.calls[1].args, [Value::Unknown]);
}

#[test]
fn i64_from_string_accepts_the_full_range() {
    for (text, expected) in [
        ("9223372036854775807", i64::MAX),
        ("-9223372036854775808", i64::MIN),
        ("0", 0),
        ("-0", 0),
        ("007", 7),
        ("100000000000000001", 100_000_000_000_000_001),
    ] {
        assert_eq!(
            probe(call("probe", vec![json!([19, text])])),
            [Value::I64(expected)],
            "{text}"
        );
    }
}

#[test]
fn i64_from_string_refuses_malformed_text() {
    for text in [
        "",
        "-",
        "--1",
        "+1",
        " 1",
        "1 ",
        "1.0",
        "1e3",
        "0x10",
        "9223372036854775808",
        "-9223372036854775809",
        "000000000000000000001",
        "\u{661}",
        "NaN",
    ] {
        assert_eq!(
            error(call("probe", vec![json!([19, text])])),
            DecodeError::InvalidI64,
            "{text:?}"
        );
    }
    let code = opcode::I64_FROM_STRING;
    assert_eq!(
        error(call("probe", vec![json!([19, 5])])),
        DecodeError::OperandType { opcode: code }
    );
    assert_eq!(
        error(call("probe", vec![json!([19, [9]])])),
        DecodeError::OperandType { opcode: code }
    );
    assert_eq!(
        error(call("probe", vec![json!([19])])),
        DecodeError::OperandCount {
            opcode: code,
            found: 0
        }
    );
    assert_eq!(
        error(call("probe", vec![json!([19, "1", "2"])])),
        DecodeError::OperandCount {
            opcode: code,
            found: 2
        }
    );
}

#[test]
fn undefined_takes_no_operands() {
    assert_eq!(probe(call("probe", vec![json!([9])])), [Value::Undefined]);
    assert_eq!(
        error(json!([9, 1])),
        DecodeError::OperandCount {
            opcode: opcode::UNDEFINED,
            found: 1
        }
    );
}

#[test]
fn store_then_load_reuses_a_value() {
    let tree = block(vec![
        json!([3, 0, int(7)]),
        json!([3, 65535, "x"]),
        call("probe", vec![json!([2, 0]), json!([2, 65535])]),
    ]);
    let args = probe(tree);
    assert_eq!(args[0], Value::I64(7));
    assert_eq!(args[1].as_str(), Some("x"));
}

#[test]
fn slots_must_be_written_and_in_range() {
    assert_eq!(
        error(call("probe", vec![json!([2, 4])])),
        DecodeError::UnsetSlot(4)
    );
    for slot in [json!(-1), json!("0"), json!(1.5), json!(null)] {
        assert_eq!(
            error(json!([2, slot])),
            DecodeError::OperandType {
                opcode: opcode::LOAD
            }
        );
    }
    assert_eq!(
        error(json!([3, 65536, 1])),
        DecodeError::ResourceLimit(Limit::Slot)
    );
    assert_eq!(
        error(json!([3, 0])),
        DecodeError::OperandCount {
            opcode: opcode::STORE,
            found: 1
        }
    );
}

#[test]
fn store_array_fills_slots_with_an_unknown_procedure_result() {
    let tree = block(vec![
        json!([4, 0, 2, call("check", vec![int(1)])]),
        call("probe", vec![json!([2, 0]), json!([2, 1])]),
    ]);
    let response = run(tree, &["check", "probe"]).unwrap();
    assert_eq!(names(&response.calls), ["check", "probe"]);
    assert_eq!(response.calls[1].args, [Value::Unknown, Value::Unknown]);
}

#[test]
fn store_array_spreads_an_array_result() {
    let array = json!([51, [51, [50], int(1)], int(2)]);
    let tree = block(vec![
        json!([4, 3, 3, array]),
        call("probe", vec![json!([2, 3]), json!([2, 4]), json!([2, 5])]),
    ]);
    assert_eq!(
        probe(tree),
        [Value::I64(1), Value::I64(2), Value::Undefined]
    );
}

#[test]
fn store_array_is_bounded() {
    let code = opcode::STORE_ARRAY;
    assert_eq!(
        error(json!([4, 0, 1])),
        DecodeError::OperandCount {
            opcode: code,
            found: 2
        }
    );
    assert_eq!(
        error(json!([4, 0, "1", [9]])),
        DecodeError::OperandType { opcode: code }
    );
    assert_eq!(
        error(json!([4, 0, 4097, [9]])),
        DecodeError::ResourceLimit(Limit::Collection)
    );
    assert_eq!(
        error(json!([4, 65535, 2, [9]])),
        DecodeError::ResourceLimit(Limit::Slot)
    );
    // Zero slots is a no-op that still runs its source.
    let response = run(json!([4, 65535, 0, call("a", vec![])]), &["a"]).unwrap();
    assert_eq!(names(&response.calls), ["a"]);
}

#[test]
fn undecidable_guard_follows_then_arm_and_dry_runs_else_arm() {
    let tree = block(vec![
        json!([4, 0, 1, call("taskExists", vec![int(9)])]),
        json!([
            23,
            [2, 0],
            call("removeTask", vec![int(9)]),
            call("issueNewError", vec![int(9)])
        ]),
        call("after", vec![]),
    ]);
    let response = run(
        tree,
        &["taskExists", "removeTask", "issueNewError", "after"],
    )
    .unwrap();
    assert_eq!(
        names(&response.calls),
        ["taskExists", "removeTask", "after"]
    );
    let guarded: Vec<_> = response
        .calls
        .iter()
        .map(|call| call.guarded_by_local_state)
        .collect();
    assert_eq!(guarded, [false, true, false]);
    assert_eq!(names(&response.not_taken), ["issueNewError"]);
    assert!(response.not_taken[0].guarded_by_local_state);
}

#[test]
fn else_dry_run_starts_from_the_state_before_the_condition() {
    let tree = block(vec![
        json!([3, 1, "before"]),
        json!([4, 0, 1, call("check", vec![])]),
        json!([
            23,
            [2, 0],
            [3, 1, "then"],
            block(vec![
                call("seen", vec![json!([2, 1])]),
                json!([3, 1, "else"])
            ])
        ]),
        call("final", vec![json!([2, 1])]),
    ]);
    let response = run(tree, &["check", "seen", "final"]).unwrap();
    assert_eq!(names(&response.not_taken), ["seen"]);
    assert_eq!(response.not_taken[0].args[0].as_str(), Some("before"));
    assert_eq!(names(&response.calls), ["check", "final"]);
    assert_eq!(response.calls[1].args[0].as_str(), Some("then"));
    assert!(!response.calls[1].guarded_by_local_state);
}

#[test]
fn known_conditions_pick_one_arm_without_listing_the_other() {
    let then_else = |condition: Json| json!([23, condition, call("a", vec![]), call("b", vec![])]);
    let cases = [
        (then_else(json!(true)), vec!["a"]),
        (then_else(json!(false)), vec!["b"]),
        (then_else(json!(null)), vec!["b"]),
        (then_else(json!([9])), vec!["b"]),
        (then_else(int(0)), vec!["b"]),
        (then_else(int(-3)), vec!["a"]),
        (then_else(json!([30, int(5), int(5)])), vec!["a"]),
        (then_else(json!([30, int(5), int(6)])), vec!["b"]),
        (then_else(json!([26, [30, int(5), int(6)]])), vec!["a"]),
        (then_else(json!([26, int(0)])), vec!["a"]),
        (then_else(json!([26, [9]])), vec!["a"]),
        (json!([23, false, call("a", vec![])]), vec![]),
        (json!([23, false, call("a", vec![]), null]), vec![]),
        (json!([23, true, null, call("b", vec![])]), vec![]),
    ];
    for (tree, expected) in cases {
        let response = run(tree.clone(), &["a", "b"]).unwrap();
        assert_eq!(names(&response.calls), expected, "{tree}");
        assert!(response.not_taken.is_empty());
        assert!(
            response
                .calls
                .iter()
                .all(|call| !call.guarded_by_local_state)
        );
    }
}

#[test]
fn negating_an_unknown_result_still_guards_the_then_arm() {
    let tree = block(vec![
        json!([4, 0, 1, call("check", vec![])]),
        json!([23, [26, [2, 0]], call("a", vec![])]),
    ]);
    let response = run(tree, &["check", "a"]).unwrap();
    assert_eq!(names(&response.calls), ["check", "a"]);
    assert!(response.calls[1].guarded_by_local_state);
}

#[test]
fn nested_undecided_conditions_inside_a_dry_run_stay_not_taken() {
    let tree = block(vec![
        json!([4, 0, 1, call("check", vec![])]),
        json!([
            23,
            [2, 0],
            call("a", vec![]),
            [23, [2, 0], call("b", vec![]), call("c", vec![])]
        ]),
        json!([23, [2, 0], [23, [2, 0], call("d", vec![])]]),
    ]);
    let response = run(tree, &["check", "a", "b", "c", "d"]).unwrap();
    assert_eq!(names(&response.calls), ["check", "a", "d"]);
    assert_eq!(names(&response.not_taken), ["b", "c"]);
    assert!(response.calls[2].guarded_by_local_state);
}

#[test]
fn conditions_need_a_truth_value_and_well_formed_arms() {
    let code = opcode::IF;
    for condition in [
        json!("yes"),
        json!(1.0),
        json!([16, "aGk="]),
        json!([50]),
        json!([53]),
    ] {
        assert_eq!(
            error(json!([23, condition, call("a", vec![])])),
            DecodeError::InvalidCondition
        );
    }
    assert_eq!(error(json!([26, "x"])), DecodeError::InvalidCondition);
    assert_eq!(
        error(json!([23, true])),
        DecodeError::OperandCount {
            opcode: code,
            found: 1
        }
    );
    assert_eq!(
        error(json!([23, true, [9], [9], [9]])),
        DecodeError::OperandCount {
            opcode: code,
            found: 4
        }
    );
    assert_eq!(error(json!([23, true, "a"])), DecodeError::MalformedStep);
    assert_eq!(
        error(json!([23, false, [9], 3])),
        DecodeError::MalformedStep
    );
    assert_eq!(
        error(json!([26])),
        DecodeError::OperandCount {
            opcode: opcode::NOT,
            found: 0
        }
    );
}

#[test]
fn i64_operations_propagate_unknown_and_refuse_other_types() {
    let tree = block(vec![
        json!([4, 0, 1, call("check", vec![])]),
        call(
            "probe",
            vec![
                json!([69, int(-5), int(7)]),
                json!([30, int(i64::MIN), int(i64::MIN)]),
                json!([69, [2, 0], int(1)]),
                json!([30, int(1), [2, 0]]),
            ],
        ),
    ]);
    assert_eq!(
        probe(tree),
        [
            Value::I64(2),
            Value::Bool(true),
            Value::Unknown,
            Value::Unknown
        ]
    );
    assert_eq!(
        error(json!([69, int(i64::MAX), int(1)])),
        DecodeError::I64Overflow
    );
    assert_eq!(
        error(json!([69, int(i64::MIN), int(-1)])),
        DecodeError::I64Overflow
    );
    assert_eq!(
        error(json!([30, int(1), "1"])),
        DecodeError::OperandType {
            opcode: opcode::I64_EQUAL
        }
    );
    assert_eq!(
        error(json!([69, 1, int(1)])),
        DecodeError::OperandType {
            opcode: opcode::I64_ADD
        }
    );
    assert_eq!(
        error(json!([69, int(1)])),
        DecodeError::OperandCount {
            opcode: opcode::I64_ADD,
            found: 1
        }
    );
}

#[test]
fn to_blob_decodes_standard_base64() {
    assert_eq!(
        probe(call("probe", vec![json!([16, "aGk="]), json!([16, ""])])),
        [Value::Blob(b"hi".to_vec()), Value::Blob(Vec::new())]
    );
    assert_eq!(error(json!([16, "!!"])), DecodeError::InvalidBlob);
    assert_eq!(error(json!([16, "aGk"])), DecodeError::InvalidBlob);
    assert_eq!(
        error(json!([16, 1])),
        DecodeError::OperandType {
            opcode: opcode::TO_BLOB
        }
    );
}

#[test]
fn array_steps_build_and_measure_arrays() {
    let tree = block(vec![
        json!([3, 0, [51, [51, [50], int(1)], "x"]]),
        call(
            "probe",
            vec![json!([2, 0]), json!([52, [2, 0]]), json!([52, [50]])],
        ),
    ]);
    let args = probe(tree);
    let Value::Array(items) = &args[0] else {
        panic!("array expected")
    };
    assert_eq!(items.len(), 2);
    assert_eq!(items[0], Value::I64(1));
    assert_eq!(items[1].as_str(), Some("x"));
    assert_eq!(args[1], Value::I64(2));
    assert_eq!(args[2], Value::I64(0));
    assert_eq!(
        error(json!([51, int(1), int(2)])),
        DecodeError::OperandType {
            opcode: opcode::ARRAY_APPEND
        }
    );
    assert_eq!(
        error(json!([52, "x"])),
        DecodeError::OperandType {
            opcode: opcode::ARRAY_SIZE
        }
    );
    assert_eq!(
        error(json!([50, 1])),
        DecodeError::OperandCount {
            opcode: opcode::ARRAY_CREATE,
            found: 1
        }
    );
}

#[test]
fn array_and_map_steps_pass_unknown_through() {
    let tree = block(vec![
        json!([4, 0, 1, call("check", vec![])]),
        json!([55, [2, 0], "k", 1]),
        call(
            "probe",
            vec![json!([51, [2, 0], 1]), json!([52, [2, 0]]), json!([2, 0])],
        ),
    ]);
    assert_eq!(
        probe(tree),
        [Value::Unknown, Value::Unknown, Value::Unknown]
    );
}

#[test]
fn collections_are_bounded_in_length_and_nesting() {
    let short = limited(|limits| limits.max_collection_len = 2);
    let three = json!([51, [51, [51, [50], 1], 2], 3]);
    assert_eq!(
        run_with(&short, three, &[]),
        Err(DecodeError::ResourceLimit(Limit::Collection))
    );
    let wide_map = block(vec![
        json!([3, 0, [53]]),
        json!([55, [2, 0], "a", 1]),
        json!([55, [2, 0], "b", 2]),
        json!([55, [2, 0], "a", 3]),
        json!([55, [2, 0], "c", 4]),
    ]);
    assert_eq!(
        run_with(&short, wide_map, &[]),
        Err(DecodeError::ResourceLimit(Limit::Collection))
    );

    let shallow = limited(|limits| limits.max_depth = 4);
    let wrap = json!([3, 0, [51, [50], [2, 0]]]);
    let mut members = vec![json!([3, 0, [50]])];
    members.extend(std::iter::repeat_n(wrap.clone(), 3));
    assert!(run_with(&shallow, block(members.clone()), &[]).is_ok());
    members.push(wrap);
    assert_eq!(
        run_with(&shallow, block(members), &[]),
        Err(DecodeError::ResourceLimit(Limit::Depth))
    );
}

#[test]
fn map_set_through_a_loaded_slot_updates_that_slot() {
    let tree = block(vec![
        json!([3, 0, [53]]),
        json!([55, [2, 0], "count", int(3)]),
        json!([55, [2, 0], "label", "synthetic"]),
        json!([55, [53], "lost", 1]),
        call("probe", vec![json!([2, 0])]),
    ]);
    let args = probe(tree);
    let Value::Map(members) = &args[0] else {
        panic!("map expected")
    };
    assert_eq!(members.len(), 2);
    assert_eq!(members["count"], Value::I64(3));
    assert_eq!(members["label"].as_str(), Some("synthetic"));
    let code = opcode::MAP_SET;
    assert_eq!(
        error(block(vec![
            json!([3, 0, [53]]),
            json!([55, [2, 0], int(1), 2])
        ])),
        DecodeError::OperandType { opcode: code }
    );
    assert_eq!(
        error(json!([55, [50], "k", 2])),
        DecodeError::OperandType { opcode: code }
    );
    assert_eq!(
        error(json!([55, [53], "k"])),
        DecodeError::OperandCount {
            opcode: code,
            found: 2
        }
    );
}

#[test]
fn current_time_comes_only_from_the_caller() {
    assert_eq!(probe(call("probe", vec![json!([60])])), [Value::Unknown]);
    let clocked = Decoder::default().with_current_time_ms(1_700_000_000_123);
    assert_eq!(
        probe_with(&clocked, call("probe", vec![json!([60])])),
        [Value::I64(1_700_000_000_123)]
    );
    assert_eq!(
        error(json!([60, 1])),
        DecodeError::OperandCount {
            opcode: opcode::CURRENT_TIME_MS,
            found: 1
        }
    );
}

#[test]
fn opaque_steps_are_counted_and_not_run() {
    let tree = block(vec![
        json!([7, "nativeThing", 1, "x", [19, "not even checked"]]),
        json!([49, "server log", {"k": [1, 2]}]),
        call("probe", vec![json!([7, "nativeValue"])]),
    ]);
    let response = run(tree, &["probe"]).unwrap();
    assert_eq!(response.opaque_steps, 3);
    assert_eq!(names(&response.calls), ["probe"]);
    assert_eq!(response.calls[0].args, [Value::Unknown]);
}

#[test]
fn opaque_steps_hiding_a_call_are_refused() {
    for (tree, code) in [
        (json!([49, ["x", [5, "a"]]]), opcode::LOGGER_LOG),
        (json!([49, {"k": [1, [5, "a"]]}]), opcode::LOGGER_LOG),
        (
            json!([7, "op", [1, [5, "a"]]]),
            opcode::CALL_NATIVE_OPERATION,
        ),
        (json!([7, [5, "a"]]), opcode::CALL_NATIVE_OPERATION),
    ] {
        assert_eq!(
            error(tree),
            DecodeError::HiddenProcedureCall { opcode: code }
        );
    }
}

#[test]
fn every_other_opcode_is_refused() {
    for code in (0..=140).chain([1_000, u64::from(u32::MAX), u64::MAX]) {
        if opcode::SUPPORTED.contains(&code) {
            continue;
        }
        assert_eq!(
            error(json!([code])),
            DecodeError::UnsupportedOpcode(code),
            "{code}"
        );
        assert_eq!(
            error(json!([code, 1, [9]])),
            DecodeError::UnsupportedOpcode(code),
            "{code}"
        );
    }
    assert_eq!(opcode::SUPPORTED.len(), 20);
}

#[test]
fn malformed_steps_are_refused() {
    for tree in [
        json!([]),
        json!(["1"]),
        json!([1.5]),
        json!([-1]),
        json!([null]),
        json!([[1]]),
    ] {
        assert_eq!(error(tree.clone()), DecodeError::MalformedStep, "{tree}");
    }
    assert_eq!(error(json!("x")), DecodeError::MalformedStep);
    assert_eq!(error(json!(1)), DecodeError::MalformedStep);
    assert_eq!(error(json!({"step": [1]})), DecodeError::UnexpectedObject);
    assert_eq!(error(json!([1, "x"])), DecodeError::MalformedStep);
    assert_eq!(error(json!([1, null])), DecodeError::MalformedStep);
    assert_eq!(error(json!([1, {}])), DecodeError::UnexpectedObject);
    assert_eq!(
        error(call("probe", vec![json!({})])),
        DecodeError::UnexpectedObject
    );
}

#[test]
fn procedures_must_be_declared_identifiers() {
    let code = opcode::CALL_STORED_PROCEDURE;
    assert_eq!(
        run(call("upsertMessage", vec![]), &[]),
        Err(DecodeError::UndeclaredProcedure("upsertMessage".into()))
    );
    assert_eq!(
        run(call("upsertMessage", vec![]), &["upsertMessages"]),
        Err(DecodeError::UndeclaredProcedure("upsertMessage".into()))
    );
    let too_long = "p".repeat(129);
    for name in [
        "",
        "has space",
        "dotted.name",
        "new\nline",
        too_long.as_str(),
    ] {
        assert_eq!(
            run(call(name, vec![]), &[name]),
            Err(DecodeError::InvalidProcedureName),
            "{name:?}"
        );
    }
    assert!(run(call(&"p".repeat(128), vec![]), &[&"p".repeat(128)]).is_ok());
    assert_eq!(
        error(json!([5, 7])),
        DecodeError::OperandType { opcode: code }
    );
    assert_eq!(
        error(json!([5, [19, "1"]])),
        DecodeError::OperandType { opcode: code }
    );
    assert_eq!(
        error(json!([5])),
        DecodeError::OperandCount {
            opcode: code,
            found: 0
        }
    );
}

#[test]
fn undeclared_calls_are_refused_even_in_a_dry_run() {
    let tree = block(vec![
        json!([4, 0, 1, call("check", vec![])]),
        json!([23, [2, 0], [9], call("hidden", vec![])]),
    ]);
    assert_eq!(
        run(tree, &["check"]),
        Err(DecodeError::UndeclaredProcedure("hidden".into()))
    );
}

fn nested_blocks(levels: usize) -> Json {
    let mut tree = json!([1]);
    for _ in 1..levels {
        tree = json!([1, tree]);
    }
    tree
}

#[test]
fn depth_is_bounded() {
    assert!(run(nested_blocks(64), &[]).is_ok());
    assert_eq!(
        run(nested_blocks(65), &[]),
        Err(DecodeError::ResourceLimit(Limit::Depth))
    );
    let shallow = limited(|limits| limits.max_depth = 3);
    // Root block 1, call 2, then its arguments at 3.
    assert!(
        run_with(
            &shallow,
            block(vec![call("a", vec![json!("x"), int(1)])]),
            &["a"]
        )
        .is_ok()
    );
    assert_eq!(
        run_with(
            &shallow,
            block(vec![call("a", vec![json!([69, int(1), int(1)])])]),
            &["a"]
        ),
        Err(DecodeError::ResourceLimit(Limit::Depth))
    );
    assert_eq!(
        run_with(&shallow, json!([49, [[[[1]]]]]), &[]),
        Err(DecodeError::ResourceLimit(Limit::Depth))
    );
    // serde_json stops at 128 levels while parsing, before evaluation.
    let deep = json!({"step": nested_blocks(200)}).to_string();
    assert_eq!(decode_payload::<&str>(&deep, &[]), Err(DecodeError::Json));
}

#[test]
fn work_is_bounded() {
    let small = limited(|limits| limits.max_work = 10);
    assert!(run_with(&small, block(vec![json!([9]); 9]), &[]).is_ok());
    assert_eq!(
        run_with(&small, block(vec![json!([9]); 10]), &[]),
        Err(DecodeError::ResourceLimit(Limit::Work))
    );
    // Copies are charged too, so repeated loads of a large string stop early.
    let copies = limited(|limits| limits.max_work = 200);
    let mut members = vec![json!([3, 0, "x".repeat(64 * 50)])];
    members.extend(std::iter::repeat_n(call("a", vec![json!([2, 0])]), 4));
    assert_eq!(
        run_with(&copies, block(members), &["a"]),
        Err(DecodeError::ResourceLimit(Limit::Work))
    );
}

#[test]
fn string_length_is_bounded() {
    let short = limited(|limits| limits.max_string_bytes = 4);
    assert!(run_with(&short, call("a", vec![json!("1234")]), &["a"]).is_ok());
    for argument in [
        json!("12345"),
        json!([19, "12345"]),
        json!([16, "aGVsbG8="]),
    ] {
        assert_eq!(
            run_with(&short, call("a", vec![argument]), &["a"]),
            Err(DecodeError::ResourceLimit(Limit::StringLength))
        );
    }
}

#[test]
fn payload_call_and_argument_counts_are_bounded() {
    let tiny = limited(|limits| limits.max_payload_bytes = 16);
    assert_eq!(
        tiny.decode_payload::<&str>(r#"{"step":[1,[9],[9]]}"#, &[]),
        Err(DecodeError::ResourceLimit(Limit::Payload))
    );
    assert_eq!(
        tiny.decode_publish_response(&"x".repeat(33)),
        Err(DecodeError::ResourceLimit(Limit::Payload))
    );

    let two_calls = limited(|limits| limits.max_calls = 2);
    let three = block(vec![
        call("a", vec![]),
        call("a", vec![]),
        call("a", vec![]),
    ]);
    assert_eq!(
        run_with(&two_calls, three, &["a"]),
        Err(DecodeError::ResourceLimit(Limit::Calls))
    );

    let two_args = limited(|limits| limits.max_arguments = 2);
    assert!(run_with(&two_args, call("a", vec![json!(1), json!(2)]), &["a"]).is_ok());
    assert_eq!(
        run_with(
            &two_args,
            call("a", vec![json!(1), json!(2), json!(3)]),
            &["a"]
        ),
        Err(DecodeError::ResourceLimit(Limit::Arguments))
    );

    let one_name = limited(|limits| limits.max_declarations = 1);
    assert_eq!(
        run_with(&one_name, json!([9]), &["a", "b"]),
        Err(DecodeError::ResourceLimit(Limit::Declarations))
    );
    assert_eq!(
        one_name.declared_procedures(&json!(["a", "b"])),
        Err(DecodeError::ResourceLimit(Limit::Declarations))
    );
}

#[test]
fn payload_shape_is_checked() {
    let none: &[&str] = &[];
    assert_eq!(decode_payload("not json", none), Err(DecodeError::Json));
    assert_eq!(decode_payload("", none), Err(DecodeError::Json));
    assert_eq!(decode_payload("[1]", none), Err(DecodeError::NotAnObject));
    assert_eq!(decode_payload("{}", none), Err(DecodeError::MissingStep));
    assert_eq!(
        decode_payload(r#"{"name":null,"step":null}"#, none),
        Ok(LightSpeedResponse::default())
    );
    let response =
        decode_payload(r#"{"name":"ignored","step":[1,[5,"a",[19,"5"]]]}"#, &["a"]).unwrap();
    assert_eq!(response.calls[0].args, [Value::I64(5)]);
}

#[test]
fn publish_response_envelope_carries_request_and_declarations() {
    let payload = json!({"name": null, "step": block(vec![call("a", vec![int(3)])])}).to_string();
    let frame =
        json!({"request_id": 7, "payload": payload, "sp": ["a", "b"], "target": 3}).to_string();
    let published = decode_publish_response(&frame).unwrap();
    assert_eq!(published.request_id, Some(7));
    assert_eq!(published.target, Some(3));
    assert_eq!(names(&published.response.calls), ["a"]);

    let push = json!({"payload": payload, "sp": ["a"]}).to_string();
    assert_eq!(decode_publish_response(&push).unwrap().request_id, None);

    let undeclared = json!({"request_id": 1, "payload": payload}).to_string();
    assert_eq!(
        decode_publish_response(&undeclared),
        Err(DecodeError::UndeclaredProcedure("a".into()))
    );
    for (frame, expected) in [
        (
            json!({"sp": ["a"]}),
            DecodeError::InvalidEnvelope("payload"),
        ),
        (
            json!({"payload": 5, "sp": ["a"]}),
            DecodeError::InvalidEnvelope("payload"),
        ),
        (
            json!({"request_id": "7", "payload": payload}),
            DecodeError::InvalidEnvelope("request_id"),
        ),
        (
            json!({"target": 1.5, "payload": payload}),
            DecodeError::InvalidEnvelope("target"),
        ),
        (
            json!({"payload": payload, "sp": "a"}),
            DecodeError::InvalidDeclarations,
        ),
        (
            json!({"payload": payload, "sp": [1]}),
            DecodeError::InvalidDeclarations,
        ),
        (json!([1]), DecodeError::NotAnObject),
    ] {
        assert_eq!(
            decode_publish_response(&frame.to_string()),
            Err(expected),
            "{frame}"
        );
    }
    assert_eq!(decode_publish_response("{"), Err(DecodeError::Json));
}

#[test]
fn declared_procedures_accepts_both_list_forms() {
    let decoder = Decoder::default();
    let list = json!(["a", {"name": "b", "value": {"__dr": "SomeModule"}}]);
    assert_eq!(decoder.declared_procedures(&list).unwrap(), ["a", "b"]);
    for list in [
        json!([{"value": 1}]),
        json!([""]),
        json!([null]),
        json!({"name": "a"}),
        json!([["a"]]),
    ] {
        assert_eq!(
            decoder.declared_procedures(&list),
            Err(DecodeError::InvalidDeclarations),
            "{list}"
        );
    }
    assert_eq!(
        decoder.declared_procedures(&json!(["p".repeat(129)])),
        Err(DecodeError::InvalidDeclarations)
    );
}

#[test]
fn debug_output_hides_strings() {
    let response = run(
        call(
            "a",
            vec![
                json!("synthetic secret"),
                int(12),
                json!([55, [53], "k", 1]),
                json!([16, "aGk="]),
            ],
        ),
        &["a"],
    )
    .unwrap();
    let shown = format!("{response:?}");
    assert!(!shown.contains("synthetic secret"), "{shown}");
    assert!(shown.contains("String(<16 bytes>)"), "{shown}");
    assert!(shown.contains("I64(12)"), "{shown}");
    assert!(shown.contains("Blob(<2 bytes>)"), "{shown}");
    let map = Value::Map([("hidden key".to_owned(), Value::String("v".into()))].into());
    let shown = format!("{map:?}");
    assert!(!shown.contains("hidden key"), "{shown}");
    assert!(shown.contains("<10 bytes>"), "{shown}");
}

#[test]
fn errors_display_their_cause() {
    assert_eq!(
        DecodeError::UnsupportedOpcode(8).to_string(),
        "LightSpeed response rejected: UnsupportedOpcode(8)"
    );
}

#[test]
fn small_mutated_trees_never_panic() {
    let atoms = [
        json!(0),
        json!(1),
        json!(2),
        json!(3),
        json!(4),
        json!(5),
        json!(7),
        json!(9),
        json!(19),
        json!(23),
        json!(26),
        json!(51),
        json!(55),
        json!(-1),
        json!(1e300),
        json!("a"),
        json!(""),
        json!(null),
        json!(true),
        json!([]),
        json!([9]),
        json!([2, 0]),
        json!([53]),
        json!({}),
    ];
    let mut decoded = 0;
    for first in &atoms {
        for second in &atoms {
            for third in &atoms {
                let tree = json!([
                    1,
                    [3, 0, [53]],
                    [first, second, third],
                    [first, [2, 0], second, third]
                ]);
                if run(tree, &["a"]).is_ok() {
                    decoded += 1;
                }
            }
        }
    }
    assert!(decoded > 0);
}
