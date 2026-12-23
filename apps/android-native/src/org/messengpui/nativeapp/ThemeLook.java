package org.messengpui.nativeapp;

/**
 * What one theme looks like in the light or the dark palette, with text that stays readable. Pure rules,
 * so that a host test can drive them.
 *
 * <p>Every text on a bubble reaches 4.5:1 at every color its fill passes through. A gradient that no text
 * color reads on all along is darkened or lightened, as a whole and as little as that needs.
 * A background is laid under a veil of the screen's own color, as thick as the screen's quietest text needs
 * over the background's lightest and darkest parts.
 *
 * <p>Implementation choice: the gradient runs from the top of the screen down, the first color on top, and
 * the veil and both rules are this client's own, not a capture of Messenger.
 */
final class ThemeLook {
    private static final int WHITE = 0xffffffff, BLACK = 0xff000000, DARK_INK = 0xff111111;
    static final double READABLE = 4.5;

    /** The colors of one side's bubbles and the text color on them. */
    static final class Fill {
        /** One color, or a gradient's stops. Never changed. */
        final int[] colors;
        final int ink;

        private Fill(int[] colors, int ink) {
            this.colors = colors;
            this.ink = ink;
        }
    }

    /** The theme's plain color: icons, voice messages and anything a gradient is not drawn on. */
    final int accent;
    /** Text on a plain {@link #accent} fill. */
    final int accentInk;
    /** Our bubbles: the theme's gradient, or {@link #accent} where it has none. */
    final Fill own;
    /** The received bubbles, or null for the usual ones. */
    final Fill other;
    /** The background gradient's stops, or empty. */
    final int[] background;
    /** The background picture's address, or empty. */
    final String picture;

    private ThemeLook(int accent, Fill own, Fill other, int[] background, String picture) {
        this.accent = accent;
        this.accentInk = plain(accent).ink;
        this.own = own;
        this.other = other;
        this.background = background;
        this.picture = picture;
    }

    static ThemeLook of(ChatTheme theme, boolean night) {
        ChatTheme.Colors colors = theme.colors(night);
        return new ThemeLook(colors.fallback, colors.own.length == 0 ? plain(colors.fallback) : fill(colors.own),
                colors.other.length == 0 ? null : fill(colors.other), colors.background, colors.picture);
    }

    /**
     * These stops with the text color that reads on all of them. Where none does, the stops go towards
     * black under white text, or towards white under dark text, whichever changes them less.
     */
    static Fill fill(int[] stops) {
        // White or the usual dark ink where either will do; black reads on a few mid colors that neither does.
        for (int ink : new int[]{ WHITE, DARK_INK, BLACK }) {
            if (lowest(ink, stops) >= READABLE) return new Fill(stops.clone(), ink);
        }
        int darker = least(stops, BLACK, WHITE), lighter = least(stops, WHITE, DARK_INK);
        return darker <= lighter ? new Fill(towards(stops, BLACK, darker), WHITE)
                : new Fill(towards(stops, WHITE, lighter), DARK_INK);
    }

    /** One color always has a text color: white or black reads on any at 4.5:1 or more. */
    private static Fill plain(int color) { return fill(new int[]{ color }); }

    /** How far, 1 to 255, these stops must go towards {@code end} before {@code ink} reads on them all along. */
    private static int least(int[] stops, int end, int ink) {
        int fails = 0, reads = 255;
        while (reads - fails > 1) {
            int half = (fails + reads) / 2;
            if (lowest(ink, towards(stops, end, half)) >= READABLE) reads = half;
            else fails = half;
        }
        return reads;
    }

    private static int[] towards(int[] stops, int end, int amount) {
        int[] moved = new int[stops.length];
        for (int i = 0; i < moved.length; i++) moved[i] = over(end, stops[i], amount);
        return moved;
    }

    /**
     * The lowest contrast of {@code ink} along a gradient through these stops. Each segment is walked in
     * steps of at most one level of any channel, and both corners of each step are judged: a screen may
     * round each channel either way, and every color it can show between two steps lies between them.
     */
    static double lowest(int ink, int[] stops) {
        double lowest = Palette.contrast(ink, stops[0]);
        for (int i = 1; i < stops.length; i++) {
            int from = stops[i - 1], to = stops[i], steps = 1;
            for (int shift = 0; shift <= 16; shift += 8) {
                steps = Math.max(steps, Math.abs((from >> shift & 0xff) - (to >> shift & 0xff)));
            }
            int before = from;
            for (int step = 1; step <= steps; step++) {
                int next = mix(from, to, step / (float) steps);
                lowest = Math.min(lowest, Math.min(Palette.contrast(ink, corner(before, next, false)),
                        Palette.contrast(ink, corner(before, next, true))));
                before = next;
            }
        }
        return lowest;
    }

    /** Each channel's lesser value of the two, or each one's greater. */
    private static int corner(int a, int b, boolean greater) {
        int out = BLACK;
        for (int shift = 0; shift <= 16; shift += 8) {
            int one = a >> shift & 0xff, two = b >> shift & 0xff;
            out |= (greater ? Math.max(one, two) : Math.min(one, two)) << shift;
        }
        return out;
    }

    private static int mix(int from, int to, float amount) {
        int out = BLACK;
        for (int shift = 0; shift <= 16; shift += 8) {
            int a = from >> shift & 0xff, b = to >> shift & 0xff;
            out |= Math.round(a + (b - a) * amount) << shift;
        }
        return out;
    }

    /** The colors the screen draws straight onto its ground. */
    static int[] texts(Palette palette) {
        return new int[]{ palette.ink, palette.secondary, palette.muted, palette.subtle, palette.danger,
                palette.linkStrong };
    }

    /**
     * How much of the screen's color to lay over a background, 0 to 255, so that every text on it reads.
     * {@code darkest} and {@code lightest} hold the least and the most of each channel found in it, so that
     * every color of the background lies between them.
     */
    static int veil(Palette palette, int darkest, int lightest) {
        for (int alpha = 0; alpha < 255; alpha++) {
            int low = over(palette.background, darkest, alpha), high = over(palette.background, lightest, alpha);
            boolean reads = true;
            for (int ink : texts(palette)) reads &= reads(ink, low, high);
            if (reads) return alpha;
        }
        return 255;
    }

    /** Whether {@code ink} reads on every color between the two, channel by channel. */
    private static boolean reads(int ink, int low, int high) {
        double text = Palette.luminance(ink), least = Palette.luminance(low), most = Palette.luminance(high);
        // A text within the range could sit on its own color.
        return text < least && (least + 0.05) / (text + 0.05) >= READABLE
                || text > most && (text + 0.05) / (most + 0.05) >= READABLE;
    }

    /** {@code top} at this alpha over {@code under}. */
    static int over(int top, int under, int alpha) { return mix(under, top, alpha / 255f); }

    /**
     * The least and the most of each channel in a picture, judged by the average of each block, so that
     * one stray pixel does not count for the ground of a word.
     */
    static int[] extremes(int[] pixels, int width, int height, int block) {
        int[] least = { 255, 255, 255 }, most = { 0, 0, 0 };
        long[] sum = new long[3];
        for (int top = 0; top < height; top += block) {
            for (int left = 0; left < width; left += block) {
                sum[0] = sum[1] = sum[2] = 0;
                int count = 0;
                for (int y = top; y < Math.min(height, top + block); y++) {
                    for (int x = left; x < Math.min(width, left + block); x++) {
                        int pixel = pixels[y * width + x];
                        sum[0] += pixel >> 16 & 0xff;
                        sum[1] += pixel >> 8 & 0xff;
                        sum[2] += pixel & 0xff;
                        count++;
                    }
                }
                for (int c = 0; c < 3; c++) {
                    int average = (int) (sum[c] / count);
                    least[c] = Math.min(least[c], average);
                    most[c] = Math.max(most[c], average);
                }
            }
        }
        return new int[]{ BLACK | least[0] << 16 | least[1] << 8 | least[2],
                BLACK | most[0] << 16 | most[1] << 8 | most[2] };
    }
}
