#!/usr/bin/env bash
set -euo pipefail
# Offline synthetic host checks. No Apple SDK, device, account or network.
sticker_root=$(cd -- "$(dirname -- "$0")/../../.." && pwd)
cd "$sticker_root"
sticker_swiftc=${SWIFTC:-swiftc}
sticker_cc=${CC:-clang}
sticker_work=$(mktemp -d /tmp/pigeon-sticker-pixels.XXXXXX)
trap 'rm -rf -- "$sticker_work"' EXIT
export CLANG_MODULE_CACHE_PATH="$sticker_work/modules"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$sticker_root/target}"
export PIGEON_STICKER_FIXTURES="$sticker_work"
cargo test -p messenger-ios --offline --locked -j 2 sticker::tests
cargo build -p messenger-ios --offline --locked -j 2

"$sticker_swiftc" -swift-version 5 -strict-concurrency=complete -warnings-as-errors \
    -module-cache-path "$sticker_work/modules" -import-objc-header crates/messenger-ios/include/pigeon.h \
    apps/ios/Pigeon/StickerPixels.swift apps/ios/HostTests/StickerPixelsTests.swift \
    "$CARGO_TARGET_DIR/debug/libpigeon.a" -Xlinker -lm -Xlinker -ldl -Xlinker -lpthread -o "$sticker_work/swift"
"$sticker_work/swift" "$sticker_work"
python3 - "$sticker_work/ImageIO.swift" <<'PY'
import pathlib, sys
source = pathlib.Path('apps/ios/Pigeon/StickerSendImageIO.swift').read_text()
# Only replace imports/availability for the synthetic framework host; keep the entire body.
body = '\n'.join(line for line in source.splitlines()
                 if not line.startswith(('#if ', '#endif', 'import CoreGraphics', 'import ImageIO')))
assert 'CGImageDestination' not in source, 'All converted stills use the Rust encoder'
pathlib.Path(sys.argv[1]).write_text(body + '\n')
PY
"$sticker_swiftc" -swift-version 5 -strict-concurrency=complete -warnings-as-errors \
    -module-cache-path "$sticker_work/modules" -import-objc-header crates/messenger-ios/include/pigeon.h \
    apps/ios/Pigeon/StickerPixels.swift "$sticker_work/ImageIO.swift" \
    apps/ios/HostTests/StickerPixelsImageIOHost.swift apps/ios/HostTests/StickerPixelsImageIOTests.swift \
    "$CARGO_TARGET_DIR/debug/libpigeon.a" -Xlinker -lm -Xlinker -ldl -Xlinker -lpthread -o "$sticker_work/imageio"
"$sticker_work/imageio" "$sticker_work"
"$sticker_cc" -std=c11 -Wall -Wextra -Werror -I crates/messenger-ios/include \
    apps/ios/HostTests/StickerPixelsCTests.c "$CARGO_TARGET_DIR/debug/libpigeon.a" \
    -lm -ldl -lpthread -o "$sticker_work/c"
"$sticker_work/c" "$sticker_work"
cargo test -p messenger-ios --offline --locked -j 2 \
    sticker::tests::swift_and_c_encoded_output_decodes_to_exact_rgba -- --ignored
if command -v ffmpeg >/dev/null; then
    for sticker_fixture in swift-straight swift-premultiplied swift-boundary swift-imageio c-premultiplied; do
        ffmpeg -hide_banner -loglevel error -threads 1 -i "$sticker_work/$sticker_fixture.webp" \
            -frames:v 1 -pix_fmt rgba -f rawvideo "$sticker_work/$sticker_fixture.ffmpeg.rgba"
        cmp "$sticker_work/$sticker_fixture.rgba" "$sticker_work/$sticker_fixture.ffmpeg.rgba"
    done
    printf 'Sticker WebP: independent FFmpeg decoding matches every Swift/C RGBA pixel.\n'
fi
for sticker_mode in normal demo; do
    sticker_flags=()
    if [[ $sticker_mode == demo ]]; then sticker_flags=(-D DEMO); fi
    "$sticker_swiftc" -frontend -parse -swift-version 5 "${sticker_flags[@]}" \
        apps/ios/Pigeon/StickerPixels.swift apps/ios/Pigeon/StickerSendImageIO.swift
done
printf 'Sticker pixels: production and DEMO Swift syntax passed (no Apple SDK typecheck).\n'
