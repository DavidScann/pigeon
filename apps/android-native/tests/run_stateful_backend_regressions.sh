#!/usr/bin/env bash
set -euo pipefail
stateful_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
stateful_out=${1:-"$stateful_root/artifacts/native-stateful-host-tests"}
stateful_json=${JSON_JAR:-"$HOME/.gradle/caches/modules-2/files-2.1/org.json/json/20180813/8566b2b0391d9d4479ea225645c6ed47ef17fe41/json-20180813.jar"}
stateful_sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-"$HOME/Android/Sdk"}}
stateful_android="$stateful_sdk/platforms/android-35/android.jar"
stateful_src="$stateful_root/apps/android-native/src/org/messengpui/nativeapp"
test -f "$stateful_json" || { echo 'Set JSON_JAR to an existing org.json implementation; no dependency download is performed.' >&2; exit 1; }
test -f "$stateful_android"
mkdir -p "$stateful_out"
sha256sum "$stateful_json" "$stateful_android"
javac --release 8 -Xlint:-options -classpath "$stateful_json:$stateful_android" -d "$stateful_out" \
    "$stateful_src/CoreCommand.java" "$stateful_src/CoreActionRejected.java" \
    "$stateful_src/OrderedCoreCoordinator.java" "$stateful_src/AtomicSnapshotStore.java" \
    "$stateful_src/NativeCore.java" "$stateful_src/NativeCoreSession.java" \
    "$stateful_src/SqliteCoreBackend.java" "$stateful_src/NativeDatabase.java" \
    "$stateful_root/apps/android-native/tests/stateful-host/android/os/Looper.java" \
    "$stateful_root/apps/android-native/tests/stateful-host/NativeBackendTest.java"
# The test-only Looper shim precedes Android stubs; real org.json precedes stub org.json.
java -cp "$stateful_out:$stateful_json:$stateful_android" org.messengpui.nativeapp.NativeBackendTest
