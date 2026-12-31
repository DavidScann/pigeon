#!/usr/bin/env bash
set -euo pipefail
ulimit -c 0
# Offline synthetic data only. No account, device, simulator, network or remote build.
hd_photo_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
hd_photo_source="$hd_photo_dir/../Pigeon"
hd_photo_swiftc=${SWIFTC:-swiftc}
hd_photo_work=$(mktemp -d "$hd_photo_dir/.HDPhoto-tests.XXXXXX")
trap 'rm -rf -- "$hd_photo_work"' EXIT
"$hd_photo_swiftc" -swift-version 5 -strict-concurrency=complete -warnings-as-errors \
    -module-cache-path "$hd_photo_work/modules" "$hd_photo_source/HDPhotoPreparation.swift" \
    "$hd_photo_dir/HDPhotoTests.swift" -o "$hd_photo_work/tests"
"$hd_photo_work/tests"
sdk=()
if [[ $(uname -s) == Darwin ]]; then sdk=(-sdk "$(xcrun --sdk iphoneos --show-sdk-path)"); fi
"$hd_photo_swiftc" -frontend -parse ${sdk[@]+"${sdk[@]}"} -target arm64-apple-ios16.0 -swift-version 5 \
    "$hd_photo_source"/HDPhoto*.swift "$hd_photo_source/Media.swift" "$hd_photo_dir/HDPhotoImageTests.swift"
printf 'HD photo: iOS 16 Swift syntax passed (no Apple SDK typecheck).\n'
if [[ $(uname -s) == Darwin ]]; then
    "$hd_photo_swiftc" -swift-version 5 -warnings-as-errors -module-cache-path "$hd_photo_work/apple-modules" \
        "$hd_photo_source"/HDPhoto*.swift "$hd_photo_dir/HDPhotoImageTests.swift" -o "$hd_photo_work/images"
    "$hd_photo_work/images"
else
    printf 'HD photo: Apple ImageIO orientation/metadata/pixel fixtures require macOS; skipped on this host.\n'
fi
