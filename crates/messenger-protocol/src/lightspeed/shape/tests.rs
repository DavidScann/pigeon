//! Everything here is made up.

use super::*;
use std::collections::BTreeMap as Map;

fn call(name: &str, args: Vec<Value>) -> ProcedureCall {
    ProcedureCall { name: name.to_owned(), args, guarded_by_local_state: false }
}

fn text(value: &str) -> Value {
    Value::String(value.to_owned())
}

/// The kinds of one position, as written.
fn kinds_of(value: Value) -> Vec<String> {
    let mut table = Table::new();
    table.calls(Source::Other, &[call("made", vec![value])]);
    table
        .render()
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('\t').collect();
            (cells[0] == "pos").then(|| cells[5].to_owned())
        })
        .collect()
}

#[test]
fn each_value_is_counted_as_its_kind() {
    let long = |n: usize| text(&"x".repeat(n));
    for (value, expected) in [
        (Value::Undefined, "absent"),
        (Value::Null, "absent"),
        (Value::Bool(false), "false"),
        (Value::Bool(true), "true"),
        (Value::F64(1.5), "double"),
        (Value::Blob(vec![1]), "blob"),
        (Value::Array(vec![]), "array"),
        (Value::Map(Map::new()), "map"),
        (Value::Unknown, "unknown"),
        (text(""), "string empty"),
        (text("12345678"), "string digits <=8"),
        (text("123456789"), "string digits <=32"),
        (text(&"1".repeat(33)), "string digits <=128"),
        (text(&"1".repeat(129)), "string digits >128"),
        (text("https://"), "string https <=8"),
        (text("https://example.invalid/a"), "string https <=32"),
        (text(&format!("https://{}", "a".repeat(100))), "string https <=128"),
        (text(&format!("https://{}", "a".repeat(200))), "string https >128"),
        (text("http://a"), "string other <=8"),
        (long(32), "string other <=32"),
        (long(128), "string other <=128"),
        (long(129), "string other >128"),
    ] {
        assert_eq!(kinds_of(value.clone()), [expected], "{value:?}");
    }
    let below = "int below 2^31";
    let bit = "int below 2^31 with bit 14";
    for (number, expected) in [
        (0, vec!["int 0", below]),
        (1, vec!["int 1", below]),
        (2, vec!["int 2", below]),
        (-1, vec!["int -1"]),
        (-2, vec!["int other"]),
        (3, vec!["int small", below]),
        (999, vec!["int small", below]),
        (1_000, vec!["int other", below]),
        (16_384, vec!["int other", below, bit]),
        (16_385, vec!["int other", below, bit]),
        (32_768, vec!["int other", below]),
        (1_700_000_000, vec!["int date s", below, bit]),
        (1_700_000_000_000, vec!["int date ms"]),
        (100_000_000_000_007, vec!["int id"]),
        (1_000_000_000_001, vec!["int id"]),
        (5_000_000_000, vec!["int other"]),
        ((1 << 31) + 16_384, vec!["int date s"]),
        (i64::MIN, vec!["int other"]),
    ] {
        assert_eq!(kinds_of(Value::I64(number)), expected, "{number}");
    }
}

const SECRETS: [&str; 9] = [
    "Zebulon Quackenbush",
    "meet me at the fountain",
    "100000123456789",
    "https://scontent.invalid/secret-photo.jpg",
    "1712345678901",
    "1712345678",
    "771234.5625",
    "secretkey",
    "0600 111 222",
];

fn secrets() -> Vec<Value> {
    let mut values: Vec<Value> = SECRETS.iter().map(|secret| text(secret)).collect();
    values.extend([
        Value::I64(100_000_123_456_789),
        Value::I64(1_712_345_678_901),
        Value::I64(1_712_345_678),
        Value::F64(771_234.562_5),
        Value::Blob(SECRETS[1].as_bytes().to_vec()),
        Value::Array(secrets_in_a_list()),
        Value::Map(Map::from([(SECRETS[7].to_owned(), text(SECRETS[0]))])),
    ]);
    values
}

fn secrets_in_a_list() -> Vec<Value> {
    SECRETS.iter().map(|secret| text(secret)).collect()
}

#[test]
fn no_value_of_an_answer_reaches_the_file_or_debug() {
    let mut table = Table::new();
    let values = secrets();
    // Every secret in every position, in a known and an unknown procedure.
    for name in ["deleteThenInsertThread", "someNewProcedure"] {
        for turn in 0..values.len() {
            let mut row = values.clone();
            row.rotate_left(turn);
            row.extend(values.clone());
            table.calls(Source::Chat, &[call(name, row)]);
        }
    }
    for name in [SECRETS[0], SECRETS[1], SECRETS[2], SECRETS[3], SECRETS[8], "n100000123456789"] {
        table.calls(Source::Other, &[call(name, vec![text(SECRETS[0])])]);
    }
    let error = DecodeError::UndeclaredProcedure(SECRETS[0].to_owned());
    table.unreadable(Source::List, Stage::Payload, decode_error_name(&error), SECRETS[1].len());
    let written = format!("{}{table:?}", table.render());
    for secret in SECRETS {
        assert!(!written.contains(secret), "{secret}");
    }
    assert!(written.contains("entry\tchat\tsomeNewProcedure\t32\tunknown\t16\n"), "{written}");
    assert!(written.contains("entry\tchat\tdeleteThenInsertThread\t32\tknown\t16\n"), "{written}");
    assert!(written.contains("entry\tother\tunreadable name\t1\tunknown\t6\n"), "{written}");
    assert!(written.contains("unreadable\tlist\tpayload\tUndeclaredProcedure\t<=128\t1\n"));
}

#[test]
fn a_name_the_server_chose_is_kept_only_when_it_is_plain() {
    for name in ["a", "deleteThenInsertThread", "issueNewTask_v2", "a1234", &"a".repeat(80)] {
        assert_eq!(plain_name(name), name);
    }
    for name in [
        "", "1abc", "_a", "a b", "a\tb", "a\nentry", "a-b", "a.b", "é", "aé", "a12345", "x100000123456789",
        &"a".repeat(81),
    ] {
        assert_eq!(plain_name(name), UNREADABLE_NAME, "{name:?}");
    }
}

#[test]
fn the_table_is_bounded() {
    let mut table = Table::new();
    for arguments in 0..MAX_ENTRIES + 7 {
        table.calls(Source::Other, &[call("made", vec![Value::Null; arguments])]);
    }
    assert_eq!(table.entries.len(), MAX_ENTRIES);
    assert!(table.render().starts_with(&format!("{HEADING}\ndropped\t7\n")));
    assert!(table.entries.values().all(|entry| entry.positions.len() <= MAX_POSITIONS));
    // A full table still counts the calls of the entries it has.
    table.calls(Source::Other, &[call("made", vec![])]);
    assert_eq!(table.entries[&(Source::Other, "made".to_owned(), 0)].calls, 2);

    let mut wide = Table::new();
    wide.calls(Source::Other, &[call("wide", vec![Value::Null; 512])]);
    let written = wide.render();
    assert!(written.contains("\twide\t512\t199\tabsent\t1\n"));
    assert!(!written.contains("\twide\t512\t200\t"));
}

#[test]
fn a_count_stops_growing() {
    let mut table = Table::new();
    table.calls(Source::Other, &[call("made", vec![Value::I64(0)])]);
    for entry in table.entries.values_mut() {
        entry.positions[0][21] = MAX_COUNT;
    }
    table.calls(Source::Other, &[call("made", vec![Value::I64(0)])]);
    assert!(table.render().contains("\t0\tint 0\t999999999\n"));
    for entry in table.entries.values_mut() {
        entry.calls = MAX_COUNT;
    }
    table.calls(Source::Other, &[call("made", vec![Value::I64(0)])]);
    assert!(table.render().contains("\tknown\t999999999\n") || table.render().contains("\tunknown\t999999999\n"));
}

#[test]
fn requests_are_told_apart_by_their_task() {
    use Source::*;
    for (label, source) in [("145", List), ("228", Chat), ("105", OlderMedia), ("30", Search),
        ("107", Search), ("184", Presence), ("46", Other), ("", Other)] {
        assert_eq!(Source::of_task(label), source, "{label}");
    }
}
