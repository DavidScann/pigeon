package org.messengpui.nativeapp;

/**
 * Server search of one unencrypted chat on the running web session. A call only queues a read-only request
 * or looks at one; the session thread talks to the server.
 */
final class NativeSearch {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativeSearch() {}

    /** A search number, or 0 when the session is not online or the text cannot be searched. */
    static native long searchNative(long handle, String thread, String query);

    /**
     * Null while pending. Otherwise "done", "failed" or "unsupported", then "1" when the server has more,
     * then for each match the message ID, time, sender name (empty when unknown), snippet and "1" when the
     * message is saved here.
     */
    static native String[] resultNative(long handle, long search);

    /** Asks for the next page, or the failed one again. False when there is none to ask for. */
    static native boolean moreNative(long handle, long search);

    /** The search closed: its matches are forgotten. */
    static native void closeNative(long handle, long search);
}
