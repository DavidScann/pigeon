package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.List;

/**
 * Emoji in a message's text: whether it is a "big emoji" message, and the recent-emoji list. What an emoji is
 * and how many a text holds is Rust's to know ({@link NativeWords}).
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

    private EmojiText() { }

    /** Require a single complete symbol, with no adjacent text or spaces.
     * The value is both the empty composer label and an explicit tap's payload. */
    static boolean shortcut(String value) {
        return value != null && NativeWords.singleEmojiNative(value);
    }

    /** Whether {@code text} is one to three emoji and nothing else (spaces between them are allowed), or ":3". */
    static boolean isBig(String text) {
        int count = count(text);
        return count >= 1 && count <= BIG_MAX || DrawnFace.alone(text);
    }

    /** The number of emoji in {@code text}, or -1 when anything in it is not an emoji or a space. */
    static int count(String text) {
        // Most messages start with a letter, which is none.
        if (text == null || !text.isEmpty() && (text.charAt(0) | 32) >= 'a' && (text.charAt(0) | 32) <= 'z') return -1;
        return NativeWords.emojiNative(text);
    }

    static boolean isSkinTone(int cp) { return cp >= 0x1F3FB && cp <= 0x1F3FF; }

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
