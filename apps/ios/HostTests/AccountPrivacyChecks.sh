#!/usr/bin/env bash
# Entirely synthetic production-code privacy and account-local persistence checks.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.."
privacy_swift=${SWIFTC:-swiftc}
privacy_tmp=$(mktemp -d "${TMPDIR:-/tmp}/pigeon-account-privacy.XXXXXX")
trap 'rm -rf -- "$privacy_tmp"' EXIT

"$privacy_swift" -swift-version 5 -warnings-as-errors -module-cache-path "$privacy_tmp/modules" \
    Pigeon/AccountPrivacy.swift HostTests/AccountPrivacyChecks.swift -o "$privacy_tmp/privacy"
"$privacy_tmp/privacy"

python3 - "$privacy_tmp" <<'PY'
from pathlib import Path
import sys
root = Path(sys.argv[1])
keep = Path('Pigeon/Keep.swift').read_text().split('/// Choices for the whole app.')[0]
(root / 'Keep.swift').write_text(keep.replace('import SwiftUI', 'import Foundation'))
settings = Path('Pigeon/SettingsView.swift').read_text()
stories = Path('Pigeon/StorySettings.swift').read_text()
for text in (settings, stories):
    assert '@AppStorage(Choice.receipts)' not in text
assert settings.count('model.activitySharing') == 1
assert settings.count('model.setActivitySharing(') == 1
assert 'model.setActivitySharing($0)' in settings
assert settings.count('.accessibilityIdentifier("privacy.activity")') == 1
assert 'model.activitySharing' not in stories and 'model.setActivitySharing' not in stories
assert '.accessibilityIdentifier("story.receipts")' not in settings + stories
assert stories.count('Toggle(') == 1 and '.accessibilityIdentifier("story.enabled")' in stories
assert '@AppStorage(Choice.previews)' not in settings
assert 'model.notificationPreviews' in settings and 'model.setNotificationPreviews($0)' in settings
print('AccountPrivacyUI: one account activity control covers messages and stories')
PY
"$privacy_swift" -swift-version 5 -warnings-as-errors -module-cache-path "$privacy_tmp/modules" \
    Pigeon/AutoSave.swift "$privacy_tmp/Keep.swift" HostTests/AccountPrivacyKeepHost.swift -o "$privacy_tmp/keep"
"$privacy_tmp/keep" "$privacy_tmp"
"$privacy_swift" -frontend -parse -swift-version 5 Pigeon/AccountPrivacy.swift Pigeon/Keep.swift \
    Pigeon/SettingsView.swift Pigeon/StorySettings.swift Pigeon/Details.swift Pigeon/NoticePlanner.swift Pigeon/Notices.swift
