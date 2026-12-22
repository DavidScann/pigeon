//! Standalone changes can arrive without a new thread row. Resolve name
//! precedence in record order, then update only the saved display field.
use super::*;
use messenger_protocol::lightspeed::ThreadUpdate;

pub(super) fn renames(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let mut updates = HashMap::new();
    for record in records {
        match record {
            Record::ThreadUpdate(ThreadUpdate::Name {
                thread_key,
                name: Some(value),
            }) if *thread_key > 0
                && value.len() <= MAX_NAME_BYTES
                && !value.chars().any(char::is_control) =>
            {
                let name = (!value.trim().is_empty()).then(|| value.clone());
                updates.insert(*thread_key, name);
            }
            Record::Thread(row) if row.name.as_ref().is_some_and(|n| !n.trim().is_empty()) => {
                updates.remove(&row.thread_key);
            }
            Record::ThreadDeleted { thread_key } => {
                updates.remove(thread_key);
            }
            _ => {}
        }
    }
    if updates.is_empty() {
        return Ok(0);
    }
    let rows: Vec<_> = updates
        .into_iter()
        .map(|(key, name)| (key.to_string(), name))
        .collect();
    let _writer = inbox_write_lock();
    let mut count = 0;
    for chunk in rows.chunks(MAX_DIRECTORY_UPDATES) {
        count += store
            .rename_threads(account, chunk)
            .map_err(|e| ("rename", e.code()))?;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::web_connector::tests::thread;
    use messenger_core::sqlite::inbox::InboxReader;

    #[test]
    fn standalone_changes_preserve_the_route_and_other_owners_of_the_same_image() {
        let root = std::env::temp_dir().join(format!("picture-updates-{}", rand::random::<u64>()));
        std::fs::create_dir(&root).unwrap();
        let db = root.join("inbox");
        let mut store = InboxStore::open(&db, "7").unwrap();
        let shared = Shared::new(false);
        let mut pages = attachments::Incoming::default();
        let mut sequence = 0;
        let mut apply = |store: &mut InboxStore, records: &[Record]| {
            let (threads, messages) = map_records(records);
            pages
                .apply_page(
                    &shared,
                    store,
                    "7",
                    records,
                    &threads,
                    messages,
                    &mut sequence,
                )
                .unwrap()
        };
        let name = |value: &str| {
            Record::ThreadUpdate(ThreadUpdate::Name {
                thread_key: 42,
                name: Some(value.into()),
            })
        };
        let image = |thread_key, url: &str, fallback: Option<&str>| {
            Record::ThreadUpdate(ThreadUpdate::Image {
                thread_key,
                url: Some(url.into()),
                fallback: fallback.map(str::to_owned),
            })
        };
        let address = "https://example.fbcdn.net/picture";
        apply(
            &mut store,
            &[
                thread(42, 16, "first"),
                thread(43, 1, "second"),
                image(42, address, None),
                image(43, "https://example.invalid/a", Some(address)),
            ],
        );
        let first = store.thread_meta("42").unwrap().unwrap();
        let prior = shared.route_revision("42".into());
        let before = lock(&shared.status).directory;
        let version = |key: i64| lock(&shared.pictures).version(&key.to_string());
        assert!(version(42) > 0 && version(42) == version(43));
        apply(
            &mut store,
            &[
                name("changed"),
                image(42, "https://example.invalid/a", None),
            ],
        );
        assert!(lock(&shared.status).directory > before);
        assert!(version(42) > 0);
        assert_eq!(shared.route_revision("42".into()), prior);
        assert_eq!(
            InboxReader::default()
                .chat_heading(&db, "7", "42")
                .unwrap()
                .as_deref(),
            Some("changed")
        );
        assert_eq!(
            store.thread_meta("42").unwrap().unwrap(),
            ThreadMeta {
                name: Some("changed".into()),
                ..first.clone()
            }
        );
        assert_eq!(apply(&mut store, &[name("changed")]), (0, 0));
        apply(
            &mut store,
            &[
                name("ignored"),
                thread(42, 16, "latest"),
                image(42, "", None),
            ],
        );
        assert_eq!(version(42), 0);
        assert_ne!(version(43), 0);
        assert_eq!(
            store.thread_meta("42").unwrap().unwrap().name.as_deref(),
            Some("latest")
        );
        assert_eq!(
            store.stored_pictures("7").unwrap().threads,
            vec![("43".into(), address.into())]
        );
        apply(
            &mut store,
            &[
                thread(42, 16, "older"),
                name(""),
                image(42, "", None),
                image(42, address, None),
            ],
        );
        assert!(store.thread_meta("42").unwrap().unwrap().name.is_none());
        assert_eq!(store.stored_pictures("7").unwrap().threads.len(), 2);
        assert!(
            store
                .clear_thread_pictures("wrong", &["43".into()])
                .is_err()
        );
        assert!(
            store
                .rename_threads("wrong", &[("42".into(), None)])
                .is_err()
        );
        assert!(
            !shared.status_json().contains("changed") && !shared.status_json().contains(address)
        );
        assert!(lock(&shared.outgoing).is_empty());
        drop(store);
        std::fs::remove_dir_all(root).unwrap();
    }
}
