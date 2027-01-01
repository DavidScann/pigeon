#!/usr/bin/env bash
# Check the actual ImageIO -> RGBA -> Rust WebP -> ImageIO path without a phone.
set -euo pipefail
cd -- "$(dirname -- "$0")/../../.."
compiler=${SWIFTC:-swiftc}
if [[ $(uname -s) != Darwin ]]; then
    "$compiler" -frontend -parse -swift-version 5 apps/ios/HostTests/AppleStickerTests.swift
    echo "Apple sticker ImageIO fixtures require macOS. Linux runs StickerPixels.sh."
    exit 0
fi
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
# Link just the encoder for the Mac host. The app library itself targets iPhoneOS.
cargo build --locked -p image-webp --target-dir "$work/encoder"
libs="$work/encoder/debug"
paths=()
while IFS= read -r archive; do
    paths+=(-L "dependency=$(dirname "$archive")")
done < <(find "$libs" -name '*.rlib')
rustc --edition=2024 --crate-name pigeon_sticker --crate-type staticlib \
    --extern image_webp="$libs/libimage_webp.rlib" "${paths[@]}" \
    crates/messenger-ios/src/sticker.rs -o "$work/libsticker.a"
{
    echo 'import Foundation'
    sed -n '/^struct OutFile:/,/^}/p' apps/ios/Pigeon/Outbox.swift
} > "$work/OutFile.swift"
"$compiler" -swift-version 5 -warnings-as-errors -module-cache-path "$work/modules" \
    -import-objc-header crates/messenger-ios/include/pigeon.h \
    "$work/OutFile.swift" apps/ios/Pigeon/StickerPixels.swift apps/ios/Pigeon/StickerSend.swift \
    apps/ios/Pigeon/StickerSendImageIO.swift apps/ios/HostTests/AppleStickerTests.swift \
    "$work/libsticker.a" -o "$work/sticker"
"$work/sticker" "$work"
