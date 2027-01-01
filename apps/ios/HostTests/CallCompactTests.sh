#!/usr/bin/env bash
set -euo pipefail

# Synthetic layout and iOS source syntax only. No Apple SDK, device or call.
compact_ios=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
compact_swiftc=${SWIFTC:-swiftc}
compact_work=$(mktemp -d /tmp/pigeon-call-compact.XXXXXX)
trap 'rm -rf -- "$compact_work"' EXIT

# Exercise the actual arithmetic kept in CallScreen, without stubbing SwiftUI.
python3 - "$compact_ios/Pigeon/CallScreen.swift" "$compact_work/Layout.swift" <<'PY'
from pathlib import Path
import sys
source = Path(sys.argv[1]).read_text()
layout = 'struct CallCompactLayout {' + source.split('struct CallCompactLayout {', 1)[1]
layout = layout.split('\nprivate struct CallHeaderHeight:', 1)[0]
Path(sys.argv[2]).write_text('import Foundation\n' + layout)
PY

"$compact_swiftc" -module-cache-path "$compact_work/modules" -swift-version 5 \
    -strict-concurrency=complete -warnings-as-errors \
    "$compact_ios/Pigeon/CallStageLayout.swift" "$compact_work/Layout.swift" \
    "$compact_ios/HostTests/CallCompactTests.swift" -o "$compact_work/tests"
"$compact_work/tests"
for compact_mode in production demo; do
    compact_flags=()
    if [ "$compact_mode" = demo ]; then compact_flags=(-D DEMO); fi
    "$compact_swiftc" -frontend -parse -target arm64-apple-ios16.0 -swift-version 5 \
        "${compact_flags[@]}" "$compact_ios/Pigeon/CallScreen.swift"
done
printf 'Call compact: iOS 16 production/DEMO syntax passed (no Apple SDK typecheck or visual validation).\n'
