#!/usr/bin/env bash
# Exercise the Windows binaries with synthetic media in a dedicated prefix.
set -euo pipefail
cd "$(dirname "$0")/.."
export PIGEON_STAGE_PARENT
PIGEON_STAGE_PARENT=$(mktemp -d)
trap 'rm -rf -- "$PIGEON_STAGE_PARENT"' EXIT
runner=$(windows/build.sh test | tail -1)
export WINEPREFIX="$(realpath ../../.cache/windows)/test-prefix"
export WINEDEBUG=fixme-all WINEDLLOVERRIDES='mscoree,mshtml='
unset WAYLAND_DISPLAY
if [[ -n ${PROTON_DIR:-} ]]; then
    # Use GE-Proton's Wine build directly, without a Steam login or game profile.
    files=$(realpath -e "$PROTON_DIR/files")
    export PATH="$files/bin:$PATH" WINEPREFIX="$WINEPREFIX-ge"
    lib="Z:${files//\//\\}\\lib"
    export WINEPATH="$lib\\wine\\icu\\x86_64-windows;$lib\\vkd3d\\x86_64-windows"
fi
timeout 180 xvfb-run -a wine "$runner" --test-threads=1 "$@"
