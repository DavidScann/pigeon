#!/usr/bin/env bash
set -euo pipefail
regression_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
regression_out=${1:-"$regression_root/artifacts/native-android-host-tests"}
native_src="$regression_root/apps/android-native/src/org/messengpui/nativeapp"
mkdir -p -- "$regression_out"
javac --release 8 -Xlint:-options -d "$regression_out" \
    "$native_src/CoreCommand.java" "$native_src/CoreActionRejected.java" \
    "$native_src/OrderedCoreCoordinator.java" "$native_src/AtomicSnapshotStore.java" \
    "$native_src/UiRequestGate.java" "$native_src/NativeSendCallbacks.java" \
    "$native_src/SyncRestart.java" "$regression_root/apps/android-native/tests/SyncRestartTest.java" \
    "$native_src/ActiveNotices.java" "$regression_root/tests/web-session-host/ActiveNoticesTest.java" \
    "$native_src/NoticeContent.java" "$native_src/ReplyLedger.java" "$native_src/NativeSendFlow.java" "$native_src/LinkDraft.java" "$native_src/LocationShare.java" "$native_src/HoldToSize.java" "$native_src/Mentions.java" "$native_src/NativeRows.java" \
    "$native_src/AttachmentInput.java" "$native_src/MediaData.java" "$native_src/MediaFiles.java" \
    "$native_src/MediaCleaner.java" "$native_src/LargeAttachment.java" \
    "$native_src/NativeE2eeText.java" "$native_src/ReplyOutbox.java" "$regression_root/tests/web-session-host/ReplyOutboxTest.java" \
    "$native_src/NotificationPlanner.java" "$regression_root/tests/web-session-host/NotificationPlannerTest.java" \
    "$native_src/CallPlanner.java" "$regression_root/tests/web-session-host/CallPlannerTest.java" \
    "$regression_root/apps/android-native/tests/CoordinatorTest.java" \
    "$regression_root/apps/android-native/tests/NativeSendCallbacksTest.java" \
    "$regression_root/apps/android-native/tests/RejectedActionTest.java"
for regression_test in CoordinatorTest NativeSendCallbacksTest RejectedActionTest SyncRestartTest NotificationPlannerTest ActiveNoticesTest ReplyOutboxTest CallPlannerTest; do
    java -cp "$regression_out" "org.messengpui.nativeapp.$regression_test"
done
