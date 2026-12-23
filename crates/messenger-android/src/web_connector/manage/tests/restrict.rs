//! Restricting a person: asked once, kept only on a clear answer, and nothing shared with them
//! meanwhile. Synthetic IDs only.

use super::*;

fn restrict(on: bool) -> Action {
    Action::Restrict { restrict: on, contact: 0 }
}

impl Fixture {
    fn restricted(&self, contact: i64) -> bool {
        self.store.is_restricted(OWN, &contact.to_string()).unwrap()
    }

    fn may_share(&self, chat: i64) -> bool {
        self.shared.may_share(&self.store, OWN, &chat.to_string())
    }

    /// The person behind the direct chat, restricted as a confirmed request leaves them.
    fn keep_restricted(&mut self) {
        assert!(self.store.set_restricted(OWN, "8", true).unwrap());
    }

    fn listed(&self) -> Option<u64> {
        self.shared.queue_unrestrict(8)
    }
}

#[test]
fn only_a_confirmed_answer_keeps_a_restriction_and_nothing_is_resent() {
    for (outcome, state, kept) in [
        (ChatOutcome::Confirmed, "done", true),
        (ChatOutcome::Rejected, "failed", false),
        (ChatOutcome::Unanswered, "unknown", false),
        (ChatOutcome::Answered, "unknown", false),
    ] {
        let mut f = Fixture::new();
        let seen = lock(&f.shared.status).changes;
        let request = f.sent(DIRECT, restrict(true));
        assert!(!f.restricted(8), "nothing is saved on a request");
        f.settle(outcome);
        for seconds in [10, 600] {
            f.dispatch(seconds);
        }
        assert_eq!(f.state(request), state, "{outcome:?}");
        assert_eq!(f.restricted(8), kept, "{outcome:?}");
        assert_eq!(lock(&f.shared.status).changes > seen, kept, "{outcome:?}");
        assert_eq!(f.gateway.sent, ["restrict 8 true"], "{outcome:?}");
        // Refused: it did not happen. Anything but that: it may have.
        assert_eq!(f.may_share(DIRECT), outcome == ChatOutcome::Rejected, "{outcome:?}");
        assert!(f.may_share(GROUP), "groups are unchanged");
    }
}

#[test]
fn nothing_is_shared_from_the_moment_of_the_question_until_an_answer_settles_it() {
    let mut f = Fixture::new();
    assert!(f.may_share(DIRECT));
    let request = f.queue(DIRECT, restrict(true)).unwrap();
    assert!(!f.may_share(DIRECT), "queued");
    f.dispatch(0);
    assert_eq!(f.state(request), "sent");
    assert!(!f.may_share(DIRECT), "sent");
    // The connection closes with the answer not in: it may have happened, also for the next one.
    f.shared.finish_manage();
    assert_eq!(f.state(request), "unknown");
    // Nor does a restart of the app forget it.
    f.store = InboxStore::open(&f.root.join("db"), OWN).unwrap();
    assert!(!Shared::new(true).may_share(&f.store, OWN, "8"));
    let request = f.sent(DIRECT, restrict(true));
    f.settle(ChatOutcome::Rejected);
    assert_eq!(f.state(request), "failed");
    assert!(!f.may_share(DIRECT), "the first one is still in doubt");
    f.shared.finish_manage();
    // A refusal of a later try leaves the doubt, a confirmed unrestrict ends it.
    f.keep_restricted();
    assert!(f.listed().is_some());
    f.dispatch(0);
    f.settle(ChatOutcome::Confirmed);
    assert!(!f.restricted(8));
    assert!(f.may_share(DIRECT));

    // Unrestricting that gets no clear answer changes nothing either way.
    f.keep_restricted();
    let request = f.sent(DIRECT, restrict(false));
    f.settle(ChatOutcome::Unanswered);
    assert_eq!(f.state(request), "unknown");
    assert!(f.restricted(8));
    assert!(!f.may_share(DIRECT));
}

#[test]
fn a_request_that_never_left_holds_nothing_back() {
    let mut f = Fixture::new();
    f.gateway.refuse = true;
    let request = f.queue(DIRECT, restrict(true)).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.may_share(DIRECT));

    let mut f = Fixture::new();
    let request = f.queue(DIRECT, restrict(true)).unwrap();
    f.shared.finish_manage();
    assert_eq!(f.state(request), "failed");
    assert!(f.may_share(DIRECT));
}

#[test]
fn a_question_is_for_the_other_person_of_a_one_to_one_that_does_not_already_say_so() {
    let mut f = Fixture::with_sealed();
    assert_eq!(f.queue(GROUP, restrict(true)), None, "a group");
    assert_eq!(f.queue(SECRET, restrict(true)), None, "an encrypted group");
    assert_eq!(f.queue(DIRECT, restrict(false)), None, "not restricted");
    assert_eq!(f.shared.queue_unrestrict(8), None, "not on the list");
    for folder in [ThreadFolder::Requests, ThreadFolder::Spam, ThreadFolder::Hidden] {
        f.file(DIRECT, folder);
        assert_eq!(f.queue(DIRECT, restrict(true)), None, "{folder:?}");
    }
    f.file(DIRECT, ThreadFolder::Inbox);
    for (chat, wire) in [(DIRECT, "restrict 8 true"), (SEALED, "restrict 9 true")] {
        f.gateway.sent.clear();
        f.sent(chat, restrict(true));
        assert_eq!(f.gateway.sent, [wire]);
        f.settle(ChatOutcome::Confirmed);
        f.shared.finish_manage();
        assert_eq!(f.queue(chat, restrict(true)), None, "already restricted");
        f.gateway.sent.clear();
        f.sent(chat, restrict(false));
        f.settle(ChatOutcome::Confirmed);
        f.shared.finish_manage();
    }
    f.shared.set_sending_allowed(false);
    assert_eq!(f.queue(DIRECT, restrict(true)), None);
    f.keep_restricted();
    assert_eq!(f.listed(), None);
}

#[test]
fn a_block_wins_over_a_restriction() {
    let mut f = Fixture::new();
    f.keep_restricted();
    f.sent(DIRECT, block(true));
    f.observe(&[status(8, 1, true)]);
    f.store.set_blocked(OWN, &[("8".into(), true)]).unwrap();
    f.shared.finish_manage();
    assert_eq!(f.queue(DIRECT, restrict(true)), None);
    assert_eq!(f.queue(DIRECT, restrict(false)), None, "not offered while blocked");
    // Blocked between the question and the send.
    let mut f = Fixture::new();
    let request = f.queue(DIRECT, restrict(true)).unwrap();
    f.store.set_blocked(OWN, &[("8".into(), true)]).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn no_unread_request_goes_to_a_restricted_chat() {
    let mut f = Fixture::with_sealed();
    let late = f.queue(DIRECT, Action::MarkUnread).unwrap();
    f.keep_restricted();
    f.dispatch(0);
    assert_eq!(f.state(late), "failed", "restricted before it left");
    assert_eq!(f.queue(DIRECT, Action::MarkUnread), None);
    // Blocked as well: the block shows, and the restriction still stands behind it.
    f.store.set_blocked(OWN, &[("8".into(), true)]).unwrap();
    let both = f.queue(DIRECT, Action::MarkUnread);
    if let Some(request) = both {
        f.dispatch(0);
        assert_eq!(f.state(request), "failed");
    }
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn a_restriction_from_the_list_is_checked_again_before_leaving() {
    let mut f = Fixture::new();
    f.keep_restricted();
    let request = f.listed().unwrap();
    f.store.set_restricted(OWN, "8", false).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.gateway.sent.is_empty());
}
