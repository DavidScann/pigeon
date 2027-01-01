#!/usr/bin/env bash
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=${SWIFTC:-swiftc}
build=$(mktemp -d)
trap 'rm -rf -- "$build"' EXIT
export CLANG_MODULE_CACHE_PATH="$build/modules"

# Use the current production OutFile declaration without importing the unrelated ordinary-send outbox.
python3 - "$ios/Pigeon/Outbox.swift" "$build/ForwardOutFile.swift" <<'PY'
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text()
start = text.index('struct OutFile:')
end = text.index('\n}\n', start) + 3
pathlib.Path(sys.argv[2]).write_text('import Foundation\n' + text[start:end])
PY

"$compiler" -swift-version 5 -emit-module -emit-library -module-name SwiftUI \
    -module-cache-path "$build/modules" "$ios/HostTests/ForwardSwiftUIHost.swift" -o "$build/libSwiftUI.so"
"$compiler" -swift-version 5 -parse-as-library -I "$build" -L "$build" -lSwiftUI \
    -Xlinker -rpath -Xlinker "$build" -module-cache-path "$build/modules" \
    "$ios/Pigeon/Engine.swift" "$build/ForwardOutFile.swift" \
    "$ios/Pigeon/PhotoBatch.swift" "$ios/Pigeon/IncomingShare.swift" \
    "$ios/Pigeon/ForwardDelivery.swift" "$ios/Pigeon/ForwardVoice.swift" "$ios/Pigeon/ForwardFlow.swift" \
    "$ios/Pigeon/ForwardMedia.swift" "$ios/Pigeon/ForwardSending.swift" \
    "$ios/HostTests/ForwardHost.swift" "$ios/HostTests/ForwardTests.swift" -o "$build/forwards"
"$build/forwards"
"$compiler" -frontend -parse -swift-version 5 "$ios/Pigeon/Sheets.swift" "$ios/Pigeon/Bubbles.swift" "$ios/Pigeon/Outbox.swift"
