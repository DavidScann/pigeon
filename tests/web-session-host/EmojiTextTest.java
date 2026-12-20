package org.messengpui.nativeapp;

import java.util.HashSet;
import java.util.List;
import java.util.Set;

/** Emoji counting, the big-emoji rule, the recent list and the picker's data. Synthetic text only. */
public final class EmojiTextTest {
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static String cp(int... codePoints) {
        StringBuilder out = new StringBuilder();
        for (int c : codePoints) out.appendCodePoint(c);
        return out.toString();
    }

    public static void main(String[] args) {
        final String thumbs = cp(0x1F44D), heart = cp(0x2764, 0xFE0F), smile = cp(0x1F600);
        final String thumbsDark = cp(0x1F44D, 0x1F3FF), flag = cp(0x1F1FB, 0x1F1F3);
        final String family = cp(0x1F468, 0x200D, 0x1F469, 0x200D, 0x1F467, 0x200D, 0x1F466);
        final String woman = cp(0x1F469, 0x1F3FD, 0x200D, 0x1F4BB), keycap = cp('7', 0xFE0F, 0x20E3);
        final String rainbow = cp(0x1F3F3, 0xFE0F, 0x200D, 0x1F308), scotland = cp(0x1F3F4, 0xE0067, 0xE0062, 0xE0073, 0xE0063, 0xE0074, 0xE007F);

        // One cluster each, whatever its length in chars.
        for (String one : new String[] { thumbs, heart, smile, thumbsDark, flag, family, woman, keycap, rainbow, scotland }) {
            check(EmojiText.count(one) == 1, "one emoji: " + one.length() + " chars");
            check(EmojiText.isBig(one), "a single emoji is big");
        }
        check(EmojiText.count(thumbs + thumbs + thumbs) == 3 && EmojiText.isBig(thumbs + thumbs + thumbs), "three is still big");
        check(EmojiText.count(thumbs + " " + heart + " " + flag) == 3 && EmojiText.isBig(" " + thumbs + " " + heart + " " + flag + " \n"), "spaces between and around do not count");
        check(EmojiText.count(family + thumbsDark + flag + woman) == 4 && !EmojiText.isBig(family + thumbsDark + flag + woman), "four is not big");
        check(EmojiText.count(flag + flag) == 2, "two flags are two, not one run of four indicators");
        check(EmojiText.count(cp(0x1F1FB, 0x1F1F3, 0x1F1FA)) == -1, "an odd indicator is not an emoji");

        // Anything that is not an emoji or a space disqualifies the text.
        for (String no : new String[] { "", "   ", "hi", "1", "7", "#", "a" + thumbs, thumbs + "a", thumbs + "!", "\u00A9", "\u2122",
                cp(0x200D), thumbs + cp(0x200D), cp(0x1F3FF), "x" }) {
            check(!EmojiText.isBig(no), "not big: " + no.length() + " chars");
        }
        check(EmojiText.count(null) == -1 && !EmojiText.isBig(null), "null is not text");
        check(EmojiText.count("\u00A9\uFE0F") == 1 && EmojiText.count("\u2122\uFE0F") == 1, "a text symbol counts with the picture selector");
        check(EmojiText.count(keycap + keycap) == 2 && EmojiText.count("7\uFE0F") == -1, "a keycap needs its closing mark");

        // The recent list: newest first, no repeats, at most 32, bad input ignored.
        String stored = "";
        for (int i = 0; i < 40; i++) stored = EmojiText.pushRecent(stored, cp(0x1F600 + i));
        List<String> recent = EmojiText.recents(stored);
        check(recent.size() == EmojiText.RECENT_MAX && recent.get(0).equals(cp(0x1F600 + 39)) && recent.get(31).equals(cp(0x1F600 + 8)), "capped at 32, newest first");
        stored = EmojiText.pushRecent(stored, cp(0x1F600 + 20));
        recent = EmojiText.recents(stored);
        check(recent.size() == 32 && recent.get(0).equals(cp(0x1F600 + 20)) && recent.indexOf(cp(0x1F600 + 20)) == recent.lastIndexOf(cp(0x1F600 + 20)), "a repeat moves to the front");
        check(EmojiText.pushRecent(stored, "hi").equals(stored) && EmojiText.pushRecent(stored, null).equals(stored)
                && EmojiText.pushRecent(stored, thumbs + thumbs).equals(stored) && EmojiText.pushRecent(stored, "").equals(stored), "a non-emoji changes nothing");
        check(EmojiText.recents(null).isEmpty() && EmojiText.recents("x  y").isEmpty(), "junk in storage is dropped");
        check(EmojiText.pushRecent("", family).equals(family) && EmojiText.recents(family + " " + flag).size() == 2, "sequences are kept whole");

        // The catalog: at least 600, every entry exactly one emoji, no repeats, nine categories.
        check(EmojiCatalog.NAMES.length == 9 && EmojiCatalog.ICONS.length == 9, "nine categories");
        check(EmojiCatalog.total() >= 600, "at least 600 emoji, got " + EmojiCatalog.total());
        Set<String> seen = new HashSet<>();
        for (int c = 0; c < EmojiCatalog.NAMES.length; c++) {
            String[] list = EmojiCatalog.category(c);
            check(list.length >= 40, EmojiCatalog.NAMES[c] + " is not empty");
            check(EmojiText.count(EmojiCatalog.ICONS[c]) == 1, "tab icon is one emoji");
            for (String e : list) {
                if (EmojiText.count(e) != 1) throw new AssertionError("catalog entry is not one emoji: " + EmojiCatalog.NAMES[c] + " " + e.codePointAt(0));
                check(seen.add(e), "no repeats");
            }
        }
        System.out.println("EmojiTextTest ok (" + checks + " checks)");
    }
}
