<h1 align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/pigeon-logo-on-black.svg">
    <img src="assets/brand/pigeon-logo-on-white.svg" width="429" alt="Pigeon">
  </picture>
</h1>

<p align="center">A light, native Messenger client for mobile devices*, and now for the desktop†.<br>As light as an avian messenger. Get it?</p>
<p align="center"><i>*iOS support experimental. †Linux and Windows support is experimental.</i></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/preview-dark.webp">
    <img src="assets/brand/preview-light.webp" alt="Pigeon's chat list with notes, an encrypted chat, a themed group and a song note">
  </picture>
</p>

Pigeon seeks to be a lighter, more performant chat client; on a Pixel 9 Pro XL:
| | Pigeon | Messenger |
| --- | --- | --- |
| Cold start, to the first frame | 142 ms | 346 ms |
| Memory, about 10 s after opening | 163–191 MB | 485–526 MB |
| APK size | 13 MB | 115 MB |

<sub>December 2026, Messenger 590.0.0.61.199. Ten cold starts each, median shown. The first frame is not the fully loaded chat list.</sub>

The interface is plain native views, with a Rust core. The iOS application is much the same, only with a Swift frontend.
The desktop application has the same core behind a [GPUI](https://github.com/zed-industries/gpui) window, laid out like Messenger on the web.
A lot of inspiration was taken from [mautrix/meta](https://github.com/mautrix/meta) and [whatsmeow](https://github.com/tulir/whatsmeow), and Pigeon owes a lot of the protocol work to it, with some snippets referenced from both repositories. Thank you to the very nice maintainers of this project. 

> **Pigeon is unofficial.** It is not made, endorsed or supported by Meta. Meta does not document the interfaces it
> uses, and they can stop working at any time. Using it may break Meta's terms and could get an account restricted.
> It has had no security audit. Please do not rely on this as your sole Messenger replacement.

## What works
- One-to-one chats with end-to-end encryption, and ordinary chats and groups
- Basic audio/video call support (may break at any point)
- Calls of ordinary groups: voice on Android and desktop, video on desktop (new)
- Several accounts on Android and desktop, one open at a time
- Photos, videos, files, voice messages, stickers, GIFs, replies, reactions, edits and unsends
- Search and chat themes
- Notifications with reply, bubbles 
- Notes and stories <i>(experimental! Off by default.)</i>


## What doesn't
- Instants. This will not work, unless Meta implements Instants support for the web client.
- Basic Story support. You can see, reply, and react to Stories and Notes, but you cannot create Stories outside of a basic photo.
- Encrypted group chats are UNTESTED, but they SHOULD work.
- among others...

Create an issue if you want to see a feature added!

## Your login

TL;DR: Your own phone stores and uses the session token from logging onto Facebook to act as the web client, while interacting with the API to give messages to you in a nicer interface. 

Pigeon never phones home to anywhere but Meta's own servers and other third parties Meta works with (e.g. GIPHY), as well as other third parties that interact with the app (e.g. when you send a link that can embed).

Your tokens are encrypted with the chosen platform's encrypted vault. (i.e. Android's Keystore, iOS' Keychain, or KWallet or GNOME Keyring on Linux)

## Development & Build

You need Linux (WSL works) (macOS is untested), a stable Rust toolchain, a JDK, and an Android SDK with platform 35, build tools 35.0.0 and
NDK 27.1.12297006.

```sh
rustup target add aarch64-linux-android
cargo fetch --locked
python3 tools/native-android-build/build.py --abi arm64-v8a --output artifacts/pigeon
```

The signed APK is `artifacts/pigeon/messenger-native.apk`. The first build makes a signing key in
`.cache/native-android/`. Keep it, because Android installs an update only when it has the same key.

### Desktop

For Windows x64, see the [build and testing instructions](apps/desktop/windows/README.md).

On Linux you need Wayland or X11, a stable Rust toolchain, the headers of WebKitGTK 4.1, GTK 3, GStreamer,
fontconfig and xkbcommon (`webkit2gtk-4.1 gtk3 gst-plugins-base gst-plugins-good gst-libav fontconfig libxkbcommon-x11`
on Arch; `libwebkit2gtk-4.1-dev libgtk-3-dev libgstreamer-plugins-base1.0-dev gstreamer1.0-plugins-good gstreamer1.0-libav
libfontconfig-dev libxkbcommon-x11-dev` on Debian and Ubuntu), and an open KWallet or GNOME Keyring to keep the login in.
Calls also need CMake to build, and the rest of GStreamer's plugins for the camera and against echo (`cmake
gst-plugins-bad gst-plugins-ugly` on Arch; `cmake gstreamer1.0-plugins-bad gstreamer1.0-plugins-ugly` on Debian and
Ubuntu).

```sh
apps/desktop/linux/install.sh                               # builds it and puts it in ~/.local
cd apps/desktop && cargo run --features demo -- --demo      # a made-up inbox, without an account
```

Logging in happens on Facebook's own page in a small window. It adds the computer to your account's end-to-end encrypted
chats, as the phone app does. On Linux and Windows you can call one person in an encrypted chat or an
ordinary group, with sound and video. This is new and has had little testing. The speaker, microphone, camera and volumes are chosen in the preferences or in the call's
window. Other calls open in the browser, and voice messages open in the system's player. View-once
media can't be opened and voice messages can't be recorded there yet. macOS is untested.

## Test

```sh
cargo test --locked --workspace --features messenger-android/host-jni
(cd apps/desktop && cargo test --locked --features demo)
bash apps/android-native/tests/run_regressions.sh
bash tests/run_web_session_regressions.sh
python3 apps/android-native/tests/run_inbox_view_regressions.py
```

`bash tools/native-android-build/check_daily.sh NAME` runs every suite and builds for all three processor types. No
test needs an account. Some need the `org.json` library; point `JSON_JAR` at its jar.

## Onboarding; where things are

| Folder | What |
| --- | --- |
| `apps/android-native` | The Android app |
| `apps/ios` | The WIP iPhone app |
| `apps/desktop` | The WIP desktop app, a workspace of its own |
| `crates/messenger-core` | The local database, and what it does to chats |
| `crates/messenger-protocol` | Facebook's web session and the connection for ordinary chats |
| `crates/messenger-e2ee`, `messenger-signal`, `messenger-history` | Encrypted chats and their history |
| `crates/messenger-android`, `messenger-ios` | What joins the core to each app |
| `docs` | How the [connection](docs/web-session-connector.md) and the [encryption](docs/e2ee-client.md) work |

## Contributing

Make a short branch off `main`, one logical change per commit, each of which builds. Be careful not to put real names, message
text, IDs, cookies or anything of Meta's into code, tests or issues. `crates/messenger-signal` was written without
opening GPL or AGPL code; see [its record](crates/messenger-signal/CLEAN-ROOM.md) before changing it.

Just a note, if you're going to be contributing things that's going to be changing the UI, make sure to reference [Google's](https://m3.material.io) and [Apple's](https://developer.apple.com/design/human-interface-guidelines) design guidelines, particularly regarding animations and UI design.

## License

Pigeon is free software under the [GNU AGPL, version 3 or later](LICENSE).

I am, however, open to the idea of licensing the parts that aren't taken from third parties upon request, depending on your use case. Feel free to ask me first at
davidscann@saltcute.moe. [LICENSING.md](LICENSING.md) has the details and lists the parts by others.

Messenger and Facebook are trademarks of Meta.
