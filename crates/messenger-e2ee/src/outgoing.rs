//! The client side of sending: device lookup, session setup, per-device
//! encryption, the stanza and the ack wait. See [`crate::send`] for the
//! outcome types and the at-most-once contract.

use crate::{
    client::Client,
    device::address_of,
    diagnostics::{ErrorCode, ErrorKind, Phase},
    group::{self, GroupChange, GroupChanged},
    jid::{GROUP_SERVER, Jid, MESSENGER_SERVER},
    node::Node,
    prekeys::{self, IqOutcome},
    resend::SentMessage,
    send::{
        Confirmation, ContentAttrs, DEVICE_QUERY_BATCH, DeviceCiphertext, GroupCiphertext, NotSentReason,
        OTID_COUNTER_MASK, REQUEST_ID_LEN, SendOutcome, SendReport, UnconfirmedReason, content_stanza,
        devices_query, franking_tag, keys_query, keys_reply_outline, otid, parse_devices_reply,
        parse_keys_reply, participant_hash,
    },
};
use messenger_protocol::{
    mention::Mention,
    connector::Transport,
    e2ee_message::{
        Edit, EphemeralSetting, MediaStub, Point, Reaction, Revoke, Share, SyncAction, EncodeError, encode_location_application, encode_mention_application, encode_reply_application, encode::{random_franking_key, random_padding_len}, encode_edit_application,
        encode_forwarded_media, encode_forwarded_text, encode_link_application, encode_media_reply, encode_reaction_application, encode_revoke_application, encode_sync_application, encode_text_application, encode_timer_application, encode_transport,
        encode::{encode_distribution_transport, encode_group_transport},
    },
};
use messenger_signal::{SignalError, group::GroupSession, session};
use rand::{RngCore, rngs::OsRng};
use std::{collections::BTreeSet, time::{Duration, Instant, SystemTime, UNIX_EPOCH}};

/// A reply the client is waiting for: an `<iq>` or the message `<ack>`.
pub(crate) struct ReplyWait {
    tag: &'static str,
    id: String,
    pub(crate) reply: Option<Node>,
}

impl ReplyWait {
    fn new(tag: &'static str, id: &str) -> Self {
        Self {
            tag,
            id: id.to_owned(),
            reply: None,
        }
    }

    /// Takes `node` if it is the awaited reply.
    pub(crate) fn offer(&mut self, node: &Node) -> bool {
        let class_ok = self.tag != "ack"
            || node
                .attr_string("class")
                .is_none_or(|class| class == "message");
        let matches = self.reply.is_none()
            && node.tag == self.tag
            && class_ok
            && node.attr_string("id").as_deref() == Some(self.id.as_str());
        if matches {
            self.reply = Some(node.clone());
        }
        matches
    }
}

enum WaitError {
    Closed,
    TimedOut,
    Send,
}

pub(crate) fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// A chat's disappearing setting, stated beside the content we send into it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Disappearing {
    pub setting: EphemeralSetting,
    /// How long, from sending, the copy kept for "send again" may live.
    pub keep_ms: u64,
}

/// Exactly one operation per send. Quotes follow the text stanza path.
#[derive(Clone, Copy)]
enum Outgoing<'a> {
    Text(&'a str),
    Linked { card: &'a Share, reply: Option<(&'a str, &'a str)> },
    Reply { text: &'a str, target: &'a str, author: &'a str },
    /// A group text or reply with "@Name" spans; `reply` is `(target, author)`.
    Mention { text: &'a str, mentions: &'a [Mention], reply: Option<(&'a str, &'a str)> },
    Media(&'a MediaStub),
    /// Our own word that a view-once picture or video of this chat was opened.
    Played(&'a messenger_protocol::e2ee_message::common::MessageKey),
    /// An earlier message brought up again.
    Bump(&'a messenger_protocol::e2ee_message::common::MessageKey),
    /// An answer to the note `quoted`, which ends at `ends_ms`.
    NoteReply { text: &'a str, quoted: &'a str, ends_ms: u64 },
    /// Where we are now.
    Location(Point),
    Reaction(&'a Reaction),
    Edit(&'a Edit),
    Revoke(&'a Revoke),
    /// The chat's disappearing setting in seconds, 0 for off. It has no content.
    Timer(u32),
    /// A deletion, told to our own other devices only.
    Sync(&'a SyncAction),
}

impl Outgoing<'_> {
    fn attrs(&self) -> ContentAttrs {
        match self {
            // The web client's stanza type for a message without a payload is "text" too.
            Self::Text(_) | Self::Reply { .. } | Self::Mention { .. } | Self::Timer(_)
            | Self::Played(_) | Self::Bump(_) | Self::NoteReply { .. } | Self::Sync(_) => ContentAttrs::TEXT,
            // What official Messenger says of a card. It leaves out one that is called "text".
            Self::Linked { .. } | Self::Location(_) => ContentAttrs::media(Some("document")),
            Self::Media(stub) if stub.voice_note == Some(true) => ContentAttrs::media(Some("ptt")),
            Self::Media(stub) => ContentAttrs::media(stub.kind.map(crate::media::label)),
            Self::Reaction(_) => ContentAttrs::REACTION,
            Self::Edit(_) => ContentAttrs::EDIT,
            Self::Revoke(_) => ContentAttrs::REVOKE,
        }
    }
}

/// Everything prepared for transmission.
struct Prepared {
    stanza: Node,
    /// The accounts whose device lists this send relied on.
    users: Vec<String>,
    /// The group whose member list it relied on.
    group: Option<String>,
    phash: String,
    chat: String,
    /// For a device that reports it could not decrypt its copy.
    kept: SentMessage,
    /// The earlier message this one takes back.
    revokes: Option<String>,
    /// The message disappears this long after it was sent.
    keep_ms: Option<u64>,
}

/// Who gets a copy.
struct Audience {
    users: Vec<String>,
    /// Every device in the chat, ours included.
    everyone: Vec<Jid>,
    /// All of them but this one.
    targets: Vec<Jid>,
}

/// Fills in the chat a message key belongs to.
fn name_chat(key: &mut messenger_protocol::e2ee_message::common::MessageKey, chat: &str) {
    if key.remote_jid.is_none() {
        key.remote_jid = group::chat(chat).map(|jid| jid.to_string());
    }
}

impl<T: Transport> Client<T> {
    /// Why the last send stopped at the key fetch, as content-free lines; empty otherwise.
    pub fn last_send_detail(&self) -> &[String] {
        &self.last_send_detail
    }

    /// Sends `text` to `peer` and waits up to `timeout` for each answer it needs.
    /// `peer` is a decimal account id for a one-to-one chat, or
    /// [`group::address`] for a group, here and in every other send call.
    ///
    /// Blocking and serial: this is the only send in progress, and incoming
    /// stanzas are processed while it waits (their events come out of the
    /// next [`Client::pump`]). See the module documentation for the
    /// at-most-once guarantee; the stanza is transmitted at most once.
    pub fn send_text(&mut self, peer: &str, text: &str, timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::Text(text), timeout)
    }

    /// Send a text reply to a message `author` (a decimal account id) wrote in this chat.
    pub fn send_reply(&mut self, peer: &str, text: &str, target: &str, author: &str, timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::Reply { text, target, author }, timeout)
    }

    /// Send a text, or a reply to `(target, author)`, with "@Name" spans into a group.
    /// Same at-most-once contract as [`Client::send_text`].
    pub fn send_mention(&mut self, peer: &str, text: &str, mentions: &[Mention], reply: Option<(&str, &str)>,
        timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::Mention { text, mentions, reply }, timeout)
    }

    /// Brings up the message `key` names. The key is sent as given: in a one-to-one chat it names
    /// the author, not the chat. Same at-most-once contract as [`Client::send_text`].
    pub fn send_bump(&mut self, peer: &str, key: &messenger_protocol::e2ee_message::common::MessageKey,
        timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::Bump(key), timeout)
    }

    /// Answers the note `quoted` of the person in this chat; it ends at `ends_ms`. Same
    /// at-most-once contract as [`Client::send_text`].
    pub fn send_note_reply(&mut self, peer: &str, text: &str, quoted: &str, ends_ms: u64, timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::NoteReply { text, quoted, ends_ms }, timeout)
    }

    /// Sends one place, as an encrypted text is sent. Same at-most-once contract as
    /// [`Client::send_text`].
    pub fn send_location(&mut self, peer: &str, point: Point, timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::Location(point), timeout)
    }

    pub fn media_connection(&mut self, timeout: Duration) -> Option<crate::media::Connection> {
        if !self.is_online() { return None; }
        let id = self.next_id();
        let query = prekeys::iq(&id, "w:m", "set").with_children(vec![Node::new("media_conn")]);
        let reply = self.request(&query, timeout).ok()?;
        if reply.attr_string("type").as_deref() != Some("result") { return None; }
        let conn = reply.child("media_conn")?;
        let hosts = conn.children().iter().filter(|n| n.tag == "host")
            .filter_map(|n| n.attr_string("hostname")).filter(|h| crate::media::cdn(h)).take(8).collect();
        let ttl = conn.attr_string("ttl").and_then(|seconds| seconds.parse::<u64>().ok());
        Some(crate::media::Connection { hosts, auth: conn.attr_string("auth").unwrap_or_default(), ttl })
    }

    /// Sends one reaction (`reaction.emoji` empty removes it) to the chat `peer`.
    /// Same at-most-once contract as [`Client::send_text`]; the stanza is transmitted at most once.
    pub fn send_reaction(&mut self, peer: &str, reaction: &messenger_protocol::e2ee_message::Reaction, timeout: Duration) -> SendReport {
        // The chat key names the conversation; fill it in from the peer when the caller left it out.
        let mut reaction = reaction.clone();
        name_chat(&mut reaction.key, peer);
        self.send_payload(peer, Outgoing::Reaction(&reaction), timeout)
    }

    /// Sends an edit of one message (`edit.key.id` is the target) in the chat `peer`.
    /// Same at-most-once contract as [`Client::send_text`]; the stanza is transmitted at most once and
    /// never retried. The replacement text obeys the same bounds as a send.
    pub fn send_edit(&mut self, peer: &str, edit: &messenger_protocol::e2ee_message::Edit, timeout: Duration) -> SendReport {
        let mut edit = edit.clone();
        name_chat(&mut edit.key, peer);
        self.send_payload(peer, Outgoing::Edit(&edit), timeout)
    }

    /// Unsends (revokes for everyone) one message (`revoke.key.id` is the target) in the
    /// chat `peer`. Same at-most-once contract as [`Client::send_text`]; at most one stanza.
    pub fn send_unsend(&mut self, peer: &str, revoke: &messenger_protocol::e2ee_message::Revoke, timeout: Duration) -> SendReport {
        let mut revoke = revoke.clone();
        name_chat(&mut revoke.key, peer);
        self.send_payload(peer, Outgoing::Revoke(&revoke), timeout)
    }

    /// Says that the view-once message `key` names, in the chat `peer`, was opened. Same
    /// at-most-once contract as [`Client::send_text`].
    pub fn send_played(&mut self, peer: &str, key: &messenger_protocol::e2ee_message::common::MessageKey,
        timeout: Duration) -> SendReport {
        let mut key = key.clone();
        name_chat(&mut key, peer);
        self.send_payload(peer, Outgoing::Played(&key), timeout)
    }

    /// Sets the disappearing setting of the one-to-one chat `peer`, `seconds` long or 0 for off:
    /// a message that carries the setting and nothing else. A group is refused before anything
    /// is looked up. Same at-most-once contract as [`Client::send_text`].
    pub fn send_timer(&mut self, peer: &str, seconds: u32, timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::Timer(seconds), timeout)
    }

    /// Tells the account's other devices about a deletion made here. It takes no recipient: the
    /// message is addressed to ourselves and sealed for our own other devices, so nobody else gets a
    /// copy, whatever chat `action` names. Without another device it is not sent
    /// ([`NotSentReason::NoOtherDevice`]). Same at-most-once contract as [`Client::send_text`].
    pub fn send_sync(&mut self, action: &SyncAction, timeout: Duration) -> SendReport {
        let own_user = self.device.account_id().to_string();
        self.send_payload(&own_user, Outgoing::Sync(action), timeout)
    }

    /// Whether the account has a device besides this one, as far as the last device lookup showed.
    /// `None` before one, or since a notice that our devices changed.
    pub fn other_devices(&self) -> Option<bool> {
        let this = self.device.wa_device_id();
        self.device_cache
            .get(&self.device.account_id().to_string())
            .map(|devices| devices.iter().any(|device| Some(*device) != this))
    }

    /// [`Client::other_devices`], asking the server when it is not known. Reads only.
    pub fn look_up_other_devices(&mut self, timeout: Duration) -> Option<bool> {
        if !self.is_online() { return None; }
        let own_user = self.device.account_id().to_string();
        // A failure leaves it unknown.
        let _ = self.lookup_devices(&[own_user], false, timeout);
        self.other_devices()
    }

    /// Learns the devices of `peer`, named as in [`Client::send_text`], and our own, so that the next
    /// message there does not wait for them. Reads only: no session is started and no key is taken.
    pub fn look_up_recipients(&mut self, peer: &str, timeout: Duration) -> bool {
        let Some(chat) = group::chat(peer).filter(|_| self.is_online()) else { return false };
        let own_user = self.device.account_id().to_string();
        let in_group = chat.server == GROUP_SERVER;
        let users = if in_group {
            match self.group_members(&chat, timeout) {
                Ok(members) if members.contains(&own_user) => members,
                _ => return false,
            }
        } else {
            let mut users = vec![chat.user.clone()];
            if chat.user != own_user { users.push(own_user); }
            users
        };
        self.lookup_devices(&users, in_group, timeout).is_ok()
    }

    /// Makes the sends inside `send` state `timer` beside their content. Reactions, edits and
    /// unsends never state it. `None` leaves every byte as without this call.
    pub fn timed<R>(&mut self, timer: Option<Disappearing>, send: impl FnOnce(&mut Self) -> R) -> R {
        self.timer = timer;
        let result = send(self);
        self.timer = None;
        result
    }

    /// Whether the next message sent says it was passed on from another. Texts and files only.
    pub fn mark_next_forwarded(&mut self, forwarded: bool) { self.forwarded = forwarded; }

    /// The message, and who wrote it, that the next file or place sent replies to. Texts name theirs
    /// themselves.
    pub fn quote_next(&mut self, quoted: Option<(String, String)>) { self.quoted = quoted; }

    /// The ID the next message goes out with, for one that is tried again. Whoever has it already knows it by
    /// that ID, so that it stands in the chat once however often it is sent.
    pub fn name_next(&mut self, id: Option<u64>) { self.named = id; }

    /// A link with its card, and the message with its author that it replies to.
    pub fn send_linked(&mut self, peer: &str, card: &Share, reply: Option<(&str, &str)>, timeout: Duration)
        -> SendReport {
        self.send_payload(peer, Outgoing::Linked { card, reply }, timeout)
    }

    pub fn send_media(&mut self, peer: &str, media: &messenger_protocol::e2ee_message::MediaStub, timeout: Duration) -> SendReport {
        self.send_payload(peer, Outgoing::Media(media), timeout)
    }

    fn send_payload(&mut self, peer: &str, operation: Outgoing<'_>, timeout: Duration) -> SendReport {
        let message_id = self.named.take().unwrap_or_else(|| self.next_otid()).to_string();
        self.last_send_detail.clear();
        let outcome = self.send_inner(&message_id, peer, operation, timeout);
        match &outcome {
            SendOutcome::Confirmed(_) => self.diag.sends_confirmed += 1,
            SendOutcome::Rejected { .. } => self.diag.sends_rejected += 1,
            SendOutcome::Unconfirmed(_) => self.diag.sends_unconfirmed += 1,
            SendOutcome::NotSent(_) => self.diag.sends_not_sent += 1,
        }
        SendReport {
            message_id,
            outcome,
        }
    }

    fn next_otid(&mut self) -> u64 {
        let counter = self.otid_counter;
        self.otid_counter = (counter + 1) & OTID_COUNTER_MASK as u32;
        otid(unix_millis(), counter)
    }

    fn send_inner(
        &mut self,
        id: &str,
        peer: &str,
        operation: Outgoing<'_>,
        timeout: Duration,
    ) -> SendOutcome {
        let prepared = match self.prepare_send(id, peer, operation, timeout) {
            Ok(prepared) => prepared,
            Err(reason) => {
                self.diag.fail(ErrorCode::with_detail(
                    ErrorKind::Send,
                    reason.code(),
                ));
                return SendOutcome::NotSent(reason);
            }
        };

        // What was taken back must not be handed out again.
        if let Some(target) = &prepared.revokes {
            self.device.forget_sent(&prepared.chat, target);
        }
        self.device.keep_sent(prepared.kept.clone());
        // Durable before the stanza can leave: a crash after this point may
        // lose an ack, never a ratchet step.
        if self.persist().is_err() {
            self.storage_failed();
            return SendOutcome::NotSent(NotSentReason::Storage);
        }

        // Last point at which "not sent" is true. `send` only queues; once it
        // returns Ok the bytes may reach the wire at any moment.
        self.reply_wait = Some(ReplyWait::new("ack", id));
        if self.send(&prepared.stanza).is_err() {
            self.reply_wait = None;
            self.device.forget_sent(&prepared.chat, id);
            return SendOutcome::NotSent(NotSentReason::TransmitFailed);
        }
        self.diag.sends_transmitted += 1;
        self.settle();

        let deadline = Instant::now() + timeout;
        let outcome = loop {
            if let Some(ack) = self.reply_wait.as_mut().and_then(|w| w.reply.take()) {
                let outcome = self.ack_outcome(&ack, &prepared);
                if matches!(outcome, SendOutcome::Rejected { .. }) {
                    self.device.forget_sent(&prepared.chat, id);
                }
                break outcome;
            }
            if self.diag.phase() == Phase::Closed {
                break SendOutcome::Unconfirmed(UnconfirmedReason::ConnectionClosed);
            }
            let now = Instant::now();
            if now >= deadline {
                break SendOutcome::Unconfirmed(UnconfirmedReason::TimedOut);
            }
            self.step(self.config.poll_interval.min(deadline - now));
        };
        self.reply_wait = None;
        // Our saved copy counts from the server's time, which can be the earlier one. The kept
        // copy must not outlive it.
        if let (SendOutcome::Confirmed(confirmation), Some(keep)) = (&outcome, prepared.keep_ms)
            && let Some(sent) = confirmation.server_time
            && self.device.expire_sent_by(&prepared.chat, id, sent.saturating_mul(1000).saturating_add(keep))
            && self.persist().is_err()
        {
            self.storage_failed();
        }
        outcome
    }

    fn ack_outcome(&mut self, ack: &Node, prepared: &Prepared) -> SendOutcome {
        if let Some(error) = ack.attr_string("error") {
            // The device list may be why; look again next time. Never resend.
            self.forget_devices(prepared);
            return SendOutcome::Rejected {
                code: error.parse().ok(),
            };
        }
        let devices_stale = ack
            .attr_string("phash")
            .is_some_and(|phash| phash != prepared.phash);
        if devices_stale {
            self.forget_devices(prepared);
        }
        SendOutcome::Confirmed(Confirmation {
            server_time: ack.attr_string("t").and_then(|t| t.parse().ok()),
            server_id: ack.attr_string("server_id"),
            devices_stale,
        })
    }

    fn forget_devices(&mut self, prepared: &Prepared) {
        for user in &prepared.users {
            self.device_cache.remove(user);
        }
        if let Some(group) = &prepared.group {
            self.group_changed(group);
        }
    }

    /// Sends `request` and waits for the `<iq>` with the same id. Only for
    /// lookups, never for the message.
    fn request(&mut self, request: &Node, timeout: Duration) -> Result<Node, WaitError> {
        let id = request.attr_string("id").unwrap_or_default();
        self.reply_wait = Some(ReplyWait::new("iq", &id));
        if self.send(request).is_err() {
            self.reply_wait = None;
            return Err(WaitError::Send);
        }
        self.settle();
        let deadline = Instant::now() + timeout;
        let result = loop {
            if let Some(reply) = self.reply_wait.as_mut().and_then(|w| w.reply.take()) {
                break Ok(reply);
            }
            if self.diag.phase() == Phase::Closed {
                break Err(WaitError::Closed);
            }
            let now = Instant::now();
            if now >= deadline {
                break Err(WaitError::TimedOut);
            }
            self.step(self.config.poll_interval.min(deadline - now));
        };
        self.reply_wait = None;
        result
    }

    /// The device ids of `users`, from the cache or one query. With `skip_unknown`
    /// an account the server cannot answer for is left out instead of failing.
    fn lookup_devices(
        &mut self,
        users: &[String],
        skip_unknown: bool,
        timeout: Duration,
    ) -> Result<(), NotSentReason> {
        let missing: Vec<Jid> = users
            .iter()
            .filter(|user| !self.device_cache.contains_key(*user))
            .map(|user| Jid::new(user.clone(), MESSENGER_SERVER))
            .collect();
        for batch in missing.chunks(DEVICE_QUERY_BATCH) {
            let id = self.next_id();
            let reply = self
                .request(&devices_query(&id, batch), timeout)
                .map_err(|e| match e {
                    WaitError::Closed | WaitError::Send => NotSentReason::ConnectionClosed,
                    WaitError::TimedOut => NotSentReason::DeviceLookupTimedOut,
                })?;
            if let Some(IqOutcome::Error { code }) = prekeys::iq_outcome(&reply) {
                return Err(NotSentReason::DeviceLookupFailed { code });
            }
            for entry in parse_devices_reply(&reply) {
                match entry.devices {
                    Ok(devices) => {
                        self.device_cache.insert(entry.user, devices);
                    }
                    Err(_) if skip_unknown => {}
                    Err(code) => return Err(NotSentReason::DeviceLookupFailed { code }),
                }
            }
        }
        Ok(())
    }

    /// The accounts in `group`, from the cache or one query.
    fn group_members(&mut self, group: &Jid, timeout: Duration) -> Result<Vec<String>, NotSentReason> {
        let name = group.to_string();
        if let Some(members) = self.group_cache.get(&name) {
            return Ok(members.clone());
        }
        let id = self.next_id();
        let reply = self
            .request(&group::members_query(&id, group), timeout)
            .map_err(|e| match e {
                WaitError::Closed | WaitError::Send => NotSentReason::ConnectionClosed,
                WaitError::TimedOut => NotSentReason::GroupLookupTimedOut,
            })?;
        if let Some(IqOutcome::Error { code }) = prekeys::iq_outcome(&reply) {
            return Err(NotSentReason::GroupLookupFailed { code });
        }
        let members = group::parse_members(&reply, group)
            .ok_or(NotSentReason::GroupLookupFailed { code: None })?;
        // Someone who holds our key is gone, whether or not anything told us.
        if self.device.sender_key_holder_gone(&name, &members)
            && self.device.mark_group_changed(&name)
            && self.persist().is_err()
        {
            self.storage_failed();
            return Err(NotSentReason::Storage);
        }
        self.group_cache.insert(name, members.clone());
        Ok(members)
    }

    /// The group's members may have changed, someone possibly gone: the next message reads the
    /// list again and takes a new sender key. False when that could not be stored, which
    /// closes the client.
    pub fn group_changed(&mut self, group: &str) -> bool {
        self.group_cache.remove(group);
        if self.device.mark_group_changed(group) && self.persist().is_err() {
            self.storage_failed();
            return false;
        }
        true
    }

    /// Someone may have joined: the next message reads the member list again.
    pub fn forget_group(&mut self, group: &str) {
        self.group_cache.remove(group);
    }

    /// Adds or removes people, or leaves. One request, never repeated: a lost connection or a
    /// missing answer is [`GroupChanged::Unconfirmed`]. Whatever the answer, the next message
    /// reads the members again and takes a new sender key.
    pub fn change_group(&mut self, group: &str, change: &GroupChange, timeout: Duration) -> GroupChanged {
        let own_user = self.device.account_id().to_string();
        let chat = group::chat(group).filter(|chat| chat.server == GROUP_SERVER);
        let Some(chat) = chat.filter(|_| self.is_online() && change.valid(&own_user)) else {
            return GroupChanged::NotSent;
        };
        // Stored before the request can leave: it may take effect and never be answered.
        if !self.group_changed(&chat.to_string()) {
            return GroupChanged::NotSent;
        }
        let id = self.next_id();
        match self.request(&group::change_request(&id, &chat, change), timeout) {
            Ok(reply) => group::read_change_answer(&reply, change),
            Err(WaitError::Send) => GroupChanged::NotSent,
            Err(WaitError::Closed | WaitError::TimedOut) => GroupChanged::Unconfirmed,
        }
    }

    /// Every device that gets a copy: the other people's, and our own others.
    fn audience(&mut self, chat: &Jid, own_user: &str, own_device: u16, timeout: Duration) -> Result<Audience, NotSentReason> {
        let in_group = chat.server == GROUP_SERVER;
        let users = if in_group {
            let members = self.group_members(chat, timeout)?;
            if !members.iter().any(|m| m == own_user) {
                return Err(NotSentReason::NotInGroup);
            }
            members
        } else {
            // The chat with ourselves: our own other devices and nobody else.
            let mut users = vec![chat.user.clone()];
            if chat.user != own_user { users.push(own_user.to_owned()); }
            users
        };
        self.lookup_devices(&users, in_group, timeout)?;
        let this = Jid::messenger(own_user, own_device);
        let targets: Vec<Jid> = users
            .iter()
            .flat_map(|user| {
                let devices = self.device_cache.get(user).map_or(&[][..], Vec::as_slice);
                devices.iter().map(|device| Jid::messenger(user.clone(), *device))
            })
            .filter(|jid| *jid != this)
            .collect();
        // Our own devices alone are no audience for anyone else's chat; for the chat with
        // ourselves they are the whole audience, and none of them is a clear refusal.
        let to_self = !in_group && chat.user == own_user;
        if to_self && targets.is_empty() {
            return Err(NotSentReason::NoOtherDevice);
        }
        if !to_self && targets.iter().all(|jid| jid.user == own_user) {
            return Err(NotSentReason::NoDevices);
        }
        // The server's view of the participants includes our own device.
        let mut everyone = targets.clone();
        everyone.push(this);
        Ok(Audience { users, everyone, targets })
    }

    /// Seals one plaintext per target; `plaintext` is told whether the device is our own.
    fn seal_for(
        &mut self,
        targets: &[Jid],
        own_user: &str,
        plaintext: impl Fn(bool) -> Result<Vec<u8>, EncodeError>,
    ) -> Result<Vec<DeviceCiphertext>, NotSentReason> {
        let mut ciphertexts = Vec::with_capacity(targets.len());
        for jid in targets {
            let own_device = jid.user == own_user;
            let transport = zeroize::Zeroizing::new(plaintext(own_device).map_err(|_| NotSentReason::EncryptFailed)?);
            let mut stores = self.device.stores();
            let sealed = session::encrypt(&address_of(jid), &transport, &mut stores.sessions, &stores.identities)
                .map_err(|e| match e {
                    SignalError::UntrustedIdentity => NotSentReason::IdentityChanged { own_device },
                    _ => NotSentReason::EncryptFailed,
                })?;
            ciphertexts.push(DeviceCiphertext {
                device: jid.clone(),
                enc_type: sealed.enc_type(),
                bytes: sealed.serialize(),
            });
        }
        Ok(ciphertexts)
    }

    /// Seals a group message once with our sender key, and that key for every
    /// device in a pairwise session. The key is handed out with each message, as
    /// the public client does, so a device that missed one is not left behind.
    /// It is replaced first when the members may have changed or a device that holds it is no
    /// longer listed. Also returns the message's number.
    fn seal_group(
        &mut self,
        id: &str,
        chat: &Jid,
        application: &[u8],
        audience: &Audience,
        own_user: &str,
        own_device: u16,
    ) -> Result<(Vec<DeviceCiphertext>, Vec<u8>, u64), NotSentReason> {
        let failed = |_| NotSentReason::EncryptFailed;
        let group = chat.to_string();
        let session = GroupSession::new(group.clone(), address_of(&Jid::messenger(own_user, own_device)));
        let present: BTreeSet<String> = audience.everyone.iter().map(ToString::to_string).collect();
        if self.device.sender_key_outlived(&group, &present) {
            // Kept even if sealing fails below: the new key must not go to an old holder.
            self.device.mark_group_changed(&group);
        }
        let fresh = self.device.is_group_changed(&group);
        let distribution = {
            let mut stores = self.device.stores();
            if fresh {
                session.rotate_sender_key(&mut stores.sender_keys, &mut OsRng)
            } else {
                session.create_distribution_message(&mut stores.sender_keys, &mut OsRng)
            }
            .map_err(failed)?
        };
        let distribution = zeroize::Zeroizing::new(distribution.serialize());
        let ciphertexts = self.seal_for(&audience.targets, own_user, |own| {
            encode_distribution_transport(&group, &distribution, random_padding_len(&mut OsRng), own.then_some(group.as_str()))
        })?;
        let plaintext = encode_group_transport(application, random_padding_len(&mut OsRng), id)
            .map_err(|_| NotSentReason::EncryptFailed)?;
        let sealed = session
            .encrypt(&mut self.device.stores().sender_keys, &plaintext, &mut OsRng)
            .map_err(failed)?;
        let devices: Vec<String> = audience.targets.iter().map(ToString::to_string).collect();
        let number = self.device.note_group_message(&group, &devices, fresh);
        Ok((ciphertexts, sealed.serialized().to_vec(), number))
    }

    /// Everything up to the stanza: validation, devices, sessions, ciphertexts.
    fn prepare_send(
        &mut self,
        id: &str,
        peer: &str,
        operation: Outgoing<'_>,
        timeout: Duration,
    ) -> Result<Prepared, NotSentReason> {
        let forwarded = std::mem::take(&mut self.forwarded);
        let quoted = self.quoted.take();
        let quoted = quoted.as_ref().map(|(target, author)| (target.as_str(), author.as_str()));
        if !self.is_online() {
            return Err(NotSentReason::NotOnline);
        }
        let own_user = self.device.account_id().to_string();
        let (Some(own_device), Some(chat)) = (
            self.device.wa_device_id(),
            group::chat(peer),
        ) else {
            return Err(NotSentReason::InvalidRecipient);
        };
        let in_group = chat.server == GROUP_SERVER;

        let franking_key = random_franking_key(&mut OsRng);
        // Content only; see `timed`.
        let timer = self.timer.filter(|_| matches!(operation,
            Outgoing::Text(_) | Outgoing::Linked { .. } | Outgoing::Reply { .. } | Outgoing::Mention { .. } | Outgoing::Media(_)
            | Outgoing::Location(_) | Outgoing::Bump(_) | Outgoing::NoteReply { .. }));
        let setting = timer.as_ref().map(|timer| &timer.setting);
        let application = match operation {
            Outgoing::Media(_) | Outgoing::Location(_) if !in_group
                && quoted.is_some_and(|(_, author)| author != own_user && author != chat.user) =>
                return Err(NotSentReason::InvalidRecipient),
            Outgoing::Text(text) if forwarded => encode_forwarded_text(text, &franking_key, setting),
            Outgoing::Media(stub) if forwarded => encode_forwarded_media(stub, &franking_key, setting),
            Outgoing::Media(stub) if let Some((target, author)) = quoted => encode_media_reply(stub, target, author, &franking_key, setting),
            Outgoing::Text(text) => encode_text_application(text, &franking_key, setting),
            Outgoing::Linked { reply: Some((_, author)), .. } if !in_group && author != own_user && author != chat.user =>
                return Err(NotSentReason::InvalidRecipient),
            Outgoing::Linked { card, reply } => encode_link_application(card, reply, &franking_key, setting),
            Outgoing::Reply { author, .. } if !in_group && author != own_user && author != chat.user =>
                return Err(NotSentReason::InvalidRecipient),
            Outgoing::Reply { text, target, author } => encode_reply_application(text, target, author, &franking_key, setting),
            // Members are mentioned in groups only; a one-to-one stays plain text.
            Outgoing::Mention { .. } if !in_group => return Err(NotSentReason::InvalidRecipient),
            Outgoing::Mention { text, mentions, reply } => encode_mention_application(text, mentions, reply, &franking_key, setting),
            Outgoing::Media(stub) => messenger_protocol::e2ee_message::encode::encode_media_application(stub, &franking_key, setting),
            Outgoing::Played(key) => messenger_protocol::e2ee_message::encode::encode_played_application(
                key, unix_millis(), &franking_key),
            Outgoing::Bump(key) => messenger_protocol::e2ee_message::encode::encode_bump_application(key, &franking_key, setting),
            Outgoing::NoteReply { .. } if in_group => return Err(NotSentReason::InvalidRecipient),
            Outgoing::NoteReply { text, quoted, ends_ms } => messenger_protocol::e2ee_message::encode::encode_note_reply_application(
                text, quoted, ends_ms, &franking_key, setting),
            Outgoing::Location(point) => encode_location_application(point, &franking_key, setting, quoted),
            Outgoing::Reaction(reaction) => encode_reaction_application(reaction, &franking_key),
            Outgoing::Edit(edit) => encode_edit_application(edit, &franking_key),
            Outgoing::Revoke(revoke) => encode_revoke_application(revoke, &franking_key),
            Outgoing::Timer(_) if in_group => return Err(NotSentReason::InvalidRecipient),
            Outgoing::Timer(seconds) => encode_timer_application(seconds, &franking_key),
            // Never anywhere but to ourselves, however it was asked for.
            Outgoing::Sync(_) if in_group || chat.user != own_user => return Err(NotSentReason::InvalidRecipient),
            Outgoing::Sync(action) => encode_sync_application(action, &franking_key),
        }.map_err(|e| match e {
            EncodeError::EmptyText | EncodeError::TextTooLong { .. }
            | EncodeError::EmptyTarget | EncodeError::ReactionTooLong { .. }
            | EncodeError::InvalidMention | EncodeError::TimerTooLong { .. } => NotSentReason::InvalidText,
            _ => NotSentReason::EncryptFailed,
        })?;
        let tag = franking_tag(&franking_key, &application);

        let mut audience = self.audience(&chat, &own_user, own_device, timeout)?;
        let phash = participant_hash(&audience.everyone);

        // Sessions for devices we have none with.
        let missing: Vec<Jid> = audience
            .targets
            .iter()
            .filter(|jid| !self.device.has_session(&address_of(jid)))
            .cloned()
            .collect();
        if !missing.is_empty() {
            self.start_sessions(&missing, &own_user, in_group, timeout)?;
        }
        if in_group {
            // One member's dead device must not silence the group. It gets no
            // key and cannot read the message; everyone else can.
            let before = audience.targets.len();
            let device = &self.device;
            audience.targets.retain(|jid| device.has_session(&address_of(jid)));
            if audience.targets.iter().all(|jid| jid.user == own_user) {
                return Err(NotSentReason::BundleUnavailable);
            }
            let skipped = before - audience.targets.len();
            if skipped > 0 {
                self.last_send_detail = vec![format!("group: {skipped} of {before} devices had no usable keys")];
            }
        }

        // A change can be reported while the lookups above wait. The list just used is then old.
        if in_group && !self.group_cache.contains_key(&chat.to_string()) {
            return Err(NotSentReason::GroupLookupFailed { code: None });
        }

        let mut group_message = 0;
        let (ciphertexts, shared) = if in_group {
            let (ciphertexts, bytes, number) = self.seal_group(id, &chat, &application, &audience, &own_user, own_device)?;
            group_message = number;
            (ciphertexts, Some(GroupCiphertext { phash: phash.clone(), bytes }))
        } else {
            let destination = chat.to_string();
            let ciphertexts = self.seal_for(&audience.targets, &own_user, |own| {
                encode_transport(&application, random_padding_len(&mut OsRng), own.then_some(destination.as_str()))
            })?;
            (ciphertexts, None)
        };

        let mut request_id = [0u8; REQUEST_ID_LEN];
        OsRng.fill_bytes(&mut request_id);
        Ok(Prepared {
            stanza: content_stanza(id, &chat, &ciphertexts, &tag, &request_id, operation.attrs(), shared.as_ref()),
            users: audience.users,
            group: in_group.then(|| chat.to_string()),
            phash,
            kept: SentMessage::new(id, &chat, &audience.targets, operation.attrs(), &application, &tag)
                .numbered(group_message)
                .expiring(timer.map(|timer| unix_millis().saturating_add(timer.keep_ms))),
            keep_ms: timer.map(|timer| timer.keep_ms),
            revokes: match operation {
                Outgoing::Revoke(revoke) => revoke.key.id.clone(),
                _ => None,
            },
            chat: chat.to_string(),
        })
    }

    /// Fetches bundles for `devices` and starts a session with each. Any failure
    /// means no send, except that with `skip_unusable` a device without a valid
    /// bundle is passed over and simply has no session afterwards. A changed
    /// identity always stops the send.
    fn start_sessions(
        &mut self,
        devices: &[Jid],
        own_user: &str,
        skip_unusable: bool,
        timeout: Duration,
    ) -> Result<(), NotSentReason> {
        let id = self.next_id();
        let reply = self
            .request(&keys_query(&id, devices), timeout)
            .map_err(|e| match e {
                WaitError::Closed | WaitError::Send => NotSentReason::ConnectionClosed,
                WaitError::TimedOut => NotSentReason::BundleTimedOut,
            })?;
        if matches!(prekeys::iq_outcome(&reply), Some(IqOutcome::Error { .. })) {
            self.last_send_detail = keys_reply_outline(&reply, devices, own_user);
            return Err(NotSentReason::BundleUnavailable);
        }
        let mut bundles = parse_keys_reply(&reply);
        for jid in devices {
            let found = bundles.iter().position(|(answered, _)| answered == jid).map(|at| bundles.swap_remove(at).1);
            let bundle = match found {
                Some(Ok(bundle)) => bundle,
                _ if skip_unusable => continue,
                other => {
                    self.last_send_detail = keys_reply_outline(&reply, devices, own_user);
                    if let Some(Err(error)) = other {
                        self.last_send_detail.push(format!("keys: unusable entry: {error:?}"));
                    }
                    return Err(NotSentReason::BundleUnavailable);
                }
            };
            let mut stores = self.device.stores();
            match session::process_pre_key_bundle(
                &address_of(jid),
                &bundle,
                &mut stores.sessions,
                &mut stores.identities,
                &mut OsRng,
            ) {
                Ok(_) => {}
                Err(SignalError::UntrustedIdentity) => {
                    return Err(NotSentReason::IdentityChanged { own_device: jid.user == own_user });
                }
                Err(_) if skip_unusable => {}
                Err(other) => {
                    self.last_send_detail = vec![format!("keys: session setup failed: {other:?}")];
                    return Err(NotSentReason::BadBundle);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_wait_takes_only_its_own_answer() {
        let mut wait = ReplyWait::new("ack", "55");
        let ack = |id: &str, class: &str| Node::new("ack").with_attr("id", id).with_attr("class", class);
        assert!(!wait.offer(&ack("56", "message")));
        assert!(!wait.offer(&ack("55", "receipt")));
        assert!(!wait.offer(&Node::new("iq").with_attr("id", "55")));
        assert!(wait.offer(&ack("55", "message")));
        assert!(!wait.offer(&ack("55", "message")), "only the first answer is taken");
    }
}
