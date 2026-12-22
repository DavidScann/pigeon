//! The Android half of disappearing messages: what the core removed still has a
//! sealed descriptor and pictures in memory to erase. Unverified live.

use super::*;
use messenger_core::sqlite::inbox::InboxReader;
use std::path::Path;

/// What a sweep found.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Sweep {
    /// Something was removed since the last sweep, by this one or by a read.
    pub(crate) removed: bool,
    /// The earliest deadline still ahead, or 0.
    pub(crate) next_ms: u64,
}

/// Remove what is due, erase its files and say when to look again. It needs no
/// connection. `session` is told when it serves this inbox.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn sweep(session: Option<&Shared>, inbox: &Path, account: &str) -> Option<Sweep> {
    let serves = |shared: &&Shared| {
        shared
            .inbox
            .get()
            .is_some_and(|(path, owner)| path == inbox && owner == account)
    };
    let session = session.filter(serves);
    // Usually nothing is due: answer without opening the inbox for writing.
    if let Ok(peek) = InboxReader::expiry_peek(inbox, account, None)
        && !peek.work
    {
        return Some(Sweep { removed: false, next_ms: peek.next_ms.map_or(0, |at| at.max(1)) });
    }
    let directory = inbox.parent()?;
    let _writer = inbox_write_lock();
    // Opening sweeps already.
    let mut store = InboxStore::open_existing(inbox, account).ok()?;
    let mut removed = false;
    loop {
        let files = store.expired_files().ok()?;
        if files.is_empty() {
            break;
        }
        let mut erased = Vec::with_capacity(files.len());
        for (thread, id) in &files {
            if let Some(shared) = session
                && !thread.is_empty()
            {
                lock(&shared.pictures).attachments.forget(thread, Some(id));
            }
            if crate::e2ee_store::EncryptedFileStore::erase_media(directory, account, id).is_ok() {
                erased.push(id.as_str());
            }
        }
        // Announcing brings the next sweep, so one that erased nothing must stay quiet.
        removed |= !erased.is_empty();
        store.expired_files_erased(account, &erased).ok()?;
        // A file that could not be erased stays listed for the next sweep.
        if erased.len() < files.len() {
            break;
        }
    }
    if removed && let Some(shared) = session {
        // The changed count is what redraws the chat and retires its notification.
        lock(&shared.status).changes += 1;
    }
    let next_ms = store.next_expiry().ok()?.map_or(0, |at| at.max(1));
    Some(Sweep { removed, next_ms })
}

/// The chat's disappearing setting as `lifetime_secs << 1 | after_read`, or -1
/// when it is off or unknown.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn chat_setting(inbox: &Path, account: &str, thread: &str) -> i64 {
    match InboxReader::expiry_peek(inbox, account, Some(thread)).map(|peek| peek.chat) {
        Ok(Some(timer)) if timer.lifetime_secs > 0 => {
            i64::from(timer.lifetime_secs) << 1 | i64::from(timer.after_read)
        }
        _ => -1,
    }
}

/// The person saw the chat up to `head`. True when a "seen once" clock started.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn seen(inbox: &Path, account: &str, thread: &str, head: &str) -> bool {
    if InboxReader::expiry_peek(inbox, account, None).is_ok_and(|peek| !peek.waiting) {
        return false;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let _writer = inbox_write_lock();
    InboxStore::open_existing(inbox, account)
        .and_then(|mut store| store.seen_here(account, thread, head, now))
        .is_ok_and(|started| started > 0)
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::*;
    use crate::inbox_jni::{identifier, read_path};
    use jni::{
        JNIEnv,
        objects::{JClass, JString},
        sys::{JNI_FALSE, jboolean, jlong},
    };
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// `next_deadline_ms << 1 | removed`, or -1 when the inbox could not be swept.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeExpiry_sweepNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account)) =
                (read_path(&mut env, &inbox), identifier(&mut env, &account))
            else {
                return -1;
            };
            let session = crate::web_connector::session(handle as u64);
            sweep(session.as_deref(), Path::new(&path), &account).map_or(-1, |s| {
                (s.next_ms.min(i64::MAX as u64 >> 1) as i64) << 1 | i64::from(s.removed)
            })
        }))
        .unwrap_or(-1)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeExpiry_settingNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread)) = (
                read_path(&mut env, &inbox),
                identifier(&mut env, &account),
                identifier(&mut env, &thread),
            ) else {
                return -1;
            };
            chat_setting(Path::new(&path), &account, &thread)
        }))
        .unwrap_or(-1)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeExpiry_seenNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
        head: JString<'_>,
    ) -> jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let (Ok(path), Ok(account), Ok(thread), Ok(head)) = (
                read_path(&mut env, &inbox),
                identifier(&mut env, &account),
                identifier(&mut env, &thread),
                identifier(&mut env, &head),
            ) else {
                return JNI_FALSE;
            };
            seen(Path::new(&path), &account, &thread, &head) as jboolean
        }))
        .unwrap_or(JNI_FALSE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::e2ee_store::EncryptedFileStore;
    use messenger_core::sqlite::inbox::{MessageTimer, ThreadMeta};

    #[test]
    fn a_sweep_erases_the_sealed_descriptor_signals_once_and_says_when_to_look_again() {
        let dir = std::env::temp_dir().join(format!("expiry-sweep-{}-{}", std::process::id(), rand::random::<u64>()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("inbox.sqlite");
        let account = "100000000000001";
        let mut store = InboxStore::open(&path, account).unwrap();
        store
            .upsert_threads(account, &[ThreadMeta { thread_id: "sealed".into(), name: None, kind: 15, encrypted: true,
                last_activity_ms: 1, unread_count: None, has_messages: false }])
            .unwrap();
        let later = 4_000_000_000_000;
        let message = |id: &str| InboxMessage { id: id.into(), thread_id: "sealed".into(), sender_id: "100000000000002".into(),
            body: "synthetic".into(), timestamp_ms: 1 };
        let timer = |id: &str, deadline| MessageTimer { message_id: id.into(), sender_id: "100000000000002".into(),
            deadline_ms: Some(deadline), read_window_ms: None };
        let messages = [message("due"), message("ahead")];
        // Stored long ago by the clock of its arrival, so nothing was late then.
        persist_expiring(&mut store, account, &[], &messages, (&[timer("due", 60_000), timer("ahead", later)], 500), &mut 0, "test")
            .unwrap();
        drop(store);
        let device = EncryptedFileStore::new(&dir, account, &[7; 32]).unwrap();
        for id in ["due", "ahead"] {
            device.media(id).write(b"synthetic descriptor").unwrap();
        }
        assert_eq!(chat_setting(&path, account, "sealed"), -1);
        let shared = Shared::new(false);
        shared.inbox.set((path.clone(), account.into())).unwrap();

        let found = sweep(Some(&shared), &path, account).unwrap();
        assert_eq!(found, Sweep { removed: true, next_ms: later });
        assert_eq!(lock(&shared.status).changes, 1);
        assert!(device.media("due").read().unwrap().is_none());
        assert!(device.media("ahead").read().unwrap().is_some());

        assert_eq!(sweep(Some(&shared), &path, account), Some(Sweep { removed: false, next_ms: later }));
        assert_eq!(lock(&shared.status).changes, 1);
        // Sign-out took the inbox: there is nothing to look at again.
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(sweep(None, &path, account), None);
    }
}
