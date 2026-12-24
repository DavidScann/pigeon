//! Distinguish a local deletion from an unsend. A delete immediately followed
//! by a replacement for the same key on this page is not a final deletion.
//! Also how a person removes one message for themselves.

use super::*;
use messenger_core::sqlite::inbox::{InboxReader, MAX_CHANGES, PlainRemoval, SealedChat, SealedDeletion, SealedName};
use messenger_e2ee::jid::{GROUP_SERVER, Jid, MESSENGER_SERVER};
use messenger_protocol::e2ee_message::{SyncAction, common::MessageKey};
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

/// How far an encrypted removal got: nothing was removed; it was removed here and nobody is being
/// told; or a positive number, the request that tells our other devices. Part of the JNI contract.
pub(crate) const SEALED_NOTHING: i64 = 0;
pub(crate) const SEALED_HERE: i64 = -1;

/// What a deletion from another device took. A chat's deletion says which threads it was.
pub(crate) enum Deleted {
    Message,
    Chat(SealedDeletion),
}

/// Names nothing: a deletion holds chat IDs.
impl std::fmt::Debug for Deleted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self { Self::Message => "Message", Self::Chat(_) => "Chat" })
    }
}

/// The JID a sync action names the chat by.
fn chat_jid(name: &SealedName) -> String {
    let server = if name.group { GROUP_SERVER } else { MESSENGER_SERVER };
    Jid::new(name.id.clone(), server).to_string()
}

/// The ID in a JID of `server`, when it is a plain account or group ID.
fn id_of<'a>(jid: &'a str, server: &str) -> Option<&'a str> {
    let id = jid.strip_suffix(server)?.strip_suffix('@')?;
    (!id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}

fn chat_of(jid: &str) -> Option<SealedChat<'_>> {
    id_of(jid, MESSENGER_SERVER).map(SealedChat::Person)
        .or_else(|| id_of(jid, GROUP_SERVER).map(SealedChat::Group))
}

fn tell_others(session: Option<&Shared>, inbox: &Path, account: &str, thread: &str, action: SyncAction) -> i64 {
    session.filter(|shared| shared.inbox.get().is_some_and(|(path, owner)| path == inbox && owner == account))
        .and_then(|shared| shared.queue_e2ee_sync(thread, action))
        .map_or(SEALED_HERE, |request| request as i64)
}

/// "Remove for you" in an encrypted chat: from this device as [`remove_from_device`] does, and then
/// word of it to our other devices when `tell` asks for that. A failure to tell them leaves the
/// message removed.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn remove_sealed(session: Option<&Shared>, inbox: &Path, account: &str, thread: &str, id: &str, tell: bool)
    -> i64 {
    // Read before the row goes. Messages the server names `mid.` are not encrypted ones.
    let named = if tell && !id.starts_with("mid.") {
        let _writer = inbox_write_lock();
        InboxStore::open_existing(inbox, account).ok().and_then(|store| {
            let name = store.sealed_name(account, thread).ok()??;
            let message = store.message(id).ok()??;
            Some((name, message.sender_id))
        })
    } else { None };
    if !remove_from_device(session, inbox, account, thread, id) { return SEALED_NOTHING; }
    let Some((name, sender)) = named else { return SEALED_HERE };
    let from_me = sender == account;
    let key = MessageKey { remote_jid: Some(chat_jid(&name)), from_me: Some(from_me), id: Some(id.to_owned()),
        participant: (name.group && !from_me).then(|| Jid::new(sender, MESSENGER_SERVER).to_string()) };
    tell_others(session, inbox, account, thread, SyncAction::DeleteMessage(key))
}

/// "Delete chat" for an encrypted chat: from this device, and then word of it to our other devices
/// when `tell` asks for that. It needs no connection to delete here.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn delete_sealed(session: Option<&Shared>, inbox: &Path, account: &str, thread: &str, tell: bool) -> i64 {
    let taken = {
        let _writer = inbox_write_lock();
        InboxStore::open_existing(inbox, account).and_then(|mut store| {
            // What waits under the other key joins the thread first.
            let _ = store.adopt_orphan_messages(account);
            store.delete_sealed_thread(account, thread)
        })
    };
    let Ok(Some((name, deletion))) = taken else { return SEALED_NOTHING };
    let through = deletion.through_ms;
    erase_after(session, inbox, account, &[Deleted::Chat(deletion)]);
    if let Some(shared) = session.filter(|shared| shared.inbox.get()
        .is_some_and(|(path, owner)| path == inbox && owner == account)) {
        lock(&shared.status).changes += 1;
    }
    // A chat with nothing in it has no time to name.
    if !tell || through == 0 { return SEALED_HERE; }
    // As the web client states it: the newest message's second, and one more.
    let action = SyncAction::DeleteChat { chat_id: chat_jid(&name),
        last_message_timestamp: i64::try_from(through / 1000).map_or(i64::MAX, |secs| secs.saturating_add(1)) };
    tell_others(session, inbox, account, thread, action)
}

/// Applies one deletion that another device of this account sent at `sent_ms`. The caller has
/// established the sender and holds the write lock. `None` when it took nothing.
pub(crate) fn apply_synced(store: &mut InboxStore, account: &str, sent_ms: u64, action: &SyncAction)
    -> Result<Option<Deleted>, &'static str> {
    match action {
        SyncAction::DeleteChat { chat_id, last_message_timestamp } => {
            let (Some(chat), Ok(stated)) = (chat_of(chat_id), u64::try_from(*last_message_timestamp)) else {
                return Ok(None);
            };
            // Seconds; the web client reads a larger number as milliseconds.
            let stated_ms = if stated > i32::MAX as u64 { stated } else { stated * 1000 };
            // Never past when it was sent: what comes later must be seen.
            let through = stated_ms.min(sent_ms.saturating_add(1000));
            let _ = store.adopt_orphan_messages(account);
            store.delete_sealed_chat(account, chat, through).map(|taken| taken.map(Deleted::Chat))
        }
        SyncAction::DeleteMessage(key) => {
            let (Some(chat), Some(from_me), Some(id)) =
                (key.remote_jid.as_deref().and_then(chat_of), key.from_me, key.id.as_deref()) else { return Ok(None) };
            if id.len() > 512 || id.chars().any(char::is_control) { return Ok(None); }
            let author = key.participant.as_deref().and_then(|jid| id_of(jid, MESSENGER_SERVER));
            store.delete_sealed_message(account, chat, id, from_me, author)
                .map(|found| found.then_some(Deleted::Message))
        }
    }
    .map_err(|e| e.code())
}

/// What a deletion leaves outside the database: sealed files, pictures held in memory and, for a
/// chat with nothing left, its draft. Call without the write lock.
pub(crate) fn erase_after(session: Option<&Shared>, inbox: &Path, account: &str, deleted: &[Deleted]) {
    if deleted.is_empty() { return; }
    let serves = |shared: &&Shared| shared.inbox.get().is_some_and(|(path, owner)| path == inbox && owner == account);
    let session = session.filter(serves);
    for taken in deleted {
        let Deleted::Chat(chat) = taken else { continue };
        if !chat.emptied { continue; }
        for thread in &chat.threads {
            if let Some(shared) = session {
                lock(&shared.pictures).attachments.forget(thread, None);
            }
            if let Some(directory) = inbox.parent() {
                for route in [super::SEND_PLAIN, super::SEND_ENCRYPTED] {
                    let _ = crate::e2ee_store::EncryptedFileStore::erase_draft(directory, account, route as u8, thread);
                }
            }
        }
    }
    // The messages' sealed files, listed with the deletion so that a crash does not lose them.
    while super::expiry::sweep(session, inbox, account).is_some_and(|sweep| sweep.removed) {}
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
