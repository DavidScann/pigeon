//! A live mailbox push can announce a sequence change without carrying rows.
//! Read the newest conversations once for a burst, even with no screen open.
use crate::lightspeed::Record;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Mailbox {
    sequence: Option<i64>,
    dirty: bool,
    pending: Option<(i64, Instant)>,
    next: Option<Instant>,
    failures: u8,
    echo: Option<(String, Instant)>,
}

impl Mailbox {
    pub(super) fn observe(&mut self, records: &[Record], now: Instant) {
        let mut mailbox = None;
        let mut sequence = None;
        for record in records {
            match record {
                Record::SyncStart(start) if start.database_id == 1 && mailbox.is_none() => {
                    mailbox = Some(start)
                }
                Record::SequenceId { last_applied } => sequence = Some(*last_applied),
                Record::SyncEnd(_) => {}
                Record::Unhandled { name, .. } if name == "disableSyncForSyncGroup" => {}
                _ => return,
            }
        }
        let (Some(start), Some(sequence)) = (mailbox, sequence) else {
            return;
        };
        if let Some((cursor, until)) = self.echo.take()
            && now < until
            && start.current_cursor.as_ref() == Some(&cursor)
        {
            return;
        }
        if self.sequence.is_none_or(|previous| sequence > previous) {
            self.sequence = Some(sequence);
            self.dirty = true;
        }
    }

    pub(super) fn resume(&mut self, request: u16, cursor: &str, now: Instant) {
        self.pending = Some((i64::from(request), now + Duration::from_secs(30)));
        self.echo = Some((cursor.to_owned(), now + Duration::from_secs(5)));
    }

    pub(super) fn dispatch(&mut self, now: Instant, fetch: impl FnOnce() -> Option<i64>) {
        if let Some((_, until)) = self.pending {
            if now < until {
                return;
            }
            self.pending = None;
            self.failed(now);
        }
        if !self.dirty || self.next.is_some_and(|at| now < at) {
            return;
        }
        self.dirty = false;
        self.next = Some(now + Duration::from_secs(2));
        match fetch() {
            Some(task) => self.pending = Some((task, now + Duration::from_secs(30))),
            None => self.failed(now),
        }
    }

    fn failed(&mut self, now: Instant) {
        self.failures = (self.failures + 1).min(5);
        self.next = Some(now + Duration::from_secs(2 << self.failures));
        self.dirty |= self.failures <= 2;
    }

    pub(super) fn answered(&mut self, task: i64, accepted: bool, now: Instant) -> bool {
        if !self.pending.is_some_and(|(id, _)| id == task) {
            return false;
        }
        self.pending = None;
        if accepted {
            self.failures = 0;
        } else {
            self.failed(now);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lightspeed::SyncTransactionStart;

    fn bump(database_id: i64, last_applied: i64) -> Vec<Record> {
        vec![
            Record::SyncStart(SyncTransactionStart {
                database_id,
                epoch_id: None,
                current_cursor: None,
                next_cursor: None,
                current_sequence_id: None,
                sync_status: Some(2),
                send_sync_params: false,
                min_time_to_sync_ms: None,
                can_ignore_timestamp: false,
                sync_channel: Some(1),
            }),
            Record::Unhandled {
                name: "disableSyncForSyncGroup".into(),
                args: vec![],
            },
            Record::SequenceId { last_applied },
        ]
    }

    #[test]
    fn only_new_mailbox_notices_wake_the_reader_and_bursts_coalesce() {
        let mut sync = Mailbox::default();
        let now = Instant::now();
        sync.observe(&bump(2, 10), now);
        let mut full = bump(1, 10);
        full.push(Record::ThreadDeleted { thread_key: 20 });
        sync.observe(&full, now);
        sync.dispatch(now, || panic!("unrelated push"));
        sync.observe(&bump(1, 11), now);
        sync.dispatch(now, || Some(5));
        assert!(!sync.answered(6, true, now));
        sync.observe(&bump(1, 12), now);
        sync.observe(&bump(1, 13), now);
        sync.dispatch(now + Duration::from_secs(3), || panic!("already in flight"));
        assert!(sync.answered(5, true, now));
        sync.dispatch(now + Duration::from_secs(3), || Some(6));
        assert!(sync.answered(6, true, now));
        sync.observe(&bump(1, 13), now);
        sync.dispatch(now + Duration::from_secs(600), || {
            panic!("idle or duplicate")
        });
    }

    #[test]
    fn resubscribe_echo_is_ignored_once_and_never_hides_a_later_notice() {
        let now = Instant::now();
        let mut sync = Mailbox::default();
        sync.resume(7, "cursor", now);
        assert!(sync.answered(7, true, now));
        let mut notice = bump(1, 42);
        if let Record::SyncStart(start) = &mut notice[0] {
            start.current_cursor = Some("cursor".into());
        }
        sync.observe(&notice, now);
        sync.dispatch(now, || panic!("echo triggered a refresh"));
        sync.observe(&notice, now);
        sync.dispatch(now, || Some(8));
        assert!(sync.answered(8, true, now));
        sync.observe(&bump(1, 41), now);
        sync.dispatch(now + Duration::from_secs(10), || panic!("stale sequence"));
    }

    #[test]
    fn unanswered_reads_back_off_and_stop() {
        let mut sync = Mailbox::default();
        let now = Instant::now();
        sync.observe(&bump(1, 1), now);
        sync.dispatch(now, || Some(1));
        sync.dispatch(now + Duration::from_secs(31), || panic!("timeout backoff"));
        let mut tries = 0;
        for seconds in [35, 43, 120, 600] {
            sync.dispatch(now + Duration::from_secs(seconds), || {
                tries += 1;
                None
            });
        }
        assert_eq!(tries, 2);
    }
}
