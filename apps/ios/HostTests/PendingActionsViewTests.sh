#!/usr/bin/env bash
# Synthetic production queue/presentation tests and Swift 5 parsing; no Apple SDK or live bridge.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=${SWIFTC:-swiftc}
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
export CLANG_MODULE_CACHE_PATH="$out/modules"

"$compiler" -swift-version 5 -emit-module -emit-library -module-name SwiftUI \
    -module-cache-path "$out/modules" "$ios/HostTests/OfflineSendSwiftUIHost.swift" -o "$out/libSwiftUI.so"
"$compiler" -swift-version 5 -warnings-as-errors -D OFFLINE_SEND_HOST -I "$out" -L "$out" -lSwiftUI \
    -Xlinker -rpath -Xlinker "$out" -module-cache-path "$out/modules" \
    "$ios/Pigeon/LinkDraft.swift" "$ios/Pigeon/PendingAction.swift" "$ios/Pigeon/Outbox.swift" \
    "$ios/Pigeon/ForwardDelivery.swift" "$ios/Pigeon/PendingActionsViewState.swift" \
    "$ios/HostTests/OfflineSendHost.swift" "$ios/HostTests/PendingActionsViewTests.swift" -o "$out/views"
"$out/views"
for mode in normal demo; do
    flags=()
    if [[ $mode == demo ]]; then flags=(-D DEMO); fi
    "$compiler" -frontend -parse -swift-version 5 "${flags[@]}" \
        "$ios/Pigeon/PendingActionsView.swift" "$ios/Pigeon/PendingActionsViewState.swift" \
        "$ios/Pigeon/ChatView.swift" "$ios/Pigeon/ChatsView.swift" "$ios/Pigeon/Composer.swift" "$ios/Pigeon/Bubbles.swift"
done
echo "Pending action views: Swift 5 normal and DEMO syntax passed"
