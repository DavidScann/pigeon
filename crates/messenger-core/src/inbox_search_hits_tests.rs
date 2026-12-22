use super::super::{InboxBatch, InboxMessage, InboxStore, PlainRemoval, ThreadMeta};
use super::SearchHit;

const OWNER: &str = "owner";

fn message(id: &str, at: u64) -> InboxMessage {
    InboxMessage {
        id: id.into(),
        thread_id: "chat".into(),
        sender_id: "other".into(),
        body: "synthetic".into(),
        timestamp_ms: at,
    }
}

#[test]
fn a_match_is_saved_unsaved_or_gone() {
    let path = std::env::temp_dir().join(format!("messengpui-search-hits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    let mut store = InboxStore::open(&path.join("inbox.sqlite"), OWNER).unwrap();
    store
        .upsert_threads(
            OWNER,
            &[ThreadMeta {
                thread_id: "chat".into(),
                name: None,
                kind: 1,
                encrypted: false,
                last_activity_ms: 40,
                unread_count: None,
                has_messages: false,
            }],
        )
        .unwrap();
    store
        .apply_batch(&InboxBatch {
            account: OWNER.into(),
            expected_checkpoint: None,
            next_checkpoint: "1".into(),
            messages: vec![message("kept", 10), message("unsent", 11), message("removed", 12)],
        })
        .unwrap();
    store
        .withdraw_plain(OWNER, &[("chat".into(), "unsent".into()), ("chat".into(), "early".into())])
        .unwrap();
    store
        .remove_plain(OWNER, &[PlainRemoval::Message { thread: "chat", id: "removed" }])
        .unwrap();
    let asked = [
        ("kept", 10),
        ("unsent", 11),
        ("removed", 12),
        ("early", 13),
        ("never", 14),
        ("", 15),
    ];
    use SearchHit::{Gone, Saved, Unsaved};
    assert_eq!(
        store.search_hits(OWNER, "chat", &asked).unwrap(),
        [Saved, Gone, Gone, Gone, Unsaved, Unsaved]
    );
    // Stored here, but in another chat.
    assert_eq!(
        store.search_hits(OWNER, "other-chat", &[("kept", 10)]).unwrap(),
        [Unsaved]
    );
    // A cleared chat takes everything up to the clear with it.
    store
        .remove_plain(OWNER, &[PlainRemoval::Thread { thread: "chat" }])
        .unwrap();
    assert_eq!(
        store.search_hits(OWNER, "chat", &[("never", 14), ("later", 90)]).unwrap(),
        [Gone, Unsaved]
    );
    assert!(store.search_hits("someone", "chat", &asked).is_err());
    drop(store);
    std::fs::remove_dir_all(path).unwrap();
}
