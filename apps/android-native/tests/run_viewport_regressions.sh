#!/usr/bin/env bash
set -euo pipefail
viewport_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
viewport_out=${1:-"$viewport_root/artifacts/native-viewport-host-tests"}
mkdir -p "$viewport_out"
javac --release 8 -encoding UTF-8 -d "$viewport_out" \
    "$viewport_root/apps/android-native/src/org/messengpui/nativeapp/NativeListViewport.java" \
    "$viewport_root/apps/android-native/tests/recycling-host/NativeListViewportTest.java"
java -cp "$viewport_out" org.messengpui.nativeapp.NativeListViewportTest
