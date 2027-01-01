#!/usr/bin/env bash
set -euo pipefail

# Run from any working directory. Only Swift/Foundation and the synthetic bridge are used.
note_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)"
note_tmp="$(mktemp -d /tmp/pigeon-note-tests.XXXXXX)"
trap 'rm -rf -- "$note_tmp"' EXIT
note_swift="${SWIFTC:-swiftc}"
"$note_swift" -swift-version 5 -module-cache-path "$note_tmp/cache" \
    "$note_root/apps/ios/Pigeon/StoryData.swift" \
    "$note_root/apps/ios/Pigeon/SongData.swift" \
    "$note_root/apps/ios/Pigeon/NoteFlow.swift" \
    "$note_root/apps/ios/HostTests/NoteBehaviorTests.swift" \
    -o "$note_tmp/note-tests"
"$note_tmp/note-tests"
