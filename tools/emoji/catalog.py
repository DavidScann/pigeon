#!/usr/bin/env python3
"""Writes EmojiCatalog.java from Unicode's own data.

    python3 tools/emoji/catalog.py emoji-test.txt annotations.json annotationsDerived.json

emoji-test.txt comes from https://www.unicode.org/Public/<version>/emoji/, the two English annotation files
from the cldr-json project (cldr-annotations-full and cldr-annotations-derived-full). The order is that of
emoji-test.txt. Skin tones are not listed: an emoji that takes one is marked with "~".
"""
import json
import re
import sys
from pathlib import Path

OUT = Path(__file__).resolve().parents[2] / "apps/android-native/src/org/messengpui/nativeapp/EmojiCatalog.java"
GROUPS = {  # Unicode's group -> the section it is shown in
    "Smileys & Emotion": 0, "People & Body": 0, "Animals & Nature": 1, "Food & Drink": 2, "Activities": 3,
    "Travel & Places": 4, "Objects": 5, "Symbols": 6, "Flags": 7,
}
NAMES = ["Smileys & people", "Animals & nature", "Food & drink", "Activity", "Travel & places", "Objects",
         "Symbols", "Flags"]
ICONS = ["😀", "🐻", "🍕", "⚽", "🚗", "💡", "❤️", "🏁"]
TONES = [chr(c) for c in range(0x1F3FB, 0x1F400)]
VS16 = "\ufe0f"


def toned(emoji):
    """The emoji with the lightest skin tone after its first character."""
    rest = emoji[1:]
    return emoji[0] + TONES[0] + (rest[1:] if rest.startswith(VS16) else rest)


def words(text):
    return re.findall(r"[^\W_]+(?:['’][^\W_]+)*", text.lower())


def main():
    test, plain, derived = sys.argv[1:4]
    known = {}
    for path, key in ((plain, "annotations"), (derived, "annotationsDerived")):
        known.update(json.loads(Path(path).read_text(encoding="utf-8"))[key]["annotations"])
    group, version, listed, every = None, "", [], set()
    for line in Path(test).read_text(encoding="utf-8").splitlines():
        if line.startswith("# Version:"):
            version = line.split(":")[1].strip()
        if line.startswith("# group:"):
            group = GROUPS.get(line.split(":", 1)[1].strip())
        found = re.match(r"([0-9A-F ]+?)\s*; fully-qualified\s*# \S+ E[\d.]+ (.+)", line)
        if group is None or not found:
            continue
        emoji = "".join(chr(int(code, 16)) for code in found[1].split())
        every.add(emoji)
        if not any(tone in emoji for tone in TONES):
            listed.append((group, emoji, found[2]))
    sections = [[] for _ in NAMES]
    for group, emoji, name in listed:
        entry = known.get(emoji) or known.get(emoji.replace(VS16, "")) or {}
        named = words(name)
        more = []
        for word in words(" ".join(entry.get("default", []))):
            if word not in named and word not in more:
                more.append(word)
        text = name.replace(";", " ") + ("|" + " ".join(more) if more else "")
        sections[group].append(emoji + ("~" if toned(emoji) in every else " ") + text)
    out = [
        "package org.messengpui.nativeapp;", "",
        "/**",
        f" * Every emoji of Unicode {version}, by section and in Unicode's order: pure data, so a host test can check it.",
        " * Made by tools/emoji/catalog.py from Unicode's emoji-test.txt and the English annotations of CLDR; do not edit.",
        " *",
        " * <p>Data copyright © 1991-2025 Unicode, Inc., under the Unicode License v3 (https://www.unicode.org/license.txt).",
        " */",
        "final class EmojiCatalog {",
        "    private EmojiCatalog() { }", "",
        "    /** Section names, in the order they are shown. */",
        "    static final String[] NAMES = {" + ", ".join(f'"{name}"' for name in NAMES) + "};",
        "    /** One emoji per section, same order as {@link #NAMES}. */",
        "    static final String[] ICONS = {" + ", ".join(f'"{icon}"' for icon in ICONS) + "};",
        "    /**",
        "     * The entries of each section, apart by \";\": the emoji, \"~\" when it takes a skin tone, else a space,",
        "     * its name, and after \"|\" further words that find it.",
        "     */",
        "    private static final String[][] LISTS = {",
    ]
    for name, entries in zip(NAMES, sections):
        out.append(f"        {{ // {name}")
        # A constant of a class file holds less than 64 KiB.
        for start in range(0, len(entries), 200):
            part = entries[start:start + 200]
            for at in range(0, len(part), 4):
                lead = "            " if at == 0 else "                + "
                end = "" if at + 4 >= len(part) else ";"
                out.append(lead + '"' + ";".join(part[at:at + 4]) + end + '"')
            out[-1] += ","
        out.append("        },")
    out += [
        "    };", "",
        "    /** The entries of section {@code index}, as {@link #LISTS} writes them. */",
        "    static String[] entries(int index) { return String.join(\";\", LISTS[index]).split(\";\"); }", "",
        "    /** The emoji of an entry. */",
        "    static String emoji(String entry) { return entry.substring(0, end(entry)); }", "",
        "    /** Whether the emoji of an entry takes a skin tone. */",
        "    static boolean toned(String entry) { return entry.charAt(end(entry)) == '~'; }", "",
        "    /** The name of an entry. */",
        "    static String name(String entry) {",
        "        int more = entry.indexOf('|');",
        "        return entry.substring(end(entry) + 1, more < 0 ? entry.length() : more);",
        "    }", "",
        "    /** The further words that find an entry, or none. */",
        "    static String words(String entry) {",
        "        int more = entry.indexOf('|');",
        "        return more < 0 ? \"\" : entry.substring(more + 1);",
        "    }", "",
        "    private static int end(String entry) {",
        "        int end = 0;",
        "        while (entry.charAt(end) != ' ' && entry.charAt(end) != '~') end++;",
        "        return end;",
        "    }", "",
        "    /** The emoji of section {@code index}. */",
        "    static String[] category(int index) {",
        "        String[] all = entries(index);",
        "        for (int i = 0; i < all.length; i++) all[i] = emoji(all[i]);",
        "        return all;",
        "    }", "",
        "    /** How many emoji there are in all sections. */",
        "    static int total() {",
        "        int n = 0;",
        "        for (int i = 0; i < LISTS.length; i++) n += entries(i).length;",
        "        return n;",
        "    }",
        "}", "",
    ]
    OUT.write_text("\n".join(out), encoding="utf-8")
    print(", ".join(f"{name} {len(entries)}" for name, entries in zip(NAMES, sections)))


if __name__ == "__main__":
    main()
