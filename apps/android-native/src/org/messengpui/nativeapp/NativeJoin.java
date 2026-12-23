package org.messengpui.nativeapp;

/** Joining a group by its invite link on the running web session. See {@link JoinFlow}. */
final class NativeJoin {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativeJoin() {}

    /** A request number, or 0 when nothing was queued. Has a server effect: only for a tap. */
    static native long joinNative(long handle, String hash);

    /** "queued", "sent", "done:" and the chat's number, "failed", "unknown" or "absent". */
    static native String stateNative(long handle, long request);

    /** The saved chat the link's hash leads to, or null. Reads the inbox: call off the main thread. */
    static native String savedNative(String inbox, String account, String hash);
}
