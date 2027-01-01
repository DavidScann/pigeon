#!/usr/bin/env bash
set -euo pipefail

# Local synthetic geometry and iOS source syntax only; no account, call or device.
stage_test_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
stage_source_dir="$stage_test_dir/../Pigeon"
stage_swiftc=${SWIFTC:-swiftc}
stage_test_work=$(mktemp -d /tmp/pigeon-call-stage.XXXXXX)
trap 'rm -rf -- "$stage_test_work"' EXIT

"$stage_swiftc" -module-cache-path "$stage_test_work/modules" -swift-version 5 \
    -strict-concurrency=complete -warnings-as-errors \
    "$stage_source_dir/CallStageLayout.swift" "$stage_test_dir/CallStageTests.swift" -o "$stage_test_work/tests"
"$stage_test_work/tests"
"$stage_swiftc" -frontend -parse -target arm64-apple-ios16.0 -swift-version 5 \
    "$stage_source_dir"/CallStage*.swift "$stage_source_dir"/CallVideo*.swift
printf 'iOS 16 call stage/video sources: syntax parsing passed (no Apple SDK typecheck).\n'
