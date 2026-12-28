package org.messengpui.nativeapp;

import android.view.HapticFeedbackConstants;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.ViewGroup;

/**
 * A long press on the ground of a chat: beside a message, or above or below them all. A press on a message, a
 * picture or a card is theirs.
 */
final class GroundHold {
    /** A finger down so soon after the rows last moved came to stop them. */
    private static final long STILL_MS = 100;

    private final ViewGroup rows;
    private final Runnable held, fire = this::fire;
    private boolean waiting, taken;
    private float x, y;
    private long moved = -STILL_MS;

    GroundHold(ViewGroup rows, Runnable held) {
        this.rows = rows;
        this.held = held;
    }

    /** The rows moved at this time, of the clock that touches have. */
    void moved(long at) { moved = at; }

    /** Sees every touch first. True once the press was a long one: the rest of it is nobody else's. */
    boolean touch(MotionEvent event) {
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            end();
            taken = false;
            x = event.getX();
            y = event.getY();
            if (event.getEventTime() - moved >= STILL_MS && ground(rows, x, y)) {
                waiting = true;
                rows.postDelayed(fire, ViewConfiguration.getLongPressTimeout());
            }
        } else if (waiting && (action != MotionEvent.ACTION_MOVE || Math.hypot(event.getX() - x, event.getY() - y)
                > ViewConfiguration.get(rows.getContext()).getScaledTouchSlop())) end();
        return taken;
    }

    /** Lets go of a press that is not long yet. */
    void end() {
        if (waiting) rows.removeCallbacks(fire);
        waiting = false;
    }

    private void fire() {
        if (!waiting) return;
        waiting = false;
        taken = true;
        rows.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS);
        held.run();
    }

    /** Whether nothing that is drawn as a thing of its own, or that answers a press, is here. Words alone are ground. */
    static boolean ground(ViewGroup of, float x, float y) {
        for (int i = of.getChildCount() - 1; i >= 0; i--) {
            View child = of.getChildAt(i);
            if (child == null || child.getVisibility() != View.VISIBLE || x < child.getLeft() || x >= child.getRight()
                    || y < child.getTop() || y >= child.getBottom()) continue;
            // A row's own color is the chat's, or the light on a message that was looked for.
            boolean row = of instanceof android.widget.ListView;
            if (child.isClickable() || child.isLongClickable() || !row && child.getBackground() != null) return false;
            if (child instanceof ViewGroup && !ground((ViewGroup) child, x - child.getLeft(), y - child.getTop())) return false;
        }
        return true;
    }
}
