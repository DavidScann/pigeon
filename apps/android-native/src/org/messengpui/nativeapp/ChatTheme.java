package org.messengpui.nativeapp;

import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;

/**
 * One theme of the server's list, as the native side writes it: a line of the ID, the name, then six
 * fields for light and six for dark (plain color, our gradient, the received gradient, the background
 * gradient, the background picture's address, the parts). A list kept by an earlier version has no parts. Pure data, so that a host test can load it.
 */
final class ChatTheme {
    static final class Colors {
        final int fallback;
        final int[] own, other, background;
        /** The background picture's address, already checked by the native side, or empty. */
        final String picture;
        /** One color for each of the parts below, with its transparency; 0 where the theme has none. */
        final int[] parts;

        Colors(int fallback, int[] own, int[] other, int[] background, String picture, int[] parts) {
            this.fallback = fallback;
            this.own = own;
            this.other = other;
            this.background = background;
            this.picture = picture;
            this.parts = parts;
        }
    }

    private static final int FIELDS = 14, BEFORE_PARTS = 12, STOPS = 16;
    /** Places in {@link Colors#parts}, in the native side's order. */
    static final int BAR = 0, BAR_TEXT = 1, BAR_LINE = 2, BAR_KEYS = 3, BOX = 4, BOX_KEYS = 5, FIELD = 6,
            OWN_TEXT = 7, OTHER_TEXT = 8, PARTS = 9;

    final long id;
    final String label;
    /** From a list kept before the parts were: worn as it is until the list is read again. */
    final boolean partial;
    private final Colors light, dark;

    ChatTheme(long id, String label, Colors light, Colors dark, boolean partial) {
        this.partial = partial;
        this.id = id;
        this.label = label;
        this.light = light;
        this.dark = dark;
    }

    Colors colors(boolean night) { return night ? dark : light; }

    /** The themes of those lines, in order. A line that does not read is left out. */
    static Map<Long, ChatTheme> parse(String[] lines) {
        Map<Long, ChatTheme> themes = new LinkedHashMap<>();
        if (lines == null) return themes;
        for (String line : lines) {
            ChatTheme theme = read(line);
            if (theme != null) themes.put(theme.id, theme);
        }
        return themes;
    }

    private static ChatTheme read(String line) {
        if (line == null) return null;
        String[] fields = line.split("\t", -1);
        boolean partial = fields.length == BEFORE_PARTS;
        if (!partial && fields.length != FIELDS) return null;
        try {
            long id = Long.parseLong(fields[0]);
            Colors light = colors(fields, 2, partial), dark = colors(fields, partial ? 7 : 8, partial);
            return id > 0 && light != null && dark != null 
                    ? new ChatTheme(id, fields[1], light, dark, partial) : null;
        } catch (NumberFormatException unreadable) { return null; }
    }

    private static Colors colors(String[] fields, int from, boolean partial) {
        int fallback = Integer.parseInt(fields[from]);
        int[] parts = new int[PARTS];
        if (!partial && !fields[from + 5].isEmpty()) {
            String[] each = fields[from + 5].split(",");
            for (int i = 0; i < Math.min(PARTS, each.length); i++) parts[i] = Integer.parseInt(each[i]);
        }
        // Every color of the gradients is opaque, so 0 says there is none.
        return fallback == 0 ? null : new Colors(fallback | 0xff000000, list(fields[from + 1]),
                list(fields[from + 2]), list(fields[from + 3]), fields[from + 4], parts);
    }

    private static int[] list(String field) {
        if (field.isEmpty()) return new int[0];
        List<Integer> read = new ArrayList<>();
        for (String one : field.split(",")) {
            if (read.size() < STOPS) read.add(Integer.parseInt(one) | 0xff000000);
        }
        int[] colors = new int[read.size()];
        for (int i = 0; i < colors.length; i++) colors[i] = read.get(i);
        return colors;
    }
}
