package org.messengpui.nativeapp;

/**
 * What a message is called in the list, in a quote and in a notice, worked out in Rust for every app of Pigeon
 * ({@code messenger-app}, {@code words}). Kinds are the {@code KIND_} codes of {@link NativeInbox}. Reads nothing.
 */
final class NativeWords {
    static { System.loadLibrary("messenger_android"); }

    private NativeWords() {}

    /** The line for an attachment, or null for text. With {@code here}, the one of a kind whose content is shown, or null. */
    static native String labelNative(int kind, boolean here);
    /** "Ada sent a photo.", or null where the label says it better. No {@code who} where the title names them. */
    static native String sentNative(int kind, String who);
    static native String reactedNative(String emoji, int kind);
    static native String unsentNative(String name, boolean own);
    static native String noticeNative(int kind, String body);
    /** The words of a message, or what it is and its words. {@code card} is what its link is called, or null. */
    static native String displayNative(int kind, String body, boolean here, String card);
    /** Who writes in the open chat. */
    static native String typingNative(String[] names);
    /** Flags of {@link #previewNative}. */
    static final int OURS = 1, HERE = 2, CARD_ONLY = 4, EDITED = 8, UNSENT = 16;
    /** The line under a chat's name. {@code emoji}, {@code who} and {@code target} are the newest reaction, or null. */
    static native String previewNative(String title, String sender, int kind, String body, String card, int flags, int unread,
            String emoji, String who, int target);
    /** An audience of a note as Messenger names it. */
    static native String audienceNative(String code);
    /** How many emoji a text is made of, or -1 when it holds anything else but spaces. */
    static native int emojiNative(String text);
    /** Whether it is one complete emoji without anything beside it. */
    static native boolean singleEmojiNative(String text);
    /**
     * The emoji for the emoticon that {@code before} ends with, or with {@code closed} for the one before its last
     * character: the emoticon's length as one character, then the emoji. Null where there is none.
     */
    static native String emoticonNative(String before, boolean closed);
    /** Where each ":3" and ":v" starts that is drawn as a face. */
    static native int[] drawnNative(String text);
}
