#!/usr/bin/env bash
# Offline planner and delivery checks. Delivery uses in-memory Apple API stand-ins, not an SDK.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
notice_swift=${SWIFTC:-swiftc}
notice_tmp=$(mktemp -d "${TMPDIR:-/tmp}/pigeon-notices.XXXXXX")
trap 'rm -rf -- "$notice_tmp"' EXIT

"$notice_swift" -swift-version 5 -module-cache-path "$notice_tmp/modules" \
    Pigeon/NoticePlanner.swift HostTests/NoticePlannerChecks.swift -o "$notice_tmp/planner"
"$notice_tmp/planner"

sed -e '/^import BackgroundTasks$/d' -e 's/^import SwiftUI$/import Foundation/' \
    -e '/^import UserNotifications$/d' Pigeon/Notices.swift > "$notice_tmp/Notices.swift"
"$notice_swift" -swift-version 5 -module-cache-path "$notice_tmp/modules" \
    Pigeon/NoticePlanner.swift "$notice_tmp/Notices.swift" HostTests/NoticeDeliveryChecks.swift -o "$notice_tmp/delivery"
"$notice_tmp/delivery"

"$notice_swift" -frontend -parse Pigeon/*.swift
