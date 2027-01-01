#!/usr/bin/env bash
# Production action/outbox state with a synthetic bridge; no accounts, devices, or network.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
if [[ -v SWIFTC ]]; then compiler=$SWIFTC; else compiler=swiftc; fi
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
export CLANG_MODULE_CACHE_PATH="$out/modules"
"$compiler" -swift-version 5 -emit-module -emit-library -module-name SwiftUI \
    -module-cache-path "$out/modules" "$ios/HostTests/OfflineSendSwiftUIHost.swift" -o "$out/libSwiftUI.so"
"$compiler" -swift-version 5 -warnings-as-errors -D OFFLINE_SEND_HOST -I "$out" -L "$out" -lSwiftUI \
    -Xlinker -rpath -Xlinker "$out" -module-cache-path "$out/modules" \
    "$ios/Pigeon/LinkDraft.swift" "$ios/Pigeon/PendingAction.swift" "$ios/Pigeon/Outbox.swift" \
    "$ios/Pigeon/ForwardDelivery.swift" "$ios/HostTests/OfflineSendHost.swift" \
    "$ios/HostTests/PendingActionTests.swift" -o "$out/actions"
"$out/actions"
