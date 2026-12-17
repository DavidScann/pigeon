#!/usr/bin/env bash
set -euo pipefail
sqlite_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
sqlite_out=${1:-"$sqlite_root/artifacts/native-sqlite-host-tests"}
sqlite_json=${JSON_JAR:-"$HOME/.gradle/caches/modules-2/files-2.1/org.json/json/20180813/8566b2b0391d9d4479ea225645c6ed47ef17fe41/json-20180813.jar"}
sqlite_sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-"$HOME/Android/Sdk"}}
sqlite_android="$sqlite_sdk/platforms/android-35/android.jar"
sqlite_src="$sqlite_root/apps/android-native/src/org/messengpui/nativeapp"
test -f "$sqlite_json"
test -f "$sqlite_android"
mkdir -p "$sqlite_out"
(cd "$sqlite_root" && cargo build --locked --offline -p messenger-android --features host-jni)
javac --release 8 -Xlint:-options -classpath "$sqlite_json:$sqlite_android" -d "$sqlite_out" \
    "$sqlite_src/CoreCommand.java" "$sqlite_src/CoreActionRejected.java" \
    "$sqlite_src/OrderedCoreCoordinator.java" "$sqlite_src/AtomicSnapshotStore.java" \
    "$sqlite_src/NativeCore.java" "$sqlite_src/NativeCoreSession.java" \
    "$sqlite_src/SqliteCoreBackend.java" "$sqlite_src/NativeDatabase.java" \
    "$sqlite_root/apps/android-native/tests/stateful-host/android/os/Looper.java" \
    "$sqlite_root/apps/android-native/tests/stateful-host/SqliteBackendTest.java"
java -Djava.library.path="$sqlite_root/target/debug" -cp "$sqlite_out:$sqlite_json:$sqlite_android" org.messengpui.nativeapp.SqliteBackendTest
