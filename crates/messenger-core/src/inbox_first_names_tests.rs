use super::*;
use crate::sqlite::inbox::{ContactName, InboxBatch, InboxMessage, InboxReader, MessageKind, ParticipantChange, ThreadMeta};

const ME: &str = "7";

#[test]
fn a_first_name_is_used_only_where_it_is_part_of_the_name() {
    let short = |full: &str, first: &str| shorter(full.into(), Some(first.into()));
    assert_eq!(short("Alex Sample", "Alex"), "Alex");
    // The first name can stand last.
    assert_eq!(short("Nguyễn Văn An", "An"), "An");
    assert_eq!(short("Mary Ann Sample", " Mary  Ann "), "Mary Ann");
    for other in ["", "Al", "Robin", "Alex Robin Sample"] {
        assert_eq!(short("Alex Sample", other), "Alex Sample", "{other:?}");
    }
    assert_eq!(shorter("Alex Sample".into(), None), "Alex Sample");
}

#[test]
fn the_list_names_a_member_by_first_name_and_search_keeps_the_whole_one() {
    let dir = std::env::temp_dir().join(format!("inbox-first-names-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("db");
    let mut store = InboxStore::open(&path, ME).unwrap();
    let chat = |id: &str, name: &str, kind| ThreadMeta { thread_id: id.into(), name: Some(name.into()), kind,
        encrypted: false, last_activity_ms: 5, unread_count: None, has_messages: false };
    store.upsert_threads(ME, &[chat("8", "Alex Sample", 1), chat("10", "Book club", 2)]).unwrap();
    store.upsert_contacts(ME, &[ContactName { contact_id: "8".into(), name: Some("Alex Sample".into()) }]).unwrap();
    let message = |id: &str, thread: &str| InboxMessage { id: id.into(), thread_id: thread.into(), sender_id: "8".into(),
        body: "hello".into(), timestamp_ms: 5 };
    let batch = InboxBatch { account: ME.into(), expected_checkpoint: store.checkpoint().unwrap(),
        next_checkpoint: "1".into(), messages: vec![message("m1", "8"), message("m2", "10")] };
    store.apply_batch(&batch).unwrap();
    let listed = |thread: &str| {
        let page = InboxReader::default().thread_summaries_page(&path, ME, None, 10).unwrap();
        page.rows.into_iter().find(|row| row.thread.thread_id == thread).unwrap().latest.unwrap().sender_name.unwrap()
    };
    assert_eq!(listed("10"), "Alex Sample");
    assert_eq!(store.apply_first_names(ME, &[("8".into(), "Alex".into()), ("9".into(), " ".into())]).unwrap(), 1);
    assert_eq!(store.apply_first_names(ME, &[("8".into(), "Alex".into())]).unwrap(), 0);
    assert_eq!((listed("10").as_str(), listed("8").as_str()), ("Alex", "Alex Sample"));
    // A photo is told with the name, in a chat of two as well.
    store.connection.execute("UPDATE inbox_messages SET body='' WHERE id='m1'", []).unwrap();
    store.connection.execute("INSERT INTO inbox_message_state(message_id,kind,unsent) VALUES('m1',?1,0)
        ON CONFLICT(message_id) DO UPDATE SET kind=?1", [MessageKind::Image.code()]).unwrap();
    assert_eq!(listed("8"), "Alex");
    let found = InboxReader::default().search_chats(&path, ME, "sample", None, 10).unwrap();
    assert_eq!(found.rows.len(), 2);
    store.apply_participants(ME, &[ParticipantChange::Nickname { thread_id: "10".into(), contact_id: "8".into(),
        name: Some("Alex of the club".into()) }]).unwrap();
    assert_eq!(listed("10"), "Alex of the club");
    assert!(store.apply_first_names("8", &[]).is_err());
    let called = |thread| InboxStore::short_name_in_thread(&store.connection, thread, "8").unwrap().unwrap();
    assert_eq!((called("8").as_str(), called("10").as_str()), ("Alex", "Alex of the club"));
    assert_eq!(InboxStore::short_name_in_thread(&store.connection, "8", "99").unwrap(), None);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}
