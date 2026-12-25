#!/usr/bin/env python3
"""Check the inbox UI against API 35 and run its offline host interactions."""
import os
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from xml.etree import ElementTree

sys.dont_write_bytecode = True
from run_recycling_regressions import SHIMS, run


def cutout(res):
    """The chat screens draw into the display cutout's side, so that side of a landscape screen is not black."""
    for name in ("values/styles.xml", "values-night/styles.xml"):
        styles = {style.get("name"): {item.get("name"): item.text for item in style}
                  for style in ElementTree.parse(res / name).getroot().findall("style")}
        mode = styles["SessionTheme"].get("android:windowLayoutInDisplayCutoutMode")
        if mode != "shortEdges":
            raise SystemExit(f"FAIL {name}: the session screens do not draw beside the display cutout.")


def main():
    tests = Path(__file__).resolve().parent
    cutout(tests.parent / "res")
    host = tests / "inbox-view-host"
    source = tests.parent / "src/org/messengpui/nativeapp"
    production = [source / (name + ".java") for name in (
        "StickerRecents", "NativeInbox", "LinkCard", "LinkCardView", "ReadableContent", "ReadableCard", "NativeWebInbox", "NativeInboxRows", "NativeInboxController", "NativeInputCallbacks",
        "NativeInboxView", "NativeInboxAdapter", "NativeInboxCompose", "NativeInboxEditor", "NativeInboxActivity",
        "LatestButton", "ChatTheme", "ThemeLook", "ThemedBubble", "ChatThemes", "ThemeArt", "StateMark", "NativeSendBar", "NativeSendFlow", "LocationShare", "Mentions", "MentionStyle", "NativeE2eeText", "Palette", "EmojiText", "ChatDrafts", "NativeHistory", "ServerSearch", "SearchWords", "RowTime", "InitialDrawable",
        "PollCard", "Polls", "PollFlow", "ChatManageFlow", "NewMessageFlow",
        "MessageActions", "MessageActionIcon", "MessageOverlay", "MessageOverlayPlacement",
        "ComposerPanel", "ComposerPanelState", "ComposerFold", "AttachChoices", "AttachSheet", "AttachmentInput", "MediaData", "MediaFiles", "MediaTransfer", "MediaCleaner", "LargeAttachment", "FileBatch", "HoldToRecord", "HoldToSize", "PictureInput",
        "EmojiCatalog", "EmojiSearch",
        "VoiceBubble", "VoicePlayer", "VoiceRows", "MediaFacts", "TypingDots","ChatMotion",
        "ScreenParts", "PinnedList", "ViewerAnswer", "ReactionSheet", "SettingsRows", "RestoreHistory", "RestoreView", "SettingsList", "DarkMode", "LogOutQuestion", "ActiveStatus", "ActiveStatusQuestion", "MessengerSyncState",
        "ChatDetails", "CompareKeys", "ExpiryRules", "PersonPage", "DoubleTap", "PullRefresh", "RecentPanel", "SwipeRow", "DataSaver", "PhotoRuns", "PhotoGridRow", "Presence", "PresenceDot", "AgoBadge", "MuteSign", "ReachSign", "ChatStart", "ActiveRow", "TabRules", "MainTabs",
    )]
    sdk = os.environ.get("ANDROID_SDK_ROOT") or os.environ.get("ANDROID_HOME")
    android = Path(sdk or Path.home() / "Android/Sdk").resolve() / "platforms/android-35/android.jar"
    if not android.is_file():
        raise SystemExit("Install Android API 35 locally or set ANDROID_SDK_ROOT.")

    with TemporaryDirectory(prefix="messengpui-inbox-view-") as directory:
        tmp = Path(directory)
        api, classes = tmp / "api", tmp / "host"
        api.mkdir()
        classes.mkdir()
        javac = ("javac", "--release", "8", "-Xlint:-options", "-encoding", "UTF-8",
                 "-classpath", android, "-d")
        # Catch Android API mismatches independently of the host doubles.
        run(*javac, api, *production)

        doubles = sorted((host / "android").rglob("*.java"))
        for relative, content in SHIMS.items():
            # Use the SDK's inlined Gravity constants and inbox-specific overrides.
            if relative == "android/view/Gravity.java" or (host / relative).is_file():
                continue
            path = tmp / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content + "\n", encoding="utf-8")
            doubles.append(path)
        run(*javac, classes, *doubles, *production, host / "NativeInboxViewTest.java", host / "ConversationLookTest.java",
            host / "MessageOverlayViewTest.java", host / "ComposerTest.java", host / "SettingsViewTest.java",
            host / "PinsAndReactionsViewTest.java", host / "JumpInChatTest.java", host / "InConversationTest.java",
            host / "GesturesTest.java", host / "ReadableRowsViewTest.java", host / "PhotoGridTest.java",
            host / "PhotoGridRowsTest.java", host / "ThemeViewTest.java", host / "PresenceViewTest.java")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.NativeInboxViewTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.ConversationLookTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.ComposerTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.SettingsViewTest", source)
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.PinsAndReactionsViewTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.JumpInChatTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.InConversationTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.GesturesTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.ReadableRowsViewTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.PhotoGridTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.PhotoGridRowsTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.ThemeViewTest")
        run("java", "-cp", os.pathsep.join(map(str, (classes, android))),
            "org.messengpui.nativeapp.PresenceViewTest")
    print("PASS Android API 35 compile and host inbox interactions. Device layout remains untested.")


if __name__ == "__main__":
    main()
