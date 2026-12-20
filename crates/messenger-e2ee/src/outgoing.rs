//! The client side of sending: device lookup, session setup, per-device
//! encryption, the stanza and the ack wait. See [`crate::send`] for the
//! outcome types and the at-most-once contract.

use crate::{
    client::Client,
    device::address_of,
    diagnostics::{ErrorCode, ErrorKind, Phase},
    jid::{Jid, MESSENGER_SERVER},
    node::Node,
    prekeys::{self, IqOutcome},
    send::{
        Confirmation, DEVICE_QUERY_BATCH, DeviceCiphertext, NotSentReason, OTID_COUNTER_MASK,
        REQUEST_ID_LEN, SendOutcome, SendReport, UnconfirmedReason, content_type_stanza, devices_query,
        franking_tag, keys_query, keys_reply_outline, reaction_stanza, typed_stanza, otid,
        parse_devices_reply, parse_keys_reply, participant_hash,
    },
};
use messenger_protocol::{
    connector::Transport,
    e2ee_message::{
        EncodeError, encode::{random_franking_key, random_padding_len}, encode_edit_application,
        encode_reaction_application, encode_revoke_application, encode_text_application, encode_transport,
    },
};
use messenger_signal::{SignalError, session};
use rand::{RngCore, rngs::OsRng};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(0))
}

/// Everything prepared for transmission.
struct Prepared {
    stanza: Node,
    peer_user: String,
    own_user: String,
    phash: String,
}

impl<T: Transport> Client<T> {
    /// Why the last send stopped at the key fetch, as content-free lines; empty otherwise.
    pub fn last_send_detail(&self) -> &[String] {
        &self.last_send_detail
    }

    /// Sends `text` to the one-to-one chat with account `peer` (a decimal
    /// account id) and waits up to `timeout` for each answer it needs.
    ///
    /// Blocking and serial: this is the only send in progress, and incoming
    /// stanzas are processed while it waits (their events come out of the
    /// next [`Client::pump`]). See the module documentation for the
    /// at-most-once guarantee; the stanza is transmitted at most once.
    pub fn send_text(&mut self, peer: &str, text: &str, timeout: Duration) -> SendReport {
        self.send_content(peer, text, None, timeout)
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
        Some(crate::media::Connection { hosts, auth: conn.attr_string("auth").unwrap_or_default() })
    }

    /// Sends one reaction (`reaction.emoji` empty removes it) to the one-to-one chat with `peer`.
    /// Same at-most-once contract as [`Client::send_text`]; the stanza is transmitted at most once.
    pub fn send_reaction(&mut self, peer: &str, reaction: &messenger_protocol::e2ee_message::Reaction, timeout: Duration) -> SendReport {
        // The chat key names the conversation; fill it in from the peer when the caller left it out.
        let mut reaction = reaction.clone();
        if reaction.key.remote_jid.is_none() { reaction.key.remote_jid = Some(Jid::new(peer, MESSENGER_SERVER).to_string()); }
        self.send_payload(peer, "", None, Some(&reaction), None, None, timeout)
    }

    /// Sends an edit of one message (`edit.key.id` is the target) in the one-to-one chat with `peer`.
    /// Same at-most-once contract as [`Client::send_text`]; the stanza is transmitted at most once and
    /// never retried. The replacement text obeys the same bounds as a send.
    pub fn send_edit(&mut self, peer: &str, edit: &messenger_protocol::e2ee_message::Edit, timeout: Duration) -> SendReport {
        let mut edit = edit.clone();
        if edit.key.remote_jid.is_none() { edit.key.remote_jid = Some(Jid::new(peer, MESSENGER_SERVER).to_string()); }
        self.send_payload(peer, "", None, None, Some(&edit), None, timeout)
    }

    /// Unsends (revokes for everyone) one message (`revoke.key.id` is the target) in the one-to-one
    /// chat with `peer`. Same at-most-once contract as [`Client::send_text`]; at most one stanza.
    pub fn send_unsend(&mut self, peer: &str, revoke: &messenger_protocol::e2ee_message::Revoke, timeout: Duration) -> SendReport {
        let mut revoke = revoke.clone();
        if revoke.key.remote_jid.is_none() { revoke.key.remote_jid = Some(Jid::new(peer, MESSENGER_SERVER).to_string()); }
        self.send_payload(peer, "", None, None, None, Some(&revoke), timeout)
    }

    pub fn send_media(&mut self, peer: &str, media: &messenger_protocol::e2ee_message::MediaStub, timeout: Duration) -> SendReport {
        self.send_content(peer, "", Some(media), timeout)
    }

    fn send_content(&mut self, peer: &str, text: &str, media: Option<&messenger_protocol::e2ee_message::MediaStub>, timeout: Duration) -> SendReport {
        self.send_payload(peer, text, media, None, None, None, timeout)
    }

    fn send_payload(&mut self, peer: &str, text: &str, media: Option<&messenger_protocol::e2ee_message::MediaStub>,
        reaction: Option<&messenger_protocol::e2ee_message::Reaction>,
        edit: Option<&messenger_protocol::e2ee_message::Edit>,
        revoke: Option<&messenger_protocol::e2ee_message::Revoke>,
        timeout: Duration) -> SendReport {
        let message_id = self.next_otid().to_string();
        self.last_send_detail.clear();
        let outcome = self.send_inner(&message_id, peer, text, media, reaction, edit, revoke, timeout);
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
        text: &str,
        media: Option<&messenger_protocol::e2ee_message::MediaStub>,
        reaction: Option<&messenger_protocol::e2ee_message::Reaction>,
        edit: Option<&messenger_protocol::e2ee_message::Edit>,
        revoke: Option<&messenger_protocol::e2ee_message::Revoke>,
        timeout: Duration,
    ) -> SendOutcome {
        let prepared = match self.prepare_send(id, peer, text, media, reaction, edit, revoke, timeout) {
            Ok(prepared) => prepared,
            Err(reason) => {
                self.diag.fail(ErrorCode::with_detail(
                    ErrorKind::Send,
                    reason.code(),
                ));
                return SendOutcome::NotSent(reason);
            }
        };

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
            return SendOutcome::NotSent(NotSentReason::TransmitFailed);
        }
        self.diag.sends_transmitted += 1;
        self.settle();

        let deadline = Instant::now() + timeout;
        let outcome = loop {
            if let Some(ack) = self.reply_wait.as_mut().and_then(|w| w.reply.take()) {
                break self.ack_outcome(&ack, &prepared);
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
        self.device_cache.remove(&prepared.peer_user);
        self.device_cache.remove(&prepared.own_user);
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

    /// The device ids of `users`, from the cache or one query.
    fn lookup_devices(
        &mut self,
        users: &[String],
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
                if let Ok(devices) = entry.devices {
                    self.device_cache.insert(entry.user, devices);
                } else if let Err(code) = entry.devices {
                    return Err(NotSentReason::DeviceLookupFailed { code });
                }
            }
        }
        Ok(())
    }

    /// Everything up to the stanza: validation, devices, sessions, ciphertexts.
    fn prepare_send(
        &mut self,
        id: &str,
        peer: &str,
        text: &str,
        media: Option<&messenger_protocol::e2ee_message::MediaStub>,
        reaction: Option<&messenger_protocol::e2ee_message::Reaction>,
        edit: Option<&messenger_protocol::e2ee_message::Edit>,
        revoke: Option<&messenger_protocol::e2ee_message::Revoke>,
        timeout: Duration,
    ) -> Result<Prepared, NotSentReason> {
        if !self.is_online() {
            return Err(NotSentReason::NotOnline);
        }
        let own_user = self.device.account_id().to_string();
        let (Some(own_device), true) = (
            self.device.wa_device_id(),
            !peer.is_empty()
                && peer.bytes().all(|b| b.is_ascii_digit())
                && peer != own_user,
        ) else {
            return Err(NotSentReason::InvalidRecipient);
        };
        let peer_jid = Jid::new(peer, MESSENGER_SERVER);

        let franking_key = random_franking_key(&mut OsRng);
        // Exactly one content is carried. A reaction, edit or unsend targets an existing message;
        // text and media are the plain sends. Any other combination is refused before anything leaves.
        let application = match (media, reaction, edit, revoke) {
            (None, None, None, None) => encode_text_application(text, &franking_key),
            (Some(stub), None, None, None) => messenger_protocol::e2ee_message::encode::encode_media_application(stub, &franking_key),
            (None, Some(reaction), None, None) => encode_reaction_application(reaction, &franking_key),
            (None, None, Some(edit), None) => encode_edit_application(edit, &franking_key),
            (None, None, None, Some(revoke)) => encode_revoke_application(revoke, &franking_key),
            _ => return Err(NotSentReason::InvalidText),
        }.map_err(|e| match e {
            EncodeError::EmptyText | EncodeError::TextTooLong { .. }
            | EncodeError::EmptyTarget | EncodeError::ReactionTooLong { .. } => NotSentReason::InvalidText,
            _ => NotSentReason::EncryptFailed,
        })?;
        let tag = franking_tag(&franking_key, &application);

        // Who gets a copy: the peer's devices and our own other devices.
        self.lookup_devices(&[peer.to_owned(), own_user.clone()], timeout)?;
        let peer_devices = self.device_cache.get(peer).cloned().unwrap_or_default();
        let own_devices = self.device_cache.get(&own_user).cloned().unwrap_or_default();
        if peer_devices.is_empty() {
            return Err(NotSentReason::NoDevices);
        }
        let targets: Vec<Jid> = peer_devices
            .iter()
            .map(|d| Jid::messenger(peer, *d))
            .chain(
                own_devices
                    .iter()
                    .filter(|d| **d != own_device)
                    .map(|d| Jid::messenger(own_user.clone(), *d)),
            )
            .collect();
        // The server's view of the participants includes our own device.
        let mut everyone = targets.clone();
        everyone.push(Jid::messenger(own_user.clone(), own_device));
        let phash = participant_hash(&everyone);

        // Sessions for devices we have none with.
        let missing: Vec<Jid> = targets
            .iter()
            .filter(|jid| !self.device.has_session(&address_of(jid)))
            .cloned()
            .collect();
        if !missing.is_empty() {
            self.start_sessions(&missing, &own_user, timeout)?;
        }

        // Per-device ciphertexts.
        let dsm_destination = peer_jid.to_string();
        let mut ciphertexts = Vec::with_capacity(targets.len());
        for jid in &targets {
            let own_device_copy = jid.user == own_user;
            let transport = encode_transport(
                &application,
                random_padding_len(&mut OsRng),
                own_device_copy.then_some(dsm_destination.as_str()),
            )
            .map_err(|_| NotSentReason::EncryptFailed)?;
            let address = address_of(jid);
            let mut stores = self.device.stores();
            let sealed = session::encrypt(
                &address,
                &transport,
                &mut stores.sessions,
                &stores.identities,
            )
            .map_err(|e| match e {
                SignalError::UntrustedIdentity => NotSentReason::IdentityChanged {
                    own_device: own_device_copy,
                },
                _ => NotSentReason::EncryptFailed,
            })?;
            ciphertexts.push(DeviceCiphertext {
                device: jid.clone(),
                enc_type: sealed.enc_type(),
                bytes: sealed.serialize(),
            });
        }

        let mut request_id = [0u8; REQUEST_ID_LEN];
        OsRng.fill_bytes(&mut request_id);
        let media_type = media.and_then(|m| m.kind).map(crate::media::label);
        let stanza = if reaction.is_some() {
            reaction_stanza(id, &peer_jid, &ciphertexts, &tag, &request_id)
        } else if edit.is_some() {
            content_type_stanza(id, &peer_jid, &ciphertexts, &tag, &request_id, "edit")
        } else if revoke.is_some() {
            content_type_stanza(id, &peer_jid, &ciphertexts, &tag, &request_id, "revoke")
        } else {
            typed_stanza(id, &peer_jid, &ciphertexts, &tag, &request_id, media_type)
        };
        Ok(Prepared {
            stanza,
            peer_user: peer.to_owned(),
            own_user,
            phash,
        })
    }

    /// Fetches bundles for `devices` and starts a session with each. All or
    /// nothing as far as the caller is concerned: any failure means no send.
    fn start_sessions(
        &mut self,
        devices: &[Jid],
        own_user: &str,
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
            let Some(position) = bundles.iter().position(|(answered, _)| answered == jid) else {
                self.last_send_detail = keys_reply_outline(&reply, devices, own_user);
                return Err(NotSentReason::BundleUnavailable);
            };
            let (_, bundle) = bundles.swap_remove(position);
            let bundle = match bundle {
                Ok(bundle) => bundle,
                Err(error) => {
                    self.last_send_detail = keys_reply_outline(&reply, devices, own_user);
                    self.last_send_detail.push(format!("keys: unusable entry: {error:?}"));
                    return Err(NotSentReason::BundleUnavailable);
                }
            };
            let address = address_of(jid);
            let mut stores = self.device.stores();
            session::process_pre_key_bundle(
                &address,
                &bundle,
                &mut stores.sessions,
                &mut stores.identities,
                &mut OsRng,
            )
            .map_err(|e| match e {
                SignalError::UntrustedIdentity => NotSentReason::IdentityChanged {
                    own_device: jid.user == own_user,
                },
                other => {
                    self.last_send_detail = vec![format!("keys: session setup failed: {other:?}")];
                    NotSentReason::BadBundle
                }
            })?;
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
