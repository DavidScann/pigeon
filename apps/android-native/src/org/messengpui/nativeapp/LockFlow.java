package org.messengpui.nativeapp;

/**
 * One chat screen's side of app lock: what its lifecycle does with the cover and the check. No Android types, so a
 * host test can drive it. {@link LockGate} is the screen's part.
 */
final class LockFlow {
    interface Screen {
        boolean on();
        long after();
        long now();
        /** The screen stops only to be made again, as for a rotation. */
        boolean redrawing();
        /** The phone has a screen lock to check against. */
        boolean screenLock();
        /** The screen is not being taken away. */
        boolean alive();
        /** Takes chat content and its windows down. */
        void hide();
        /** Builds them again. */
        void show();
        void cover();
        void uncover();
        /** Brings the cover's words up to date. */
        void describe();
        /** Keeps the screen out of screenshots and recent apps, or stops doing so. */
        void secure(boolean on);
        /** Asks for the phone's check; true when the answer comes back as a result of another screen. */
        boolean ask();
    }

    private final Screen screen;
    private final AppLock lock;
    private boolean counted, covered, asked, asking;

    LockFlow(Screen screen, AppLock lock) {
        this.screen = screen;
        this.lock = lock;
    }

    boolean locked() { return lock.locked(screen.on(), screen.now(), screen.after()); }

    void start() {
        boolean on = screen.on();
        lock.started(on, screen.now(), screen.after());
        counted = true;
        screen.secure(on);
        sync();
    }

    void resume() {
        lock.resumed();
        sync();
        if (covered) screen.describe();
    }

    /**
     * The cover has the window. Only now is this app the one in front: Android takes down a check asked for
     * sooner, as while the app is still opening.
     */
    void focused() {
        // Asked once by itself; after a cancel it is the person's tap.
        if (covered && !asked && screen.screenLock()) ask();
    }

    void stop() {
        if (counted) lock.stopped(screen.now(), screen.redrawing());
        counted = false;
        // The keyguard's screen stops this one, and coming back from it is not a new visit.
        if (!asking) asked = false;
    }

    /** The cover's button. */
    void ask() {
        asked = true;
        asking = screen.ask();
    }

    /** The answer that came back from another screen. */
    void answered(boolean passed) {
        asking = false;
        asked = true;
        if (passed) passed();
    }

    /** The phone's check was passed. */
    void passed() {
        lock.unlocked();
        sync();
    }

    void destroy() {
        if (covered) screen.uncover();
        covered = false;
    }

    private void sync() {
        if (locked()) {
            if (covered || !screen.alive()) return;
            screen.hide();
            screen.cover();
            covered = true;
        } else if (covered) {
            screen.uncover();
            covered = false;
            screen.show();
        }
    }
}
