package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.graphics.Path;
import android.os.Bundle;
import android.view.HapticFeedbackConstants;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.VelocityTracker;
import android.view.View;
import android.view.ViewConfiguration;
import android.view.accessibility.AccessibilityNodeInfo;

/**
 * Picks a part of a song in two views that move together. {@link #line} is the whole song with a dot where each of
 * its best parts starts, to tap or to drag along. {@link #wave} is the song close up, as loud as it is, drawn along
 * under a frame that stays and fills as it plays. Both catch on the dots.
 */
final class SongTimeline {
    interface Moved {
        /** {@code settled} once the finger is off. */
        void to(int ms, boolean settled);
    }

    /** Implementation choices, in dp: how near it catches, and how near a tap counts as on a dot. */
    private static final int CATCH = 10, NEAR = 24;
    private static final int STEP_MS = 5_000, BAR_MS = 750;

    final View line, wave;
    private final Context context;
    private final Palette palette;
    private final int lasts, latest;
    private final Moved moved;
    private final float density;
    private SongShape shape;
    private int[] points = {};
    private int from, playhead = -1;
    /** Where both views stand, which follows {@link #from} on a spring. */
    private float shown;
    private boolean caught;
    private ValueAnimator gliding;

    SongTimeline(Context context, Palette palette, int lasts, int from, Moved moved) {
        this.context = context;
        this.palette = palette;
        this.lasts = Math.max(1, lasts);
        this.latest = Math.max(0, lasts - NoteSong.PART_MS);
        this.from = from;
        this.moved = moved;
        shown = from;
        density = context.getResources().getDisplayMetrics().density;
        line = new Line();
        wave = new Wave();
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
        draw();
    }

    void shape(SongShape shape) {
        this.shape = shape;
        draw();
    }

    /** Where it plays, or -1. */
    void playhead(int ms) {
        playhead = ms;
        draw();
    }

    /** Moves both views there. */
    void from(int ms) { glide(ms); }

    void draw() {
        line.invalidate();
        wave.invalidate();
    }

    private float dp(float n) { return n * density; }

    private void set(int ms) {
        from = Math.max(0, Math.min(latest, ms));
        playhead = -1;
        told();
    }

    private void still() {
        if (gliding != null) gliding.cancel();
        gliding = null;
    }

    private void glide(int ms) {
        still();
        set(ms);
        float start = shown, way = from - start;
        gliding = ValueAnimator.ofFloat(0, 1);
        gliding.setInterpolator(Spring.CALM);
        gliding.setDuration(Spring.CALM.lasts);
        gliding.addUpdateListener(a -> {
            shown = start + way * (float) a.getAnimatedValue();
            draw();
        });
        gliding.start();
    }

    /** A finger holds it here, unless a dot is near enough to catch it. */
    private void hold(View view, int wanted, int reach) {
        still();
        int within = Math.max(0, Math.min(latest, wanted)), point = nearest(within, points, reach);
        if (point >= 0 && !caught) tick(view);
        caught = point >= 0;
        // Whole tenths are plenty and keep the numbers calm.
        set(point >= 0 ? point : within / 100 * 100);
        shown = from;
        draw();
        moved.to(from, false);
    }

    private void go(int ms) {
        glide(ms);
        moved.to(from, true);
    }

    private static void tick(View view) { view.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK); }

    private void told() {
        if (android.os.Build.VERSION.SDK_INT < 30 || wave == null) return;
        String says = SongPicker.clock(from) + " – " + SongPicker.clock(Math.min(lasts, from + NoteSong.PART_MS));
        line.setStateDescription(says);
        wave.setStateDescription(says);
    }

    /** What the two have in common: a slider that steps for keys and for screen readers. */
    private abstract class Slider extends View {
        final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        float downX;
        boolean dragging;

        Slider() {
            super(context);
            setFocusable(true);
            setContentDescription("Where the part starts");
        }

        /** Whether the finger has gone far enough to mean it. */
        boolean drags(MotionEvent event) {
            if (dragging) return true;
            if (Math.abs(event.getX() - downX) < ViewConfiguration.get(getContext()).getScaledTouchSlop()) return false;
            dragging = true;
            caught = false;
            getParent().requestDisallowInterceptTouchEvent(true);
            return true;
        }

        @Override public boolean performClick() { return super.performClick(); }

        @Override public boolean onKeyDown(int key, KeyEvent event) {
            if (key != KeyEvent.KEYCODE_DPAD_LEFT && key != KeyEvent.KEYCODE_DPAD_RIGHT) return super.onKeyDown(key, event);
            go(from + (key == KeyEvent.KEYCODE_DPAD_LEFT ? -STEP_MS : STEP_MS));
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
            go(from + (action == AccessibilityNodeInfo.ACTION_SCROLL_FORWARD ? STEP_MS : -STEP_MS));
            return true;
        }
    }

    private final class Line extends Slider {
        private float grabbed;

        private float wide() { return Math.max(1, getWidth() - dp(16)); }
        private float x(float ms) { return dp(8) + wide() * Math.max(0, Math.min(lasts, ms)) / lasts; }
        private int time(float x) { return (int) ((x - dp(8)) / wide() * lasts); }
        private int span(float dp) { return (int) (dp(dp) / wide() * lasts); }

        @Override protected void onDraw(Canvas canvas) {
            float middle = getHeight() / 2f, left = x(shown), right = x(shown + NoteSong.PART_MS);
            paint.setStrokeCap(Paint.Cap.ROUND);
            paint.setStrokeWidth(dp(4));
            paint.setColor(palette.divider);
            canvas.drawLine(x(0), middle, x(lasts), middle, paint);
            paint.setColor(palette.ink);
            canvas.drawLine(left, middle, right, middle, paint);
            if (playhead > from) {
                paint.setColor(palette.link);
                canvas.drawLine(left, middle, Math.min(right, x(playhead)), middle, paint);
            }
            for (int point : points) {
                float near = Math.max(0, 1 - Math.abs(x(point) - left) / dp(12));
                paint.setColor(palette.background);
                canvas.drawCircle(x(point), middle, dp(7 + 2 * near), paint);
                paint.setColor(near > 0.5f ? palette.link : palette.ink);
                canvas.drawCircle(x(point), middle, dp(5 + 2 * near), paint);
            }
        }

        @Override public boolean onTouchEvent(MotionEvent event) {
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = event.getX();
                    dragging = false;
                    return latest > 0;
                case MotionEvent.ACTION_MOVE:
                    boolean first = !dragging;
                    if (!drags(event)) return true;
                    if (first) {
                        // A finger beside the part takes it by the middle.
                        float left = x(from), right = x(from + NoteSong.PART_MS);
                        grabbed = downX >= left - dp(NEAR) && downX <= right + dp(NEAR) ? downX - left : (right - left) / 2;
                    }
                    hold(this, time(event.getX() - grabbed), span(CATCH));
                    return true;
                case MotionEvent.ACTION_UP:
                    if (dragging) moved.to(from, true);
                    else {
                        int tapped = nearest(time(event.getX()), points, span(NEAR));
                        if (tapped >= 0) tick(this);
                        go(tapped >= 0 ? tapped : time(event.getX()) - NoteSong.PART_MS / 2);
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
    }

    private final class Wave extends Slider {
        private final Path inside = new Path();
        /** How tall each bar is now, from 0 to 1, on its way to how tall it should be. */
        private final float[] tall = new float[lasts / BAR_MS + 1];
        private VelocityTracker speed;
        private int grabbedAt;

        private float frame() { return Math.min(dp(208), getWidth() * 0.55f); }
        private float left() { return (getWidth() - frame()) / 2; }
        private float each() { return frame() / NoteSong.PART_MS; }

        @Override protected void onDraw(Canvas canvas) {
            float top = dp(14), bottom = getHeight() - dp(2), middle = (top + bottom) / 2, room = (bottom - top) / 2 - dp(9);
            float left = left(), right = left + frame(), each = each(), round = dp(14);
            float bar = BAR_MS * each, thick = Math.max(dp(2), bar * 0.55f);
            float filled = playhead < 0 ? left : Math.min(right, left + (playhead - shown) * each);
            boolean moving = false, still = !ValueAnimator.areAnimatorsEnabled();

            paint.setStyle(Paint.Style.FILL);
            paint.setColor(palette.surface);
            canvas.drawRoundRect(left, top, right, bottom, round, round, paint);
            if (filled > left) {
                inside.rewind();
                inside.addRoundRect(left, top, right, bottom, round, round, Path.Direction.CW);
                canvas.save();
                canvas.clipPath(inside);
                paint.setColor(palette.link);
                canvas.drawRect(left, top, filled, bottom, paint);
                canvas.restore();
            }
            int first = Math.max(0, (int) ((shown - left / each) / BAR_MS) - 1);
            for (int i = first; i < tall.length; i++) {
                float x = left + (i * BAR_MS - shown) * each + bar / 2;
                if (x > getWidth() + bar) break;
                float in = Math.max(0, Math.min(1, Math.min(x - left, right - x) / dp(10)));
                float loud = shape == null ? -1 : shape.level(i * BAR_MS, BAR_MS), wanted = loud < 0 ? 0 : 0.12f + 0.88f * loud;
                // What sounds this moment moves with it, and its neighbours a little.
                if (playhead >= 0 && loud >= 0) {
                    float away = Math.abs(playhead - (i + 0.5f) * BAR_MS) / BAR_MS;
                    if (away < 2.5f) wanted += (0.2f + shape.level(playhead) - wanted) * 0.8f * (1 - away / 2.5f);
                }
                wanted *= 0.35f + 0.65f * in;
                float step = wanted - tall[i];
                if (still || Math.abs(step) < 0.01f) tall[i] = wanted;
                else {
                    // Up at once and down slowly, as a meter goes.
                    tall[i] += step * (step > 0 ? 0.4f : 0.16f);
                    moving = true;
                }
                float half = Math.max(thick / 2, room * Math.min(1.1f, tall[i]));
                paint.setColor(in == 0 ? palette.divider : x < filled ? 0xffffffff : palette.muted);
                canvas.drawRoundRect(x - thick / 2, middle - half, x + thick / 2, middle + half, thick / 2, thick / 2, paint);
            }
            paint.setStyle(Paint.Style.STROKE);
            paint.setStrokeWidth(dp(3));
            paint.setColor(palette.link);
            canvas.drawRoundRect(left, top, right, bottom, round, round, paint);
            paint.setStyle(Paint.Style.FILL);
            for (int point : points) {
                float x = left + (point - shown) * each, near = Math.max(0, 1 - Math.abs(x - left) / dp(24));
                if (x < -dp(8) || x > getWidth() + dp(8)) continue;
                paint.setColor(near > 0.5f ? palette.link : palette.muted);
                canvas.drawCircle(x, dp(6), dp(3 + 2 * near), paint);
            }
            if (moving) postInvalidateOnAnimation();
        }

        @Override public boolean onTouchEvent(MotionEvent event) {
            if (speed != null) speed.addMovement(event);
            switch (event.getActionMasked()) {
                case MotionEvent.ACTION_DOWN:
                    downX = event.getX();
                    dragging = false;
                    // It stops under the finger.
                    still();
                    grabbedAt = Math.round(shown);
                    speed = VelocityTracker.obtain();
                    speed.addMovement(event);
                    return latest > 0;
                case MotionEvent.ACTION_MOVE:
                    if (drags(event)) hold(this, Math.round(grabbedAt - (event.getX() - downX) / each()), (int) (dp(CATCH) / each()));
                    return true;
                case MotionEvent.ACTION_UP:
                case MotionEvent.ACTION_CANCEL:
                    if (speed != null) {
                        speed.computeCurrentVelocity(1_000);
                        float along = speed.getXVelocity();
                        speed.recycle();
                        speed = null;
                        if (dragging) {
                            // A throw goes on for a while, and catches on a dot it would come to rest near.
                            int rest = Math.abs(along) < dp(100) ? from : Math.round(from - along * 0.25f / each());
                            int point = nearest(rest, points, (int) (dp(NEAR) / each()));
                            if (rest != from && point >= 0) tick(this);
                            go(rest != from && point >= 0 ? point : rest);
                        } else {
                            // A tap beside the frame brings what was tapped into it.
                            if (event.getActionMasked() == MotionEvent.ACTION_UP && (event.getX() < left() || event.getX() > left() + frame()))
                                go(Math.round(shown + (event.getX() - getWidth() / 2f) / each()));
                            else glide(from);
                            performClick();
                        }
                    }
                    dragging = false;
                    return true;
                default: return true;
            }
        }
    }
}
