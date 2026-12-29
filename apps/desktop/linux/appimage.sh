#!/usr/bin/env bash
# Packs a release build into an AppImage for the machine it runs on.
#   bash apps/desktop/linux/appimage.sh BINARY OUTPUT
# Build on Ubuntu 22.04 for one that also runs on older systems.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
binary=$(realpath "$1") output=$(realpath -m "$2")

release=20251108
case $(uname -m) in
    x86_64) sum=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d ;;
    aarch64) sum=00cbdfcf917cc6c0ff6d3347d59e0ca1f7f45a6df1a428a0d6d8a78664d87444 ;;
    *) echo "No AppImage runtime for $(uname -m)" >&2; exit 1 ;;
esac
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
curl -fsSL --retry 3 -o "$work/runtime" "https://github.com/AppImage/type2-runtime/releases/download/$release/runtime-$(uname -m)"
echo "$sum  $work/runtime" | sha256sum -c --quiet

app="$work/app"
install -Dm755 "$binary" "$app/usr/bin/pigeon"
install -Dm644 "$here/moe.saltcute.pigeon.desktop" "$app/usr/share/applications/moe.saltcute.pigeon.desktop"
install -Dm644 "$here/moe.saltcute.pigeon.svg" "$app/usr/share/icons/hicolor/scalable/apps/moe.saltcute.pigeon.svg"
install -Dm644 "$root/LICENSE" "$app/usr/share/licenses/pigeon/LICENSE"
install -Dm644 "$root/apps/desktop/THIRD-PARTY-NOTICES.txt" "$app/usr/share/licenses/pigeon/THIRD-PARTY-NOTICES.txt"
ln -s usr/bin/pigeon "$app/AppRun"
ln -s usr/share/applications/moe.saltcute.pigeon.desktop "$app/moe.saltcute.pigeon.desktop"
ln -s usr/share/icons/hicolor/scalable/apps/moe.saltcute.pigeon.svg "$app/moe.saltcute.pigeon.svg"
ln -s moe.saltcute.pigeon.svg "$app/.DirIcon"
chmod 755 "$app"
mksquashfs "$app" "$work/files" -root-owned -noappend -comp zstd -Xcompression-level 19 -b 128K -quiet -no-progress
mkdir -p "$(dirname "$output")"
cat "$work/runtime" "$work/files" > "$output"
chmod 755 "$output"
echo "$output"
