# End-to-end encrypted chat client (`messenger-e2ee`)

The emulator has received encrypted messages. On December 20, 2026, the server
acknowledged one encrypted text and the sender’s iPhone decrypted its own copy.
Recipient delivery and the newer send operations still need live verification.
The research behind the implementation is in
`orchestration/2026-12-20-e2ee-research/notes.md`; section numbers below
refer to it.

## Layers

| Module | Role |
|---|---|
| `noise`, `handshake`, `frame`, `node`, `jid`, `payload`, `connection` | Sans-I/O transport (earlier work). |
| `verifier` | `XeddsaCertVerifier`: the real certificate-signature check. The hash double in `cert::testing` exists only under `cfg(test)` or the `test-support` feature. |
| `device` | `DeviceState` (all keys, ids, sessions, sender keys), the `StateStore` persistence trait, `MemoryStateStore`. |
| `registration` | `register`, `refresh_cat`, `abandon_attempt`, the `E2eeHttp` seam. |
| `http` | `ReqwestPost`, the real `E2eeHttp`. |
| `websocket` | `E2eeWebSocket`, the real `Transport` (tungstenite). |
| `prekeys` | The `encrypt` / `passive` / `fbid:devices` IQs. |
| `receive` | `<message>` stanza to events and replies. |
| `client` | `Client`: the blocking driver that ties it together. |
| `events`, `diagnostics` | What the owner sees. |
| `media`, `outgoing`, `send` | Bounded uploads and downloads, message operations and their outcomes. |
| `activity` | Typing and read receipt events for encrypted one-to-one conversations. |

## Using it

```text
state  = load_state(store, fbid)? or DeviceState::generate(fbid)
web    = WebSession::new(host, cookies, bootstrap_page)       // from messenger-protocol
if state is NotRegistered:
    register(&mut state, &mut store, &http, &mut web, ..)     // at most once
client = Client::connect_websocket(state, Box::new(store), cat, ClientConfig::default())
client.run(|event| ..)          // or pump(); sign_out() on an explicit sign-out
```

`Client::connect` takes any `Transport`, which is how the tests run it
against an in-process server.

### Persistence

The caller implements `StateStore` (`load`, `save`, `clear`) over opaque
bytes. The bytes hold every secret in clear text: Android must encrypt them
with a Keystore-held key and make `save` durable before it returns. The
client saves:

- before sending the register request (the `Attempted` marker);
- right after the register answer;
- before uploading prekeys (the private halves must be durable first);
- after every message that changed Signal state, **before** the receipt or
  ack for it is sent.

A failed save closes the client (`ClientEvent::StorageFailed`); it never
answers a message it could not store.

### Registration is at most once (§1, §7)

Registration is a single call. There is no identity fetch before it: the
earlier `fb_icdc_fetch` endpoint answered HTTP 404 in live testing on
2026-12-20, and the fetch (with the signed identity list built from it) was
removed. `fb_register_v2` takes exactly ten form fields: `fbid`, `fb_cat`,
`app_id`, `device_id` and the six key fields `e_regid`, `e_keytype`,
`e_ident`, `e_skey_id`, `e_skey_val`, `e_skey_sig`. It sends no `icdc_list`,
`icdc_ts`, `icdc_seq` or `ihash`.

1. Everything checkable offline is checked and the register request is built.
2. `RegistrationStatus::Attempted` is stored. If that fails, nothing is sent.
3. `fb_register_v2` is posted; the answer is stored at once.

A crash between 3 and the store leaves the marker. Every later `register`
returns `PreviousAttemptIncomplete` and sends nothing. The caller has to tell
the user and then call `abandon_attempt`, which discards that attempt's keys.
The next registration creates a new device; the earlier one, if the server
made it, remains on the account until removed.

Two answers are treated as a definitive refusal and clear the marker (keys
kept): HTTP 401 and an inner `status` other than 200. Timeouts, 5xx and
garbled bodies keep it.

An expired CAT is refreshed with the `MAWCatQuery` once, while the request is
being built and before the marker is written. A 401 on `fb_register_v2` is a
refusal; the register call is never retried.

### Connect (§2.4)

Handshake with the client payload, `<success>`, then: prekey count query; if
under 5, store and upload a batch (812 the first time, 50 afterwards);
presence IQ; `ClientEvent::Ready`. Presence defaults to **passive**
(`<passive/>`) because whether `<active/>` silences the phone's push
notifications is unverified (§7). `ClientConfig::activity` opts in.

The server asks for follow-up actions through `ClientEvent::Closed { action }`
(`RefreshCatThenReconnect`, `RegisterNewDevice`, `StopLoggedOut`, ...). The
client never acts on them itself: re-registration in particular is the
caller's decision. `discard_device_state` erases the store for a device the
server evicted.

### Receiving (§3, §5)

`pkmsg` / `msg` go through `messenger-signal`'s session layer; `skmsg`
through the sender-key group session. Pairwise `<enc>`s are handled before
`skmsg`, and a sender-key distribution inside a pairwise plaintext is
installed for its group. The plaintext is decoded by
`messenger_protocol::e2ee_message` into `IncomingMessage { chat,
thread_key, sender, message_id, timestamp, from_me, is_group, content }`.
`thread_key` is the chat JID's user part (§5); the owner applies the hybrid
mapping if needed.

Replies: a `<receipt>` after a readable message (`type="sender"` for our own
devices, `inactive` while passive, none when active). A redelivered id, or a
ciphertext that was already used, gets the receipt again. When nothing could be
read, `ClientEvent::DecryptFailed { kind }` is emitted and the answer depends on
the cause:

- A newly sealed copy could help (missing session, sender key or prekey, damaged
  or unauthentic ciphertext, counter too far ahead): a `<receipt type="retry">`
  and a plain `<ack class="message">`. At most four per message and device. From
  the second on, or at once without a session, it carries a fresh one-time prekey
  so the sender can start over. That prekey is stored first, never uploaded, and
  at most 100 unused ones are kept.
- It could not (untrusted identity, unknown `<enc>`, undecodable content):
  `<ack class="message" error="487">`.
- `<unavailable>`: a plain ack.

A group stanza counts as read only when its message opened, not when just the
sender-key distribution beside it did.

Every `<receipt>`, `<notification>` and `<call>` the server delivers gets an
`<ack id class=<tag> to=<from> [participant] [type]>` as it arrives, whatever
it says; its contents are not used yet. The ack is not a receipt. Live
finding (2026-12-20): without these acks the server ended every connection
after exactly five minutes with `<stream:error><ack/></stream:error>`. With
them, connections lasted until an ordinary transport close, after which the
Android app reconnects.

### Sign-out (§7)

`Client::sign_out` sends `<iq xmlns="fbid:devices" type="set"><remove id=N>`
`<identity>..</identity></remove></iq>`. Only on a result does it erase the
store, replace the in-memory secrets and close. A refusal or no answer erases
nothing.

### Sending a text (§4)

`Client::send_text(peer, text, timeout) -> SendReport` (`outgoing.rs`, pure helpers in `send.rs`) sends one
text to one other person, from the client's own task. The tests use the in-process fake server with
synthetic peers. It was first run live on 2026-12-20: the server acknowledged the message, and it decrypted
as normal text on the owner's other (official) client. When a send stops at the key fetch, the client keeps a
content-free outline of the key answer (`Client::last_send_detail`), which the Android status shows.

Steps, in order:

1. **Checks.** The client must be online, the peer a plain user JID, the text non-blank. The request takes
   an **OTID** `(unix_ms << 22) | (counter << 12) | 42` (10-bit counter, random seed per client), the
   decimal message id.
2. **Devices.** Peer and own account come from one `fbid:devices` query (`<users><user jid/>..`), cached
   per user for the life of the client. The own current device is left out of the fan-out.
3. **Sessions.** For each target without a Signal session, one `encrypt` key query (`reason="identity"`)
   fetches a bundle, and X3DH runs trust-on-first-use. A device whose stored identity differs from the
   bundle's is **not** replaced: the whole send ends `NotSent(IdentityChanged)`, nothing goes to any device,
   the stored identity and sessions are untouched and no new session is created.
4. **Payload.** A `MessageApplication` carries the text and a fresh 32-byte franking key. Each device gets
   its own `MessageTransport` (1..15 padding bytes whose value is their count), Signal-encrypted as `msg`
   or `pkmsg`. Only the account's own other devices carry the `DeviceSentMessage` wrapper
   (`destinationJID = <peer>@msgr`). The franking tag is HMAC-SHA256(key, application bytes).
5. **Persist, then transmit.** The updated Signal state is saved **before** the stanza is queued. If the
   save fails nothing is sent and the client closes (`storage`).
6. **Stanza.** `<message id=OTID to=<peer> type=text><participants><to jid><enc v=3 type=msg|pkmsg/>..`
   `</participants><franking><franking_tag/></franking><trace><request_id/></trace></message>`. No `phash`
   attribute is sent to one person; the participant hash is computed only to compare with the ack's. It covers
   the sorted full addresses (`user.agent:device@server`, zeros included).
7. **Ack.** The call waits for the `<ack class=message>` with that id until the timeout. An ack with
   `error` is `Rejected(code)`. A `phash` that differs from ours only forgets the cached device list for
   next time (`devices_stale`); it never causes a resend.

**Outcomes.** `Confirmed` (ack), `Rejected(code)` (server error ack), `Unconfirmed(ConnectionClosed |
TimedOut)` (the stanza was queued, no ack arrived), `NotSent(reason)` (nothing was transmitted; 17 reasons).
`Diagnostics` counts them (`sends_*`) without identifiers.

**At most once, enforced where.**

- `Client::send_text` takes one OTID per call and queues the stanza with a single `self.send` call. There
  is no loop around it, and no timeout, error or reconnect sends a message again.
- One case gives out another copy (`resend.rs`): a recipient device reports with `<receipt type="retry">`
  that it could not decrypt the message. Only that device gets it, under the same id, at most four times,
  and only while "allow sending" is on. It must be a device the message was sealed for and present the
  identity we know, because the server could forge the request. In a group it must also have been sent
  that message and every later one, and no change to the group may be waiting for our next send. The last 64 messages are kept for this, up to 64 KiB encoded, inside the encrypted device state.
  A message that was unsent or refused by the server is dropped from it. A device that asks without keys
  and has no session with us gets nothing.
- From the moment the stanza is queued the outcome can no longer be `NotSent`: a transport error while
  queuing is reported `Unconfirmed`, because a byte may have left.
- A closed client is dead. A reconnect builds a new `Client` that has no memory of the old request, so
  nothing can resend it. Sends on one client are serialized by `&mut self`.
- The Android connector pops a `SendText` command off its queue exactly once and never puts it back.
  A send still queued when the connection is lost or the session stops is marked `NotSent(not_connected)`
  and dropped; the in-flight one is left to `send_text`'s own `Unconfirmed`.
- Java presses once per request: the Send button is locked until the status reports a final state, and
  there is no retry control. See below.

Tests that pin this (`send_tests.rs`, `e2ee_connector.rs`, `NativeSendFlowTest`): rejected, timed out and
closed-then-reconnected all leave exactly one `message` stanza on the wire; every `NotSent` reason leaves
none; identity change for a peer and for an own device send nothing and keep the stored key.

### Groups

`Client::send_*` takes `<thread id>@g.us` for a group and the same outcomes apply. What differs:

1. **Members.** `<iq xmlns=w:g2 type=get to=<group>><query request=interactive/></iq>`. The server's list
   decides who gets the message, never the saved inbox. An answer about another group, an empty or
   oversized one, or one naming someone we cannot address is `group_lookup_failed`. A list without this
   account is `not_in_group`. The list is kept for one connection at most, and dropped sooner (see 6).
2. **Devices.** An account the server cannot answer for, or a device without usable keys, is passed over so
   one dead device does not silence a group. The status details count passed-over devices. If nobody else is
   left, nothing is sent. A changed identity still stops the whole send.
3. **Sender key.** Every device gets our sender key in its pairwise `<enc>`, with each message. The message
   itself is sealed once in a trailing `<enc type=skmsg>`, which also carries the media type. The stanza has
   a `phash` attribute. The state records who holds the key and when it is owed a new one (see 6).
4. **Targets.** A reaction to, or a quote of, someone else's message names its author.
5. **Typing and read marks.** With sharing on, typing goes to the group's address and a read mark also names
   who wrote the message. Received typing is shown only for a listed member of a group we are in. A
   member's read mark on our messages feeds the "Seen by" line under our newest one.

6. **Changes and keys.** The next message reads the member list again and takes a **new sender key**, given only
   to those then listed, after any of: our own add, remove or leave (stored before the request leaves, whatever
   the answer); any notification from the group; a member-removed row from the web session; an ack that refuses a
   message or whose `phash` differs; a freshly read list that no longer names a key holder; a holding device that
   is gone. A member-added or list-cleared row only drops the cached list. A change reported while a send is still
   looking devices up fails that send as `group_lookup_failed`. So nobody is given the key for a message sealed
   after we learned they were out. A message sealed before we learned of it was already addressed to them.
   Resends follow the same line: none while a new key is due, and none of an old message to someone who was out of
   the group for any message after it, even once added back.
7. **Changing members.** `Client::change_group` sends one `<iq xmlns=w:g2 type=set>` holding `add` or `remove`
   with `participant` children, or `leave` with the group's id, and never repeats it. Success is an answer naming
   each asked person without an `error`. Some with an error is partial; all, or an error answer, is refused; a
   lost connection, no answer or an answer naming nobody is unconfirmed. The shapes are those the public
   whatsmeow client uses. No promotion or demotion.

`group_send_tests.rs` opens each stanza as every synthetic member, and `group_change_tests.rs` covers 6 and 7.
Nothing has been sent to a real group.

### Stanza labels

An edit is `type=text edit=1`, an unsend is `type=text edit=7` and a reaction is `type=reaction`. All three
ask recipients to hide a decryption failure. Voice notes are labelled `ptt`. These values follow the public
whatsmeow client and replace earlier guesses. None has been checked against a live Messenger recipient.

### Other operations

The Android client checks both the encrypted thread type and its participants.
A reply also checks the original message and its author. A reaction, edit or
unsend targets an existing message in the exact conversation. Only the
author can edit or unsend it. These actions have synthetic round-trip or
scripted tests. A confirmed change refreshes the open inbox even without an echo.

Attachments up to 8 MiB are encrypted before upload. The no-backup directory
holds encrypted descriptors keyed by message ID. A reader verifies ownership
and withdrawal state before returning bytes. A socket can queue four download
requests, each with a 12-second handoff deadline. The client can reuse a
validated download hostname within that socket for up to a minute if the server
supplies a positive lifetime. Each upload obtains its own authorization.
The worker retires the entire waiting queue on disconnect. It classifies
only still-queued sends as never transmitted.

The visible message controls local read state. With sending enabled, the
separate **Share typing and encrypted read receipts** preference allows
typing and encrypted read marks. Both controls default to off. Typing
expires in memory. Presence events do not include draft text.

### Remaining gaps

Secure history restoration, independent recipient checks,
device-list and prekey notification handling, and scheduled CAT refresh remain open.

## In the Android app

The web-session thread starts the client on its own thread once the bootstrap page is loaded
(`crates/messenger-android/src/e2ee_connector.rs`).

- **Key.** Java keeps a random 32-byte data key in its own `NativeSessionStore` namespace
  (`forE2eeDeviceKey`, directory `e2ee-key-v1`, alias prefix `messengpui.e2ee.devicekey.v1.`),
  passes it to `NativeWebSession.startNative` and zeroes its copy. Without a key the client stays `off`.
- **State.** `e2ee-device-<account>.bin` in the no-backup directory: `ME2S | version | nonce |
  AES-256-GCM`, the header and account as associated data, replaced through a temporary file and a
  rename. A wrong key, a damaged file or a newer version stops the client with a typed code
  (`state_wrong_key`, `state_corrupt`, `state_unsupported_version`, ...). Nothing is regenerated.
- **Registration** happens only on the "Enable encrypted chats" tap (`registerE2eeNative`, accepted
  once while the phase is `not_registered`). `PreviousAttemptIncomplete` and `Uncertain` become the
  status errors `previous_attempt_incomplete` and `registration_uncertain`; they are never retried and
  there is no UI to call `abandon_attempt` yet. A refusal that created nothing returns to
  `not_registered` with an error code, and the person may tap again.
- **Receive.** Text with a thread key is saved through the web connector's checkpoint chain (label
  `e2ee`, one shared write lock). Messages without a thread key count as `unmapped`; unsupported content,
  unusable ids or text and refused changes count as `other`; decrypt failures are counted with their kind code.
  What a person sent but the client does not read (view-once media, location, live location, contacts, a new
  poll, a group invite, the newer camera photo or video) is `Content::Unshown` and is saved as a row of its own
  [kind](native-android.md#messages-only-messenger-can-show-unverified-live), with no body and nothing from the
  payload. The type is read from the field number; an empty or malformed field stays unsupported.
  A one-to-one chat's thread key is the other person's account ID, which is not the web thread key, so
  the message first lands under a key with no thread row. `adopt_orphan_messages` then moves it into
  a unique encrypted type 15 thread containing just the account and that person.
  Connect, message saves and changed encrypted thread or participant metadata
  can trigger this lookup. The metadata writer waits until all participant chunks
  are applied. Only unambiguous matches count toward the 1,000-key limit.
  A redelivered original that moved to the conversation is skipped. A group with
  two participants synced so far remains ineligible for a private call or send.
- **Edits, unsends, reactions, attachments.** Each pump saves its plain messages first, then applies
  these in arrival order under the same write lock (`InboxStore::apply_changes`), so a change that
  arrives with its message finds it. Two additive tables beside `inbox_messages`
  (`inbox_message_state`, `inbox_reactions`; created when a writer opens an older store, no rows lost,
  no version bump) hold what the row itself cannot.
  - *Edit:* replaces the stored text and marks the message edited, only when the edit's sender is the
    message's sender; the newest edit time wins, so a late older edit is ignored. An edit of an unsent
    message is refused.
  - *Unsend (revoke):* the row stays in place, its text is cleared, only the original sender may. The
    reader shows who unsent it ("Message unsent" without a name); its reactions are hidden. Search never finds the old text, and finds
    an edited message by its new text.
  - *Reaction:* one per (message, reacting person), the newest by its own time; an empty emoji removes it
    (the empty row stays so an older reaction arriving late cannot bring it back). A reaction whose
    message is not stored yet is kept and appears when the message arrives. The reader shows the counts
    under the message, such as `❤️ 2  😂 1`. At most 64 bytes of emoji, 500,000 rows.
  - *Attachment:* a message row with a kind (photo, video, voice message, audio, file, sticker, other)
    and the caption as its text (a document without one keeps its file name).
    The reader can load an embedded preview from the descriptor on a worker.
    Photos and stickers can then download in full. Video waits for an explicit tap.
  - A redelivered original of an edited or unsent message, or of an attachment already adopted into its
    thread, is a duplicate, not a conflict.
  - An edit or unsend whose message is not stored is dropped and counted in `missing_target`; it is not
    retried when the message arrives later.
- **Active.** The app announces `<active/>`, not the library's `passive` default. Live finding
  (2026-12-20): a passive device got no new messages while connected; the server held them until the
  next connect. With `<active/>` a message arrived within seconds. Whether this quiets the owner's other
  devices was not observed; having web and phone open together is the same situation.
- **Reconnect.** After a close the client reconnects by the server's advice: `Reconnect` and failed
  network connects retry after 1, 2, 5, 15, 30 s and then every 60 s (a connection online for 60 s
  starts over); `RefreshCatThenReconnect` forces a token refresh first, retried the same way; so are errors of the local store;
  `RegisterNewDevice` stops with `device_removed` and never registers on its own. Each attempt reloads
  the device state from the store, where the client saved it. The phase reads `connecting` while
  waiting, and `reconnects` counts the attempts.
- **Saved before forgotten.** The server is told a message was received once its keys have moved on, and it is not
  sent again. The device state therefore keeps the decrypted event (at most 512) until the app says it is saved
  (`Client::saved`), and tells it again at the next start.
- **Status.** The status JSON has an `e2ee` object: `phase` (`off`, `not_registered`, `registering`,
  `connecting`, `online`, `failed`), `registered`, `error`, `saved` (text and attachments), `decrypt_failures`,
  `reconnects`, `unmapped`, `edited`, `unsent`, `reacted` (applied changes), `missing_target` (edits and
  unsends for a message not stored), `other` and up to eight `error_details` of at most 200 bytes. A repeat
  or an older edit or reaction is not counted. The status text shows `other` and `missing_target` once
  `WebSessionStatusActivity` passes the latter to `NativeE2eeText.summary`.
- **Inbox.** Encrypted conversations can open even without local messages.
  Unresolved routes, and groups the account is not in, remain read-only.
- **Sign-out.** `signOutE2eeNative` sends the device removal when registered and online, stops the
  client and erases the state file; Java then discards the key and clears the web session. The result
  (0 none, 1 removed, 2 not connected, 3 refused, 4 no answer, +16 local erase failed) is shown plainly
  and never blocks the local sign-out.
- **Sending.** On until switched off. Settings shows "Allow sending" (saved per account in
  `message_notifications` as `allow_send.<account>`, removed at sign-out). `MessengerSyncService` passes
  the saved value to `startNative(.., allowSend, ..)`, and `setAllowSendNative` changes it live. With it
  on, `sendE2eeTextNative(handle, threadId, text)` queues one text and returns a request number, or 0 when
  refused (switch off, not online, thread not an encrypted chat with one other person or a group
  the account is in, invalid or oversized text, four already pending). `sendKindNative(inbox, account, threadId)` tells Java which
  path a thread uses: 0 read-only, 1 plain, 2 encrypted. The connector sends the text through `Client::send_text` with a 20 s ack wait. Only a
  `Confirmed` send is written to the inbox (id = the OTID, sender = the account), so a message whose
  delivery is unknown never appears as sent.
  - *Status.* `e2ee.sends` is a list (at most 32, oldest dropped) of `{request, state, reason, code}`
    with `state` one of `queued`, `sending`, `confirmed`, `rejected`, `unconfirmed`, `not_sent`;
    `e2ee.sent` counts confirmed sends. It never holds text, JIDs or ids.
  - *Plain threads.* The same switch and bar also cover plain threads, one-to-one or group, which go
    through `sendTextNative` with the thread's numeric key and the existing LightSpeed path. Their state
    is the top-level `sends` list (`queued`, `sent`, `confirmed`, `failed` with reason `rejected` or
    `not_sent`); Java reads it as sending, sent, not delivered, and not confirmed (a failed socket write
    cannot prove nothing left the phone, so the text is not offered back). Any thread not in the
    inbox stays read-only.
  - *Reader.* In a sendable chat (history screen only) a text box and Send appear. One press
    is one request. The button stays disabled until the status shows a final state; the line reads
    "Sending…", "Sent", "Not delivered (reason)" or "Not confirmed — check your phone". There is no retry
    button. The text is cleared on a press and returned to the box only when it provably never left
    (`NotSent`, or the session refused it). If the session ends without reporting, the line says "Not
    confirmed". Leaving the chat keeps the request tracked. The checked thread
    type controls both the encryption label and the send path.
  - *Drafts.* A single worker saves encrypted text and an optional quote ID
    after a short pause, on leaving a thread or on activity pause. An existing
    draft must be durably cleared before the session receives a send. If the
    clear fails, the text stays available and the session gets no request.
    See [signed-in drafts](native-android.md#signed-in-drafts-and-read-state).
- **Not done.** No abandon-attempt UI, and
  a message is saved only after the client has already acknowledged it, so a failed inbox write loses it
  (`storage` error, client closed).

## Restored history (`messenger-history`)

Reads the owner's own encrypted history from the account's secure storage.
Seen working on a real account on 2026-12-25: PIN, joining and older pages.
At least two pages of 50 had one or two messages that could not be read and are
left out: their time inside differed from the record's, which Messenger does not compare. The record's
time now counts.

**Stickers from Messenger's own packs** have no file in an encrypted chat, only a name
(`StickerTransport` ancillary field 8). `messenger-e2ee/src/unlinked.rs` asks for the picture the way the
web client does: a blinded token (ristretto255, bought with the session, which never says for what) and
a request sealed to the server's key, handed in by a relay with no cookie. Meta uses the draft form
of oblivious HTTP: the header is bound beside the message, not in the label as in RFC 9458. Seen live
December 25. **What was left out comes back:** after an update that reads more (`COMPARED` in
`restore.rs`), each chat reads its restored pages once more.

**Shared posts of target type 2006** likewise only name their content (`contentRef`, field 23). The same
code asks for it with tokens of its own when the row is drawn. The answer is JSON; `link_card::content` takes
a title, a line, a web link and one picture from it. The reference is kept where a preview descriptor would be,
behind a mark. Unverified against a live message.

**Settings → Restore chat history** (`RestoreScreen.java`, `RestoreView.java`,
`RestoreHistory.java`; `web_connector/restore.rs`) goes through these steps:

1. Opening the screen looks up the backup and the PIN tries left. Changes nothing.
2. The person enters the six-digit PIN and agrees to a question that names both
   costs. The vault counts a try as a login starts, so the app refuses with three
   or fewer left, or when the number is not given, and never sends a refused PIN
   again. The PIN is cleared from the box and the buffers after use; it is not
   saved, and the screen is kept out of screenshots.
3. The app makes the keys of a new device, seals them on the phone
   (`media-<account>-history-device-v1`, erased on sign-out) and only then asks to
   join. **This adds a device to the secure storage, and the app cannot remove it.**
   Without an answer the same request can be sent again; it is never repeated by itself.
4. From then on, scrolling to the oldest saved message of an encrypted chat asks for
   pages of 50 (up to six in a row until one brings something new). Restored messages
   are saved like received ones, without a notification or read mark. A message already
   here keeps what it has, and one whose disappearing time has passed is skipped.

It never resets a PIN, deletes a code, turns secure storage off or uploads a backup.
Old photos and stickers download. "Echo" records, an older text form,
are counted in the status detail and not shown.

It reads version 2 recovery codes, the virtual device's sealed secrets, the
epoch chain in both directions, and messages the owner's devices wrote
(encryption versions 0, 2, 3 and 4) with their reactions, edits and unsends.
It also reads the copies a sender's own device wrote. It does not read echo
documents or unencrypted records.
Sources and gaps are listed in
`orchestration/2026-12-20-daily-driver/reports/N28.md`.

## Privacy

`Debug` for the client, device state, events and diagnostics prints counts,
phases and error codes only. JIDs, ids, keys, the CAT and content are
redacted. `Diagnostics` and `ErrorCode` hold no identifiers at all.

## Assumptions that need a live check, in priority order

1. **Signal wire compatibility** of the clean-room session layer with real
   Messenger ciphertexts (notes §10.3). The observed devices establish a
   narrow working case. Cross-device and recipient coverage remains incomplete.
2. **Registration:** that `fb_register_v2` accepts our fields, whether the
   cookies are needed (`RegistrationOptions::cookies`), that 401 and an inner
   non-200 status mean "no device created".
3. **Handshake chain:** that Meta's E2EE servers present a chain rooted at
   the pinned WhatsApp root (§2.2).
4. **Group payloads:** that an `skmsg` plaintext is a `MessageTransport`
   (like the pairwise ones) and that an skdm's `groupID` equals the group
   JID string. For sending, also that `w:g2` answers with a member list and
   that the stanza, `phash` included, is accepted.
5. **Receipts:** the `inactive` type while passive, `sender` for own
   devices, and `487` as the nack code. A wrong choice only affects what
   senders see as "delivered". The retry receipt, its keys and the copy sent
   in answer to one follow the public client and are untested live.
6. **Prekeys:** the count reply shape (`<count value=N>`), upload shape and
   thresholds (5 / 812 / 50).
7. **Sign-out:** that `<identity>` takes the raw 32-byte key.
8. **Passive vs active** effect on push notifications (§7), and
   `ThreadKey == jid.user` for types 15/16 (§5).
9. **Sending.** On 2026-12-20 the server acknowledged one one-to-one text and
   the sender's iPhone decrypted its copy. Recipient-side decryption remains unverified.
   The per-user `<error>` and
   bare-`<user>` cases below are still untested. The first live run found one real mismatch: peers' signed-prekey
   signatures carry the key's Edwards sign bit in the top bit of the last byte (`messenger-signal`
   `xeddsa::verify`). The original list of guesses: the device-list and prekey query replies (nesting, where a bare `<user>` means device 0, per-user
   `<error>`), the `phash` algorithm (`2:` + base64 of the first 6 bytes of SHA-256 over the sorted device
   JIDs, own device included), the ack (`t` in seconds, `error` numeric, `phash` attribute), `<trace>` as 16
   raw bytes, `<franking_tag>` as the raw 32-byte tag, the OTID layout, whether the server wants a
   `<device-identity>` or a `type` byte on `pkmsg` stanzas, and whether it accepts our padding.
