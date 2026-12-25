# Connector route: web session and gateway LightSpeed

Decision date: 2026-12-19. This supersedes the plan to finish the native
`auth/login` password route first. The recommendation recorded in
`orchestration/2026-12-17-connector-route-decision` was to recover the
native viewer-query contract next. This decision replaces it, based on newer
evidence below.

## Decision

The Android client will reach personal conversations through Meta's **web
session**. These are the same cookies a browser receives after signing in to
`www.facebook.com`. The client then uses Meta's **gateway LightSpeed** socket
for sync and sending.

Sign-in happens in an Android `WebView` showing Meta's own login page. The
person types their credentials into Meta's page. Our code never sees the
password. When the page reaches the signed-in messages URL, the app reads the
session cookies from Android's `CookieManager`. It encrypts them with the
existing Keystore-backed storage.

The reconstructed native login screen stays as the entry point. Its **Log in**
action opens the web sign-in until a native password flow is justified
separately.

## Why this route

1. **It is the route a maintained client actually uses.** The open-source
   [mautrix/meta v0.2611.0](https://github.com/mautrix/meta/tree/v0.2611.0)
   connector offers four sign-in flows: facebook.com cookies, messenger.com
   cookies, Messenger iOS and Messenger Android. Its native flows run a Bloks
   login and then exchange the native token for web cookies. Every flow ends
   at the same web session and gateway socket. Reproducing the native
   `auth/login` request would still leave the same session work to do.
2. **It removes the identity blocker.** The native route needs Messenger's own
   application key and signing secret. This project has declined to embed
   them. The web route needs none: the session comes from Meta's own sign-in
   page.
3. **Meta's page handles challenges.** Two-factor prompts, checkpoints,
   captchas and new-device confirmation all happen in Meta's UI. The A14
   challenge decoder is no longer on the critical path.
4. **The protocol is documented in public source.** The gateway framing,
   LightSpeed step encoding and task payloads can be implemented from that
   reference, not from obfuscated `libmsys` code.

The reference is AGPL-3.0, and this workspace is MIT. It is a protocol reference
only. All Rust here is written independently. No reference source or comments
are copied.

## Protocol outline

| Layer | What the client does |
| --- | --- |
| Session | Holds `c_user`, `xs` and `datr`; optional `fr` and `sb`. `c_user` is the decimal account ID. |
| Bootstrap | Loads `https://www.facebook.com/messages/` with the cookies and a desktop browser user agent. Reads the inline `application/json` script data: `DTSGInitialData`, `LSD`, `CurrentUserInitialData`, `DGWWebConfig`, `MqttWebDeviceID`, `LSPlatformMessengerSyncParams`, and the initial LightSpeed payload. A redirect to login or checkpoint means the session is not valid. |
| Socket | Opens `wss://gateway.facebook.com/ws/lightspeed` with `x-dgw-*` query parameters: app ID, auth type, version, user ID and device ID. Sends the cookies and `Origin`. Uses binary gateway frames: establish stream, data, ack, ping/pong and end of data. |
| LightSpeed | Requests are JSON envelopes `{app_id, payload, request_id, type}`. Responses are step trees of stored procedure calls, such as thread upserts, message inserts, optimistic message replacement and sync cursor updates. |
| Send | A send-message task, label 46, carries a client offline-threading ID (`otid`). The server confirms it by replacing the optimistic message with the server message ID. |

## Known limits

- **Encrypted chats use a separate connection.** The gateway carries metadata.
  The [encrypted client](e2ee-client.md) handles device registration, Signal
  sessions and message text on `web-chat-e2ee.facebook.com`.
- **This is an unofficial client.** Meta's AI Developer Assistant said that
  personal-account access is unsupported. Meta may challenge or restrict an
  account that uses an unrecognized client. Live tests need the account
  owner's explicit approval, and should use an account they are willing to
  risk.
- **The bootstrap page changes often.** The parser must fail closed with a
  named missing field. It must never guess.

## What runs offline versus live

Offline, with synthetic fixtures only: cookie validation, bootstrap parsing,
gateway frame codec, LightSpeed decoding, task encoding, send reconciliation
and inbox mapping.

Live, only after the account owner approves each step: WebView sign-in on the
emulator, bootstrap fetch, socket connection, receiving a message, and
sending one text to a named non-encrypted thread.

## Live findings (2026-12-20)

The owner approved a read-only run on their own account on the emulator. They
signed in on Meta's page and solved a reCAPTCHA themselves. No message was sent.

- **Sign-in.** Meta sets the session cookies before its "save login info" and
  security-check pages finish. Capture therefore waits until the WebView has
  left `/login`, `/checkpoint`, `/two_step_verification` and similar paths.
- **Bootstrap.** The messages page parsed, and the desktop user agent and the
  `x-dgw-*` query were accepted.
- **Sync start.** Databases 1 and 95 resume from a cursor; database 2 starts
  from sync parameters. The cursors come from the first sync block that the
  messages page prefetches (`executeFirstBlockForSyncTransaction` in the
  page's LightSpeed payloads). The gateway ends a cursor-mode request with
  no cursor. If the page omits a cursor, the connector starts that database
  with its channel's sync parameters so the mailbox can still receive pushes.
  It delivers the page's other records (the first inbox page) on its first poll.
- **Records.** One response can carry the same message more than once, so
  batches keep only the latest copy of each message ID.
- **Result.** 22 conversations synced (7 plain, 15 end-to-end encrypted), and
  plain-text messages were saved. A text sent from another device to a plain
  group chat arrived live within seconds. The inbox orders threads by their
  newest saved message.
- **Sequence-only delivery.** Some mailbox pushes contain only a new sequence
  number inside a sync transaction. The client coalesces these notices, reads a
  fresh mailbox snapshot on the same stream and resumes from the returned
  cursor. A reply to that resume can echo the notice. Request IDs and a
  one-use cursor check keep it from triggering another read. No chat needs
  to be open. When a snapshot starts after a plain chat's saved head, Android
  follows older pages back to the previous head. Prefetched rows can arrive
  before the subscriptions are ready, so the request waits for live sync.
  Overlapping snapshots share one request per chat. A refusal, a stalled
  range, a timeout or eight automatic pages stops the backfill. Scrolling
  can continue it. The queue holds up to 32 chats. Multi-page catch-up and
  overlap were checked with synthetic ranges.
  Encrypted message bodies still arrive over the separate encrypted connection.
- **Scope of this observation.** That run covered plain text and thread metadata.
  Later builds resolve names from contacts and participants and handle supported
  attachments, catalog stickers, reactions and message changes offline. The
  [encrypted client](e2ee-client.md) uses a separate socket.

## Later Android changes

Plain uploads use one bounded transfer and recheck the destination before the
message is queued. Recent catalog stickers retain the checked source ID.
A picked WebP image uses the file upload path. Up to 512 plain attachment
locators can survive a restart in an encrypted account file. Withdrawal and
cutover records remove the corresponding links. A saved encryption cutover
continues to prevent plain submission after a restart.

The plain reader joins media and messages by thread and message ID. File
positions, names and IDs use the optional fields in the public messagix
attachment table definitions. They have synthetic coverage only. A late part
can update the type without replacing the caption or its edit history.
A file must belong to a known unencrypted one-to-one or group chat to be
published. The pending queue is local to one connection and holds up to
128 messages, 256 parts and 512 KiB of captions. Incomplete joins are lost
when evicted or disconnected. An early unsend records the thread and message
ID in the account database so a delayed sync cannot republish the original.

The encrypted link file also holds part positions and filenames. It accepts
older single-file entries. The current limits are 32 files per message,
512 total and 6 MiB encoded. The oldest whole groups are left out if needed.
The UI receives a temporary selection token. If a link is replaced or removed
during the transfer, the app discards the bytes.

### Received deletions

A final `deleteMessage` removes that account's copy in a known plain chat.
Search, resolved quotes, reactions and existing notification queries no
longer return it. The separate unsend event keeps a notice. A final
`deleteThread` clears local messages, metadata, participants, read state
and saved thread artwork and color for a known plain one-to-one or group.
The connector drops its media links, typing state and pending route
choices. No delete request is sent. These changes leave protected local
drafts and device preferences alone.

A later replacement for the same key on the same page supersedes a
delete. After a clear, delayed plain records at or before the last known
activity time are suppressed. Newer metadata can reopen the chat.
Encryption cutovers take priority. No gateway deletion clears an encrypted
history. Unknown routes cannot authorize removing existing messages.
A page whose anchor disappeared needs a refresh. Other pages keep their
original upper row limit across deletion and backfill.

These decisions are based on synthetic pages. The thread event supplies
no reliable deletion time. A previously unseen message dated after the
last known activity can still appear. The effect of the additional
thread flag and the reference client's handling of ties remain unverified.

### Changes and activity

Edits and unsends require the original sender and conversation to match.
A matching persisted change confirms them. Editing uses the server edit
version to ignore older updates. A transport failure that might have sent a
message leaves an uncertain outcome and never triggers a retry.

A local read requires the current message at the head of the chat. While the
gateway is offline, a visible head or **Mark as read** updates this phone's
badge and notification eligibility without scheduling a receipt on reconnect.
A stale head cannot mark a later arrival read. On a live connection, with
**Allow sending** enabled, a read can advance a plain read mark through
that message’s timestamp. The
separate sharing switch controls outgoing typing and encrypted read receipts.
These are implementation choices tested against synthetic records.

## Background sync and notifications

`MessengerSyncService` owns the native session so it keeps receiving while no
screen is open. It is a foreground service (`foregroundServiceType`
`remoteMessaging`, passed to `startForeground` on Android 14+ only; Android
8–13 get the two-argument call). It runs until the person taps **Disconnect** on
its ongoing notification or signs out. That notification is low importance and
content-free: "Connected to Messenger", "Reconnecting…", or a prompt to sign in
again. A loss (`disconnected` or `failed`) without the status's `permanent` flag
ends the session and opens a new one after 10 s, doubling to 5 min and resetting
when the phase is `live`. When the phone's network returns or changes, or the
person opens the app, a waiting retry goes at once. A permanent loss waits for
the person: **Log in again** on the connection page opens Facebook's login and
replaces only the saved session of the same account. Chats, encryption keys,
drafts and settings stay. Another account is refused until Log out.

One value that cannot be saved does not stop the rest: names and texts over the
limits are cut, and a refused batch is tried again message by message, leaving
out only the one refused.

The login page survives rotation and dark mode. If Android ended the app or the
page's process in the middle of a login, it goes on at the page it was on.

News does not wait for a timer. Any write to the session's status (`web_connector/watched.rs`) wakes a thread of the
service that waits in `awaitNewsNative`, and the service then looks. Looks are at least 120 ms apart while more keeps
coming. The timers left (0.5 s while a send is under way, 1 s with a screen open, 3 s without) are a safety net.

`WebSessionStatusActivity` is only a view. It starts the service and reads the
status the service copies into `MessengerSyncState`, a process-wide immutable
snapshot with no view or context in it. Leaving the screen does not stop the
session. Sign-out sets `MessengerSyncState.signingOut` (so the service does not
reconnect), runs the encrypted-chat removal as before, then stops the service,
clears message notifications and the stored cursor, and erases local state.
Android 13+ asks for `POST_NOTIFICATIONS` once, the first time the service is
started. If it is refused the service still runs; the status screen says
notifications are off and offers a shortcut to the system settings.

**Message notifications.** When the saved counts change, and at least every
15 s, it calls `NativeNotify.snapshotNative`, backed by
`InboxReader::notice_snapshot`. This reads incoming messages saved after a
row number from anyone but the account, in pages of 50 in the order they were
saved, each with the thread title (saved name, else up to three other
participants) and the sender's contact name. The reader excludes withdrawn
messages before limiting the result. Previews carry the media kind and at most
400 Unicode characters of text plus an ellipsis. Java compares equal-time IDs
in SQLite UTF-8 order and keeps up to six lines per chat for 43 chats. The
optional [notification index](../evidence/native-android/daily-driver/README.md#notification-query-cost)
cost 1.61 MiB on a synthetic 50,000-message inbox. The service can still
read notifications if the index is unavailable.

`NotificationPlanner` applies the following rules.

- On first sign-in it saves the service start time, even if no messages arrive.
  Initial history stays quiet.
- After a restart it resumes from the saved position, looking back at most 24
  hours. It keeps the last examined row number and the earliest time to notify
  about, per account, in
  app-private `SharedPreferences` (`message_notifications`, `cursor.<account>`).
- It skips the account's own messages. Messages in the open conversation and
  those seen while notifications are disabled advance the cursor silently.

Each conversation has one `MessagingStyle` notification on the high-importance
"Messages" channel, grouped under a silent summary with **Reply** and **Mark as
read** (see [message alerts](native-android.md#message-alerts)). Each poll updates
a conversation once with up to six recent messages. The lock screen shows only "New message". Tapping it opens the status
screen on that conversation's history; opening a conversation in the inbox
reader clears its notification.

Row numbers only grow and are not used again, so a message that arrives late,
with an older time than one already seen, still notifies.
The reader excludes messages at or below a saved read watermark before
applying the limit. The connector records positive viewer watermarks in
thread updates and explicit read records, taking the newest value per thread.
A read only affects this device once the corresponding record arrives.

One checked snapshot reads new arrivals and rechecks up to 258 displayed
lines on an inbox update or the 15-second safety poll. A failure leaves the
cursor and existing lines alone. A later service tick can retry the read.
Edits change an active notification quietly. Read or withdrawn lines
disappear. An empty notification is cancelled, unless it still reports a reply
that did not arrive. A one-shot dismissal callback
covers a swipe racing a quiet edit. Each new post changes its token so an
older swipe cannot cancel it. On a cold service restart the app retires
untracked message alerts, except a notice that holds only an unsent or
unconfirmed reply. Its limit of 43 message notifications leaves space for the
summary, the current ring, the sync status and four recent missed calls.

When previews are off, the snapshot omits bodies, names and media types
before crossing JNI. Enabling them later leaves earlier private lines
generic. The [host comparison and Android object checks](../evidence/native-android/daily-driver/README.md#active-notification-reads)
use synthetic messages. Notification delivery on a live account remains open.

**Mute messages on this device** offers 15 minutes, an hour, eight hours,
a day or until manually unmuted. A muted chat still receives messages and
its notification cursor moves forward. The mute is checked when the service
would post a message. The account switch **Show names and text in message
notifications** defaults to on. Turning it off clears existing message
notifications and removes names, text and messaging style from future ones.
The lock-screen public version is always generic. Neither setting affects
calls, read receipts or another device. Sign-out clears the local choices.
