package org.messengpui.nativeapp;

/** JNI boundary of a call that this app carries itself: one at a time, in the process of calls. */
final class NativeCallLine {
    static { System.loadLibrary("messenger_android"); }

    /** What {@link #newsNative} says. From {@link #ENDED} on the call is over. */
    static final int NOTHING = 0, RINGS = 1, RINGS_WITH_VIDEO = 2, NOT_FOR_US = 3, CONNECTING = 4, TALKING = 5, CUT = 6, SHOWS = 7, SHOWS_NOT = 8, PEOPLE = 9,
            ENDED = 10, ELSEWHERE = 11, LOST = 12, UNPROVEN = 13, FAILED = 14, UNANSWERED = 15;

    private NativeCallLine() {}

    /** Waits for {@code peer}, who calls already, or {@code calls} them, with the camera on or not. False when this device can't. Reads a file. */
    static native boolean openNative(String directory, String account, byte[] dataKey, String cookies, String peer, boolean calls, boolean video);

    /** Goes into the call of a {@code group}, or begins one where there is none. Nobody is rung. Otherwise as {@link #openNative}. */
    static native boolean enterNative(String directory, String account, byte[] dataKey, String cookies, String group, boolean video);

    /**
     * Who is in the call of a group now, without this side: an id and how they are, for each. "2" is only rung so far,
     * "1" is muted, "0" can be heard. Null when there is no call. Asked again after {@link #PEOPLE}.
     */
    static native String[] peopleNative();

    /** Rings these people of the group, 50 at most. */
    static native void inviteNative(String[] people);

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

    static native void cameraNative(boolean on);

    /** Takes the first bytes, a picture of the camera in H.264, so many microseconds after the first one. */
    static native void showNative(byte[] picture, int size, long micros);

    /** Whether the camera's next picture has to need none before it. Said once. */
    static native boolean wantsFreshNative();

    /** How many bits a second the camera's pictures may have, or 0 while that is not known. */
    static native int rateNative();

    /**
     * Waits so long for the other person's next picture, and gives its size: 0 without one, and -1 for one too large.
     * {@code about} is told its time in microseconds, whether it needs none before it, and whether none before it was lost.
     */
    static native int pictureNative(byte[] picture, long[] about, int waitMs);

    /** The other person's pictures can't be read before one that needs none before it. */
    static native void refreshNative();

    /** This device is in another network now. */
    static native void movedNative();
}
