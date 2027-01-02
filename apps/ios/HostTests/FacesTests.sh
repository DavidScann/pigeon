#!/usr/bin/env bash
# Run the production profile-picture cache against a suspended bridge and image decoder.
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
{
    echo 'import Foundation'
    echo '#if canImport(Darwin)'
    echo 'import Darwin'
    echo '#else'
    echo 'import Glibc'
    echo '#endif'
    sed -n '/^@MainActor final class Faces:/,/^}/p' Pigeon/Faces.swift
} > "$work/Faces.swift"
"${SWIFTC:-swiftc}" -swift-version 5 -warnings-as-errors -module-cache-path "$work/modules" \
    "$work/Faces.swift" HostTests/FacesHost.swift HostTests/FacesTests.swift -o "$work/faces"
"$work/faces" "$work"
"${SWIFTC:-swiftc}" -frontend -parse -swift-version 5 Pigeon/Faces.swift
python3 - <<'PY'
from pathlib import Path
source = Path('Pigeon/Faces.swift').read_text()
face = source.split('struct Face: View {', 1)[1].split('private struct FacePresence: View {', 1)[0]
assert '@EnvironmentObject private var model' not in face, 'Portraits must not observe global Model changes'
assert 'if let dot { FacePresence(' in face, 'Only a requested presence dot should observe Model'
assert '@ObservedObject var picture: Faces.Picture' in face
assert 'faces.images' not in face
assert '@Published private(set) var images' not in source, 'Image arrivals must not publish a global dictionary'
fetch = source.split('private func fetch(', 1)[1].split('private func retry()', 1)[0]
assert 'Data(contentsOf:' not in fetch, 'Avatar installs must not copy the file on the UI thread'
print('Faces UI syntax and per-key observation wiring passed')
PY
