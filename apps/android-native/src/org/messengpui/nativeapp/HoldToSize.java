package org.messengpui.nativeapp;

/**
 * One press on the quick reaction, with no Android types so a host test can drive it. A short press is left
 * to the button as a tap. A held one grows through three sizes while the finger rests and sends the size it
 * reached when let go; slid away first, or with the touch lost, it sends nothing. The step time is an
 * implementation choice.
 */
final class HoldToSize {
    static final int LARGEST = 3;
    /** How long the finger rests before the next size. */
    static final long STEP_MILLIS = 600;

    /** How much larger the held look is at {@code size}, 1 to {@link #LARGEST}. A received held emoji is drawn by it too. */
    static float scale(int size) {
        return 1 + size * 0.3f;
    }

    interface Holder {
        /** The hold reached this size. False when holding is not possible, which ends the press. */
        boolean show(int size);
        /** Let go on a held size: send it, at most once. */
        void send(int size);
        /** Ends the held look. {@code thrownAway} when the finger slid away. */
        void end(boolean thrownAway);
    }

    private enum State { IDLE, PRESSED, HELD, SPENT }

    private final Holder holder;
    /** How far the finger goes to throw the send away. */
    private final float away;
    private State state = State.IDLE;
    private float x, y;
    private int size;
    private boolean leaving;

    HoldToSize(Holder holder, float away) {
        this.holder = holder;
        this.away = away;
    }

    void down(float atX, float atY) {
        state = State.PRESSED;
        x = atX;
        y = atY;
        size = 0;
        leaving = false;
    }

    /** The long-press delay, or one more step, passed with the finger still down. */
    void rest() {
        if (state == State.PRESSED) state = State.HELD;
        else if (state != State.HELD || leaving || size >= LARGEST) return;
        size++;
        if (!holder.show(size)) {
            state = State.SPENT;
            holder.end(false);
        }
    }

    void move(float atX, float atY) {
        boolean far = Math.hypot(atX - x, atY - y) > away;
        if (state == State.HELD) leaving = far;
        // Gone before anything was held: neither a tap nor a held send.
        else if (state == State.PRESSED && far) state = State.SPENT;
    }

    /** The finger was lifted. True when this was a tap, which the button then handles. */
    boolean up() {
        State was = state;
        state = State.IDLE;
        if (was == State.HELD) {
            holder.end(leaving);
            if (!leaving) holder.send(size);
        }
        return was == State.PRESSED;
    }

    /** The touch was taken away, or the chat or screen went. */
    void cancel() {
        State was = state;
        state = State.IDLE;
        if (was == State.HELD) holder.end(false);
    }

    boolean holding() { return state == State.HELD; }

    /** Whether letting go now would send nothing. */
    boolean leaving() { return state == State.HELD && leaving; }
}
