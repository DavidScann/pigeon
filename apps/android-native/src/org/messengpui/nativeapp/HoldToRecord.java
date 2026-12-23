package org.messengpui.nativeapp;

/**
 * One press on the microphone, with no Android types so a host test can drive it. A short press is left to the
 * button as a tap. A held one records until it is let go, which hands the recording to the review; sliding away
 * first, or losing the touch, keeps nothing. Nothing here sends.
 */
final class HoldToRecord {
    /** A recording shorter than this when let go is dropped. An implementation choice. */
    static final long MIN_MILLIS = 1000;

    interface Recorder {
        /** Starts recording. False when none started. */
        boolean start();
        /** Ends the recording and shows it for review. */
        void finish();
        /** Ends the recording and keeps nothing. {@code tooShort} when it was let go at once. */
        void discard(boolean tooShort);
    }

    private enum State { IDLE, PRESSED, HELD, SPENT }

    private final Recorder recorder;
    /** How far the finger goes to throw the recording away. */
    private final float away;
    private State state = State.IDLE;
    private float x, y;
    private long since;
    private boolean leaving;

    HoldToRecord(Recorder recorder, float away) {
        this.recorder = recorder;
        this.away = away;
    }

    void down(float atX, float atY) {
        state = State.PRESSED;
        x = atX;
        y = atY;
        leaving = false;
    }

    /** The long-press delay passed with the finger still down. */
    void held(long now) {
        if (state != State.PRESSED) return;
        since = now;
        state = State.HELD;
        if (!recorder.start()) state = State.SPENT;
    }

    void move(float atX, float atY) {
        boolean far = Math.hypot(atX - x, atY - y) > away;
        if (state == State.HELD) leaving = far;
        // Gone before anything started: neither a tap nor a recording.
        else if (state == State.PRESSED && far) state = State.SPENT;
    }

    /** The finger was lifted. True when this was a tap, which the button then handles. */
    boolean up(long now) {
        State was = state;
        state = State.IDLE;
        if (was == State.HELD) {
            boolean tooShort = now - since < MIN_MILLIS;
            if (leaving || tooShort) recorder.discard(tooShort && !leaving);
            else recorder.finish();
        }
        return was == State.PRESSED;
    }

    /** The touch was taken away, or the chat or screen went. */
    void cancel() {
        State was = state;
        state = State.IDLE;
        if (was == State.HELD) recorder.discard(false);
    }

    /** The recording ended some other way, so letting go now does nothing. */
    void ended() {
        if (state == State.HELD) state = State.SPENT;
    }

    boolean holding() { return state == State.HELD; }

    /** Whether letting go now would throw the recording away. */
    boolean leaving() { return state == State.HELD && leaving; }
}
