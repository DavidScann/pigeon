package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.HashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/** A small, lazy index over the local picker, and the skin tones an emoji takes. Keep searches out of storage and the network. */
final class EmojiSearch {
    static final String[] TONES = {"Default", "Light", "Medium-light", "Medium", "Medium-dark", "Dark"};
    private static final char VS16 = '\ufe0f';

    private static final class Entry {
        final String emoji;
        /** The words of its name and of what else finds it, each with a space before it and the last one after. */
        final String name, more;

        Entry(String entry, String category) {
            emoji = EmojiCatalog.emoji(entry);
            name = plain(EmojiCatalog.name(entry));
            more = plain(EmojiCatalog.words(entry) + " " + alias(emoji) + " " + category);
        }
    }

    private static final class Catalog {
        static final List<Entry> ENTRIES = build();
        private static List<Entry> build() {
            List<Entry> entries = new ArrayList<>(2000);
            for (int i = 0; i < EmojiCatalog.NAMES.length; ++i)
                for (String entry : EmojiCatalog.entries(i)) entries.add(new Entry(entry, EmojiCatalog.NAMES[i]));
            return entries;
        }
    }

    /** The emoji that take a tone: without any tone or selector after the first character, to the listed form. */
    private static final class Toned {
        static final Map<String, String> LISTED = build();
        private static Map<String, String> build() {
            Map<String, String> listed = new HashMap<>();
            for (int i = 0; i < EmojiCatalog.NAMES.length; ++i)
                for (String entry : EmojiCatalog.entries(i))
                    if (EmojiCatalog.toned(entry)) listed.put(bare(EmojiCatalog.emoji(entry)), EmojiCatalog.emoji(entry));
            return listed;
        }
    }

    private EmojiSearch() {}

    /** Lower case, with one space around every word. */
    private static String plain(String text) {
        StringBuilder out = new StringBuilder(" ");
        for (String word : text.toLowerCase(Locale.ROOT).split("[^\\p{L}\\p{N}#*]+"))
            if (!word.isEmpty()) out.append(word).append(' ');
        return out.toString();
    }

    /**
     * The emoji that every word of {@code query} finds by the start of one of theirs. Those found by their name
     * come first, whole words before beginnings. Build on first nonblank search on a worker. A glyph pasted from
     * the keyboard can match too.
     */
    static String[] matches(String query) {
        if (query == null || query.length() > 64) return new String[0];
        String raw = query.trim();
        if (raw.isEmpty()) return new String[0];
        if (hasVariants(raw)) return new String[]{raw};
        for (Entry item : Catalog.ENTRIES) if (item.emoji.equals(raw)) return new String[]{raw};
        String asked = plain(raw);
        if (asked.trim().isEmpty()) return new String[0];
        String[] words = asked.trim().split(" ");
        List<List<String>> ranks = new ArrayList<>();
        for (int i = 0; i < 4; i++) ranks.add(new ArrayList<>());
        for (Entry item : Catalog.ENTRIES) {
            int worst = 0;
            for (String word : words) worst = Math.max(worst, rank(item, word));
            if (worst < 4) ranks.get(worst).add(item.emoji);
        }
        List<String> result = new ArrayList<>();
        for (List<String> rank : ranks) result.addAll(rank);
        String meant = meant(asked.trim());
        if (meant != null) {
            result.remove(meant);
            result.add(0, meant);
        }
        return result.toArray(new String[0]);
    }

    /** How well a word finds an entry, 0 the best; 4 when it does not. */
    private static int rank(Entry item, String word) {
        if (item.name.contains(" " + word + " ")) return 0;
        if (item.more.contains(" " + word + " ")) return 1;
        if (item.name.contains(" " + word)) return 2;
        return item.more.contains(" " + word) ? 3 : 4;
    }

    static boolean hasVariants(String emoji) { return listed(emoji) != null; }

    private static String listed(String emoji) { return emoji == null || emoji.isEmpty() ? null : Toned.LISTED.get(bare(emoji)); }

    /** {@code emoji} without the tone and the selector after its first character. */
    private static String bare(String emoji) {
        int from = Character.charCount(emoji.codePointAt(0)), to = from;
        if (to < emoji.length() && emoji.charAt(to) == VS16) to++;
        if (to < emoji.length() && EmojiText.isSkinTone(emoji.codePointAt(to))) to += 2;
        return emoji.substring(0, from) + emoji.substring(to);
    }

    /** The emoji without a tone and in each of the five, or null when it takes none. */
    static String[] variants(String emoji) {
        String listed = listed(emoji);
        if (listed == null) return null;
        String bare = bare(listed);
        int first = Character.charCount(bare.codePointAt(0));
        String[] values = new String[TONES.length];
        values[0] = listed;
        for (int i = 1; i < values.length; ++i)
            values[i] = bare.substring(0, first) + new String(Character.toChars(0x1f3fa + i)) + bare.substring(first);
        return values;
    }

    /** The one emoji that is mostly meant by a much used word, where the list's own order puts others before it. */
    private static String meant(String word) {
        switch (word) {
            case "heart": case "love": return "❤️";
            case "laugh": case "laughing": case "lol": case "haha": return "😂";
            case "cry": case "crying": return "😭";
            case "sad": return "😢";
            case "kiss": return "😘";
            default: return null;
        }
    }

    /** What people type that Unicode's own words lack. */
    private static String alias(String emoji) {
        switch (emoji) {
            case "👩‍💻": case "👨‍💻": case "🧑‍💻": return "tech";
            case "🇬🇧": return "uk britain england";
            case "🇺🇸": return "usa us america";
            case "🚲": return "cycling";
            case "🙏": return "thank you thanks";
            case "🐶": return "doggo";
            case "💩": return "shit";
            default: return "";
        }
    }
}
