#!/usr/bin/env bash
# Synthetic host data only; no Apple SDK, accounts, network or devices.
set -euo pipefail
shortcuts_ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
shortcuts_swift=${SWIFTC:-swiftc}
shortcuts_tmp=$(mktemp -d "${TMPDIR:-/tmp}/pigeon-chat-shortcuts.XXXXXX")
trap 'rm -rf -- "$shortcuts_tmp"' EXIT

# Linux has no UIKit/main-run-loop delivery. Keep production logic and delegate methods;
# substitute UIKit types and deliver synthetic notifications on the calling MainActor.
sed -e 's/^import UIKit$/import Foundation/' -e 's/queue: \.main)/queue: nil)/' \
    "$shortcuts_ios/Pigeon/ChatShortcutsApp.swift" > "$shortcuts_tmp/ChatShortcutsApp.swift"

"$shortcuts_swift" -swift-version 5 -strict-concurrency=complete -warnings-as-errors -parse-as-library \
    -module-cache-path "$shortcuts_tmp/cache" \
    "$shortcuts_ios/Pigeon/ChatShortcuts.swift" "$shortcuts_tmp/ChatShortcutsApp.swift" \
    "$shortcuts_ios/HostTests/ChatShortcutsHost.swift" "$shortcuts_ios/HostTests/ChatShortcutsTests.swift" \
    -o "$shortcuts_tmp/chat-shortcuts"
"$shortcuts_tmp/chat-shortcuts"
"$shortcuts_swift" -frontend -parse -swift-version 5 \
    "$shortcuts_ios/Pigeon/ChatShortcuts.swift" "$shortcuts_ios/Pigeon/ChatShortcutsApp.swift" \
    "$shortcuts_ios/Pigeon/ChatShortcutsSetting.swift" "$shortcuts_ios/Pigeon/PigeonApp.swift" \
    "$shortcuts_ios/Pigeon/SettingsView.swift"
echo 'Chat shortcut Swift 5 app syntax passed'
