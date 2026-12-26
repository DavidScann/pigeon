<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/pigeon-logo-on-black.svg">
    <img src="assets/brand/pigeon-logo-on-white.svg" width="429" alt="Pigeon">
  </picture>
</h1>

<p align="center">A light, native Messenger client for Android.<br>As light as an avian messenger. Get it?</p>

The interface is plain Android views, and everything behind it is Rust. An iPhone app is being built on the
same core.

> **Pigeon is unofficial.** It is not made, endorsed or supported by Meta. Meta does not document the interfaces it
> uses, and they can stop working at any time. Using it may break Meta's terms and could get an account restricted.
> It has had no security audit.

## What works

- One-to-one chats with end-to-end encryption, and ordinary chats and groups
- Photos, videos, files, voice messages, stickers, GIFs, replies, reactions, edits and unsends
- Notes and stories, search, chat themes, notifications with reply, bubbles
- Writing without a connection: messages wait and go by themselves

Calls open Meta's own app. Encrypted groups are not supported. The [feature inventory](docs/feature-inventory.md)
compares the app with Messenger line by line, and says what was only tested offline.

## Your login

You sign in on Facebook's own page, inside the app. Pigeon never sees the password. It keeps the session cookies on the
phone, encrypted with a key in Android's Keystore. It talks to Meta's servers, to GIPHY's when a chat
shows a GIF from there, and to the sites of links it previews.

## Build

You need Linux, a stable Rust toolchain, a JDK, and an Android SDK with platform 35, build tools 35.0.0 and
NDK 27.1.12297006.

```sh
rustup target add aarch64-linux-android
cargo fetch --locked
python3 tools/native-android-build/build.py --abi arm64-v8a --output artifacts/pigeon
```

The signed APK is `artifacts/pigeon/messenger-native.apk`. The first build makes a signing key in
`.cache/native-android/`. Keep it, because Android installs an update only when it has the same key.

## Test

```sh
cargo test --locked --workspace --features messenger-android/host-jni
bash apps/android-native/tests/run_regressions.sh
bash tests/run_web_session_regressions.sh
python3 apps/android-native/tests/run_inbox_view_regressions.py
```

`bash tools/native-android-build/check_daily.sh NAME` runs every suite and builds for all three processor types. No
test needs an account. Some need the `org.json` library; point `JSON_JAR` at its jar.

## Where things are

| Folder | What |
| --- | --- |
| `apps/android-native` | The Android app |
| `apps/ios` | The iPhone app |
| `crates/messenger-core` | The local database, and what it does to chats |
| `crates/messenger-protocol` | Facebook's web session and the connection for ordinary chats |
| `crates/messenger-e2ee`, `messenger-signal`, `messenger-history` | Encrypted chats and their history |
| `crates/messenger-android`, `messenger-ios` | What joins the core to each app |
| `docs` | How the [connection](docs/web-session-connector.md) and the [encryption](docs/e2ee-client.md) work |

## Contributing

Make a short branch off `main`, one logical change per commit, each of which builds. Never put real names, message
text, IDs, cookies or anything of Meta's into code, tests or issues. `crates/messenger-signal` is written without
reading GPL or AGPL code; see [its record](crates/messenger-signal/CLEAN-ROOM.md) before changing it.

### Design and motion

Design decisions and animations follow the platforms' own guidelines: Google's
[Material Design](https://m3.material.io), [accessibility](https://developer.android.com/guide/topics/ui/accessibility/apps)
and [haptics](https://developer.android.com/develop/ui/views/haptics/haptics-principles) on Android, and Apple's
[Human Interface Guidelines](https://developer.apple.com/design/human-interface-guidelines) on iOS. In short:

- Motion has a purpose, is quick, and never makes anyone wait. Small things take 50–200 ms.
- With animations turned off everything still works, and motion or colour is never the only sign of something.
- Every gesture has a plain button that does the same, at least 48 dp (Android) or 44 pt (iOS) in size.
- Text has a contrast of at least 4.5:1 in light, dark and every chat theme, and follows the system's text size.

## License

[AGPL-3.0-or-later](LICENSE), except `crates/messenger-e2ee/src/tokens.rs`, whose tables come from
[whatsmeow](https://github.com/tulir/whatsmeow) under the [MPL 2.0](crates/messenger-e2ee/LICENSE-MPL-2.0).

Messenger and Facebook are trademarks of Meta.
