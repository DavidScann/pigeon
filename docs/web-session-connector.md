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

- **End-to-end encrypted chats are not covered by this slice.** Messenger
  encrypts most personal one-to-one chats by default. In those threads the
  gateway carries metadata only. Message text travels over a separate
  WhatsApp-protocol socket (`web-chat-e2ee.facebook.com`). That socket needs
  companion-device registration and Signal sessions. It is the next phase.
  The first live slice targets a non-encrypted thread, such as a group chat.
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
  page's LightSpeed payloads). With no cursor the gateway ends the stream with
  a plain end-of-data frame. The connector now seeds cursors from the page and
  delivers the page's other records (the first inbox page) on its first poll.
- **Records.** One response can carry the same message more than once, so
  batches keep only the latest copy of each message ID.
- **Result.** 22 conversations synced (7 plain, 15 end-to-end encrypted), and
  plain-text messages were saved. A text sent from another device to a plain
  group chat arrived live within seconds. Live pushes carry messages, not
  thread rows, so the inbox orders threads by their newest saved message.
- **Not yet handled.** Stickers and other non-text messages are skipped.
  One-to-one titles and sender names need contact and participant rows.
  Encrypted chats need the separate encrypted-chat socket.
