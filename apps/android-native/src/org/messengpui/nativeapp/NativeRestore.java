package org.messengpui.nativeapp;

/**
 * Older messages of encrypted chats, from the account's secure storage, on the running web session. A call
 * only starts a step or looks at one. {@link RestoreHistory} knows the stages and steps.
 */
final class NativeRestore {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativeRestore() {}

    /**
     * Asks for messages before the oldest saved one. {@code Long.MAX_VALUE} only says whether there can be
     * any. The answer is a state of {@link NativeHistory}, which is UNAVAILABLE until this phone has joined.
     */
    static native long askNative(long handle, String thread, long shownMs);
    static native long olderNative(long handle, String thread);
    /** The stage, the PIN tries left or nothing, and the kind of the last failure. Null without a session. */
    static native String[] stateNative(long handle);
    /** Starts one step; only {@link RestoreHistory#PIN} reads {@code pin}. False when it cannot start now. */
    static native boolean startNative(long handle, int step, byte[] pin);
}
