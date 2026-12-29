package org.messengpui.nativeapp;

/**
 * One press on the quick reaction, with no Android types so a host test can drive it. A short press is left
 * to the button as a tap. A held one swells like a balloon while the finger rests, fast at first and then slower,
 * and sends the size nearest to it when let go. Slid away first, or with the touch lost, it sends nothing. Held
 * too long it pops, and sends nothing either. All as in Messenger, whose balloon takes these five seconds.
 */
final class HoldToSize {
    static final int LARGEST = 3;
    /** From the first growing to the pop. */
    static final long GROWS_MILLIS = 5000;
    private static final float STEP = 0.3f, MOST = 1.05f;

    /** How much larger an emoji is that was sent at {@code size}, 1 to {@link #LARGEST}. */
    static float scale(int size) {
        return 1 + size * STEP;
    }

    /** How much larger it is this far on its way to the pop, 0 to 1. */
    static float swelled(float part) {
        float left = 1 - Math.max(0, Math.min(1, part));
        return 1 + MOST * (1 - left * left);
    }

    /** The size it is sent in from there. */
    static int size(float part) {
        return Math.max(1, Math.min(LARGEST, Math.round((swelled(part) - 1) / STEP)));
    }

    /** Its tilt in degrees: a small shake, which gets stronger towards the pop. */
    static float shake(long millis) {
        float part = millis / (float) GROWS_MILLIS;
        return (0.5f + 2 * part * part) * (float) Math.sin(millis * 2 * Math.PI / 130);
    }

    interface Holder {
        /** The finger rested. False when holding is not possible, which ends the press. */
        boolean begin();
        /** Let go: send it in this size, at most once. */
        void send(int size);
        /** Ends the held look, with nothing sent. */
        void drop();
        /** Held too long: it bursts, with nothing sent. */
        void pop();
    }

    private enum State { IDLE, PRESSED, HELD, SPENT }

    private final Holder holder;
    /** How far the finger goes to throw the send away. */
    private final float away;
    private State state = State.IDLE;
    private float x, y;
    private long since, last;
    private boolean leaving;

    HoldToSize(Holder holder, float away) {
        this.holder = holder;
        this.away = away;
    }

    void down(float atX, float atY) {
        state = State.PRESSED;
        x = atX;
        y = atY;
        leaving = false;
    }

    /** The long-press delay passed with the finger still down. */
    void rest(long now) {
        if (state != State.PRESSED) return;
        since = last = now;
        state = holder.begin() ? State.HELD : State.SPENT;
    }

    /** Time goes on. How long it has grown, or -1 when it does not. */
    long grow(long now) {
        if (state != State.HELD) return -1;
        last = now;
        if (now - since < GROWS_MILLIS) return now - since;
        state = State.SPENT;
        holder.pop();
        return -1;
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
            if (leaving) holder.drop();
            else holder.send(size((last - since) / (float) GROWS_MILLIS));
        }
        return was == State.PRESSED;
    }

    /** The touch was taken away, or the chat or screen went. */
    void cancel() {
        State was = state;
        state = State.IDLE;
        if (was == State.HELD) holder.drop();
    }

    boolean holding() { return state == State.HELD; }

    /** Whether letting go now would send nothing. */
    boolean leaving() { return state == State.HELD && leaving; }
}
