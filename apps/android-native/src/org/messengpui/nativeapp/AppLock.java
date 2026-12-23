package org.messengpui.nativeapp;

/**
 * When app lock asks again. No Android types.
 *
 * <p>Times are elapsed time since boot, never the wall clock, so changing the clock changes nothing. Nothing is
 * saved: a new process starts locked. The screens of this app that show chats are counted while they are started,
 * and the time runs from when the last of them stopped.
 */
final class AppLock {
    static final long[] DELAYS = {0, 60_000, 5 * 60_000, 30 * 60_000};
    static final String[] LABELS = {"Immediately", "After 1 minute", "After 5 minutes", "After 30 minutes"};
    static final long DEFAULT_DELAY = 60_000;
    /** The least a trip to a system screen that a chat screen opened itself may take, such as choosing a photo. */
    static final long ERRAND_MS = 2 * 60_000;
    /** How long a screen that is being redrawn, as for a rotation, has to come back. */
    static final long REDRAW_MS = 5_000;

    /** The one for this process. Main thread. */
    static final AppLock PROCESS = new AppLock();

    private boolean open, errand, redrawn;
    private int screens;
    private long leftAt = -1;

    /** The saved delay if it is one that is offered, else the strictest one. */
    static long delay(long saved) {
        for (long offered : DELAYS) if (offered == saved) return saved;
        return DELAYS[0];
    }

    static String label(long delay) {
        for (int i = 0; i < DELAYS.length; i++) if (DELAYS[i] == delay) return LABELS[i];
        return LABELS[0];
    }

    /** Whether chats must stay hidden at this moment. Once the delay has passed, only a new check opens them. */
    boolean locked(boolean on, long now, long after) {
        if (open && screens == 0 && leftAt >= 0) {
            long allowed = redrawn ? Math.max(after, REDRAW_MS) : errand ? Math.max(after, ERRAND_MS) : after;
            if (now < leftAt || now - leftAt >= allowed) open = false;
        }
        return on && !open;
    }

    /** A chat screen started. */
    void started(boolean on, long now, long after) {
        locked(on, now, after);
        if (screens++ == 0 && leftAt >= 0) {
            leftAt = -1;
            errand = redrawn = false;
        }
    }

    /** A chat screen stopped, {@code redraw} when only to be made again. */
    void stopped(long now, boolean redraw) {
        if (screens == 0 || --screens > 0) return;
        leftAt = now;
        redrawn = redraw;
    }

    /** A chat screen opened a system screen to get something back from it. */
    void errand() { errand = true; }

    /** A chat screen is in use again, so no trip is under way. */
    void resumed() { errand = false; }

    /** The person passed the phone's check. */
    void unlocked() {
        open = true;
        if (screens > 0) leftAt = -1;
    }
}
