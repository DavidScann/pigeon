package org.messengpui.nativeapp;

/**
 * One press on the microphone, with no Android types so a host test can drive it. A short press is left to the
 * button as a tap. A held one records until it is let go, which sends the recording; sliding to the start side
 * first, or losing the touch, keeps nothing. Sliding up locks it: it goes on without the finger.
 */
final class HoldToRecord {
    /** A recording shorter than this when let go is dropped. An implementation choice. */
    static final long MIN_MILLIS = 1000;

    interface Recorder {
        /** Starts recording. False when none started. */
        boolean start();
        /** Goes on recording without the finger. */
        void lock();
        /** Ends the recording and sends it. */
        void finish();
        /** Ends the recording and keeps nothing. {@code tooShort} when it was let go at once. */
        void discard(boolean tooShort);
    }

    private enum State { IDLE, PRESSED, HELD, SPENT }

    private final Recorder recorder;
    /** How far the finger goes to throw the recording away. */
    private final float away;
    /** How far up it goes to lock it. */
    private final float lock;
    private State state = State.IDLE;
    private float x, y;
    private long since;
    private boolean leaving;
    private float sideways, upwards;

    HoldToRecord(Recorder recorder, float away, float lock) {
        this.recorder = recorder;
        this.away = away;
        this.lock = lock;
    }

    void down(float atX, float atY) {
        state = State.PRESSED;
        x = atX;
        y = atY;
        leaving = false;
        sideways = upwards = 0;
    }

    /** The long-press delay passed with the finger still down. */
    void held(long now) {
        if (state != State.PRESSED) return;
        since = now;
        state = State.HELD;
        if (!recorder.start()) state = State.SPENT;
    }

    /** {@code atX} grows towards the end of the line: right to left it is mirrored by the caller. */
    void move(float atX, float atY) {
        if (state == State.PRESSED) {
            // Gone before anything started: neither a tap nor a recording.
            if (Math.hypot(atX - x, atY - y) > away) state = State.SPENT;
            return;
        }
        if (state != State.HELD) return;
        sideways = Math.max(0, x - atX) / away;
        upwards = Math.max(0, y - atY) / lock;
        leaving = sideways > 1;
        // Clearly up, not on the way to the bin.
        if (upwards < 1 || y - atY < x - atX) return;
        state = State.SPENT;
        leaving = false;
        recorder.lock();
    }

    /** How far on the way to being thrown away and to being locked it is, from 0 to 1. */
    float sideways() { return state == State.HELD ? Math.min(1, sideways) : 0; }
    float upwards() { return state == State.HELD ? Math.min(1, upwards) : 0; }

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
