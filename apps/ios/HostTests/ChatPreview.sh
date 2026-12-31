#!/usr/bin/env bash
# Foundation-only production preview checks. No SDK, app launch, network or real inbox is used.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
swiftc=${SWIFTC:-swiftc}
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
export CLANG_MODULE_CACHE_PATH="$out/modules"

"$swiftc" -swift-version 5 -module-cache-path "$out/modules" \
    "$ios/Pigeon/ChatPreview.swift" "$ios/HostTests/ChatPreviewTests.swift" -o "$out/chat-preview"
"$out/chat-preview"
"$swiftc" -frontend -parse -swift-version 5 "$ios/Pigeon/"*.swift
"$swiftc" -frontend -parse -swift-version 5 -D DEMO "$ios/Pigeon/"*.swift
"$swiftc" -frontend -parse -swift-version 5 "$ios/Tests/ChatPreviewTests.swift"
echo "Chat preview Swift parsing passed for app, demo and UI regression sources"
