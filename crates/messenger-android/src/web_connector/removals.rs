//! Distinguish a local deletion from an unsend. A delete immediately followed
//! by a replacement for the same key on this page is not a final deletion.

use super::*;
use messenger_core::sqlite::inbox::{MAX_CHANGES, PlainRemoval};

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
            Record::Message(m) if !m.is_admin_message && m.sender_id.is_some_and(|s| s > 0) => {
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
