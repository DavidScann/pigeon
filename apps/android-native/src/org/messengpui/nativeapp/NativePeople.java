package org.messengpui.nativeapp;

/** Person search and chat creation on the running web session. See {@code NewMessage}. */
final class NativePeople {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativePeople() {}

    /** A search number, or 0 when the session is not online or the text cannot be searched. */
    static native long searchNative(long handle, String query);

    /**
     * Null while pending. Otherwise "done" or "failed", then for each person the ID, name, context line and
     * saved chat ID (empty when there is none).
     */
    static native String[] resultNative(long handle, long search);

    /** A request number, or 0 when nothing was queued. Needs "Allow sending" and a person from that search. */
    static native long createNative(long handle, long search, String userId);

    /** "queued", "sent", "done", "failed", "unknown" or "absent". */
    static native String createStateNative(long handle, long create);

    /** The saved one-to-one chat with a person, or null. Reads the inbox: call off the main thread. */
    static native String findChatNative(String inboxPath, String account, String userId);

    /**
     * People from the chats saved on this device, at most {@code limit} (1 to 30): three strings each, the ID, name
     * and one-to-one chat (empty for a person only known from a group). Null when the inbox cannot be read.
     * Never asks the server. Reads the inbox: call off the main thread.
     */
    static native String[] suggestedNative(String inboxPath, String account, boolean groupMembers, int limit);

    /**
     * One person as saved here, as {@link PersonPage#parse} reads it, or null. Never asks the server. Reads
     * the inbox: call off the main thread.
     */
    static native String[] personNative(String inboxPath, String account, String userId);

    /** The account's own saved name, or null. Never a number. Reads the inbox: call off the main thread. */
    static native String ownNameNative(String inboxPath, String account);
}
