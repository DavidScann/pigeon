package org.messengpui.nativeapp;

import java.util.HashMap;
import java.util.Map;

/**
 * What one theme looks like in the light or the dark palette, with text that stays readable. The rules are
 * Rust's ({@code Worn} in {@code messenger-app}); this only holds what they gave.
 */
final class ThemeLook {
    private static final int WHITE = 0xffffffff, BLACK = 0xff000000;
    /** What a picture of the person's own begins with; every other one is an address. */
    private static final String PHOTO = "photo:";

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
    /** The header, which the status bar above it goes along with: ground, name, the line under it, buttons. */
    final int bar, barInk, barLine, barKeys;
    /** The message box's bar, which the navigation bar under it goes along with: ground, words, quiet words, buttons. */
    final int box, boxInk, boxLine, boxKeys;
    /** The rounded field in it: ground, text, hint. */
    final int field, fieldInk, fieldHint;
    /** Words straight on the background: times, names, "Seen". */
    final int groundInk;
    /** The message a reply quotes, seen through a little, and its text. */
    final int quote, quoteInk;

    /** Which of the usual colors read on the background; every row asks for the same few. */
    private final Map<Integer, Integer> grounded = new HashMap<>();

    /** Called from Rust, with the single colors in its order. */
    ThemeLook(int[] single, int[] own, int[] other, int[] background, String picture) {
        int at = 0;
        accent = single[at++];
        accentInk = single[at++];
        bar = single[at++];
        barInk = single[at++];
        barLine = single[at++];
        barKeys = single[at++];
        box = single[at++];
        boxInk = single[at++];
        boxLine = single[at++];
        boxKeys = single[at++];
        field = single[at++];
        fieldInk = single[at++];
        fieldHint = single[at++];
        groundInk = single[at++];
        quoteInk = single[at++];
        this.own = new Fill(own, single[at++]);
        int otherInk = single[at++];
        this.other = other == null ? null : new Fill(other, otherInk);
        quote = single[at];
        this.background = background;
        this.picture = picture;
    }

    static ThemeLook of(ChatTheme theme, boolean night) { return of(theme, 0, night, null); }

    /** Of a theme, or for null of one color, with the photo that lies behind the messages, or null. */
    static ThemeLook of(ChatTheme theme, int color, boolean night, String photo) {
        Palette palette = night ? Palette.DARK : Palette.LIGHT;
        return NativeLook.wornNative(theme == null ? null : theme.line, color, night, palette.background,
                palette.incoming, photo == null ? null : PHOTO + photo);
    }

    /** The name of the person's own photo behind the messages, or null. */
    String photo() { return picture.startsWith(PHOTO) ? picture.substring(PHOTO.length()) : null; }

    /** Times and names keep their usual quieter color where it is readable on the whole background. */
    int onGround(int usual) {
        if (!picture.isEmpty() || background.length == 0) return groundInk;
        Integer known = grounded.get(usual);
        if (known == null) grounded.put(usual, known = NativeLook.readsNative(usual, background) ? usual : groundInk);
        return known;
    }

    /** What words of this ink stand out from: the other of black and white. */
    static int against(int ink) { return ink == WHITE ? BLACK : WHITE; }
}
