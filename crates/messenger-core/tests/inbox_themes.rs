#![cfg(feature = "sqlite")]
//! Bubble colors in the web inbox store. All data is synthetic.

use messenger_core::sqlite::inbox::{InboxStore, ThemeUpdate, MAX_THEME_ROWS, MAX_THEME_UPDATES};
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
        let path = std::env::temp_dir().join(format!("messenger-themes-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> PathBuf { self.0.join("inbox.sqlite") }
}
impl Drop for Database {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn set(thread: &str, color: i32) -> ThemeUpdate { ThemeUpdate { thread_id: thread.into(), color: Some(color) } }
fn clear(thread: &str) -> ThemeUpdate { ThemeUpdate { thread_id: thread.into(), color: None } }
fn sorted(mut v: Vec<(String, i32)>) -> Vec<(String, i32)> { v.sort(); v }

#[test]
fn colors_survive_a_reopen_and_clear() {
    let db = Database::new();
    let (a, b) = (0xFF11_2233u32 as i32, 0xFF44_5566u32 as i32);
    {
        let mut store = InboxStore::open(&db.path(), ME).unwrap();
        assert!(store.stored_themes(ME).unwrap().is_empty());
        assert_eq!(store.apply_themes(ME, &[set("t1", a), set("t2", a)]).unwrap(), 2);
        assert_eq!(store.apply_themes(ME, &[set("t1", a)]).unwrap(), 0);
        assert_eq!(store.apply_themes(ME, &[set("t2", b)]).unwrap(), 1);
    }
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!(sorted(store.stored_themes(ME).unwrap()), vec![("t1".to_owned(), a), ("t2".to_owned(), b)]);
    assert_eq!(store.apply_themes(ME, &[clear("t1"), clear("never-set")]).unwrap(), 1);
    assert_eq!(store.stored_themes(ME).unwrap(), vec![("t2".to_owned(), b)]);
}

#[test]
fn received_themes_keep_their_latest_colour_and_are_bounded() {
    use messenger_core::sqlite::inbox::MAX_THEME_CHOICES;
    let db = Database::new();
    let (a, b) = (0xFF11_2233u32 as i32, 0xFF44_5566u32 as i32);
    {
        let mut store = InboxStore::open(&db.path(), ME).unwrap();
        assert!(store.theme_choices(ME).unwrap().is_empty());
        assert_eq!(store.apply_theme_choices(ME, &[(9, a), (5, a)]).unwrap(), 2);
        assert_eq!(store.apply_theme_choices(ME, &[(9, a)]).unwrap(), 0);
        assert_eq!(store.apply_theme_choices(ME, &[(9, b)]).unwrap(), 1);
        for bad in [(0, a), (-1, a), (7, 0)] {
            assert!(store.apply_theme_choices(ME, &[bad]).is_err());
        }
        assert!(store.apply_theme_choices("other", &[]).is_err());
        assert!(store.theme_choices("other").is_err());
    }
    let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
    assert_eq!(store.theme_choices(ME).unwrap(), vec![(5, a), (9, b)]);
    let many: Vec<_> = (100..100 + MAX_THEME_CHOICES).map(|id| (id, a)).collect();
    store.apply_theme_choices(ME, &many).unwrap();
    assert_eq!(store.theme_choices(ME).unwrap().len() as i64, MAX_THEME_CHOICES);
    // A known theme still changes colour when the table is full.
    assert_eq!(store.apply_theme_choices(ME, &[(5, b)]).unwrap(), 1);
}

#[test]
fn another_account_cannot_read_or_write() {
    let db = Database::new();
    let mut store = InboxStore::open(&db.path(), ME).unwrap();
    store.apply_themes(ME, &[set("t1", 0xFF00_0001u32 as i32)]).unwrap();
    assert!(store.apply_themes("other", &[]).is_err());
    assert!(store.stored_themes("other").is_err());
    assert!(InboxStore::open_existing(&db.path(), "other").is_err());
}

#[test]
fn bad_input_is_refused_and_rows_are_bounded() {
    let db = Database::new();
    let mut store = InboxStore::open(&db.path(), ME).unwrap();
    assert!(store.apply_themes(ME, &[set("", 5)]).is_err());
    assert!(store.apply_themes(ME, &[set("t", 0)]).is_err());
    assert!(store.apply_themes(ME, &vec![set("t", 5); MAX_THEME_UPDATES + 1]).is_err());
    assert!(store.stored_themes(ME).unwrap().is_empty());
    let color = 0xFF00_00FFu32 as i32;
    for chunk in 0..(MAX_THEME_ROWS as usize / MAX_THEME_UPDATES + 1) {
        let batch: Vec<_> = (0..MAX_THEME_UPDATES).map(|i| set(&format!("t{}", chunk * MAX_THEME_UPDATES + i), color)).collect();
        store.apply_themes(ME, &batch).unwrap();
    }
    assert_eq!(store.stored_themes(ME).unwrap().len() as i64, MAX_THEME_ROWS);
    // A full table still accepts a change to a known thread.
    assert_eq!(store.apply_themes(ME, &[set("t0", 0xFF00_0001u32 as i32)]).unwrap(), 1);
}

#[test]
fn an_older_store_gains_the_table_and_a_foreign_table_is_refused() {
    let db = Database::new();
    drop(InboxStore::open(&db.path(), ME).unwrap());
    let raw = Connection::open(db.path()).unwrap();
    raw.execute_batch("DROP TABLE inbox_themes").unwrap();
    drop(raw);
    {
        let mut store = InboxStore::open_existing(&db.path(), ME).unwrap();
        store.apply_themes(ME, &[set("t1", 0xFF00_0002u32 as i32)]).unwrap();
    }
    Connection::open(db.path()).unwrap().execute_batch("DROP TABLE inbox_themes; CREATE TABLE inbox_themes(x TEXT)").unwrap();
    assert!(InboxStore::open_existing(&db.path(), ME).is_err());
}
