package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.drawable.GradientDrawable;
import android.view.MotionEvent;
import android.view.View;
import android.widget.TextView;
import java.util.function.BooleanSupplier;

/**
 * The sign over the top of the chat list: it follows a pull down, then says what the pull did. It
 * lies over the list and takes no touches. Nothing runs while it is hidden, and nothing in it animates.
 */
final class PullRefresh extends TextView {
    static final String PULL = "Pull to refresh", RELEASE = "Release to refresh", WAITING = "Refreshing\u2026";
    static final String CONNECTING = "Connecting\u2026", OFFLINE = "No connection";
    /** How long each sign stays. The list is read from this device, which takes a moment at most. */
    static final int READ_MS = 700, NOTICE_MS = 2_500;
    static final int TRIGGER_DP = 96;

    private final float density;
    private final float slop;
    private final BooleanSupplier allowed;
    private final Runnable pulled;
    private final Runnable hide = this::done;
    private float startX, startY;
    private boolean armed, dragging, busy;

    /** {@code allowed} says whether the list can be pulled now; it is asked as a finger comes down. */
    PullRefresh(Context context, float density, Palette palette, BooleanSupplier allowed, Runnable pulled) {
        super(context);
        this.density = density;
        this.slop = 8 * density;
        this.allowed = allowed;
        this.pulled = pulled;
        GradientDrawable ground = new GradientDrawable();
        ground.setColor(palette.chip);
        ground.setCornerRadius(dp(20));
        setBackground(ground);
        setTextColor(palette.ink);
        setTextSize(14);
        setPadding(dp(16), dp(8), dp(16), dp(8));
        setAccessibilityLiveRegion(View.ACCESSIBILITY_LIVE_REGION_POLITE);
        setVisibility(View.GONE);
    }

    private int dp(float value) { return Math.round(value * density); }

    enum Touch { PASS, CLAIMED, OWNED }

    /** Looks at the list's touches. {@code CLAIMED} is the one event at which the list must be let go of. */
    Touch touch(MotionEvent event) {
        int action = event.getActionMasked();
        if (action == MotionEvent.ACTION_DOWN) {
            dragging = false;
            armed = !busy && allowed.getAsBoolean();
            startX = event.getX();
            startY = event.getY();
            return Touch.PASS;
        }
        if (!armed && !dragging) return Touch.PASS;
        float across = Math.abs(event.getX() - startX), down = event.getY() - startY;
        if (action == MotionEvent.ACTION_CANCEL || event.getPointerCount() != 1) {
            boolean held = dragging;
            armed = dragging = false;
            if (held) done();
            return held ? Touch.OWNED : Touch.PASS;
        }
        boolean claimed = false;
        if (!dragging && action == MotionEvent.ACTION_MOVE) {
            if (down < -slop || across > slop && down < 2 * across) armed = false;
            else if (down > slop && down >= 2 * across && allowed.getAsBoolean()) claimed = dragging = true;
        }
        if (!dragging) return Touch.PASS;
        if (action == MotionEvent.ACTION_UP) {
            armed = dragging = false;
            if (down >= dp(TRIGGER_DP)) pulled.run();
            else done();
        } else {
            show(down >= dp(TRIGGER_DP) ? RELEASE : PULL);
            setTranslationY(Math.min(down / 2, dp(TRIGGER_DP)));
        }
        return claimed ? Touch.CLAIMED : Touch.OWNED;
    }

    private void show(String words) {
        removeCallbacks(hide);
        if (!words.contentEquals(getText())) setText(words);
        setVisibility(View.VISIBLE);
    }

    /** Says so for a while, in which the list cannot be pulled again. */
    void say(String words) {
        show(words);
        busy = true;
        setTranslationY(dp(8));
        postDelayed(hide, words.equals(WAITING) ? READ_MS : NOTICE_MS);
    }

    void done() {
        removeCallbacks(hide);
        busy = false;
        setVisibility(View.GONE);
        setText("");
    }
}
