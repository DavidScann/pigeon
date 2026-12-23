package org.messengpui.nativeapp;

/**
 * JNI boundary for message notifications. Reads the saved inbox; it never writes and never touches the
 * network. The reply carries message text and names, so callers hand it to a notification and keep none.
 */
final class NativeNotify {
    static { System.loadLibrary("messenger_android"); }

    private NativeNotify() {}

    /** One checked read for up to 264 posted lines and at most 50 new arrivals.
     * Private mode omits text, names and media types before crossing JNI. */
    static native String snapshotNative(String inboxPath, String account, String[] active, long afterMs,
            String afterId, int limit, boolean previews);

    /** Recheck at most 50 already posted rows by ID, without moving the arrival cursor. */
    static native String activeNative(String inboxPath, String account, String[] ids);

    /**
     * The reactions to this account's messages saved after the number {@code after} (none when it is
     * negative) and stamped from {@code sinceMs}, with which of the {@code posted} numbers still stand.
     * JSON: {@code {"ok":true,"head":n,"reactions":[{seq,message_id,thread_id,sender_id,emoji,
     * timestamp_ms,kind,title,sender_name}],"standing":[n]}} or {@code {"ok":false,...}}.
     */
    static native String reactionsNative(String inboxPath, String account, long after, long sinceMs, long[] posted);

    /** Largest {@code limit} the native side accepts. */
    static final int MAX_LIMIT = 50;

    /**
     * Messages strictly after ({@code afterMs}, {@code afterId}) from anyone but {@code exclude}, the newest
     * {@code limit} of them, oldest first. {@code afterId} may be null or empty to start at a timestamp.
     * JSON: {@code {"ok":true,"messages":[{id,thread_id,sender_id,body,timestamp_ms,title,sender_name,
     * encrypted,kind}]}} or {@code {"ok":false,"error":"<code>"}}. Call it from one worker thread so the native
     * reader keeps its change watch.
     */
    static native String incomingNative(String inboxPath, String account, long afterMs, String afterId,
            String exclude, int limit);
}
