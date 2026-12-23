package org.messengpui.nativeapp;

/**
 * A plain chat's media, files and links from the server, on the running web session. A call only queues a
 * read-only request or looks at what came; the session thread talks to the server. Nothing is saved.
 */
final class NativeSharedMedia {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativeSharedMedia() {}

    /** A visit number, or 0 when the session is not online. */
    static native long openNative(long handle, String thread);

    /**
     * Asks for the next page of a list of {@link SharedMedia}, or the failed one again. False when there is none
     * to ask for, or a request is already open.
     */
    static native boolean moreNative(long handle, long visit, int list);

    /**
     * "idle", "pending", "done", "failed" or "unsupported", "1" when another page may be asked for, how many
     * pages were answered and what the last one held (no content). Then for each entry the server added: message
     * ID, time (0 when unknown), kind, "1" when the message is saved here, file name and address. Null when the
     * session is gone.
     */
    static native String[] resultNative(long handle, long visit, int list);

    /** The screen closed: the entries and their links are forgotten. */
    static native void closeNative(long handle, long visit);
}
