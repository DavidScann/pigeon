#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
compiler=${SWIFTC:-swiftc}
"$compiler" -swift-version 5 -warnings-as-errors -module-cache-path "$work/cache" \
    Pigeon/IncomingShare.swift HostTests/IncomingShareTests.swift -o "$work/share"
TMPDIR="$work" "$work/share"
"$compiler" -frontend -parse -swift-version 5 Pigeon/ShareReview.swift Pigeon/ShareIntents.swift Tests/ShareTests.swift
