#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# Use the production file store with a minimal Combine stand-in on Linux.
sed -e 's/^import SwiftUI$/import Foundation/' -e '/^enum Choice {/,$d' Pigeon/Keep.swift > "$work/Keep.swift"
"${SWIFTC:-swiftc}" -swift-version 5 -warnings-as-errors -D SEARCH_HOST_TESTS \
    HostTests/SearchHost.swift "$work/Keep.swift" Pigeon/AutoSave.swift Pigeon/StickerHistory.swift HostTests/StickerHistoryTests.swift -o "$work/history"
"$work/history"
