package org.messengpui.nativeapp;

/**
 * Older messages of an unencrypted chat and older chats, asked for on the running web session. A call only
 * queues a read-only request or looks at one; the session thread talks to the server.
 *
 * <p>An answer holds one of the states below and, for a chat, the time of the oldest message that follows on
 * from the newest without a hole. Older rows can be saved below a hole.
 */
final class NativeHistory {
    static final int UNAVAILABLE = 0, LOADING = 1, LOADED = 2, COMPLETE = 3, FAILED = 4, STORED = 5;

    static {
        System.loadLibrary("messenger_android");
    }

    private NativeHistory() {}

    /**
     * Asks for messages before {@code shownMs}, the time of the oldest one on screen. Zero means that every
     * saved one is shown, and {@code Long.MAX_VALUE} only looks where the hole is.
     */
    static native long askNative(long handle, String thread, long shownMs);
    static native long stateNative(long handle, String thread);
    /**
     * Whether pinned messages of the chat that are not saved here may still arrive. With {@code ask} they are
     * asked for first.
     */
    static native boolean pinsNative(long handle, String thread, boolean ask);
    static native int askChatsNative(long handle, long shownMs);
    static native int chatsStateNative(long handle);
}
