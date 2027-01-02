#!/usr/bin/env bash
# Production Conversation paging against an in-memory bridge; no account or network.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=${SWIFTC:-swiftc}
build=$(mktemp -d "$ios/HostTests/.conversation-paging.XXXXXX")
trap 'rm -rf -- "$build"' EXIT
export CLANG_MODULE_CACHE_PATH="$build/cache"

"$compiler" -swift-version 5 -emit-module -emit-library -module-name SwiftUI \
    -module-cache-path "$build/cache" "$ios/HostTests/ReadVisibilitySwiftUIHost.swift" -o "$build/libSwiftUI.so"
"$compiler" -swift-version 5 -warnings-as-errors -I "$build" -L "$build" -lSwiftUI \
    -Xlinker -rpath -Xlinker "$build" -module-cache-path "$build/cache" \
    "$ios/Pigeon/Engine.swift" "$ios/Pigeon/PhotoRuns.swift" "$ios/Pigeon/ReadVisibility.swift" \
    "$ios/Pigeon/Conversation.swift" "$ios/HostTests/ReadVisibilityHost.swift" \
    "$ios/HostTests/ConversationPagingTests.swift" -o "$build/conversation-paging"
"$build/conversation-paging"
