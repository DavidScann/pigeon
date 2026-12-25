#!/usr/bin/env bash
# Starts the simulator app with its made-up inbox and takes pictures. Fails when the app does not stay up.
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
sleep 8
picture welcome
picture chats -demo
picture chat -demo -chat
xcrun simctl ui "$phone" appearance dark
picture welcome-dark
picture chats-dark -demo
picture chat-dark -demo -chat
xcrun simctl ui "$phone" content_size accessibility-large
picture welcome-large
picture chat-large -demo -chat
xcrun simctl terminate "$phone" moe.saltcute.pigeon
xcrun simctl io "$phone" screenshot pictures/home.png >/dev/null 2>&1
xcrun simctl shutdown "$phone"
