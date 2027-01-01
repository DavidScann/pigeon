#!/usr/bin/env bash
# Offline production logic and source parsing; no Apple SDK or account is required.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
swiftc=${SWIFTC:-swiftc}
out=$(mktemp -d)
trap 'rm -rf -- "$out"' EXIT
export CLANG_MODULE_CACHE_PATH="$out/modules"

"$swiftc" -swift-version 5 -module-cache-path "$out/modules" \
    "$ios/Pigeon/StoryData.swift" "$ios/Pigeon/StoryFlow.swift" "$ios/HostTests/StoryTests.swift" -o "$out/stories"
"$out/stories"
python3 - "$ios/Pigeon/StoryFeed.swift" "$out/StoryFeedCore.swift" "$out/StoryFilesCore.swift" <<'PY'
import pathlib, sys
source = pathlib.Path(sys.argv[1]).read_text()
core = source.split("/// Ephemeral files named only", 1)[0]
assert "@MainActor final class StoryFeed" in core
pathlib.Path(sys.argv[2]).write_text(core.replace("import SwiftUI", "import Foundation", 1))
files = source.split("@MainActor final class StoryFiles", 1)[1].split("@MainActor struct StoryTray", 1)[0]
# Linux Foundation has no iOS data-protection attribute. All file handling is production code.
files = files.replace("[.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]", "[:]")
pathlib.Path(sys.argv[3]).write_text("import Foundation\n@MainActor final class StoryFiles" + files)
PY
"$swiftc" -swift-version 5 -module-cache-path "$out/modules" \
    "$ios/Pigeon/StoryData.swift" "$ios/Pigeon/StoryFlow.swift" "$out/StoryFeedCore.swift" "$ios/HostTests/StoryFeedTests.swift" -o "$out/story-feed"
"$out/story-feed"
"$swiftc" -swift-version 5 -module-cache-path "$out/modules" \
    "$ios/Pigeon/StoryData.swift" "$ios/Pigeon/StoryFlow.swift" "$out/StoryFilesCore.swift" "$ios/HostTests/StoryFileTests.swift" -o "$out/story-files"
"$out/story-files"
"$swiftc" -frontend -parse -swift-version 5 "$ios/Pigeon/"Story*.swift "$ios/Pigeon/ChatsView.swift" "$ios/Pigeon/SettingsView.swift"
"$swiftc" -frontend -parse -swift-version 5 -D DEMO "$ios/Pigeon/"Story*.swift "$ios/Pigeon/NoteFlow.swift" "$ios/Pigeon/NoteSheet.swift"
"$swiftc" -frontend -parse -swift-version 5 "$ios/Tests/StoryTests.swift"
echo "Stories Swift parsing passed for app, demo and UI regression sources"
