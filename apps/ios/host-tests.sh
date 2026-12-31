#!/usr/bin/env bash
# Run from a Linux checkout with the locked Cargo dependencies available locally.
set -euo pipefail
cd -- "$(dirname -- "$0")/../.."
export SWIFTC="$(command -v "${SWIFTC:-swiftc}")"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
export CLANG_MODULE_CACHE_PATH="$work/cache"
ios="$PWD/apps/ios"
host="$ios/HostTests"
for suite in "$host"/*.sh; do bash "$suite"; done
for suite in "$host"/*.py; do python3 "$suite"; done
"$SWIFTC" -swift-version 5 -warnings-as-errors -parse-as-library "$host/AttachmentReplyRun.swift" -o "$work/reply"
"$work/reply" "$SWIFTC"
"$SWIFTC" -swift-version 5 -warnings-as-errors -D SEARCH_HOST_TESTS "$ios/Pigeon/SearchData.swift" "$host/SearchHost.swift" "$host/SearchTests.swift" -o "$work/search"
"$work/search"
"$SWIFTC" -swift-version 5 -warnings-as-errors "$ios/Pigeon/VideoPieces.swift" "$host/VideoPiecesTests.swift" -o "$work/pieces"
"$work/pieces"
cargo test --offline --locked -j 3 -p messenger-android --features app-bridge,demo-inbox --lib \
    --test ios_forward_bridge --test ios_offline_send --test ios_photo_savable --test ios_notification_snapshots
