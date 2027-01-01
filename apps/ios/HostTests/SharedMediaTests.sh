#!/usr/bin/env bash
# Offline Foundation tests of production paging, reference validation, cancellation and file presentation.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=${SWIFTC:-swiftc}
shared_media_tests=$(mktemp -d)
trap 'rm -rf -- "$shared_media_tests"' EXIT

"$compiler" -swift-version 5 -warnings-as-errors -D SEARCH_HOST_TESTS -module-cache-path "$shared_media_tests/modules" \
    "$ios/Pigeon/SearchData.swift" "$ios/Pigeon/SharedMediaData.swift" \
    "$ios/HostTests/SearchHost.swift" "$ios/HostTests/SharedMediaTests.swift" -o "$shared_media_tests/shared-media"
"$shared_media_tests/shared-media"
"$compiler" -swift-version 5 -warnings-as-errors -D SEARCH_HOST_TESTS -module-cache-path "$shared_media_tests/modules" \
    "$ios/Pigeon/SearchData.swift" "$ios/HostTests/SearchHost.swift" "$ios/HostTests/SearchTests.swift" -o "$shared_media_tests/search"
"$shared_media_tests/search"
for demo in "" DEMO; do
    options=(); if [[ -n $demo ]]; then options=(-D "$demo"); fi
    "$compiler" -frontend -parse -swift-version 5 "${options[@]}" \
        "$ios/Pigeon/Searching.swift" "$ios/Pigeon/SharedMedia.swift" "$ios/Pigeon/SharedMediaPreview.swift"
done
