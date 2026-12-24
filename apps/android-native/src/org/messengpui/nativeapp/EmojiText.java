package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/**
 * Pure emoji text logic with no Android types, so a host test can drive it: how many emoji a message is
 * made of (grapheme-aware), whether it is a "big emoji" message, and the recent-emoji list.
 *
 * <p>The grapheme rules are an implementation choice, a compact subset of Unicode's emoji sequences:
 * a pictographic base, then any of VS16, a skin tone, a keycap mark or tag characters, joined to further
 * bases by ZWJ; a flag is two regional indicators; a keycap is a digit, {@code #} or {@code *} with VS16 and
 * U+20E3. Anything else, including letters, digits and a bare symbol such as a copyright sign, makes the
 * text "not emoji only". Whether Messenger itself enlarges the same set is not established.
 */
final class EmojiText {
    /** A message of at most this many emoji, and nothing else, is shown large. */
    static final int BIG_MAX = 3;
    /** Most recent emoji kept for one account. */
    static final int RECENT_MAX = 32;
    /** Text size multiplier for a big-emoji message. */
    static final float BIG_SCALE = 2.5f;

    /**
     * Text size multiplier of a big-emoji message whose sender held the quick reaction to send it larger,
     * {@code heldSize} 1 to {@link HoldToSize#LARGEST}: the usual one times the held look's
     * ({@link HoldToSize#scale}), so a size reads the same on the button and in the chat. Anything else
     * is the usual one.
     */
    static float bigScale(int heldSize) {
        return heldSize >= 1 && heldSize <= HoldToSize.LARGEST ? BIG_SCALE * HoldToSize.scale(heldSize) : BIG_SCALE;
    }

    private static final int ZWJ = 0x200D, VS16 = 0xFE0F, KEYCAP = 0x20E3;

    private EmojiText() { }

    /** Require a single complete symbol, with no adjacent text or spaces.
     * The value is both the empty composer label and an explicit tap's payload. */
    static boolean shortcut(String value) {
        return value != null && !value.isEmpty() && value.length()<=64 && cluster(value,0)==value.length()
                && value.getBytes(java.nio.charset.StandardCharsets.UTF_8).length<=64;
    }

    /** Whether {@code text} is one to three emoji and nothing else (spaces between them are allowed). */
    static boolean isBig(String text) {
        int count = count(text);
        return count >= 1 && count <= BIG_MAX;
    }

    /** The number of emoji in {@code text}, or -1 when anything in it is not an emoji or a space. */
    static int count(String text) {
        if (text == null) return -1;
        int count = 0;
        int i = 0;
        final int n = text.length();
        while (i < n) {
            int cp = text.codePointAt(i);
            if (Character.isWhitespace(cp) || Character.isSpaceChar(cp)) { i += Character.charCount(cp); continue; }
            int end = cluster(text, i);
            if (end < 0) return -1;
            count++;
            i = end;
        }
        return count;
    }

    /** The end of the emoji that starts at {@code from}, or -1 when none starts there. */
    static int cluster(String s, int from) {
        final int n = s.length();
        int cp = s.codePointAt(from);
        int i = from + Character.charCount(cp);
        if (isRegional(cp)) {
            if (i < n && isRegional(s.codePointAt(i))) return i + Character.charCount(s.codePointAt(i));
            return -1;
        }
        if (isKeycapBase(cp)) {
            if (i < n && s.codePointAt(i) == VS16) i++;
            return i < n && s.codePointAt(i) == KEYCAP ? i + 1 : -1;
        }
        while (true) {
            boolean always = isPictographic(cp);
            if (!always && !isNeedsVs16(cp)) return -1;
            // A symbol that is text by default counts only when VS16 asks for the picture.
            if (!always && !(i < n && s.codePointAt(i) == VS16)) return -1;
            while (i < n) {
                int next = s.codePointAt(i);
                if (next == VS16 || next == KEYCAP || isSkinTone(next) || isTag(next)) i += Character.charCount(next);
                else break;
            }
            if (i < n && s.codePointAt(i) == ZWJ) {
                int after = i + 1;
                if (after < n) {
                    int joined = s.codePointAt(after);
                    if (isPictographic(joined) || isNeedsVs16(joined)) {
                        cp = joined;
                        i = after + Character.charCount(joined);
                        continue;
                    }
                }
                return -1;
            }
            return i;
        }
    }

    static boolean isRegional(int cp) { return cp >= 0x1F1E6 && cp <= 0x1F1FF; }

    static boolean isSkinTone(int cp) { return cp >= 0x1F3FB && cp <= 0x1F3FF; }

    static boolean isTag(int cp) { return cp >= 0xE0020 && cp <= 0xE007F; }

    private static boolean isKeycapBase(int cp) { return cp == '#' || cp == '*' || cp >= '0' && cp <= '9'; }

    /** Characters whose default presentation is the picture. */
    static boolean isPictographic(int cp) {
        if (isSkinTone(cp)) return false;
        return cp >= 0x1F300 && cp <= 0x1FAFF && !isRegional(cp)
                || cp >= 0x1F000 && cp <= 0x1F2FF && !isRegional(cp)
                || cp >= 0x2600 && cp <= 0x27BF
                || cp >= 0x2300 && cp <= 0x23FF
                || cp >= 0x2B00 && cp <= 0x2BFF
                || cp == 0x25FD || cp == 0x25FE || cp == 0x2934 || cp == 0x2935 || cp == 0x3030 || cp == 0x303D || cp == 0x3297 || cp == 0x3299;
    }

    /** Characters that are text unless followed by VS16. */
    static boolean isNeedsVs16(int cp) {
        return cp == 0xA9 || cp == 0xAE || cp == 0x203C || cp == 0x2049 || cp == 0x2122 || cp == 0x2139
                || cp >= 0x2194 && cp <= 0x21AA || cp == 0x24C2 || cp == 0x25AA || cp == 0x25AB
                || cp == 0x25B6 || cp == 0x25C0 || cp == 0x25FB || cp == 0x25FC;
    }

    // --- recents -----------------------------------------------------------------------------

    /** The recent list stored as one string (emoji separated by a single space), newest first. */
    static List<String> recents(String stored) {
        List<String> out = new ArrayList<>();
        if (stored == null) return out;
        for (String part : stored.split(" ")) {
            if (!part.isEmpty() && count(part) == 1 && !out.contains(part)) out.add(part);
            if (out.size() == RECENT_MAX) break;
        }
        return out;
    }

    /** {@code emoji} moved to the front of the stored list, the list cut at {@link #RECENT_MAX}. A non-emoji changes nothing. */
    static String pushRecent(String stored, String emoji) {
        List<String> list = recents(stored);
        if (emoji == null || count(emoji) != 1 || emoji.indexOf(' ') >= 0) return join(list);
        list.remove(emoji);
        list.add(0, emoji);
        while (list.size() > RECENT_MAX) list.remove(list.size() - 1);
        return join(list);
    }

    private static String join(List<String> list) {
        StringBuilder out = new StringBuilder();
        for (String emoji : list) {
            if (out.length() > 0) out.append(' ');
            out.append(emoji);
        }
        return out.toString();
    }
}
