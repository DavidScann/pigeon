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
            check(EmojiText.shortcut(one), "one complete symbol can be a shortcut");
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
        for (String invalid : new String[]{null,"", "\n"+thumbs,thumbs+" ",thumbs+heart, "text","\ud800", "ab",
                "👍\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f\ufe0f"})
            check(!EmojiText.shortcut(invalid),"never use a non-symbol or oversize sequence as a shortcut");
        check(EmojiText.count(null) == -1 && !EmojiText.isBig(null), "null is not text");
        check(EmojiText.count("\u00A9\uFE0F") == 1 && EmojiText.count("\u2122\uFE0F") == 1, "a text symbol counts with the picture selector");
        check(EmojiText.count(keycap + keycap) == 2 && EmojiText.count("7\uFE0F") == -1, "a keycap needs its closing mark");

        // A held quick reaction: the usual big size times the held look's, in order; anything else is the usual one.
        check(EmojiText.bigScale(0) == EmojiText.BIG_SCALE && EmojiText.bigScale(-1) == EmojiText.BIG_SCALE
                && EmojiText.bigScale(4) == EmojiText.BIG_SCALE, "no size is the usual big size");
        float before = EmojiText.BIG_SCALE;
        for (int size = 1; size <= HoldToSize.LARGEST; size++) {
            check(EmojiText.bigScale(size) == EmojiText.BIG_SCALE * HoldToSize.scale(size) && EmojiText.bigScale(size) > before,
                    "held size " + size + " is larger than the one before");
            before = EmojiText.bigScale(size);
        }
        check(EmojiText.bigScale(1) == 3.25f && EmojiText.bigScale(2) == 4.0f && EmojiText.bigScale(3) == 4.75f,
                "3.25, 4 and 4.75 times the text size");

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

        // The catalog: the whole of Unicode, every entry exactly one emoji, no repeats, Messenger's eight sections.
        check(EmojiCatalog.NAMES.length == 8 && EmojiCatalog.ICONS.length == 8, "eight sections");
        check(EmojiCatalog.total() >= 1900, "at least 1900 emoji, got " + EmojiCatalog.total());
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
        for (String[] pair : new String[][]{
                {"THUMBS up","👍"}, {"red heart","❤️"}, {"party", "🎉"}, {"coder", "👩‍💻"},
                {"united states", "🇺🇸"}, {"uk", "🇬🇧"}, {"vietnam","🇻🇳"}, {"😀","😀"}, {"thank you", "🙏"},
                {"bike", "🚲"}, {"laugh", "😂"}, {"smile", "😊"}, {"lol", "😂"}, {"1", "1️⃣"},
                {"red hair", "👩‍🦰"}, {"wales", "🏴󠁧󠁢󠁷󠁬󠁳󠁿"}}) {
            String[] found = EmojiSearch.matches(pair[0]);
            check(java.util.Arrays.asList(found).contains(pair[1]), "offline search " + pair[0]);
            check(new HashSet<>(java.util.Arrays.asList(found)).size()==found.length, "no duplicated results");
        }
        for (String[] pair : new String[][]{{"heart","❤️"},{"Love","❤️"},{"lol","😂"},{"cry","😭"},{"sad","😢"},{"kiss","😘"}}) {
            List<String> found = java.util.Arrays.asList(EmojiSearch.matches(pair[0]));
            check(found.get(0).equals(pair[1]) && found.indexOf(pair[1]) == found.lastIndexOf(pair[1]), "meant first: " + pair[0]);
            check(EmojiSearch.matches(pair[1]).length == 1, "listed: " + pair[1]);
        }
        List<String> cats = java.util.Arrays.asList(EmojiSearch.matches("cat"));
        check(cats.get(0).equals("😺") && cats.contains("🐈") && !cats.contains("🎓"), "words are found by their start: " + cats);
        check(cats.indexOf("🐱") < cats.indexOf("🏰") || !cats.contains("🏰"), "a name before a further word");
        check(java.util.Arrays.equals(EmojiSearch.matches("👍🏿"),new String[]{"👍🏿"}), "pasted tone remains intact");
        for (String no : new String[]{null, " ", " --- ", "no such emoji xxyy", new String(new char[65])})
            check(EmojiSearch.matches(no).length==0,"empty or unmatched search");
        check(EmojiSearch.variants("👩🏽‍💻")[5].equals("👩🏿‍💻") && EmojiSearch.variants("👩🏽‍💻")[0].equals("👩‍💻"),
                "replace a tone on a joined sequence");
        check(EmojiSearch.variants("✌️")[2].equals("✌🏼") && EmojiSearch.variants("✌🏼")[0].equals("✌️"),
                "restore emoji presentation selector for the default");
        for (String no : new String[]{null, "", "👨‍👩‍👧", "🧑‍🤝‍🧑", "👩‍❤️‍👨", "🤝🏻🤝", "👋👋", "💻","🇺🇸","🙂","abc"})
            check(!EmojiSearch.hasVariants(no) && EmojiSearch.variants(no)==null,"no unsupported tone");
        for (String value : seen) {
            String[] variants = EmojiSearch.variants(value);
            if (variants==null) continue;
            check(variants.length==6 && new HashSet<>(java.util.Arrays.asList(variants)).size()==6, "six distinct variants");
            for (String variant : variants) {
                check(EmojiText.count(variant)==1 && EmojiText.pushRecent("",variant).equals(variant), "one complete recent tone");
                check(java.util.Arrays.equals(EmojiSearch.variants(variant),variants), "idempotent tone selection");
            }
        }
        System.out.println("EmojiTextTest ok (" + checks + " checks)");
    }
}
