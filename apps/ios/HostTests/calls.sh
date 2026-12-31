#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
export CARGO_TARGET_DIR="$root/target/calls"
swiftc="${SWIFTC:-swiftc}"
mkdir -p "$CARGO_TARGET_DIR/swift-tests"
out="$CARGO_TARGET_DIR/swift-tests"
export CLANG_MODULE_CACHE_PATH="$out/modules"
cargo test -p messenger-ios --offline --locked -j 3
cargo build -p messenger-ios --offline --locked -j 3
"$swiftc" -swift-version 5 apps/ios/Pigeon/CallState.swift apps/ios/HostTests/CallStateTests.swift -o "$out/state"
"$out/state"
"$swiftc" -swift-version 5 apps/ios/Pigeon/CallState.swift apps/ios/Pigeon/Call.swift apps/ios/HostTests/CallControllerTests.swift -o "$out/controller"
"$out/controller"
"$swiftc" -swift-version 5 -import-objc-header crates/messenger-ios/include/pigeon.h \
    apps/ios/Pigeon/CallBridge.swift apps/ios/HostTests/CallBridgeTests.swift "$CARGO_TARGET_DIR/debug/libpigeon.a" \
    -Xlinker -lm -Xlinker -ldl -Xlinker -lpthread -o "$out/bridge"
"$out/bridge"
"$swiftc" -frontend -parse -swift-version 5 apps/ios/Pigeon/*.swift
"$swiftc" -frontend -parse -swift-version 5 -D DEMO apps/ios/Pigeon/*.swift
