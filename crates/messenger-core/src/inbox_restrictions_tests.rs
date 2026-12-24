//! Synthetic people and chats only. The account is "1".

use super::*;
use crate::sqlite::inbox::{
    AfterMessage, ContactName, InboxBatch, InboxMessage, ParticipantChange, ThreadFolder, ThreadList, ThreadMeta,
};
use std::path::PathBuf;

struct Dir(PathBuf);
impl Dir {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("messengpui-restrict-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn db(&self) -> PathBuf {
        self.0.join("db")
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// "8" is a plain one-to-one with person 8, saved without a member list; "500" an encrypted one
/// with person 9; "600" a plain group and "700" an encrypted group, both with 8 and 9; "12" a plain
/// one-to-one with person 12.
fn chats(dir: &Dir) -> InboxStore {
    let mut store = InboxStore::open(&dir.db(), "1").unwrap();
    let thread = |id: &str, kind: i64, encrypted: bool, at: u64| ThreadMeta {
        thread_id: id.into(),
        name: None,
        kind,
        encrypted,
        last_activity_ms: at,
        unread_count: Some(1),
        has_messages: false,
    };
    store
        .upsert_threads(
            "1",
            &[
                thread("8", 1, false, 50),
                thread("500", 15, true, 40),
                thread("600", 2, false, 30),
                thread("700", 16, true, 20),
                thread("12", 1, false, 10),
            ],
        )
        .unwrap();
    let members: Vec<_> = [("500", ["1", "9", ""]), ("600", ["1", "8", "9"]), ("700", ["1", "8", "9"])]
        .iter()
        .flat_map(|(thread, people)| {
            people.iter().filter(|p| !p.is_empty()).map(move |contact| ParticipantChange::Add {
                thread_id: (*thread).into(),
                contact_id: (*contact).into(),
            })
        })
        .collect();
    store.apply_participants("1", &members).unwrap();
    let message = |id: &str, thread: &str, sender: &str, at: u64| InboxMessage {
        id: id.into(),
        thread_id: thread.into(),
        sender_id: sender.into(),
        body: "synthetic".into(),
        timestamp_ms: at,
    };
    let expected_checkpoint = store.checkpoint().unwrap();
    store
        .apply_batch(&InboxBatch {
            account: "1".into(),
            expected_checkpoint,
            next_checkpoint: "c1".into(),
            messages: vec![
                message("m8", "8", "8", 50),
                message("m500", "500", "9", 40),
                message("m600", "600", "8", 30),
                message("m700", "700", "9", 20),
                message("m12", "12", "12", 10),
            ],
        })
        .unwrap();
    store
}

fn list(dir: &Dir, list: ThreadList) -> Vec<String> {
    InboxReader::default()
        .thread_summaries_in_list(&dir.db(), "1", list, None, 50)
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row.thread.thread_id)
        .collect()
}

/// The chats whose messages would be announced.
fn announced(dir: &Dir) -> Vec<String> {
    let found = InboxReader::default()
        .notice_snapshot(&dir.db(), "1", &[], AfterMessage { timestamp_ms: 0, id: "" }, 20, true)
        .unwrap();
    let mut chats: Vec<_> = found.incoming.into_iter().map(|n| n.thread_id).collect();
    chats.sort();
    chats
}

fn may(store: &InboxStore, thread: &str) -> bool {
    store.may_share_activity("1", thread, &HashSet::new()).unwrap()
}

#[test]
fn a_restricted_one_to_one_leaves_the_lists_and_notices_and_groups_stay() {
    let dir = Dir::new("lists");
    let mut store = chats(&dir);
    let all = ["8", "500", "600", "700", "12"];
    assert_eq!(list(&dir, ThreadList::Chats), all);
    assert_eq!(list(&dir, ThreadList::Unread), all);
    // An encrypted one-to-one is found by its member list, a plain one by its own ID.
    for person in ["8", "9"] {
        assert!(store.set_restricted("1", person, true).unwrap());
        assert!(!store.set_restricted("1", person, true).unwrap(), "nothing new");
    }
    store.set_unread_mark("1", "8", true).unwrap();
    assert_eq!(list(&dir, ThreadList::Chats), ["600", "700", "12"]);
    assert_eq!(list(&dir, ThreadList::Unread), ["600", "700", "12"]);
    assert_eq!(announced(&dir), ["12", "600", "700"], "groups are unchanged");
    // A page is filled after the restricted chats are left out.
    let page = InboxReader::default().thread_summaries_in_list(&dir.db(), "1", ThreadList::Chats, None, 2).unwrap();
    assert_eq!(page.rows.len(), 2);
    assert!(page.next_cursor.is_some());
    // A search still finds them, and so does the archive.
    let found = InboxReader::default().search_chats(&dir.db(), "1", "synthetic", None, 50).unwrap();
    assert_eq!(found.rows.len(), 5);
    store.set_thread_folders("1", &[("500".into(), ThreadFolder::Archived)]).unwrap();
    assert_eq!(list(&dir, ThreadList::Archived), ["500"]);
    assert!(store.set_restricted("1", "8", false).unwrap());
    assert!(!store.set_restricted("1", "8", false).unwrap());
    assert_eq!(list(&dir, ThreadList::Chats), ["8", "600", "700", "12"]);
    assert_eq!(announced(&dir), ["12", "600", "700", "8"]);
}

#[test]
fn nothing_may_be_shared_into_a_restricted_one_to_one() {
    let dir = Dir::new("share");
    let mut store = chats(&dir);
    for chat in ["8", "500", "600", "700", "12"] {
        assert!(may(&store, chat), "{chat}");
    }
    store.set_restricted("1", "8", true).unwrap();
    store.set_restricted("1", "9", true).unwrap();
    assert!(!may(&store, "8"), "by its own ID, with no member list");
    assert!(!may(&store, "500"), "by its member list");
    assert!(may(&store, "600") && may(&store, "700"), "groups are unchanged");
    assert!(may(&store, "12"));
    // A chat that is not saved at all, whose ID is the person's.
    store.set_restricted("1", "77", true).unwrap();
    assert!(!may(&store, "77"));
    assert!(store.may_share_activity("2", "12", &HashSet::new()).is_err());
    // Asked for and not yet settled.
    let pending: HashSet<String> = ["12".to_owned()].into();
    assert!(!store.may_share_activity("1", "12", &pending).unwrap());
    let pending: HashSet<String> = ["9".to_owned()].into();
    store.set_restricted("1", "9", false).unwrap();
    assert!(!store.may_share_activity("1", "500", &pending).unwrap(), "by the member list");
    assert!(store.may_share_activity("1", "700", &pending).unwrap(), "not in a group");
    // A folder and a block still hold things back.
    store.set_thread_folders("1", &[("12".into(), ThreadFolder::Requests)]).unwrap();
    assert!(!may(&store, "12"));
    store.set_blocked("1", &[("9".into(), true)]).unwrap();
    assert!(!may(&store, "500"));
}

#[test]
fn a_block_is_what_shows_and_the_restriction_stands_behind_it() {
    let dir = Dir::new("block");
    let mut store = chats(&dir);
    store.upsert_contacts("1", &[ContactName { contact_id: "8".into(), name: Some("Zed".into()) }]).unwrap();
    store.set_restricted("1", "8", true).unwrap();
    store.set_restricted("1", "9", true).unwrap();
    let people = |store: &InboxStore| -> Vec<(String, String, String)> {
        store
            .restricted_people("1")
            .unwrap()
            .into_iter()
            .map(|p| (p.contact_id, p.name, p.thread_id))
            .collect()
    };
    let row = |a: &str, b: &str, c: &str| (a.to_owned(), b.to_owned(), c.to_owned());
    assert_eq!(people(&store), [row("8", "Zed", "8"), row("9", "", "500")]);
    assert_eq!(InboxReader::default().restricted_people(&dir.db(), "1").unwrap().len(), 2);
    let info = |store: &InboxStore, id: &str| store.chat_info("1", id).unwrap().unwrap();
    assert!(info(&store, "500").restricted && info(&store, "8").restricted);
    assert!(!info(&store, "600").restricted, "a group is not one person");
    store.set_blocked("1", &[("8".into(), true)]).unwrap();
    assert_eq!(people(&store), [row("9", "", "500")]);
    let blocked = info(&store, "8");
    assert!(blocked.blocked && !blocked.restricted);
    assert_eq!(list(&dir, ThreadList::Chats), ["8", "600", "700", "12"], "shown as a blocked chat is");
    assert!(!may(&store, "8"));
    assert!(store.chat_restricted("1", "8").unwrap(), "still restricted behind the block");
    store.set_blocked("1", &[("8".into(), false)]).unwrap();
    assert!(info(&store, "8").restricted);
    assert!(store.set_restricted("1", "1", true).is_err(), "never the account");
    assert!(store.set_restricted("2", "8", false).is_err() && store.restricted_people("2").is_err());
    assert!(!format!("{:?}", store.restricted_people("1").unwrap()).contains("500"));
}

#[test]
fn a_chat_the_restriction_filed_as_hidden_can_be_written_in_and_comes_back() {
    let dir = Dir::new("hidden");
    let mut store = chats(&dir);
    store.set_restricted("1", "9", true).unwrap();
    store.set_thread_folders("1", &[("500".into(), ThreadFolder::Hidden)]).unwrap();
    assert_eq!(store.thread_route("1", "500").unwrap().held, None);
    assert_eq!(store.chat_info("1", "500").unwrap().unwrap().folder, ThreadFolder::Inbox);
    assert!(!may(&store, "500"), "writing is not sharing");
    // Requests and spam stay held, and a hidden chat of anyone else stays hidden.
    store.set_thread_folders("1", &[("8".into(), ThreadFolder::Hidden)]).unwrap();
    assert_eq!(store.thread_route("1", "8").unwrap().held, Some(ThreadFolder::Hidden));
    store.set_thread_folders("1", &[("500".into(), ThreadFolder::Spam)]).unwrap();
    assert_eq!(store.thread_route("1", "500").unwrap().held, Some(ThreadFolder::Spam));
    store.set_thread_folders("1", &[("500".into(), ThreadFolder::Hidden)]).unwrap();
    store.set_restricted("1", "9", false).unwrap();
    assert_eq!(store.thread_folder("1", "500").unwrap(), ThreadFolder::Inbox);
    assert_eq!(store.thread_folder("1", "8").unwrap(), ThreadFolder::Hidden, "another chat is left alone");
    // Ending a restriction that was never there moves nothing.
    store.set_restricted("1", "8", false).unwrap();
    assert_eq!(store.thread_folder("1", "8").unwrap(), ThreadFolder::Hidden);
}

#[test]
fn an_inbox_from_before_restrictions_gains_the_table_and_loses_nothing() {
    let dir = Dir::new("migrate");
    let mut store = chats(&dir);
    store.set_blocked("1", &[("12".into(), true)]).unwrap();
    store.set_unread_mark("1", "8", true).unwrap();
    drop(store);
    let raw = rusqlite::Connection::open(dir.db()).unwrap();
    raw.execute_batch("DROP TABLE inbox_restricted").unwrap();
    drop(raw);
    // A reader of the old file sees everything and nobody restricted.
    assert_eq!(list(&dir, ThreadList::Chats), ["8", "500", "600", "700", "12"]);
    assert_eq!(announced(&dir).len(), 5);
    assert!(InboxReader::default().restricted_people(&dir.db(), "1").unwrap().is_empty());
    let old = InboxStore::open_read_only(&dir.db(), "1").unwrap();
    assert!(!old.chat_info("1", "8").unwrap().unwrap().restricted);
    assert!(!old.chat_restricted("1", "8").unwrap());
    drop(old);
    let mut store = InboxStore::open_existing(&dir.db(), "1").unwrap();
    assert!(store.is_blocked("1", "12").unwrap());
    assert!(store.unread_marks("1").unwrap().contains("8"));
    assert_eq!(store.message("m500").unwrap().unwrap().thread_id, "500");
    assert!(store.set_restricted("1", "8", true).unwrap());
    drop(store);
    assert!(InboxStore::open(&dir.db(), "1").unwrap().is_restricted("1", "8").unwrap());
    // Another account has its own file and starts with nobody.
    let other = InboxStore::open(&dir.0.join("other"), "2").unwrap();
    assert!(!other.is_restricted("2", "8").unwrap());
}

#[test]
fn an_inbox_from_before_the_people_index_lists_the_same_and_gains_it_on_open() {
    let dir = Dir::new("people-index");
    let mut store = chats(&dir);
    // 500 is found through its member list, 12 by its own ID.
    for person in ["9", "12"] {
        store.set_restricted("1", person, true).unwrap();
    }
    drop(store);
    let indexes = || -> i64 {
        rusqlite::Connection::open(dir.db())
            .unwrap()
            .query_row(
                "SELECT count(*) FROM sqlite_schema WHERE name='inbox_participants_contact'",
                [],
                |r| r.get(0),
            )
            .unwrap()
    };
    assert_eq!(indexes(), 1);
    let with = list(&dir, ThreadList::Chats);
    assert_eq!(with, ["8", "600", "700"]);
    rusqlite::Connection::open(dir.db())
        .unwrap()
        .execute_batch("DROP INDEX inbox_participants_contact")
        .unwrap();
    assert_eq!(indexes(), 0);
    assert_eq!(
        list(&dir, ThreadList::Chats),
        with,
        "a reader of the old file lists the same"
    );
    assert_eq!(list(&dir, ThreadList::Unread), with);
    drop(InboxStore::open_existing(&dir.db(), "1").unwrap());
    assert_eq!(indexes(), 1);
    assert_eq!(list(&dir, ThreadList::Chats), with);
    assert_eq!(list(&dir, ThreadList::Unread), with);
}

/// A pinned chat is left out only when it is itself a restricted person's chat, as on the main
/// list, however the people are restricted and blocked.
#[test]
fn the_pinned_section_hides_only_restricted_chats() {
    let dir = Dir::new("pinned-condition");
    let mut store = chats(&dir);
    for (n, chat) in ["8", "500", "600", "700", "12"].into_iter().enumerate() {
        store.set_chat_pin("1", chat, Some(10 + n as i64)).unwrap();
    }
    let kept = |condition: &str| -> Vec<String> {
        let raw = rusqlite::Connection::open(dir.db()).unwrap();
        let mut statement = raw
            .prepare(&format!(
                "SELECT p.thread_id FROM inbox_pinned_chats p WHERE NOT {condition} ORDER BY 1"
            ))
            .unwrap();
        statement
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    let pinned = || kept(&shown_among("p.thread_id"));
    let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(pinned(), ids(&["12", "500", "600", "700", "8"]), "nobody");
    store.set_restricted("1", "12", true).unwrap();
    assert_eq!(pinned(), ids(&["500", "600", "700", "8"]), "a person with their own chat ID");
    store.set_blocked("1", &[("12".into(), true)]).unwrap();
    assert_eq!(pinned(), ids(&["12", "500", "600", "700", "8"]), "the same person blocked");
    // Groups with a restricted member stay, and so does every other pinned chat.
    store.set_restricted("1", "9", true).unwrap();
    assert_eq!(pinned(), ids(&["12", "600", "700", "8"]), "a person in an encrypted one-to-one");
    store.set_restricted("1", "8", true).unwrap();
    assert_eq!(pinned(), ids(&["12", "600", "700"]), "a person in a group and a plain one-to-one");
    store
        .set_blocked("1", &[("12".into(), false), ("9".into(), true)])
        .unwrap();
    assert_eq!(pinned(), ids(&["500", "600", "700"]), "blocks moved");
}

#[test]
fn a_foreign_restricted_table_is_refused() {
    let dir = Dir::new("foreign");
    drop(InboxStore::open(&dir.db(), "1").unwrap());
    let raw = rusqlite::Connection::open(dir.db()).unwrap();
    raw.execute_batch("DROP TABLE inbox_restricted; CREATE TABLE inbox_restricted(contact_id TEXT)").unwrap();
    drop(raw);
    assert!(InboxStore::open(&dir.db(), "1").is_err());
}
