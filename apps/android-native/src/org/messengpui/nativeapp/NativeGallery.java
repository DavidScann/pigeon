package org.messengpui.nativeapp;

/** Saved media, files and links of one chat. Every call reads local files only, and belongs on a worker. */
final class NativeGallery {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativeGallery() {}

    /** Newest first. {@code next} is null at the end; a short or empty page with a cursor still continues. */
    static final class Page {
        final NativeInbox.Message[] rows;
        final String next;
        /** An encrypted document keeps its file name as its text; a plain one keeps a caption. */
        final boolean encrypted;

        Page(NativeInbox.Message[] rows, String next, boolean encrypted) {
            this.rows = rows;
            this.next = next;
            this.encrypted = encrypted;
        }
    }

    /** {@code tab} is one of {@link SharedMedia}'s lists. Null when the inbox can't be read. */
    static native Page pageNative(String inbox, String account, String thread, int tab, String cursor, int limit);
    /** The rows among {@code ids} that are still listed, as they are now. Null when the inbox can't be read. */
    static native Page currentNative(String inbox, String account, String thread, int tab, String[] ids);
    /**
     * Whether this received photo may be saved to the gallery without a tap: not one's own, not from before
     * {@code sinceMs}, not from a held chat and never one that disappears.
     */
    static native boolean savableNative(String inbox, String account, String thread, String messageId, long sinceMs);
    /** The stated size of a received encrypted attachment, or 0 when unknown. No network request. */
    static native long sizeNative(long handle, String thread, String messageId);
    /** Worker only. The still a received encrypted video points at, from Meta's media host, or null. */
    static native byte[] posterNative(long handle, String thread, String messageId);
    /** The stated length in seconds of a received encrypted video, or 0 when unknown. No network request. */
    static native int secondsNative(long handle, String thread, String messageId);
}
