#!/usr/bin/env bash
set -euo pipefail

# Local synthetic checks only. No account, call, device, simulator or remote build.
video_test_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
video_source_dir="$video_test_dir/../Pigeon"
video_swiftc=${SWIFTC:-swiftc}
video_test_work=$(mktemp -d /tmp/pigeon-call-video.XXXXXX)
trap 'rm -rf -- "$video_test_work"' EXIT

"$video_swiftc" -module-cache-path "$video_test_work/modules" -swift-version 5 \
    -strict-concurrency=complete -warnings-as-errors \
    "$video_source_dir/CallVideoWire.swift" "$video_source_dir/CallVideoTransport.swift" \
    "$video_test_dir/CallVideoHostTests.swift" -o "$video_test_work/tests"
"$video_test_work/tests"
"$video_swiftc" -module-cache-path "$video_test_work/modules" -swift-version 5 \
    -strict-concurrency=complete -warnings-as-errors -typecheck -D CALL_VIDEO_BRIDGE_TYPECHECK \
    -import-objc-header "$video_source_dir/../../../crates/messenger-ios/include/pigeon.h" \
    "$video_source_dir/CallVideoWire.swift" "$video_source_dir/CallVideoTransport.swift"
printf 'C video bridge: Swift import typecheck passed.\n'
"$video_swiftc" -frontend -parse -target arm64-apple-ios16.0 -swift-version 5 "$video_source_dir"/CallVideo*.swift
printf 'iOS 16 video sources: syntax parsing passed (no Apple SDK typecheck).\n'

if command -v ffmpeg >/dev/null; then
    for video_test_size in 544x960 1280x720; do
        ffmpeg -hide_banner -loglevel error -f lavfi -i "testsrc2=size=$video_test_size:rate=15" \
            -frames:v 15 -c:v libx264 -profile:v baseline -level 3.1 -preset ultrafast -tune zerolatency \
            -x264-params threads=1:keyint=5 -pix_fmt yuv420p -f h264 -y "$video_test_work/source.h264"
        "$video_test_work/tests" "$video_test_work/source.h264" "$video_test_work/roundtrip.h264"
        ffmpeg -hide_banner -loglevel error -threads 1 -i "$video_test_work/source.h264" \
            -f framemd5 -y "$video_test_work/source.md5"
        ffmpeg -hide_banner -loglevel error -threads 1 -i "$video_test_work/roundtrip.h264" \
            -f framemd5 -y "$video_test_work/roundtrip.md5"
        diff -u "$video_test_work/source.md5" "$video_test_work/roundtrip.md5"
        printf 'Synthetic %s Baseline H.264: all 15 decoded frame hashes match.\n' "$video_test_size"
    done
else
    printf 'FFmpeg unavailable; synthetic codec round trip skipped.\n'
fi
