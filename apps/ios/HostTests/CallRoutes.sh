#!/usr/bin/env bash
# Synthetic route policy and production-controller tests. No Apple SDK or I/O.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=${SWIFTC:-swiftc}
out=$(mktemp -d /tmp/pigeon-call-routes.XXXXXX)
trap 'rm -rf -- "$out"' EXIT
export CLANG_MODULE_CACHE_PATH="$out/modules"

"$compiler" -swift-version 5 -warnings-as-errors -module-cache-path "$out/modules" \
    "$ios/Pigeon/CallRoutes.swift" "$ios/HostTests/CallRouteTests.swift" -o "$out/policy"
"$out/policy"

python3 - "$ios" "$out" <<'PY'
from pathlib import Path
import sys
ios, out = map(Path, sys.argv[1:])
for name in ('CallAudio', 'CallRouteSession', 'CallRouteProximity'):
    source = (ios / 'Pigeon' / (name + '.swift')).read_text()
    if name == 'CallAudio':
        source = source.split('private final class CallAudioGraph {', 1)[0]
    lines = [line for line in source.splitlines() if line not in
             ('#if os(iOS)', '#endif', 'import AVFoundation', 'import Combine', 'import UIKit')]
    (out / (name + '.swift')).write_text('import Foundation\n' + '\n'.join(lines) + '\n')
PY

"$compiler" -swift-version 5 -warnings-as-errors -module-cache-path "$out/modules" \
    "$ios/Pigeon/CallAudioBuffers.swift" "$ios/Pigeon/CallRoutes.swift" \
    "$ios/HostTests/CallAudioRouteHost.swift" "$out/CallAudio.swift" \
    "$out/CallRouteSession.swift" "$out/CallRouteProximity.swift" \
    "$ios/HostTests/CallAudioRouteTests.swift" -o "$out/controller"
"$out/controller"

for mode in production demo; do
    flags=()
    if [ "$mode" = demo ]; then flags=(-D DEMO); fi
    "$compiler" -frontend -parse -swift-version 5 -target arm64-apple-ios16.0 "${flags[@]}" \
        "$ios/Pigeon/CallAudio.swift" "$ios/Pigeon/CallAudioBuffers.swift" "$ios/Pigeon"/CallRoute*.swift
done
printf 'Call routes: iOS 16 production and DEMO syntax passed (Apple SDK typecheck unavailable).\n'
