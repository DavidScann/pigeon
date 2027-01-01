#!/usr/bin/env bash
set -euo pipefail

# Only local generated PCM, synthetic framework surfaces, and production-source parsing.
feedback_ios=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
feedback_swiftc=${SWIFTC:-swiftc}
feedback_out=$(mktemp -d /tmp/pigeon-call-feedback.XXXXXX)
trap 'rm -rf -- "$feedback_out"' EXIT
export CLANG_MODULE_CACHE_PATH="$feedback_out/modules"

"$feedback_swiftc" -swift-version 5 -strict-concurrency=complete -warnings-as-errors \
    -module-cache-path "$feedback_out/modules" \
    "$feedback_ios/Pigeon/CallState.swift" "$feedback_ios/Pigeon/CallFeedback.swift" \
    "$feedback_ios/Pigeon/CallFeedbackTone.swift" "$feedback_ios/HostTests/CallFeedbackTests.swift" \
    -o "$feedback_out/policy"
"$feedback_out/policy"

python3 - "$feedback_ios" "$feedback_out" <<'PY'
from pathlib import Path
import sys
ios, out = map(Path, sys.argv[1:])
for name in ('CallFeedbackPlayer', 'CallFeedbackModifier'):
    source = (ios / 'Pigeon' / (name + '.swift')).read_text()
    if name == 'CallFeedbackModifier':
        source = source.split('@MainActor private struct CallFeedbackModifier:', 1)[0]
        source = source.replace('@MainActor private final class CallFeedbackObserver:',
                                '@MainActor final class CallFeedbackObserver:')
    lines = [line for line in source.splitlines() if line not in
             ('#if os(iOS)', '#endif', 'import AVFoundation', 'import Combine',
              'import SwiftUI', 'import UIKit', 'import AudioToolbox')]
    (out / (name + '.swift')).write_text('import Foundation\n' + '\n'.join(lines) + '\n')
PY

"$feedback_swiftc" -swift-version 5 -warnings-as-errors -module-cache-path "$feedback_out/modules" \
    "$feedback_ios/Pigeon/CallState.swift" "$feedback_ios/Pigeon/CallFeedback.swift" \
    "$feedback_ios/Pigeon/CallFeedbackTone.swift" "$feedback_ios/HostTests/CallFeedbackHost.swift" \
    "$feedback_out/CallFeedbackPlayer.swift" "$feedback_out/CallFeedbackModifier.swift" \
    "$feedback_ios/HostTests/CallFeedbackIntegrationTests.swift" -o "$feedback_out/integration"
"$feedback_out/integration"

for feedback_mode in production demo; do
    feedback_flags=()
    if [ "$feedback_mode" = demo ]; then feedback_flags=(-D DEMO); fi
    "$feedback_swiftc" -frontend -parse -swift-version 5 -target arm64-apple-ios16.0 \
        "${feedback_flags[@]}" "$feedback_ios/Pigeon"/CallFeedback*.swift
done
printf 'Call feedback: iOS 16 production/DEMO syntax passed; Apple SDK typecheck and hardware behavior not run.\n'
