#!/usr/bin/env bash
set -euo pipefail
session_repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
session_sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
session_android_jar=${ANDROID_JAR:-$session_sdk/platforms/android-35/android.jar}
if [[ ! -f "$session_android_jar" ]]; then
    printf '%s\n' 'Android API 35 jar missing; set ANDROID_JAR to compile the production Android APIs.' >&2
    exit 2
fi
session_build=$(mktemp -d "${TMPDIR:-/tmp}/messengpui-session-host.XXXXXXXX")
trap 'rm -rf -- "$session_build"' EXIT
javac -Xlint:all -cp "$session_android_jar" -d "$session_build" \
    "$session_repo/apps/android-native/src/org/messengpui/nativeapp/NativeSessionStore.java" \
    "$session_repo/apps/android-native/src/org/messengpui/nativeapp/Accounts.java" \
    "$session_repo/tests/session-host/NativeSessionStoreTest.java"
java -ea -cp "$session_build:$session_android_jar" org.messengpui.nativeapp.NativeSessionStoreTest
