package org.messengpui.nativeapp;

/** JNI boundary of a call that this app carries itself: one at a time, in the process of calls. */
final class NativeCallLine {
    static { System.loadLibrary("messenger_android"); }

    /** What {@link #newsNative} says. From {@link #ENDED} on the call is over. */
    static final int NOTHING = 0, RINGS = 1, RINGS_WITH_VIDEO = 2, NOT_FOR_US = 3, CONNECTING = 4, TALKING = 5, CUT = 6,
            ENDED = 10, ELSEWHERE = 11, LOST = 12, UNPROVEN = 13, FAILED = 14, UNANSWERED = 15;

    private NativeCallLine() {}

    /** Waits for {@code peer}, who calls already, or {@code calls} them. False when this device can't. Reads a file. */
    static native boolean openNative(String directory, String account, byte[] dataKey, String cookies, String peer, boolean calls);

    /** Waits so long for something new. */
    static native int newsNative(int waitMs);

    static native void answerNative();

    /** Declines or hangs up. */
    static native void leaveNative();

    static native void muteNative(boolean muted);

    /** Takes the first samples of the microphone, 48000 a second. */
    static native void saidNative(short[] samples, int count);

    /** Fills all of it with what the speaker plays next. */
    static native void playNative(short[] samples);
}
