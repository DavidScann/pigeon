# Pigeon for iPhone and iPad

SwiftUI screens over the same Rust client as the Android app. iOS 16 or later.

- `Pigeon/` holds the screens. `Engine.swift` is the only door to Rust: one JSON question, one JSON answer. The questions are listed in
  `crates/messenger-android/src/app_bridge.rs` and `web_connector/app.rs`; `crates/messenger-ios` gives them the two C functions.
- `Tests/` taps through the app in the simulator with a made-up inbox (`-demo`).
- `build.sh device` makes an unsigned `Generated/Pigeon.ipa`, `build.sh simulator` the app with the made-up inbox. Both need a Mac.

## Builds on GitHub

Push a tag to build from the commit it points to.

| What | How | Mac time |
| --- | --- | --- |
| Look for mistakes in the Swift code | tag `ios-check-<n>` | half a minute |
| IPA, tap tests and pictures | tag `ios-<n>`, or `[build]` in a commit message on `feat/ios` (this one finds what earlier builds kept); `[test]` leaves the IPA out | 5 to 10 minutes |

No login, message or database ever goes there. The builds know only the made-up inbox.

## Installing

The IPA is unsigned; Sideloadly or AltStore signs it with the owner's Apple ID. With a free Apple ID that lasts 7 days, then the app
must be signed again. Its data stays when the same Apple ID signs it.

## What differs from Android

- **Notifications.** A sideloaded app cannot have push. While Pigeon is open it tells of messages in other chats. In the background iOS
  stops the connection after about half a minute and lets the app look for new messages when iOS sees fit, which can be hours or never.
- **Calls** open Meta's Messenger. It cannot be told which chat.
- **Sharing into Pigeon** goes through "Open in" for files. A share sheet entry of its own needs an app extension, which free signing
  makes fragile, so there is none.
- **Voice messages** are recorded with a tap, not by holding. Ogg Opus from Android is put into a CAF file, as iOS plays no Ogg.
- **Photos** are drawn on and cut with the system's own markup screen.
- **Not there:** bubbles, notices of reactions, and app icons to choose from.
