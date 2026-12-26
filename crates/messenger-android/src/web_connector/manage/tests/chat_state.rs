//! Archive, unarchive, mark unread on the account and admins. Synthetic IDs only.

use super::*;
use messenger_core::sqlite::inbox::AdminUpdate;
use messenger_protocol::lightspeed::{Message, MessageSource};

fn archived(key: i64) -> Record {
    Record::ThreadArchived { thread_key: key }
}

fn inboxed(key: i64) -> Record {
    Record::ThreadMovedToInbox { thread_key: key, parent_thread_key: None }
}

fn deleted(key: i64) -> Record {
    Record::ThreadDeleted { thread_key: key }
}

fn role(thread: i64, contact: i64, admin: bool) -> Record {
    Record::Unhandled {
        name: "updateThreadParticipantAdminStatus".into(),
        args: vec![Value::I64(thread), Value::I64(contact), Value::Bool(admin)],
    }
}

impl Fixture {
    fn rank(&mut self, thread: i64, contact: i64, admin: bool) {
        let update = AdminUpdate::Set {
            thread_id: thread.to_string(),
            contact_id: contact.to_string(),
            admin,
        };
        self.store.apply_admins(OWN, &[update]).unwrap();
    }
}

#[test]
fn an_archive_is_sent_as_an_archive_once_and_never_as_a_delete() {
    for refused in [false, true] {
        let mut f = Fixture::new();
        f.gateway.refuse = refused;
        let request = f.queue(DIRECT, Action::Archive).unwrap();
        for seconds in [0, 1, 60, 600] {
            f.dispatch(seconds);
        }
        if refused {
            // Refused by the connection: it fails, and nothing else is tried in its place.
            assert_eq!(f.state(request), "failed");
            assert!(f.gateway.sent.is_empty());
        } else {
            assert_eq!(f.state(request), "unknown");
            assert_eq!(f.gateway.sent, ["archive 8"]);
        }
    }
}

#[test]
fn only_java_command_5_is_a_delete_and_19_is_an_archive() {
    for code in (-1_000..1_000).chain([i32::MIN, i32::MAX]) {
        match fixed_action(code) {
            Some(Action::Delete) => assert_eq!(code, 5),
            Some(Action::Archive) => assert_eq!(code, 19),
            Some(Action::Unarchive) => assert_eq!(code, 20),
            Some(Action::MarkUnread) => assert_eq!(code, 21),
            Some(Action::Approval { on }) => assert_eq!(code, if on { 24 } else { 25 }),
            Some(Action::ResetInvite) => assert_eq!(code, 31),
            Some(Action::Restrict { restrict, .. }) => assert_eq!(code, if restrict { 28 } else { 29 }),
            Some(_) => assert!(matches!(code, 4 | 8..=10)),
            None => assert!(!matches!(code, 4 | 5 | 8..=10 | 19..=21 | 24 | 25 | 28 | 29 | 31)),
        }
    }
}

#[test]
fn an_archive_is_done_only_when_the_chat_is_filed_as_archived_and_still_saved() {
    let mut f = Fixture::new();
    let request = f.sent(DIRECT, Action::Archive);
    // The task answered success: the same number deletes, so that says nothing.
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "sent");
    // A row the inbox does not show yet is not enough either.
    f.observe(&[archived(DIRECT)]);
    assert_eq!(f.state(request), "sent");
    f.file(DIRECT, ThreadFolder::Archived);
    f.observe(&[archived(GROUP)]);
    assert_eq!(f.state(request), "done");
    assert_eq!(f.gateway.sent, ["archive 8"]);

    // With no row at all the outcome cannot be told, and nothing is sent again.
    let mut f = Fixture::new();
    let request = f.sent(DIRECT, Action::Archive);
    f.settle(ChatOutcome::Confirmed);
    f.dispatch(30);
    assert_eq!(f.state(request), "unknown");
    f.dispatch(90);
    assert_eq!(f.gateway.sent, ["archive 8"]);
    assert_eq!(f.folder(DIRECT), ThreadFolder::Inbox, "nothing is moved on a request");

    for (outcome, state) in [(ChatOutcome::Rejected, "failed"), (ChatOutcome::Unanswered, "unknown")] {
        let mut f = Fixture::new();
        let request = f.sent(DIRECT, Action::Archive);
        f.settle(outcome);
        assert_eq!(f.state(request), state);
        assert_eq!(f.folder(DIRECT), ThreadFolder::Inbox);
    }
}

#[test]
fn a_chat_the_rows_say_was_removed_ends_gone_whatever_else_was_answered() {
    for action in [Action::Archive, Action::Unarchive] {
        let mut f = Fixture::new();
        if matches!(action, Action::Unarchive) {
            f.file(DIRECT, ThreadFolder::Archived);
        }
        let request = f.sent(DIRECT, action);
        f.observe(&[deleted(GROUP)]);
        assert_eq!(f.state(request), "sent");
        f.observe(&[deleted(DIRECT)]);
        assert_eq!(f.state(request), "gone");
        f.settle(ChatOutcome::Confirmed);
        assert_eq!(f.state(request), "gone");
    }
    // Removed and written again as archived in one answer is a move, not a removal.
    let mut f = Fixture::new();
    let request = f.sent(DIRECT, Action::Archive);
    f.file(DIRECT, ThreadFolder::Archived);
    f.observe(&[deleted(DIRECT), archived(DIRECT)]);
    assert_eq!(f.state(request), "done");
    // Removed after the archived row is a removal.
    let mut f = Fixture::new();
    let request = f.sent(DIRECT, Action::Archive);
    f.file(DIRECT, ThreadFolder::Archived);
    f.observe(&[archived(DIRECT), deleted(DIRECT)]);
    assert_eq!(f.state(request), "gone");
}

#[test]
fn archive_is_for_a_chat_in_chats_and_unarchive_for_an_archived_one() {
    let mut f = Fixture::with_sealed();
    assert_eq!(f.queue(DIRECT, Action::Unarchive), None);
    f.file(DIRECT, ThreadFolder::Archived);
    assert_eq!(f.queue(DIRECT, Action::Archive), None);
    let request = f.sent(DIRECT, Action::Unarchive);
    f.observe(&[inboxed(DIRECT)]);
    assert_eq!(f.state(request), "sent", "not yet saved");
    f.file(DIRECT, ThreadFolder::Inbox);
    f.observe(&[inboxed(DIRECT)]);
    assert_eq!(f.state(request), "done");
    assert_eq!(f.gateway.sent, ["unarchive 8"]);
}

#[test]
fn a_move_is_checked_again_as_saved_when_it_leaves_and_dropped_without_a_connection() {
    let mut f = Fixture::new();
    let request = f.queue(DIRECT, Action::Archive).unwrap();
    f.file(DIRECT, ThreadFolder::Requests);
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");

    let mut f = Fixture::new();
    let request = f.sent(DIRECT, Action::Archive);
    f.shared.finish_manage();
    assert_eq!(f.state(request), "unknown");
    let mut f = Fixture::new();
    let request = f.queue(DIRECT, Action::Archive).unwrap();
    f.shared.finish_manage();
    assert_eq!(f.state(request), "failed");
    f.dispatch(0);
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn a_new_message_does_not_bring_an_archived_chat_back() {
    let message = Record::Message(Message {
        source: MessageSource::Insert,
        thread_key: DIRECT,
        message_id: "m".into(),
        offline_threading_id: None,
        sender_id: Some(9),
        timestamp_ms: Some(1_700_000_000_000),
        text: Some("synthetic".into()),
        sticker_id: None,
        edit_count: None,
        is_admin_message: false,
        is_unsent: false,
        reply_to_message_id: None,
        hot_emoji_size: None,
        quote: None,
        forwarded: false,
        has_attachments: false,
        mentions: vec![],
    });
    assert_eq!(folder_change(&message), None);
    // Only the server's own word about the folder moves it.
    assert_eq!(folder_change(&inboxed(DIRECT)), Some((DIRECT, ThreadFolder::Inbox)));
}

#[test]
fn mark_unread_goes_once_with_the_last_activity() {
    let mut f = Fixture::with_sealed();
    // An encrypted chat's is told apart, group or one-to-one.
    for chat in [SECRET, SEALED] {
        f.gateway.sent.clear();
        let request = f.sent(chat, Action::MarkUnread);
        assert_eq!(f.gateway.sent, [format!("unread {chat} 10 sealed")]);
        f.settle(ChatOutcome::Confirmed);
        assert_eq!(f.state(request), "done");
    }
    f.gateway.sent.clear();
    assert!(f.store.set_unread_mark(OWN, "8", true).unwrap());
    let request = f.sent(DIRECT, Action::MarkUnread);
    assert_eq!(f.gateway.sent, ["unread 8 10"]);
    f.settle(ChatOutcome::Rejected);
    assert_eq!(f.state(request), "failed");
    assert!(f.store.unread_marks(OWN).unwrap().contains("8"), "the device mark stays");

    let request = f.sent(DIRECT, Action::MarkUnread);
    f.settle(ChatOutcome::Confirmed);
    assert_eq!(f.state(request), "done");
    f.dispatch(600);
    assert_eq!(f.gateway.sent.len(), 2);

    f.file(DIRECT, ThreadFolder::Spam);
    assert_eq!(f.queue(DIRECT, Action::MarkUnread), None);
}

#[test]
fn only_an_admin_changes_roles_of_someone_still_listed() {
    let make = |contact| Action::Admin { contact, admin: true };
    let strip = |contact| Action::Admin { contact, admin: false };
    let mut f = Fixture::new();
    assert_eq!(f.queue(GROUP, make(8)), None, "the account is no admin");
    f.rank(GROUP, 7, true);
    for (thread, action) in [
        (GROUP, make(7)),
        (GROUP, strip(7)),
        (GROUP, make(11)),
        (GROUP, strip(8)),
        (GROUP, make(0)),
        (DIRECT, make(8)),
        (SECRET, make(8)),
    ] {
        assert_eq!(f.queue(thread, action), None);
    }
    let request = f.sent(GROUP, make(8));
    assert_eq!(f.gateway.sent, ["admin 42 8 true"]);
    f.observe(&[role(GROUP, 9, true), role(GROUP, 8, false)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[role(GROUP, 8, true)]);
    assert_eq!(f.state(request), "done");

    f.rank(GROUP, 8, true);
    assert_eq!(f.queue(GROUP, make(8)), None, "already an admin");
    let request = f.sent(GROUP, strip(8));
    // A participant row without the role does not show that it was taken away.
    f.observe(&[Record::ParticipantAdded(ThreadParticipant {
        thread_key: GROUP,
        contact_id: 8,
        nickname: Some(String::new()),
        is_admin: false,
        read_watermark_ms: None, delivered_watermark_ms: None,
    })]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[role(GROUP, 8, false)]);
    assert_eq!(f.state(request), "done");
}

#[test]
fn a_role_change_is_refused_when_the_saved_list_changed_before_it_left() {
    type Change = fn(&mut Fixture);
    let changes: [(&str, Change); 4] = [
        ("the person left", |f| {
            f.store
                .apply_participants(OWN, &[ParticipantChange::Remove { thread_id: "42".into(), contact_id: "8".into() }])
                .unwrap();
        }),
        ("the list was cleared", |f| {
            f.store
                .apply_participants(OWN, &[ParticipantChange::Clear { thread_id: "42".into() }])
                .unwrap();
        }),
        ("the account is no longer an admin", |f| f.rank(GROUP, 7, false)),
        ("someone else did it first", |f| f.rank(GROUP, 8, true)),
    ];
    for (case, change) in changes {
        let mut f = Fixture::new();
        f.rank(GROUP, 7, true);
        let request = f.queue(GROUP, Action::Admin { contact: 8, admin: true }).unwrap();
        change(&mut f);
        f.dispatch(0);
        assert_eq!(f.state(request), "failed", "{case}");
        assert!(f.gateway.sent.is_empty(), "{case}");
    }
}

#[test]
fn role_rows_are_saved_in_order() {
    let mut f = Fixture::new();
    let records = [role(GROUP, 7, true), role(GROUP, 8, true), role(GROUP, 8, false), role(GROUP, 0, true)];
    assert!(apply_admins(&mut f.store, OWN, &records).unwrap() > 0);
    let info = f.store.chat_info(OWN, "42").unwrap().unwrap();
    assert!(info.admin);
    assert_eq!(info.members.iter().filter(|m| m.admin).count(), 1);
    apply_admins(&mut f.store, OWN, &[deleted(GROUP)]).unwrap();
    assert!(!f.store.chat_info(OWN, "42").unwrap().unwrap().admin);
    assert_eq!(apply_admins(&mut f.store, OWN, &[inboxed(GROUP)]), Ok(0));
}

fn approval(on: bool) -> Record {
    Record::Unhandled {
        name: "updateThreadApprovalMode".into(),
        args: vec![Value::I64(GROUP), Value::Bool(on)],
    }
}

impl Fixture {
    /// An admin of the group, whose approval setting the rows have said.
    fn approving(on: bool) -> Self {
        let mut f = Fixture::new();
        f.rank(GROUP, 7, true);
        apply_facts(&mut f.store, OWN, &[approval(on)]).unwrap();
        f
    }

    fn approval_saved(&self) -> Option<bool> {
        self.store.chat_info(OWN, "42").unwrap().unwrap().approval
    }
}

#[test]
fn only_an_admin_switches_approval_and_only_away_from_the_saved_setting() {
    let set = |on| Action::Approval { on };
    let mut f = Fixture::new();
    f.rank(GROUP, 7, true);
    assert_eq!(f.queue(GROUP, set(true)), None, "the setting was never heard");
    let mut f = Fixture::approving(false);
    f.rank(GROUP, 7, false);
    assert_eq!(f.queue(GROUP, set(true)), None, "not an admin");
    let mut f = Fixture::approving(false);
    assert_eq!(f.queue(GROUP, set(false)), None, "already off");
    assert_eq!(f.queue(DIRECT, set(true)), None);
    assert_eq!(f.queue(SECRET, set(true)), None);
    let request = f.sent(GROUP, set(true));
    for seconds in [1, 2] {
        f.dispatch(seconds);
    }
    assert_eq!(f.gateway.sent, ["approval 42 true"]);
    f.observe(&[approval(false)]);
    assert_eq!(f.state(request), "sent");
    f.observe(&[approval(true)]);
    assert_eq!(f.state(request), "done");

    // Changed by someone else before it left: nothing is sent.
    let mut f = Fixture::approving(true);
    let request = f.queue(GROUP, set(false)).unwrap();
    apply_facts(&mut f.store, OWN, &[approval(false)]).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn a_confirmed_approval_is_saved_and_a_refused_or_lost_one_is_not() {
    for (outcome, state, saved) in [
        (ChatOutcome::Confirmed, "done", true),
        (ChatOutcome::Rejected, "failed", false),
        (ChatOutcome::Unanswered, "unknown", false),
    ] {
        let mut f = Fixture::approving(false);
        let request = f.sent(GROUP, Action::Approval { on: true });
        f.settle(outcome);
        assert_eq!(f.state(request), state);
        assert_eq!(f.approval_saved(), Some(saved), "{state}");
    }
}

#[test]
fn chat_detail_rows_are_saved_and_go_with_the_chat() {
    let mut f = Fixture::new();
    let link = "https://example.org/j/x";
    let invite = Record::Unhandled {
        name: "updateThreadInviteLinksInfo".into(),
        args: vec![Value::I64(GROUP), Value::I64(1), Value::String(link.into())],
    };
    assert!(apply_facts(&mut f.store, OWN, &[invite]).unwrap() > 0);
    assert_eq!(f.store.chat_info(OWN, "42").unwrap().unwrap().invite, link);
    apply_facts(&mut f.store, OWN, &[deleted(GROUP)]).unwrap();
    assert_eq!(f.store.chat_info(OWN, "42").unwrap().unwrap().invite, "");
}

const LINK: &str = "https://example.org/j/x";
const NEW_LINK: &str = "https://example.org/j/y";

fn invite(link: &str) -> Record {
    Record::Unhandled {
        name: "updateThreadInviteLinksInfo".into(),
        args: vec![Value::I64(GROUP), Value::I64(1), Value::String(link.into())],
    }
}

impl Fixture {
    /// An admin of the group, whose invite link the rows have shown.
    fn linked() -> Self {
        let mut f = Fixture::new();
        f.rank(GROUP, 7, true);
        apply_facts(&mut f.store, OWN, &[invite(LINK)]).unwrap();
        f
    }

    fn link_saved(&self) -> String {
        self.store.chat_info(OWN, "42").unwrap().unwrap().invite
    }
}

#[test]
fn only_an_admin_resets_the_link_of_a_plain_group_that_has_one() {
    let mut f = Fixture::new();
    f.rank(GROUP, 7, true);
    assert_eq!(f.queue(GROUP, Action::ResetInvite), None, "no link was ever shown");
    let mut f = Fixture::linked();
    f.rank(GROUP, 7, false);
    assert_eq!(f.queue(GROUP, Action::ResetInvite), None, "not an admin");
    let f = Fixture::linked();
    assert_eq!(f.queue(DIRECT, Action::ResetInvite), None, "a one-to-one has no link");
    assert_eq!(f.queue(SECRET, Action::ResetInvite), None, "an encrypted group is not plain");
    assert_eq!(f.queue(999, Action::ResetInvite), None, "an unknown chat");
    f.store_left();
    assert_eq!(f.queue(GROUP, Action::ResetInvite), None, "no longer in the group");
}

impl Fixture {
    fn store_left(&self) {
        let mut store = InboxStore::open(&self.shared.inbox.get().unwrap().0, OWN).unwrap();
        let leave = ParticipantChange::Remove { thread_id: GROUP.to_string(), contact_id: OWN.into() };
        store.apply_participants(OWN, &[leave]).unwrap();
    }
}

#[test]
fn a_reset_needs_sending_and_a_live_session_both_when_queued_and_when_it_leaves() {
    let f = Fixture::linked();
    f.shared.set_sending_allowed(false);
    assert_eq!(f.queue(GROUP, Action::ResetInvite), None, "sending is off");
    f.shared.set_sending_allowed(true);
    lock(&f.shared.status).phase = Phase::Syncing;
    assert_eq!(f.queue(GROUP, Action::ResetInvite), None, "not live");
    lock(&f.shared.status).phase = Phase::Live;

    // Switched off after it was queued: nothing leaves.
    let mut f = Fixture::linked();
    let request = f.queue(GROUP, Action::ResetInvite).unwrap();
    f.shared.set_sending_allowed(false);
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.gateway.sent.is_empty());

    // The rank was lost, or the group turned out to be encrypted, before it left.
    let mut f = Fixture::linked();
    let request = f.queue(GROUP, Action::ResetInvite).unwrap();
    f.rank(GROUP, 7, false);
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.gateway.sent.is_empty());
    let mut f = Fixture::linked();
    let request = f.queue(GROUP, Action::ResetInvite).unwrap();
    f.gateway.encrypted.push(GROUP);
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn a_reset_leaves_once_and_never_again() {
    let mut f = Fixture::linked();
    let request = f.sent(GROUP, Action::ResetInvite);
    for seconds in [1, 2, 5] {
        f.dispatch(seconds);
    }
    assert_eq!(f.gateway.sent, ["reset-invite 42"]);
    assert_eq!(f.queue(GROUP, Action::ResetInvite), None, "one at a time");
    // No answer: it may have happened, and is not sent again.
    f.dispatch(600);
    assert_eq!(f.state(request), "unknown");
    f.dispatch(1_200);
    assert_eq!(f.gateway.sent, ["reset-invite 42"]);

    // The connection refusing it fails it, with nothing sent.
    let mut f = Fixture::linked();
    f.gateway.refuse = true;
    let request = f.queue(GROUP, Action::ResetInvite).unwrap();
    f.dispatch(0);
    assert_eq!(f.state(request), "failed");
    assert!(f.gateway.sent.is_empty());
}

#[test]
fn a_reset_ends_on_the_answer_and_keeps_the_link_until_the_rows_bring_a_new_one() {
    for (outcome, state) in [
        (ChatOutcome::Confirmed, "done"),
        (ChatOutcome::Rejected, "failed"),
        (ChatOutcome::Unanswered, "unknown"),
    ] {
        let mut f = Fixture::linked();
        let request = f.sent(GROUP, Action::ResetInvite);
        // Rows that say nothing about the link settle nothing.
        f.observe(&[approval(true), deleted(DIRECT)]);
        assert_eq!(f.state(request), "sent");
        f.settle(outcome);
        assert_eq!(f.state(request), state);
        assert_eq!(f.link_saved(), LINK, "{state}: no link is made up");
    }
    // An answer that says neither way waits for the rows.
    let mut f = Fixture::linked();
    let request = f.sent(GROUP, Action::ResetInvite);
    f.settle(ChatOutcome::Answered);
    assert_eq!(f.state(request), "sent");
    // The new link comes as the server's own row, and is saved as any other.
    apply_facts(&mut f.store, OWN, &[invite(NEW_LINK)]).unwrap();
    assert_eq!(f.link_saved(), NEW_LINK);
}
