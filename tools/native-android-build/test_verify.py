import struct
import unittest
from pathlib import Path

from check_api import newer
from verify import exported_components, load_alignments, RECORDER_HEADING, refuse_other_keys, refuse_recorder, RELEASE_CERTS


class NativeSegments(unittest.TestCase):
    @staticmethod
    def library(machine=183, alignment=16384, offset=0):
        data = bytearray(120)
        data[:6] = b"\x7fELF\x02\x01"
        struct.pack_into("<HH", data, 16, 3, machine)
        struct.pack_into("<Q", data, 32, 64)
        struct.pack_into("<HH", data, 54, 56, 1)
        struct.pack_into("<IIQQQQQQ", data, 64, 1, 5, offset, 0, 0, 64, 128, alignment)
        return data

    def test_only_aligned_segments_of_the_requested_machine(self):
        self.assertEqual(load_alignments(self.library(), "arm64-v8a"), [16384])
        self.assertEqual(load_alignments(self.library(62, 65536), "x86_64"), [65536])
        for data in [self.library(62), self.library(alignment=4096), self.library(alignment=17000),
                     self.library(offset=2), self.library(offset=16384), self.library()[:-1]]:
            with self.assertRaises(ValueError):
                load_alignments(data, "arm64-v8a")

    @staticmethod
    def narrow(machine=40, alignment=16384, offset=0):
        data = bytearray(84)
        data[:6] = b"\x7fELF\x01\x01"
        struct.pack_into("<HH", data, 16, 3, machine)
        struct.pack_into("<I", data, 28, 52)
        struct.pack_into("<HH", data, 42, 32, 1)
        struct.pack_into("<IIIIIIII", data, 52, 1, offset, 0, 0, 64, 128, 5, alignment)
        return data

    def test_a_32_bit_library_only_where_one_belongs(self):
        self.assertEqual(load_alignments(self.narrow(), "armeabi-v7a"), [16384])
        for data in [self.library(), self.library(40), self.narrow(3), self.narrow(alignment=4096),
                     self.narrow(offset=2), self.narrow()[:-1]]:
            with self.assertRaises(ValueError):
                load_alignments(data, "armeabi-v7a")
        with self.assertRaises(ValueError):
            load_alignments(self.narrow(183), "arm64-v8a")


class ReleaseKeys(unittest.TestCase):
    def test_a_release_has_the_release_keys_and_other_builds_any(self):
        refuse_other_keys("0.1.0", dict(RELEASE_CERTS))
        refuse_other_keys("0.1.0+abcd1234", {"26": "a" * 64, "28": "a" * 64})
        for certs in [{"26": "a" * 64, "28": "a" * 64}, {**RELEASE_CERTS, "26": RELEASE_CERTS["28"]}]:
            with self.assertRaises(ValueError):
                refuse_other_keys("0.1.0", certs)


class OldestAndroid(unittest.TestCase):
    def test_a_new_call_needs_a_version_check_in_its_method(self):
        known = {"android/view/View": (1, {"setAccessibilityHeading(Z)V": 28, "invalidate()V": 1}, [])}
        call = "       5: invokevirtual #7  // Method setAccessibilityHeading:(Z)V"
        head = ["class org.pigeon.Name extends android.view.View {", "  void show();", "    Code:"]
        self.assertEqual(newer("\n".join([*head, call]), known),
                         [("Name", "show", "android/view/View.setAccessibilityHeading", 28)])
        asked = "       0: getstatic #2  // Field android/os/Build$VERSION.SDK_INT:I"
        self.assertEqual(newer("\n".join([*head, asked, call]), known), [])
        # The check of one method says nothing about the next.
        self.assertEqual(len(newer("\n".join([*head, asked, "  void other();", call]), known)), 1)
        self.assertEqual(newer("\n".join([*head, call.replace("setAccessibilityHeading:(Z)V", "invalidate:()V")]), known), [])


class Manifest(unittest.TestCase):
    def test_only_a_components_own_flags_count(self):
        android = "http://schemas.android.com/apk/res/android:"
        tree = "\n".join([
            "    E: application (line=1)",
            "        E: activity (line=2)",
            f'          A: {android}name(0x01010003)=".Open" (Raw: ".Open")',
            f"          A: {android}exported(0x01010010)=true",
            "            E: intent-filter (line=3)",
            "                E: action (line=4)",
            f'                  A: {android}name(0x01010003)="x.VIEW" (Raw: "x.VIEW")',
            "        E: receiver (line=5)",
            f'          A: {android}name(0x01010003)=".Private" (Raw: ".Private")',
            f"          A: {android}exported(0x01010010)=false",
            "        E: provider (line=6)",
            f"          A: {android}exported(0x01010010)=true",
            f'          A: {android}name(0x01010003)=".Shared" (Raw: ".Shared")',
        ])
        # Whichever of the two attributes is listed first.
        self.assertEqual(exported_components(tree), {".Open", ".Shared"})


class Recorder(unittest.TestCase):
    def test_a_recorder_build_is_refused(self):
        refuse_recorder({}, b"\x7fELF an ordinary library")
        for metadata, library in [({"shape_recorder": True}, b""), ({"shape_recorder": False}, b""),
                                  ({}, b"...messengpui shape table v1...")]:
            with self.assertRaises(ValueError):
                refuse_recorder(metadata, library)

    def test_the_heading_is_the_one_the_library_writes(self):
        source = Path(__file__).resolve().parents[2] / "crates/messenger-protocol/src/lightspeed/shape.rs"
        self.assertIn(f'const HEADING: &str = "{RECORDER_HEADING.decode()}";', source.read_text())


if __name__ == "__main__":
    unittest.main()
