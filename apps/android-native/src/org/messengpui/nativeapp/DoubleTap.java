package org.messengpui.nativeapp;

import android.view.View;
import android.view.ViewConfiguration;

/**
 * Tells a second tap on the same message from a first. Only a tap that may wait comes here: the first one
 * runs its own action when no second follows. After a second tap has acted, further quick taps on that
 * message do nothing until they stop. Main thread.
 */
final class DoubleTap {
    private View waitingOn, spentOn;
    private Runnable pending, single;
    private String waiting, spent;
    private final Runnable forget = () -> spent = null;

    /** {@code doubled} is null where a second tap means nothing, and {@code first} then runs at once. */
    void tap(View on, String id, Runnable first, Runnable doubled) {
        if (id.equals(spent)) {
            hold(on);
            return;
        }
        if (id.equals(waiting) && doubled != null) {
            cancel();
            doubled.run();
            spent = id;
            hold(on);
            return;
        }
        flush();
        if (doubled == null) {
            first.run();
            return;
        }
        waiting = id;
        waitingOn = on;
        single = first;
        pending = () -> {
            Runnable run = single;
            clear();
            run.run();
        };
        on.postDelayed(pending, ViewConfiguration.getDoubleTapTimeout());
    }

    private void hold(View on) {
        if (spentOn != null) spentOn.removeCallbacks(forget);
        spentOn = on;
        on.postDelayed(forget, ViewConfiguration.getDoubleTapTimeout());
    }

    /** A first tap still waiting acts now. */
    private void flush() {
        if (waiting == null) return;
        Runnable run = single;
        cancel();
        run.run();
    }

    /** Forgets a waiting tap: a long press, or another chat, took its place. */
    void cancel() {
        if (waitingOn != null) waitingOn.removeCallbacks(pending);
        clear();
    }

    private void clear() {
        waitingOn = null;
        pending = single = null;
        waiting = null;
    }
}
