#!/usr/bin/env bash
# Synthetic visibility and production Conversation checks. No SDK, account, network or device.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=swiftc
if [[ -v SWIFTC ]]; then compiler=$SWIFTC; fi
build=$(mktemp -d "$ios/HostTests/.read-visibility.XXXXXX")
trap 'rm -rf -- "$build"' EXIT
export CLANG_MODULE_CACHE_PATH="$build/cache"

"$compiler" -swift-version 5 -emit-module -emit-library -module-name SwiftUI \
    -module-cache-path "$build/cache" "$ios/HostTests/ReadVisibilitySwiftUIHost.swift" -o "$build/libSwiftUI.so"
"$compiler" -swift-version 5 -I "$build" -L "$build" -lSwiftUI \
    -Xlinker -rpath -Xlinker "$build" -module-cache-path "$build/cache" \
    "$ios/Pigeon/Engine.swift" "$ios/Pigeon/PhotoRuns.swift" "$ios/Pigeon/ReadVisibility.swift" \
    "$ios/Pigeon/HistoryRestore.swift" "$ios/Pigeon/InboxPresence.swift" "$ios/Pigeon/Conversation.swift" "$ios/HostTests/ReadVisibilityHost.swift" \
    "$ios/HostTests/ReadVisibilityTests.swift" -o "$build/read-visibility"
"$build/read-visibility"
"$compiler" -frontend -parse -swift-version 5 "$ios/Pigeon/ReadVisibilityGeometry.swift" "$ios/Pigeon/ChatView.swift" \
    "$ios/Tests/ReadVisibilityTests.swift"
echo "Read visibility Swift 5 app syntax passed"
