#!/usr/bin/env bash
set -euo pipefail
web_repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
web_sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Android/Sdk}}
web_json=${JSON_JAR:-"$HOME/.gradle/caches/modules-2/files-2.1/org.json/json/20180813/8566b2b0391d9d4479ea225645c6ed47ef17fe41/json-20180813.jar"}
web_android_jar=${ANDROID_JAR:-$web_sdk/platforms/android-35/android.jar}
if [[ ! -f "$web_android_jar" ]]; then
    printf '%s\n' 'Android API 35 jar missing; set ANDROID_JAR to compile the production Android APIs.' >&2
    exit 2
fi
web_build=$(mktemp -d "${TMPDIR:-/tmp}/messengpui-web-session-host.XXXXXXXX")
trap 'rm -rf -- "$web_build"' EXIT
# Much of what the screens say is worked out in Rust.
web_target=${CARGO_TARGET_DIR:-"$web_repo/target"}
if [[ $web_target != /* ]]; then web_target="$PWD/$web_target"; fi
(cd "$web_repo" && cargo build --locked --offline --quiet --target-dir "$web_target" -p messenger-android --features host-jni)
web_src="$web_repo/apps/android-native/src/org/messengpui/nativeapp"
# The activity compiles against the real API surface; only the pure validator and store run here.
javac -Xlint:all -Xlint:-deprecation -cp "$web_android_jar" -sourcepath "$web_repo/apps/android-native/src" -d "$web_build" \
    "$web_src/WebSessionCookies.java" "$web_src/NativeSessionStore.java" "$web_src/WebSessionLoginActivity.java" \
    "$web_src/NativeE2eeKey.java" "$web_src/NativeE2eeText.java" "$web_src/NativeWebSession.java" "$web_src/WebSessionStatusActivity.java" \
    "$web_src/NotificationPlanner.java" "$web_src/MessengerSyncService.java" "$web_src/Palette.java" "$web_src/WebChatTools.java" "$web_src/ChatMedia.java" \
    "$web_src/CallPlanner.java" "$web_src/CallHandoff.java" "$web_src/CallOpenActivity.java" "$web_src/NativeCalls.java" \
    "$web_src/CallPage.java" "$web_src/CallProfile.java" "$web_src/CallActivity.java" "$web_src/CallStage.java" "$web_src/CallPaper.java" "$web_src/NativeLook.java" "$web_src/CallAudio.java" "$web_src/CallService.java" "$web_src/CallBrowser.java" "$web_src/CallRingingService.java" \
    "$web_repo/tests/web-session-host/AttachmentExportTest.java" \
    "$web_src/AttachmentInput.java" "$web_repo/tests/web-session-host/AttachmentInputTest.java" \
    "$web_src/NativeSearch.java" "$web_src/ServerSearch.java" "$web_src/SearchWords.java" "$web_repo/tests/web-session-host/SearchWordsTest.java" "$web_repo/tests/web-session-host/ServerSearchTest.java" \
    "$web_src/NativePeople.java" "$web_src/NewMessage.java" "$web_src/NewMessageFlow.java" \
    "$web_repo/tests/web-session-host/NewMessageFlowTest.java" \
    "$web_src/NativeChatManager.java" "$web_src/ChatManageFlow.java" "$web_src/ChatManager.java" "$web_src/GroupPhoto.java" "$web_src/ChatPhoto.java" \
    "$web_repo/tests/web-session-host/ChatManageFlowTest.java" \
    "$web_src/RecentSearches.java" "$web_repo/tests/web-session-host/RecentSearchesTest.java" \
    "$web_src/PhotoSaver.java" "$web_repo/tests/web-session-host/PhotoSaverTest.java" \
    "$web_src/StreetAddresses.java" "$web_repo/tests/web-session-host/StreetAddressesTest.java" \
    "$web_src/PersonPage.java" "$web_repo/tests/web-session-host/PersonPageTest.java" \
    "$web_src/ChatDetails.java" "$web_src/ChatDetailsScreen.java" "$web_repo/tests/web-session-host/ChatDetailsTest.java" \
    "$web_src/CompareKeys.java" "$web_src/CompareKeysScreen.java" "$web_repo/tests/web-session-host/CompareKeysTest.java" \
    "$web_src/QrCode.java" "$web_src/InviteLink.java" "$web_repo/tests/web-session-host/QrCodeTest.java" \
    "$web_src/ScreenParts.java" "$web_src/SettingsRows.java" "$web_src/SettingsList.java" "$web_src/SettingsScreen.java" "$web_src/AppIcon.java" \
    "$web_src/NativeRestore.java" "$web_src/RestoreHistory.java" "$web_src/RestoreView.java" "$web_src/RestoreScreen.java" \
    "$web_src/DarkMode.java" "$web_src/LogOutQuestion.java" "$web_src/ShareActivity.java" "$web_src/Bubbles.java" "$web_src/ChatPreview.java" \
    "$web_repo/tests/web-session-host/SettingsTest.java" \
    "$web_src/ActiveStatus.java" "$web_src/ActiveStatusQuestion.java" "$web_repo/tests/web-session-host/ActiveStatusTest.java" \
    "$web_src/TabRules.java" "$web_repo/tests/web-session-host/TabRulesTest.java" \
    "$web_src/Accounts.java" "$web_src/CarouselMath.java" "$web_src/AccountCarousel.java" "$web_repo/tests/web-session-host/AccountsTest.java" \
    "$web_src/Presence.java" "$web_repo/tests/web-session-host/PresenceTest.java" \
    "$web_repo/tests/web-session-host/PeopleTest.java" \
    "$web_src/RowTime.java" "$web_repo/tests/web-session-host/RowTimeTest.java" \
    "$web_src/NativePolls.java" "$web_src/Polls.java" "$web_src/PollFlow.java" "$web_src/PollCard.java" \
    "$web_src/PollActions.java" "$web_repo/tests/web-session-host/PollsTest.java" \
    "$web_src/ShareInput.java" "$web_repo/tests/web-session-host/ShareInputTest.java" \
    "$web_src/ShareSpool.java" "$web_repo/tests/web-session-host/ShareSpoolTest.java" \
    "$web_src/ShortcutSync.java" "$web_repo/tests/web-session-host/ShortcutSyncTest.java" \
    "$web_src/LinkDraft.java" "$web_src/LinkDraftRow.java" "$web_src/NativeLinks.java" "$web_src/ForwardFlow.java" "$web_src/ForwardSheet.java" "$web_src/FullScreen.java" "$web_repo/tests/web-session-host/ForwardFlowTest.java" \
    "$web_src/ChatLinks.java" "$web_repo/tests/web-session-host/ChatLinksTest.java" \
    "$web_src/Mentions.java" "$web_repo/tests/web-session-host/MentionsTest.java" \
    "$web_src/LinkCard.java" "$web_repo/tests/web-session-host/LinkCardTest.java" \
    "$web_src/MediaCleaner.java" "$web_repo/tests/web-session-host/MediaCleanerTest.java" \
    "$web_src/SendQueue.java" "$web_repo/tests/web-session-host/SendQueueTest.java" "$web_src/MediaSends.java" "$web_src/MediaForms.java" "$web_src/SendPreview.java" "$web_src/HeldRow.java" "$web_src/SendRing.java" \
    "$web_src/HoldToRecord.java" "$web_repo/tests/web-session-host/HoldToRecordTest.java" \
    "$web_src/HoldToSize.java" "$web_repo/tests/web-session-host/HoldToSizeTest.java" \
    "$web_src/VoiceRecorder.java" "$web_src/CameraCapture.java" "$web_src/CaptureProvider.java" \
    "$web_src/SharedMedia.java" "$web_src/SharedMediaScreen.java" "$web_src/PinnedMessagesScreen.java" "$web_src/PinnedList.java" "$web_src/ReactionSheet.java" "$web_src/ShareOut.java" "$web_src/SharedFileProvider.java" \
    "$web_src/ViewerActions.java" "$web_repo/tests/web-session-host/SharedMediaTest.java" \
    "$web_src/ServerMedia.java" "$web_src/NativeSharedMedia.java" "$web_repo/tests/web-session-host/ServerMediaTest.java" \
    "$web_repo/tests/web-session-host/ShareOutTest.java" \
    "$web_src/ViewerMath.java" "$web_src/MediaAlbum.java" "$web_src/MediaLoad.java" "$web_src/MediaStage.java" \
    "$web_src/MediaViewer.java" "$web_src/ChatPlayer.java" "$web_src/LegacyGif.java" \
    "$web_repo/tests/web-session-host/MediaViewerTest.java" \
    "$web_src/ViewerRegion.java" "$web_src/ViewerKept.java" "$web_src/ViewerSharpener.java" "$web_src/NativeGallery.java" \
    "$web_repo/tests/web-session-host/ViewerRegionTest.java" \
    "$web_repo/tests/web-session-host/WebSessionCookiesTest.java" \
    "$web_repo/tests/web-session-host/WebInboxTextTest.java" \
    "$web_repo/tests/web-session-host/E2eeKeyNamespaceTest.java" \
    "$web_repo/tests/web-session-host/E2eeStatusTextTest.java" \
    "$web_repo/tests/web-session-host/ChatAlertsTest.java" \
    "$web_repo/tests/web-session-host/ActiveNoticesTest.java" \
    "$web_repo/tests/web-session-host/ReplyOutboxTest.java" \
    "$web_repo/tests/web-session-host/NotificationPlannerTest.java" \
    "$web_src/ReactionNews.java" "$web_repo/tests/web-session-host/ReactionNewsTest.java" \
    "$web_src/Stories.java" "$web_src/NativeStories.java" "$web_src/StoryFeed.java" "$web_src/StoryRow.java" "$web_src/StoryScreen.java" "$web_src/NoteSheet.java" "$web_src/NoteSong.java" "$web_src/SongPicker.java" "$web_src/MediaPieces.java" "$web_src/SongMark.java" "$web_src/SongTimeline.java" "$web_src/SongShape.java" "$web_src/Spring.java" "$web_src/SongBands.java" "$web_src/NoteStage.java" "$web_src/NotePaper.java" "$web_src/ListStage.java" "$web_src/StoryCompose.java" "$web_src/StoryPhoto.java" "$web_repo/tests/web-session-host/StoriesTest.java" \
    "$web_src/DataSaver.java" "$web_repo/tests/web-session-host/DataSaverTest.java" \
    "$web_src/MediaData.java" "$web_src/MediaFiles.java" "$web_src/MediaTransfer.java" "$web_src/MediaProgress.java" \
    "$web_src/NativeMedia.java" "$web_repo/tests/web-session-host/MediaTransferTest.java" \
    "$web_src/LargeAttachment.java" "$web_repo/tests/web-session-host/LargeAttachmentTest.java" \
    "$web_src/MessageGone.java" "$web_repo/tests/web-session-host/MessageGoneTest.java" \
    "$web_src/LargePicture.java" "$web_src/PictureCodec.java" "$web_src/LargePick.java" "$web_repo/tests/web-session-host/LargePictureTest.java" \
    "$web_src/VideoRules.java" "$web_repo/tests/web-session-host/VideoRulesTest.java" \
    "$web_src/VideoCodecs.java" "$web_src/VideoPump.java" "$web_src/VideoMaker.java" \
    "$web_repo/tests/web-session-host/VideoMakerTest.java" \
    "$web_src/VideoShare.java" "$web_repo/tests/web-session-host/VideoShareTest.java" \
    "$web_repo/tests/web-session-host/CallPlannerTest.java" \
    "$web_repo/tests/web-session-host/CallHandoffTest.java" \
    "$web_repo/tests/web-session-host/CallPageTest.java" \
    "$web_repo/tests/web-session-host/CallProfileTest.java" \
    "$web_repo/tests/web-session-host/CallAudioTest.java" \
    "$web_repo/tests/web-session-host/NativeChatDraftsTest.java" \
    "$web_repo/tests/web-session-host/WatchedChatsTest.java" \
    "$web_repo/tests/web-session-host/ReminderTest.java" \
    "$web_repo/tests/web-session-host/NativeSendFlowTest.java" \
    "$web_repo/tests/web-session-host/NativeSendSettingTest.java" \
    "$web_repo/tests/web-session-host/PaletteTest.java" \
    "$web_src/GifTranscoder.java" "$web_src/StickerRecents.java" "$web_src/StickerTray.java" "$web_src/StickerFiles.java" "$web_src/StickerMotion.java" \
    "$web_repo/tests/web-session-host/GifTranscoderTest.java" \
    "$web_repo/tests/web-session-host/StickerRecentsTest.java" \
    "$web_repo/tests/web-session-host/AvatarDiskTest.java" \
    "$web_repo/tests/web-session-host/ChatMediaTest.java" \
    "$web_src/EmojiText.java" "$web_src/EmojiCatalog.java" "$web_repo/tests/web-session-host/EmojiTextTest.java" \
    "$web_src/ExpiryRules.java" "$web_repo/tests/web-session-host/ExpiryRulesTest.java" \
    "$web_src/ComposerPanelState.java" "$web_src/ComposerFold.java" "$web_src/AttachChoices.java" \
    "$web_src/LocationShare.java" "$web_src/LocationPrompt.java" "$web_repo/tests/web-session-host/LocationShareTest.java" \
    "$web_repo/tests/web-session-host/ComposerRulesTest.java" \
    "$web_repo/tests/web-session-host/VoiceRecorderTest.java" "$web_repo/tests/web-session-host/CameraCaptureTest.java" \
    "$web_src/VoicePlayer.java" "$web_repo/tests/web-session-host/VoicePlayerTest.java" \
    "$web_src/ChatMotion.java" "$web_repo/tests/web-session-host/ChatMotionTest.java" \
    "$web_src/PhotoEdit.java" "$web_src/PhotoDraft.java" "$web_repo/tests/web-session-host/PhotoEditTest.java" \
    "$web_src/MessageActions.java" "$web_src/MessageOverlayPlacement.java" \
    "$web_repo/tests/web-session-host/MessageActionsTest.java" \
    "$web_src/IncomingLink.java" "$web_src/LinkActivity.java" "$web_repo/tests/web-session-host/IncomingLinkTest.java" \
    "$web_src/NativeJoin.java" "$web_src/JoinFlow.java" "$web_repo/tests/web-session-host/JoinFlowTest.java" \
    "$web_src/ReadableContent.java" "$web_repo/tests/web-session-host/ReadableContentTest.java" \
    "$web_src/AppLock.java" "$web_src/LockFlow.java" "$web_src/LockGate.java" "$web_repo/tests/web-session-host/AppLockTest.java" \
    "$web_src/GalleryAccess.java" "$web_src/GalleryModel.java" "$web_repo/tests/web-session-host/GalleryTest.java" \
    "$web_src/SearchPause.java" "$web_src/StickerList.java" "$web_repo/tests/web-session-host/StickerPickerTest.java" \
    "$web_src/GifPicker.java" "$web_src/GifShelf.java" "$web_repo/tests/web-session-host/GifPickerTest.java"
# Each test is its own Java process, so they run side by side. A failure stops nothing else: all are reported.
web_queue="$web_build/queue"
queue() { printf '%s\n' "$*" >> "$web_queue"; }
run_one() {
    local name=$1 log="$web_build/$1.log"; shift
    if java -ea -Xcheck:jni --enable-native-access=ALL-UNNAMED -Djava.library.path="$web_target/debug" "$@" -cp "$web_build:$web_json:$web_android_jar" "org.messengpui.nativeapp.$name" > "$log" 2>&1; then
        cat -- "$log"
    else
        printf 'FAIL %s\n%s\n' "$name" "$(cat -- "$log")"
        return 1
    fi
}
export -f run_one
export web_build web_android_jar web_json web_target
queue WebSessionCookiesTest
queue WebInboxTextTest
queue E2eeKeyNamespaceTest
queue E2eeStatusTextTest
queue NotificationPlannerTest
queue ReactionNewsTest
queue DataSaverTest
queue StoriesTest
queue GalleryTest
# A heap smaller than the largest file it copies: what grows with the file fails here.
queue MediaTransferTest -Xmx48m
queue LargeAttachmentTest -Xmx16m
queue LargePictureTest -Xmx64m
queue MessageGoneTest
queue VideoRulesTest
# Holds one made video several times over to look inside it.
queue VideoMakerTest -Xmx128m
queue VideoShareTest
queue CallPlannerTest
queue ExpiryRulesTest
queue QrCodeTest
queue ComposerRulesTest
queue LocationShareTest
queue CallHandoffTest
queue CallPageTest
queue CallProfileTest
queue CallAudioTest
queue NativeSendFlowTest
queue NativeSendSettingTest
queue PaletteTest
queue PollsTest
queue ServerSearchTest
queue SearchWordsTest
queue GifTranscoderTest
queue StickerRecentsTest
queue ChatMediaTest
queue EmojiTextTest
queue MediaCleanerTest
queue SendQueueTest
queue HoldToRecordTest
queue HoldToSizeTest
queue VoiceRecorderTest
queue CameraCaptureTest
queue SharedMediaTest
queue ServerMediaTest
queue ShareOutTest
queue MediaViewerTest
queue ViewerRegionTest
queue AttachmentInputTest
queue NativeChatDraftsTest
queue WatchedChatsTest
queue ReminderTest
queue AttachmentExportTest
queue AvatarDiskTest
queue ActiveNoticesTest
queue ReplyOutboxTest
queue ChatAlertsTest
queue NewMessageFlowTest
queue ChatManageFlowTest
queue ChatDetailsTest
queue CompareKeysTest
queue PersonPageTest
queue PhotoSaverTest
queue StreetAddressesTest
queue RecentSearchesTest
queue SettingsTest
queue ActiveStatusTest
queue TabRulesTest
queue AccountsTest
queue PresenceTest
queue PeopleTest
queue RowTimeTest
queue ChatLinksTest
queue ForwardFlowTest
queue ShortcutSyncTest
queue ShareInputTest
queue ShareSpoolTest -Xmx64m
queue MentionsTest
queue LinkCardTest
queue MessageActionsTest
queue IncomingLinkTest
queue JoinFlowTest
queue ReadableContentTest
queue AppLockTest
queue VoicePlayerTest
queue ChatMotionTest
queue PhotoEditTest
queue StickerPickerTest
queue GifPickerTest
xargs -a "$web_queue" -P "${TEST_JOBS:-4}" -L 1 bash -c 'run_one "$@"' run_one
