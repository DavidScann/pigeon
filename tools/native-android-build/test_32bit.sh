#!/usr/bin/env bash
# The Rust tests as 32-bit Android programs, on this PC. No device needed.
# Usage: test_32bit.sh TARGET_DIR [cargo test arguments]
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
target=$(realpath -m -- "${1:?target directory}"); shift
sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-$HOME/Android/Sdk}}
bin=$sdk/ndk/27.1.12297006/toolchains/llvm/prebuilt/linux-x86_64/bin
export CARGO_NET_OFFLINE=true CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" TMPDIR=$target/tmp
export CARGO_TARGET_I686_LINUX_ANDROID_LINKER=$bin/i686-linux-android26-clang
export CC_i686_linux_android=$bin/i686-linux-android26-clang AR_i686_linux_android=$bin/llvm-ar
export ANDROID_NDK_HOME=$sdk/ndk/27.1.12297006 ANDROID_PLATFORM=android-26
export CARGO_TARGET_I686_LINUX_ANDROID_RUSTFLAGS="-C target-feature=+crt-static"
# Android's 32-bit C library stops at a process ID above 65535, so each program counts from 1 in a namespace of its own.
export CARGO_TARGET_I686_LINUX_ANDROID_RUNNER="unshare --user --map-current-user --pid --fork --mount-proc"
# The tests name their folders after the process ID, which now repeats from run to run.
rm -rf -- "$TMPDIR"; mkdir -p -- "$TMPDIR"
cargo test --locked --offline --no-fail-fast --target i686-linux-android --target-dir "$target" \
    -p messenger-core --features sqlite -p messenger-protocol -p messenger-e2ee -p messenger-signal -p messenger-history -p messenger-call -p messenger-android "$@"
