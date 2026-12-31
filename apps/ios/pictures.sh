#!/usr/bin/env bash
# Starts the simulator app with its made-up inbox, taps through it and takes pictures. Fails when the app
# does not stay up or a tap does not do what it should.
set -euo pipefail
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/Generated"
mkdir -p pictures
phone=$(xcrun simctl list devices available -j | python3 -c 'import json,sys
phones=[(r,d["name"],d["udid"]) for r,all in json.load(sys.stdin)["devices"].items() if "iOS" in r for d in all if d["name"].startswith("iPhone")]
print(max(phones, key=lambda p: ([int(n) for n in p[0].split("iOS-")[1].split("-")], "Pro" not in p[1], p[1]))[2])')
xcrun simctl boot "$phone"
xcrun simctl bootstatus "$phone" -b >/dev/null
xcrun simctl install "$phone" simulator-app/Pigeon.app
picture() {
    local name=$1; shift
    local pid
    pid=$(xcrun simctl launch --terminate-running-process "$phone" moe.saltcute.pigeon "$@" | awk '{print $2}')
    sleep 5
    xcrun simctl io "$phone" screenshot "pictures/$name.png" >/dev/null 2>&1
    kill -0 "$pid" || { echo "The app stopped: $name" >&2; xcrun simctl spawn "$phone" log show --last 1m --predicate 'process == "Pigeon"' | tail -40 >&2; exit 1; }
}
rm -rf /tmp/pigeon-pictures
tests=$(ls products/*.xctestrun)
taps=0
xcodebuild test-without-building -xctestrun "$tests" -destination "id=$phone" -resultBundlePath taps.xcresult 2>&1 |
    tee taps.txt | awk '/Test Case|error:|Executed/ {print substr($0, 1, 6000); fflush()}' || taps=$?
if (( taps != 0 )); then
    tail -40 taps.txt
    # XCTest can report only "crashed in <external symbol>". Print the faulting frames
    # from one simulator crash without uploading a full system diagnostic report.
    python3 - <<'PY' || true
import json
from pathlib import Path
reports = (Path.home() / "Library/Logs/DiagnosticReports").glob("Pigeon-*.ips")
for report in sorted(reports, key=lambda path: path.stat().st_mtime, reverse=True):
    try:
        data = json.loads(report.read_text().split("\n", 1)[1])
        if data.get("procName") != "Pigeon":
            continue
        print("Pigeon exception", data.get("exception", {}).get("type"))
        thread = next(item for item in data["threads"] if item.get("triggered"))
        for frame in thread.get("frames", [])[:24]:
            print(frame.get("symbol", "<unknown>")[:200], frame.get("symbolLocation", 0))
        break
    except (KeyError, ValueError, OSError, IndexError, StopIteration):
        continue
PY
fi
cp /tmp/pigeon-pictures/*.png pictures/ || true
picture welcome
picture chats -demo
for page in chat group details person request menu settings restore; do picture "$page" -demo -page "$page"; done
xcrun simctl ui "$phone" appearance dark
picture welcome-dark
picture chats-dark -demo
picture chat-dark -demo -page chat
picture group-dark -demo -page group
xcrun simctl ui "$phone" content_size accessibility-large
picture welcome-large
picture chat-large -demo -page chat
picture chats-large -demo
xcrun simctl terminate "$phone" moe.saltcute.pigeon
xcrun simctl io "$phone" screenshot pictures/home.png >/dev/null 2>&1
xcrun simctl shutdown "$phone"
phone=$(xcrun simctl list devices available | grep -m1 -E 'iPad .*(11|13)-inch' | grep -oE '[0-9A-F]{8}-[0-9A-F-]{27}')
xcrun simctl boot "$phone"
xcrun simctl bootstatus "$phone" -b >/dev/null
xcrun simctl install "$phone" simulator-app/Pigeon.app
picture ipad-chats -demo
picture ipad-chat -demo -page chat
xcrun simctl shutdown "$phone"
exit "$taps"
