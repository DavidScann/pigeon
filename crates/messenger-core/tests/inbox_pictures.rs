#![cfg(feature = "sqlite")]
//! Picture links in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{
    ContactName, InboxStore, ParticipantChange, PictureOwner, PictureUpdate, StoredPictures, ThreadMeta, MAX_PICTURE_UPDATES,
};
use rusqlite::Connection;
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
};

const ME: &str = "account-a";
static NEXT: AtomicU64 = AtomicU64::new(1);

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("messenger-pictures-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf { self.0.join("inbox.sqlite") }
}
impl Drop for Database {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn update(owner: PictureOwner, id: &str, url: &str) -> PictureUpdate {
    PictureUpdate { owner, id: id.into(), url: url.into() }
}
fn sorted(mut pictures: StoredPictures) -> StoredPictures {
    pictures.threads.sort();
    pictures.contacts.sort();
    pictures.peers.sort();
    pictures
}

#[test]
fn links_survive_a_reopen_and_the_newest_one_wins() {
    let db = Database::new();
    {
        let mut store = InboxStore::open(&db.path(), ME).unwrap();
        assert_eq!(store.stored_pictures(ME).unwrap(), StoredPictures::default());
        let first = [update(PictureOwner::Thread, "t1", "https://a.invalid/1"), update(PictureOwner::Contact, "7", "https://a.invalid/c7")];
        assert_eq!(store.upsert_pictures(ME, &first).unwrap(), 2);
        // The same link again changes nothing; a new link replaces the old one.
        assert_eq!(store.upsert_pictures(ME, &first).unwrap(), 0);
        assert_eq!(store.upsert_pictures(ME, &[update(PictureOwner::Thread, "t1", "https://a.invalid/2")]).unwrap(), 1);
    }
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    let stored = sorted(store.stored_pictures(ME).unwrap());
    assert_eq!(stored.threads, vec![("t1".to_owned(), "https://a.invalid/2".to_owned())]);
    assert_eq!(stored.contacts, vec![("7".to_owned(), "https://a.invalid/c7".to_owned())]);
    assert!(stored.peers.is_empty());
    // An expired link is forgotten and stays gone until a fresh record arrives.
    assert_eq!(store.forget_pictures(ME, &["https://a.invalid/2".to_owned()]).unwrap(), 1);
    assert!(store.stored_pictures(ME).unwrap().threads.is_empty());
    assert_eq!(store.upsert_pictures(ME, &[update(PictureOwner::Thread, "t1", "https://a.invalid/3")]).unwrap(), 1);
}

#[test]
fn only_private_threads_can_use_a_members_picture() {
    let db = Database::new();
    let mut store = InboxStore::open(&db.path(), ME).unwrap();
    store.upsert_contacts(ME, &[ContactName { contact_id: "7".into(), name: Some("Alex Example".into()) }]).unwrap();
    let add = |t: &str, c: &str| ParticipantChange::Add { thread_id: t.into(), contact_id: c.into() };
    store.apply_participants(ME, &[add("t1", ME), add("t1", "7"), add("g", ME), add("g", "7"), add("g", "8"), add("alone", ME)]).unwrap();
    assert!(store.stored_pictures(ME).unwrap().peers.is_empty());
    let meta = |id: &str, kind| ThreadMeta { thread_id: id.into(), name: None, kind,
        encrypted: kind == 15 || kind == 16, last_activity_ms: 1, unread_count: None, has_messages: false };
    store.upsert_threads(ME, &[meta("t1",1),meta("g",2),meta("partial",16),meta("alone",15),meta("direct",15),
        meta("missing",1)]).unwrap();
    store.apply_participants(ME, &[add("partial",ME),add("partial","7"),add("direct",ME),
        add("direct","8"),add("missing","7")]).unwrap();
    assert_eq!(sorted(store.stored_pictures(ME).unwrap()).peers, vec![("alone".into(),ME.into()),("direct".into(),"8".into()),("t1".into(),"7".into())]);
    // "alone" is the encrypted chat with yourself, which shows your own picture.
    let ids: Vec<_> = ["t1", "g", "partial", "alone", "direct", "missing", "direct"].map(String::from).to_vec();
    assert_eq!(store.picture_peers(ME,&ids).unwrap(), vec![Some("7".into()),None,None,Some(ME.into()),Some("8".into()),None,Some("8".into())]);
    store.apply_participants(ME, &[add("direct","9")]).unwrap();
    assert_eq!(store.picture_peers(ME,&ids).unwrap()[4], None);
    assert!(store.picture_peers("wrong",&ids).is_err());
    assert!(store.picture_peers(ME,&vec!["t1".into();MAX_PICTURE_UPDATES+1]).is_err());
}

#[test]
fn an_older_store_gains_the_table_in_place_and_keeps_its_rows() {
    let db = Database::new();
    Connection::open(db.path())
        .unwrap()
        .execute_batch(
            "CREATE TABLE inbox_meta(singleton INTEGER PRIMARY KEY CHECK(singleton=1),account TEXT NOT NULL,checkpoint TEXT,revision INTEGER NOT NULL CHECK(revision>=0),last_expected TEXT,last_ids TEXT NOT NULL) STRICT;
             CREATE TABLE inbox_messages(id TEXT PRIMARY KEY,thread_id TEXT NOT NULL,sender_id TEXT NOT NULL,body TEXT NOT NULL,timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms>=0)) STRICT;
             CREATE TABLE inbox_checkpoints(cursor TEXT PRIMARY KEY) STRICT;
             CREATE INDEX inbox_thread_messages ON inbox_messages(thread_id,timestamp_ms,id);
             INSERT INTO inbox_meta VALUES(1,'account-a',NULL,0,NULL,'[]');
             INSERT INTO inbox_messages VALUES('m1','t1','s','hello',5);
             PRAGMA application_id=1296517454;
             PRAGMA user_version=1;",
        )
        .unwrap();
    let tables = || -> i64 {
        Connection::open(db.path()).unwrap()
            .query_row("SELECT count(*) FROM sqlite_schema WHERE name='inbox_pictures'", [], |r| r.get(0)).unwrap()
    };
    assert_eq!(tables(), 0);
    {
        let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
        assert_eq!(tables(), 1);
        store.upsert_pictures(ME, &[update(PictureOwner::Contact, "9", "https://a.invalid/c9")]).unwrap();
    }
    let store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!(store.stored_pictures(ME).unwrap().contacts.len(), 1);
    let raw = Connection::open(db.path()).unwrap();
    assert_eq!(raw.query_row("SELECT count(*) FROM inbox_messages", [], |r| r.get::<_, i64>(0)).unwrap(), 1);
}

#[test]
fn bad_input_is_refused_without_changing_anything() {
    let db = Database::new();
    let mut store = InboxStore::open(&db.path(), ME).unwrap();
    assert!(store.upsert_pictures("other", &[]).is_err());
    assert!(store.upsert_pictures(ME, &[update(PictureOwner::Thread, "", "https://a.invalid/1")]).is_err());
    assert!(store.upsert_pictures(ME, &[update(PictureOwner::Thread, "t", "")]).is_err());
    assert!(store.upsert_pictures(ME, &[update(PictureOwner::Thread, "t", "https://a.invalid/\n")]).is_err());
    let too_many = vec![update(PictureOwner::Thread, "t", "https://a.invalid/1"); MAX_PICTURE_UPDATES + 1];
    assert!(store.upsert_pictures(ME, &too_many).is_err());
    assert_eq!(store.stored_pictures(ME).unwrap(), StoredPictures::default());
}

#[test]
fn a_foreign_table_is_refused_rather_than_trusted() {
    let db = Database::new();
    drop(InboxStore::open(&db.path(), ME).unwrap());
    Connection::open(db.path()).unwrap().execute_batch("DROP TABLE inbox_pictures; CREATE TABLE inbox_pictures(x TEXT)").unwrap();
    assert!(InboxStore::open_existing(&db.path(), ME).is_err());
}
