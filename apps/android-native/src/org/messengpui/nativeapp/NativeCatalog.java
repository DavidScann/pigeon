package org.messengpui.nativeapp;

/**
 * The lists behind the theme and sticker pickers. Every one but {@link #cachedThemesNative} and
 * {@link #themeIdNative} is one request or one download, and waits for it: call them on a worker, and only
 * for something a person asked to see.
 */
final class NativeCatalog {
    static { System.loadLibrary("messenger_android"); }

    private NativeCatalog() {}

    /** The theme list kept on the phone, empty when there is none. Asks nothing. */
    static native String[] cachedThemesNative(String inbox, String account);
    /** The kept themes that chats wear and the list does not hold. Asks nothing. */
    static native String[] cachedWornThemesNative(String inbox, String account);
    /** One theme by its ID, which is also kept, or null when it could not be read. */
    static native String[] themeNative(long handle, long id);
    /** The server's theme list, which is also kept. Null when it could not be read. */
    static native String[] themesNative(long handle);
    /**
     * The people the account blocked on Messenger, as an ID and a name (or empty) each. Null when the list
     * could not be read whole. A read, up to fifty requests, made at most once a minute.
     */
    static native String[] blockedNative(long handle);
    /** One line: the kind of the last blocked list failure, or empty. */
    static native String[] blockedWhyNative(long handle);
    /**
     * Whether the account shows as active on Messenger: one line, "on" or "off". Null when that could
     * not be read. A read, up to two requests, made at most once a minute.
     */
    static native String[] activeStatusNative(long handle);
    /**
     * Turns the account's Active Status on or off: one change, never repeated, then one read. Two lines:
     * "done", "failed", "refused" or "unavailable", then what the account says now ("on", "off" or empty).
     * The session refuses it unless Allow sending is on and it is live. Null when it could not be tried.
     */
    static native String[] setActiveStatusNative(long handle, boolean on);
    static native byte[] themePictureNative(String address);
    /** Lines of ID and label. Null when the search could not be read. */
    static native String[] searchStickersNative(long handle, String text);
    /**
     * Lines of number, size ("200x150") and title: the GIFs for some words, or the trending ones for none. Null when the search
     * could not be read. A read, one request, and allowed whether or not sending is. No link reaches Java; a
     * GIF is named by its number.
     */
    static native String[] searchGifsNative(long handle, String text);
    /** One line: the kind of the last GIF search failure, never a value; empty when it did not fail. */
    static native String[] gifWhyNative(long handle);
    /** The moving picture of a GIF this session listed (a GIF or WebP file), or null. One download. */
    static native byte[] gifPreviewNative(long handle, long gif);
    /**
     * The file of a GIF this session listed, to send as an ordinary attachment: a GIF or an MP4, by what
     * its own header says. Null when sending is off, the GIF is not one this session listed, or it could
     * not be had. One download.
     */
    static native byte[] gifFileNative(long handle, long gif, boolean preferVideo);
    /** First "1" when there is more, else "0", then lines of pack ID and name. */
    static native String[] stickerTrayNative(long handle, boolean more);
    /** The cover of a pack that this session listed, or null. One download. */
    static native byte[] packCoverNative(long handle, long pack);
    static native String[] stickerPackNative(long handle, long pack, boolean more);
    /** The picture of a sticker that this session listed, or null. */
    static native byte[] stickerPictureNative(long handle, long sticker);
    /** The moving picture of a sticker that this session listed, or null for one that stands still. One download. */
    static native byte[] movingStickerNative(long handle, long sticker);
    /** Queues one listed sticker for a plain chat: the ID of the send, or 0. */
    static native long sendStickerNative(long handle, String thread, long sticker, String reply);
    /** The theme this chat's row named: 0 when no row has said, -1 when it named none. */
    static native long themeIdNative(long handle, String thread);
}
