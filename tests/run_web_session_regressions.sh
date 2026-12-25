#!/usr/bin/env bash
set -euo pipefail
web_repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
web_sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-/home/user/Android/Sdk}}
web_android_jar=${ANDROID_JAR:-$web_sdk/platforms/android-35/android.jar}
if [[ ! -f "$web_android_jar" ]]; then
    printf '%s\n' 'Android API 35 jar missing; set ANDROID_JAR to compile the production Android APIs.' >&2
    exit 2
fi
web_build=$(mktemp -d "${TMPDIR:-/tmp}/messengpui-web-session-host.XXXXXXXX")
trap 'rm -rf -- "$web_build"' EXIT
web_src="$web_repo/apps/android-native/src/org/messengpui/nativeapp"
# The activity compiles against the real API surface; only the pure validator and store run here.
javac -Xlint:all -Xlint:-deprecation -cp "$web_android_jar" -sourcepath "$web_repo/apps/android-native/src" -d "$web_build" \
    "$web_src/WebSessionCookies.java" "$web_src/NativeSessionStore.java" "$web_src/WebSessionLoginActivity.java" \
    "$web_src/NativeE2eeKey.java" "$web_src/NativeE2eeText.java" "$web_src/NativeWebSession.java" "$web_src/WebSessionStatusActivity.java" \
    "$web_src/NotificationPlanner.java" "$web_src/MessengerSyncService.java" "$web_src/Palette.java" "$web_src/WebChatTools.java" "$web_src/ChatMedia.java" \
    "$web_src/CallPlanner.java" "$web_src/CallHandoff.java" "$web_src/CallOpenActivity.java" "$web_src/NativeCalls.java" \
    "$web_repo/tests/web-session-host/AttachmentExportTest.java" \
    "$web_src/AttachmentInput.java" "$web_repo/tests/web-session-host/AttachmentInputTest.java" \
    "$web_src/NativeSearch.java" "$web_src/ServerSearch.java" "$web_src/SearchWords.java" "$web_repo/tests/web-session-host/SearchWordsTest.java" "$web_repo/tests/web-session-host/ServerSearchTest.java" \
    "$web_src/NativePeople.java" "$web_src/NewMessage.java" "$web_src/NewMessageFlow.java" \
    "$web_repo/tests/web-session-host/NewMessageFlowTest.java" \
    "$web_src/NativeChatManager.java" "$web_src/ChatManageFlow.java" "$web_src/ChatManager.java" "$web_src/GroupPhoto.java" \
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
    "$web_src/DarkMode.java" "$web_src/LogOutQuestion.java" "$web_src/ShareActivity.java" \
    "$web_repo/tests/web-session-host/SettingsTest.java" \
    "$web_src/ActiveStatus.java" "$web_src/ActiveStatusQuestion.java" "$web_repo/tests/web-session-host/ActiveStatusTest.java" \
    "$web_src/TabRules.java" "$web_repo/tests/web-session-host/TabRulesTest.java" \
    "$web_src/Presence.java" "$web_repo/tests/web-session-host/PresenceTest.java" \
    "$web_repo/tests/web-session-host/PeopleTest.java" \
    "$web_src/RowTime.java" "$web_repo/tests/web-session-host/RowTimeTest.java" \
    "$web_src/NativePolls.java" "$web_src/Polls.java" "$web_src/PollFlow.java" "$web_src/PollCard.java" \
    "$web_src/PollActions.java" "$web_repo/tests/web-session-host/PollsTest.java" \
    "$web_src/ShareInput.java" "$web_repo/tests/web-session-host/ShareInputTest.java" \
    "$web_src/ShareSpool.java" "$web_repo/tests/web-session-host/ShareSpoolTest.java" \
    "$web_src/ShortcutSync.java" "$web_repo/tests/web-session-host/ShortcutSyncTest.java" \
    "$web_src/ForwardFlow.java" "$web_src/ForwardSheet.java" "$web_src/FullScreen.java" "$web_repo/tests/web-session-host/ForwardFlowTest.java" \
    "$web_src/ChatLinks.java" "$web_repo/tests/web-session-host/ChatLinksTest.java" \
    "$web_src/Mentions.java" "$web_repo/tests/web-session-host/MentionsTest.java" \
    "$web_src/LinkCard.java" "$web_repo/tests/web-session-host/LinkCardTest.java" \
    "$web_src/MediaCleaner.java" "$web_repo/tests/web-session-host/MediaCleanerTest.java" \
    "$web_src/FileBatch.java" "$web_repo/tests/web-session-host/FileBatchTest.java" "$web_src/BatchConfirm.java" \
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
    "$web_repo/tests/web-session-host/NativeChatDraftsTest.java" \
    "$web_repo/tests/web-session-host/WatchedChatsTest.java" \
    "$web_repo/tests/web-session-host/ReminderTest.java" \
    "$web_repo/tests/web-session-host/NativeSendFlowTest.java" \
    "$web_repo/tests/web-session-host/NativeSendSettingTest.java" \
    "$web_repo/tests/web-session-host/PaletteTest.java" \
    "$web_src/GifTranscoder.java" "$web_src/StickerRecents.java" "$web_src/StickerTray.java" \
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
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.WebSessionCookiesTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.WebInboxTextTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.E2eeKeyNamespaceTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.E2eeStatusTextTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.NotificationPlannerTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ReactionNewsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.DataSaverTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.GalleryTest
# A heap smaller than the largest file it copies: what grows with the file fails here.
java -ea -Xmx48m -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.MediaTransferTest
java -ea -Xmx16m -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.LargeAttachmentTest
java -ea -Xmx64m -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.LargePictureTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.MessageGoneTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.VideoRulesTest
# Holds one made video several times over to look inside it.
java -ea -Xmx128m -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.VideoMakerTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.VideoShareTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.CallPlannerTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ExpiryRulesTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.QrCodeTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ComposerRulesTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.LocationShareTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.CallHandoffTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.NativeSendFlowTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.NativeSendSettingTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.PaletteTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.PollsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ServerSearchTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.SearchWordsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.GifTranscoderTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.StickerRecentsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ChatMediaTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.EmojiTextTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.MediaCleanerTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.FileBatchTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.HoldToRecordTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.HoldToSizeTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.VoiceRecorderTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.CameraCaptureTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.SharedMediaTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ServerMediaTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ShareOutTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.MediaViewerTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ViewerRegionTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.AttachmentInputTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.NativeChatDraftsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.WatchedChatsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ReminderTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.AttachmentExportTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.AvatarDiskTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ActiveNoticesTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ReplyOutboxTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ChatAlertsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.NewMessageFlowTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ChatManageFlowTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ChatDetailsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.CompareKeysTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.PersonPageTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.PhotoSaverTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.StreetAddressesTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.RecentSearchesTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.SettingsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ActiveStatusTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.TabRulesTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.PresenceTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.PeopleTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.RowTimeTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ChatLinksTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ForwardFlowTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ShortcutSyncTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ShareInputTest
java -ea -Xmx64m -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ShareSpoolTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.MentionsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.LinkCardTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.MessageActionsTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.IncomingLinkTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.JoinFlowTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ReadableContentTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.AppLockTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.VoicePlayerTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.ChatMotionTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.PhotoEditTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.StickerPickerTest
java -ea -cp "$web_build:$web_android_jar" org.messengpui.nativeapp.GifPickerTest
