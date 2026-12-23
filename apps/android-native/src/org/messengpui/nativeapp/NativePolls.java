package org.messengpui.nativeapp;

/** Voting, adding options and creating polls on the running web session. See {@code PollActions}. */
final class NativePolls {
    static {
        System.loadLibrary("messenger_android");
    }

    private NativePolls() {}

    /**
     * The account's whole selection on a saved poll. A request number, or 0 when nothing was queued.
     * Reads the inbox: call off the main thread.
     */
    static native long voteNative(long handle, String thread, long poll, long[] selected);

    /** Like {@code voteNative}, for a new poll. */
    static native long createNative(long handle, String thread, String question, String[] options);

    /** Like {@code voteNative}, for one more option. The account's saved vote is sent with it. */
    static native long addOptionNative(long handle, String thread, long poll, String option);

    /** "queued", "sent", "done", "failed", "unknown" or "absent". */
    static native String stateNative(long handle, long request);
}
