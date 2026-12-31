#!/usr/bin/env bash
# Swift 5 production-code checks against synthetic hosts; an Apple SDK is not required.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
autosave_swift=${SWIFTC:-swiftc}
autosave_tmp=$(mktemp -d "${TMPDIR:-/tmp}/pigeon-auto-save.XXXXXX")
trap 'rm -rf -- "$autosave_tmp"' EXIT

python3 - "$autosave_tmp" <<'PY'
from pathlib import Path
import sys
out = Path(sys.argv[1])

def section(file, start, end):
    text = Path(file).read_text()
    return text[text.index(start):text.index(end, text.index(start))]

# Only persistence is replaced with an in-memory store. Production choice and guards are compiled verbatim.
choice = section('Pigeon/Keep.swift', 'enum Choice {', '/// A short line over whatever is on screen.')
choice = choice.replace('UserDefaults.standard', 'AutoSaveDefaults.shared')
saved = section('Pigeon/Keep.swift', '    struct Draft:', '    @Published private(set) var saved')
media = section('Pigeon/Media.swift', 'extension Media {', '/// What a file is, by its first bytes, and a fitting name.')
saving = section('Pigeon/Sheets.swift', '    @discardableResult\n    static func save(_ message: Message, _ media: Media,', '    /// A copy of a file another place owns.')
notices = section('Pigeon/Notices.swift', '    // MARK: Automatic photo saving', '    private static func openWhenUnlocked(')
notices = notices.replace('private static func ', 'static func ')
reset = '''
    static func resetForHost() {
        photoLifetime = 0; photoSaving = nil; photoContext = nil; photoChangesAccount = false
        photoBlocked = nil; photoProtected = false; photoInactive = false
    }
'''
(out / 'AutoSaveProduction.swift').write_text('import Foundation\n' + choice + media + '\nextension Keep {\n' + saved + '}\n@MainActor enum Saving {\n' + saving + '}\n@MainActor enum AutoSaveNotices {\n' + notices + reset + '}\n')
PY

"$autosave_swift" -swift-version 5 -module-cache-path "$autosave_tmp/modules" \
    Pigeon/AutoSave.swift "$autosave_tmp/AutoSaveProduction.swift" HostTests/AutoSaveHost.swift \
    HostTests/AutoSaveTests.swift -o "$autosave_tmp/auto-save"
"$autosave_tmp/auto-save"
"$autosave_swift" -frontend -parse -swift-version 5 Pigeon/AutoSave.swift Pigeon/Keep.swift Pigeon/SettingsView.swift \
    Pigeon/Notices.swift Pigeon/Media.swift Pigeon/Sheets.swift
