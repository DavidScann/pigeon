package org.messengpui.nativeapp;

/** The colors of a chat, worked out in Rust for every app of Pigeon ({@code messenger-app}, {@code look}). Reads nothing. */
final class NativeLook {
    static { System.loadLibrary("messenger_android"); }

    private NativeLook() {}

    /** One line of the theme list, or null when it does not read. */
    static native ChatTheme themeNative(String line);
    /** That theme over a screen of this ground and with these received bubbles. */
    static native ThemeLook wornNative(String line, boolean night, int ground, int incoming);
    /** Whether {@code ink} reads on all of a background gradient. */
    static native boolean readsNative(int ink, int[] background);
    /** White or black, whichever reads better on this color. */
    static native int inkNative(int ground);
    /** {@code top} over {@code under}, this strong of 255. */
    static native int overNative(int top, int under, int strength);
}
