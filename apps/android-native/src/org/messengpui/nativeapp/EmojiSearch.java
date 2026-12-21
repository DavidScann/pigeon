package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;

/** A small, lazy index over the local picker. Keep searches out of storage and the network. */
final class EmojiSearch {
    private static final String[] TONE_BASES = {
        "👋🖐✋🖖👌🤌🤏✌🤞🫰🤟🤘🤙👈👉👆🖕👇☝🫵👍👎✊👊🤛🤜👏🙌🫶👐🤲🙏✍💅🤳💪🦵🦶👂👃",
        "👶🧒👦👧🧑👱👨🧔👩🧓👴👵🙍🙎🙅🙆💁🙋🧏🙇🤦🤷👮🕵💂👷🤴👸👳👲🧕🤵👰🤰👼🎅🤶🦸🦹",
        "🧙🧚🧛🧜🧝💆💇🚶🧍🏃💃🕺🧖🛀🛌🏇🏂🏌🏄🚣🏊⛹🏋🚴🚵🤸🤽🤾🤹🧘🧗🫱🫲🫳🫴"
    };
    static final String[] TONES = {"Default", "Light", "Medium-light", "Medium", "Medium-dark", "Dark"};

    private static final class Entry {
        final String emoji, text;
        Entry(String emoji, String category) {
            this.emoji = emoji;
            StringBuilder terms = new StringBuilder(category).append(' ').append(alias(emoji));
            int first = emoji.codePointAt(0);
            if (EmojiText.isRegional(first) && emoji.codePointCount(0,emoji.length()) == 2) {
                int second = emoji.codePointAt(Character.charCount(first));
                String country = "" + (char)('A' + first-0x1f1e6) + (char)('A' + second-0x1f1e6);
                terms.append(' ').append(country).append(' ').append(new Locale("", country).getDisplayCountry(Locale.ENGLISH));
            } else {
                for (int i=0; i<emoji.length();) {
                    int cp = emoji.codePointAt(i);
                    i += Character.charCount(cp);
                    if (cp==0xfe0f || cp==0x200d) continue;
                    String name = Character.getName(cp);
                    if (name!=null) terms.append(' ').append(name);
                }
            }
            text = terms.toString().toLowerCase(Locale.ROOT).replace('-', ' ');
        }
    }

    private static final class Catalog {
        static final List<Entry> ENTRIES = build();
        private static List<Entry> build() {
            List<Entry> entries = new ArrayList<>(EmojiCatalog.total());
            for (int i=0; i<EmojiCatalog.NAMES.length; ++i) {
                for (String value : EmojiCatalog.category(i)) entries.add(new Entry(value,EmojiCatalog.NAMES[i]));
            }
            return entries;
        }
    }

    private EmojiSearch() {}

    /** Build on first nonblank search on a worker. A glyph pasted from the keyboard can match too. */
    static String[] matches(String query) {
        if (query == null || query.length()>64) return new String[0];
        String raw = query.trim();
        if (raw.isEmpty()) return new String[0];
        if (hasVariants(raw)) {
            String[] choices = variants(raw);
            for (Entry item : Catalog.ENTRIES) {
                if (item.emoji.equals(choices[0]) || item.emoji.equals(raw)) return new String[]{raw};
            }
        }
        String normalized = raw.toLowerCase(Locale.ROOT).replace('-', ' ').trim();
        if (normalized.isEmpty()) return new String[0];
        String[] words = normalized.split("\\s+");
        List<String> result = new ArrayList<>();
        for (Entry item : Catalog.ENTRIES) {
            if (item.emoji.equals(raw)) return new String[]{raw};
            boolean found = true;
            for (String word : words) if (!item.text.contains(word)) { found = false; break; }
            if (found) result.add(item.emoji);
        }
        return result.toArray(new String[0]);
    }

    static boolean hasVariants(String emoji) {
        return toneSuffix(emoji) >= 0;
    }

    private static int toneSuffix(String emoji) {
        if (emoji == null || emoji.isEmpty() || EmojiText.cluster(emoji,0) != emoji.length()) return -1;
        int base = emoji.codePointAt(0);
        boolean supported = false;
        for (String choices : TONE_BASES) if (choices.indexOf(base)>=0) { supported=true; break; }
        if (!supported) return -1;
        int offset = Character.charCount(base);
        if (offset<emoji.length() && emoji.codePointAt(offset)==0xfe0f) offset++;
        if (offset<emoji.length() && EmojiText.isSkinTone(emoji.codePointAt(offset))) offset+=2;
        // Only single-person sequences with known modifier placement.
        if (offset == emoji.length()) return offset;
        String suffix = emoji.substring(offset);
        return suffix.equals("\u200d💻") || suffix.equals("\u200d♀️") || suffix.equals("\u200d♂️") ? offset : -1;
    }

    static String[] variants(String emoji) {
        int offset = toneSuffix(emoji);
        if (offset < 0) return null;
        int base = emoji.codePointAt(0);
        String suffix = emoji.substring(offset);
        String stem = new String(Character.toChars(base));
        String[] values = new String[TONES.length];
        values[0] = stem + ("🖐✌☝✍🕵🏌⛹🏋".indexOf(base)>=0 ? "\ufe0f" : "") + suffix;
        for (int i=1; i<values.length; ++i) values[i] = stem + new String(Character.toChars(0x1f3fa+i)) + suffix;
        return values;
    }

    private static String alias(String emoji) {
        switch (emoji) {
            case "❤️": return "red love heart";
            case "💔": return "sad heartbreak";
            case "😍": case "🥰": return "love hearts";
            case "😀": case "😃": case "😄": case "😊": case "🙂": return "happy smile";
            case "😂": case "🤣": return "laugh lol funny tears";
            case "😢": case "😭": return "sad cry tears";
            case "🥹": case "🥺": return "please puppy eyes";
            case "😘": return "love kiss";
            case "😮": case "😲": return "wow surprised";
            case "👍": return "like yes good thumbs up";
            case "👎": return "dislike no bad thumbs down";
            case "🙏": return "please thanks thank you pray";
            case "👋": return "hello hi bye wave";
            case "👏": return "congratulations clap";
            case "🎉": case "🥳": return "party celebration birthday";
            case "🎂": return "birthday cake";
            case "💯": return "hundred 100";
            case "👩‍💻": case "👨‍💻": return "developer coder computer programmer tech";
            case "🇬🇧": return "uk britain";
            case "🇺🇸": return "usa america";
            case "🚲": return "bike cycling";
            case "🍟": return "fries chips";
            case "🍔": return "burger";
            case "🐶": return "puppy dog";
            case "🐱": return "kitty kitten cat";
            case "💩": return "poop";
            case "🔥": return "hot";
            default: return "";
        }
    }
}
