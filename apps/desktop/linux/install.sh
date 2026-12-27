#!/usr/bin/env bash
# Puts a release build, its menu entry and its icon under a prefix: ~/.local, or the one given.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../../.." && pwd)
prefix=$(realpath -m "${1:-$HOME/.local}")

(cd "$root/apps/desktop" && cargo build --locked --release)
install -Dm755 "$root/target/desktop/release/pigeon" "$prefix/bin/pigeon"
install -Dm644 "$here/moe.saltcute.pigeon.desktop" "$prefix/share/applications/moe.saltcute.pigeon.desktop"
# By its whole path, as a desktop does not always look in ~/.local/bin.
sed -i "s|^Exec=pigeon|Exec=\"$prefix/bin/pigeon\"|" "$prefix/share/applications/moe.saltcute.pigeon.desktop"
install -Dm644 "$here/moe.saltcute.pigeon.svg" "$prefix/share/icons/hicolor/scalable/apps/moe.saltcute.pigeon.svg"
install -Dm644 "$root/LICENSE" "$prefix/share/licenses/pigeon/LICENSE"
install -Dm644 "$root/apps/desktop/THIRD-PARTY-NOTICES.txt" "$prefix/share/licenses/pigeon/THIRD-PARTY-NOTICES.txt"
echo "Pigeon is in $prefix/bin"
