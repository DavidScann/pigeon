import importlib.util
from pathlib import Path
import tempfile
import unittest
from xml.etree import ElementTree


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "native_android_build", ROOT / "tools/native-android-build/build.py"
)
BUILD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUILD)


class VersionTest(unittest.TestCase):
    def test_only_a_clean_tagged_checkout_is_a_release(self):
        name = BUILD.version_name
        self.assertEqual("0.1.0", name("0.1.0", ["ios-1", "v0.1.0"], "abcd1234", False))
        self.assertEqual("0.1.0+abcd1234", name("0.1.0", [], "abcd1234", False))
        self.assertEqual("0.1.0+abcd1234", name("0.1.0", ["v0.1.1"], "abcd1234", False))
        self.assertEqual("0.1.0+abcd1234-edited", name("0.1.0", ["v0.1.0"], "abcd1234", True))

    def test_codes_grow_with_time_and_pass_those_of_the_first_builds(self):
        december = 1798304400
        self.assertGreater(int(BUILD.version_code(december)), 4000)
        self.assertGreater(int(BUILD.version_code(december + 60)), int(BUILD.version_code(december)))
        self.assertLess(int(BUILD.version_code(december + 100 * 365 * 86400)), 2100000000)


class SourceIdentityTest(unittest.TestCase):
    def test_hashes_all_first_party_crates_deterministically(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for relative in (
                "Cargo.toml",
                "Cargo.lock",
                "crates/messenger-core/src/lib.rs",
                "crates/messenger-protocol/src/lib.rs",
                "crates/messenger-android/src/lib.rs",
                "crates/messenger-e2ee/src/lib.rs",
                "crates/messenger-signal/src/lib.rs",
                "crates/messenger-history/src/lib.rs",
                "apps/android-native/src/MainActivity.java",
                "tools/native-android-build/build.py",
            ):
                path = root / relative
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(relative, encoding="utf-8")
            BUILD.ROOT = root

            records, initial = BUILD.source_identity()
            self.assertIn("crates/messenger-protocol/src/lib.rs", records)
            self.assertIn("crates/messenger-e2ee/src/lib.rs", records)
            self.assertIn("crates/messenger-signal/src/lib.rs", records)
            self.assertIn("crates/messenger-history/src/lib.rs", records)
            self.assertEqual((records, initial), BUILD.source_identity())

            protocol = root / "crates/messenger-protocol/src/lib.rs"
            protocol.write_text("changed protocol", encoding="utf-8")
            updated_records, updated = BUILD.source_identity()
            self.assertNotEqual(initial, updated)
            self.assertNotEqual(
                records["crates/messenger-protocol/src/lib.rs"],
                updated_records["crates/messenger-protocol/src/lib.rs"],
            )


class WaysIntoChatsTest(unittest.TestCase):
    """Every activity either passes app lock or can never show a chat. A source check, not a device one."""

    # Sign-in, the offline demo, a call handoff that draws nothing, and the call screen, which rings over
    # the lock screen: it shows who the call is with and nothing they wrote.
    NO_CHATS = {".MainActivity", ".WebSessionLoginActivity", ".CallOpenActivity", ".CallActivity"}
    GATED = {".WebSessionStatusActivity", ".ShareActivity", ".LinkActivity", ".BubbleActivity"}

    def test_every_activity_is_accounted_for(self):
        app = ROOT / "apps/android-native"
        android = "{http://schemas.android.com/apk/res/android}"
        manifest = ElementTree.parse(app / "AndroidManifest.xml").getroot()
        activities = {activity.get(android + "name") for activity in manifest.iter("activity")}
        self.assertEqual(activities, self.NO_CHATS | self.GATED)
        for name in self.GATED:
            source = (app / f"src/org/messengpui/nativeapp/{name[1:]}.java").read_text(encoding="utf-8")
            for wiring in ("new LockGate(", "gate.start()", "gate.resume()", "gate.stop()", "gate.destroy()",
                           "gate.errand()", "gate.result(", "gate.locked()"):
                self.assertIn(wiring, source, f"{name} lacks {wiring}")

    def test_the_gallery_is_only_read_and_only_these_permissions_are_added(self):
        android = "{http://schemas.android.com/apk/res/android}"
        manifest = ElementTree.parse(ROOT / "apps/android-native/AndroidManifest.xml").getroot()
        media = {one.get(android + "name").rsplit(".", 1)[1]: one.get(android + "maxSdkVersion")
                 for one in manifest.iter("uses-permission")
                 if any(word in one.get(android + "name") for word in ("STORAGE", "MEDIA_"))}
        self.assertEqual(media, {"READ_EXTERNAL_STORAGE": "32", "READ_MEDIA_IMAGES": None,
                                 "READ_MEDIA_VIDEO": None, "READ_MEDIA_VISUAL_USER_SELECTED": None})

    def test_every_window_over_a_chat_is_kept_out_of_screenshots(self):
        # These windows hold nothing of a chat: icons, emoji, and a question with fixed words.
        plain = {"MainActivity", "AttachSheet", "EmojiPicker", "LogOutQuestion", "ChatQuestion"}
        choosers = {"SettingsScreen"}  # its own window is guarded; its three choosers list fixed words
        for file in sorted((ROOT / "apps/android-native/src/org/messengpui/nativeapp").glob("*.java")):
            source, name = file.read_text(encoding="utf-8"), file.stem
            if name in plain:
                continue
            if name not in choosers:
                self.assertNotIn("new AlertDialog.Builder(", source, f"{name}: use ChatQuestion")
            if "new Dialog(" in source:
                self.assertTrue("FullScreen.apply(" in source or "LockGate.guard(" in source or name == "FullScreen",
                                f"{name}: a window without LockGate.guard")

    def test_logging_out_drops_the_earlier_texts(self):
        # Log out keeps the saved messages, so what their text was before an edit has to be erased by name.
        source = (ROOT / "apps/android-native/src/org/messengpui/nativeapp/WebSessionStatusActivity.java").read_text(
            encoding="utf-8")
        self.assertIn("NativeInbox.forgetEarlier(dir, owner)", source)

    def test_the_bubble_is_private_and_trusts_no_extra(self):
        app = ROOT / "apps/android-native"
        android = "{http://schemas.android.com/apk/res/android}"
        manifest = ElementTree.parse(app / "AndroidManifest.xml").getroot()
        (bubble,) = (one for one in manifest.iter("activity") if one.get(android + "name") == ".BubbleActivity")
        self.assertEqual(bubble.get(android + "exported"), "false")
        self.assertEqual(list(bubble), [], "no intent filter")
        for name, value in (("allowEmbedded", "true"), ("resizeableActivity", "true"),
                            ("documentLaunchMode", "always")):
            self.assertEqual(bubble.get(android + name), value, name)
        source = (app / "src/org/messengpui/nativeapp/BubbleActivity.java").read_text(encoding="utf-8")
        self.assertNotIn("Extra(", source)
        self.assertNotIn("getExtras(", source)
        self.assertNotIn("MessageNotifier", source, "cancelling its own notification would close the bubble")


if __name__ == "__main__":
    unittest.main()
