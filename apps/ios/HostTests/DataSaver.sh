#!/usr/bin/env bash
# Exercise the production media cache and transfer queue with synthetic image and bridge implementations.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
{
    echo "import Foundation"
    sed -n '/^@MainActor final class Media:/,/^}/p' Pigeon/Media.swift
    sed -n '/^@MainActor final class Faces:/,/^}/p' Pigeon/Faces.swift
} > "$work/Media.swift"
"${SWIFTC:-swiftc}" -swift-version 5 -warnings-as-errors -D PHOTO_HOST_TESTS -module-cache-path "$work/modules" \
    Pigeon/Engine.swift Pigeon/DataSaver.swift HostTests/PhotoHost.swift "$work/Media.swift" \
    HostTests/DataSaverTests.swift -o "$work/saver"
"$work/saver" "$work"
