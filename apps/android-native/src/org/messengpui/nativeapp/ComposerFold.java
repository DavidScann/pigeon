package org.messengpui.nativeapp;

/**
 * Whether the buttons left of the box give way to it. While there is text they fold behind one arrow; a tap on the
 * arrow brings them back until the text next changes. They stay while a voice note records and while the emoji
 * panel is open, whose button is among them. No Android types.
 */
final class ComposerFold {
    private boolean reopened;

    void typed() { reopened = false; }
    void reopen() { reopened = true; }

    boolean folded(boolean text, boolean recording, boolean panel) {
        return text && !reopened && !recording && !panel;
    }
}
