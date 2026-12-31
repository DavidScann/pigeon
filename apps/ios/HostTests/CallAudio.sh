#!/usr/bin/env bash
# Synthetic PCM/teardown checks; no Apple SDK, device, account, or network needed.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=${SWIFTC:-swiftc}
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
export CLANG_MODULE_CACHE_PATH="$out/modules"

"$compiler" -swift-version 5 -warnings-as-errors -module-cache-path "$out/modules" \
    "$ios/Pigeon/CallAudioBuffers.swift" "$ios/HostTests/CallAudioTests.swift" -o "$out/call-audio"
"$out/call-audio"
"$compiler" -frontend -parse -swift-version 5 -target arm64-apple-ios16.0 \
    "$ios/Pigeon/CallAudio.swift" "$ios/Pigeon/CallAudioBuffers.swift"
echo "Call audio iOS 16 Swift syntax checks passed"
