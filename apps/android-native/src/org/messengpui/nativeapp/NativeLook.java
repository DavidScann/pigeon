package org.messengpui.nativeapp;

/** The colors of a chat, worked out in Rust for every app of Pigeon ({@code messenger-app}, {@code look}). Reads nothing. */
final class NativeLook {
    static { System.loadLibrary("messenger_android"); }

    private NativeLook() {}

    /** One line of the theme list, or null when it does not read. */
    static native ChatTheme themeNative(String line);
    /**
     * That theme, or for null this one color, over a screen of this ground and with these received bubbles. With
     * {@code photo} a photo of the person's own lies behind the messages, and is the look's picture.
     */
    static native ThemeLook wornNative(String line, int color, boolean night, int ground, int incoming, String photo);
    /** Whether {@code ink} reads on all of a background gradient. */
    static native boolean readsNative(int ink, int[] background);
    /** White or black, whichever reads better on this color. */
    static native int inkNative(int ground);
    /** {@code top} over {@code under}, this strong of 255. */
    static native int overNative(int top, int under, int strength);
    /**
     * The folded paper behind a call, for a screen of this height with the round picture's middle and radius: its
     * ground and how many flaps a layer has, then of each layer its reach and of each flap eight numbers, which are
     * the shoulder, the tip, the place on the crease where its color begins, that color and the one it goes to.
     */
    static native float[] foldNative(int[] pixels, float height, float x, float y, float radius);
}
