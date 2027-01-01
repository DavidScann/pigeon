#!/usr/bin/env bash
# Run the production profile-picture cache against a suspended bridge and image decoder.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
{
    echo 'import Foundation'
    sed -n '/^@MainActor final class Faces:/,/^}/p' Pigeon/Faces.swift
} > "$work/Faces.swift"
"${SWIFTC:-swiftc}" -swift-version 5 -warnings-as-errors -module-cache-path "$work/modules" \
    "$work/Faces.swift" HostTests/FacesHost.swift HostTests/FacesTests.swift -o "$work/faces"
"$work/faces" "$work"
