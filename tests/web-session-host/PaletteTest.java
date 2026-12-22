package org.messengpui.nativeapp;

import java.lang.reflect.Field;

/** Contrast of every text and background pair the signed-in screens use, in both variants. Colors only. */
public final class PaletteTest {
    private static final double BODY = 4.5, GRAPHIC = 3.0;
    private static final int WHITE = 0xffffffff, BLACK = 0xff000000;
    private static int checks;

    private static void check(boolean condition, String label) {
        if (!condition) throw new AssertionError(label);
        checks++;
    }

    private static void atLeast(double wanted, String label, int text, int background) {
        double ratio = Palette.contrast(text, background);
        check(ratio >= wanted, String.format("%s %.2f < %.1f (%08x on %08x)", label, ratio, wanted, text, background));
    }

    private static void body(Palette p, String name) {
        // Each pair is a text color over the fill it is drawn on in NativeInboxAdapter, NativeInboxView,
        // NativeSendBar or WebSessionStatusActivity.
        atLeast(BODY, name + " ink/background", p.ink, p.background);
        atLeast(BODY, name + " ink/surface (typed text)", p.ink, p.surface);
        atLeast(BODY, name + " ink/incoming bubble", p.ink, p.incoming);
        atLeast(BODY, name + " ink/selection", p.ink, p.selection);
        atLeast(BODY, name + " ink/selected bubble", p.ink, p.selectionBubble);
        atLeast(BODY, name + " secondary/background", p.secondary, p.background);
        atLeast(BODY, name + " secondary/incoming (quote)", p.secondary, p.incoming);
        atLeast(BODY, name + " secondary/selection", p.secondary, p.selection);
        atLeast(BODY, name + " muted/background", p.muted, p.background);
        atLeast(BODY, name + " muted/surface (hint)", p.muted, p.surface);
        atLeast(BODY, name + " muted/selection", p.muted, p.selection);
        atLeast(BODY, name + " muted/quoted original", p.muted, p.quote);
        check(p.quote != p.background, name + " quoted original differs from background");
        atLeast(BODY, name + " banner/background", p.banner, p.background);
        atLeast(BODY, name + " subtle/background", p.subtle, p.background);
        atLeast(BODY, name + " subtle/selection", p.subtle, p.selection);
        atLeast(BODY, name + " subtle/incoming (unsent notice)", p.subtle, p.incoming);
        atLeast(BODY, name + " subtle/selected bubble", p.subtle, p.selectionBubble);
        atLeast(BODY, name + " link/background", p.link, p.background);
        atLeast(BODY, name + " link/surface", p.link, p.surface);
        atLeast(BODY, name + " linkStrong/background", p.linkStrong, p.background);
        atLeast(BODY, name + " linkStrong/selection", p.linkStrong, p.selection);
        atLeast(BODY, name + " danger/background", p.danger, p.background);
        atLeast(BODY, name + " default outgoing bubble text", p.inkOn(p.outgoing), p.outgoing);
        atLeast(BODY, name + " white initials/outgoing", WHITE, p.outgoing);
        atLeast(GRAPHIC, name + " unread dot/background", p.dot, p.background);
        check(p.divider != p.background, name + " divider differs from background");
    }

    public static void main(String[] args) throws Exception {
        check(Math.abs(Palette.contrast(WHITE, BLACK) - 21.0) < 1e-9, "white on black is 21:1");
        check(Math.abs(Palette.contrast(WHITE, WHITE) - 1.0) < 1e-9, "same color is 1:1");
        check(Palette.contrast(0xff777777, WHITE) == Palette.contrast(WHITE, 0xff777777), "order does not matter");

        body(Palette.LIGHT, "light");
        body(Palette.DARK, "dark");
        check(!Palette.LIGHT.dark && Palette.DARK.dark, "variants are flagged");
        check(Palette.LIGHT.background != Palette.DARK.background, "variants differ");
        check(Palette.luminance(Palette.DARK.background) < 0.05, "dark background is dark");

        // forUiMode reads only the night bits of Configuration.uiMode.
        check(Palette.forUiMode(0x10 | 0x01) == Palette.LIGHT, "night no");
        check(Palette.forUiMode(0x20 | 0x01) == Palette.DARK, "night yes");
        check(Palette.forUiMode(0x20 | 0x04) == Palette.DARK, "night yes, television");
        check(Palette.forUiMode(0x00 | 0x01) == Palette.LIGHT, "night undefined stays light");
        check(Palette.forUiMode(0) == Palette.LIGHT, "empty mode stays light");

        // Every chat color the person can pick must carry readable bubble text on either variant.
        Field field = Class.forName("org.messengpui.nativeapp.WebChatTools").getDeclaredField("COLORS");
        field.setAccessible(true);
        int[] choices = (int[]) field.get(null);
        check(choices.length >= 6, "chat colors found");
        for (int color : choices) {
            for (Palette p : new Palette[]{Palette.LIGHT, Palette.DARK}) {
                String name = String.format("chat color %08x on %s", color, p.dark ? "dark" : "light");
                atLeast(BODY, name + " bubble text", p.inkOn(color), color);
                atLeast(BODY, name + " as text", p.legible(color), p.background);
            }
        }
        // A chat color picked by someone else is arbitrary: text on it and the color as text both stay legible.
        for (int color : new int[]{0xffffd600, 0xffffffff, 0xff000000, 0xff00ff00, 0xffff1744, 0xff0a0a30, 0xff808080, 0xffe0e0e0}) {
            for (Palette p : new Palette[]{Palette.LIGHT, Palette.DARK}) {
                String name = String.format("server color %08x on %s", color, p.dark ? "dark" : "light");
                atLeast(BODY, name + " bubble text", p.inkOn(color), color);
                atLeast(BODY, name + " as text", p.legible(color), p.background);
            }
        }
        // A color that already reads is left alone.
        check(Palette.LIGHT.legible(0xff0060df) == 0xff0060df, "readable color unchanged on light");
        check(Palette.DARK.legible(0xff6ea8ff) == 0xff6ea8ff, "readable color unchanged on dark");
        check(Palette.DARK.inkOn(0xff000000) == WHITE && Palette.DARK.inkOn(WHITE) == 0xff111111, "ink flips with the fill");
        System.out.println("PASS PaletteTest (" + checks + " checks)");
    }
}
