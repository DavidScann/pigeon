#!/usr/bin/env bash
# Offline production state and outbox regression tests. Only reserved URL strings and generated files are used.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
if [[ -v SWIFTC ]]; then compiler=$SWIFTC; else compiler=swiftc; fi
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
export CLANG_MODULE_CACHE_PATH="$out/modules"

"$compiler" -swift-version 5 -module-cache-path "$out/modules" \
    "$ios/Pigeon/LinkDraft.swift" "$ios/HostTests/LinkDraftTests.swift" -o "$out/link-draft"
"$out/link-draft"

# Supply only the ObservableObject/Published declarations the production outbox imports from SwiftUI.
"$compiler" -swift-version 5 -emit-module -emit-library -module-name SwiftUI \
    -module-cache-path "$out/modules" "$ios/HostTests/LinkDraftSwiftUIHost.swift" -o "$out/libSwiftUI.so"
"$compiler" -swift-version 5 -D LINK_DRAFT_OUTBOX_HOST -I "$out" -L "$out" -lSwiftUI \
    -Xlinker -rpath -Xlinker "$out" -module-cache-path "$out/modules" \
    "$ios/Pigeon/LinkDraft.swift" "$ios/Pigeon/PendingAction.swift" "$ios/Pigeon/Outbox.swift" "$ios/Pigeon/ForwardDelivery.swift" \
    "$ios/HostTests/LinkDraftOutboxHost.swift" "$ios/HostTests/LinkDraftOutboxTests.swift" -o "$out/link-outbox"
"$out/link-outbox"

# Apple frameworks cannot be typechecked by this Linux toolchain; do check their Swift syntax.
"$compiler" -frontend -parse -swift-version 5 "$ios/Pigeon/Composer.swift" \
    "$ios/Pigeon/LinkDraftView.swift" "$ios/Pigeon/LinkDraftPicture.swift"
echo "Outgoing link preview Swift parsing passed"
