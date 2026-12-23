//! Everything here is made up.

use super::*;
use messenger_protocol::lightspeed::{
    ProcedureCall, Value,
    shape::{Source, Stage},
};
use std::{os::unix::fs::PermissionsExt, process::Command};

fn folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("messengpui-shape-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

fn call(name: &str, args: Vec<Value>) -> ProcedureCall {
    ProcedureCall { name: name.into(), args, guarded_by_local_state: false }
}

fn fresh() -> Mutex<Written> {
    Mutex::new(Written { changes: 0, at: None })
}

fn write(folder: &Path, table: &Mutex<Table>, written: &Mutex<Written>, now: Instant, closing: bool) {
    write_news(folder, &|| lock(table), written, now, closing);
}

const SECRETS: [&str; 6] = [
    "Zebulon Quackenbush",
    "see you at the fountain",
    "100000123456789",
    "https://scontent.invalid/secret.jpg",
    "1712345678901",
    "Couldn’t reach Zebulon",
];

#[test]
fn the_file_and_the_report_hold_no_value() {
    let folder = folder("secrets");
    let table = Mutex::new(Table::new());
    let mut row: Vec<Value> = SECRETS.iter().map(|s| Value::String((*s).into())).collect();
    row.extend([Value::I64(100_000_123_456_789), Value::I64(1_712_345_678_901), Value::I64(1_712_345_678)]);
    {
        let mut table = lock(&table);
        for turn in 0..row.len() {
            row.rotate_left(1);
            let mut long = row.clone();
            long.resize(160, row[turn].clone());
            table.calls(Source::Chat, &[call("deleteThenInsertThread", long)]);
            table.calls(Source::Presence, &[call("deleteThenInsertContactPresence", row.clone())]);
            table.calls(Source::Search, &[call("somethingNew", row.clone())]);
        }
        for secret in SECRETS {
            table.calls(Source::Other, &[call(secret, row.clone())]);
        }
        table.unreadable(Source::List, Stage::Envelope, "InvalidJson", 40);
    }
    write(&folder, &table, &fresh(), Instant::now(), false);
    let file = folder.join("shape.tsv");
    assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    let written = fs::read_to_string(&file).unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/live-check/shape_report.py");
    let report = Command::new("python3").arg("-B").arg(script).arg(&file).output().unwrap();
    assert!(report.status.success(), "{}", String::from_utf8_lossy(&report.stderr));
    let report = String::from_utf8(report.stdout).unwrap();
    assert!(report.contains("somethingNew") && report.contains("Doubtful positions"), "{report}");
    for secret in SECRETS {
        assert!(!written.contains(secret), "file: {secret}");
        assert!(!report.contains(secret), "report: {secret}");
    }
    assert!(!format!("{:?}", lock(&table)).contains("Zebulon"));
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn it_is_written_at_most_once_every_five_seconds_and_when_a_connection_closes() {
    let folder = folder("often");
    let (table, written) = (Mutex::new(Table::new()), fresh());
    let file = folder.join("shape.tsv");
    let read = || fs::read_to_string(&file).unwrap_or_default();
    let add = |name: &str| lock(&table).calls(Source::Other, &[call(name, vec![])]);
    let start = Instant::now();
    write(&folder, &table, &written, start, true);
    assert!(!file.exists(), "nothing to say");
    add("first");
    write(&folder, &table, &written, start, false);
    assert!(read().contains("first"));
    add("second");
    write(&folder, &table, &written, start + Duration::from_millis(4999), false);
    assert!(!read().contains("second"));
    write(&folder, &table, &written, start + EVERY, false);
    assert!(read().contains("second"));
    add("third");
    write(&folder, &table, &written, start + EVERY, true);
    assert!(read().contains("third"), "a closing connection does not wait");
    fs::remove_file(&file).unwrap();
    write(&folder, &table, &written, start + EVERY * 3, false);
    assert!(!file.exists(), "no news, no write");
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_failed_write_changes_nothing_else_and_is_tried_again() {
    let folder = folder("failed");
    let (table, written) = (Mutex::new(Table::new()), fresh());
    let file = folder.join("shape.tsv");
    let now = Instant::now();
    lock(&table).calls(Source::Other, &[call("first", vec![])]);
    write(&folder, &table, &written, now, false);
    let before = fs::read_to_string(&file).unwrap();
    lock(&table).calls(Source::Other, &[call("second", vec![])]);
    // A folder where the temporary file belongs can be neither removed as a file nor replaced.
    fs::create_dir(folder.join("shape.tsv.tmp")).unwrap();
    write(&folder, &table, &written, now + EVERY, false);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    assert_eq!(lock(&table).changes(), 2);
    fs::remove_dir(folder.join("shape.tsv.tmp")).unwrap();
    write(&folder, &table, &written, now + EVERY * 2, false);
    assert!(fs::read_to_string(&file).unwrap().contains("second"));
    // A rename that fails leaves no temporary file behind.
    fs::remove_file(&file).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(write_whole(&folder, "x").is_err());
    assert!(!folder.join("shape.tsv.tmp").exists());
    fs::remove_dir_all(folder).unwrap();
}

#[test]
fn two_connections_write_the_one_table_whole() {
    let folder = folder("two");
    let table = Mutex::new(Table::new());
    let written = fresh();
    std::thread::scope(|scope| {
        for connection in ["one", "two"] {
            let (folder, table, written) = (&folder, &table, &written);
            scope.spawn(move || {
                for turn in 0..100 {
                    lock(table).calls(Source::Other, &[call(connection, vec![Value::Null; turn % 7])]);
                    write(folder, table, written, Instant::now(), true);
                    let now = fs::read_to_string(folder.join("shape.tsv")).unwrap();
                    assert!(now.starts_with(shape::HEADING) && now.ends_with('\n'));
                }
            });
        }
    });
    assert_eq!(fs::read_to_string(folder.join("shape.tsv")).unwrap(), lock(&table).render());
    fs::remove_dir_all(folder).unwrap();
}

/// The thread itself: dropping the recording writes what the connector counted.
#[test]
fn a_closed_recording_writes_its_table() {
    let folder = folder("closing");
    let mut recording = start(&folder.join("inbox.sqlite3"));
    shape::table().calls(Source::Other, &[call("shapeProbeClosing", vec![])]);
    let writer = recording.writer.take().unwrap();
    drop(recording);
    // Not a bare join: a writer that never ends must fail the test, not hang it.
    let deadline = Instant::now() + EVERY - Duration::from_secs(1);
    while !writer.is_finished() {
        assert!(Instant::now() < deadline, "closing does not wait for the next turn");
        std::thread::sleep(Duration::from_millis(10));
    }
    writer.join().unwrap();
    assert!(fs::read_to_string(folder.join("shape.tsv")).unwrap().contains("shapeProbeClosing"));
    fs::remove_dir_all(folder).unwrap();
}
