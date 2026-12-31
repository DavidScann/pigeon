# Pigeon for iPhone and iPad

Pigeon runs on iOS 16 or later. SwiftUI screens in `Pigeon/` use the same Rust client as the Android app. Most operations go through `Engine.swift` and the JSON bridge in `crates/messenger-android/src/app_bridge.rs` and `web_connector/app.rs`. Calls also use the native audio and video functions in `crates/messenger-ios/include/pigeon.h`.

## Build and test

Run these commands from the repository root.

| Command | Requirements and result |
| --- | --- |
| `apps/ios/host-tests.sh` | Linux with Bash, Python 3, Swift (tested with 6.1.2 in Swift 5 mode), Rust and the locked Cargo dependencies cached locally. Runs synthetic Swift tests, Rust tests and the Swift/C/Rust call bridge. Set `SWIFTC` to choose a compiler. |
| `apps/ios/HostTests/DemoInbox.sh` | Part of the Linux suite. Runs the production Swift models and C bridge against a disposable Rust inbox, including unread boundaries, delivery status and gallery replies. |
| `apps/ios/HostTests/HDPhotoTests.sh` | Checks the HD photo size and quality limits. On macOS this also runs ImageIO against synthetic photos with rotation, transparency and embedded private metadata. |
| `apps/ios/build.sh device` | Mac with Xcode 26, XcodeGen and the Rust target `aarch64-apple-ios`. Creates the unsigned `apps/ios/Generated/Pigeon.ipa`. |
| `apps/ios/build.sh simulator` | Same Mac tools with `aarch64-apple-ios-sim`. Builds the arm64 simulator app and UI tests with a synthetic inbox. |
| `apps/ios/pictures.sh` | After the simulator build, runs XCTest and collects iPhone and iPad screenshots in `apps/ios/Generated/pictures/`. |

On `feat/ios-parity`, ordinary pushes type-check the phone and demo builds. Include `[build]` in the tip commit message for the unsigned IPA and simulator suite, or `[test]` for the simulator alone. These two triggers also work on `feat/ios`. CI adds 11 to the workflow run number to keep new builds above the original repository’s build 11. Numbered `ios-` tags request a full build and `ios-check-` tags request a type check.

## Install a test build

Download the **Pigeon-ipa** artifact from a successful iOS workflow run and extract the ZIP. Sign and install the IPA with your usual sideloading tool. For an update, keep the same signing identity and app identifier. Keep credentials and signing material on your own machine.

## Features and limits

- Choose Pigeon or Outline under **Settings → App icon** on devices that support alternate icons.
- Switch accounts or renew an expired login. Drafts, the outgoing queue and up to 24 favorite sticker references live with the account. Hold a recent sticker to add or remove a favorite.
- **Allow sending** starts on for each account. Turning it off stops new sends, reactions and notification replies. You can keep typing drafts. Waiting items resume when you turn it back on, subject to the existing expiry and retry limits. Messenger may still deliver messages already handed over.
- Hold a chat for a preview. Opening a chat from the list with more than 60 unread messages starts at the first unread message when its boundary is saved. Open a search hit or a quoted message to read the surrounding history. Return to the latest messages to resume normal read receipts. Tap an outgoing text to see its delivery status.
- From shared media, choose **Show in chat** or reply to the selected photo or video. Retry a failed download in the viewer. Eligible stills can show more detail when enlarged. HD sends keep up to 16 megapixels within an 8 MB JPEG limit. Compatible H.264 videos can skip re-encoding.
- **Data saver** limits automatic media downloads on expensive networks. iOS Low Data Mode also works independently on Wi-Fi. Cached media and embedded previews stay available. Tap a photo, video or sticker to load it.
- **Recent chat shortcuts** is off by default. Enabling it lets iOS display up to four chat names when you hold the app icon. App lock disables shortcuts. The new message screen accepts supported Messenger and Facebook chat links. A received contact card can open the system editor for review before you save it.
- Review photo batches, reply with attachments, forward messages and retry queued texts. Tap the microphone for hands-free recording or hold and release to send. Slide up to lock or slide across to cancel.
- VoiceOver can adjust voice playback in ten-second steps. Disconnecting headphones pauses playback.
- Stories and Notes are optional. Automatic photo saving requires an explicit opt-in and Photos access. Up to 128 pending photos can retry after a failed download or when data restrictions lift. Locking the app, disabling saving or changing accounts discards pending saves. View-once media closes when the app becomes inactive or detects recording or mirroring. Still screenshots remain possible.
- Voice and video calls run in Pigeon for supported chats. Incoming calls depend on a running connection. This build has no PushKit or CallKit delivery to wake a suspended app.
- Message and reaction alerts use local notifications. Background refresh timing is controlled by iOS. This build does not register for remote push.
- Files can be opened in Pigeon through the system document menu. There is no dedicated share extension or floating chat bubble.

The demo tests use synthetic data. Check real delivery, calls, camera and audio routes, streaming playback and Photos permissions on a signed device build before relying on them.
