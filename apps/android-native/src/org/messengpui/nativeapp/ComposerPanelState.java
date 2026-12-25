package org.messengpui.nativeapp;

/**
 * Which of the keyboard and the emoji, sticker and GIF panel has the space under the composer. No Android types.
 *
 * <p>The panel never takes the space beside the keyboard: its height is what the keyboard leaves of one target
 * height. So while one goes away and the other arrives, the composer stays where it is.
 */
final class ComposerPanelState {
    enum Tab { EMOJI, STICKERS, GIFS }

    /** What the host should now ask of the keyboard. */
    enum Keys { NONE, HIDE, SHOW }

    /** A smaller inset is not a keyboard: it is nothing, or the strip that comes with a hardware keyboard. */
    static final int MIN_KEYBOARD_DP = 100;
    /** How long the panel keeps its space for a keyboard that was asked for and has not arrived. */
    static final long RETURN_MS = 600;

    private Tab tab = Tab.EMOJI;
    private boolean open, returning;
    /** The keyboard's height at the last look. */
    private int keyboard;

    boolean open() { return open; }
    /** True while the keyboard has been asked back and the panel still holds its space. */
    boolean returning() { return returning; }
    Tab tab() { return tab; }

    /** A press of the composer's emoji key, which reads as a keyboard key while the panel is open. */
    Keys key(boolean hardware) {
        if (open && !returning) return toKeyboard(hardware);
        show(Tab.EMOJI);
        return Keys.HIDE;
    }

    void show(Tab wanted) {
        tab = wanted;
        open = true;
        returning = false;
    }

    /**
     * The box was tapped, or a reply or an edit took it. With a hardware keyboard nothing will come to take the
     * space, so the panel closes at once.
     */
    Keys toKeyboard(boolean hardware) {
        if (!open) return Keys.NONE;
        if (hardware) close();
        else returning = true;
        return Keys.SHOW;
    }

    /**
     * The keyboard's height now. A keyboard that arrives while the panel is open takes the panel's place.
     *
     * @return whether the panel closed
     */
    boolean keyboard(int px, int minimum) {
        boolean arrived = keyboard < minimum && px >= minimum;
        keyboard = px;
        return arrived && close();
    }

    /** The keyboard that was asked for did not come. Returns whether the panel closed. */
    boolean gaveUp() { return returning && close(); }

    /** Back, leaving the chat, or anything that covers the composer. Returns whether there was a panel. */
    boolean close() {
        boolean was = open;
        open = returning = false;
        return was;
    }

    /** The panel's height while the keyboard is {@code px} high. */
    int height(int target, int px) { return open ? Math.max(0, target - px) : 0; }

    /**
     * The space the panel and the keyboard share. The keyboard's own height once it has been seen in this
     * orientation, else a guess. Never more than three fifths of the screen, so some of the chat stays in view.
     */
    static int target(int remembered, int screen, boolean landscape, float density) {
        int most = screen * 3 / 5;
        int least = Math.round((landscape ? 150 : 220) * density);
        int wanted = remembered > 0 ? remembered
                : Math.min(screen * (landscape ? 5 : 4) / 10, Math.round(320 * density));
        return Math.max(Math.min(least, most), Math.min(wanted, most));
    }
}
