#!/usr/bin/env bash
set -euo pipefail
cd -- "$(dirname -- "$0")/.."
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
compiler=swiftc
if [[ -v SWIFTC ]]; then compiler=$SWIFTC; fi
"$compiler" -swift-version 5 -warnings-as-errors -D THEME_HOST_TESTS -parse-as-library \
    -module-cache-path "$work/modules" Pigeon/ThemeData.swift Pigeon/Looks.swift \
    HostTests/ThemesHost.swift HostTests/ThemesTests.swift -o "$work/themes"
"$work/themes"
"$compiler" -frontend -parse -swift-version 5 Pigeon/Looks.swift Pigeon/Details.swift Pigeon/ChatView.swift Pigeon/ThemePreview.swift
