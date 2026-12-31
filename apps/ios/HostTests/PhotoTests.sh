#!/usr/bin/env bash
set -euo pipefail
root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
build=$(mktemp -d "$root/HostTests/.photo-tests.XXXXXX")
trap 'rm -rf -- "$build"' EXIT
compiler=${SWIFTC:-swiftc}
"$compiler" -swift-version 5 -D PHOTO_HOST_TESTS -parse-as-library -module-name PigeonPhotoHost \
    -module-cache-path "$build/cache" "$root/Pigeon/Engine.swift" "$root/Pigeon/PhotoRuns.swift" \
    "$root/Pigeon/PhotoLayout.swift" "$root/HostTests/PhotoHost.swift" "$root/HostTests/PhotoTests.swift" -o "$build/photos"
"$build/photos"
# The Linux compiler can parse Apple UI sources but cannot typecheck SwiftUI or UIKit.
"$compiler" -frontend -parse -swift-version 5 "$root/Pigeon/Conversation.swift" "$root/Pigeon/Bubbles.swift" \
    "$root/Pigeon/PhotoSetPage.swift" "$root/Pigeon/Viewer.swift"
