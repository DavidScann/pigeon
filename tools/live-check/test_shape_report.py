#!/usr/bin/env python3
"""Everything here is made up."""
import unittest

from shape_report import HEADING, Refused, parse, report


def table(*lines):
    return "\n".join([HEADING, "dropped\t0", *lines]) + "\n"


ROW = "chat\tdeleteThenInsertThread\t160"
ENTRY = f"entry\t{ROW}\tknown\t40"
SECRET = "Zebulon Quackenbush"


class Report(unittest.TestCase):
    def test_a_doubtful_position_gets_a_plain_sentence(self):
        text = report(parse(table(
            ENTRY,
            f"pos\t{ROW}\t14\tabsent\t38",
            f"pos\t{ROW}\t14\tint 0\t2",
            f"pos\t{ROW}\t95\tint below 2^31 with bit 14\t2",
            "entry\tother\tsomethingNew\t1\tunknown\t1",
            "pos\tother\tsomethingNew\t1\t0\tint id\t1",
            "unreadable\tlist\tpayload\tUnsupportedOpcode\t<=1024\t3",
        )))
        self.assertIn("bit 14 was set at position 95 in 2 of 40 rows.", text)
        self.assertIn("at our mute expiry position 14 came absent x38, int 0 x2.", text)
        self.assertIn("the phone app's unread count position 152 came nothing.", text)
        self.assertIn("list: payload UnsupportedOpcode, <=1024 bytes, x3", text)
        self.assertLess(text.index("somethingNew"), text.index("Doubtful"))
        self.assertLess(text.index("Unreadable answers"), text.index("Known procedures"))

    def test_any_cell_outside_the_vocabulary_refuses_the_file(self):
        good = [ENTRY, f"pos\t{ROW}\t14\tabsent\t38", "unreadable\tchat\tenvelope\tInvalidJson\t<=128\t1"]
        parse(table(*good))
        for line in good:
            cells = line.split("\t")
            for at in range(len(cells)):
                for bad in (SECRET, "100000123456789", "1712345678901", "https://a", ""):
                    changed = list(cells)
                    changed[at] = bad
                    lines = [("\t".join(changed) if one == line else one) for one in good]
                    with self.assertRaises(Refused, msg=(at, bad)) as refused:
                        parse(table(*lines))
                    if bad:
                        self.assertNotIn(bad, str(refused.exception))
            for lines in ([*good, line + "\t" + SECRET], [*good, line], [*good, SECRET]):
                with self.assertRaises(Refused):
                    parse(table(*lines))

    def test_counts_positions_and_the_heading_are_bounded(self):
        for text in (
            table(ENTRY, f"pos\t{ROW}\t14\tabsent\t41"),
            table(ENTRY, f"pos\t{ROW}\t160\tabsent\t1"),
            table(f"pos\t{ROW}\t14\tabsent\t1", ENTRY),
            table("entry\tchat\tx100000123456789\t1\tunknown\t1"),
            table("entry\tchat\t1abc\t1\tunknown\t1"),
            table(*(f"entry\tother\tp{i}\t0\tunknown\t1" for i in range(401))),
            table().replace("v1", "v2"),
            table()[:-1],
            SECRET,
        ):
            with self.assertRaises(Refused):
                parse(text)


if __name__ == "__main__":
    unittest.main()
