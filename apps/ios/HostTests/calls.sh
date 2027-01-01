#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/../../.." && pwd)
cd "$root"
export CARGO_TARGET_DIR="$root/target/calls"
swiftc="${SWIFTC:-swiftc}"
case "${1:---host-only}" in
    --host-only) bridge=false ;;
    --with-bridge) bridge=true ;;
    *) echo "Usage: $0 [--host-only|--with-bridge]" >&2; exit 2 ;;
esac
mkdir -p "$CARGO_TARGET_DIR/swift-tests"
out="$CARGO_TARGET_DIR/swift-tests"
export CLANG_MODULE_CACHE_PATH="$out/modules"
if $bridge; then
    cargo test -p messenger-ios --offline --locked -j 3
    cargo build -p messenger-ios --offline --locked -j 3
fi
"$swiftc" -swift-version 5 -warnings-as-errors apps/ios/Pigeon/CallState.swift apps/ios/HostTests/CallStateTests.swift -o "$out/state"
"$out/state"
"$swiftc" -swift-version 5 -warnings-as-errors apps/ios/Pigeon/CallState.swift apps/ios/Pigeon/Call.swift apps/ios/HostTests/CallControllerTests.swift -o "$out/controller"
"$out/controller"
if $bridge; then
    "$swiftc" -swift-version 5 -import-objc-header crates/messenger-ios/include/pigeon.h \
    apps/ios/Pigeon/CallBridge.swift apps/ios/HostTests/CallBridgeTests.swift "$CARGO_TARGET_DIR/debug/libpigeon.a" \
    -Xlinker -lm -Xlinker -ldl -Xlinker -lpthread -o "$out/bridge"
    "$out/bridge"
fi
"$swiftc" -frontend -parse -swift-version 5 -target arm64-apple-ios16.0 apps/ios/Pigeon/Call*.swift
"$swiftc" -frontend -parse -swift-version 5 -target arm64-apple-ios16.0 -D DEMO apps/ios/Pigeon/Call*.swift
echo "Call sources: production and DEMO iOS 16 syntax parsing passed (Apple SDK typecheck not run)."
