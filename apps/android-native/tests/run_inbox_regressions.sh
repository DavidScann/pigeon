#!/usr/bin/env bash
set -euo pipefail
inbox_root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../../.." && pwd)
inbox_json=${JSON_JAR:-"${HOME}/.gradle/caches/modules-2/files-2.1/org.json/json/20180813/8566b2b0391d9d4479ea225645c6ed47ef17fe41/json-20180813.jar"}
inbox_sdk=${ANDROID_SDK_ROOT:-${ANDROID_HOME:-"${HOME}/Android/Sdk"}}
inbox_android="$inbox_sdk/platforms/android-35/android.jar"
inbox_tmp=$(mktemp -d "${TMPDIR:-/tmp}/messengpui-inbox-reader.XXXXXX")
trap 'rm -rf "$inbox_tmp"' EXIT
inbox_classes="$inbox_tmp/classes"
inbox_database="$inbox_tmp/inbox.sqlite"
sequence_database="$inbox_tmp/sequence.sqlite"
inbox_source="$inbox_root/apps/android-native/src/org/messengpui/nativeapp"
inbox_test="$inbox_root/apps/android-native/tests/stateful-host"
test -f "$inbox_json"
test -f "$inbox_android"
mkdir -p "$inbox_classes"
inbox_target=${CARGO_TARGET_DIR:-"$inbox_root/target"}
if [[ $inbox_target != /* ]]; then inbox_target="$PWD/$inbox_target"; fi
(cd "$inbox_root" && cargo build --locked --offline --target-dir "$inbox_target" -p messenger-android --features host-jni)
(cd "$inbox_root" && cargo run --locked --offline --target-dir "$inbox_target" -p messenger-android --features host-jni --example inbox_fixture -- "$inbox_database")
(cd "$inbox_root" && cargo run --locked --offline --target-dir "$inbox_target" -p messenger-android --features host-jni --example inbox_packet_fixture -- "$sequence_database")
state_database="$inbox_tmp/web-inbox-7.sqlite"
(cd "$inbox_root" && cargo run --locked --offline --target-dir "$inbox_target" -p messenger-android --features host-jni --example inbox_state_fixture -- "$state_database")
card_database="$inbox_tmp/cards/web-inbox-7.sqlite"
mkdir -p "$inbox_tmp/cards"
(cd "$inbox_root" && cargo run --locked --offline --target-dir "$inbox_target" -p messenger-android --features host-jni --example inbox_state_fixture -- "$card_database" --stickers)
javac --release 8 -Xlint:-options -encoding UTF-8 -classpath "$inbox_json:$inbox_android" -d "$inbox_classes" \
    "$inbox_source/StickerRecents.java" "$inbox_source/NativeInbox.java" "$inbox_source/LinkCard.java" "$inbox_source/NativeInboxRows.java" "$inbox_source/NativeInboxController.java" \
    "$inbox_source/ServerSearch.java" "$inbox_source/NativeSearch.java" "$inbox_test/NativeSearchTest.java" \
    "$inbox_source/AttachmentInput.java" "$inbox_source/MediaData.java" "$inbox_source/MediaFiles.java" "$inbox_source/MediaCleaner.java" \
    "$inbox_source/LargeAttachment.java" "$inbox_source/MediaTransfer.java" "$inbox_source/NativeMedia.java" \
    "$inbox_source/NativeSendFlow.java" "$inbox_source/LinkDraft.java" "$inbox_source/LocationShare.java" "$inbox_source/HoldToSize.java" "$inbox_source/Mentions.java" "$inbox_source/NativeE2eeText.java" "$inbox_source/NativeWebSession.java" \
    "$inbox_source/NativeNotify.java" "$inbox_source/NativeCalls.java" \
    "$inbox_source/MessengerSyncState.java" "$inbox_source/NativeSendStatus.java" "$inbox_test/NativeSendStatusTest.java" \
    "$inbox_source/NativeSessionSender.java" "$inbox_source/NativeSendSetting.java" "$inbox_source/NativeCatalog.java" \
    "$inbox_source/NativeInboxCompose.java" "$inbox_test/NativeInboxComposeTest.java" \
    "$inbox_source/NativeInboxActivity.java" "$inbox_test/NativeInboxActivityTest.java" \
    "$inbox_source/NativeInboxEditor.java" "$inbox_test/NativeInboxEditorTest.java" \
    "$inbox_source/NativeInboxWriter.java" "$inbox_test/NativeInboxWriterTest.java" "$inbox_test/android/os/Looper.java" \
    "$inbox_test/NativeInboxTest.java" "$inbox_test/NativeInboxControllerTest.java" \
    "$inbox_test/NativeInboxRowsTest.java" "$inbox_test/NativeInboxIntegrationTest.java" "$inbox_test/NativeInboxStateTest.java"
java -cp "$inbox_classes:$inbox_android" org.messengpui.nativeapp.NativeInboxRowsTest
java -cp "$inbox_classes:$inbox_android" org.messengpui.nativeapp.NativeInboxEditorTest
java -cp "$inbox_classes:$inbox_json:$inbox_android" org.messengpui.nativeapp.NativeSendStatusTest
java -cp "$inbox_classes:$inbox_json:$inbox_android" org.messengpui.nativeapp.NativeInboxControllerTest
java -Xcheck:jni -Djava.library.path="$inbox_target/debug" -cp "$inbox_classes:$inbox_android" \
    org.messengpui.nativeapp.NativeSearchTest
java -Xcheck:jni -Djava.library.path="$inbox_target/debug" -cp "$inbox_classes:$inbox_json:$inbox_android" \
    org.messengpui.nativeapp.NativeInboxStateTest "$state_database" "$card_database"
for test_name in NativeInboxTest NativeInboxIntegrationTest; do
    java -Djava.library.path="$inbox_target/debug" \
        -cp "$inbox_classes:$inbox_json:$inbox_android" \
        "org.messengpui.nativeapp.$test_name" "$inbox_database"
done
for phase in write reopen; do
    java -Xcheck:jni -Djava.library.path="$inbox_target/debug" \
        -cp "$inbox_classes:$inbox_json:$inbox_android" \
        org.messengpui.nativeapp.NativeInboxWriterTest "$sequence_database" "$inbox_database" \
        "$inbox_root/evidence/authentication/a05-successor-b05/compact-oracle.tsv" "$phase"
done
for database in "$inbox_database" "$sequence_database"; do
    for phase in write reopen; do
        java -Xcheck:jni -Djava.library.path="$inbox_target/debug" \
            -cp "$inbox_classes:$inbox_android" \
            org.messengpui.nativeapp.NativeInboxComposeTest "$database" "$phase"
        java -Xcheck:jni -Djava.library.path="$inbox_target/debug" \
            -cp "$inbox_classes:$inbox_android" \
            org.messengpui.nativeapp.NativeInboxActivityTest "$database" "$phase"
    done
done
