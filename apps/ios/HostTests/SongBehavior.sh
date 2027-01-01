#!/usr/bin/env bash
set -euo pipefail
song_root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)"
song_tmp="$(mktemp -d /tmp/pigeon-song-tests.XXXXXX)"
trap 'rm -rf -- "$song_tmp"' EXIT
song_swift="${SWIFTC:-swiftc}"
"$song_swift" -swift-version 5 -warnings-as-errors -module-cache-path "$song_tmp/cache" \
    "$song_root/apps/ios/Pigeon/StoryData.swift" \
    "$song_root/apps/ios/Pigeon/SongData.swift" \
    "$song_root/apps/ios/Pigeon/NoteFlow.swift" \
    "$song_root/apps/ios/Pigeon/SongFlow.swift" \
    "$song_root/apps/ios/Pigeon/SongPieces.swift" \
    "$song_root/apps/ios/HostTests/SongBehaviorTests.swift" \
    -o "$song_tmp/song-tests"
"$song_tmp/song-tests"
"$song_swift" -frontend -parse -swift-version 5 \
    "$song_root/apps/ios/Pigeon/NoteSheet.swift" \
    "$song_root/apps/ios/Pigeon/SongPicker.swift" \
    "$song_root/apps/ios/Pigeon/SongTimeline.swift" \
    "$song_root/apps/ios/Pigeon/SongAudio.swift"
