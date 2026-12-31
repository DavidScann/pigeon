#!/usr/bin/env bash
set -euo pipefail
ulimit -c 0
# Offline synthetic fixtures only: no account, device, simulator or remote build.
video_preparation_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
video_preparation_source="$video_preparation_dir/../Pigeon"
video_preparation_swiftc=${SWIFTC:-swiftc}
video_preparation_work=$(mktemp -d /tmp/pigeon-video-preparation.XXXXXX)
trap 'rm -rf -- "$video_preparation_work"' EXIT
"$video_preparation_swiftc" -swift-version 5 -strict-concurrency=complete -warnings-as-errors \
    -module-cache-path "$video_preparation_work/modules" \
    "$video_preparation_source/VideoPreparation.swift" "$video_preparation_source/VideoPreparationMetadata.swift" \
    "$video_preparation_dir/VideoPreparationTests.swift" -o "$video_preparation_work/tests"
"$video_preparation_work/tests"
"$video_preparation_swiftc" -frontend -parse -target arm64-apple-ios16.0 -swift-version 5 \
    "$video_preparation_source"/VideoPreparation*.swift "$video_preparation_source/Media.swift"
printf 'iOS video preparation: Swift syntax passed (no Apple SDK typecheck).\n'

if command -v ffmpeg >/dev/null && command -v ffprobe >/dev/null; then
    ffmpeg -hide_banner -loglevel error -f lavfi -i testsrc2=size=320x180:rate=30 \
        -f lavfi -i sine=frequency=440:sample_rate=48000 -t 1.25 -c:v libx264 -threads 1 -pix_fmt yuv420p \
        -profile:v high -level:v 3.1 -c:a aac -ac 2 -b:a 128k -movflags +faststart \
        -metadata title=PRIVATE-title -metadata location=+12.3456+078.9012/ \
        -metadata make=PRIVATE-device -metadata creation_time=2020-01-02T03:04:05Z \
        "$video_preparation_work/synthetic.mp4"
    ffmpeg -hide_banner -loglevel error -i "$video_preparation_work/synthetic.mp4" -c copy \
        -metadata:s:v:0 rotate=90 "$video_preparation_work/portrait.mp4"
    ffmpeg -hide_banner -loglevel error -i "$video_preparation_work/synthetic.mp4" -c:v copy \
        -c:a aac -ac 1 -b:a 64k "$video_preparation_work/mono.mp4"
    ffmpeg -hide_banner -loglevel error -i "$video_preparation_work/synthetic.mp4" -c:v copy -an \
        "$video_preparation_work/silent.mp4"
    for video_preparation_fixture in synthetic portrait mono silent; do
        cp -- "$video_preparation_work/$video_preparation_fixture.mp4" "$video_preparation_work/clean.mp4"
        "$video_preparation_work/tests" "$video_preparation_work/clean.mp4"
        for video_preparation_name in "$video_preparation_fixture" clean; do
            ffmpeg -hide_banner -loglevel error -threads 1 -i "$video_preparation_work/$video_preparation_name.mp4" \
                -map 0:v -map '0:a?' -f framemd5 -y "$video_preparation_work/$video_preparation_name.md5"
            ffprobe -v error -show_entries \
                stream=codec_name,codec_type,width,height,channels,sample_rate,duration:stream_side_data=rotation:format=duration \
                -of json "$video_preparation_work/$video_preparation_name.mp4" > "$video_preparation_work/$video_preparation_name.json"
        done
        diff -u "$video_preparation_work/$video_preparation_fixture.md5" "$video_preparation_work/clean.md5"
        diff -u "$video_preparation_work/$video_preparation_fixture.json" "$video_preparation_work/clean.json"
        ffprobe -v error -show_entries format_tags:stream_tags -of json \
            "$video_preparation_work/clean.mp4" > "$video_preparation_work/tags.json"
        python3 - "$video_preparation_work/tags.json" "$video_preparation_fixture" <<'PY'
import json, pathlib, sys
tags = json.loads(pathlib.Path(sys.argv[1]).read_text())
text = json.dumps(tags)
assert "PRIVATE" not in text and "12.3456" not in text and "2020-01-02" not in text, text
assert len(tags["streams"]) == (1 if sys.argv[2] == "silent" else 2), tags
print(f"Synthetic {sys.argv[2]}: video/audio hashes, duration and orientation match; private tags and dates are absent")
PY
    done
else
    printf 'FFmpeg/FFprobe unavailable; synthetic decode comparison skipped.\n'
fi
