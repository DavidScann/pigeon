package org.messengpui.nativeapp;

/**
 * Named colors for the signed-in screens, in a light and a dark variant. Implementation choice: the
 * values are this app's own, picked so body text clears 4.5:1 (see PaletteTest). The dark ground and
 * fields are Messenger's: black, and the grey of its search box. No Android imports, so host tests can load it.
 */
final class Palette {
    /** {@code Configuration.UI_MODE_NIGHT_MASK} and {@code UI_MODE_NIGHT_YES}, inlined to stay host-testable. */
    private static final int NIGHT_MASK = 0x30, NIGHT_YES = 0x20;
    private static final int WHITE = 0xffffffff, DARK_INK = rgb(17, 17, 17);

    static final Palette LIGHT = new Palette(false,
            WHITE, rgb(242, 243, 245), rgb(17, 17, 17), rgb(71, 74, 79), rgb(86, 89, 94), rgb(90, 94, 101),
            rgb(218, 220, 224), rgb(239, 240, 242), rgb(0, 96, 223), rgb(232, 242, 255), rgb(201, 226, 255),
            rgb(222, 236, 255), rgb(0, 91, 213), rgb(0, 78, 184), rgb(0, 100, 224), rgb(166, 43, 57),
            rgb(86, 89, 94), rgb(228, 230, 234));
    static final Palette DARK = new Palette(true,
            0xff000000, rgb(51, 51, 52), rgb(228, 230, 235), rgb(190, 193, 198), rgb(190, 193, 198),
            rgb(176, 179, 184), rgb(56, 57, 59), rgb(51, 51, 52), rgb(0, 96, 223), rgb(26, 45, 79),
            rgb(31, 64, 115), rgb(31, 64, 115), rgb(110, 168, 255), rgb(138, 180, 255), rgb(79, 148, 255),
            rgb(255, 138, 148), rgb(190, 193, 198), rgb(30, 30, 31));

    final boolean dark;
    /** Screen background. */
    final int background;
    /** Input fields and other recessed surfaces. */
    final int surface;
    /** Primary text. */
    final int ink;
    /** Row previews and quoted text. */
    final int secondary;
    /** Labels and hints. */
    final int muted;
    /** Timestamps and "Edited". */
    final int subtle;
    final int divider;
    final int incoming;
    /** Outgoing bubble fill when neither the device nor the chat chose a color. */
    final int outgoing;
    /** Background of the matched row. */
    final int selection;
    final int selectionBubble;
    /** Highlight behind the reaction currently chosen. */
    final int chip;
    /** Tappable text. */
    final int link;
    /** Emphasised tappable text: unread names, the matched message's sender. */
    final int linkStrong;
    /** Unread marker dot. */
    final int dot;
    /** Drafts and failures. */
    final int danger;
    /** The line under the heading. */
    final int banner;
    /** The quoted message behind a reply, quieter than either bubble. */
    final int quote;

    private Palette(boolean dark, int background, int surface, int ink, int secondary, int muted, int subtle,
            int divider, int incoming, int outgoing, int selection, int selectionBubble, int chip, int link,
            int linkStrong, int dot, int danger, int banner, int quote) {
        this.dark = dark;
        this.background = background;
        this.surface = surface;
        this.ink = ink;
        this.secondary = secondary;
        this.muted = muted;
        this.subtle = subtle;
        this.divider = divider;
        this.incoming = incoming;
        this.outgoing = outgoing;
        this.selection = selection;
        this.selectionBubble = selectionBubble;
        this.chip = chip;
        this.link = link;
        this.linkStrong = linkStrong;
        this.dot = dot;
        this.danger = danger;
        this.banner = banner;
        this.quote = quote;
    }

    /** Picks the variant from {@code Configuration.uiMode}. Anything but "night yes" is light. */
    static Palette forUiMode(int uiMode) {
        return (uiMode & NIGHT_MASK) == NIGHT_YES ? DARK : LIGHT;
    }

    /** {@code to} laid over {@code from} at this strength, 0 to 1. */
    int between(int from, int to, float strength) {
        return mix(from, to, Math.max(0, Math.min(1, strength)));
    }

    /** The background under the scrim of a held message, for what the scrim does not reach. */
    int dimmed() { return mix(background, 0xff000000, 0.6f); }

    /** Text color for a bubble filled with {@code fill}: white or the dark ink, whichever reads better. */
    int inkOn(int fill) {
        return contrast(WHITE, fill) >= contrast(DARK_INK, fill) ? WHITE : DARK_INK;
    }

    /**
     * A chat color used as text on this palette's background. Light colors are darkened (or dark ones
     * lightened on the dark palette) in small steps until they reach 4.5:1; one that already does is returned as is.
     */
    int legible(int color) {
        int target = dark ? WHITE : 0xff000000, shade = color | 0xff000000;
        for (int step = 0; step < 20 && contrast(shade, background) < 4.5; step++) shade = mix(shade, target, 0.1f);
        return shade;
    }

    /** WCAG relative luminance of an opaque sRGB color. */
    static double luminance(int color) {
        return 0.2126 * linear(color >> 16 & 0xff) + 0.7152 * linear(color >> 8 & 0xff) + 0.0722 * linear(color & 0xff);
    }

    /** WCAG contrast ratio, 1 to 21, of two opaque colors in either order. */
    static double contrast(int a, int b) {
        double x = luminance(a), y = luminance(b);
        return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
    }

    private static double linear(int channel) {
        double c = channel / 255.0;
        return c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
    }

    private static int mix(int from, int to, float amount) {
        int out = 0xff000000;
        for (int shift = 16; shift >= 0; shift -= 8) {
            int a = from >> shift & 0xff, b = to >> shift & 0xff;
            out |= Math.round(a + (b - a) * amount) << shift;
        }
        return out;
    }

    private static int rgb(int r, int g, int b) { return 0xff000000 | r << 16 | g << 8 | b; }
}
