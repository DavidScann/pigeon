#!/usr/bin/env bash
# Run on Linux. Wine is only used for Microsoft's compiler and the GStreamer installer.
set -euo pipefail
cd "$(dirname "$0")/.."
cache=$(realpath -m ../../.cache/windows)
mkdir -p "$cache"
packager=$PWD/windows/package.py
target=x86_64-pc-windows-gnu
cargo metadata --locked --filter-platform "$target" --format-version 1 > "$cache/metadata.json"
shader=$(python3 - "$cache/metadata.json" <<'PY'
import json, pathlib, sys
packages = json.load(open(sys.argv[1]))["packages"]
renderer, = [p for p in packages if p["name"] == "gpui_renderer_d3d11"]
print(pathlib.Path(renderer["manifest_path"]).parent / "src/shaders.hlsl")
PY
)
scratch=$(mktemp -d "$cache/setup.XXXXXXXX")
trap 'rm -rf -- "$scratch"' EXIT
export WINEPREFIX="$scratch/wine" WINEDEBUG=-all WINEDLLOVERRIDES='mscoree,mshtml='
unset WAYLAND_DISPLAY
cd "$scratch"
fetch() {
    local url=$1 file=$2 digest=$3
    if ! echo "$digest  $file" | sha256sum -c --status; then
        curl --retry 3 -fSL "$url" -o "$file"
        echo "$digest  $file" | sha256sum -c -
    fi
}

if [[ ! -f "$cache/gstreamer-1.28.10/lib/pkgconfig/gstreamer-app-1.0.pc" ]]; then
    fetch https://gstreamer.freedesktop.org/data/pkg/windows/1.28.10/mingw/gstreamer-1.0-mingw-x86_64-1.28.10.exe gst.exe \
        3f1babce27fb9d798c515da8cb23325c98283cfded38ca09f9b66a02ab0b2c80
    xvfb-run -a wine ./gst.exe /VERYSILENT /SP- /NORESTART /SUPPRESSMSGBOXES /TYPE=full '/DIR=C:\gst'
    python3 "$packager" --sdk "$WINEPREFIX/drive_c/gst" sdk-gst
    mv sdk-gst "$cache/gstreamer-1.28.10"
fi

if ! cmp -s "$shader" "$cache/shaders/shaders.hlsl" || [[ $(find "$cache/shaders" -name '*.cso' | wc -l) != 16 ]]; then
    fetch https://www.nuget.org/api/v2/package/Microsoft.Windows.SDK.CPP/10.0.28000.3231 sdk.zip \
        bd4d044d4ebde9841fcb89572f803ecf617f13740c433a87a5c1bab6e275fece
    unzip -jo sdk.zip 'c/bin/*/x64/fxc.exe' 'c/bin/*/x64/d3dcompiler_47.dll' -d sdk
    mkdir -p shaders
    cd shaders
    cp "$shader" input.hlsl
    export WINEDLLOVERRIDES="d3dcompiler_47=n;$WINEDLLOVERRIDES"
    xvfb-run -a bash -e <<'SHADERS'
for module in quad opaque_quad shadow path_tile underline monochrome_sprite subpixel_sprite polychrome_sprite; do
    for stage in vertex:vs fragment:ps; do
        wine ../sdk/fxc.exe /nologo /T "${stage#*:}_4_1" /E "${module}_${stage%:*}" /O3 /Fo "${module}_${stage#*:}.cso" input.hlsl
    done
done
SHADERS
    mkdir -p "$cache/shaders"
    cp ./*.cso "$cache/shaders/"
    mv input.hlsl "$cache/shaders/shaders.hlsl"
fi
