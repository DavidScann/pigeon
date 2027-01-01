#!/usr/bin/env bash
# Synthetic search histories and local bridge answers only; no network, devices or live accounts.
set -euo pipefail
search_ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
search_swift=${SWIFTC:-swiftc}
search_tmp=$(mktemp -d "${TMPDIR:-/tmp}/pigeon-search-recents.XXXXXX")
trap 'rm -rf -- "$search_tmp"' EXIT

"$search_swift" -swift-version 5 -warnings-as-errors -D SEARCH_HOST_TESTS \
    -module-cache-path "$search_tmp/modules" \
    "$search_ios/Pigeon/SearchData.swift" "$search_ios/HostTests/SearchHost.swift" \
    "$search_ios/HostTests/SearchRecentsTests.swift" -o "$search_tmp/recents"
"$search_tmp/recents"
"$search_swift" -frontend -parse -swift-version 5 \
    "$search_ios/Pigeon/Searching.swift" "$search_ios/Tests/SearchRecentsTests.swift"
"$search_swift" -frontend -parse -swift-version 5 -D DEMO \
    "$search_ios/Pigeon/Searching.swift" "$search_ios/Tests/SearchRecentsTests.swift"
