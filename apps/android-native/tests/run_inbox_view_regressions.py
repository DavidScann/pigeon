#!/usr/bin/env python3
"""Check the inbox UI against API 35 and run its offline host interactions."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
from xml.etree import ElementTree

sys.dont_write_bytecode = True
from run_recycling_regressions import SHIMS, run


def core():
    """The folder of the Rust library, which works out much of what the rows show."""
    root = Path(__file__).resolve().parents[3]
    target = Path(os.environ.get("CARGO_TARGET_DIR", root / "target")).resolve()
    subprocess.run(["cargo", "build", "--locked", "--offline", "--quiet", "--target-dir", target,
                    "-p", "messenger-android", "--features", "host-jni"], cwd=root, check=True)
    return target / "debug"


def attempt(path, library, name, source):
    arguments = [str(source)] if name == "SettingsViewTest" else []
    return subprocess.run(["java", "-Xcheck:jni", f"-Djava.library.path={library}", "--enable-native-access=ALL-UNNAMED", "-cp", path, "org.messengpui.nativeapp." + name, *arguments],
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)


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
        "StickerRecents", "NativeInbox", "LinkCard", "LinkCardView", "LinkDraft", "LinkDraftRow", "ReadableContent", "ReadableCard", "NativeWebInbox", "NativeInboxRows", "NativeInboxController", "NativeInputCallbacks",
        "NativeInboxView", "NativeInboxAdapter", "NativeInboxCompose", "NativeInboxEditor", "NativeInboxActivity",
        "LatestButton", "NativeLook", "NativeRows", "NativeWords", "ChatTheme", "ThemeLook", "ThemedBubble", "ChatThemes", "ThemeArt", "StateMark", "NativeSendBar", "NativeSendFlow", "LocationShare", "Mentions", "MentionStyle", "NativeE2eeText", "Palette", "EmojiText", "DrawnFace", "ChatDrafts", "NativeHistory", "ServerSearch", "SearchWords", "RowTime", "InitialDrawable",
        "PollCard", "PollSheet", "PollChoice", "Polls", "PollFlow", "ChatManageFlow", "NewMessageFlow",
        "MessageActions", "MessageActionIcon", "MessageOverlay", "MessageOverlayPlacement", "ChatPreview",
        "HeldEmoji", "ComposerPanel", "ComposerPanelState", "ComposerFold", "AttachChoices", "AttachSheet", "AttachmentInput", "MediaData", "MediaFiles", "MediaTransfer", "MediaCleaner", "LargeAttachment", "SendQueue", "SendRing", "HoldToRecord", "RecordBar", "HoldToSize", "PictureInput",
        "EmojiCatalog", "EmojiSearch", "EmojiGlyphs", "EmojiGrid", "PanelKey", "HeldKey",
        "VoiceBubble", "VoicePlayer", "VoiceRows", "MediaFacts", "TypingDots","ChatMotion",
        "ScreenParts", "PinnedList", "ViewerAnswer", "ReactionSheet", "SettingsRows", "RestoreHistory", "RestoreView", "SettingsList", "DarkMode", "LogOutQuestion", "ActiveStatus", "ActiveStatusQuestion", "MessengerSyncState",
        "ChatDetails", "CompareKeys", "ExpiryRules", "PersonPage", "DoubleTap", "PullRefresh", "GroundHold", "RecentPanel", "SwipeRow", "DataSaver", "PhotoRuns", "QuotedPicture", "PhotoGridRow", "ReplySwipe", "Presence", "PresenceDot", "AgoBadge", "CallCard", "MuteSign", "ReachSign", "ChatStart", "ActiveRow", "ListStage", "Stories", "StoryRow", "TabRules", "Accounts", "CarouselMath", "AccountCarousel", "MainTabs", "PigeonView", "PigeonName", "CallParty", "TileMath", "SoundShape",
    )]
    sdk = os.environ.get("ANDROID_SDK_ROOT") or os.environ.get("ANDROID_HOME")
    android = Path(sdk or Path.home() / "Android/Sdk").resolve() / "platforms/android-35/android.jar"
    if not android.is_file():
        raise SystemExit("Install Android API 35 locally or set ANDROID_SDK_ROOT.")

    library = core()
    with TemporaryDirectory(prefix="messengpui-inbox-view-") as directory:
        tmp = Path(directory)
        api, classes = tmp / "api", tmp / "host"
        api.mkdir()
        classes.mkdir()
        javac = ("javac", "--release", "8", "-Xlint:-options", "-encoding", "UTF-8",
                 "-classpath", android, "-d")
        # Catch Android API mismatches independently of the host doubles.
        # These three only the drawn recording bar needs, which has a double.
        run(*javac, api, *production, source / "ChatHeaderIcon.java", source / "VoiceRecorder.java",
            source / "PageMotion.java")

        doubles = sorted((host / "android").rglob("*.java"))
        for relative, content in SHIMS.items():
            # Use the SDK's inlined Gravity constants and inbox-specific overrides.
            if relative == "android/view/Gravity.java" or (host / relative).is_file():
                continue
            path = tmp / relative
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(content + "\n", encoding="utf-8")
            doubles.append(path)
        stood_in = [host / path.name if (host / path.name).is_file() else path for path in production]
        run(*javac, classes, *doubles, *stood_in, host / "ChatHeaderIcon.java", host / "NativeInboxViewTest.java", host / "ConversationLookTest.java",
            host / "MessageOverlayViewTest.java", host / "ComposerTest.java", host / "SettingsViewTest.java",
            host / "PinsAndReactionsViewTest.java", host / "JumpInChatTest.java", host / "InConversationTest.java",
            host / "GesturesTest.java", host / "ReadableRowsViewTest.java", host / "PhotoGridTest.java",
            host / "PhotoGridRowsTest.java", host / "ThemeViewTest.java", host / "PresenceViewTest.java",
            host / "CallPartyTest.java", host / "SoundShapeTest.java")
        tests = ["NativeInboxViewTest", "ConversationLookTest", "ComposerTest", "SettingsViewTest",
                 "PinsAndReactionsViewTest", "JumpInChatTest", "InConversationTest", "GesturesTest",
                 "ReadableRowsViewTest", "PhotoGridTest", "PhotoGridRowsTest", "ThemeViewTest",
                 "PresenceViewTest", "CallPartyTest", "SoundShapeTest"]
        path = os.pathsep.join(map(str, (classes, android)))
        failed = False
        # Each test is its own Java process, so they run side by side. All of them are reported.
        with ThreadPoolExecutor(int(os.environ.get("TEST_JOBS", 4))) as pool:
            for name, done in [(name, pool.submit(attempt, path, library, name, source)) for name in tests]:
                result = done.result()
                print(result.stdout, end="", flush=True)
                if result.returncode:
                    failed = True
                    print("FAIL " + name, flush=True)
        if failed:
            raise SystemExit(1)
    print("PASS Android API 35 compile and host inbox interactions. Device layout remains untested.")


if __name__ == "__main__":
    main()
