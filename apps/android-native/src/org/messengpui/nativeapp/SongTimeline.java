package org.messengpui.nativeapp;

import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.os.Bundle;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.accessibility.AccessibilityNodeInfo;

/**
 * A whole song from side to side, with a frame around the part that is picked. Dots stand where its best parts
 * start: a tap on one goes there, and a frame that is dragged past one catches on it. The bars are all alike, as
 * nothing says how loud the song is.
 */
final class SongTimeline extends View {
    interface Moved {
        /** {@code settled} once the finger is off. */
        void to(int ms, boolean settled);
    }

    /** Implementation choices, in dp: how near the frame catches, and how near a tap counts as on a dot. */
    private static final int CATCH = 8, NEAR = 24;
    private static final int STEP_MS = 5_000;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Palette palette;
    private final int lasts, latest;
    private final Moved moved;
    private int[] points = {};
    private int from, playhead = -1;
    private float downX, grabbed;
    private boolean dragging, caught;

    SongTimeline(Context context, Palette palette, int lasts, int from, Moved moved) {
        super(context);
        this.palette = palette;
        this.lasts = Math.max(1, lasts);
        this.latest = Math.max(0, lasts - NoteSong.PART_MS);
        this.from = from;
        this.moved = moved;
        setFocusable(true);
        setContentDescription("Where the part starts");
        told();
    }

    /** The places a part can start at, each once: a whole part has to fit after them. */
    static int[] fitting(int[] points, int latest) {
        return java.util.Arrays.stream(points).map(at -> Math.max(0, Math.min(latest, at))).distinct().toArray();
    }

    /** The point nearest to {@code ms} within {@code reach}, or -1. */
    static int nearest(int ms, int[] points, int reach) {
        int best = -1;
        for (int at : points)
            if (Math.abs(at - ms) <= reach && (best < 0 || Math.abs(at - ms) < Math.abs(best - ms))) best = at;
        return best;
    }

    void points(int[] at) {
        points = fitting(at, latest);
        invalidate();
    }

    /** Where it plays, or -1. */
    void playhead(int ms) {
        playhead = ms;
        invalidate();
    }

    void from(int ms) {
        from = Math.max(0, Math.min(latest, ms));
        playhead = -1;
        told();
        invalidate();
    }

    private void told() {
        if (android.os.Build.VERSION.SDK_INT >= 30)
            setStateDescription(SongPicker.clock(from) + " – " + SongPicker.clock(Math.min(lasts, from + NoteSong.PART_MS)));
    }

    private float dp(float n) { return n * getResources().getDisplayMetrics().density; }
    private float wide() { return Math.max(1, getWidth() - dp(8)); }
    private float x(int ms) { return dp(4) + wide() * ms / lasts; }
    private int time(float x) { return (int) ((x - dp(4)) / wide() * lasts); }
    private int span(float dp) { return (int) (dp(dp) / wide() * lasts); }

    @Override protected void onDraw(Canvas canvas) {
        float top = dp(24), bottom = getHeight() - dp(8), middle = (top + bottom) / 2;
        float left = x(from), right = x(Math.min(lasts, from + NoteSong.PART_MS));
        paint.setStyle(Paint.Style.FILL);
        paint.setColor(palette.surface);
        canvas.drawRoundRect(left, top, right, bottom, dp(8), dp(8), paint);
        float half = dp(12);
        for (float at = dp(8); at <= getWidth() - dp(8); at += dp(6)) {
            boolean in = at > left + dp(3) && at < right - dp(3);
            paint.setColor(in && playhead >= 0 && at <= x(playhead) ? palette.link : in ? palette.muted : palette.divider);
            canvas.drawRoundRect(at - dp(1), middle - half, at + dp(1), middle + half, dp(1), dp(1), paint);
        }
        paint.setStyle(Paint.Style.STROKE);
        paint.setStrokeWidth(dp(2));
        paint.setColor(palette.link);
        canvas.drawRoundRect(left, top, right, bottom, dp(8), dp(8), paint);
        paint.setStyle(Paint.Style.FILL);
        if (playhead > from) {
            float at = Math.min(x(playhead), right);
            canvas.drawRoundRect(at - dp(1), top + dp(4), at + dp(1), bottom - dp(4), dp(1), dp(1), paint);
        }
        for (int point : points) {
            paint.setColor(point == from ? palette.link : palette.muted);
            // Over the left side of a frame that starts there.
            float at = Math.max(dp(4), x(point));
            canvas.drawCircle(at, dp(10), dp(point == from ? 5 : 4), paint);
        }
    }

    @Override public boolean onTouchEvent(MotionEvent event) {
        switch (event.getActionMasked()) {
            case MotionEvent.ACTION_DOWN:
                downX = event.getX();
                grabbed = Float.NaN;
                dragging = false;
                caught = false;
                return latest > 0;
            case MotionEvent.ACTION_MOVE:
                if (!dragging) {
                    if (Math.abs(event.getX() - downX) < ViewConfiguration.get(getContext()).getScaledTouchSlop()) return true;
                    dragging = true;
                    getParent().requestDisallowInterceptTouchEvent(true);
                    // A finger beside the frame takes it by the middle.
                    float left = x(from), right = x(from + NoteSong.PART_MS);
                    grabbed = downX >= left - dp(NEAR) && downX <= right + dp(NEAR) ? downX - left : (right - left) / 2;
                }
                int wanted = Math.max(0, Math.min(latest, time(event.getX() - grabbed)));
                int point = nearest(wanted, points, span(CATCH));
                if (point >= 0 && !caught) performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK);
                caught = point >= 0;
                // Whole tenths are plenty and keep the numbers calm.
                go(caught ? point : wanted / 100 * 100, false);
                return true;
            case MotionEvent.ACTION_UP:
                if (dragging) moved.to(from, true);
                else {
                    int tapped = nearest(time(event.getX()), points, span(NEAR));
                    if (tapped >= 0) performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK);
                    go(tapped >= 0 ? tapped : time(event.getX()) - NoteSong.PART_MS / 2, true);
                    performClick();
                }
                dragging = false;
                return true;
            case MotionEvent.ACTION_CANCEL:
                if (dragging) moved.to(from, true);
                dragging = false;
                return true;
            default: return true;
        }
    }

    private void go(int ms, boolean settled) {
        from(ms);
        moved.to(from, settled);
    }

    @Override public boolean performClick() { return super.performClick(); }

    @Override public boolean onKeyDown(int key, KeyEvent event) {
        if (key != KeyEvent.KEYCODE_DPAD_LEFT && key != KeyEvent.KEYCODE_DPAD_RIGHT) return super.onKeyDown(key, event);
        go(from + (key == KeyEvent.KEYCODE_DPAD_LEFT ? -STEP_MS : STEP_MS), true);
        return true;
    }

    @Override public CharSequence getAccessibilityClassName() { return "android.widget.SeekBar"; }

    @Override public void onInitializeAccessibilityNodeInfo(AccessibilityNodeInfo info) {
        super.onInitializeAccessibilityNodeInfo(info);
        if (from < latest) info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_FORWARD);
        if (from > 0) info.addAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_SCROLL_BACKWARD);
    }

    @Override public boolean performAccessibilityAction(int action, Bundle arguments) {
        if (action != AccessibilityNodeInfo.ACTION_SCROLL_FORWARD && action != AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD)
            return super.performAccessibilityAction(action, arguments);
        go(from + (action == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD ? STEP_MS : -STEP_MS), true);
        return true;
    }
}
