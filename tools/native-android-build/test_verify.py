import struct
import unittest

from verify import load_alignments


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


if __name__ == "__main__":
    unittest.main()
