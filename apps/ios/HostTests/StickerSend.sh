#!/usr/bin/env bash
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
compiler=${SWIFTC:-swiftc}
build=$(mktemp -d)
trap 'rm -rf -- "$build"' EXIT
export CLANG_MODULE_CACHE_PATH="$build/modules"

# Exercise the real file declaration and picker actions without an Apple UI runtime.
python3 - "$ios/Pigeon" "$build" <<'PY'
import pathlib, sys
pigeon, build = map(pathlib.Path, sys.argv[1:])
outbox = (pigeon / 'Outbox.swift').read_text()
start = outbox.index('struct OutFile:')
end = outbox.index('\n}\n', start) + 3
(build / 'OutFile.swift').write_text('import Foundation\n' + outbox[start:end])
shelf = (pigeon / 'Shelf.swift').read_text()
start = shelf.index('    private func send(_ item:')
end = shelf.index('\n    private struct Preview:', start)
body = shelf[start:end].replace('private func', 'func')
(build / 'ShelfActions.swift').write_text('import Foundation\n@MainActor extension StickerSendShelf {\n' + body + '\n}\n')
assert 'Button { sendRecent(thread: one.thread, message: one.id) }' in shelf
for hook in ['.onDisappear { stickerSending?.cancel() }',
             '.onChange(of: model.hidden)', '.onChange(of: model.sendingAllowed)',
             '.onChange(of: model.accountGeneration)']:
    assert hook in shelf, 'Picker lifetime hook missing: ' + hook
PY

"$compiler" -swift-version 5 -warnings-as-errors -D STICKER_SEND_HOST \
    -module-cache-path "$build/modules" "$build/OutFile.swift" \
    "$ios/Pigeon/AttachmentReply.swift" "$ios/Pigeon/StickerSend.swift" "$ios/Pigeon/StickerSendBridge.swift" \
    "$ios/HostTests/StickerSendHost.swift" "$build/ShelfActions.swift" \
    "$ios/HostTests/StickerSendTests.swift" -o "$build/stickers"
"$build/stickers" "$build"
for demo in normal demo; do
    flags=()
    if [[ $demo == demo ]]; then flags=(-D DEMO); fi
    "$compiler" -frontend -parse -swift-version 5 "${flags[@]}" \
        "$ios/Pigeon/Shelf.swift" "$ios/Pigeon/StickerSend.swift" \
        "$ios/Pigeon/StickerSendBridge.swift" "$ios/Pigeon/StickerSendImageIO.swift"
done
