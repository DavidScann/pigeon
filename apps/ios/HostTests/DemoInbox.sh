#!/usr/bin/env bash
# Run the same Swift models and C bridge that the simulator uses, with a disposable offline inbox.
set -euo pipefail
cd -- "$(dirname -- "$0")/../../.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cargo build -p messenger-ios --features demo-inbox --offline --locked -j 3
"${SWIFTC:-swiftc}" -swift-version 5 -warnings-as-errors -module-cache-path "$work/modules" \
    -import-objc-header crates/messenger-ios/include/pigeon.h apps/ios/Pigeon/Engine.swift \
    apps/ios/Pigeon/PendingAction.swift apps/ios/Pigeon/ActionRoutes.swift \
    -D SEARCH_HOST_TESTS apps/ios/Pigeon/SearchData.swift apps/ios/HostTests/SearchHost.swift \
    apps/ios/Pigeon/StickerHistory.swift apps/ios/HostTests/DemoInbox.swift \
    "${CARGO_TARGET_DIR:-target}/debug/libpigeon.a" -Xlinker -lm -Xlinker -ldl -Xlinker -lpthread -o "$work/demo"
"$work/demo" "$work"
