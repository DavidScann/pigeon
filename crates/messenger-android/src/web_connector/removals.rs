//! Distinguish a local deletion from an unsend. A delete immediately followed
//! by a replacement for the same key on this page is not a final deletion.
//! Also how a person removes one message for themselves.

use super::*;
use messenger_core::sqlite::inbox::{InboxReader, MAX_CHANGES, PlainRemoval};
use std::path::Path;

pub(crate) const REMOVAL_NONE: i32 = 0;
/// The server removes it for the whole account.
pub(crate) const REMOVAL_ACCOUNT: i32 = 1;
/// Encrypted: only this device forgets it.
pub(crate) const REMOVAL_DEVICE: i32 = 2;

/// How a message of a saved chat can be removed for this person. A device
/// removal writes to nobody, so a held or blocked encrypted chat has it too.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn removal_kind(inbox: &Path, account: &str, thread: &str) -> i32 {
    if super::send_kind(inbox, account, thread) == super::SEND_PLAIN {
        return REMOVAL_ACCOUNT;
    }
    match InboxReader::default().chat_info(inbox, account, thread) {
        Ok(Some(info)) if info.encrypted => REMOVAL_DEVICE,
        _ => REMOVAL_NONE,
    }
}

/// Remove one message of an encrypted chat from this device. It needs no
/// connection and no permission to send. `session` is told when it serves this inbox.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn remove_from_device(
    session: Option<&Shared>,
    inbox: &Path,
    account: &str,
    thread: &str,
    id: &str,
) -> bool {
    let removed = {
        let _writer = inbox_write_lock();
        InboxStore::open_existing(inbox, account)
            .and_then(|mut store| store.remove_local(account, thread, id))
    };
    if !matches!(removed, Ok(true)) {
        return false;
    }
    if let Some(directory) = inbox.parent() {
        // The row is already gone. Failure to clean up a sealed descriptor must
        // not be reported as a failed removal or cause the request to be repeated.
        let _ = crate::e2ee_store::EncryptedFileStore::erase_media(directory, account, id);
    }
    let serves = |shared: &&Shared| {
        shared
            .inbox
            .get()
            .is_some_and(|(path, owner)| path == inbox && owner == account)
    };
    if let Some(shared) = session.filter(serves) {
        lock(&shared.pictures).attachments.forget(thread, Some(id));
        // The changed count is what redraws the chat and retires its notification.
        lock(&shared.status).changes += 1;
    }
    true
}

/// Usually a page contains no deletes. Do not build an index in that case.
pub(super) fn retain_final(records: &mut Vec<Record>) {
    if !records
        .iter()
        .any(|r| matches!(r, Record::MessageDeleted(_) | Record::ThreadDeleted { .. }))
    {
        return;
    }
    let mut later_threads = HashSet::new();
    let mut later_messages = HashSet::new();
    let mut skip = HashSet::new();
    for (index, record) in records.iter().enumerate().rev() {
        match record {
            Record::Thread(row) => {
                later_threads.insert(row.thread_key);
            }
            // An event line is stored too, so its replacement also undoes a deletion.
            Record::Message(m) if m.sender_id.is_some_and(|s| s > 0) => {
                later_messages.insert((m.thread_key, m.message_id.as_str()));
            }
            Record::ThreadDeleted { thread_key } if later_threads.contains(thread_key) => {
                skip.insert(index);
            }
            Record::MessageDeleted(m)
                if later_messages.contains(&(m.thread_key, m.message_id.as_str())) =>
            {
                skip.insert(index);
            }
            _ => {}
        }
    }
    let mut i = 0;
    records.retain(|_| {
        let keep = !skip.contains(&i);
        i += 1;
        keep
    });
}

pub(super) fn apply(
    shared: &Shared,
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let mut items = Vec::new();
    let mut threads = HashSet::new();
    for row in records {
        match row {
            Record::MessageDeleted(m)
                if m.thread_key > 0
                    && !m.message_id.trim().is_empty()
                    && m.message_id.len() <= 512
                    && !m.message_id.chars().any(char::is_control) =>
            {
                items.push((m.thread_key.to_string(), Some(m.message_id.as_str())));
            }
            Record::ThreadDeleted { thread_key } if *thread_key > 0 => {
                let thread = thread_key.to_string();
                if plain::plain_thread(store, account, &thread) && threads.insert(thread.clone()) {
                    items.push((thread, None));
                }
            }
            _ => {}
        }
    }
    if items.is_empty() {
        return Ok(0);
    }
    let mut count = 0;
    for batch in items.chunks(MAX_CHANGES) {
        let removals: Vec<_> = batch
            .iter()
            .map(|(thread, id)| match id {
                Some(id) => PlainRemoval::Message { thread, id },
                None => PlainRemoval::Thread { thread },
            })
            .collect();
        let _writer = inbox_write_lock();
        count += store
            .remove_plain(account, &removals)
            .map_err(|e| ("removal", e.code()))?;
    }
    // Refresh the open pane and invalidate in-flight composer or picker
    // choices. The socket rechecks the saved route before every submission.
    if !threads.is_empty() {
        shared.retire_routes(&threads);
        lock(&shared.activity).retire(&threads);
        {
            let mut pictures = lock(&shared.pictures);
            for id in threads.iter().filter_map(|s| plain::key(s)) {
                pictures.threads.remove(&id);
                pictures.other.remove(&id);
                pictures.learned.remove(&(true, id));
            }
        }
        {
            let mut themes = lock(&shared.themes);
            for id in threads.iter().filter_map(|s| plain::key(s)) {
                themes.bubbles.remove(&id);
                themes.pending.remove(&id);
                themes.emoji.remove(&id);
                themes.pending_emoji.remove(&id);
            }
        }
        lock(&shared.status).appearance += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_chats_remove_for_the_account_and_encrypted_ones_from_this_device() {
        use messenger_core::sqlite::inbox::ParticipantChange;
        let dir = std::env::temp_dir().join(format!(
            "removal-kind-{}-{}",
            std::process::id(),
            rand::random::<u64>()
        ));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let account = "100000000000001";
        let mut store = InboxStore::open(&path, account).unwrap();
        let meta = |id: &str, kind, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: None,
            kind,
            encrypted,
            last_activity_ms: 1,
            unread_count: None,
            has_messages: false,
        };
        store
            .upsert_threads(
                account,
                &[
                    meta("11", 1, false),
                    meta("12", 2, false),
                    meta("sealed", 15, true),
                    meta("alone", 15, true),
                    meta("odd", 1, false),
                ],
            )
            .unwrap();
        let add = |thread: &str, who: &str| ParticipantChange::Add {
            thread_id: thread.into(),
            contact_id: who.into(),
        };
        store
            .apply_participants(
                account,
                &[add("sealed", account), add("sealed", "100000000000002")],
            )
            .unwrap();
        let kind = |thread| removal_kind(&path, account, thread);
        assert_eq!(kind("11"), REMOVAL_ACCOUNT);
        assert_eq!(kind("12"), REMOVAL_ACCOUNT);
        assert_eq!(kind("sealed"), REMOVAL_DEVICE);
        assert_eq!(kind("alone"), REMOVAL_DEVICE);
        assert_eq!(kind("odd"), REMOVAL_NONE);
        assert_eq!(kind("missing"), REMOVAL_NONE);
        store
            .set_thread_folders(
                account,
                &[
                    ("11".to_owned(), ThreadFolder::Requests),
                    ("12".to_owned(), ThreadFolder::Archived),
                    ("sealed".to_owned(), ThreadFolder::Spam),
                ],
            )
            .unwrap();
        assert_eq!(kind("11"), REMOVAL_NONE);
        assert_eq!(kind("12"), REMOVAL_ACCOUNT);
        assert_eq!(kind("sealed"), REMOVAL_DEVICE);

        let message = |id: &str, thread: &str| InboxMessage {
            id: id.into(),
            thread_id: thread.into(),
            sender_id: "100000000000002".into(),
            body: "example".into(),
            timestamp_ms: 1,
        };
        let rows = [message("a", "sealed"), message("b", "sealed"), message("plain", "11")];
        persist(&mut store, account, &[], &rows, &mut 0).unwrap();
        // Sending is off, and there need not be a session at all.
        let shared = Shared::new(false);
        shared.inbox.set((path.clone(), account.into())).unwrap();
        let remove = |session, thread, id| remove_from_device(session, &path, account, thread, id);
        assert!(!remove(Some(&shared), "11", "plain"));
        assert!(!remove(Some(&shared), "sealed", "missing"));
        assert_eq!(lock(&shared.status).changes, 0);
        assert!(remove(Some(&shared), "sealed", "a"));
        assert_eq!(lock(&shared.status).changes, 1);
        assert!(!remove(Some(&shared), "sealed", "a"));
        assert!(remove(None, "sealed", "b"));
        assert!(store.message("a").unwrap().is_none() && store.message("b").unwrap().is_none());
        assert!(store.message("plain").unwrap().is_some());
        assert!(lock(&shared.outgoing).is_empty());
        drop(store);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
