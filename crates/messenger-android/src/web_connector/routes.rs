//! A picker, recording or draft erase is valid for one conversation. Syncing
//! the rest of the inbox must not retire it. Only the connector writes route
//! metadata. Never hold the UI-facing watch lock during a database operation.

use super::{
    Directory, InboxStore, ParticipantChange, Shared, ThreadMeta, VecDeque, lock, persist_metadata,
};

const LIMIT: usize = 8;

#[derive(Default)]
pub(super) struct Watches {
    next: u64,
    recent: VecDeque<(String, u64)>,
}

impl Watches {
    fn observe(&mut self, thread: String) -> u64 {
        let stamp = match self.recent.iter().position(|(id, _)| *id == thread) {
            Some(index) => self.recent.remove(index).unwrap().1,
            None => {
                if self.recent.len() == LIMIT {
                    self.recent.pop_front();
                }
                self.next += 1;
                self.next
            }
        };
        self.recent.push_back((thread, stamp));
        stamp
    }
}

impl Shared {
    pub(super) fn retire_routes(&self, threads: &std::collections::HashSet<String>) {
        lock(&self.routes).recent.retain(|(thread, _)| !threads.contains(thread));
    }

    pub(super) fn route_revision(&self, thread: String) -> u64 {
        self.face(&thread);
        lock(&self.routes).observe(thread)
    }

    pub(super) fn save_metadata(
        &self,
        store: &mut InboxStore,
        account: &str,
        directory: &Directory,
        threads: &[ThreadMeta],
    ) -> Result<usize, (&'static str, &'static str)> {
        if threads.is_empty()
            && directory.participants.is_empty()
            && directory.folders.is_empty()
            && directory.blocks.is_empty()
        {
            return persist_metadata(store, account, directory, threads);
        }
        // A block names a person, not a chat, so every watched route is compared.
        let touched = |id: &str| {
            !directory.blocks.is_empty()
                || threads.iter().any(|t| t.thread_id == id)
                || directory.folders.iter().any(|(thread_id, _)| thread_id == id)
                || directory.participants.iter().any(|p| match p {
                    ParticipantChange::Add { thread_id, .. }
                    | ParticipantChange::Remove { thread_id, .. }
                    | ParticipantChange::Clear { thread_id }
                    | ParticipantChange::Nickname { thread_id, .. } => thread_id == id,
                })
        };
        let watched = lock(&self.routes).recent.clone();
        let before: Vec<_> = watched
            .into_iter()
            .filter(|(id, _)| touched(id))
            .map(|(id, stamp)| (id.clone(), stamp, store.thread_route(account, &id)))
            .collect();
        let result = persist_metadata(store, account, directory, threads);
        if result == Ok(0) {
            return result;
        }
        // Compare final state even when a batch cleared and re-added participants.
        // Partial writes, an unavailable read or a newly registered observer
        // racing this update all require a fresh check.
        let unchanged: Vec<_> = before
            .into_iter()
            .filter_map(|(id, stamp, old)| {
                let old = old.ok()?;
                (result.is_ok()
                    && store
                        .thread_route(account, &id)
                        .is_ok_and(|route| route == old))
                .then_some(stamp)
            })
            .collect();
        let current = lock(&self.routes).recent.clone();
        let changed: Vec<_> = current
            .iter()
            .filter(|(id, stamp)| !unchanged.contains(stamp) && touched(id))
            .map(|(_, stamp)| *stamp)
            .collect();
        lock(&self.routes)
            .recent
            .retain(|(_, stamp)| !changed.contains(stamp));
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_effective_route_changes_retire_the_corresponding_watch() {
        let root = std::env::temp_dir().join(format!("messengpui-routes-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let mut store = InboxStore::open(&root.join("db"), "7").unwrap();
        let shared = Shared::new(false);
        let revision = |id: &str| shared.route_revision(id.into());
        let thread = |id: &str, time: u64, encrypted| ThreadMeta {
            thread_id: id.into(),
            name: Some(format!("name {time}")),
            kind: if encrypted { 15 } else { 1 },
            encrypted,
            last_activity_ms: time,
            unread_count: Some(time as u32),
            has_messages: false,
        };
        let members = |other: &str| Directory {
            contacts: vec![],
            folders: vec![],
            blocks: vec![],
            usernames: vec![],
            first_names: vec![],
            block_flags: vec![],
            participants: vec![
                ParticipantChange::Clear {
                    thread_id: "10".into(),
                },
                ParticipantChange::Add {
                    thread_id: "10".into(),
                    contact_id: "7".into(),
                },
                ParticipantChange::Add {
                    thread_id: "10".into(),
                    contact_id: other.into(),
                },
            ],
        };
        let original = revision("10");
        let second = revision("11");
        shared
            .save_metadata(&mut store, "7", &members("8"), &[thread("10", 1, false)])
            .unwrap();
        let plain = revision("10");
        assert_ne!(original, plain);
        assert_eq!(second, revision("11"));
        shared
            .save_metadata(
                &mut store,
                "7",
                &members("8"),
                &[thread("10", 2, false), thread("11", 3, false)],
            )
            .unwrap();
        assert_eq!(plain, revision("10"));
        assert_ne!(second, revision("11"));
        shared
            .save_metadata(&mut store, "7", &members("8"), &[thread("10", 2, true)])
            .unwrap();
        let encrypted = revision("10");
        assert_ne!(plain, encrypted);
        shared
            .save_metadata(&mut store, "7", &members("8"), &[thread("10", 4, false)])
            .unwrap();
        assert_eq!(encrypted, revision("10"));
        shared
            .save_metadata(&mut store, "7", &members("9"), &[])
            .unwrap();
        let replaced = revision("10");
        assert_ne!(encrypted, replaced);
        for i in 0..LIMIT {
            revision(&format!("other-{i}"));
        }
        assert_ne!(replaced, revision("10"));
        assert_eq!(lock(&shared.routes).recent.len(), LIMIT);
        drop(store);
        fs::remove_dir_all(root).unwrap();
    }
}
