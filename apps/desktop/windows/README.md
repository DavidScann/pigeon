# Pigeon for Windows x64

Extract the whole ZIP before opening `Pigeon.exe`. Keep the DLLs and the `lib` folder beside it.
Login uses Microsoft Edge WebView2 Runtime. Windows needs its media components for camera capture.
The portable build includes the GStreamer runtime, WASAPI audio, Media Foundation camera support,
OpenH264, and software playback codecs. It runs directly on Windows.

## Build on Linux

From the repo root, with Rust 1.92 or newer, MinGW-w64 GCC and binutils, CMake, pkg-config, Python 3,
curl, zip, unzip, Wine with 32-bit program support, Xvfb, xvfb-run and xauth installed, run

```sh
rustup target add x86_64-pc-windows-gnu
apps/desktop/windows/build.sh
```

The first run downloads the official MinGW GStreamer 1.28.10 installer and Microsoft Windows SDK CPP
package, verifies their SHA-256 digests and caches only the needed SDK files and compiled shaders under
`.cache/windows`. The media SDK cache is about 241 MiB. Wine runs the
installer and Microsoft's shader compiler in a private prefix. Cargo cross-compiles the locked Rust
dependencies and the app. Each run stages a fresh directory under `target` and prints the executable
and ZIP paths. The ZIP contains only the app, its runtime dependencies and licenses. The default
build skips link-time optimization to keep iteration quick. Set `CARGO_PROFILE_RELEASE_LTO=thin`
to enable it.

## Test from Linux

```sh
apps/desktop/windows/test.sh
PROTON_DIR="$HOME/.steam/root/compatibilitytools.d/GE-Proton11-19-x86_64" apps/desktop/windows/test.sh
```

These run the Windows tests under Wine or GE-Proton's Wine runtime. They use synthetic media and
separate prefixes. Staged test files are removed when the runner exits. Tests cover creating a fresh
inbox, replay from a path with spaces and Unicode, conversion of animated GIFs to MP4, device
selection, echo cancellation and camera loopback. To run just the
player test, append `the_player_reads`. Wine and Proton can fail on Direct Manipulation or DXGI
composition when opening the full app. Use Windows for the UI and hardware checks.

## Check playback without an account

Run `apps/desktop/windows/build.sh demo` on Linux. Copy the printed executable's whole folder to
Windows. In PowerShell in that folder, point the demo at a local MP4 and start it.

```powershell
$env:PIGEON_DEMO_FILM = (Resolve-Path .\sample.mp4).Path
.\Pigeon.exe --demo
```

Open Jordan Lee's chat, click the video and press Space to pause or resume. The demo uses a
synthetic camera for a one-to-one call. The regular release does not include the demo inbox.

## Optional local Windows VM

On this Arch Linux host the helper uses QEMU with KVM, swtpm, OVMF and genisoimage. On other
distributions set `OVMF_DIR` to the folder containing `OVMF_CODE.4m.fd` and `OVMF_VARS.4m.fd`.
The VM has 4 GiB of RAM, a sparse 80 GiB virtual disk in `.cache/windows/vm`, a virtual TPM,
disconnected audio and no network, shared folders, pass-through devices or physical disks.
Keep that folder while using the guest. The disk can grow as Windows writes to it.

```sh
apps/desktop/windows/vm.sh check
apps/desktop/windows/vm.sh install /path/to/windows-11.iso
apps/desktop/windows/vm.sh run
```

The check initializes the virtual hardware with the CPU paused and exits. Install starts interactive
Windows setup with your own installation media. Use an edition and setup method that supports offline
installation. Shut the guest down before running the next command. Each run attaches a read-only
PIGEON CD with the current app and tests. Copy the folders to the guest, run
`Tests\Pigeon.exe --test-threads=1` from a terminal and open `Pigeon\Pigeon.exe` to check window
startup. A networked Windows PC is still needed for login, real calls and hardware checks.

Before sharing a release, play a video with audio, pause, seek, replay and change volume. Check
an animated GIF in both regular and encrypted chats, then try an encrypted one-to-one call,
switch devices, mute and toggle the camera. Quit and reopen to check login persistence.
