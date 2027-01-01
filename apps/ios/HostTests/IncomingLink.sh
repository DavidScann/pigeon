#!/usr/bin/env bash
# Synthetic only: no Apple SDK, bridge, network, account or device.
set -euo pipefail
ios=$(cd -- "$(dirname -- "$0")/.." && pwd)
if [[ -v SWIFTC ]]; then compiler=$SWIFTC; else compiler=swiftc; fi
incoming_link_dir=$(mktemp -d /tmp/pigeon-incoming-link.XXXXXX)
trap 'rm -rf -- "$incoming_link_dir"' EXIT
export CLANG_MODULE_CACHE_PATH="$incoming_link_dir/cache"

# Exercise the production Model URL wrapper/lock observer and JoinView methods,
# substituting only their framework state and bridge boundaries.
python3 - "$ios" "$incoming_link_dir/IncomingLinkHost.swift" <<'PY'
from pathlib import Path
import sys

ios = Path(sys.argv[1])
model = (ios / 'Pigeon/Model.swift').read_text()
people = (ios / 'Pigeon/People.swift').read_text()
join_view = people[people.index('struct JoinView:'):]
app = (ios / 'Pigeon/PigeonApp.swift').read_text()

def declaration(source, signature):
    start = source.index(signature)
    body = source.index('{', start)
    depth = 1
    end = body + 1
    while depth:
        if source[end] == '{':
            depth += 1
        elif source[end] == '}':
            depth -= 1
        end += 1
    return source[start:end]

template = (ios / 'HostTests/IncomingLinkHost.swift').read_text()
parts = {
    '// INCOMING_LINK_HIDDEN': declaration(model, '@Published var hidden').replace('@Published ', '', 1),
    '// SHARE_DISCARD': declaration(model, 'private func discardShare()'),
    '// INCOMING_LINK_URL_FOLLOW': declaration(model, 'func follow(_ url: URL)'),
    '// INCOMING_LINK_INVITE_CURRENT': declaration(join_view, 'private var current: Bool').replace('private ', '', 1),
    '// INCOMING_LINK_INVITE_SHOW': declaration(join_view, 'private func showJoined()').replace('private ', '', 1),
    '// INCOMING_LINK_INVITE_JOIN': declaration(join_view, 'private func join()').replace('private ', '', 1),
}
for marker, source in parts.items():
    assert template.count(marker) == 1
    template = template.replace(marker, source)
Path(sys.argv[2]).write_text(template)
assert 'cancelIncomingLink()' in declaration(model, 'private func invalidateAccount()')
assert '@Published var incomingCompose = false' in model
assert '.sheet(isPresented: $model.incomingCompose) { NewMessage() }' in app
assert 'private var link: IncomingLink? { IncomingLink.typed(query) }' in people
assert 'finder.look(typingLink ? "" : query, model)' in people
assert 'guard model.isCurrentAccount(pending.generation), !model.hidden else { return }' in people
assert '.task { await showJoined() }' in people
assert '.onDisappear { joining?.cancel(); joining = nil }' in people
assert '.onChange(of: model.hidden) { if $0 { joining?.cancel(); dismiss() } }' in people
assert '.onChange(of: model.accountGeneration) { _ in joining?.cancel(); dismiss() }' in people
print('Incoming link app wiring checks passed')
PY

"$compiler" -swift-version 5 -strict-concurrency=complete -warnings-as-errors -parse-as-library \
    -module-cache-path "$incoming_link_dir/cache" \
    "$ios/Pigeon/IncomingLink.swift" "$ios/Pigeon/IncomingLinkRouting.swift" "$ios/Pigeon/IncomingShare.swift" \
    "$incoming_link_dir/IncomingLinkHost.swift" "$ios/HostTests/IncomingLinkTests.swift" \
    -o "$incoming_link_dir/incoming-link"
"$incoming_link_dir/incoming-link"
"$compiler" -frontend -parse -swift-version 5 "$ios/Pigeon/Model.swift" \
    "$ios/Pigeon/People.swift" "$ios/Pigeon/PigeonApp.swift"
echo 'Incoming link Swift 5 app syntax passed'
