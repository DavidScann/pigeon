import importlib.util
from pathlib import Path
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[1]
SPEC = importlib.util.spec_from_file_location(
    "native_android_build", ROOT / "tools/native-android-build/build.py"
)
BUILD = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(BUILD)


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
            self.assertEqual((records, initial), BUILD.source_identity())

            protocol = root / "crates/messenger-protocol/src/lib.rs"
            protocol.write_text("changed protocol", encoding="utf-8")
            updated_records, updated = BUILD.source_identity()
            self.assertNotEqual(initial, updated)
            self.assertNotEqual(
                records["crates/messenger-protocol/src/lib.rs"],
                updated_records["crates/messenger-protocol/src/lib.rs"],
            )


if __name__ == "__main__":
    unittest.main()
