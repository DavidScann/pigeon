#!/usr/bin/env bash
# Production timer decoding and mute execution with synthetic services; no SDK, account or network.
set -euo pipefail
controls_ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
controls_swift=${SWIFTC:-swiftc}
controls_tmp=$(mktemp -d "${TMPDIR:-/tmp}/pigeon-chat-controls.XXXXXX")
trap 'rm -rf -- "$controls_tmp"' EXIT

python3 - "$controls_ios" "$controls_tmp/ModelMute.swift" <<'PY'
from pathlib import Path
import sys
ios, output = Path(sys.argv[1]), Path(sys.argv[2])
model = (ios / 'Pigeon/Model.swift').read_text()
start = model.index('    func mute(')
opened = model.index('{', start)
depth = 1
end = opened + 1
while depth:
    depth += (model[end] == '{') - (model[end] == '}')
    end += 1
output.write_text('import Foundation\n@MainActor extension ChatControlsModel {\n' + model[start:end] + '\n}\n')

# All existing entry points must present the scoped sheet, and timer rows must use full
# encoded identity. These wiring assertions complement compiled production behavior below.
details = (ios / 'Pigeon/Details.swift').read_text()
chats = (ios / 'Pigeon/ChatsView.swift').read_text().split('struct ChatLink: View {', 1)[1].split('private struct ChatRow:', 1)[0]
chat = (ios / 'Pigeon/ChatView.swift').read_text()
picker = (ios / 'Pigeon/ChatMutePicker.swift').read_text()
assert 'ChatMutePicker(spot: spot)' in details
assert 'ChatMutePicker(spot: chat.spot)' in chats
assert 'model.mute(' not in details + chats, 'A legacy unscoped mute action bypasses the scope sheet'
assert 'scope: scope' in picker and 'controls(.device' in picker and 'controls(.account' in picker
assert 'ChatExpiry(info.timer).label' in details and 'ForEach(current.choices)' in details
assert 'if let seconds = option.secondsToSend' in details and 'if option == current' in details
assert 'ChatExpiry.notice(setting: info.timer, disappearing: info.disappearing)' in chat
assert 'spacing: 0) { expiryNotice }' in chat
PY

"$controls_swift" -swift-version 5 -warnings-as-errors -parse-as-library \
    -module-cache-path "$controls_tmp/cache" \
    "$controls_ios/Pigeon/Engine.swift" "$controls_ios/Pigeon/ChatControls.swift" \
    "$controls_tmp/ModelMute.swift" "$controls_ios/HostTests/ChatControlsHost.swift" \
    "$controls_ios/HostTests/ChatControlsTests.swift" -o "$controls_tmp/controls"
"$controls_tmp/controls"
for controls_mode in normal demo; do
    controls_flags=()
    if [[ $controls_mode == demo ]]; then controls_flags=(-D DEMO); fi
    "$controls_swift" -frontend -parse -swift-version 5 "${controls_flags[@]}" \
        "$controls_ios/Pigeon/ChatControls.swift" "$controls_ios/Pigeon/ChatMutePicker.swift" \
        "$controls_ios/Pigeon/Details.swift" "$controls_ios/Pigeon/Engine.swift" \
        "$controls_ios/Pigeon/Model.swift" "$controls_ios/Pigeon/ChatsView.swift" \
        "$controls_ios/Pigeon/ChatView.swift"
done
echo 'Chat controls Swift 5 normal and DEMO syntax passed'
