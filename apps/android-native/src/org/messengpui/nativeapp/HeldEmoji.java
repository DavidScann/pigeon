package org.messengpui.nativeapp;

import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.widget.TextView;

/**
 * The quick reaction while it is held: it swells at the foot of the chat, where its message will be, and the
 * messages make room for it. It is drawn over the window, once at its largest, so that every size of it is sharp.
 */
final class HeldEmoji {
    private static final float DIM = 0.3f, LARGEST = 1 + 1.05f;
    /** How long its message may take to appear before the room for it is given up. */
    private static final int WAIT_MS = 600;

    private TextView shown;
    private ViewGroup window, rows;
    private int height, below;
    private boolean away;
    private final Runnable late = this::landed;

    /** Puts it into the chat, still small. {@code button} has the emoji and {@code rows} the messages. */
    void begin(TextView button, ViewGroup rows) {
        landed();
        View root = rows.getRootView();
        if (!(root instanceof ViewGroup) || rows.getWidth() == 0) return;
        this.rows = rows;
        window = (ViewGroup) root;
        TextView made = new TextView(button.getContext());
        made.setText(button.getText());
        made.setGravity(Gravity.CENTER);
        made.setTextSize(16 * EmojiText.BIG_SCALE * LARGEST);
        made.setTextColor(button.getCurrentTextColor());
        made.setImportantForAccessibility(View.IMPORTANT_FOR_ACCESSIBILITY_NO);
        int free = View.MeasureSpec.makeMeasureSpec(0, View.MeasureSpec.UNSPECIFIED);
        made.measure(free, free);
        int width = made.getMeasuredWidth();
        height = made.getMeasuredHeight();
        float unit = button.getResources().getDisplayMetrics().density;
        below = Math.round(BELOW_DP * unit);
        int[] at = new int[2], origin = new int[2];
        rows.getLocationInWindow(at);
        window.getLocationInWindow(origin);
        boolean mirrored = rows.getLayoutDirection() == View.LAYOUT_DIRECTION_RTL;
        int beside = Math.round(BESIDE_DP * unit), left = at[0] - origin[0];
        left = mirrored ? left + beside : left + rows.getWidth() - beside - width;
        int foot = at[1] - origin[1] + rows.getHeight() - below;
        made.layout(left, foot - height, left + width, foot);
        made.setPivotX(mirrored ? 0 : width);
        made.setPivotY(height);
        shown = made;
        window.getOverlay().add(made);
        grow(0);
        if (!PageMotion.allowed()) return;
        made.setAlpha(0);
        made.animate().alpha(1).setDuration(PageMotion.PRESS_MS);
    }

    /** Its own padding in a message, the state under it, and what is beside it there. */
    private static final int BELOW_DP = 35, BESIDE_DP = 28;

    /** Shows it as it is after growing for so long. */
    void grow(long millis) {
        if (shown == null) return;
        float to = HoldToSize.swelled(millis / (float) HoldToSize.GROWS_MILLIS) / LARGEST;
        shown.setScaleX(to);
        shown.setScaleY(to);
        if (!PageMotion.allowed()) {
            PageMotion.make(rows, height * to + below);
            return;
        }
        shown.setRotation(HoldToSize.shake(millis));
        // The messages part quickly, but not at once.
        float opened = PageMotion.ENTER.getInterpolation(Math.min(1, millis / (float) PageMotion.ROW_MS));
        PageMotion.make(rows, (height * to + below) * opened);
    }

    /** Paler while the finger is where letting go sends nothing. */
    void leaving(boolean on) {
        if (shown == null || on == away) return;
        away = on;
        shown.animate().alpha(on ? DIM : 1).setDuration(PageMotion.PRESS_MS);
    }

    /** Let go: it eases into the size it is sent in, and waits there for its message. */
    void sent(int size) {
        if (shown == null) return;
        float to = HoldToSize.scale(size) / LARGEST, from = shown.getScaleX();
        if (!PageMotion.allowed()) {
            shown.setScaleX(to);
            shown.setScaleY(to);
            PageMotion.make(rows, height * to + below);
        } else {
            ViewGroup list = rows;
            TextView emoji = shown;
            emoji.animate().scaleX(to).scaleY(to).rotation(0).alpha(1).setDuration(PageMotion.POP_MS)
                    .setInterpolator(PageMotion.SETTLE).setUpdateListener(at -> {
                        if (shown == emoji) PageMotion.make(list, height * (from + (to - from) * at.getAnimatedFraction()) + below);
                    });
        }
        window.postDelayed(late, WAIT_MS);
    }

    /** Its message is there, in its place. */
    void landed() { end(1, 0, false); }

    /** Nothing is sent: it shrinks away. */
    void drop() { end(0.5f, PageMotion.PRESS_MS, true); }

    /** Held too long: it bursts. */
    void pop() { end(1.2f, 80, true); }

    private void end(float grown, int time, boolean fades) {
        if (shown == null) return;
        TextView gone = shown;
        ViewGroup over = window;
        over.removeCallbacks(late);
        gone.animate().setUpdateListener(null).cancel();
        shown = null;
        window = null;
        away = false;
        PageMotion.close(rows, time);
        rows = null;
        if (!fades || !PageMotion.allowed() || !over.isAttachedToWindow()) {
            over.getOverlay().remove(gone);
            return;
        }
        gone.animate().scaleX(gone.getScaleX() * grown).scaleY(gone.getScaleY() * grown).alpha(0).setDuration(time)
                .setInterpolator(PageMotion.LEAVE).withEndAction(() -> over.getOverlay().remove(gone));
    }
}
