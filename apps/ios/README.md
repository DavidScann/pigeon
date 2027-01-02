# Pigeon for iPhone and iPad

Pigeon runs on iOS 16 or later. SwiftUI screens in `Pigeon/` use the same Rust client as the Android app. Most operations go through `Engine.swift` and the JSON bridge in `crates/messenger-android/src/app_bridge.rs` and `web_connector/app.rs`. Calls also use the native audio and video functions in `crates/messenger-ios/include/pigeon.h`.

## Build and test

Run these commands from the repository root.

| Command | Requirements and result |
| --- | --- |
| `apps/ios/host-tests.sh` | Linux with Bash, Python 3, Swift (tested with 6.1.2 in Swift 5 mode), Rust and the locked Cargo dependencies cached locally. Runs synthetic Swift tests, Rust tests and the Swift/C/Rust demo inbox. Set `SWIFTC` to choose a compiler. Install Pillow for decoded image comparisons. |
| `bash apps/ios/HostTests/calls.sh --with-bridge` | Also checks native call handles, consent and PCM defaults across Swift, C and Rust. |
| `apps/ios/HostTests/DemoInbox.sh` | Part of the Linux suite. Runs the production Swift models and C bridge against a disposable Rust inbox, including unread boundaries, delivery status and gallery replies. |
| `apps/ios/HostTests/HDPhotoTests.sh` | Checks the HD photo size and quality limits. On macOS this also runs ImageIO against synthetic photos with rotation, transparency and embedded private metadata. |
| `bash apps/ios/HostTests/AppleSticker.sh` | On macOS, converts a transparent PNG with ImageIO and the production Rust WebP encoder, then decodes and checks the pixels. |
| `python3 apps/ios/HostTests/SoundNoteTests.py --require-apple` | On macOS, encodes generated audio as AAC and checks duration, waveform, decoding, cancellation and file cleanup. |
| `python3 apps/ios/HostTests/VideoPreparationTests.py --require-apple` | On macOS, creates and decodes MP4 and MOV clips, including HEVC, HDR, 60 fps, portrait and mirrored video. Checks the full duration, sound, orientation, metadata removal, bitrate fallback and cancellation. |
| `bash apps/ios/HostTests/ConversationPaging.sh` | Exercises saved and remote continuations, gaps, cancellation, account changes and overlapping refreshes. The simulator's `-demo-long-history` fixture also checks scrolling beyond the first 60 messages and returning to the latest message. |
| `apps/ios/build.sh device` | Mac with Xcode 26, XcodeGen and the Rust target `aarch64-apple-ios`. Creates the unsigned `apps/ios/Generated/Pigeon.ipa`. |
| `apps/ios/build.sh simulator` | Same Mac tools with `aarch64-apple-ios-sim`. Builds the arm64 simulator app and UI tests with a synthetic inbox. |
| `apps/ios/pictures.sh` | After the simulator build, runs XCTest and collects iPhone and iPad screenshots in `apps/ios/Generated/pictures/`. |

On `feat/ios-parity`, ordinary pushes type-check the phone and demo builds. Include `[build]` in the tip commit message for the unsigned IPA and simulator suite, or `[test]` for the simulator alone. These two triggers also work on `feat/ios`. CI adds 11 to the workflow run number to keep new builds above the original repository’s build 11. Numbered `ios-` tags request a full build and `ios-check-` tags request a type check.

## Layout and accessibility

The interface follows Apple’s guidance on [layout](https://developer.apple.com/design/human-interface-guidelines/layout), [lists](https://developer.apple.com/design/human-interface-guidelines/lists-and-tables), [typography](https://developer.apple.com/design/human-interface-guidelines/typography) and [buttons](https://developer.apple.com/design/human-interface-guidelines/buttons). The row spacing and maximum widths below are Pigeon design choices.

- Chats, search, folders and contact pickers share plain list margins. At the default text size, a 50-point photo with 7 points above and below gives a conversation row about 64 points of height. The row grows with text. At larger sizes, the timestamp and status move below the preview.
- Menu, settings, profiles, account management and share sheets keep system sections. On iOS 17 and later they use compact section spacing. iOS 16 keeps the system spacing between groups.
- Welcome, lock and invitation screens keep actions near the prompt and scroll when space runs out. The PIN screen keeps its actions above the keyboard.
- The composer measures available space and moves attachments above the field when needed. The conversation and composer share a 720-point maximum width. Notes, music, stories, calls and media use scrollable controls or adaptive grids where labels need more room.

When adjusting spacing, check the simulator pictures in light and dark mode, at accessibility text sizes and on iPad. Check that note and story taps stay separate, previews and timestamps remain legible, and the keyboard leaves the active field reachable. The host suite exercises composer geometry. The simulator suite checks default row spacing, 44-point targets, and large-text layout using the demo inbox.

## Install a test build

Download the **Pigeon-ipa** artifact from a successful iOS workflow run and extract the ZIP. Sign and install the IPA with your usual sideloading tool. For an update, keep the same signing identity and app identifier. Keep credentials and signing material on your own machine.

## Share from other apps

Use **Open in Pigeon** for a document. For an action in the iOS Share Sheet, set up a shortcut once for each input type you want.

1. In Shortcuts, create a shortcut and enable **Show in Share Sheet** in its details.
2. For text and URLs, add **Share Text or Link with Pigeon**. For images, videos or files, use **Share Files with Pigeon**. Set the action’s input to **Shortcut Input** and choose the matching input types at the top of the shortcut.
3. Save it, then choose your shortcut in another app’s Share Sheet. Pigeon must be unlocked and signed in. Close any open sheet first.
4. Review the message or remove unwanted files. You can add a caption to one photo or video. Tap **Choose chats**, then **Send** beside each intended destination. Opening a share never sends it automatically.

Each share accepts up to 20,000 UTF-8 bytes of text or 30 nonempty files up to 100 MB each. A failed import discards the entire selection. Individual chats can have lower send limits. Pigeon clears the review when you lock the app or change accounts. These actions use Shortcuts and require no shared app group. The IPA has no dedicated share extension.

## Features and limits

- Ordinary chats open at the newest saved page. Scrolling toward the top starts loading the previous page about 12 rows before the edge. An initial check for missing encrypted history or a gap in saved messages can still require a network round trip. A live refresh rechecks displayed messages for edits and expiry.
- For a video attachment, Pigeon can reuse compatible H.264 or convert to H.264 with AAC audio at up to 720p and 30 fps. The source limit is 30 minutes or 4 GB. If the standard exports exceed the chat’s limit, Pigeon tries a lower bitrate based on the full duration. Failed conversion leaves the video unsent. **Send as file** uses the document path and its own limits.

- In **Chats**, tap the top-left menu to open message requests, Archive, Spam, history recovery or Settings. Tap your name in Menu to switch accounts. Use the filter button next to the compose button to show only unread chats. Tap it again for all chats.
- Pigeon checks for secure storage when encrypted chats connect. If Messenger reports a PIN and enough attempts, **Restore chat history** opens once per account. Choose **Not now** to skip it. Return through **Menu → Restore chat history** or at the beginning of an encrypted chat. Pigeon only submits a PIN after confirmation. Open a chat and scroll up to load older messages. Empty encrypted chats request their first page automatically after restoration.
- In a chat, tap its title and choose **Theme** to preview light and dark colors. Choose **Use on this device** for a local override. Where supported, you can change the theme for everyone. **Reset** clears the local override and shows the shared theme again. Saved themes and backgrounds work offline. Data saver can defer background downloads.
- Tap **Show updates** above your chats to enable Notes and Stories. With no active contacts, the button reads **Show notes and stories**. Tap a note bubble to read it, a ring to open a story or the plus on your photo to add a story. **Menu → Settings → Notes and stories** hides the row’s updates. **Typing and read receipts** also controls story views. Enabling the row leaves that choice unchanged.
- When **See when others are active** is on, the row includes people active in the last hour. A green dot means active now. A minute badge shows how long ago they were active. Open Search with an empty field to revisit up to ten recent chat destinations. You can remove a chat without deleting its messages or your earlier searches.
- **Mute** lets you choose this device or, where supported, your Messenger account. The two settings are independent. Open chats indicate when messages disappear, including after being seen.
- If Pigeon can’t read the inbox or save a draft, use **Retry**. While a save is failing, pending edits only stay in memory. Keep Pigeon open until the warning clears.

- Choose Pigeon or Outline under **Settings → App icon** on devices that support alternate icons.
- Switch accounts or renew an expired login. Drafts, the outgoing queue and up to 24 favorite sticker references live with the account. Use the smiley beside the message field for stickers and GIFs. Hold a recent sticker to add or remove a favorite.
- **Allow sending** starts on for each account. Turning it off stops new sends, reactions and notification replies. You can keep typing drafts. Waiting items resume when you turn it back on, subject to the existing expiry and retry limits. Messenger may still deliver messages already handed over.
- Reactions, edits, unsends, bumps, locations and plain-chat sticker requests can wait offline in memory for up to 24 hours. Open the clock in **Chats** to see or cancel waiting actions before sending starts. Quitting the app clears them. An uncertain send is never retried automatically. Encrypted stickers use the file upload path.
- **Typing and read receipts** and notification previews are saved per account. Activity sharing starts off for new accounts. An upgrade keeps explicit choices for the previously selected account. Muted chats stay quiet unless you turn on **Mentions and replies** for that chat.
- Hold a chat for a preview. Opening a chat from the list with more than 60 unread messages starts at the first unread message when its boundary is saved. Open a search hit or a quoted message to read the surrounding history. Return to the latest messages to resume normal read receipts. Tap an outgoing text to see its delivery status.
- In shared media, open older photos, videos or files directly in unencrypted chats. **Show in chat**, **Reply** and **React** require a saved message. Tap your reaction again to remove it. Retry a failed download in the viewer. Eligible stills can show more detail when enlarged. HD sends keep up to 16 megapixels within an 8 MB JPEG limit. Compatible H.264 videos can skip re-encoding.
- **Send as file** removes private metadata from supported JPEG, PNG, APNG and WebP copies up to 32 MB when it can preserve rendering. Other files may retain location and camera details. Review the filename and content too.
- **Data saver** limits automatic media downloads on expensive networks. iOS Low Data Mode also works independently on Wi-Fi. Cached media and embedded previews stay available. Tap a photo, video or sticker to load it.
- **Recent chat shortcuts** is off by default. Enabling it lets iOS display up to four chat names when you hold the app icon. App lock disables shortcuts. The new message screen accepts supported Messenger and Facebook chat links. A received contact card can open the system editor for review before you save it.
- Review photo batches, reply with attachments, forward messages and retry queued texts. Tap the microphone for hands-free recording or hold and release to send. Slide up to lock or slide across to cancel.
- VoiceOver can adjust voice playback in ten-second steps. Disconnecting headphones pauses playback.
- In encrypted chats, compatible audio attachments become playable AAC voice messages with a waveform. **Send as file** keeps the original audio format. Pigeon also uses a file if conversion fails or the recording is too long.
- Automatic photo saving requires an explicit opt-in and Photos access. Up to 128 pending photos can retry after a failed download or when data restrictions lift. Locking the app, disabling saving or changing accounts discards pending saves. View-once media closes when the app becomes inactive or detects recording or mirroring. Still screenshots remain possible.
- Enable **Notes and stories** to search for music, preview and trim a clip, or play music on a received Note. Review the audience and press **Post** to publish.
- Minimize a call to use Pigeon. Tap the banner to return, or swipe it up or down to move it. Choose an audio route from the call controls and drag your self-view in a video call. In a group audio call, search for people or confirm **Ring everyone** for up to 50 eligible people. A second incoming call shows a quiet alert.
- Incoming calls depend on a running connection. Ringtone, vibration and ringback work in the foreground subject to system settings. This build has no PushKit or CallKit delivery to wake a suspended app.
- Message and reaction alerts use local notifications. Background refresh timing is controlled by iOS. This build does not register for remote push.
- iOS does not support Pigeon's Android-style floating chat bubble over other apps.

The demo tests use synthetic data. Check real delivery, calls, camera and audio routes, streaming playback and Photos permissions on a signed device build before relying on them.
