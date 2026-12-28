//! Chat management on the running session: rename, nicknames, quick emoji, group photo,
//! theme, members, admins, leave, archive, unarchive, delete, mark unread on the account,
//! account-wide mute, pinned messages and new groups for unencrypted chats; rename, group photo, members and leave for encrypted groups; marking unread on the account, accepting a message
//! request, blocking or restricting a person and pinning a message for either kind.
//!
//! **Unverified on a live account.** Java queues one command here. The socket thread sends
//! it, except a change to who is in an encrypted group, which only the encrypted client
//! sends. Names and IDs stay out of the status JSON, logs and `Debug`.
//!
//! - Every command has a server effect. It needs "Allow sending" when it is
//!   queued and again before it leaves, and the saved inbox must still show a
//!   chat that allows it, saved as encrypted or not exactly as when it was queued.
//!   A chat held in requests, spam or a hidden folder allows only accept (requests
//!   and spam), delete and block or unblock.
//! - Archive is its own action all the way down to its own task type, and shares
//!   nothing with delete but the task's number inside the protocol crate. It is
//!   `done` only when the server's rows file the chat as archived and it is still
//!   saved; a successful task answer alone is not enough, and a chat the rows say
//!   was removed ends `gone`. Unarchive is the same toward the inbox.
//! - A change of the approval setting follows the rules of a change of admin, and only goes away
//!   from the setting saved now.
//! - A reset of the invite link is offered only to an admin of a plain group whose link is
//!   saved. It ends `done` on the server's successful answer; the new link is not in it and is
//!   never made up, so the details show whatever link the rows bring next.
//! - A change of admin is offered only to an admin, and is checked again, with
//!   the member list as saved now, before it leaves.
//! - One command is in flight at a time. It leaves at most once and is never
//!   retried. It ends `done`, `partial` (some of the people were not added),
//!   `failed`, `gone` (see archive below) or `unknown`; `unknown` means it may have happened.
//! - An encrypted chat's pin is not a task: it is one GraphQL change, asked on a thread of its
//!   own, and its answer alone says `done`, `failed` or, when none can be read, `unknown`.
//! - A change to who is in an encrypted group needs the encrypted client online and
//!   is dropped when that connection is lost.
//! - Nothing is changed locally on the strength of a request. The inbox moves
//!   when the server's own rows arrive, with four exceptions: a confirmed accept
//!   moves the chat to Chats unless a later folder row says otherwise, a
//!   confirmed pin or unpin is kept unless a later pin row says otherwise, a
//!   confirmed restrict or unrestrict is kept, since no row is known that says it,
//!   and an encrypted chat's confirmed quick emoji or theme shows until a row says otherwise.
//! - While a restriction is being asked for, and after one that got no clear
//!   answer, no read mark or typing signal goes to that person: it may have
//!   happened. See [`Shared::restriction_pending`].
//! - A plain chat's quick emoji or theme is `done` only when a thread row for the chat
//!   carries that value; a task answer alone is not enough. For an encrypted chat the
//!   server sends no such row. It only takes the task off the queue without a failure, and the
//!   change did take each time (seen live on December 24), so there that says `done`. A group photo row
//!   carries a link and no image ID, so it cannot be matched to the upload:
//!   it needs both a successful task answer and a new picture row for the chat.
//! - A group photo is uploaded off the socket thread first. The permission,
//!   route and sending checks run before the upload and again before the task.

use super::*;
use messenger_core::sqlite::inbox::{
    AdminUpdate, ChatInfo, FactUpdate, InboxReader, MAX_MUTE_UPDATES, PinUpdate, ThreadFolder, ThreadPeer,
    is_sealed_pin_id,
};
use messenger_e2ee::group::{GroupChange, GroupChanged};
use messenger_protocol::{
    connector::{ChatOutcome, replaced_thread},
    lightspeed::{AdminChange, ChatFact, admin_changes, admin_status, chat_facts},
    gateway::manage::{MIN_GROUP_OTHERS, valid_group_name, valid_members, valid_mute, valid_nickname},
    web_session::{message_pin, upload::valid_file},
};
use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// Messenger's default blue theme, as two public community sources list it. Unverified live.
const DEFAULT_THEME: (i64, i32) = (196_241_301_102_133, 0xFF00_84FF_u32 as i32);
/// The one picture a group photo upload carries. Java always makes a JPEG.
const PHOTO_NAME: &str = "group-photo.jpg";
const PHOTO_MIME: &str = "image/jpeg";
/// Longer than the upload request's own timeout.
const UPLOAD_WAIT: Duration = Duration::from_secs(45);

const MAX_WAIT: Duration = Duration::from_secs(45);
/// How long to wait for the server's row after an answer that says neither
/// success nor failure.
const ANSWERED_WAIT: Duration = Duration::from_secs(10);
/// Member sets whose group may already exist. When full, no more groups are
/// requested in this session.
const MAX_UNRESOLVED: usize = 64;
/// The longest message ID a pin request names.
const MAX_MESSAGE_ID: usize = 512;

#[derive(Clone)]
pub(crate) enum Action {
    Rename(Zeroizing<String>),
    /// What one person is called in this chat; empty clears it.
    Nickname {
        contact: i64,
        name: Zeroizing<String>,
    },
    /// The emoji everyone in the chat sends with one tap.
    QuickEmoji(String),
    /// A theme this account has received, or the default.
    Theme(i64),
    /// A group's photo. The bytes are held by the command, not here.
    Photo,
    Add(Vec<i64>),
    Remove(i64),
    Leave,
    /// Delete the account's copy of the chat.
    Delete,
    /// Into the account's archived folder.
    Archive,
    /// Back from the archived folder.
    Unarchive,
    /// Unread on the account, not only on this device.
    MarkUnread,
    /// Make a member an admin, or take that away.
    Admin {
        contact: i64,
        admin: bool,
    },
    /// Whether an admin must approve new members.
    Approval {
        on: bool,
    },
    /// Replace the group's invite link. The new link is not asked for or made up here: it comes
    /// back in the thread rows, like any other change of the link.
    ResetInvite,
    /// -1 until turned off, 0 off, else a Unix time in ms.
    Mute(i64),
    /// Send this person's card into a plain chat.
    ShareContact {
        contact: i64,
    },
    Accept,
    /// Pin or unpin one message for everyone in the chat.
    Pin {
        message: String,
        pinned: bool,
    },
    /// `contact` is the other person of the chat, filled in when queued.
    Block {
        block: bool,
        contact: i64,
    },
    /// As `Block`: `contact` is filled in when queued.
    Restrict {
        restrict: bool,
        contact: i64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Queued,
    /// The photo is uploading; no task has left.
    Uploading(Instant),
    Sent(Instant),
    Done,
    /// Some of the people were added and some were not.
    Partial,
    Failed,
    Unknown,
    /// The rows say the chat was removed while it was being archived or brought back.
    Gone,
}

impl Stage {
    fn active(self) -> bool {
        matches!(self, Self::Queued | Self::Uploading(_) | Self::Sent(_))
    }

    fn name(self) -> &'static str {
        match self {
            // Java waits on both.
            Self::Queued | Self::Uploading(_) => "queued",
            Self::Sent(_) => "sent",
            Self::Done => "done",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
            Self::Gone => "gone",
        }
    }
}

#[derive(Clone)]
enum Target {
    Chat {
        key: i64,
        action: Action,
    },
    /// The other members, sorted.
    Group(Vec<i64>),
    /// Unblock a person from the list of blocked people, who may have no saved chat.
    Unblock(i64),
    /// Block a person who is known here, such as from a group, and may have no saved chat.
    Block(i64),
    /// The same as [`Self::Unblock`] from the list of restricted people.
    Unrestrict(i64),
}

/// Hand over a restriction, saved as in doubt before it leaves, so a crash or a lost answer never
/// lets a read mark through. `doubted` says that this request alone put the doubt there.
fn restrict_person(
    gateway: &mut impl ManageGateway,
    store: &InboxStore,
    account: &str,
    contact: i64,
    restrict: bool,
    doubted: &mut bool,
) -> Option<i64> {
    if !restrict {
        return gateway.restrict(contact, false);
    }
    let person = contact.to_string();
    let _writer = inbox_write_lock();
    *doubted = store.doubt_restriction(account, &person).ok()?;
    let task = gateway.restrict(contact, true);
    if task.is_none() && *doubted {
        let _ = store.settle_restriction_doubt(account, &person);
    }
    task
}

/// The person a command asks to restrict (true) or unrestrict.
fn restriction(target: &Target) -> Option<(i64, bool)> {
    match target {
        Target::Chat { action: Action::Restrict { restrict, contact }, .. } => Some((*contact, *restrict)),
        Target::Unrestrict(contact) => Some((*contact, false)),
        _ => None,
    }
}

/// One encrypted chat's pin or unpin that passed every check and has not been asked for yet.
struct SealedPin {
    key: i64,
    message: String,
    pinned: bool,
}

struct Command {
    id: u64,
    target: Target,
    /// The saved chat was encrypted when this was queued.
    sealed: bool,
    stage: Stage,
    task: Option<i64>,
    /// The new group's temporary key.
    temporary: Option<i64>,
    /// The new group's real key, once the server names it.
    created: Option<i64>,
    /// People still to appear in the group before an add counts as done.
    awaiting: Vec<i64>,
    /// The folder the newest row named for the chat since an accept, archive or unarchive left.
    filed: Option<ThreadFolder>,
    /// The newest word since an archive or unarchive left is that the chat was removed.
    removed: bool,
    /// The photo bytes until the upload takes them.
    photo: Option<Zeroizing<Vec<u8>>>,
    upload: Option<Receiver<Option<i64>>>,
    /// A picture row for the chat arrived since the photo task left.
    pictured: bool,
    /// The server answered that the photo task succeeded.
    accepted: bool,
    /// Whether the newest pin row since a pin task left lists the message.
    listed: Option<bool>,
    /// This request alone put the restriction in doubt.
    doubted: bool,
    /// An encrypted chat's pin on its way to the thread that asks for it.
    ask: Option<SealedPin>,
}

#[derive(Default)]
pub(crate) struct Requests {
    command: Option<Command>,
    unresolved: HashSet<Vec<i64>>,
}

impl Requests {
    fn busy(&self) -> bool {
        self.command.as_ref().is_some_and(|c| c.stage.active())
    }

    /// The change to an encrypted group that has not left yet.
    fn waiting_group_change(&mut self) -> Option<&mut Command> {
        self.command.as_mut().filter(|c| {
            c.stage == Stage::Queued
                && c.sealed
                && matches!(&c.target, Target::Chat { action, .. } if membership(action))
        })
    }
}

/// Who is in the chat. In an encrypted group the encrypted client changes this.
fn membership(action: &Action) -> bool {
    matches!(action, Action::Add(_) | Action::Remove(_) | Action::Leave)
}

trait ManageGateway {
    fn rename(&mut self, key: i64, name: &str, sealed: bool) -> Option<i64>;
    fn nickname(&mut self, key: i64, contact: i64, name: &str, sealed: bool) -> Option<i64>;
    fn quick_emoji(&mut self, key: i64, emoji: &str, sealed: bool) -> Option<i64>;
    fn theme(&mut self, key: i64, theme: i64, sealed: bool) -> Option<i64>;
    fn photo(&mut self, key: i64, image: i64, sealed: bool) -> Option<i64>;
    fn add(&mut self, key: i64, ids: &[i64]) -> Option<i64>;
    fn remove(&mut self, key: i64, contact: i64) -> Option<i64>;
    fn delete(&mut self, key: i64) -> Option<i64>;
    fn archive(&mut self, key: i64, sealed: bool) -> Option<i64>;
    fn unarchive(&mut self, key: i64, sealed: bool) -> Option<i64>;
    fn share_contact(&mut self, key: i64, contact: i64) -> Option<i64>;
    fn mark_unread(&mut self, key: i64, last_activity_ms: i64, sealed: bool) -> Option<i64>;
    fn set_admin(&mut self, key: i64, contact: i64, admin: bool) -> Option<i64>;
    fn set_approval(&mut self, key: i64, on: bool) -> Option<i64>;
    fn reset_invite(&mut self, key: i64) -> Option<i64>;
    fn mute(&mut self, key: i64, expire: i64) -> Option<i64>;
    /// The task ID and the temporary thread key.
    fn create(&mut self, ids: &[i64]) -> Option<(i64, i64)>;
    fn accept(&mut self, key: i64, encrypted: bool) -> Option<i64>;
    fn block(&mut self, contact: i64, block: bool) -> Option<i64>;
    fn restrict(&mut self, contact: i64, restrict: bool) -> Option<i64>;
    fn pin(&mut self, key: i64, message: &str, pinned: bool) -> Option<i64>;
}

impl ManageGateway for Connector {
    fn rename(&mut self, key: i64, name: &str, sealed: bool) -> Option<i64> {
        self.rename_thread(key, name, sealed).ok()
    }
    fn nickname(&mut self, key: i64, contact: i64, name: &str, sealed: bool) -> Option<i64> {
        self.set_nickname(key, contact, name, sealed).ok()
    }
    fn quick_emoji(&mut self, key: i64, emoji: &str, sealed: bool) -> Option<i64> {
        self.set_quick_emoji(key, emoji, sealed).ok()
    }
    fn theme(&mut self, key: i64, theme: i64, sealed: bool) -> Option<i64> {
        self.set_thread_theme(key, theme, sealed).ok()
    }
    fn photo(&mut self, key: i64, image: i64, sealed: bool) -> Option<i64> {
        self.set_thread_image(key, image, sealed).ok()
    }
    fn add(&mut self, key: i64, ids: &[i64]) -> Option<i64> {
        self.add_participants(key, ids).ok()
    }
    fn remove(&mut self, key: i64, contact: i64) -> Option<i64> {
        self.remove_participant(key, contact).ok()
    }
    fn delete(&mut self, key: i64) -> Option<i64> {
        self.delete_thread(key).ok()
    }
    fn archive(&mut self, key: i64, sealed: bool) -> Option<i64> {
        self.archive_thread(key, sealed).ok()
    }
    fn unarchive(&mut self, key: i64, sealed: bool) -> Option<i64> {
        self.unarchive_thread(key, sealed).ok()
    }
    fn share_contact(&mut self, key: i64, contact: i64) -> Option<i64> {
        self.share_contact(key, contact).ok()
    }
    fn mark_unread(&mut self, key: i64, last_activity_ms: i64, sealed: bool) -> Option<i64> {
        self.mark_thread_unread(key, last_activity_ms, sealed).ok()
    }
    fn set_admin(&mut self, key: i64, contact: i64, admin: bool) -> Option<i64> {
        self.set_thread_admin(key, contact, admin).ok()
    }
    fn set_approval(&mut self, key: i64, on: bool) -> Option<i64> {
        self.set_thread_approval(key, on).ok()
    }
    fn reset_invite(&mut self, key: i64) -> Option<i64> {
        self.reset_thread_invite_link(key).ok()
    }
    fn mute(&mut self, key: i64, expire: i64) -> Option<i64> {
        self.mute_thread(key, expire).ok()
    }
    fn create(&mut self, ids: &[i64]) -> Option<(i64, i64)> {
        self.create_group(ids).ok()
    }
    fn accept(&mut self, key: i64, encrypted: bool) -> Option<i64> {
        self.accept_request(key, encrypted).ok()
    }
    fn block(&mut self, contact: i64, block: bool) -> Option<i64> {
        self.set_user_block(contact, block).ok()
    }
    fn restrict(&mut self, contact: i64, restrict: bool) -> Option<i64> {
        self.set_user_restriction(contact, restrict).ok()
    }
    fn pin(&mut self, key: i64, message: &str, pinned: bool) -> Option<i64> {
        self.pin_message(key, message, pinned).ok()
    }
}

/// Whether the saved chat allows this action. A held chat (requests, spam or
/// hidden) allows only accept (requests and spam), delete, block or unblock and unrestrict.
/// Accept, block, restrict and mark unread also apply to an encrypted chat, and an encrypted group the
/// account is in also allows [`sealed_permitted`], and an encrypted chat the [`SEALED_SETTINGS`].
/// A pin is the one change to a message that either kind offers.
/// Deleting does not require membership, so a group can be deleted after it
/// was left.
fn permitted(info: &ChatInfo, account: &str, action: &Action) -> bool {
    // These two name the person. Everything else names the chat, whose number is not known yet.
    if !info.described && !matches!(action, Action::Block { .. } | Action::Restrict { .. }) {
        return false;
    }
    match action {
        Action::Accept => {
            return matches!(info.folder, ThreadFolder::Requests | ThreadFolder::Spam)
                && matches!(
                    (info.encrypted, info.kind),
                    (false, 1 | 2) | (true, 15 | 16)
                );
        }
        // As in a plain chat: open, not blocked, and the account in it.
        Action::Pin { .. } if info.encrypted => {
            return matches!(info.kind, 15 | 16) && settings_permitted(info, account, action);
        }
        // Only a one-to-one chat has a peer.
        Action::Block { contact, .. } => {
            return info.peer.as_deref().and_then(plain::key) == Some(*contact)
                && contact.to_string() != account;
        }
        // Where a person is blocked as well, the block is what counts. Nobody is newly restricted
        // from a held chat.
        Action::Restrict { restrict, contact } => {
            return info.peer.as_deref().and_then(plain::key) == Some(*contact)
                && contact.to_string() != account
                && !info.blocked
                && info.restricted != *restrict
                && (!*restrict || info.folder.reachable());
        }
        // Nobody else sees it, so also toward a blocked person. A restricted person's chat gets no
        // read or unread request at all; see also the check as it leaves.
        Action::MarkUnread => {
            return matches!((info.encrypted, info.kind), (false, 1 | 2) | (true, 15 | 16))
                && info.folder.reachable()
                && !info.restricted
                && (info.member || (matches!(info.kind, 1 | 15) && !info.listed));
        }
        _ => {}
    }
    if info.encrypted {
        return match offered_code(action) {
            // Its settings, as a plain chat's and over the same tasks.
            Some(code) => {
                matches!(info.kind, 15 | 16) && SEALED_SETTINGS.contains(&code) && settings_permitted(info, account, action)
            }
            None => info.kind == 16 && sealed_permitted(info, account, action),
        };
    }
    matches!(info.kind, 1 | 2) && settings_permitted(info, account, action)
}

/// What an encrypted chat offers of a plain chat's settings, by the command numbers of
/// `ChatManageFlow`: nickname, quick emoji, theme, archive and unarchive. **The one place to
/// turn one of them off** after a live check: the screens are told this list with each chat.
/// Delete is not among them and must not be.
pub(super) const SEALED_SETTINGS: &[i32] = &[13, 14, 16, 19, 20];

/// The [`SEALED_SETTINGS`] this chat has.
pub(super) fn sealed_settings(info: &ChatInfo) -> &'static [i32] {
    if info.described { SEALED_SETTINGS } else { &[] }
}

/// The number of a setting [`SEALED_SETTINGS`] can name.
fn offered_code(action: &Action) -> Option<i32> {
    Some(match action {
        Action::Nickname { .. } => 13,
        Action::QuickEmoji(_) => 14,
        Action::Theme(_) => 16,
        Action::Archive => 19,
        Action::Unarchive => 20,
        _ => return None,
    })
}

/// Everything but accept and block, for a plain chat, and the settings above for an encrypted one.
fn settings_permitted(info: &ChatInfo, account: &str, action: &Action) -> bool {
    if !info.folder.reachable() && !matches!(action, Action::Delete) {
        return false;
    }
    let group = matches!(info.kind, 2 | 16);
    let own_group = group && info.member;
    // A one-to-one chat may be saved before its participant rows.
    let inside = info.member || (!group && !info.listed);
    let other = |id: i64| id.to_string() != account;
    match action {
        Action::Rename(_) | Action::Leave => own_group,
        Action::Add(ids) => own_group && ids.iter().all(|id| other(*id)),
        Action::Remove(id) => {
            own_group
                && other(*id)
                && info
                    .members
                    .iter()
                    .any(|member| member.contact_id == id.to_string())
        }
        // Anyone in the chat, the account included.
        Action::Nickname { contact, .. } => {
            inside
                && (!other(*contact)
                    || info.peer.as_deref().and_then(plain::key) == Some(*contact)
                    || info.members.iter().any(|member| member.contact_id == contact.to_string()))
        }
        // A change everyone sees, so not toward a blocked person.
        Action::QuickEmoji(_) | Action::Theme(_) | Action::Pin { .. } => inside && !info.blocked,
        Action::Photo => own_group,
        Action::Delete => true,
        Action::Archive => info.folder == ThreadFolder::Inbox,
        Action::Unarchive => info.folder == ThreadFolder::Archived,
        // Only an admin, only of someone still listed, and only a change from what is saved now.
        Action::Admin { contact, admin } => {
            own_group
                && info.admin
                && other(*contact)
                && info
                    .members
                    .iter()
                    .any(|member| member.contact_id == contact.to_string() && member.admin != *admin)
        }
        // As a change of admin, and only away from what is saved now.
        Action::Approval { on } => own_group && info.admin && info.approval == Some(!*on),
        // Only an admin, and only of a link the rows have shown: there is nothing to reset
        // otherwise, and this never makes a first link.
        Action::ResetInvite => own_group && info.admin && !info.invite.is_empty(),
        Action::Mute(_) => inside,
        // A change everyone sees. There is no encrypted form of the card.
        Action::ShareContact { contact } => inside && !info.blocked && other(*contact),
        // Decided above.
        Action::Accept | Action::Block { .. } | Action::Restrict { .. } | Action::MarkUnread => false,
    }
}

/// The name, photo and members of an encrypted group the account is in.
fn sealed_permitted(info: &ChatInfo, account: &str, action: &Action) -> bool {
    let other = |id: i64| id.to_string() != account;
    info.member
        && info.folder.reachable()
        && !info.blocked
        && match action {
            Action::Rename(_) | Action::Photo | Action::Leave => true,
            Action::Add(ids) => ids.iter().all(|id| other(*id)),
            Action::Remove(id) => {
                other(*id) && info.members.iter().any(|m| m.contact_id == id.to_string())
            }
            _ => false,
        }
}

/// The route of an encrypted group that may be changed, as saved now.
fn open_sealed_group(store: &InboxStore, account: &str, thread: &str) -> bool {
    store.thread_route(account, thread).is_ok_and(|route| {
        route.peer == ThreadPeer::Group && route.held.is_none() && !route.blocked
    })
}

/// The commands of `ChatManageFlow` that take nothing but the chat, by its numbers. Delete is 5
/// and archive 19; no other number gives either.
fn fixed_action(code: i32) -> Option<Action> {
    Some(match code {
        4 => Action::Leave,
        5 => Action::Delete,
        8 => Action::Accept,
        // The person is filled in when queued.
        9 => Action::Block { block: true, contact: 0 },
        10 => Action::Block { block: false, contact: 0 },
        28 => Action::Restrict { restrict: true, contact: 0 },
        29 => Action::Restrict { restrict: false, contact: 0 },
        19 => Action::Archive,
        24 => Action::Approval { on: true },
        25 => Action::Approval { on: false },
        31 => Action::ResetInvite,
        20 => Action::Unarchive,
        21 => Action::MarkUnread,
        _ => return None,
    })
}

fn valid_input(action: &Action) -> bool {
    match action {
        Action::Rename(name) => valid_group_name(name),
        Action::Nickname { contact, name } => *contact > 0 && valid_nickname(name),
        Action::Add(ids) => valid_members(ids, 1),
        Action::QuickEmoji(emoji) => messenger_core::sqlite::inbox::valid_quick_emoji(emoji),
        Action::Theme(id) => *id > 0,
        Action::Photo => true,
        Action::Remove(id) => *id > 0,
        Action::Admin { contact, .. } | Action::ShareContact { contact } => *contact > 0,
        Action::Mute(expire) => valid_mute(*expire),
        Action::Pin { message, .. } => {
            !message.is_empty()
                && message.len() <= MAX_MESSAGE_ID
                && !message.chars().any(char::is_control)
        }
        Action::Leave
        | Action::Delete
        | Action::Archive
        | Action::Unarchive
        | Action::MarkUnread
        | Action::Approval { .. }
        | Action::ResetInvite
        | Action::Accept
        | Action::Block { .. }
        | Action::Restrict { .. } => true,
    }
}

/// Server rows that show a sent command took effect. Returns true when they do.
fn confirmed_by(command: &mut Command, account: i64, records: &[Record]) -> bool {
    if matches!(command.target, Target::Unrestrict(_)) {
        return false;
    }
    if let Target::Block(contact) | Target::Unblock(contact) = command.target {
        let block = matches!(command.target, Target::Block(_));
        return records.iter().any(|r| {
            matches!(r, Record::UserBlockStatus(row)
                if row.success && row.contact_id == contact && row.action == i64::from(block))
        });
    }
    let Target::Chat { key, action } = &command.target else {
        let Some(temporary) = command.temporary else {
            return false;
        };
        let real = replaced_thread(records, temporary).or_else(|| {
            records
                .iter()
                .any(|r| matches!(r, Record::Thread(t) if t.thread_key == temporary))
                .then_some(temporary)
        });
        command.created = command.created.or(real);
        return command.created.is_some();
    };
    let key = *key;
    let removed = |contact: i64| {
        records.iter().any(|r| {
            matches!(r, Record::ParticipantRemoved { thread_key, contact_id }
                if *thread_key == key && *contact_id == contact)
        })
    };
    match action {
        Action::Rename(name) => records.iter().any(|r| match r {
            Record::ThreadUpdate(ThreadUpdate::Name {
                thread_key,
                name: Some(saved),
            }) => *thread_key == key && saved.as_str() == name.as_str(),
            Record::Thread(t) => t.thread_key == key && t.name.as_deref() == Some(name.as_str()),
            _ => false,
        }),
        // A full participant row carries the name, empty once cleared.
        Action::Nickname { contact, name } => records.iter().any(|r| match r {
            Record::ParticipantAdded(added) => {
                added.thread_key == key && added.contact_id == *contact
                    && added.nickname.as_deref() == Some(name.as_str())
            }
            Record::ThreadUpdate(ThreadUpdate::Nickname { thread_key, contact_id, name: saved }) => {
                *thread_key == key && contact_id == contact && saved.as_str() == name.as_str()
            }
            _ => false,
        }),
        Action::QuickEmoji(emoji) => records.iter().any(|r| match r {
            Record::Thread(t) => t.thread_key == key && matches!(&t.custom_emoji, Some(Some(set)) if set == emoji),
            Record::ThreadUpdate(ThreadUpdate::Emoji { thread_key, emoji: set }) => {
                *thread_key == key && set.as_str() == emoji.as_str()
            }
            _ => false,
        }),
        Action::Theme(theme) => records.iter().any(|r| match r {
            Record::Thread(t) => t.thread_key == key && t.theme_id == Some(*theme),
            Record::ThreadUpdate(ThreadUpdate::Theme { thread_key, theme_id, .. }) => {
                *thread_key == key && theme_id == theme
            }
            _ => false,
        }),
        Action::Photo => {
            command.pictured |= records.iter().any(|r| {
                let link = match r {
                    Record::ThreadUpdate(ThreadUpdate::Image {
                        thread_key,
                        url,
                        fallback,
                    }) if *thread_key == key => url.as_ref().or(fallback.as_ref()),
                    Record::Thread(t) if t.thread_key == key => t.picture_url.as_ref(),
                    _ => None,
                };
                link.is_some_and(|link| !link.is_empty())
            });
            command.accepted && command.pictured
        }
        Action::Add(_) => {
            for record in records {
                if let Record::ParticipantAdded(added) = record
                    && added.thread_key == key
                {
                    command.awaiting.retain(|id| *id != added.contact_id);
                }
            }
            command.awaiting.is_empty()
        }
        Action::Remove(contact) => removed(*contact),
        Action::Leave => removed(account),
        Action::Delete => records
            .iter()
            .any(|r| matches!(r, Record::ThreadDeleted { thread_key } if *thread_key == key)),
        // In order: the last word on where the chat is, or that it is gone.
        Action::Archive | Action::Unarchive => {
            for record in records {
                match record {
                    Record::ThreadDeleted { thread_key } if *thread_key == key => {
                        command.removed = true;
                        command.filed = None;
                    }
                    Record::Thread(t) if t.thread_key == key => command.removed = false,
                    Record::ThreadVerified(t) if t.thread_key == key => command.removed = false,
                    _ => {}
                }
                if let Some((thread, folder)) = folder_change(record)
                    && thread == key
                {
                    command.filed = Some(folder);
                    command.removed = false;
                }
            }
            let wanted = if matches!(action, Action::Archive) {
                ThreadFolder::Archived
            } else {
                ThreadFolder::Inbox
            };
            command.filed == Some(wanted)
        }
        // Only the rows that name a role. Losing one is not read off a participant row,
        // whose column can be absent.
        Action::Admin { contact, admin } => records.iter().any(|r| {
            admin_status(r) == Some((key, *contact, *admin))
                || *admin
                    && matches!(r, Record::ParticipantAdded(added)
                        if added.thread_key == key && added.contact_id == *contact && added.is_admin)
        }),
        // The last word of this page on the setting.
        Action::Approval { on } => {
            chat_facts(records)
                .into_iter()
                .filter_map(|fact| match fact {
                    ChatFact::Approval { thread_key, on } if thread_key == key => Some(on),
                    _ => None,
                })
                .next_back()
                == Some(*on)
        }
        // No row is known to say these. The task answer settles them. After a reset the new link
        // arrives in the thread rows and is saved like any other; it is never made up here.
        Action::MarkUnread
        | Action::ShareContact { .. }
        | Action::Restrict { .. }
        | Action::ResetInvite => false,
        Action::Mute(expire) => records.iter().any(|r| {
            let saved = match r {
                Record::ThreadMute(mute) if mute.thread_key == key => Some(mute.expire_time_ms),
                Record::Thread(t) if t.thread_key == key => t.mute_expire_time_ms,
                _ => None,
            };
            saved.is_some_and(|saved| saved.max(-1) == *expire)
        }),
        Action::Accept => {
            for (_, folder) in records
                .iter()
                .filter_map(folder_change)
                .filter(|(thread, _)| *thread == key)
            {
                command.filed = Some(folder);
            }
            command.filed == Some(ThreadFolder::Inbox)
        }
        Action::Block { block, contact } => records.iter().any(|r| {
            matches!(r, Record::UserBlockStatus(row)
                if row.success && row.contact_id == *contact && row.action == i64::from(*block))
        }),
        // The rows in order: a clear is normally followed by the current pins.
        Action::Pin { message, pinned } => {
            for record in records {
                match record {
                    // A plain chat's list being cleared says nothing about an encrypted pin.
                    Record::PinsCleared { thread_key } if *thread_key == key && !is_sealed_pin_id(message) => {
                        command.listed = Some(false);
                    }
                    Record::SealedPin(row) if row.thread_key == key && row.message_id == *message => {
                        command.listed = Some(row.pinned);
                    }
                    Record::MessagePinned(row)
                        if row.thread_key == key && row.message_id == *message =>
                    {
                        command.listed = Some(true);
                    }
                    _ => {}
                }
            }
            command.listed == Some(*pinned)
        }
    }
}

/// Store the account-wide mutes the server reported, in record order.
pub(super) fn apply_mutes(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let mut updates: Vec<(String, i64)> = Vec::new();
    for record in records {
        match record {
            Record::Thread(t) if t.thread_key > 0 => {
                if let Some(until) = t.mute_expire_time_ms {
                    updates.push((t.thread_key.to_string(), until));
                }
            }
            Record::ThreadMute(mute) => {
                updates.push((mute.thread_key.to_string(), mute.expire_time_ms));
            }
            Record::ThreadDeleted { thread_key } => {
                let gone = thread_key.to_string();
                updates.retain(|(thread, _)| *thread != gone);
            }
            _ => {}
        }
    }
    if updates.is_empty() {
        return Ok(0);
    }
    let _writer = inbox_write_lock();
    let mut changed = 0;
    for chunk in updates.chunks(MAX_MUTE_UPDATES) {
        changed += store
            .apply_mutes(account, chunk)
            .map_err(|e| ("mutes", e.code()))?;
    }
    Ok(changed)
}

/// Keep a page's pin rows, in record order and in one transaction, so that a
/// clear and the pins that follow it are never seen apart.
pub(super) fn apply_pins(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let updates: Vec<PinUpdate> = records
        .iter()
        .filter_map(|record| match record {
            Record::MessagePinned(pin) => Some(PinUpdate::Set {
                thread_id: pin.thread_key.to_string(),
                message_id: pin.message_id.clone(),
                pinned_at: pin.pinned_at,
            }),
            Record::PinsCleared { thread_key } => Some(PinUpdate::Clear {
                thread_id: thread_key.to_string(),
            }),
            Record::SealedPin(pin) => Some(pin_update(
                pin.thread_key,
                pin.message_id.clone(),
                pin.pinned,
                pin.pinned_at,
            )),
            _ => None,
        })
        .collect();
    if updates.is_empty() {
        return Ok(0);
    }
    let _writer = inbox_write_lock();
    store
        .store_pins(account, &updates)
        .map_err(|e| ("pins", e.code()))
}

fn pin_update(key: i64, message_id: String, pinned: bool, pinned_at: i64) -> PinUpdate {
    let thread_id = key.to_string();
    if pinned {
        PinUpdate::Set { thread_id, message_id, pinned_at }
    } else {
        PinUpdate::Remove { thread_id, message_id }
    }
}

/// This device's time, which only orders a pin whose server time is not known.
fn pinned_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|since| i64::try_from(since.as_millis()).ok())
        .unwrap_or(0)
}

/// Whether an encrypted chat would take a pin or unpin of this saved message now, which is when
/// its menu offers one. Sending being on is the caller's to check, as for a plain chat.
#[cfg_attr(not(any(target_os = "android", feature = "host-jni", test)), allow(dead_code))]
pub(crate) fn sealed_pin_offered(path: &std::path::Path, account: &str, thread: &str, message: &str) -> bool {
    let action = Action::Pin { message: message.to_owned(), pinned: true };
    is_sealed_pin_id(message)
        && saved_chat(path, account, thread)
            .is_some_and(|info| info.encrypted && permitted(&info, account, &action))
        && {
            let _writer = inbox_write_lock();
            InboxReader::default()
                .pin_state(path, account, thread, message)
                .is_ok_and(|(pinnable, listed)| pinnable || listed)
        }
}

/// Keep a page's admin rows, in record order and in one transaction.
pub(super) fn apply_admins(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let updates: Vec<AdminUpdate> = admin_changes(records)
        .into_iter()
        .map(|change| match change {
            AdminChange::Set { thread_key, contact_id, admin } => AdminUpdate::Set {
                thread_id: thread_key.to_string(),
                contact_id: contact_id.to_string(),
                admin,
            },
            AdminChange::Clear { thread_key } => AdminUpdate::Clear {
                thread_id: thread_key.to_string(),
            },
        })
        .collect();
    if updates.is_empty() {
        return Ok(0);
    }
    let _writer = inbox_write_lock();
    store
        .apply_admins(account, &updates)
        .map_err(|e| ("admins", e.code()))
}

/// Keep a page's invite link, approval setting and timer rows, in record order and in one
/// transaction.
pub(super) fn apply_facts(
    store: &mut InboxStore,
    account: &str,
    records: &[Record],
) -> Result<usize, (&'static str, &'static str)> {
    let updates: Vec<FactUpdate> = chat_facts(records)
        .into_iter()
        .map(|fact| match fact {
            ChatFact::Invite { thread_key, link } => {
                FactUpdate::Invite { thread_id: thread_key.to_string(), link }
            }
            ChatFact::Approval { thread_key, on } => {
                FactUpdate::Approval { thread_id: thread_key.to_string(), on }
            }
            ChatFact::Disappearing { thread_key, on } => {
                FactUpdate::Disappearing { thread_id: thread_key.to_string(), on }
            }
            ChatFact::Gone { thread_key } => FactUpdate::Forget { thread_id: thread_key.to_string() },
        })
        .collect();
    if updates.is_empty() {
        return Ok(0);
    }
    let _writer = inbox_write_lock();
    store
        .apply_chat_facts(account, &updates)
        .map_err(|e| ("chat details", e.code()))
}

/// Whether the saved chat is where an archive or unarchive meant to put it: still saved, and
/// filed there.
fn saved_in(store: &InboxStore, account: &str, thread: &str, folder: ThreadFolder) -> bool {
    store.thread_meta(thread).is_ok_and(|meta| meta.is_some())
        && store.thread_folder(account, thread).is_ok_and(|saved| saved == folder)
}

/// Whether the saved rows list this person as blocked now.
fn blocked_listed(store: &InboxStore, account: &str, contact: i64) -> bool {
    let id = contact.to_string();
    store.blocked_people(account).is_ok_and(|people| people.iter().any(|(listed, _)| *listed == id))
}

/// Whether the saved chat and message allow this pin or unpin. Only a saved,
/// sent message is pinned; a pin whose message is not saved can be removed.
fn pin_fits((pinnable, listed): (bool, bool), pin: bool) -> bool {
    if pin { pinnable && !listed } else { listed }
}

/// The themes a chooser may offer: the default, then every other theme this account has received.
fn offered_themes(saved: Vec<(i64, i32)>) -> Vec<(i64, i32)> {
    let default = saved
        .iter()
        .find(|(id, _)| *id == DEFAULT_THEME.0)
        .copied()
        .unwrap_or(DEFAULT_THEME);
    std::iter::once(default)
        .chain(saved.into_iter().filter(|(id, _)| *id != DEFAULT_THEME.0))
        .collect()
}

/// Whether this account may pick this theme. Reads the inbox; off the main thread.
pub(super) fn known_theme(path: &std::path::Path, account: &str, theme: i64) -> bool {
    let saved = {
        let _writer = inbox_write_lock();
        InboxReader::default()
            .theme_choices(path, account)
            .unwrap_or_default()
    };
    offered_themes(saved).iter().any(|(id, _)| *id == theme)
        || super::catalog::listed_themes(path, account).contains(&theme)
}

/// The plain photo upload on a thread of its own, or nothing when the session
/// cannot upload. Nothing is uploaded once the session has stopped (sign-out or
/// another account) or sending was switched off.
fn start_upload(
    session: Arc<Shared>,
    upload: Option<Arc<plain::Upload>>,
) -> impl FnOnce(i64, Zeroizing<Vec<u8>>) -> Option<Receiver<Option<i64>>> {
    move |key, bytes| {
        let upload = upload?;
        let (tx, result) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("group-photo".into())
            .spawn(move || {
                if !session.stop.load(Ordering::Acquire) && session.sending_allowed() {
                    let file = plain::File {
                        name: PHOTO_NAME.into(),
                        mime: PHOTO_MIME.into(),
                        caption: String::new(),
                        voice_note: false,
                        bytes,
                        large: None,
                    };
                    let _ = tx.send(upload(key, file));
                }
            })
            .ok()?;
        Some(result)
    }
}

/// The saved chat behind a queue request. Reads the inbox; off the main thread.
pub(super) fn saved_chat(path: &std::path::Path, account: &str, thread: &str) -> Option<ChatInfo> {
    thread_local! {
        static READER: std::cell::RefCell<InboxReader> =
            std::cell::RefCell::new(InboxReader::default());
    }
    let _writer = inbox_write_lock();
    READER
        .with(|reader| reader.borrow_mut().chat_info(path, account, thread))
        .ok()
        .flatten()
}

impl Shared {
    /// Queue one action on a saved chat. `None` when nothing was queued:
    /// sending is off, the session is not live, another command is running,
    /// the input is unusable or the saved chat does not allow it.
    pub(crate) fn queue_manage(&self, thread: &str, action: Action) -> Option<u64> {
        // A photo needs its bytes; see `queue_photo`.
        if matches!(action, Action::Photo) {
            return None;
        }
        self.queue_chat(thread, action, None)
    }

    /// Queue a new photo for a group. The bytes are uploaded once, and only if
    /// every check still passes when the socket thread takes the command.
    pub(crate) fn queue_photo(&self, thread: &str, bytes: Zeroizing<Vec<u8>>) -> Option<u64> {
        if !bytes.starts_with(&[0xFF, 0xD8, 0xFF])
            || !valid_file(PHOTO_NAME, PHOTO_MIME, false, bytes.len())
        {
            return None;
        }
        self.queue_chat(thread, Action::Photo, Some(bytes))
    }

    fn queue_chat(
        &self,
        thread: &str,
        action: Action,
        photo: Option<Zeroizing<Vec<u8>>>,
    ) -> Option<u64> {
        if !self.sending_allowed() || !self.live() || !valid_input(&action) {
            return None;
        }
        let key = plain::key(thread)?;
        let (path, account) = self.inbox.get()?;
        let info = saved_chat(path, account, thread)?;
        let action = match action {
            Action::Block { block, .. } => Action::Block {
                block,
                contact: info.peer.as_deref().and_then(plain::key)?,
            },
            Action::Restrict { restrict, .. } => Action::Restrict {
                restrict,
                contact: info.peer.as_deref().and_then(plain::key)?,
            },
            other => other,
        };
        if !permitted(&info, account, &action)
            || matches!(action, Action::Theme(theme) if !known_theme(path, account, theme))
        {
            return None;
        }
        if let Action::Pin { message, pinned } = &action {
            // An encrypted chat's is a GraphQL change and names an encrypted message.
            if info.encrypted && (!is_sealed_pin_id(message) || self.reads.get().is_none()) {
                return None;
            }
            let _writer = inbox_write_lock();
            let state = InboxReader::default()
                .pin_state(path, account, thread, message)
                .ok()?;
            if !pin_fits(state, *pinned) {
                return None;
            }
        }
        let awaiting = match &action {
            Action::Add(ids) => ids.clone(),
            _ => Vec::new(),
        };
        let sealed = info.encrypted;
        // Losing the encrypted connection retires a waiting change under this lock, so
        // holding it while queueing leaves none behind for the next connection.
        let _online = if sealed && membership(&action) {
            let status = lock(&self.status);
            if status.e2ee.phase != E2eePhase::Online
                || self.e2ee.finished.load(Ordering::Acquire)
            {
                return None;
            }
            Some(status)
        } else {
            None
        };
        let target = Target::Chat { key, action };
        self.queue(target, sealed, awaiting, Stage::Queued, photo)
    }

    /// Queue an unblock of someone on the list of blocked people. As any command: behind the
    /// switch, at most once, and `done` only for the server's successful status.
    pub(crate) fn queue_unblock(&self, contact: i64) -> Option<u64> {
        if !self.sending_allowed() || !self.live() || contact <= 0 {
            return None;
        }
        let (path, account) = self.inbox.get()?;
        let listed = {
            let _writer = inbox_write_lock();
            InboxReader::default()
                .blocked_people(path, account)
                .is_ok_and(|people| people.iter().any(|(id, _)| *id == contact.to_string()))
        };
        if !(listed || self.messenger_blocked(contact)) || contact.to_string() == *account {
            return None;
        }
        self.queue(Target::Unblock(contact), false, Vec::new(), Stage::Queued, None)
    }

    /// Queue a block of someone whose name is saved here and who is not blocked, with or without a
    /// chat. As [`Self::queue_unblock`].
    pub(crate) fn queue_block(&self, contact: i64) -> Option<u64> {
        if !self.sending_allowed() || !self.live() || contact <= 0 {
            return None;
        }
        let (path, account) = self.inbox.get()?;
        let id = contact.to_string();
        let person = {
            let _writer = inbox_write_lock();
            InboxReader::default().person(path, account, &id).ok()?
        };
        if person.name.is_empty() || person.blocked || id == *account {
            return None;
        }
        self.queue(Target::Block(contact), false, Vec::new(), Stage::Queued, None)
    }

    /// Queue an unrestrict of someone on the list of restricted people, who may have no saved
    /// chat. As [`Self::queue_unblock`].
    pub(crate) fn queue_unrestrict(&self, contact: i64) -> Option<u64> {
        if !self.sending_allowed() || !self.live() || contact <= 0 {
            return None;
        }
        let (path, account) = self.inbox.get()?;
        let listed = {
            let _writer = inbox_write_lock();
            InboxReader::default()
                .restricted_people(path, account)
                .is_ok_and(|people| people.iter().any(|person| person.contact_id == contact.to_string()))
        };
        if !listed {
            return None;
        }
        self.queue(Target::Unrestrict(contact), false, Vec::new(), Stage::Queued, None)
    }

    /// People a restriction is being asked for now. One that has left is also saved as in doubt,
    /// and stays so over a restart until an answer settles it.
    pub(crate) fn restriction_pending(&self) -> HashSet<String> {
        let asking = lock(&self.manage)
            .command
            .as_ref()
            .filter(|command| command.stage.active())
            .and_then(|command| restriction(&command.target))
            .filter(|(_, restrict)| *restrict)
            .map(|(contact, _)| contact.to_string());
        asking.into_iter().collect()
    }

    /// Queue a new group with these people. A set whose earlier request has an
    /// unknown outcome gets an `unknown` command that sends nothing.
    pub(crate) fn queue_group(&self, mut others: Vec<i64>) -> Option<u64> {
        if !self.sending_allowed() || !self.live() || !valid_members(&others, MIN_GROUP_OTHERS) {
            return None;
        }
        let (_, account) = self.inbox.get()?;
        if others.iter().any(|id| id.to_string() == *account) {
            return None;
        }
        others.sort_unstable();
        let stage = {
            let requests = lock(&self.manage);
            if requests.unresolved.contains(&others) {
                Stage::Unknown
            } else if requests.unresolved.len() >= MAX_UNRESOLVED {
                return None;
            } else {
                Stage::Queued
            }
        };
        self.queue(Target::Group(others), false, Vec::new(), stage, None)
    }

    fn queue(
        &self,
        target: Target,
        sealed: bool,
        awaiting: Vec<i64>,
        stage: Stage,
        photo: Option<Zeroizing<Vec<u8>>>,
    ) -> Option<u64> {
        let mut requests = lock(&self.manage);
        if requests.busy() {
            return None;
        }
        let id = self.next_request.fetch_add(1, Ordering::Relaxed);
        requests.command = Some(Command {
            id,
            target,
            sealed,
            stage,
            task: None,
            temporary: None,
            created: None,
            awaiting,
            filed: None,
            removed: false,
            photo,
            upload: None,
            pictured: false,
            accepted: false,
            listed: None,
            doubted: false,
            ask: None,
        });
        self.waker.wake();
        Some(id)
    }

    /// `queued`, `sent`, `done`, `failed`, `unknown`, or `absent`.
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn manage_state(&self, request: u64) -> &'static str {
        lock(&self.manage)
            .command
            .as_ref()
            .filter(|c| c.id == request)
            .map_or("absent", |c| c.stage.name())
    }

    /// The thread key of the group this request made, when known.
    #[cfg_attr(
        not(any(target_os = "android", feature = "host-jni", test)),
        allow(dead_code)
    )]
    pub(crate) fn created_group(&self, request: u64) -> Option<String> {
        lock(&self.manage)
            .command
            .as_ref()
            .filter(|c| c.id == request)
            .and_then(|c| c.created)
            .map(|key| key.to_string())
    }

    pub(super) fn drain_manage(
        self: &Arc<Self>,
        connector: &mut Connector,
        store: &InboxStore,
        account: &str,
        upload: Option<Arc<plain::Upload>>,
    ) {
        let plain = |connector: &Connector, key| connector.allows_plain(key);
        let start = start_upload(Arc::clone(self), upload);
        self.dispatch_manage(connector, plain, store, account, start, Instant::now());
        if let Some((id, pin)) = self.take_sealed_pin() {
            let shared = Arc::clone(self);
            let asking = std::thread::Builder::new()
                .name("sealed-pin".into())
                .spawn(move || shared.ask_sealed_pin(id, &pin));
            // Nothing left.
            if asking.is_err()
                && let Some(command) = lock(&self.manage).command.as_mut().filter(|c| c.id == id)
            {
                command.stage = Stage::Failed;
            }
        }
    }

    fn dispatch_manage<G: ManageGateway>(
        &self,
        gateway: &mut G,
        allows_plain: impl Fn(&G, i64) -> bool,
        store: &InboxStore,
        account: &str,
        start_upload: impl FnOnce(i64, Zeroizing<Vec<u8>>) -> Option<Receiver<Option<i64>>>,
        now: Instant,
    ) {
        // Take the work, then check and send without holding the lock Java reads through.
        let (id, target, sealed, photo, image) = {
            let mut requests = lock(&self.manage);
            // The encrypted client takes that one.
            if requests.waiting_group_change().is_some() {
                return;
            }
            let Some(command) = requests.command.as_mut() else {
                return;
            };
            match command.stage {
                Stage::Sent(until) if now >= until => {
                    command.stage = Stage::Unknown;
                    if let Target::Group(others) = &command.target {
                        let others = others.clone();
                        requests.unresolved.insert(others);
                    }
                    return;
                }
                Stage::Queued => (
                    command.id,
                    command.target.clone(),
                    command.sealed,
                    command.photo.take(),
                    None,
                ),
                // Nothing but the upload has left, so every failure here changes nothing.
                Stage::Uploading(until) => {
                    let image = match command.upload.as_ref().map(Receiver::try_recv) {
                        Some(Err(TryRecvError::Empty)) if now < until => return,
                        Some(Ok(Some(image))) if image > 0 => image,
                        _ => {
                            command.upload = None;
                            command.stage = Stage::Failed;
                            return;
                        }
                    };
                    command.upload = None;
                    let target = command.target.clone();
                    (command.id, target, command.sealed, None, Some(image))
                }
                _ => return,
            }
        };
        let allowed = self.sending_allowed() && self.live();
        let mut temporary = None;
        let mut upload = None;
        let mut ask = None;
        let mut doubted = false;
        let task = match &target {
            _ if !allowed => None,
            Target::Chat { key, action } => {
                let key = *key;
                let info = store
                    .chat_info(account, &key.to_string())
                    .ok()
                    .flatten()
                    .filter(|info| info.encrypted == sealed && permitted(info, account, action));
                match action {
                    _ if info.is_none() => None,
                    Action::Accept => gateway.accept(key, info.is_some_and(|info| info.encrypted)),
                    Action::Block { block, contact } => gateway.block(*contact, *block),
                    Action::Restrict { restrict, contact } => restrict_person(gateway, store, account, *contact, *restrict, &mut doubted),
                    // Never into a restricted person's chat, blocked as well or not.
                    Action::MarkUnread => {
                        let thread = key.to_string();
                        store
                            .chat_restricted(account, &thread)
                            .ok()
                            .filter(|restricted| !restricted && (sealed || allows_plain(gateway, key)))
                            .and_then(|_| store.last_activity_ms(account, &thread).ok())
                            .and_then(|last| gateway.mark_unread(key, last, sealed))
                    }
                    // Everything below is for a chat the connection knows as unencrypted,
                    // except what `permitted` allows of a chat saved as encrypted.
                    _ if !sealed && !allows_plain(gateway, key) => None,
                    Action::Rename(name) => gateway.rename(key, name, sealed),
                    // The same route check as a plain photo, before and after the upload.
                    Action::Photo => {
                        let thread = key.to_string();
                        let open = if sealed {
                            open_sealed_group(store, account, &thread)
                        } else {
                            plain::open_plain_thread(store, account, &thread)
                        };
                        match image {
                            _ if !open => None,
                            Some(image) => gateway.photo(key, image, sealed),
                            None => {
                                upload = photo.and_then(|bytes| start_upload(key, bytes));
                                None
                            }
                        }
                    }
                    Action::Nickname { contact, name } => gateway.nickname(key, *contact, name, sealed),
                    Action::QuickEmoji(emoji) => gateway.quick_emoji(key, emoji, sealed),
                    Action::Theme(theme) => gateway.theme(key, *theme, sealed),
                    Action::Archive => gateway.archive(key, sealed),
                    Action::Unarchive => gateway.unarchive(key, sealed),
                    // Not a task: `drain_manage` hands it to a thread that asks over GraphQL.
                    Action::Pin { message, pinned } if sealed => {
                        ask = store
                            .pin_state(account, &key.to_string(), message)
                            .is_ok_and(|state| pin_fits(state, *pinned))
                            .then(|| SealedPin { key, message: message.clone(), pinned: *pinned });
                        None
                    }
                    _ if sealed => None,
                    Action::ShareContact { contact } => gateway.share_contact(key, *contact),
                    Action::Add(ids) => gateway.add(key, ids),
                    Action::Remove(contact) => gateway.remove(key, *contact),
                    Action::Leave => plain::key(account).and_then(|own| gateway.remove(key, own)),
                    Action::Delete => gateway.delete(key),
                    Action::Admin { contact, admin } => gateway.set_admin(key, *contact, *admin),
                    Action::Approval { on } => gateway.set_approval(key, *on),
                    Action::ResetInvite => gateway.reset_invite(key),
                    Action::Mute(expire) => gateway.mute(key, *expire),
                    Action::Pin { message, pinned } => {
                        let thread = key.to_string();
                        // The route and the message as they are now.
                        let fits = plain::open_plain_thread(store, account, &thread)
                            && store
                                .pin_state(account, &thread, message)
                                .is_ok_and(|state| pin_fits(state, *pinned));
                        fits.then(|| gateway.pin(key, message, *pinned)).flatten()
                    }
                }
            }
            // Only someone the saved rows or Messenger's last list still show as blocked.
            Target::Unblock(contact) => (blocked_listed(store, account, *contact)
                || self.messenger_blocked(*contact))
                .then(|| gateway.block(*contact, false))
                .flatten(),
            Target::Block(contact) => store
                .is_blocked(account, &contact.to_string())
                .is_ok_and(|blocked| !blocked)
                .then(|| gateway.block(*contact, true))
                .flatten(),
            // Only someone still saved as restricted.
            Target::Unrestrict(contact) => store
                .is_restricted(account, &contact.to_string())
                .is_ok_and(|restricted| restricted)
                .then(|| gateway.restrict(*contact, false))
                .flatten(),
            Target::Group(others) => gateway.create(others).map(|(task, key)| {
                temporary = Some(key);
                task
            }),
        };
        let mut requests = lock(&self.manage);
        if let Some(command) = requests.command.as_mut().filter(|c| c.id == id) {
            command.task = task;
            command.temporary = temporary;
            command.doubted = doubted;
            command.stage = match (task, &upload) {
                (Some(_), _) => Stage::Sent(now + MAX_WAIT),
                (None, Some(_)) => Stage::Uploading(now + UPLOAD_WAIT),
                (None, None) if ask.is_some() => Stage::Sent(now + MAX_WAIT),
                (None, None) => Stage::Failed,
            };
            command.ask = ask;
            command.upload = upload;
        }
    }

    /// A change to an encrypted group is waiting for the encrypted client.
    pub(crate) fn group_change_waiting(&self) -> bool {
        lock(&self.manage).waiting_group_change().is_some()
    }

    /// The waiting change to an encrypted group, checked again and handed to `change`
    /// at most once. Only the encrypted client's thread calls this.
    pub(crate) fn drain_group_change(
        &self,
        store: &InboxStore,
        account: &str,
        change: impl FnOnce(&str, &GroupChange) -> GroupChanged,
    ) {
        let (id, key, action) = {
            let mut requests = lock(&self.manage);
            let Some(command) = requests.waiting_group_change() else {
                return;
            };
            let Target::Chat { key, action } = command.target.clone() else {
                return;
            };
            // From here it may have left.
            command.stage = Stage::Sent(Instant::now() + MAX_WAIT);
            (command.id, key, action)
        };
        let thread = key.to_string();
        let wanted = match &action {
            Action::Add(ids) => GroupChange::Add(ids.iter().map(i64::to_string).collect()),
            Action::Remove(contact) => GroupChange::Remove(contact.to_string()),
            _ => GroupChange::Leave,
        };
        let allowed = self.sending_allowed() && self.live() && {
            let _writer = inbox_write_lock();
            store
                .chat_info(account, &thread)
                .ok()
                .flatten()
                .is_some_and(|info| info.encrypted && permitted(&info, account, &action))
                && open_sealed_group(store, account, &thread)
        };
        let outcome = if allowed {
            change(&messenger_e2ee::group::address(&thread), &wanted)
        } else {
            GroupChanged::NotSent
        };
        let stage = match outcome {
            GroupChanged::Done => Stage::Done,
            GroupChanged::Partial => Stage::Partial,
            GroupChanged::Refused | GroupChanged::NotSent => Stage::Failed,
            GroupChanged::Unconfirmed => Stage::Unknown,
        };
        let mut requests = lock(&self.manage);
        if let Some(command) = requests.command.as_mut()
            && command.id == id
            && matches!(command.stage, Stage::Sent(_))
        {
            command.stage = stage;
        }
    }

    /// The encrypted connection is gone: a change still waiting for it never left.
    pub(crate) fn retire_group_change(&self) {
        if let Some(command) = lock(&self.manage).waiting_group_change() {
            command.stage = Stage::Failed;
        }
    }

    /// Call after the rows were saved, so `done` implies the inbox shows them.
    pub(super) fn observe_manage(&self, store: &InboxStore, account: &str, records: &[Record]) {
        let Some(own) = plain::key(account) else {
            return;
        };
        let mut requests = lock(&self.manage);
        let Some(command) = requests.command.as_mut() else {
            return;
        };
        if !matches!(command.stage, Stage::Sent(_)) {
            return;
        }
        let confirmed = confirmed_by(command, own, records);
        // Where a chat was moved is also checked against what is saved now.
        if let Target::Chat { key, action: action @ (Action::Archive | Action::Unarchive) } =
            &command.target
        {
            let folder = if matches!(action, Action::Archive) {
                ThreadFolder::Archived
            } else {
                ThreadFolder::Inbox
            };
            if command.removed {
                command.stage = Stage::Gone;
            } else if confirmed && saved_in(store, account, &key.to_string(), folder) {
                command.stage = Stage::Done;
            }
            return;
        }
        if confirmed {
            command.stage = Stage::Done;
        }
    }

    /// Settle the command an answer belongs to. A confirmed accept moves its
    /// chat and a confirmed pin is kept first, so `done` implies the inbox
    /// shows it.
    pub(super) fn settle_manage(
        &self,
        store: &mut InboxStore,
        account: &str,
        task: i64,
        outcome: ChatOutcome,
        created: Option<i64>,
        now: Instant,
    ) -> Result<(), (&'static str, &'static str)> {
        // Only for these is leaving the queue known to mean that it was done.
        let outcome = if outcome == ChatOutcome::Dequeued && self.unshown_look(task).is_some() {
            ChatOutcome::Confirmed
        } else {
            outcome
        };
        if outcome == ChatOutcome::Confirmed
            && let Some(thread) = self.unmoved_accept(task)
        {
            let accepted = Directory {
                folders: vec![(thread, ThreadFolder::Inbox)],
                ..Directory::default()
            };
            let changed = self.save_metadata(store, account, &accepted, &[])?;
            lock(&self.status).changes += changed as u64;
        }
        // Before `done`, so the screens that follow see it.
        if outcome == ChatOutcome::Confirmed
            && let Some((contact, restrict)) = self.unsaved_restriction(task)
        {
            let changed = {
                let _writer = inbox_write_lock();
                store
                    .set_restricted(account, &contact.to_string(), restrict)
                    .map_err(|e| ("restrictions", e.code()))?
            };
            lock(&self.status).changes += u64::from(changed);
        }
        if outcome == ChatOutcome::Confirmed
            && let Some(update) = self.unlisted_pin(task)
        {
            let changed = {
                let _writer = inbox_write_lock();
                store
                    .store_pins(account, &[update])
                    .map_err(|e| ("pins", e.code()))?
            };
            lock(&self.status).changes += changed as u64;
        }
        if outcome == ChatOutcome::Confirmed
            && let Some((key, look)) = self.unshown_look(task)
        {
            lock(&self.themes).settle(key, &look);
            lock(&self.status).appearance += 1;
            super::save_themes(self, store, account);
        }
        if outcome == ChatOutcome::Rejected
            && let Some(contact) = self.refused_restriction(task)
        {
            let _writer = inbox_write_lock();
            store
                .settle_restriction_doubt(account, &contact.to_string())
                .map_err(|e| ("restrictions", e.code()))?;
        }
        if outcome == ChatOutcome::Confirmed
            && let Some(update) = self.unsaved_approval(task)
        {
            let changed = {
                let _writer = inbox_write_lock();
                store
                    .apply_chat_facts(account, &[update])
                    .map_err(|e| ("chat details", e.code()))?
            };
            lock(&self.status).changes += changed as u64;
        }
        self.manage_answered(task, outcome, created, now);
        Ok(())
    }

    /// The chat of an accept still waiting on this task, when no folder row has
    /// named it since the request left.
    fn unmoved_accept(&self, task: i64) -> Option<String> {
        let requests = lock(&self.manage);
        let command = requests.command.as_ref().filter(|c| {
            c.task == Some(task) && matches!(c.stage, Stage::Sent(_)) && c.filed.is_none()
        })?;
        match &command.target {
            Target::Chat {
                key,
                action: Action::Accept,
            } => Some(key.to_string()),
            _ => None,
        }
    }

    /// The setting a confirmed approval task stands for, so the details show it.
    fn unsaved_approval(&self, task: i64) -> Option<FactUpdate> {
        let requests = lock(&self.manage);
        let command = requests
            .command
            .as_ref()
            .filter(|c| c.task == Some(task) && matches!(c.stage, Stage::Sent(_)))?;
        match &command.target {
            Target::Chat { key, action: Action::Approval { on } } => {
                Some(FactUpdate::Approval { thread_id: key.to_string(), on: *on })
            }
            _ => None,
        }
    }

    /// The quick emoji or theme of an encrypted chat that a task still waited on stands for.
    fn unshown_look(&self, task: i64) -> Option<(i64, super::Look)> {
        let requests = lock(&self.manage);
        let command = requests.command.as_ref()
            .filter(|c| c.sealed && c.task == Some(task) && matches!(c.stage, Stage::Sent(_)))?;
        match &command.target {
            Target::Chat { key, action: Action::QuickEmoji(emoji) } => Some((*key, super::Look::Emoji(emoji.clone()))),
            Target::Chat { key, action: Action::Theme(theme) } => Some((*key, super::Look::Theme(*theme))),
            _ => None,
        }
    }

    /// The restriction or its end that a task still waited on stands for.
    fn unsaved_restriction(&self, task: i64) -> Option<(i64, bool)> {
        let requests = lock(&self.manage);
        let command = requests
            .command
            .as_ref()
            .filter(|c| c.task == Some(task) && matches!(c.stage, Stage::Sent(_)))?;
        restriction(&command.target)
    }

    /// The person whose restriction was in doubt only because of this task.
    fn refused_restriction(&self, task: i64) -> Option<i64> {
        let requests = lock(&self.manage);
        let command = requests
            .command
            .as_ref()
            .filter(|c| c.task == Some(task) && c.doubted && matches!(c.stage, Stage::Sent(_)))?;
        restriction(&command.target).map(|(contact, _)| contact)
    }

    /// What a confirmed pin task stands for, when no pin row has said it yet.
    /// The server's pin time is not known, so this device's is used for ordering.
    fn unlisted_pin(&self, task: i64) -> Option<PinUpdate> {
        let requests = lock(&self.manage);
        let command = requests.command.as_ref().filter(|c| {
            c.task == Some(task) && matches!(c.stage, Stage::Sent(_)) && c.listed.is_none()
        })?;
        let Target::Chat {
            key,
            action: Action::Pin { message, pinned },
        } = &command.target
        else {
            return None;
        };
        Some(pin_update(*key, message.clone(), *pinned, pinned_now()))
    }

    /// The checked pin of an encrypted chat that is still to be asked for, taken once.
    fn take_sealed_pin(&self) -> Option<(u64, SealedPin)> {
        let mut requests = lock(&self.manage);
        let command = requests.command.as_mut()?;
        Some((command.id, command.ask.take()?))
    }

    /// Ask for one pin or unpin of an encrypted chat: one request, never repeated. Blocks, so it
    /// runs on a thread of its own. The pin is saved on a confirmed answer alone, and then before
    /// the command says `done`.
    fn ask_sealed_pin(&self, id: u64, pin: &SealedPin) {
        // Checked again on this side of the thread start: the switch governs the request itself.
        let query = self
            .sending_allowed()
            .then(|| message_pin::change(pin.key, &pin.message, pin.pinned))
            .flatten();
        let stage = match query {
            None => Stage::Failed,
            Some(query) => match self
                .ask(&query)
                .and_then(|body| message_pin::parse_change(&body, pin.pinned))
            {
                Some(true) => Stage::Done,
                Some(false) => Stage::Failed,
                None => Stage::Unknown,
            },
        };
        // A row that already said how it stands wins over the answer.
        let row_read = lock(&self.manage)
            .command
            .as_ref()
            .is_some_and(|c| c.id == id && c.listed.is_some());
        if stage == Stage::Done && !row_read {
            self.save_sealed_pin(pin);
        }
        let mut requests = lock(&self.manage);
        if let Some(command) = requests.command.as_mut()
            && command.id == id
            && matches!(command.stage, Stage::Sent(_))
        {
            command.stage = stage;
        }
    }

    /// The server has done it. A failure here only leaves the list as it was until a row comes.
    fn save_sealed_pin(&self, pin: &SealedPin) {
        let Some((path, account)) = self.inbox.get() else {
            return;
        };
        let update = pin_update(pin.key, pin.message.clone(), pin.pinned, pinned_now());
        let changed = {
            let _writer = inbox_write_lock();
            InboxStore::open_existing(path, account)
                .and_then(|mut store| store.store_pins(account, &[update]))
        };
        match changed {
            Ok(changed) => lock(&self.status).changes += changed as u64,
            Err(_) => lock(&self.status).note_error("storage: pinned messages unavailable"),
        }
    }

    fn manage_answered(&self, task: i64, outcome: ChatOutcome, created: Option<i64>, now: Instant) {
        let mut requests = lock(&self.manage);
        let Some(command) = requests.command.as_mut().filter(|c| c.task == Some(task)) else {
            return;
        };
        command.created = command.created.or(created);
        let Stage::Sent(until) = command.stage else {
            return;
        };
        // For these a successful answer is not enough on its own.
        let outcome = match &command.target {
            Target::Chat { action: Action::QuickEmoji(_) | Action::Theme(_), .. } if command.sealed => outcome,
            Target::Chat {
                action:
                    Action::QuickEmoji(_) | Action::Theme(_) | Action::Archive | Action::Unarchive,
                ..
            } if outcome == ChatOutcome::Confirmed => ChatOutcome::Answered,
            Target::Chat {
                action: Action::Photo,
                ..
            } if outcome == ChatOutcome::Confirmed => {
                command.accepted = true;
                if command.pictured {
                    outcome
                } else {
                    ChatOutcome::Answered
                }
            }
            _ => outcome,
        };
        command.stage = match outcome {
            ChatOutcome::Confirmed => Stage::Done,
            ChatOutcome::Rejected => Stage::Failed,
            ChatOutcome::Answered | ChatOutcome::Dequeued => Stage::Sent(until.min(now + ANSWERED_WAIT)),
            ChatOutcome::Unanswered => Stage::Unknown,
        };
        if command.stage == Stage::Unknown
            && let Target::Group(others) = &command.target
        {
            let others = others.clone();
            requests.unresolved.insert(others);
        }
    }

    /// The session ended: what never left failed, what left is unknown.
    pub(super) fn finish_manage(&self) {
        if let Some(command) = lock(&self.manage).command.as_mut() {
            command.photo = None;
            command.upload = None;
            command.stage = match command.stage {
                // An upload alone changes nothing.
                Stage::Queued | Stage::Uploading(_) => Stage::Failed,
                Stage::Sent(_) => Stage::Unknown,
                stage => stage,
            };
        }
    }
}

#[cfg(any(target_os = "android", feature = "host-jni"))]
mod jni_boundary {
    use super::{Action, ThreadFolder};
    use crate::inbox_jni::{READER, identifier, read_path, read_text};
    use jni::{
        JNIEnv,
        objects::{JByteArray, JClass, JObject, JObjectArray, JString},
        sys::{JNI_FALSE, jboolean, jint, jlong, jobjectArray, jstring},
    };
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        path::Path,
        ptr,
        time::{SystemTime, UNIX_EPOCH},
    };
    use zeroize::Zeroizing;

    const RENAME: jint = 1;
    const ADD: jint = 2;
    const REMOVE: jint = 3;
    /// 4, 5, 8 to 10 and 19 to 21 take nothing but the chat: see [`super::fixed_action`].
    const MUTE: jint = 6;
    const CREATE: jint = 7;
    /// 11 and 12 are Java's message removals, which never come here.
    const NICKNAME: jint = 13;
    const QUICK_EMOJI: jint = 14;
    /// 15 is a group photo, which comes through `photoNative`.
    const THEME: jint = 16;
    /// Pin and unpin name their message as the text.
    const PIN: jint = 17;
    const UNPIN: jint = 18;
    /// Name one member as the only ID.
    const MAKE_ADMIN: jint = 22;
    const REMOVE_ADMIN: jint = 23;
    /// Names the person as the only ID. 24, 25 and 31 are fixed actions.
    const SHARE_CONTACT: jint = 26;
    /// Unblock from the list of blocked people: no chat, the person as the only ID.
    const UNBLOCK_PERSON: jint = 27;
    /// 28 and 29 are fixed actions. 30 unrestricts from the list of restricted people, as 27.
    const UNRESTRICT_PERSON: jint = 30;
    /// Longest ID list accepted from Java.
    const MAX_IDS: i32 = 64;

    fn keys(env: &mut JNIEnv<'_>, ids: &JObjectArray<'_>) -> Option<Vec<i64>> {
        if ids.is_null() {
            return Some(Vec::new());
        }
        let count = env.get_array_length(ids).ok()?;
        if count > MAX_IDS {
            return None;
        }
        let mut keys = Vec::with_capacity(count as usize);
        for index in 0..count {
            let item = JString::from(env.get_object_array_element(ids, index).ok()?);
            keys.push(super::super::plain::key(&identifier(env, &item).ok()?)?);
            env.delete_local_ref(item).ok()?;
        }
        Some(keys)
    }

    fn strings(env: &mut JNIEnv<'_>, values: &[String]) -> Option<jobjectArray> {
        let array = env
            .new_object_array(values.len() as i32, "java/lang/String", JObject::null())
            .ok()?;
        for (index, value) in values.iter().enumerate() {
            let text = env.auto_local(env.new_string(value).ok()?);
            env.set_object_array_element(&array, index as i32, &text)
                .ok()?;
        }
        Some(array.into_raw())
    }

    /// Matches the numbers in `ChatManageFlow`.
    fn folder_code(folder: ThreadFolder) -> &'static str {
        match folder {
            ThreadFolder::Inbox => "0",
            ThreadFolder::Requests => "1",
            ThreadFolder::Spam => "2",
            ThreadFolder::Archived => "3",
            ThreadFolder::Hidden => "4",
        }
    }

    fn string(env: &JNIEnv<'_>, value: &str) -> jstring {
        env.new_string(value)
            .map(|value| value.into_raw())
            .unwrap_or(ptr::null_mut())
    }

    /// Whether an encrypted chat would take a pin or unpin of this message now. Reads the inbox;
    /// call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_sealedPinNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
        message: JString<'_>,
    ) -> jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let message = identifier(&mut env, &message).ok()?;
            Some(super::sealed_pin_offered(Path::new(&path), &account, &thread, &message))
        }))
        .ok()
        .flatten()
        .map_or(0, u8::from)
    }

    /// The saved chat: encrypted, kind, member, listed, name, mute, folder, the
    /// other person of a one-to-one (or empty), blocked, whether the account is an admin, the invite
    /// link (or empty), whether approval is on ("" unknown), whether a disappearing timer is set, the
    /// numbers of the settings an encrypted chat offers, whether the account restricted the other
    /// person (false when they are blocked as well), then an
    /// ID, a name, a nickname (or empty) and whether they are an admin for each member. Null when unknown or unreadable. Reads the inbox; call
    /// off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_infoNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let info = {
                let _writer = super::super::inbox_write_lock();
                READER
                    .with_borrow_mut(|r| r.chat_info(Path::new(&path), &account, &thread))
                    .ok()??
            };
            let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
            let settings = super::sealed_settings(&info).iter().map(i32::to_string).collect::<Vec<_>>().join(" ");
            let mut values = vec![
                flag(info.encrypted),
                info.kind.to_string(),
                flag(info.member),
                flag(info.listed),
                info.name.unwrap_or_default(),
                info.mute_until_ms.to_string(),
                folder_code(info.folder).to_owned(),
                info.peer.unwrap_or_default(),
                flag(info.blocked),
                flag(info.admin),
                info.invite,
                info.approval.map(flag).unwrap_or_default(),
                flag(info.disappearing),
                settings,
                flag(info.restricted),
            ];
            for member in info.members {
                values.push(member.contact_id);
                values.push(member.name.unwrap_or_default());
                values.push(member.nickname.unwrap_or_default());
                values.push(flag(member.admin));
            }
            strings(&mut env, &values)
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    /// Whether the account-wide mute applies now. False when it cannot be read.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_mutedNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
        thread: JString<'_>,
    ) -> jboolean {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let thread = identifier(&mut env, &thread).ok()?;
            let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
            let now = i64::try_from(now.as_millis()).ok()?;
            READER
                .with_borrow_mut(|r| r.account_muted(Path::new(&path), &account, &thread, now))
                .ok()
        }))
        .ok()
        .flatten()
        .map_or(JNI_FALSE, |muted| muted as jboolean)
    }

    /// Returns a request number, or 0 when nothing was queued. Reads the inbox;
    /// call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_requestNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        action: jint,
        thread: JString<'_>,
        name: JString<'_>,
        ids: JObjectArray<'_>,
        mute_until: jlong,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let ids = keys(&mut env, &ids)?;
            if action == CREATE {
                return shared.queue_group(ids);
            }
            if action == UNBLOCK_PERSON {
                return match ids.as_slice() {
                    [contact] => shared.queue_unblock(*contact),
                    _ => None,
                };
            }
            if action == UNRESTRICT_PERSON {
                return match ids.as_slice() {
                    [contact] => shared.queue_unrestrict(*contact),
                    _ => None,
                };
            }
            let thread = identifier(&mut env, &thread).ok()?;
            let action = match action {
                RENAME => Action::Rename(Zeroizing::new(read_text(&mut env, &name, 512).ok()?)),
                NICKNAME => match ids.as_slice() {
                    [contact] => Action::Nickname {
                        contact: *contact,
                        name: Zeroizing::new(read_text(&mut env, &name, 512).ok()?),
                    },
                    _ => return None,
                },
                QUICK_EMOJI => Action::QuickEmoji(read_text(&mut env, &name, 64).ok()?),
                THEME => match ids.as_slice() {
                    [theme] => Action::Theme(*theme),
                    _ => return None,
                },
                ADD => Action::Add(ids),
                REMOVE => match ids.as_slice() {
                    [id] => Action::Remove(*id),
                    _ => return None,
                },
                MUTE => Action::Mute(mute_until),
                MAKE_ADMIN | REMOVE_ADMIN => match ids.as_slice() {
                    [contact] => Action::Admin {
                        contact: *contact,
                        admin: action == MAKE_ADMIN,
                    },
                    _ => return None,
                },
                SHARE_CONTACT => match ids.as_slice() {
                    [contact] => Action::ShareContact { contact: *contact },
                    _ => return None,
                },
                PIN | UNPIN => Action::Pin {
                    message: read_text(&mut env, &name, super::MAX_MESSAGE_ID as i32).ok()?,
                    pinned: action == PIN,
                },
                other => super::fixed_action(other)?,
            };
            shared.queue_manage(&thread, action)
        }))
        .ok()
        .flatten()
        .map_or(0, |id| id as jlong)
    }

    /// Returns a request number, or 0 when nothing was queued. Reads the inbox;
    /// call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_photoNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        thread: JString<'_>,
        bytes: JByteArray<'_>,
    ) -> jlong {
        catch_unwind(AssertUnwindSafe(|| {
            let shared = super::super::session(handle as u64)?;
            let limit = messenger_protocol::web_session::upload::MAX_UPLOAD_BYTES;
            if !(1..=limit).contains(&(env.get_array_length(&bytes).ok()? as usize)) {
                return None;
            }
            let thread = identifier(&mut env, &thread).ok()?;
            let bytes = Zeroizing::new(env.convert_byte_array(&bytes).ok()?);
            shared.queue_photo(&thread, bytes)
        }))
        .ok()
        .flatten()
        .map_or(0, |id| id as jlong)
    }

    /// The people the saved rows say the account blocked, as ID and name (or empty) pairs.
    /// Null when the inbox cannot be read. Call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_blockedNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let people = {
                let _writer = super::super::inbox_write_lock();
                READER
                    .with_borrow_mut(|r| r.blocked_people(Path::new(&path), &account))
                    .ok()?
            };
            let values: Vec<String> = people.into_iter().flat_map(|(id, name)| [id, name]).collect();
            strings(&mut env, &values)
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    /// The people the account restricted and did not also block: ID, name (or empty) and their
    /// one-to-one chat (or empty) for each. Null when the inbox cannot be read. Call off the main
    /// thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_restrictedNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let people = {
                let _writer = super::super::inbox_write_lock();
                READER
                    .with_borrow_mut(|r| r.restricted_people(Path::new(&path), &account))
                    .ok()?
            };
            let values: Vec<String> = people
                .into_iter()
                .flat_map(|person| [person.contact_id, person.name, person.thread_id])
                .collect();
            strings(&mut env, &values)
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    /// The named people saved here, as ID and name pairs, by name. Null when the inbox cannot be
    /// read. Call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_savedPeopleNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let people = {
                let _writer = super::super::inbox_write_lock();
                READER
                    .with_borrow_mut(|r| r.saved_people(Path::new(&path), &account))
                    .ok()?
            };
            let values: Vec<String> = people.into_iter().flat_map(|(id, name)| [id, name]).collect();
            strings(&mut env, &values)
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    /// The account's own saved username, or empty. Null when the inbox cannot be read. Call off
    /// the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_ownUsernameNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jstring {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let username = {
                let _writer = super::super::inbox_write_lock();
                READER
                    .with_borrow_mut(|r| r.username_of(Path::new(&path), &account, &account))
                    .ok()?
            };
            Some(string(&env, &username.unwrap_or_default()))
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    /// The themes a chooser may offer, as ID and ARGB colour pairs. Null when the
    /// inbox cannot be read. Call off the main thread.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_themesNative(
        mut env: JNIEnv<'_>,
        _class: JClass<'_>,
        inbox: JString<'_>,
        account: JString<'_>,
    ) -> jobjectArray {
        catch_unwind(AssertUnwindSafe(|| {
            let path = read_path(&mut env, &inbox).ok()?;
            let account = identifier(&mut env, &account).ok()?;
            let saved = {
                let _writer = super::super::inbox_write_lock();
                READER
                    .with_borrow_mut(|r| r.theme_choices(Path::new(&path), &account))
                    .ok()?
            };
            let values: Vec<String> = super::offered_themes(saved)
                .into_iter()
                .flat_map(|(id, color)| [id.to_string(), color.to_string()])
                .collect();
            strings(&mut env, &values)
        }))
        .ok()
        .flatten()
        .unwrap_or(ptr::null_mut())
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_stateNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        request: jlong,
    ) -> jstring {
        let state = catch_unwind(|| {
            super::super::session(handle as u64).map(|s| s.manage_state(request as u64))
        })
        .ok()
        .flatten()
        .unwrap_or("absent");
        string(&env, state)
    }

    /// The new group's chat ID, or null while unknown.
    #[unsafe(no_mangle)]
    pub extern "system" fn Java_org_messengpui_nativeapp_NativeChatManager_createdNative(
        env: JNIEnv<'_>,
        _class: JClass<'_>,
        handle: jlong,
        request: jlong,
    ) -> jstring {
        catch_unwind(|| {
            super::super::session(handle as u64).and_then(|s| s.created_group(request as u64))
        })
        .ok()
        .flatten()
        .map_or(ptr::null_mut(), |key| string(&env, &key))
    }
}

#[cfg(test)]
mod tests;
