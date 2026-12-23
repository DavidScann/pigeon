package org.messengpui.nativeapp;

import android.animation.ValueAnimator;
import android.content.Context;
import android.graphics.Canvas;
import android.graphics.Paint;
import android.view.View;

/**
 * Three dots that rise in turn while someone types. The next frame is asked for only while this one is being
 * drawn, so nothing runs when it is off screen or gone, or when the phone's animations are off. About twelve
 * frames a second: enough for three small dots, and cheap on a weak phone.
 */
final class TypingDots extends View {
    static final int FRAME_MS = 80;
    private static final long ROUND_MS = 1200, APART_MS = 160, RISE_MS = 480;

    private final Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
    private final Runnable frame = this::invalidate;
    private final float density;

    TypingDots(Context context) {
        super(context);
        density = context.getResources().getDisplayMetrics().density;
    }

    void color(int value) {
        paint.setColor(value);
        invalidate();
    }

    /** How far up a dot is, from 0 to 1, at this point of a round. */
    static float lift(long at) {
        long within = at % ROUND_MS;
        return within < 0 || within >= RISE_MS ? 0 : (float)Math.sin(Math.PI * within / RISE_MS);
    }

    @Override protected void onDraw(Canvas canvas) {
        boolean moving = ValueAnimator.areAnimatorsEnabled();
        long now = System.nanoTime() / 1_000_000;
        float radius = 3.5f * density, apart = 11 * density;
        float middle = getWidth() / 2f, floor = getHeight() / 2f + (moving ? 2 * density : 0);
        for (int i = 0; i < 3; i++) {
            float lift = moving ? lift(now - i * APART_MS + ROUND_MS) : 0;
            canvas.drawCircle(middle + (i - 1) * apart, floor - lift * 4 * density, radius, paint);
        }
        removeCallbacks(frame);
        if (moving) postDelayed(frame, FRAME_MS);
    }

    /** A screen that comes back can show the old picture without drawing: ask once, which starts it again. */
    @Override protected void onWindowVisibilityChanged(int visibility) {
        super.onWindowVisibilityChanged(visibility);
        if (visibility == VISIBLE) invalidate();
    }

    @Override protected void onDetachedFromWindow() {
        removeCallbacks(frame);
        super.onDetachedFromWindow();
    }
}
