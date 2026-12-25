package org.messengpui.nativeapp;

import android.graphics.Paint;
import java.util.ArrayList;
import java.util.List;

/** Which emoji this phone's font can draw. The catalog is newer than most phones. */
final class EmojiGlyphs {
    private static final Paint FONT = new Paint(Paint.ANTI_ALIAS_FLAG);
    private static final String[][] SECTIONS = new String[EmojiCatalog.NAMES.length][];

    private EmojiGlyphs() {}

    /** Those of {@code emoji} that would not come out as a box, or as several in a row. */
    static synchronized String[] only(String[] emoji) {
        List<String> drawn = new ArrayList<>(emoji.length);
        for (String one : emoji) if (FONT.hasGlyph(one)) drawn.add(one);
        return drawn.toArray(new String[0]);
    }

    static List<String> only(List<String> emoji) { return java.util.Arrays.asList(only(emoji.toArray(new String[0]))); }

    /** The emoji of one section that can be drawn, worked out once. */
    static synchronized String[] section(int index) {
        if (SECTIONS[index] == null) SECTIONS[index] = only(EmojiCatalog.category(index));
        return SECTIONS[index];
    }
}
