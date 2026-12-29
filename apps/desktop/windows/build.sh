#!/usr/bin/env bash
# Build from Linux. The demo and test runner are separate from the release ZIP.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$(realpath ../..)
cache=$root/.cache/windows
target=x86_64-pc-windows-gnu
mode=${1:-build}
case "$mode" in
    build) args=(build) ;;
    test) args=(test --no-run --features demo) ;;
    demo) args=(build --features demo) ;;
    *) echo "usage: $0 [build|test|demo]" >&2; exit 2 ;;
esac
windows/prepare.sh >&2
sdk="$cache/gstreamer-1.28.10"
export CARGO_TARGET_DIR="$root/target/win-media" GPUI_SHADERS_DIR="$cache/shaders"
export PKG_CONFIG_LIBDIR_x86_64_pc_windows_gnu="$sdk/lib/pkgconfig" PKG_CONFIG_ALLOW_CROSS_x86_64_pc_windows_gnu=1
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="--remap-path-prefix=$root=/pigeon --remap-path-prefix=$HOME=/build -C target-feature=+crt-static"
export CFLAGS="-ffile-prefix-map=$root=/pigeon -ffile-prefix-map=$HOME=/build" CXXFLAGS="-ffile-prefix-map=$root=/pigeon -ffile-prefix-map=$HOME=/build"
export CARGO_PROFILE_RELEASE_LTO=${CARGO_PROFILE_RELEASE_LTO:-false}
mkdir -p "$root/target"
stage=$(mktemp -d "${PIGEON_STAGE_PARENT:-$root/target}/win-media.XXXXXXXX")
cargo "${args[@]}" --locked --release --target "$target" --message-format=json-render-diagnostics > "$stage/log"
exe=$(python3 - "$stage/log" <<'PY'
import json, sys
items = map(json.loads, open(sys.argv[1]))
exe, = [i["executable"] for i in items if i.get("executable") and i["target"]["name"] == "pigeon"]
print(exe)
PY
)
loader=$(python3 - "$cache/metadata.json" <<'PY'
import json, pathlib, sys
packages = json.load(open(sys.argv[1]))["packages"]
loader, = [p for p in packages if p["name"] == "webview2-com-sys"]
print(pathlib.Path(loader["manifest_path"]).parent / "x64/WebView2Loader.dll")
PY
)
python3 windows/package.py "$exe" "$loader" "$sdk" "$stage/Pigeon" "$mode"
echo "$stage/Pigeon/Pigeon.exe"
if [[ "$mode" == build ]]; then
    version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
    name="Pigeon-$version-$(git rev-parse --short HEAD)-windows-x86_64"
    (cd "$stage" && zip -qr "$name.zip" Pigeon)
    echo "$stage/$name.zip"
fi
