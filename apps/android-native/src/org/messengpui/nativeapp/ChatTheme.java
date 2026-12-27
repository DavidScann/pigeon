package org.messengpui.nativeapp;

import java.util.LinkedHashMap;
import java.util.Map;

/** One theme of the server's list. What its line means and which colors it gives is Rust's ({@link NativeLook}). */
final class ChatTheme {
    final long id;
    final String label;
    /** As the native side keeps it. */
    final String line;
    /** From a list kept before the parts were: worn as it is until the list is read again. */
    final boolean partial;
    private final int light, dark;

    /** Called from Rust. */
    ChatTheme(long id, String label, String line, int light, int dark, boolean partial) {
        this.id = id;
        this.label = label;
        this.line = line;
        this.light = light;
        this.dark = dark;
        this.partial = partial;
    }

    /** Its one plain color, for a dot beside its name. */
    int color(boolean night) { return night ? dark : light; }

    /** The themes of those lines, in order. A line that does not read is left out. */
    static Map<Long, ChatTheme> parse(String[] lines) {
        Map<Long, ChatTheme> themes = new LinkedHashMap<>();
        if (lines == null) return themes;
        for (String line : lines) {
            ChatTheme theme = line == null ? null : NativeLook.themeNative(line);
            if (theme != null) themes.put(theme.id, theme);
        }
        return themes;
    }
}
